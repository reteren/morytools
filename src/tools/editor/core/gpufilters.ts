// Every filter on the GPU (author, mory3 2026-11-08: "filters break the
// program", motion blur took 80% CPU, blur needed a second per preview, a
// couple of effect layers made the machine take off).
//
// Before, a filter preview or an effect layer read the whole picture back
// from the GPU (getImageData), sent it to Rust over IPC, waited, and wrote the
// answer back (putImageData): tens of megabytes through the WebView2
// processes per frame, the main thread blocked meanwhile, so even the sliders
// stuttered. Here the picture stays on the GPU: the canvas is uploaded as a
// texture (a GPU-to-GPU copy in Chromium), a few fragment-shader passes run,
// and the result is drawn back with drawImage. Synchronous, no IPC, no
// readback. The maths follows crates/mory-tools/src/editor/filters.rs (the
// same hash, cells, offsets and rounding), so the Rust code stays the exact
// reference and the fallback when WebGL2 is missing.
//
// Wide kernels are made cheap rather than exact: a Gaussian blur halves the
// picture until the kernel is small, blurs there and scales back up (the
// look of a blur of 250 px at the cost of one of ~6); a motion blur of N
// samples runs as two passes of about sqrt(N); pixelate averages rows, then
// columns.

import type { EditorFilter } from '../../../lib/types'
import { adjustInto, GPU_KINDS } from './adjust'
import { rawDevelopInto } from './cameraraw'
import { glitchInto } from './glitchgpu'

/** Filters this module runs (with the colour adjustments of adjust.ts). */
const KINDS = new Set([
  'gaussianBlur', 'motionBlur', 'twirl', 'spherize', 'pixelate', 'sharpen', 'addNoise',
  'crystallize', 'mezzotint', 'pointillize', 'fragment', 'wind', 'findEdges', 'diffuse', 'tiles', 'solarize', 'emboss',
])

export function gpuKind(kind: string | null | undefined): boolean {
  return !!kind && (kind === 'cameraRaw' || kind === 'glitchery' || KINDS.has(kind) || GPU_KINDS.has(kind))
}

const VERTEX = `#version 300 es
in vec2 p;
void main() { gl_Position = vec4(p, 0.0, 1.0); }`

// Pixel coordinates have y going down from the top row, as in Rust. A pass
// into a framebuffer writes texel row y at gl_FragCoord.y = y; the last pass,
// into the canvas, is flipped so the canvas reads the right way up.
// `src` holds premultiplied colour (the canvas's own form; bilinear sampling
// of it is correct at transparent edges).
const COMMON = `#version 300 es
precision highp float;
precision highp int;
uniform sampler2D src;
uniform sampler2D aux;
uniform vec2 size;
uniform vec2 auxSize;
uniform vec2 outSize;
uniform int flipOut;
uniform vec4 k;
uniform vec4 k2;
uniform vec4 k3;
uniform uint seed;
out vec4 color;

vec2 pix() {
  vec2 f = floor(gl_FragCoord.xy);
  if (flipOut == 1) f.y = outSize.y - 1.0 - f.y;
  return f;
}
// Bilinear, at pixel-centre coordinates, edges repeated (Rust's sample()).
vec4 at(vec2 p) { return texture(src, (clamp(p, vec2(0.0), size - 1.0) + 0.5) / size); }
vec4 px(ivec2 p) { return texelFetch(src, clamp(p, ivec2(0), ivec2(size) - 1), 0); }
vec4 auxPx(ivec2 p) { return texelFetch(aux, clamp(p, ivec2(0), ivec2(auxSize) - 1), 0); }
float byte(float v) { return clamp(floor(v + 0.5), 0.0, 255.0); }
// Premultiplied 0..1 -> straight 0..255 bytes, as Rust's RgbaImage holds them.
vec4 s255(vec4 c) {
  float a = floor(c.a * 255.0 + 0.5);
  return a > 0.0 ? vec4(byte(c.r / c.a * 255.0), byte(c.g / c.a * 255.0), byte(c.b / c.a * 255.0), a) : vec4(0.0);
}
vec4 out255(vec4 c) {
  vec4 v = clamp(c, 0.0, 255.0) / 255.0;
  return vec4(v.rgb * v.a, v.a);
}
float luma(vec3 p) { return byte(0.2126 * p.r + 0.7152 * p.g + 0.0722 * p.b); }
// Rust's noise(): the same 32-bit mix, so cells and dots fall where Rust puts them.
float noise(uint s, uint x, uint y, uint c) {
  uint n = s ^ (x * 0x9e3779b9u) ^ (y * 0x85ebca6bu) ^ (c * 0xc2b2ae35u);
  n ^= n >> 16u;
  n *= 0x7feb352du;
  n ^= n >> 15u;
  n *= 0x846ca68bu;
  n ^= n >> 16u;
  return float(n >> 8u) / 16777215.0;
}
// Cells may be -1 (left of / above the layer): wrap as Rust's "as u32" does.
uint wrap(int v) { return uint(v + 1) - 1u; }
float cellHash(ivec2 g, uint c) { return noise(0x63656c6cu, wrap(g.x), wrap(g.y), c); }
vec2 cellPoint(ivec2 g, float cell) {
  return vec2((float(g.x) + 0.1 + 0.8 * cellHash(g, 1u)) * cell, (float(g.y) + 0.1 + 0.8 * cellHash(g, 2u)) * cell);
}
`

