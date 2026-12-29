// Filter > Glitchery on the GPU (WebGL2, no Rust twin, like Camera Raw).
//
// The stages, each skipped while its knobs are at rest:
//   resolution -> mosh -> tear -> sort -> color -> codec -> bytes -> signal -> output
// Everything between the first and the last runs at the reduced size, so a
// picture cut to 300 px gets blocks and tears of a 300 px file.
//
// The codec is a real one: the picture is split into blocks of brightness and
// (smaller) colour, each goes through a DCT, is divided by the encoder's
// table, rounded, multiplied by the decoder's and turned back. The damage of
// the stream comes from glitchery.ts as two small textures, a texel per block.

import { GLITCH_BLOCKS, GLITCH_KNOBS, GLITCH_MOSH_BLOCKS, GLITCH_SECTIONS, glitchDefaults, glitchEffective, glitchIsIdentity, glitchPreset, glitchSize, glitchValues, newSeed, quantTables, walkStream } from './glitchery'
import { OFF_KEY, offSet, type KnobValues, type PanelEffect } from './paneleffect'

type Gl = WebGL2RenderingContext

const VERTEX = `#version 300 es
in vec2 p;
void main() { gl_Position = vec4(p, 0.0, 1.0); }`

// Rows go down from the top, in the textures too; only the last pass, into the
// canvas, is flipped. Colour is premultiplied throughout.
const HEAD = `#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
out vec4 color;
uniform sampler2D t, t2, from, shift, table;
uniform ivec2 size;     // of the picture being damaged
uniform ivec2 full;     // of the document
uniform int N, C;       // block side, pixels per colour sample
uniform int plane;      // 0 brightness, 1 colour
uniform bool damaged;
${GLITCH_KNOBS.map((k) => `uniform float u_${k.key};`).join('\n')}
const float PI = 3.14159265;
const vec3 LUMA = vec3(0.299, 0.587, 0.114);

uvec3 pcg(uvec3 v) {
  v = v * 1664525u + 1013904223u;
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  v ^= v >> 16u;
  v.x += v.y * v.z; v.y += v.z * v.x; v.z += v.x * v.y;
  return v;
}
// Three random numbers for a place; every use has its own salt.
vec3 h3(ivec2 p, int salt) {
  return vec3(pcg(uvec3(uint(p.x + 32768), uint(p.y + 32768), uint(salt * 8192 + int(u_seed)))) >> 8u) / 16777216.0;
}
float patches(vec2 p, int salt) {
  ivec2 i = ivec2(floor(p));
  vec2 f = fract(p);
  f = f * f * (3.0 - 2.0 * f);
  float a = mix(h3(i, salt).x, h3(i + ivec2(1, 0), salt).x, f.x);
  float b = mix(h3(i + ivec2(0, 1), salt).x, h3(i + ivec2(1, 1), salt).x, f.x);
  // Stretched to fill 0..1 evenly enough to be a share.
  return clamp((mix(a, b, f.y) - 0.5) * 1.7 + 0.5, 0.0, 1.0);
}
vec4 at(ivec2 p) { return texelFetch(t, clamp(p, ivec2(0), size - 1), 0); }
int wrapped(int x, int n) { return ((x % n) + n) % n; }
vec3 toYcc(vec3 c) {
  float y = dot(c, LUMA);
  return vec3(y, (c.b - y) * 0.564334, (c.r - y) * 0.713267);
}
vec3 toRgb(vec3 y) {
  return vec3(y.x + 1.402 * y.z, y.x - 0.344136 * y.y - 0.714136 * y.z, y.x + 1.772 * y.y);
}
vec4 bounded(vec3 rgb, float a) { return vec4(clamp(rgb, 0.0, a), a); }
`

