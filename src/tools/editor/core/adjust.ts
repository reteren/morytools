// Colour adjustments on the GPU (author, 2026-11-06: "Photoshop updates as
// fast as I turn the knob; here threshold and hue lag for seconds").
//
// The per-pixel adjustments of the Filter > Adjust group run as one WebGL2
// fragment shader instead of a round trip to Rust: the dialog preview and
// adjustment layers follow a slider at frame rate. The maths is the one in
// crates/mory-tools/src/editor/filters.rs (pixel_band, hue_saturation, luma,
// byte), done on 0..255 values with the same rounding, so the picture
// matches what Rust makes (measured: at most 1/255 apart, float rounding).

import type { EditorFilter } from '../../../lib/types'

/** Filters this module can run; the rest stay in Rust. */
export const GPU_KINDS = new Set(['brightnessContrast', 'hueSaturation', 'posterize', 'threshold', 'invert', 'desaturate'])

export function onGpu(kind: string | null | undefined): boolean {
  return !!kind && GPU_KINDS.has(kind) && gl() !== null
}

const MODE: Record<string, number> = { brightnessContrast: 0, hueSaturation: 1, posterize: 2, threshold: 3, invert: 4, desaturate: 5 }

const VERTEX = `#version 300 es
in vec2 p;
out vec2 uv;
void main() {
  uv = p * 0.5 + 0.5;
  gl_Position = vec4(p, 0.0, 1.0);
}`

// Straight (not premultiplied) RGBA in, as Rust sees the pixels.
const FRAGMENT = `#version 300 es
precision highp float;
uniform sampler2D src;
uniform int mode;
uniform vec4 k;
in vec2 uv;
out vec4 color;

// Rust: v.round().clamp(0, 255); values are 0..255.
float byte(float v) { return clamp(floor(v + 0.5), 0.0, 255.0); }
float luma(vec3 p) { return byte(0.2126 * p.r + 0.7152 * p.g + 0.0722 * p.b); }
float remE(float a, float b) { return a - b * floor(a / b); }

vec3 hueSat(vec3 p, float degrees, float saturation, float lightness) {
  if (degrees == 0.0 && saturation == 0.0 && lightness == 0.0) return p;
  vec3 c = p / 255.0;
  float mx = max(max(c.r, c.g), c.b);
  float mn = min(min(c.r, c.g), c.b);
  float delta = mx - mn;
  float l = (mx + mn) / 2.0;
  float s = delta == 0.0 ? 0.0 : delta / (1.0 - abs(2.0 * l - 1.0));
  float h;
  if (delta == 0.0) h = 0.0;
  else if (mx == c.r) h = remE((c.g - c.b) / delta, 6.0);
  else if (mx == c.g) h = (c.b - c.r) / delta + 2.0;
  else h = (c.r - c.g) / delta + 4.0;
  h = remE(h + remE(degrees, 360.0) / 60.0, 6.0);
  s = saturation < 0.0 ? s * (1.0 + saturation) : s + (1.0 - s) * saturation;
  l = lightness < 0.0 ? l * (1.0 + lightness) : l + (1.0 - l) * lightness;
  float chroma = (1.0 - abs(2.0 * l - 1.0)) * s;
  float x = chroma * (1.0 - abs(remE(h, 2.0) - 1.0));
  int sector = int(floor(h));
  vec3 rgb;
  if (sector == 0) rgb = vec3(chroma, x, 0.0);
  else if (sector == 1) rgb = vec3(x, chroma, 0.0);
  else if (sector == 2) rgb = vec3(0.0, chroma, x);
  else if (sector == 3) rgb = vec3(0.0, x, chroma);
  else if (sector == 4) rgb = vec3(x, 0.0, chroma);
  else rgb = vec3(chroma, 0.0, x);
  vec3 o = (rgb + l - chroma / 2.0) * 255.0;
  return vec3(byte(o.r), byte(o.g), byte(o.b));
}

void main() {
  vec4 s = texture(src, uv);
  vec3 p = floor(s.rgb * 255.0 + 0.5);
  vec3 q = p;
  if (mode == 0) {
    float gain = k.y >= 0.0 ? 1.0 / max(1.0 - k.y, 0.001) : 1.0 + k.y;
    vec3 o = ((p / 255.0 - 0.5) * gain + 0.5 + k.x) * 255.0;
    q = vec3(byte(o.r), byte(o.g), byte(o.b));
  } else if (mode == 1) {
    q = hueSat(p, k.x, k.y, k.z);
  } else if (mode == 2) {
    float n = k.x - 1.0;
    q = vec3(byte(floor(p.r * n / 255.0 + 0.5) * 255.0 / n), byte(floor(p.g * n / 255.0 + 0.5) * 255.0 / n), byte(floor(p.b * n / 255.0 + 0.5) * 255.0 / n));
  } else if (mode == 3) {
    q = vec3(luma(p) >= k.x ? 255.0 : 0.0);
  } else if (mode == 4) {
    q = 255.0 - p;
  } else if (mode == 5) {
    q = vec3(luma(p));
  }
  // The canvas wants premultiplied colour.
  color = vec4(q / 255.0 * s.a, s.a);
}`