const SHADERS: Record<string, string> = {
  copy: `void main() { color = px(ivec2(pix())); }`,

  // A document's colour profile shown in sRGB, as colorspace.ts's SVG filter
  // does it where Canvas 2D filters work: per-channel tables (aux, 256 x 1,
  // sampled as feFuncX type=table interpolates), then the matrix (k, k2, k3
  // rows) in linear light.
  colorSpace: `
vec3 decode(vec3 c) { return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)), step(0.04045, c)); }
vec3 encode(vec3 c) { return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, c)); }
vec4 table(float v) { return texture(aux, vec2((clamp(v, 0.0, 1.0) * 255.0 + 0.5) / 256.0, 0.5)); }
void main() {
  vec4 s = px(ivec2(pix()));
  if (s.a <= 0.0) { color = vec4(0.0); return; }
  vec3 c = s.rgb / s.a;
  vec3 l = decode(vec3(table(c.r).r, table(c.g).g, table(c.b).b));
  vec3 m = clamp(vec3(dot(k.xyz, l), dot(k2.xyz, l), dot(k3.xyz, l)), 0.0, 1.0);
  color = vec4(encode(m) * s.a, s.a);
}`,

  // A gradient map, as composite.ts's SVG filter: BT.601 luma of the straight
  // colour through the gradient's 256-entry LUT (aux, straight RGBA); the
  // LUT's opacity mixes the mapped colour over the original, whose alpha stays.
  gradientMap: `
void main() {
  vec4 s = px(ivec2(pix()));
  if (s.a <= 0.0) { color = vec4(0.0); return; }
  float l = clamp(dot(s.rgb / s.a, vec3(0.299, 0.587, 0.114)), 0.0, 1.0);
  vec4 t = texture(aux, vec2((l * 255.0 + 0.5) / 256.0, 0.5));
  color = vec4(t.rgb * t.a * s.a + s.rgb * (1.0 - t.a), s.a);
}`,

  // A layer (aux, premultiplied, the backdrop's size) over the backdrop (src)
  // in one of the custom blend modes of blend.ts; k.x is its id there.
  blend: `
float burnC(float b, float s) { return b >= 1.0 ? 1.0 : s <= 0.0 ? 0.0 : 1.0 - min(1.0, (1.0 - b) / s); }
float dodgeC(float b, float s) { return b <= 0.0 ? 0.0 : s >= 1.0 ? 1.0 : min(1.0, b / (1.0 - s)); }
float mixC(int m, float b, float s) {
  if (m == 2) return max(0.0, b + s - 1.0);
  if (m == 4) return min(1.0, b + s);
  if (m == 6) return s <= 0.5 ? burnC(b, 2.0 * s) : dodgeC(b, 2.0 * s - 1.0);
  if (m == 7) return clamp(b + 2.0 * s - 1.0, 0.0, 1.0);
  if (m == 8) return s <= 0.5 ? min(b, 2.0 * s) : max(b, 2.0 * s - 1.0);
  if (m == 9) return (b + s) * 255.0 >= 254.5 ? 1.0 : 0.0;
  if (m == 10) return max(0.0, b - s);
  if (m == 11) return s <= 0.0 ? (b <= 0.0 ? 0.0 : 1.0) : min(1.0, b / s);
  return s;
}
float dots(uvec2 p) {
  uint n = 0x64697373u ^ (p.x * 0x9e3779b9u) ^ (p.y * 0x85ebca6bu);
  n ^= n >> 16u;
  n *= 0x7feb352du;
  n ^= n >> 15u;
  n *= 0x846ca68bu;
  n ^= n >> 16u;
  return float(n >> 8u) / 16777216.0;
}
void main() {
  ivec2 p = ivec2(pix());
  vec4 b = px(p);
  vec4 s = auxPx(p);
  int m = int(k.x);
  if (m == 1) s = s.a > 0.0 && dots(uvec2(p)) < s.a ? vec4(s.rgb / s.a, 1.0) : vec4(0.0);
  if (s.a <= 0.0) { color = b; return; }
  vec3 cs = s.rgb / s.a;
  vec3 cb = b.a > 0.0 ? b.rgb / b.a : vec3(0.0);
  float ss = cs.r + cs.g + cs.b;
  float sb = cb.r + cb.g + cb.b;
  vec3 mixed = m == 3 ? (ss < sb ? cs : cb)
    : m == 5 ? (ss > sb ? cs : cb)
    : vec3(mixC(m, cb.r, cs.r), mixC(m, cb.g, cs.g), mixC(m, cb.b, cs.b));
  vec3 c = (1.0 - b.a) * cs + b.a * mixed;
  color = vec4(s.a * c + (1.0 - s.a) * b.rgb, s.a + b.a * (1.0 - s.a));
}`,

  // Half size: one bilinear tap in the middle of each 2x2 block averages it.
  halve: `void main() { color = at(pix() * 2.0 + 0.5); }`,

  upscale: `void main() { color = at((pix() + 0.5) * (size / outSize) - 0.5); }`,

  // k: direction, sigma, radius (taps each side).
  blur: `void main() {
    vec2 p = pix();
    int r = int(k.w);
    float s2 = 2.0 * k.z * k.z;
    vec4 sum = vec4(0.0);
    float wsum = 0.0;
    for (int i = -r; i <= r; i++) {
      float w = exp(-float(i * i) / s2);
      sum += at(p + k.xy * float(i)) * w;
      wsum += w;
    }
    color = sum / wsum;
  }`,

  // k: direction, samples, spacing; the samples are centred on the pixel.
  line: `void main() {
    vec2 p = pix();
    int n = int(k.z);
    vec4 sum = vec4(0.0);
    for (int i = 0; i < n; i++) sum += at(p + k.xy * ((float(i) - float(n - 1) * 0.5) * k.w));
    color = sum / float(n);
  }`,

  // Pixelate: the mean of each cell's row run, then of those along columns.
  cellRows: `void main() {
    ivec2 o = ivec2(pix());
    int c = int(k.x);
    int x0 = o.x * c;
    int x1 = min(int(size.x), x0 + c);
    vec4 s = vec4(0.0);
    for (int x = x0; x < x1; x++) s += px(ivec2(x, o.y));
    color = s / float(max(1, x1 - x0));
  }`,
  cellCols: `void main() {
    ivec2 o = ivec2(pix());
    int c = int(k.x);
    int y0 = o.y * c;
    int y1 = min(int(size.y), y0 + c);
    vec4 s = vec4(0.0);
    for (int y = y0; y < y1; y++) s += px(ivec2(o.x, y));
    color = s / float(max(1, y1 - y0));
  }`,
  cellOut: `void main() { color = px(ivec2(pix()) / int(k.x)); }`,

  // aux: the blurred picture. k.x: amount.
  sharpen: `void main() {
    ivec2 o = ivec2(pix());
    vec4 a = s255(px(o));
    vec4 b = s255(auxPx(o));
    color = out255(vec4(byte(a.r + k.x * (a.r - b.r)), byte(a.g + k.x * (a.g - b.g)), byte(a.b + k.x * (a.b - b.b)), a.a));
  }`,

  // k: angle (radians), radius.
  twirl: `void main() {
    vec2 p = pix();
    vec2 c = (size - 1.0) * 0.5;
    vec2 d = p - c;
    float r = length(d) / (min(size.x, size.y) * 0.5 * k.y);
    if (r < 1.0 && k.y > 0.0 && k.x != 0.0) {
      float a = k.x * (1.0 - r);
      float s = sin(a);
      float co = cos(a);
      color = at(c + vec2(d.x * co - d.y * s, d.x * s + d.y * co));
    } else {
      color = px(ivec2(p));
    }
  }`,

  // k: amount, radius.
  spherize: `void main() {
    vec2 p = pix();
    vec2 c = (size - 1.0) * 0.5;
    vec2 hs = size * 0.5 * k.y;
    vec2 uv = (p - c) / hs;
    float r = length(uv);
    if (r > 0.0 && r < 1.0 && k.x != 0.0 && k.y > 0.0) {
      float target = k.x >= 0.0 ? asin(r) * 2.0 / 3.14159265 : sin(r * 1.57079633);
      float m = (r + abs(k.x) * (target - r)) / r;
      color = at(c + uv * m * hs);
    } else {
      color = px(ivec2(p));
    }
  }`,

  // k: amount, mono.
  addNoise: `void main() {
    ivec2 o = ivec2(pix());
    vec4 a = s255(px(o));
    vec4 q = a;
    for (int c = 0; c < 3; c++) {
      float n = noise(seed, uint(o.x), uint(o.y), k.y > 0.5 ? 0u : uint(c));
      q[c] = byte(a[c] + (n * 2.0 - 1.0) * k.x * 255.0);
    }
    color = out255(q);
  }`,

  // k.x: cell.
  crystallize: `void main() {
    vec2 f = pix() + 0.5;
    float cell = k.x;
    ivec2 cc = ivec2(floor(f / cell));
    float best = 1e30;
    ivec2 bc = cc;
    for (int dy = -1; dy <= 1; dy++) {
      for (int dx = -1; dx <= 1; dx++) {
        ivec2 g = cc + ivec2(dx, dy);
        vec2 d = cellPoint(g, cell) - f;
        float dd = dot(d, d);
        if (dd < best) { best = dd; bc = g; }
      }
    }
    color = px(ivec2(floor(cellPoint(bc, cell))));
  }`,

  // k.x: amount.
  mezzotint: `void main() {
    ivec2 o = ivec2(pix());
    vec4 a = s255(px(o));
    vec4 q = a;
    for (int c = 0; c < 3; c++) {
      float d = a[c] / 255.0 > noise(0x6d657a7au, uint(o.x), uint(o.y), uint(c)) ? 255.0 : 0.0;
      q[c] = byte(a[c] + (d - a[c]) * k.x);
    }
    color = out255(q);
  }`,

  // k.x: cell. Dots of the image's colours on white.
  pointillize: `void main() {
    vec2 f = pix() + 0.5;
    float cell = k.x;
    ivec2 cc = ivec2(floor(f / cell));
    bool found = false;
    float best = 0.0;
    ivec2 bg = cc;
    for (int dy = -1; dy <= 1; dy++) {
      for (int dx = -1; dx <= 1; dx++) {
        ivec2 g = cc + ivec2(dx, dy);
        float rad = cell * (0.45 + 0.35 * cellHash(g, 13u));
        float depth = rad - length(cellPoint(g, cell) - f);
        if (depth > -0.5 && (!found || depth > best)) { found = true; best = depth; bg = g; }
      }
    }
    vec4 a = s255(px(ivec2(pix())));
    vec4 q = vec4(255.0, 255.0, 255.0, a.a);
    if (found) {
      vec4 d = s255(px(ivec2(floor(cellPoint(bg, cell)))));
      float j = (cellHash(bg, 17u) - 0.5) * 20.0;
      float m = clamp(best + 0.5, 0.0, 1.0);
      for (int c = 0; c < 4; c++) {
        float v = d[c] + (c < 3 ? j : 0.0);
        q[c] = byte(q[c] + (v - q[c]) * m);
      }
    }
    color = out255(q);
  }`,

  // k.x: distance (whole pixels).
  fragment: `void main() {
    ivec2 o = ivec2(pix());
    int d = int(k.x);
    color = 0.25 * (px(o + ivec2(-d, 0)) + px(o + ivec2(d, 0)) + px(o + ivec2(0, -d)) + px(o + ivec2(0, d)));
  }`,

  // Wind (Rust: wind_pixel): looking upwind, the nearest streak that reaches
  // the pixel wins; streaks are one pixel thick, solid, fading over their
  // last 60%, coloured by three pixels at the start. k: reach, frequency
  // (0..1), angle (radians).
  wind: `void main() {
    vec2 f = pix() + 0.5;
    int reach = int(k.x);
    float density = k.y;
    vec2 d = vec2(cos(k.z), sin(k.z));
    int t = int(floor(f.x * d.x + f.y * d.y));
    int row = int(floor(f.y * d.x - f.x * d.y));
    vec4 p = px(ivec2(f));
    color = p;
    for (int i = 1; i <= reach; i++) {
      vec2 q = f - d * float(i);
      ivec2 qi = ivec2(floor(q));
      if (q.x < 0.0 || q.y < 0.0 || qi.x >= int(size.x) || qi.y >= int(size.y)) break;
      vec4 c = s255(px(qi));
      if (luma(c.rgb) - luma(s255(px(ivec2(floor(q + d)))).rgb) <= 16.0) continue;
      uint start = wrap(t - i);
      uint r = wrap(row);
      if (noise(0x77696e64u, start, r, 0u) >= density) continue;
      float h = noise(0x77696e64u, start, r, 1u);
      float len = max(2.0, float(reach) * (0.1 + 0.9 * h * h));
      if (float(i) > len) continue;
      float fe = clamp((len - float(i)) / (0.6 * len), 0.0, 1.0);
      float w = fe * fe * (3.0 - 2.0 * fe);
      c = (c + s255(px(ivec2(floor(q - d)))) + s255(px(ivec2(floor(q - 2.0 * d))))) / 3.0;
      vec4 a = s255(p);
      color = out255(vec4(byte(a.r + (c.r - a.r) * w), byte(a.g + (c.g - a.g) * w), byte(a.b + (c.b - a.b) * w), byte(a.a + (c.a - a.a) * w)));
      break;
    }
  }`,

  findEdges: `void main() {
    ivec2 o = ivec2(pix());
    vec4 v[9];
    for (int j = 0; j < 3; j++) for (int i = 0; i < 3; i++) v[j * 3 + i] = s255(px(o + ivec2(i - 1, j - 1)));
    vec3 gx = (v[2].rgb + 2.0 * v[5].rgb + v[8].rgb) - (v[0].rgb + 2.0 * v[3].rgb + v[6].rgb);
    vec3 gy = (v[6].rgb + 2.0 * v[7].rgb + v[8].rgb) - (v[0].rgb + 2.0 * v[1].rgb + v[2].rgb);
    vec3 e = sqrt(gx * gx + gy * gy);
    color = out255(vec4(byte(255.0 - e.r), byte(255.0 - e.g), byte(255.0 - e.b), v[4].a));
  }`,

  // k.x: mode (0 normal, 1 darken only, 2 lighten only).
  diffuse: `void main() {
    ivec2 o = ivec2(pix());
    int dx = int(noise(0x64696666u, uint(o.x), uint(o.y), 1u) * 3.0) - 1;
    int dy = int(noise(0x64696666u, uint(o.x), uint(o.y), 2u) * 3.0) - 1;
    vec4 p = px(o);
    vec4 n = px(o + ivec2(dx, dy));
    vec4 a = s255(p);
    vec4 b = s255(n);
    bool solid = b.a > 0.0 || a.a == 0.0;
    int mode = int(k.x);
    bool take = mode == 1 ? solid && luma(b.rgb) < luma(a.rgb) : mode == 2 ? solid && luma(b.rgb) > luma(a.rgb) : true;
    color = take ? n : p;
  }`,

  // k: count, offset %, fill; k2.rgb: foreground; k3.rgb: background.
  tiles: `void main() {
    vec2 f = pix() + 0.5;
    float sz = max(1.0, min(size.x, size.y) / clamp(k.x, 1.0, 99.0));
    float reach = clamp(k.y, 0.0, 100.0) / 100.0 * sz;
    ivec2 g0 = ivec2(floor(f / sz));
    bool hit = false;
    ivec2 order = ivec2(-1);
    vec2 off = vec2(0.0);
    for (int dy = -1; dy <= 1; dy++) {
      for (int dx = -1; dx <= 1; dx++) {
        ivec2 c = g0 + ivec2(dx, dy);
        if (c.x < 0 || c.y < 0 || float(c.x) * sz >= size.x || float(c.y) * sz >= size.y) continue;
        vec2 sh = vec2((cellHash(c, 31u) * 2.0 - 1.0) * reach, (cellHash(c, 32u) * 2.0 - 1.0) * reach);
        vec2 uv = f - sh - vec2(c) * sz;
        if (uv.x >= 0.0 && uv.y >= 0.0 && uv.x < sz && uv.y < sz && (!hit || c.y > order.y || (c.y == order.y && c.x > order.x))) {
          hit = true;
          order = c;
          off = sh;
        }
      }
    }
    ivec2 o = ivec2(pix());
    int fill = int(k.z);
    if (hit) color = px(ivec2(floor(f - off)));
    else if (fill == 0) color = out255(vec4(k3.rgb, 255.0));
    else if (fill == 1) color = out255(vec4(k2.rgb, 255.0));
    else if (fill == 2) { vec4 a = s255(px(o)); color = out255(vec4(255.0 - a.rgb, a.a)); }
    else color = px(o);
  }`,

  solarize: `void main() {
    vec4 a = s255(px(ivec2(pix())));
    color = out255(vec4(a.r > 127.0 ? 255.0 - a.r : a.r, a.g > 127.0 ? 255.0 - a.g : a.g, a.b > 127.0 ? 255.0 - a.b : a.b, a.a));
  }`,

  // k: angle (degrees), height, amount %.
  emboss: `void main() {
    ivec2 o = ivec2(pix());
    float an = radians(k.x);
    float h = max(1.0, k.y);
    ivec2 d = ivec2(int(round(cos(an) * h)), int(round(-sin(an) * h)));
    vec4 a = s255(px(o + d));
    vec4 b = s255(px(o - d));
    float m = k.z / 100.0;
    color = out255(vec4(byte(128.0 + m * (a.r - b.r)), byte(128.0 + m * (a.g - b.g)), byte(128.0 + m * (a.b - b.b)), s255(px(o)).a));
  }`,

  // Image > Delete color. k: colour, tolerance; k2.x > 0: aux holds the selection.
  deleteColor: `void main() {
    ivec2 o = ivec2(pix());
    vec4 a = s255(px(o));
    if (a.a == 0.0) { color = vec4(0.0); return; }
    vec3 d = abs(a.rgb - k.rgb);
    float diff = max(max(d.r, d.g), d.b);
    float cut = diff <= k.w ? 1.0 : 1.0 - (diff - k.w) / max(1.0, k.w * 0.25);
    cut = max(cut, 0.0);
    if (k2.x > 0.5) cut *= auxPx(o).a;
    color = out255(vec4(a.rgb, floor(a.a * (1.0 - cut) + 0.5)));
  }`,
}