const PASSES: Record<string, string> = {
  // The document cut to `size`.
  down: `void main() {
    vec2 uv = gl_FragCoord.xy / vec2(size);
    if (u_resDown > 0.5) { color = texelFetch(t, min(ivec2(uv * vec2(full)), full - 1), 0); return; }
    float ratio = float(full.x) / float(size.x);
    float lod = max(0.0, log2(ratio) - 1.0);
    vec2 d = 0.25 / vec2(size);
    color = 0.25 * (textureLod(t, uv + d, lod) + textureLod(t, uv - d, lod)
      + textureLod(t, uv + vec2(d.x, -d.y), lod) + textureLod(t, uv + vec2(-d.x, d.y), lod));
  }`,

  // Frames that carry on moving over a picture that never got refreshed: each
  // block keeps pulling its pixels along its own way, a step per frame.
  mosh: `uniform float block;
  void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    vec2 pos = vec2(P) + 0.5;
    float clump = mix(block, max(block, 0.5 * float(max(size.x, size.y))), pow(u_moshClump * 0.01, 2.0));
    int frames = int(u_moshFrames);
    bool moved = false;
    for (int i = 0; i < frames; i++) {
      ivec2 b = ivec2(floor(pos / block));
      if (patches((vec2(b) + 0.5) * block / clump, 11) >= u_mosh * 0.01001) break;
      // Neighbours move nearly alike, as things do: else the picture turns to crumbs.
      float a = radians(u_moshAngle) + (patches(vec2(b) * block / (clump * 1.5) + 7.0, 12) - 0.5) * u_moshTurn * 0.01 * 3.0 * PI + (h3(b, 14).x - 0.5) * 0.25;
      float reach = 0.3 + 1.2 * patches(vec2(b) * block / clump + 3.0, 13) + 0.25 * h3(b, 13).x;
      pos -= vec2(cos(a), -sin(a)) * reach * u_moshDist / float(frames);
      moved = true;
    }
    vec4 c = at(ivec2(floor(pos)));
    if (moved && u_moshResidual > 0.0) {
      // What the next frame would have added: the outlines of the real picture.
      vec3 o = at(P).rgb, s = vec3(0.0);
      for (int i = 0; i < 8; i++) {
        float a = float(i) * PI / 4.0;
        s += at(P + ivec2(round(vec2(cos(a), sin(a)) * 3.0))).rgb;
      }
      c.rgb += (o - s / 8.0) * u_moshResidual * 0.02;
    }
    color = bounded(c.rgb, c.a);
  }`,

  tear: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    bool turned = u_tearDir > 0.5;
    ivec2 S = turned ? size.yx : size;
    ivec2 p = turned ? P.yx : P;
    if (u_swap > 0.0) {
      for (int l = 0; l < 3; l++) {
        ivec2 cell = max(ivec2(2), ivec2(u_swapSize * vec2(2.0, 1.0) / float(l + 1)));
        ivec2 c = p / cell;
        if (h3(c, 21 + l).x < u_swap * 0.005 * (0.3 + 1.4 * patches(vec2(c) * 0.3, 24 + l))) {
          p += ivec2(round((h3(c, 31 + l).xy - 0.5) * vec2(10.0, 14.0))) * cell;
          p = ivec2(wrapped(p.x, S.x), wrapped(p.y, S.y));
        }
      }
    }
    if (u_stutter > 0.0) {
      int band = p.y / max(2, int(u_stutterSize * 1.5));
      vec3 h = h3(ivec2(band, 0), 41);
      if (h.x < u_stutter * 0.008) {
        int start = int(h.y * 0.9 * float(S.x));
        int piece = max(1, int(u_stutterSize * (0.3 + 1.4 * h.z)));
        if (p.x > start) p.x = start + (p.x - start) % piece;
      }
    }
    if (u_tear > 0.0) {
      float by = 0.0;
      for (int l = 0; l < 3; l++) {
        float tall = max(1.0, u_tearSize * (l == 0 ? 1.0 : l == 1 ? 0.37 : 2.3));
        ivec2 band = ivec2(int(floor(float(p.y) / tall + h3(ivec2(l, 0), 51).x)), l);
        vec3 h = h3(band, 52);
        if (h.x < u_tear * 0.006) by += (h.y - 0.5) * 2.0 * u_tearShift * 0.01 * float(S.x);
      }
      p.x -= int(round(by));
      if (u_tearEdge < 0.5) p.x = wrapped(p.x, S.x);
      else if (u_tearEdge > 1.5 && (p.x < 0 || p.x >= S.x)) { color = vec4(0.0); return; }
    }
    color = at(turned ? p.yx : p);
  }`,

  // Pixels put in order of brightness along a line. A stretch is read at up to
  // 48 places, the same ones for all its pixels, so they agree on the order.
  sort: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    color = at(P);
    bool upright = u_sortDir > 1.5;
    bool back = int(u_sortDir) % 2 == 1;
    int k = upright ? P.y : P.x, line = upright ? P.x : P.y, end = upright ? size.y : size.x;
    int L = int(u_sortLength);
    int off = int(h3(ivec2(line, 0), 61).x * float(L));
    int cell = (k + off) / L;
    if (h3(ivec2(line, cell), 62).x >= u_sort * 0.01001) return;
    int start = cell * L - off;
    int n = min(48, L);
    float stride = float(L) / float(n);
    float lum[48];
    float low = min(u_sortLow, u_sortHigh) * 0.01, high = max(u_sortLow, u_sortHigh) * 0.01;
    for (int j = 0; j < n; j++) {
      int q = start + int((float(j) + 0.5) * stride);
      vec4 c = texelFetch(t, clamp(upright ? ivec2(line, q) : ivec2(q, line), ivec2(0), size - 1), 0);
      float y = dot(c.rgb, LUMA);
      lum[j] = q < 0 || q >= end || y < low || y > high || c.a == 0.0 ? -1.0 : y;
    }
    float place = float(k - start) / stride;
    int g = clamp(int(place), 0, n - 1);
    if (lum[g] < 0.0) return;
    int a = g, b = g;
    for (int j = 0; j < n; j++) { if (a > 0 && lum[a - 1] >= 0.0) a--; else break; }
    for (int j = 0; j < n; j++) { if (b < n - 1 && lum[b + 1] >= 0.0) b++; else break; }
    float share = clamp((place - float(a)) / float(b - a + 1), 0.0, 1.0);
    if (back) share = 1.0 - share;
    float want = share * float(b - a + 1);
    float lo = low, hi = high;
    for (int i = 0; i < 8; i++) {
      float mid = 0.5 * (lo + hi), count = 0.0;
      for (int j = a; j <= b; j++) count += step(lum[j], mid);
      if (count < want) lo = mid; else hi = mid;
    }
    int best = g;
    float near = 9.0;
    for (int j = a; j <= b; j++) { float d = abs(lum[j] - hi); if (d < near) { near = d; best = j; } }
    int q = start + int((float(best) + 0.5) * stride);
    color = at(upright ? ivec2(line, q) : ivec2(q, line));
  }`,

  color: `vec3 S(ivec2 p) {
    if (u_split == 0.0) return at(p).rgb;
    float a = radians(u_splitAngle);
    ivec2 d = ivec2(round(vec2(cos(a), -sin(a)) * u_split));
    return vec3(at(p + d).r, at(p).g, at(p - d).b);
  }
  void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    float alpha = at(P).a;
    vec3 y = toYcc(S(P));
    ivec2 cp = P - ivec2(u_chromaX, u_chromaY);
    if (u_bleed > 0.0) {
      vec2 s = vec2(0.0);
      float w = 0.0;
      for (int j = 0; j < 16; j++) {
        float g = 1.0 - float(j) / 16.0;
        s += toYcc(S(cp - ivec2(round(float(j) * u_bleed / 16.0), 0))).yz * g;
        w += g;
      }
      y.yz = s / w;
    } else if (cp != P) y.yz = toYcc(S(cp)).yz;
    float fry = u_fry * 0.01;
    if (fry > 0.0) {
      float n = dot(at(P + ivec2(2, 0)).rgb + at(P - ivec2(2, 0)).rgb + at(P + ivec2(0, 2)).rgb + at(P - ivec2(0, 2)).rgb, LUMA) * 0.25;
      y.x += (y.x - n) * fry * 3.0;
      y.x = (y.x - 0.5 * alpha) * (1.0 + fry * 1.2) + 0.5 * alpha;
    }
    float a = radians(u_hue);
    y.yz = mat2(cos(a), sin(a), -sin(a), cos(a)) * y.yz * max(0.0, 1.0 + u_saturation * 0.01) * (1.0 + 1.5 * fry);
    vec3 c = clamp(toRgb(y), 0.0, alpha);
    int o = int(u_channels);
    if (o == 1) c = c.rbg; else if (o == 2) c = c.grb; else if (o == 3) c = c.gbr; else if (o == 4) c = c.brg; else if (o == 5) c = c.bgr;
    color = vec4(c, alpha);
  }`,

  // ---- the codec: into planes, there and back ----
  planes: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    int M = N * C;
    ivec2 Q = plane == 0 ? P : P * C;
    if (damaged) Q = ivec2(texelFetch(from, Q / M, 0).xy) * M + Q % M;
    if (plane == 0) { color = vec4(toYcc(at(Q).rgb).x - 0.5, 0.0, 0.0, 1.0); return; }
    vec2 s = vec2(0.0);
    for (int y = 0; y < C; y++) for (int x = 0; x < C; x++) s += toYcc(at(Q + ivec2(x, y)).rgb).yz;
    color = vec4(s / float(C * C), 0.0, 1.0);
  }`,
  dctX: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    int u = P.x % N;
    vec2 s = vec2(0.0);
    for (int x = 0; x < N; x++) s += texelFetch(t, ivec2(P.x - u + x, P.y), 0).rg * cos(float((2 * x + 1) * u) * PI / float(2 * N));
    color = vec4(s * sqrt((u == 0 ? 1.0 : 2.0) / float(N)), 0.0, 1.0);
  }`,
  // The other half of the transform, then the file: divide, round, damage, multiply.
  dctY: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    ivec2 o = P % N, base = P - o, block = P / N;
    ivec2 unit = plane == 0 ? block / C : block;
    bool first = o == ivec2(0);
    vec4 off = damaged ? texelFetch(shift, unit, 0) : vec4(0.0);
    float mess = damaged ? texelFetch(from, unit, 0).z : 0.0;
    float scale = float(N) / 8.0;
    if (off.a > 1.5) {
      // Nothing came for this block.
      vec2 dc = vec2(0.0);
      int fill = int(u_lostFill);
      if (fill == 1) dc = plane == 0 ? vec2(-0.5) : vec2(0.0);
      if (fill == 2) dc = vec2(-0.5);
      color = first ? vec4(dc * float(N), 0.0, 1.0) : vec4(0.0, 0.0, 0.0, 1.0);
      if (fill == 4) color.rg = (h3(P, 71 + plane).xy - 0.5) * scale * 6.0 / (1.0 + 0.5 * float(o.x + o.y) / scale);
      return;
    }
    ivec2 f = o;
    float sign = 1.0;
    if (mess > 0.0 && !first) {
      // The bits are read as other coefficients: the same mix-up until the damage ends.
      vec3 h = h3(o + ivec2(int(mess) * 64, 0), 72 + plane);
      f = (o + ivec2(h.xy * 4.0)) % N;
      if (f == ivec2(0)) f = o;
      if (h.z < 0.3) sign = -1.0; else if (h.z > 0.8) sign = 3.0;
    }
    vec2 s = vec2(0.0);
    for (int y = 0; y < N; y++) s += texelFetch(t, ivec2(base.x + f.x, base.y + y), 0).rg * cos(float((2 * y + 1) * f.y) * PI / float(2 * N));
    s *= sqrt((f.y == 0 ? 1.0 : 2.0) / float(N));
    vec4 enc = texelFetch(table, f * 8 / N, 0), dec = texelFetch(table, o * 8 / N, 0);
    float starve = u_starve > 0.0 ? exp2(u_starve * 0.05 * (patches(vec2(unit) * 0.13, 73) - 0.35)) : 1.0;
    float unitStep = scale / 255.0 * starve;
    s = floor(s / (unitStep * (plane == 0 ? enc.x : enc.z)) + 0.5) * unitStep * (plane == 0 ? dec.y : dec.w) * sign;
    if (!first) {
      s *= u_acGain;
      if (off.a > 0.5 && float(o.x + o.y) > (1.0 - u_detailLoss * 0.01) * float(2 * N - 2)) s = vec2(0.0);
    } else s += (plane == 0 ? off.xx : off.yz) * float(N);
    color = vec4(s, 0.0, 1.0);
  }`,
  idctY: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    int y = P.y % N;
    vec2 s = vec2(0.0);
    for (int v = 0; v < N; v++) s += texelFetch(t, ivec2(P.x, P.y - y + v), 0).rg * cos(float((2 * y + 1) * v) * PI / float(2 * N)) * (v == 0 ? 0.70710678 : 1.0);
    color = vec4(s * sqrt(2.0 / float(N)), 0.0, 1.0);
  }`,
  idctX: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    int x = P.x % N;
    vec2 s = vec2(0.0);
    for (int u = 0; u < N; u++) s += texelFetch(t, ivec2(P.x - x + u, P.y), 0).rg * cos(float((2 * x + 1) * u) * PI / float(2 * N)) * (u == 0 ? 0.70710678 : 1.0);
    color = vec4(s * sqrt(2.0 / float(N)), 0.0, 1.0);
  }`,
  // t: the picture (for its transparency), t2: brightness, table: colour.
  join: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    int M = N * C;
    ivec2 Q = damaged ? ivec2(texelFetch(from, P / M, 0).xy) * M + P % M : P;
    float a = at(Q).a;
    vec2 cc = u_chromaEdges > 0.5 ? texture(table, (vec2(P) + 0.5) / float(C) / vec2(textureSize(table, 0))).rg : texelFetch(table, P / C, 0).rg;
    vec3 c = toRgb(vec3(texelFetch(t2, P, 0).r + 0.5, cc));
    // The rounding of the maths itself must not wrap a clean white to black.
    if (u_overflow > 0.5) {
      vec3 over = step(vec3(0.02), max(-c, c - 1.0));
      c = mix(clamp(c, 0.0, 1.0), u_overflow < 1.5 ? fract(c) : 1.0 - abs(1.0 - mod(c, 2.0)), over);
    }
    color = bounded(c, a);
  }`,

  bytes: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    ivec2 band = ivec2(P.y / int(u_bytesBand), 0);
    if (h3(band, 81).x >= u_bytesArea * 0.01001) { color = at(P); return; }
    ivec2 p = P;
    p.x += int(round(u_skew * 0.02 * float(P.y)));
    if (P.y % 2 == 1) p.x += int(u_interlace);
    vec3 h = h3(band, 82);
    int lostBytes = h.x < u_byteSlip * 0.01 ? int(h.y * 240.0) + 1 : 0;
    vec4 c = at(ivec2(wrapped(p.x, size.x), p.y));
    if (lostBytes > 0) {
      // Three bytes a pixel: lose one and every colour is read as the next.
      vec3 o;
      for (int ch = 0; ch < 3; ch++) {
        int i = 3 * p.x + ch + lostBytes;
        o[ch] = at(ivec2(wrapped(i / 3, size.x), p.y))[i % 3 < 0 ? i % 3 + 3 : i % 3];
      }
      c.rgb = o;
    }
    ivec3 v = ivec3(round(c.a > 0.0 ? c.rgb / c.a * 255.0 : vec3(0.0)));
    v = clamp(v, 0, 255);
    int s = int(u_bitShift);
    if (s > 0) v = ((v << s) | (v >> (8 - s))) & 255;
    v ^= ivec3(int(u_xor));
    int n = int(u_bits);
    vec3 r = vec3(v) / 255.0;
    if (n < 8) r = vec3(v >> (8 - n)) / float((1 << n) - 1);
    color = bounded(r * c.a, c.a);
  }`,

  signal: `void main() {
    ivec2 P = ivec2(gl_FragCoord.xy);
    ivec2 p = P;
    float H = float(size.y);
    p.y = wrapped(p.y + int(round(u_roll * 0.01 * H)), size.y);
    if (u_wobble > 0.0) {
      float tall = 2.0 + pow(u_wobbleSize * 0.01, 2.0) * H * 0.5;
      p.x += int(round(u_wobble * ((patches(vec2(float(p.y) / tall, 0.5), 91) - 0.5) * 2.0 + 0.12 * (h3(ivec2(p.y, 0), 92).x - 0.5))));
    }
    vec4 c = at(p);
    if (u_ghost > 0.0) c.rgb += at(p - ivec2(u_ghostDist, 0)).rgb * u_ghost * 0.006 - c.rgb * u_ghost * 0.002;
    if (u_noise > 0.0) c.rgb += (h3(P / int(u_noiseSize), 93) - 0.5) * u_noise * 0.015 * c.a;
    if (u_dropouts > 0.0) {
      ivec2 row = ivec2(P.y / 2, 0);
      vec3 h = h3(row, 94);
      float piece = float(size.x) * (0.02 + 0.3 * h.y * h.y);
      vec3 g = h3(ivec2(int(float(P.x) / piece + h.z * 7.0), row.x), 95);
      if (g.x < u_dropouts * 0.0025) c.rgb = mix(c.rgb, vec3(g.y < 0.75 ? 1.0 : 0.0) * c.a, 0.55 + 0.45 * g.z);
    }
    if (u_roll > 0.0) c.rgb *= smoothstep(0.0, 0.05, min(float(p.y), H - float(p.y)) / H);
    if (u_scanlines > 0.0) c.rgb *= 1.0 - u_scanlines * 0.01 * (0.5 + 0.5 * cos(2.0 * PI * (float(P.y) + 0.5) / u_scanSize));
    color = bounded(c.rgb, c.a);
  }`,

  // t: the damaged picture, t2: the document's own.
  output: `float mixed(float b, float s, int m) {
    if (m == 1) return max(b, s);
    if (m == 2) return min(b, s);
    if (m == 3) return b + s - b * s;
    if (m == 4) return b * s;
    if (m == 5) return b < 0.5 ? 2.0 * b * s : 1.0 - 2.0 * (1.0 - b) * (1.0 - s);
    if (m == 6) return s < 0.5 ? 2.0 * b * s : 1.0 - 2.0 * (1.0 - b) * (1.0 - s);
    if (m == 7) return abs(b - s);
    if (m == 8) return b + s - 2.0 * b * s;
    return s;
  }
  void main() {
    ivec2 P = ivec2(gl_FragCoord.x, float(full.y) - gl_FragCoord.y);
    vec2 uv = (vec2(P) + 0.5) / vec2(full);
    ivec2 q = min(ivec2(uv * vec2(size)), size - 1);
    vec4 o = texelFetch(t2, P, 0);
    vec4 c = u_resUp > 0.5 && size != full ? texture(t, uv) : texelFetch(t, q, 0);
    vec3 b = o.a > 0.0 ? o.rgb / o.a : vec3(0.0), s = c.a > 0.0 ? c.rgb / c.a : vec3(0.0);
    int m = int(u_blend);
    if (m > 0 && o.a > 0.0) {
      vec3 yb = toYcc(b), ys = toYcc(s);
      if (m == 9) s = clamp(toRgb(vec3(yb.x, ys.yz)), 0.0, 1.0);
      else if (m == 10) s = clamp(toRgb(vec3(ys.x, yb.yz)), 0.0, 1.0);
      else s = vec3(mixed(b.r, s.r, m), mixed(b.g, s.g, m), mixed(b.b, s.b, m));
    }
    float w = u_opacity * 0.01;
    if (u_area < 100.0) {
      ivec2 cell = q / int(u_areaSize);
      float n = 0.5 * patches(vec2(cell) * 0.35, 101) + 0.5 * h3(cell, 102).x;
      if (n >= u_area * 0.01) w = 0.0;
    }
    if (u_tone > 0.5) {
      float y = dot(b, LUMA), r = u_toneRange * 0.01;
      if (u_tone < 1.5) w *= 1.0 - smoothstep(r - 0.08, r + 0.08, y);
      else if (u_tone < 2.5) w *= 1.0 - smoothstep(r * 0.5 - 0.06, r * 0.5 + 0.06, abs(y - 0.5));
      else w *= smoothstep(r - 0.08, r + 0.08, y);
    }
    color = mix(o, vec4(s * c.a, c.a), w);
  }`,
}

interface Program {
  prog: WebGLProgram
  at: (name: string) => WebGLUniformLocation | null
}

interface Target {
  tex: WebGLTexture
  fb: WebGLFramebuffer
  w: number
  h: number
  format: number
}

type Extra = { size: [number, number]; full: [number, number]; N?: number; C?: number; plane?: number; damaged?: boolean; block?: number }
type Inputs = Partial<Record<'t' | 't2' | 'from' | 'shift' | 'table', WebGLTexture>>
const UNITS = ['t', 't2', 'from', 'shift', 'table'] as const

class Engine {
  readonly canvas = document.createElement('canvas')
  private readonly programs = new Map<string, Program>()
  private spare: Target[] = []
  private readonly source: WebGLTexture
  private readonly tables: Record<'from' | 'shift' | 'table', WebGLTexture>
  private streamKey = ''
  readonly max: number

  constructor(readonly gl: Gl) {
    this.canvas = gl.canvas as HTMLCanvasElement
    this.max = gl.getParameter(gl.MAX_TEXTURE_SIZE) as number
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer())
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW)
    gl.enableVertexAttribArray(0)
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)
    gl.disable(gl.BLEND)
    gl.disable(gl.DITHER)
    this.source = this.texture(gl.LINEAR)
    this.tables = { from: this.texture(gl.NEAREST), shift: this.texture(gl.NEAREST), table: this.texture(gl.NEAREST) }
  }

  private texture(filter: number): WebGLTexture {
    const { gl } = this
    const tex = gl.createTexture()!
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, tex)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    return tex
  }

  /** Compiled when first needed: most pictures use a few of the stages. */
  private program(name: string): Program {
    const have = this.programs.get(name)
    if (have) return have
    const { gl } = this
    const prog = gl.createProgram()!
    for (const [type, code] of [[gl.VERTEX_SHADER, VERTEX], [gl.FRAGMENT_SHADER, HEAD + PASSES[name]!]] as const) {
      const s = gl.createShader(type)!
      gl.shaderSource(s, code)
      gl.compileShader(s)
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(`Glitchery, ${name}: ${gl.getShaderInfoLog(s)}`)
      gl.attachShader(prog, s)
    }
    gl.bindAttribLocation(prog, 0, 'p')
    gl.linkProgram(prog)
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(`Glitchery, ${name}: ${gl.getProgramInfoLog(prog)}`)
    const cache = new Map<string, WebGLUniformLocation | null>()
    const made: Program = {
      prog,
      at: (n) => {
        if (!cache.has(n)) cache.set(n, gl.getUniformLocation(prog, n))
        return cache.get(n)!
      },
    }
    this.programs.set(name, made)
    return made
  }

  private take(w: number, h: number, format: number): Target {
    const i = this.spare.findIndex((x) => x.w === w && x.h === h && x.format === format)
    if (i >= 0) return this.spare.splice(i, 1)[0]!
    const { gl } = this
    const tex = this.texture(gl.LINEAR)
    gl.texStorage2D(gl.TEXTURE_2D, 1, format, w, h)
    const fb = gl.createFramebuffer()!
    gl.bindFramebuffer(gl.FRAMEBUFFER, fb)
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0)
    return { tex, fb, w, h, format }
  }

  private give(...targets: Target[]): void {
    this.spare.push(...targets)
  }

  /** Frees the targets kept between two renders. */
  trim(keep = 0): void {
    for (const x of this.spare.splice(0, this.spare.length - keep)) {
      this.gl.deleteFramebuffer(x.fb)
      this.gl.deleteTexture(x.tex)
    }
  }

  private pass(name: string, v: KnobValues, out: Target | null, inputs: Inputs, x: Extra): void {
    const { gl } = this
    const p = this.program(name)
    gl.useProgram(p.prog)
    UNITS.forEach((unit, i) => {
      gl.activeTexture(gl.TEXTURE0 + i)
      gl.bindTexture(gl.TEXTURE_2D, inputs[unit] ?? null)
      gl.uniform1i(p.at(unit), i)
    })
    for (const k of GLITCH_KNOBS) gl.uniform1f(p.at(`u_${k.key}`), v[k.key]!)
    gl.uniform2i(p.at('size'), ...x.size)
    gl.uniform2i(p.at('full'), ...x.full)
    gl.uniform1i(p.at('N'), x.N ?? 8)
    gl.uniform1i(p.at('C'), x.C ?? 1)
    gl.uniform1i(p.at('plane'), x.plane ?? 0)
    gl.uniform1i(p.at('damaged'), x.damaged ? 1 : 0)
    gl.uniform1f(p.at('block'), x.block ?? 16)
    gl.bindFramebuffer(gl.FRAMEBUFFER, out?.fb ?? null)
    gl.viewport(0, 0, out?.w ?? x.full[0], out?.h ?? x.full[1])
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  }

  private data(which: 'from' | 'shift' | 'table', w: number, h: number, values: Float32Array): void {
    const { gl } = this
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, this.tables[which])
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, w, h, 0, gl.RGBA, gl.FLOAT, values)
  }

  private codec(v: KnobValues, input: WebGLTexture, out: Target, x: Extra): void {
    const { gl } = this
    const N = GLITCH_BLOCKS[v.blockSize!]!
    // Padded to whole units, as an encoder does; one that no longer fits a texture takes finer colour.
    let C = 2 ** v.chroma!
    const padded = (n: number): number => Math.ceil(n / (N * C)) * N * C
    while (C > 1 && Math.max(padded(x.size[0]), padded(x.size[1])) > this.max) C /= 2
    const [W, H] = [padded(x.size[0]), padded(x.size[1])]
    const damaged = v.corruption! > 0
    if (damaged) {
      const keys = GLITCH_SECTIONS.find((s) => s.id === 'corruption')!.knobs.map((k) => v[k.key])
      const key = JSON.stringify([W, H, N, C, v.seed, keys])
      if (key !== this.streamKey) {
        const d = walkStream(v, W / (N * C), H / (N * C))
        this.data('from', d.cols, d.rows, d.from)
        this.data('shift', d.cols, d.rows, d.shift)
        this.streamKey = key
      }
    }
    this.data('table', 8, 8, quantTables(v))
    const { from, shift, table } = this.tables
    const planes = [0, 1].map((plane) => {
      const [w, h, format] = plane === 0 ? [W, H, gl.R16F] : [W / C, H / C, gl.RG16F]
      const e: Extra = { ...x, N, C, plane, damaged }
      let a = this.take(w, h, format)
      let b = this.take(w, h, format)
      this.pass('planes', v, a, { t: input, from }, e)
      for (const step of ['dctX', 'dctY', 'idctY', 'idctX']) {
        this.pass(step, v, b, step === 'dctY' ? { t: a.tex, from, shift, table } : { t: a.tex }, e)
        ;[a, b] = [b, a]
      }
      this.give(b)
      return a
    })
    this.pass('join', v, out, { t: input, t2: planes[0]!.tex, table: planes[1]!.tex, from }, { ...x, N, C, damaged })
    this.give(...planes)
  }

  render(v: KnobValues, src: HTMLCanvasElement, out: HTMLCanvasElement): boolean {
    const { gl, canvas } = this
    const full: [number, number] = [src.width, src.height]
    const size = glitchSize(v, ...full)
    const small = size[0] !== full[0] || size[1] !== full[1]
    const x: Extra = { size, full }
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, this.source)
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, src)
    const mips = small && v.resDown === 0
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, mips ? gl.LINEAR_MIPMAP_LINEAR : gl.LINEAR)
    if (mips) gl.generateMipmap(gl.TEXTURE_2D)

    let now: Target | null = null
    const stage = (run: (input: WebGLTexture, to: Target) => void): void => {
      const to = this.take(...size, gl.RGBA8)
      run(now?.tex ?? this.source, to)
      if (now) this.give(now)
      now = to
    }
    const simple = (name: string, on: boolean, extra: Partial<Extra> = {}): void => {
      if (on) stage((t, to) => this.pass(name, v, to, { t }, { ...x, ...extra }))
    }
    simple('down', small)
    simple('mosh', v.mosh! > 0, { block: GLITCH_MOSH_BLOCKS[v.moshBlock!]! })
    simple('tear', v.tear! > 0 || v.swap! > 0 || v.stutter! > 0)
    simple('sort', v.sort! > 0)
    simple('color', ['split', 'chromaX', 'chromaY', 'bleed', 'fry', 'saturation', 'hue', 'channels'].some((k) => v[k] !== 0))
    if (codecOn(v)) stage((t, to) => this.codec(v, t, to, x))
    simple('bytes', v.byteSlip! > 0 || v.bits! < 8 || v.bitShift! > 0 || v.xor! > 0 || v.skew !== 0 || v.interlace !== 0)
    simple('signal', ['noise', 'dropouts', 'scanlines', 'wobble', 'ghost', 'roll'].some((k) => v[k]! > 0))
    if (canvas.width !== full[0]) canvas.width = full[0]
    if (canvas.height !== full[1]) canvas.height = full[1]
    const last = now as Target | null
    this.pass('output', v, null, { t: last?.tex ?? this.source, t2: this.source }, x)
    if (last) this.give(last)
    // Another size leaves its targets behind: only one render's worth is kept.
    if (this.spare.length > 8) this.trim(8)
    if (gl.getError() !== gl.NO_ERROR || gl.isContextLost()) return false
    copyInto(out, canvas)
    return true
  }
}

const codecOn = (v: KnobValues): boolean =>
  v.compression! > 0 || v.acGain !== 1 || v.chroma! > 0 || v.starve! > 0 || v.breaking! > 0 || v.mismatch! > 0 || v.qtcPos! >= 0 || v.corruption! > 0

let engine: Engine | null | undefined

function setup(): Engine | null {
  // A driver that restarted takes the context with it: the next render makes a new one.
  if (engine?.gl.isContextLost()) engine = undefined
  if (engine !== undefined) return engine
  engine = null
  const gl = document.createElement('canvas').getContext('webgl2', { premultipliedAlpha: true, alpha: true, antialias: false, depth: false, stencil: false, preserveDrawingBuffer: true })
  if (gl?.getExtension('EXT_color_buffer_float')) engine = new Engine(gl)
  return engine
}

function copyInto(out: HTMLCanvasElement, src: HTMLCanvasElement): void {
  const g = out.getContext('2d')!
  g.save()
  g.globalCompositeOperation = 'copy'
  g.drawImage(src, 0, 0)
  g.restore()
}

let listener: ((c: HTMLCanvasElement) => void) | null = null

/**
 * The effect layer's pass. Without the GPU, or when the picture does not fit
 * it, the picture passes through unchanged. `nonce` marks the layer whose
 * panel is open.
 */
export function glitchInto(out: HTMLCanvasElement, src: HTMLCanvasElement, params: Record<string, unknown>): boolean {
  const off = offSet(GLITCH_SECTIONS, typeof params[OFF_KEY] === 'number' ? params[OFF_KEY] : 0)
  const v = glitchEffective(glitchValues(params), off)
  const editing = typeof params.nonce === 'number'
  let done = false
  if (!glitchIsIdentity(v)) {
    const e = setup()
    if (e && src.width > 0 && src.height > 0 && Math.max(src.width, src.height) <= e.max) {
      try {
        done = e.render(v, src, out)
      } catch (err) {
        console.error('Glitchery failed', err)
      }
      if (!editing) e.trim()
    }
  }
  if (!done) copyInto(out, src)
  if (editing) listener?.(out)
  return true
}

export const GLITCHERY: PanelEffect = {
  kind: 'glitchery',
  title: 'editor.glitch.title',
  noGpu: 'editor.glitch.noGpu',
  sections: GLITCH_SECTIONS,
  available: () => setup() !== null,
  defaults: glitchDefaults,
  // Opens broken: a glitch panel over an untouched picture says nothing.
  initial: () => glitchPreset('brokenJpeg', newSeed()),
  isIdentity: (values, _curves, off) => glitchIsIdentity(glitchEffective(values, off)),
  listen: (l) => (listener = l),
  release: () => engine?.trim(),
}