interface Gl {
  canvas: HTMLCanvasElement
  gl: WebGL2RenderingContext
  program: WebGLProgram
  texture: WebGLTexture
  mode: WebGLUniformLocation
  k: WebGLUniformLocation
}

let state: Gl | null | undefined

function gl(): Gl | null {
  if (state !== undefined) return state
  state = null
  const canvas = document.createElement('canvas')
  const g = canvas.getContext('webgl2', { premultipliedAlpha: true, alpha: true, antialias: false, depth: false, stencil: false, preserveDrawingBuffer: true })
  if (!g) return null
  const shader = (type: number, src: string): WebGLShader | null => {
    const s = g.createShader(type)
    if (!s) return null
    g.shaderSource(s, src)
    g.compileShader(s)
    return g.getShaderParameter(s, g.COMPILE_STATUS) ? s : null
  }
  const vs = shader(g.VERTEX_SHADER, VERTEX)
  const fs = shader(g.FRAGMENT_SHADER, FRAGMENT)
  const program = g.createProgram()
  if (!vs || !fs || !program) return null
  g.attachShader(program, vs)
  g.attachShader(program, fs)
  g.bindAttribLocation(program, 0, 'p')
  g.linkProgram(program)
  if (!g.getProgramParameter(program, g.LINK_STATUS)) return null
  const buffer = g.createBuffer()
  g.bindBuffer(g.ARRAY_BUFFER, buffer)
  g.bufferData(g.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), g.STATIC_DRAW)
  g.enableVertexAttribArray(0)
  g.vertexAttribPointer(0, 2, g.FLOAT, false, 0, 0)
  const texture = g.createTexture()
  g.bindTexture(g.TEXTURE_2D, texture)
  g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MIN_FILTER, g.NEAREST)
  g.texParameteri(g.TEXTURE_2D, g.TEXTURE_MAG_FILTER, g.NEAREST)
  g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_S, g.CLAMP_TO_EDGE)
  g.texParameteri(g.TEXTURE_2D, g.TEXTURE_WRAP_T, g.CLAMP_TO_EDGE)
  // Rust works on straight colour; so does the shader.
  g.pixelStorei(g.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false)
  // Canvas rows go top-down, GL's bottom-up: flip on upload so the output reads the right way.
  g.pixelStorei(g.UNPACK_FLIP_Y_WEBGL, true)
  g.useProgram(program)
  const mode = g.getUniformLocation(program, 'mode')
  const k = g.getUniformLocation(program, 'k')
  if (!texture || !mode || !k) return null
  canvas.addEventListener('webglcontextlost', () => (state = undefined))
  state = { canvas, gl: g, program, texture, mode, k }
  return state
}

function knobs(f: EditorFilter): [number, number, number, number] {
  const v = f as unknown as Record<string, number>
  switch (f.kind) {
    case 'brightnessContrast': return [v.brightness ?? 0, v.contrast ?? 0, 0, 0]
    case 'hueSaturation': return [v.hue ?? 0, v.saturation ?? 0, v.lightness ?? 0, 0]
    case 'posterize': return [v.levels ?? 4, 0, 0, 0]
    case 'threshold': return [v.level ?? 128, 0, 0, 0]
    default: return [0, 0, 0, 0]
  }
}

/**
 * Draws `src` with the adjustment into `out` (same size, replaced). False
 * when WebGL is missing or the filter is not one of GPU_KINDS: use Rust.
 */
export function adjustInto(out: HTMLCanvasElement, src: HTMLCanvasElement, f: EditorFilter): boolean {
  const s = GPU_KINDS.has(f.kind) ? gl() : null
  if (!s) return false
  const max = s.gl.getParameter(s.gl.MAX_TEXTURE_SIZE) as number
  if (src.width > max || src.height > max) return false
  const { gl: g, canvas } = s
  if (canvas.width !== src.width || canvas.height !== src.height) {
    canvas.width = src.width
    canvas.height = src.height
  }
  g.viewport(0, 0, src.width, src.height)
  g.bindTexture(g.TEXTURE_2D, s.texture)
  g.texImage2D(g.TEXTURE_2D, 0, g.RGBA, g.RGBA, g.UNSIGNED_BYTE, src)
  g.uniform1i(s.mode, MODE[f.kind]!)
  g.uniform4f(s.k, ...knobs(f))
  g.clearColor(0, 0, 0, 0)
  g.clear(g.COLOR_BUFFER_BIT)
  g.drawArrays(g.TRIANGLE_STRIP, 0, 4)
  const o = out.getContext('2d')
  if (!o) return false
  o.save()
  o.setTransform(1, 0, 0, 1, 0, 0)
  o.globalAlpha = 1
  o.globalCompositeOperation = 'copy'
  o.drawImage(canvas, 0, 0)
  o.restore()
  return true
}