interface Target {
  tex: WebGLTexture
  fbo: WebGLFramebuffer
  w: number
  h: number
  half: boolean
}

interface Prog {
  program: WebGLProgram
  u: Record<string, WebGLUniformLocation | null>
}

interface Engine {
  canvas: HTMLCanvasElement
  gl: WebGL2RenderingContext
  max: number
  half: boolean
  programs: Map<string, Prog>
  source: WebGLTexture
  extra: WebGLTexture
  pool: Target[]
}

/** A texture to read in a pass: the uploaded source, the extra input or a target. */
interface Input {
  tex: WebGLTexture
  w: number
  h: number
}

let engine: Engine | null | undefined

function setup(): Engine | null {
  if (engine !== undefined) return engine
  engine = null
  const canvas = document.createElement('canvas')
  const gl = canvas.getContext('webgl2', { premultipliedAlpha: true, alpha: true, antialias: false, depth: false, stencil: false, preserveDrawingBuffer: true })
  if (!gl) return null
  const half = !!gl.getExtension('EXT_color_buffer_float')
  const buffer = gl.createBuffer()
  gl.bindBuffer(gl.ARRAY_BUFFER, buffer)
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW)
  gl.enableVertexAttribArray(0)
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)
  const texture = (): WebGLTexture => {
    const t = gl.createTexture()!
    gl.bindTexture(gl.TEXTURE_2D, t)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    return t
  }
  // Canvas pixels are premultiplied already: uploading them so is exact.
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true)
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false)
  gl.disable(gl.BLEND)
  canvas.addEventListener('webglcontextlost', (e) => {
    e.preventDefault()
    engine = undefined
  })
  engine = { canvas, gl, max: gl.getParameter(gl.MAX_TEXTURE_SIZE) as number, half, programs: new Map(), source: texture(), extra: texture(), pool: [] }
  return engine
}

function program(e: Engine, name: string): Prog {
  const known = e.programs.get(name)
  if (known) return known
  const { gl } = e
  const compile = (type: number, src: string): WebGLShader => {
    const s = gl.createShader(type)!
    gl.shaderSource(s, src)
    gl.compileShader(s)
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(`${name}: ${gl.getShaderInfoLog(s)}`)
    return s
  }
  const p = gl.createProgram()!
  gl.attachShader(p, compile(gl.VERTEX_SHADER, VERTEX))
  gl.attachShader(p, compile(gl.FRAGMENT_SHADER, COMMON + SHADERS[name]!))
  gl.bindAttribLocation(p, 0, 'p')
  gl.linkProgram(p)
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(`${name}: ${gl.getProgramInfoLog(p)}`)
  const u: Prog['u'] = {}
  for (const k of ['src', 'aux', 'size', 'auxSize', 'outSize', 'flipOut', 'k', 'k2', 'k3', 'seed']) u[k] = gl.getUniformLocation(p, k)
  const prog = { program: p, u }
  e.programs.set(name, prog)
  return prog
}

/** A render target from the pool (`half`: 16-bit float, for blur passes). */
function target(e: Engine, w: number, h: number, half = false): Target {
  const wantHalf = half && e.half
  const i = e.pool.findIndex((t) => t.w === w && t.h === h && t.half === wantHalf)
  if (i >= 0) return e.pool.splice(i, 1)[0]!
  const { gl } = e
  const tex = gl.createTexture()!
  gl.bindTexture(gl.TEXTURE_2D, tex)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
  if (wantHalf) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, w, h, 0, gl.RGBA, gl.HALF_FLOAT, null)
  else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null)
  const fbo = gl.createFramebuffer()!
  gl.bindFramebuffer(gl.FRAMEBUFFER, fbo)
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0)
  return { tex, fbo, w, h, half: wantHalf }
}

/** Targets a run is done with go back; the pool keeps a few, the rest are freed. */
function giveBack(e: Engine, used: Target[]): void {
  e.pool.push(...used)
  while (e.pool.length > 4) {
    const t = e.pool.shift()!
    e.gl.deleteTexture(t.tex)
    e.gl.deleteFramebuffer(t.fbo)
  }
}

interface Uniforms {
  k?: number[]
  k2?: number[]
  k3?: number[]
  seed?: number
}

/** One full-screen pass of `name` reading `src` (and `aux`) into `out`, or into the canvas when null. */
function pass(e: Engine, name: string, src: Input, out: Target | null, w: number, h: number, u: Uniforms = {}, aux?: Input): void {
  const { gl } = e
  const p = program(e, name)
  gl.useProgram(p.program)
  if (out) gl.bindFramebuffer(gl.FRAMEBUFFER, out.fbo)
  else {
    gl.bindFramebuffer(gl.FRAMEBUFFER, null)
    if (e.canvas.width !== w || e.canvas.height !== h) {
      e.canvas.width = w
      e.canvas.height = h
    }
  }
  gl.viewport(0, 0, w, h)
  gl.activeTexture(gl.TEXTURE0)
  gl.bindTexture(gl.TEXTURE_2D, src.tex)
  gl.uniform1i(p.u.src!, 0)
  gl.uniform2f(p.u.size!, src.w, src.h)
  gl.activeTexture(gl.TEXTURE1)
  gl.bindTexture(gl.TEXTURE_2D, (aux ?? src).tex)
  gl.uniform1i(p.u.aux!, 1)
  gl.uniform2f(p.u.auxSize!, (aux ?? src).w, (aux ?? src).h)
  gl.uniform2f(p.u.outSize!, w, h)
  gl.uniform1i(p.u.flipOut!, out ? 0 : 1)
  const v = (a?: number[]): [number, number, number, number] => [a?.[0] ?? 0, a?.[1] ?? 0, a?.[2] ?? 0, a?.[3] ?? 0]
  gl.uniform4f(p.u.k!, ...v(u.k))
  gl.uniform4f(p.u.k2!, ...v(u.k2))
  gl.uniform4f(p.u.k3!, ...v(u.k3))
  gl.uniform1ui(p.u.seed!, (u.seed ?? 0) >>> 0)
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  gl.activeTexture(gl.TEXTURE0)
}

/** Gaussian blur of `src` (sigma in pixels) into `out` (null: the canvas). */
function gaussian(e: Engine, src: Input, sigma: number, out: Target | null, used: Target[]): void {
  const W = src.w
  const H = src.h
  if (!(sigma > 0)) return pass(e, 'copy', src, out, W, H)
  // Halve until the kernel is small; each halving is a 2x2 box.
  let cur: Input = src
  let s = 1
  while (sigma / s > 6 && Math.min(cur.w, cur.h) > 16) {
    const t = target(e, Math.ceil(cur.w / 2), Math.ceil(cur.h / 2), true)
    used.push(t)
    pass(e, 'halve', cur, t, t.w, t.h)
    cur = t
    s *= 2
  }
  // What the halvings blurred already is taken off the kernel.
  const level = Math.sqrt(Math.max(0.09, sigma * sigma - (s * s - 1) / 12)) / s
  const r = Math.max(1, Math.min(64, Math.ceil(level * 3)))
  const a = target(e, cur.w, cur.h, true)
  used.push(a)
  pass(e, 'blur', cur, a, a.w, a.h, { k: [1, 0, level, r] })
  if (s === 1) return pass(e, 'blur', a, out, W, H, { k: [0, 1, level, r] })
  const b = target(e, cur.w, cur.h, true)
  used.push(b)
  pass(e, 'blur', a, b, b.w, b.h, { k: [0, 1, level, r] })
  pass(e, 'upscale', b, out, W, H)
}

function num(f: EditorFilter, key: string, fallback = 0): number {
  const v = (f as unknown as Record<string, unknown>)[key]
  return typeof v === 'number' && Number.isFinite(v) ? v : typeof v === 'boolean' ? (v ? 1 : 0) : fallback
}

/** Runs `f` over the uploaded source; the result ends in the engine's canvas. */
function render(e: Engine, f: EditorFilter, src: Input): void {
  const W = src.w
  const H = src.h
  const used: Target[] = []
  try {
    switch (f.kind) {
      case 'gaussianBlur':
        return gaussian(e, src, num(f, 'radius'), null, used)
      case 'motionBlur': {
        const d = num(f, 'distance')
        if (!(d > 0)) return pass(e, 'copy', src, null, W, H)
        const a = (num(f, 'angle') * Math.PI) / 180
        const dir = [Math.cos(a), Math.sin(a)]
        const n = Math.ceil(d) + 1
        if (n <= 64) return pass(e, 'line', src, null, W, H, { k: [dir[0]!, dir[1]!, n, d / (n - 1)] })
        // N samples as a x b: a pass of a neighbours, then b of those a apart.
        const na = Math.ceil(Math.sqrt(n))
        const nb = Math.ceil(n / na)
        const step = d / (na * nb - 1)
        const t = target(e, W, H, true)
        used.push(t)
        pass(e, 'line', src, t, W, H, { k: [dir[0]!, dir[1]!, na, step] })
        return pass(e, 'line', t, null, W, H, { k: [dir[0]!, dir[1]!, nb, step * na] })
      }
      case 'pixelate': {
        const cell = Math.min(Math.max(1, Math.round(num(f, 'cell', 1))), Math.max(W, H))
        if (cell <= 1) return pass(e, 'copy', src, null, W, H)
        const cw = Math.ceil(W / cell)
        const ch = Math.ceil(H / cell)
        const rows = target(e, cw, H, true)
        const cells = target(e, cw, ch, true)
        used.push(rows, cells)
        pass(e, 'cellRows', src, rows, cw, H, { k: [cell] })
        pass(e, 'cellCols', rows, cells, cw, ch, { k: [cell] })
        return pass(e, 'cellOut', cells, null, W, H, { k: [cell] })
      }
      case 'sharpen': {
        const b = target(e, W, H)
        used.push(b)
        gaussian(e, src, num(f, 'radius'), b, used)
        return pass(e, 'sharpen', src, null, W, H, { k: [num(f, 'amount')] }, b)
      }
      case 'twirl':
        return pass(e, 'twirl', src, null, W, H, { k: [(num(f, 'angle') * Math.PI) / 180, num(f, 'radius')] })
      case 'spherize':
        return pass(e, 'spherize', src, null, W, H, { k: [num(f, 'amount'), num(f, 'radius', 1)] })
      case 'addNoise':
        return pass(e, 'addNoise', src, null, W, H, { k: [num(f, 'amount'), num(f, 'mono')], seed: num(f, 'seed') })
      case 'crystallize':
      case 'pointillize': {
        const cell = Math.round(num(f, 'cell', 1))
        if (cell <= 1) return pass(e, 'copy', src, null, W, H)
        return pass(e, f.kind, src, null, W, H, { k: [cell] })
      }
      case 'mezzotint':
        return pass(e, 'mezzotint', src, null, W, H, { k: [num(f, 'amount')] })
      case 'fragment': {
        const d = Math.round(num(f, 'distance'))
        return pass(e, d > 0 ? 'fragment' : 'copy', src, null, W, H, { k: [d] })
      }
      case 'wind': {
        const strength = num(f, 'strength')
        if (Math.round(strength) < 1) return pass(e, 'copy', src, null, W, H)
        return pass(e, 'wind', src, null, W, H, { k: [Math.round(strength), num(f, 'frequency', 50) / 100, (num(f, 'angle') * Math.PI) / 180] })
      }
      case 'findEdges':
      case 'solarize':
        return pass(e, f.kind, src, null, W, H)
      case 'diffuse':
        return pass(e, 'diffuse', src, null, W, H, { k: [num(f, 'mode')] })
      case 'tiles': {
        const v = f as unknown as Record<string, unknown>
        const fg = Array.isArray(v.foreground) ? (v.foreground as number[]) : [0, 0, 0]
        const bg = Array.isArray(v.background) ? (v.background as number[]) : [255, 255, 255]
        return pass(e, 'tiles', src, null, W, H, { k: [num(f, 'count', 10), num(f, 'offset', 10), num(f, 'fill')], k2: fg, k3: bg })
      }
      case 'emboss':
        return pass(e, 'emboss', src, null, W, H, { k: [num(f, 'angle'), num(f, 'height', 1), num(f, 'amount', 100)] })
      default:
        throw new Error(`no GPU filter ${f.kind}`)
    }
  } finally {
    giveBack(e, used)
  }
}

function upload(e: Engine, tex: WebGLTexture, src: HTMLCanvasElement): Input {
  const { gl } = e
  gl.bindTexture(gl.TEXTURE_2D, tex)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, src)
  return { tex, w: src.width, h: src.height }
}

function drawOut(e: Engine, out: HTMLCanvasElement): boolean {
  const o = out.getContext('2d')
  if (!o) return false
  o.save()
  o.setTransform(1, 0, 0, 1, 0, 0)
  o.globalAlpha = 1
  o.globalCompositeOperation = 'copy'
  o.drawImage(e.canvas, 0, 0)
  o.restore()
  return true
}

/**
 * Draws `src` filtered by `f` into `out` (same size, replaced). False when
 * WebGL2 is missing, the picture is too big for a texture, or the filter is
 * not one of these: the caller falls back to Rust.
 */
export function filterInto(out: HTMLCanvasElement, src: HTMLCanvasElement, f: EditorFilter, inputKey?: string): boolean {
  // Camera Raw lives only here (no Rust twin); `inputKey` lets it keep its blurs between slider steps.
  if ((f.kind as string) === 'cameraRaw') return rawDevelopInto(out, src, f as unknown as Record<string, unknown>, inputKey)
  if ((f.kind as string) === 'glitchery') return glitchInto(out, src, f as unknown as Record<string, unknown>)
  if (GPU_KINDS.has(f.kind)) return adjustInto(out, src, f)
  if (!KINDS.has(f.kind)) return false
  const e = setup()
  if (!e || src.width > e.max || src.height > e.max || src.width < 1 || src.height < 1) return false
  try {
    render(e, f, upload(e, e.source, src))
    return drawOut(e, out)
  } catch (err) {
    console.error('GPU filter failed', err)
    return false
  }
}

/**
 * Image > Delete color on the GPU: `src` (a layer) with every pixel within
 * `tolerance` of `color` erased, into `out`. `selection` (optional, the
 * layer's size) limits it by its alpha.
 */
export function deleteColorInto(out: HTMLCanvasElement, src: HTMLCanvasElement, color: [number, number, number], tolerance: number, selection: HTMLCanvasElement | null): boolean {
  const e = setup()
  if (!e || src.width > e.max || src.height > e.max) return false
  try {
    const input = upload(e, e.source, src)
    const sel = selection ? upload(e, e.extra, selection) : undefined
    pass(e, 'deleteColor', input, null, input.w, input.h, { k: [...color, tolerance], k2: [sel ? 1 : 0] }, sel)
    return drawOut(e, out)
  } catch (err) {
    console.error('GPU delete color failed', err)
    return false
  }
}

/**
 * `layer` (premultiplied, `acc`'s size) blended onto `acc` in place with the
 * custom mode `id` of blend.ts. False when WebGL2 is missing or the picture
 * is too big: the caller blends on the CPU.
 */
export function blendInto(acc: HTMLCanvasElement, layer: HTMLCanvasElement, id: number): boolean {
  const e = setup()
  if (!e || acc.width > e.max || acc.height > e.max || acc.width < 1 || acc.height < 1) return false
  try {
    const back = upload(e, e.source, acc)
    const top = upload(e, e.extra, layer)
    pass(e, 'blend', back, null, back.w, back.h, { k: [id] }, top)
    return drawOut(e, acc)
  } catch (err) {
    console.error('GPU blend failed', err)
    return false
  }
}

/** A 256 x 1 straight-RGBA lookup table in the extra texture. */
function uploadLut(e: Engine, lut: Uint8Array | Uint8ClampedArray): Input {
  const { gl } = e
  gl.bindTexture(gl.TEXTURE_2D, e.extra)
  // The table is straight colour: premultiplying it would darken the map.
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false)
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 256, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, lut instanceof Uint8Array ? lut : new Uint8Array(lut.buffer, lut.byteOffset, lut.byteLength))
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true)
  return { tex: e.extra, w: 256, h: 1 }
}

function lutPass(out: HTMLCanvasElement, src: HTMLCanvasElement, name: string, lut: Uint8Array | Uint8ClampedArray, u: Uniforms): boolean {
  const e = setup()
  if (!e || src.width > e.max || src.height > e.max || src.width < 1 || src.height < 1 || lut.length !== 1024) return false
  try {
    const input = upload(e, e.source, src)
    pass(e, name, input, null, input.w, input.h, u, uploadLut(e, lut))
    return drawOut(e, out)
  } catch (err) {
    console.error(`GPU ${name} failed`, err)
    return false
  }
}

/**
 * `src` shown in sRGB from a colour profile (`tables`: three arrays of 256
 * values 0..255, `matrix`: 3 x 3 row-major in linear light) into `out`, which
 * may be `src`. For WebKit, where the Canvas 2D filter of colorspace.ts does
 * nothing. False when WebGL2 is missing or the picture is too big.
 */
export function colorSpaceInto(out: HTMLCanvasElement, src: HTMLCanvasElement, tables: number[][], matrix: number[]): boolean {
  const lut = new Uint8Array(1024)
  for (let i = 0; i < 256; i++) {
    for (let c = 0; c < 3; c++) lut[i * 4 + c] = Math.round(tables[c]?.[i] ?? i)
    lut[i * 4 + 3] = 255
  }
  const m = matrix
  return lutPass(out, src, 'colorSpace', lut, { k: [m[0]!, m[1]!, m[2]!], k2: [m[3]!, m[4]!, m[5]!], k3: [m[6]!, m[7]!, m[8]!] })
}

/**
 * `src` through a gradient map (`lut`: 256 straight RGBA entries, already
 * reversed if the map is) into `out`, which may be `src`. For WebKit, where
 * composite.ts's SVG filter does nothing. False as colorSpaceInto.
 */
export function gradientMapInto(out: HTMLCanvasElement, src: HTMLCanvasElement, lut: Uint8Array | Uint8ClampedArray): boolean {
  return lutPass(out, src, 'gradientMap', lut, {})
}
