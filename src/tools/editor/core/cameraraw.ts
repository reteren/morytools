// Filter > Camera Raw: one develop pipeline with many sliders, on the GPU.
//
// Adapted from PhotoCraft (crates/gpu/src/camera_raw.wgsl) and craft-libs
// (crates/develop/src/camera_raw), MIT OR Apache-2.0: the order of the stages,
// the white balance gains, Contrast, Vibrance, the Color Mixer bands, the
// vignette, the grain and the strengths of Clarity, Texture and Dehaze.
// Shadows, Highlights, Whites, Blacks and the tone curve are simpler here.
//
// The slow part (edge-aware blurs, the haze map) is computed from the source
// once per setting and cached, so a slider step is a single full-size pass.

export type RawValues = Record<string, number>

export interface RawKnob {
  key: string
  min: number
  max: number
  step: number
  value: number
  track?: string
  /** Shown only while this knob is not at its default. */
  parent?: string
}

export type RawSectionId = 'light' | 'curve' | 'color' | 'mixer' | 'grading' | 'effects' | 'detail'

export interface RawSection {
  id: RawSectionId
  knobs: RawKnob[]
}

export const RAW_BANDS = ['red', 'orange', 'yellow', 'green', 'aqua', 'blue', 'purple', 'magenta'] as const
export const RAW_BAND_COLORS = ['#e8413c', '#ee8a2e', '#e9d63a', '#4cb84a', '#3fc4c4', '#3f6fe0', '#8a4fd8', '#d845b0']
export const RAW_WHEELS = ['sh', 'mid', 'hi'] as const

const knob = (key: string, min: number, max: number, step = 1, value = 0, track?: string, parent?: string): RawKnob => ({ key, min, max, step, value, track, parent })
const pm = (key: string, track?: string): RawKnob => knob(key, -100, 100, 1, 0, track)

const HUE_TRACK = 'linear-gradient(to right, #f00, #ff0, #0f0, #0ff, #00f, #f0f, #f00)'
const TEMP_TRACK = 'linear-gradient(to right, #2f55c8, #d8d8d0, #e3c52c)'
const TINT_TRACK = 'linear-gradient(to right, #35a845, #d8d8d0, #b43cb4)'
const VIBRANCE_TRACK = 'linear-gradient(to right, #77777a, #c9a06a, #e0503a)'
const SAT_TRACK = 'linear-gradient(to right, #808080, #d9b13c, #e0402f)'

export const RAW_SECTIONS: RawSection[] = [
  {
    id: 'light',
    knobs: [knob('exposure', -5, 5, 0.05), pm('contrast'), pm('highlights'), pm('shadows'), pm('whites'), pm('blacks')],
  },
  { id: 'curve', knobs: [pm('curveHi'), pm('curveLights'), pm('curveDarks'), pm('curveSh')] },
  { id: 'color', knobs: [pm('temperature', TEMP_TRACK), pm('tint', TINT_TRACK), pm('vibrance', VIBRANCE_TRACK), pm('saturation', SAT_TRACK)] },
  {
    id: 'mixer',
    knobs: RAW_BANDS.flatMap((_, i) => [pm(`hue${i}`), pm(`sat${i}`), pm(`lum${i}`)]),
  },
  {
    id: 'grading',
    knobs: [
      ...RAW_WHEELS.flatMap((w) => [knob(`${w}Hue`, 0, 360, 1, 0, HUE_TRACK), knob(`${w}Sat`, 0, 100), pm(`${w}Lum`)]),
      knob('gradeBlend', 0, 100, 1, 50),
      pm('gradeBalance'),
    ],
  },
  {
    id: 'effects',
    knobs: [
      pm('texture'),
      pm('clarity'),
      pm('dehaze'),
      pm('vignette'),
      knob('vigMid', 0, 100, 1, 50, undefined, 'vignette'),
      knob('vigRound', -100, 100, 1, 0, undefined, 'vignette'),
      knob('vigFeather', 0, 100, 1, 50, undefined, 'vignette'),
      knob('vigHighlights', 0, 100, 1, 0, undefined, 'vignette'),
      knob('grain', 0, 100),
      knob('grainSize', 0, 100, 1, 25, undefined, 'grain'),
      knob('grainRough', 0, 100, 1, 50, undefined, 'grain'),
    ],
  },
  {
    id: 'detail',
    knobs: [
      knob('sharpen', 0, 150),
      knob('sharpRadius', 0.5, 3, 0.1, 1, undefined, 'sharpen'),
      knob('sharpMask', 0, 100, 1, 0, undefined, 'sharpen'),
      knob('noiseLuma', 0, 100),
      knob('noiseColor', 0, 100),
    ],
  },
]

const ALL_KNOBS = RAW_SECTIONS.flatMap((s) => s.knobs)

export function rawDefaults(): RawValues {
  return Object.fromEntries(ALL_KNOBS.map((k) => [k.key, k.value]))
}

/** The values with the switched-off sections back at their defaults. */
export function rawEffective(values: RawValues, off: ReadonlySet<RawSectionId>): RawValues {
  if (off.size === 0) return values
  const out = { ...values }
  for (const s of RAW_SECTIONS) if (off.has(s.id)) for (const k of s.knobs) out[k.key] = k.value
  return out
}

/** Switched-off sections as a number, so they are saved with the layer's values. */
export const RAW_OFF_KEY = 'offSections'
export const RAW_ALL_OFF = (1 << RAW_SECTIONS.length) - 1

export function rawOffMask(off: ReadonlySet<RawSectionId>): number {
  return RAW_SECTIONS.reduce((mask, s, i) => (off.has(s.id) ? mask | (1 << i) : mask), 0)
}

export function rawOffSet(mask: number): Set<RawSectionId> {
  return new Set(RAW_SECTIONS.filter((_, i) => mask & (1 << i)).map((s) => s.id))
}

/** Whether these values change the picture at all (a sub-knob alone does not). */
export function rawIsIdentity(v: RawValues): boolean {
  return ALL_KNOBS.every((k) => {
    if (k.parent) return true
    if (/^(sh|mid|hi)Hue$/.test(k.key) || k.key === 'gradeBlend' || k.key === 'gradeBalance') return true
    return (v[k.key] ?? k.value) === k.value
  })
}

const VERTEX = `#version 300 es
in vec2 p;
out vec2 uv;
uniform float flip;
void main() {
  uv = p * 0.5 + 0.5;
  if (flip > 0.5) uv.y = 1.0 - uv.y;
  gl_Position = vec4(p, 0.0, 1.0);
}`

const HEAD = `#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
in vec2 uv;
out vec4 color;
uniform sampler2D t;
uniform sampler2D t2;
uniform vec2 texel;
uniform vec4 k;
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);
float lumaOf(vec4 c) { return c.a > 0.0 ? dot(c.rgb / c.a, LUMA) : 0.0; }
`

const PASSES: Record<string, string> = {
  // k.x: the mip level; k.y: 1 when t2's red is the guided filter's input.
  guideIn: `void main() {
    vec4 c = textureLod(t, uv, k.x);
    float i = lumaOf(c);
    float p = k.y > 0.5 ? texture(t2, uv).r : i;
    color = vec4(i, p, i * p, i * i);
  }`,
  // k.xy: direction; k.z: radius.
  box: `void main() {
    int r = int(k.z);
    vec4 s = vec4(0.0);
    for (int i = -r; i <= r; i++) s += texture(t, uv + k.xy * texel * float(i));
    color = s / float(2 * r + 1);
  }`,
  // k.x: the regularisation.
  coef: `void main() {
    vec4 m = texture(t, uv);
    float a = (m.z - m.x * m.y) / max(m.w - m.x * m.x + k.x, 1e-6);
    color = vec4(a, m.y - a * m.x, 0.0, 1.0);
  }`,
  // k.x: the mip level.
  down: `void main() { color = textureLod(t, uv, k.x); }`,
  // k.xy: direction; k.z: sigma; k.w: radius.
  gauss: `void main() {
    int r = int(k.w);
    float s2 = 2.0 * k.z * k.z;
    vec4 sum = vec4(0.0);
    float w = 0.0;
    for (int i = -r; i <= r; i++) {
      float g = exp(-float(i * i) / s2);
      sum += texture(t, uv + k.xy * texel * float(i)) * g;
      w += g;
    }
    color = sum / w;
  }`,
  // The dark channel over the atmospheric light k.rgb; k.w: the mip level.
  dark: `void main() {
    vec4 c = textureLod(t, uv, k.w);
    vec3 s = c.a > 0.0 ? c.rgb / c.a : vec3(1.0);
    vec3 n = s / k.rgb;
    color = vec4(min(n.r, min(n.g, n.b)), 0.0, 0.0, 1.0);
  }`,
  // k.xy: direction; k.z: radius.
  minimum: `void main() {
    int r = int(k.z);
    float m = 1e9;
    for (int i = -r; i <= r; i++) m = min(m, texture(t, uv + k.xy * texel * float(i)).r);
    color = vec4(m, 0.0, 0.0, 1.0);
  }`,
  // The transmission before the guided filter.
  transmit: `void main() { color = vec4(1.0 - 0.95 * texture(t, uv).r, 0.0, 0.0, 1.0); }`,
}

const DEVELOP_UNIFORMS = [
  'exposure', 'contrast', 'highlights', 'shadows', 'whites', 'blacks',
  'curveHi', 'curveLights', 'curveDarks', 'curveSh',
  'vibrance', 'saturation',
  'textureAmt', 'clarity', 'dehaze',
  'vignette', 'vigInner', 'vigOuter', 'vigPower', 'vigHighlights',
  'grain', 'grainCell', 'grainRough',
  'sharpen', 'sharpLimit', 'sharpMask', 'noiseLuma', 'noiseColor',
  'gradeBlend', 'gradeBalance',
] as const

const DEVELOP = `#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
in vec2 uv;
out vec4 color;
uniform sampler2D src, toneMap, clarityMap, hazeMap, textureBlur, sharpBlur, colorBlur, lumaMap;
uniform vec2 size;
uniform vec2 axes;
uniform vec3 gains, air;
uniform vec3 hsl[8];
uniform vec4 tints[3];
${DEVELOP_UNIFORMS.map((n) => `uniform float ${n};`).join('\n')}
const vec3 LUMA = vec3(0.2126, 0.7152, 0.0722);
const float TAU = 6.2831855;

float luma(vec3 c) { return dot(c, LUMA); }
vec3 toLinear(vec3 v) {
  v = max(v, 0.0);
  return mix(v / 12.92, pow((v + 0.055) / 1.055, vec3(2.4)), step(0.04045, v));
}
vec3 toGamma(vec3 v) {
  v = max(v, 0.0);
  return mix(v * 12.92, 1.055 * pow(v, vec3(1.0 / 2.4)) - 0.055, step(0.0031308, v));
}
vec3 straight(vec4 c) { return c.a > 0.0 ? c.rgb / c.a : vec3(0.0); }
float guided(sampler2D m, float i) { vec2 ab = texture(m, uv).rg; return ab.x * i + ab.y; }

vec3 rgb2hsv(vec3 c) {
  float mx = max(c.r, max(c.g, c.b));
  float mn = min(c.r, min(c.g, c.b));
  float d = mx - mn;
  float h = 0.0;
  if (d > 1e-6) {
    if (mx == c.r) h = 60.0 * mod((c.g - c.b) / d, 6.0);
    else if (mx == c.g) h = 60.0 * ((c.b - c.r) / d + 2.0);
    else h = 60.0 * ((c.r - c.g) / d + 4.0);
  }
  return vec3(h, mx > 1e-6 ? d / mx : 0.0, mx);
}
vec3 hsv2rgb(float hue, float s, float v) {
  vec3 q = abs(mod(mod(hue, 360.0) / 60.0 + vec3(0.0, 4.0, 2.0), 6.0) - 3.0) - 1.0;
  return v * mix(vec3(1.0), clamp(q, 0.0, 1.0), s);
}
const float BANDS[8] = float[8](0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 270.0, 300.0);
vec3 hslShift(float h) {
  vec3 d = vec3(0.0);
  for (int i = 0; i < 8; i++) {
    float c = BANDS[i];
    float prev = BANDS[(i + 7) % 8];
    float next = BANDS[(i + 1) % 8];
    float diff = mod(h - c + 540.0, 360.0) - 180.0;
    float span = diff >= 0.0 ? mod(next - c + 360.0, 360.0) : mod(c - prev + 360.0, 360.0);
    d += max(1.0 - abs(diff) / max(span, 1e-3), 0.0) * hsl[i];
  }
  return d;
}
float hash(vec2 p, float s) {
  vec3 q = fract(vec3(p.xyx) * 0.1031 + s);
  q += dot(q, q.yzx + 33.33);
  return fract((q.x + q.y) * q.z);
}
float valueNoise(vec2 p, float s) {
  vec2 i = floor(p);
  vec2 f = p - i;
  vec2 u = f * f * (3.0 - 2.0 * f);
  return mix(mix(hash(i, s), hash(i + vec2(1, 0), s), u.x), mix(hash(i + vec2(0, 1), s), hash(i + vec2(1, 1), s), u.x), u.y);
}
float bump(float x, float c) {
  float d = (x - c) / 0.17;
  return exp(-d * d);
}
vec3 withLuma(vec3 c, float from, float to) {
  return from > 1e-5 ? c * (to / from) : c + vec3(to - from);
}

void main() {
  vec4 q = texture(src, uv);
  if (q.a <= 0.0) { color = vec4(0.0); return; }
  vec3 c = straight(q);
  float i0 = luma(c);

  // Noise reduction, on what the camera (or the file) gave.
  if (noiseColor > 0.0) {
    vec3 b = straight(texture(colorBlur, uv));
    c = mix(c, b + vec3(i0 - luma(b)), noiseColor);
  }
  if (noiseLuma > 0.0) c = withLuma(c, i0, max(guided(lumaMap, i0), 0.0));

  // 1. White balance and exposure, in linear light.
  c = toGamma(toLinear(c) * gains);

  // 2. Dehaze: away from the atmospheric light by the transmission.
  if (dehaze != 0.0) {
    float tv = clamp(guided(hazeMap, i0), 0.1, 1.0);
    if (dehaze > 0.0) c = mix(c, (c - air) / tv + air, dehaze);
    else c = mix(c, air, -dehaze * 0.5 * (1.0 - tv * 0.5));
  }

  // 3. Shadows and Highlights: a gain from the edge-aware local brightness.
  if (shadows != 0.0 || highlights != 0.0) {
    float b = clamp(guided(toneMap, i0), 0.0, 1.0);
    float low = (1.0 - b) * (1.0 - b);
    float high = b * b;
    c = toGamma(toLinear(c) * exp2(shadows * 1.6 * low + highlights * 1.6 * high));
  }

  // Clarity, Texture and Contrast on the luminance.
  if (clarity != 0.0 || textureAmt != 0.0 || contrast != 0.0) {
    float l0 = max(luma(c), 0.0);
    float lv = min(l0, 1.0);
    if (clarity != 0.0) {
      float d = 2.0 * lv - 1.0;
      lv += clarity * (i0 - guided(clarityMap, i0)) * (1.0 - d * d) * 1.6;
    }
    if (textureAmt != 0.0) {
      // Fades out on strong edges, which would otherwise get a bright outline.
      float h = i0 - luma(straight(texture(textureBlur, uv)));
      lv += textureAmt * h * (1.0 - smoothstep(0.04, 0.16, abs(h))) * 1.6;
    }
    if (contrast != 0.0) {
      float x = clamp(lv, 0.0, 1.0);
      lv += -contrast * sin(TAU * x) / TAU;
    }
    c = withLuma(c, l0, max(lv, 0.0) + max(l0 - 1.0, 0.0));
  }

  // Whites and Blacks: the two ends of the luminance.
  if (whites != 0.0 || blacks != 0.0) {
    float y = clamp(luma(c), 0.0, 1.0);
    float y2 = y + whites * 0.38 * y * y * y + blacks * 0.26 * pow(1.0 - y, 3.0);
    c = withLuma(c, y, max(y2, 0.0));
  }

  // Vibrance and Saturation.
  if (vibrance != 0.0 || saturation != 0.0) {
    float l = luma(c);
    vec3 hsv = rgb2hsv(max(c, 0.0));
    float skin = clamp(1.0 - abs(hsv.x - 25.0) / 25.0, 0.0, 1.0) * 0.5;
    c = vec3(l) + (c - vec3(l)) * max(1.0 + saturation + vibrance * (1.0 - hsv.y) * (1.0 - skin), 0.0);
  }

  // The tone curve: four zones.
  if (curveHi != 0.0 || curveLights != 0.0 || curveDarks != 0.0 || curveSh != 0.0) {
    float y = clamp(luma(c), 0.0, 1.0);
    float pin = min(1.0, 8.0 * y * (1.0 - y));
    float y2 = y + pin * 0.22 * (curveHi * bump(y, 0.875) + curveLights * bump(y, 0.625) + curveDarks * bump(y, 0.375) + curveSh * bump(y, 0.125));
    c = withLuma(c, y, max(y2, 0.0));
  }

  // Color Mixer.
  vec3 hsv = rgb2hsv(max(c, 0.0));
  if (hsv.y > 1e-4) {
    vec3 d = hslShift(hsv.x);
    if (d != vec3(0.0)) {
      vec3 mixed = hsv2rgb(hsv.x + d.x * 0.3, clamp(hsv.y * (1.0 + d.y / 100.0), 0.0, 1.0), hsv.z);
      float l0 = luma(c);
      float l1 = luma(mixed);
      if (l1 > 1e-6) mixed *= l0 / l1;
      c = mixed * exp2(d.z / 100.0 * hsv.y);
    }
  }

  // Color Grading: shadows, midtones, highlights.
  {
    // Each zone has its own mask (not the rest of the other two), so Midtones
    // keeps working however far Blending spreads Shadows and Highlights.
    // Balance moves the pivot; Blending widens all three around it.
    float l = clamp(luma(c), 0.0, 1.0);
    float p = clamp(0.5 + gradeBalance, 0.05, 0.95);
    float sh = 1.0 - smoothstep(0.0, p * (1.0 + gradeBlend), l);
    float hi = smoothstep(1.0 - (1.0 - p) * (1.0 + gradeBlend), 1.0, l);
    float mid = 1.0 - smoothstep(0.0, max(p, 1.0 - p) * (0.5 + gradeBlend), abs(l - p));
    vec3 masks = vec3(sh, mid, hi);
    for (int i = 0; i < 3; i++) {
      c += masks[i] * tints[i].rgb;
      if (tints[i].a != 0.0) c *= exp2(masks[i] * tints[i].a * 0.6);
    }
  }

  // Sharpening on the luminance, with an edge mask.
  if (sharpen > 0.0) {
    float hp = clamp(i0 - luma(straight(texture(sharpBlur, uv))), -sharpLimit, sharpLimit);
    float m = 1.0;
    if (sharpMask > 0.0) {
      vec2 e = 1.5 / size;
      float gx = luma(straight(texture(sharpBlur, uv + vec2(e.x, 0)))) - luma(straight(texture(sharpBlur, uv - vec2(e.x, 0))));
      float gy = luma(straight(texture(sharpBlur, uv + vec2(0, e.y)))) - luma(straight(texture(sharpBlur, uv - vec2(0, e.y))));
      m = smoothstep(sharpMask * 0.5, sharpMask + 1e-4, length(vec2(gx, gy)));
    }
    c += vec3(sharpen * hp * m);
  }

  vec2 pos = uv * size;

  // Vignette.
  if (vignette != 0.0) {
    vec2 d = abs(pos - size * 0.5) / axes;
    float r = pow(pow(d.x, vigPower) + pow(d.y, vigPower), 1.0 / vigPower);
    float m = smoothstep(vigInner, vigOuter, r);
    float g = exp2(vignette * 2.0 * m);
    if (vignette < 0.0 && vigHighlights > 0.0) g = mix(g, 1.0, smoothstep(0.6, 1.0, clamp(luma(c), 0.0, 1.0)) * vigHighlights);
    c *= g;
  }

  // Grain.
  if (grain > 0.0) {
    vec2 f = floor(pos) / grainCell;
    float n = valueNoise(f, 0.37) * (1.0 - grainRough) + valueNoise(f * 2.3, 0.71) * grainRough;
    float l = clamp(luma(c), 0.0, 1.0);
    c += vec3((n - 0.5) * 2.0 * grain * (0.4 + 2.4 * l * (1.0 - l)));
  }

  color = vec4(clamp(c, 0.0, 1.0) * q.a, q.a);
}`

interface Target {
  tex: WebGLTexture
  fb: WebGLFramebuffer
  w: number
  h: number
}

type Gl = WebGL2RenderingContext
interface Program {
  prog: WebGLProgram
  at: (name: string) => WebGLUniformLocation | null
}

function compile(gl: Gl, fragment: string): Program {
  const shader = (type: number, text: string): WebGLShader => {
    const s = gl.createShader(type)!
    gl.shaderSource(s, text)
    gl.compileShader(s)
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? 'shader')
    return s
  }
  const prog = gl.createProgram()!
  gl.attachShader(prog, shader(gl.VERTEX_SHADER, VERTEX))
  gl.attachShader(prog, shader(gl.FRAGMENT_SHADER, fragment))
  gl.bindAttribLocation(prog, 0, 'p')
  gl.linkProgram(prog)
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog) ?? 'link')
  const cache = new Map<string, WebGLUniformLocation | null>()
  return {
    prog,
    at: (name) => {
      if (!cache.has(name)) cache.set(name, gl.getUniformLocation(prog, name))
      return cache.get(name)!
    },
  }
}

interface Shared {
  gl: Gl
  canvas: HTMLCanvasElement
  passes: Record<string, Program>
  develop: Program
  max: number
}

let shared: Shared | null | undefined

function context(): Shared | null {
  if (shared !== undefined) return shared
  shared = null
  const canvas = document.createElement('canvas')
  const gl = canvas.getContext('webgl2', { premultipliedAlpha: true, alpha: true, antialias: false, depth: false, stencil: false, preserveDrawingBuffer: true })
  if (!gl || !gl.getExtension('EXT_color_buffer_float')) return null
  try {
    const buffer = gl.createBuffer()
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer)
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW)
    gl.enableVertexAttribArray(0)
    gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0)
    gl.disable(gl.BLEND)
    const passes = Object.fromEntries(Object.entries(PASSES).map(([name, body]) => [name, compile(gl, HEAD + body)]))
    shared = { gl, canvas, passes, develop: compile(gl, DEVELOP), max: gl.getParameter(gl.MAX_TEXTURE_SIZE) as number }
  } catch (err) {
    console.error('Camera Raw shaders failed', err)
    shared = null
  }
  return shared
}

/** One picture being developed. Null from `create` without WebGL2 float targets. */
export class RawDeveloper {
  private readonly s: Shared
  private readonly source: WebGLTexture
  private readonly maps = new Map<string, Target>()
  private readonly w: number
  private readonly h: number
  private air: [number, number, number] | null = null
  private readonly small: ImageData

  static create(src: HTMLCanvasElement): RawDeveloper | null {
    const s = context()
    if (!s || src.width < 1 || src.height < 1 || src.width > s.max || src.height > s.max) return null
    return new RawDeveloper(s, src)
  }

  private constructor(s: Shared, src: HTMLCanvasElement) {
    this.s = s
    this.w = src.width
    this.h = src.height
    const gl = s.gl
    this.source = gl.createTexture()!
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, this.source)
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true)
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, src)
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false)
    gl.generateMipmap(gl.TEXTURE_2D)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)

    const k = Math.min(1, 256 / Math.max(this.w, this.h))
    const c = document.createElement('canvas')
    c.width = Math.max(1, Math.round(this.w * k))
    c.height = Math.max(1, Math.round(this.h * k))
    const g = c.getContext('2d', { willReadFrequently: true })!
    g.imageSmoothingQuality = 'high'
    g.drawImage(src, 0, 0, c.width, c.height)
    this.small = g.getImageData(0, 0, c.width, c.height)
  }

  dispose(): void {
    const gl = this.s.gl
    for (const m of this.maps.values()) this.free(m)
    this.maps.clear()
    gl.deleteTexture(this.source)
    if (this.black) gl.deleteTexture(this.black)
    this.black = null
  }

  private target(w: number, h: number): Target {
    const gl = this.s.gl
    const tex = gl.createTexture()!
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, tex)
    gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA16F, w, h)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE)
    const fb = gl.createFramebuffer()!
    gl.bindFramebuffer(gl.FRAMEBUFFER, fb)
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0)
    return { tex, fb, w, h }
  }

  private free(m: Target): void {
    this.s.gl.deleteFramebuffer(m.fb)
    this.s.gl.deleteTexture(m.tex)
  }

  private pass(name: string, input: WebGLTexture, out: Target, k: number[], input2?: WebGLTexture): void {
    const gl = this.s.gl
    const p = this.s.passes[name]!
    gl.useProgram(p.prog)
    gl.bindFramebuffer(gl.FRAMEBUFFER, out.fb)
    gl.viewport(0, 0, out.w, out.h)
    gl.activeTexture(gl.TEXTURE1)
    gl.bindTexture(gl.TEXTURE_2D, input2 ?? input)
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, input)
    gl.uniform1i(p.at('t'), 0)
    gl.uniform1i(p.at('t2'), 1)
    gl.uniform1f(p.at('flip'), 0)
    gl.uniform2f(p.at('texel'), 1 / out.w, 1 / out.h)
    gl.uniform4f(p.at('k'), k[0] ?? 0, k[1] ?? 0, k[2] ?? 0, k[3] ?? 0)
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
  }

  private sized(lod: number): [number, number] {
    return [Math.max(1, Math.ceil(this.w / 2 ** lod)), Math.max(1, Math.ceil(this.h / 2 ** lod))]
  }

  /** The guided filter's (a, b), at a mip level; `input` is its target, else the luminance. */
  private guided(key: string, radius: number, eps: number, input?: { tex: WebGLTexture; lod: number }): WebGLTexture {
    const have = this.maps.get(key)
    if (have) return have.tex
    const lod = input?.lod ?? Math.max(0, Math.floor(Math.log2(Math.max(1, radius / 6))))
    const r = Math.max(1, Math.round(radius / 2 ** lod))
    const [w, h] = this.sized(lod)
    const a = this.target(w, h)
    const b = this.target(w, h)
    const c = this.target(w, h)
    const out = this.target(w, h)
    this.pass('guideIn', this.source, a, [lod, input ? 1 : 0], input?.tex)
    this.pass('box', a.tex, b, [1, 0, r])
    this.pass('box', b.tex, c, [0, 1, r])
    this.pass('coef', c.tex, out, [eps])
    for (const t of [a, b, c]) this.free(t)
    this.maps.set(key, out)
    return out.tex
  }

  /** The picture blurred by `sigma` (premultiplied). */
  private blurred(key: string, sigma: number): WebGLTexture {
    const have = this.maps.get(key)
    if (have) return have.tex
    const lod = Math.max(0, Math.ceil(Math.log2(Math.max(1, sigma / 2.5))))
    const sg = sigma / 2 ** lod
    const [w, h] = this.sized(lod)
    const a = this.target(w, h)
    const b = this.target(w, h)
    const out = this.target(w, h)
    const r = Math.max(1, Math.ceil(sg * 3))
    this.pass('down', this.source, a, [lod])
    this.pass('gauss', a.tex, b, [1, 0, sg, r])
    this.pass('gauss', b.tex, out, [0, 1, sg, r])
    this.free(a)
    this.free(b)
    this.maps.set(key, out)
    return out.tex
  }

  /** The brightest of the haziest pixels (He et al.), from the small copy. */
  private atmosphere(): [number, number, number] {
    if (this.air) return this.air
    const d = this.small.data
    const cells: { dark: number; i: number }[] = []
    for (let i = 0; i < d.length; i += 4) {
      if (d[i + 3]! < 128) continue
      cells.push({ dark: Math.min(d[i]!, d[i + 1]!, d[i + 2]!), i })
    }
    cells.sort((a, b) => b.dark - a.dark)
    const top = cells.slice(0, Math.max(1, Math.ceil(cells.length / 100)))
    const sum = [0, 0, 0]
    for (const c of top) for (let k = 0; k < 3; k++) sum[k]! += d[c.i + k]!
    const n = Math.max(1, top.length)
    this.air = [Math.max(0.2, sum[0]! / n / 255), Math.max(0.2, sum[1]! / n / 255), Math.max(0.2, sum[2]! / n / 255)]
    return this.air
  }

  private hazeMap(): WebGLTexture {
    const have = this.maps.get('haze')
    if (have) return have.tex
    const side = Math.max(this.w, this.h)
    const lod = Math.max(0, Math.ceil(Math.log2(side / 768)))
    const [w, h] = this.sized(lod)
    const r = Math.max(2, Math.round(Math.max(w, h) / 60))
    const air = this.atmosphere()
    const a = this.target(w, h)
    const b = this.target(w, h)
    const c = this.target(w, h)
    const t = this.target(w, h)
    this.pass('dark', this.source, a, [...air, lod])
    this.pass('minimum', a.tex, b, [1, 0, r])
    this.pass('minimum', b.tex, c, [0, 1, r])
    this.pass('transmit', c.tex, t, [])
    const out = this.guided('haze', r * 2 ** lod * 2, 1e-3, { tex: t.tex, lod })
    for (const x of [a, b, c, t]) this.free(x)
    return out
  }

  /** Develops into `out` (the source's size, drawn over whatever it held). */
  render(v: RawValues, out: HTMLCanvasElement): boolean {
    const { gl, canvas, develop: p } = this.s
    const long = Math.max(this.w, this.h)
    const n = (key: string): number => v[key] ?? 0
    const pct = (key: string): number => n(key) / 100
    const black = this.blackTexture()

    const toneTex = n('shadows') || n('highlights') ? this.guided('tone', Math.max(4, long * 0.04), 0.008) : black
    const clarityTex = n('clarity') ? this.guided('clarity', Math.max(3, long * 0.02), 0.005) : black
    const hazeTex = n('dehaze') ? this.hazeMap() : black
    const textureTex = n('texture') ? this.blurred('texture', Math.max(1.5, long * 0.002)) : black
    const sharpTex = n('sharpen') ? this.blurred(`sharp:${n('sharpRadius').toFixed(1)}`, n('sharpRadius')) : black
    const colorTex = n('noiseColor') ? this.blurred(`chroma:${Math.round(n('noiseColor') / 5)}`, Math.max(0.5, (Math.round(n('noiseColor') / 5) * 5 * 6) / 100)) : black
    let lumaTex = black
    if (n('noiseLuma')) {
      const step = Math.round(n('noiseLuma') / 5) * 5 || 5
      const k = step / 100
      lumaTex = this.guided(`luma:${step}`, Math.round(1 + 3 * k), (k * 0.06) ** 2 + 1e-6)
    }

    if (canvas.width !== this.w) canvas.width = this.w
    if (canvas.height !== this.h) canvas.height = this.h
    gl.bindFramebuffer(gl.FRAMEBUFFER, null)
    gl.viewport(0, 0, this.w, this.h)
    gl.useProgram(p.prog)
    gl.uniform1f(p.at('flip'), 1)
    const bind = (name: string, unit: number, tex: WebGLTexture): void => {
      gl.activeTexture(gl.TEXTURE0 + unit)
      gl.bindTexture(gl.TEXTURE_2D, tex)
      gl.uniform1i(p.at(name), unit)
    }
    bind('src', 0, this.source)
    bind('toneMap', 1, toneTex)
    bind('clarityMap', 2, clarityTex)
    bind('hazeMap', 3, hazeTex)
    bind('textureBlur', 4, textureTex)
    bind('sharpBlur', 5, sharpTex)
    bind('colorBlur', 6, colorTex)
    bind('lumaMap', 7, lumaTex)

    const set = (name: (typeof DEVELOP_UNIFORMS)[number], value: number): void => gl.uniform1f(p.at(name), value)
    const ev = 2 ** n('exposure')
    const t = pct('temperature')
    const tn = pct('tint')
    gl.uniform3f(p.at('gains'), (1 + 0.35 * t) * ev, (1 - 0.25 * tn) * ev, (1 - 0.35 * t) * ev)
    gl.uniform3fv(p.at('air'), this.air && n('dehaze') ? this.air : [1, 1, 1])
    gl.uniform2f(p.at('size'), this.w, this.h)
    set('exposure', n('exposure'))
    set('contrast', pct('contrast') * 0.6)
    for (const key of ['highlights', 'shadows', 'whites', 'blacks', 'curveHi', 'curveLights', 'curveDarks', 'curveSh', 'vibrance', 'saturation'] as const) set(key, pct(key))
    set('textureAmt', pct('texture') * 0.9)
    set('clarity', pct('clarity') * 0.8)
    set('dehaze', pct('dehaze'))

    // Roundness: 0 follows the frame, +1 a circle, -1 a rounded rectangle.
    const [cx, cy] = [this.w / 2, this.h / 2]
    const round = pct('vigRound')
    let [ax, ay] = [cx, cy]
    if (round >= 0) {
      const r = Math.min(cx, cy) + (Math.max(cx, cy) - Math.min(cx, cy)) * (1 - round)
      ax = cx >= cy ? r : cx
      ay = cy > cx ? r : cy
    }
    const inner = 1 - pct('vigMid') * 0.8
    const feather = pct('vigFeather')
    gl.uniform2f(p.at('axes'), ax, ay)
    set('vignette', pct('vignette'))
    set('vigInner', inner - feather * 0.5 * inner)
    set('vigOuter', inner + feather * 0.5 * (1.4 - inner) + 0.02)
    set('vigPower', 2 + Math.max(-round, 0) * 6)
    set('vigHighlights', pct('vigHighlights'))
    set('grain', (pct('grain') * 12) / 100)
    set('grainCell', 1 + n('grainSize') / 25)
    set('grainRough', pct('grainRough'))
    set('sharpen', (n('sharpen') / 100) * 1.2)
    set('sharpLimit', 0.18)
    set('sharpMask', pct('sharpMask') * 0.08)
    set('noiseLuma', pct('noiseLuma'))
    set('noiseColor', pct('noiseColor'))
    set('gradeBlend', pct('gradeBlend'))
    set('gradeBalance', pct('gradeBalance') * 0.5)

    const bands = new Float32Array(24)
    for (let i = 0; i < 8; i++) {
      bands[i * 3] = n(`hue${i}`)
      bands[i * 3 + 1] = n(`sat${i}`)
      bands[i * 3 + 2] = n(`lum${i}`)
    }
    gl.uniform3fv(p.at('hsl'), bands)
    const tints = new Float32Array(12)
    RAW_WHEELS.forEach((w, i) => {
      const rgb = hueRgb(n(`${w}Hue`))
      const y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
      const sat = pct(`${w}Sat`) * 0.3
      tints[i * 4] = (rgb[0] - y) * sat
      tints[i * 4 + 1] = (rgb[1] - y) * sat
      tints[i * 4 + 2] = (rgb[2] - y) * sat
      tints[i * 4 + 3] = pct(`${w}Lum`)
    })
    gl.uniform4fv(p.at('tints'), tints)

    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4)
    if (gl.getError() === gl.OUT_OF_MEMORY) return false
    const g = out.getContext('2d')!
    g.save()
    g.globalCompositeOperation = 'copy'
    g.drawImage(canvas, 0, 0)
    g.restore()
    return true
  }

  private black: WebGLTexture | null = null
  private blackTexture(): WebGLTexture {
    if (this.black) return this.black
    const gl = this.s.gl
    this.black = gl.createTexture()!
    gl.activeTexture(gl.TEXTURE0)
    gl.bindTexture(gl.TEXTURE_2D, this.black)
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4))
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST)
    return this.black
  }

  /** Temperature and Tint that make a colour (0..255) neutral. */
  static neutralize(r: number, g: number, b: number): { temperature: number; tint: number } {
    const lin = (v: number): number => {
      const x = Math.max(v, 1) / 255
      return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4
    }
    const [lr, lg, lb] = [lin(r), lin(g), lin(b)]
    // Clamped first: Tint then balances what Temperature can actually reach.
    const t = Math.max(-1, Math.min(1, (lb - lr) / (0.35 * (lr + lb))))
    const m = lr * (1 + 0.35 * t)
    const tn = (1 - m / lg) / 0.25
    return { temperature: clampRound(t * 100), tint: clampRound(tn * 100) }
  }

  /** White balance from the mean colour of the picture. */
  autoWhite(): { temperature: number; tint: number } {
    const d = this.small.data
    const sum = [0, 0, 0]
    let count = 0
    for (let i = 0; i < d.length; i += 4) {
      if (d[i + 3]! < 128) continue
      for (let k = 0; k < 3; k++) sum[k]! += d[i + k]!
      count++
    }
    if (count === 0) return { temperature: 0, tint: 0 }
    return RawDeveloper.neutralize(sum[0]! / count, sum[1]! / count, sum[2]! / count)
  }

  /** Light sliders that spread the picture's tones over the range. */
  autoTone(): RawValues {
    const d = this.small.data
    const hist = new Uint32Array(256)
    let count = 0
    let sum = 0
    for (let i = 0; i < d.length; i += 4) {
      if (d[i + 3]! < 128) continue
      const y = Math.round(0.2126 * d[i]! + 0.7152 * d[i + 1]! + 0.0722 * d[i + 2]!)
      hist[y]!++
      sum += y
      count++
    }
    if (count === 0) return {}
    const at = (share: number): number => {
      let seen = 0
      for (let i = 0; i < 256; i++) {
        seen += hist[i]!
        if (seen >= share * count) return i / 255
      }
      return 1
    }
    const low = at(0.01)
    const high = at(0.99)
    const median = at(0.5)
    const mean = sum / count / 255
    const exposure = Math.max(-2, Math.min(2, Math.log2(0.46 / Math.max(0.04, (mean + median) / 2)) * 0.7))
    return {
      exposure: Math.round(exposure * 20) / 20,
      contrast: clampRound((0.75 - (high - low)) * 40, 40),
      highlights: clampRound((0.9 - high) * 60 - 18, 60),
      shadows: clampRound((0.3 - median) * 80 + 8, 60),
      whites: clampRound((0.97 - high) * 120, 45),
      blacks: clampRound((0.03 - low) * 180, 45),
    }
  }

  /** The colour at a pixel of the source. */
  colorAt(x: number, y: number): [number, number, number] | null {
    const sx = Math.floor((x / this.w) * this.small.width)
    const sy = Math.floor((y / this.h) * this.small.height)
    if (sx < 0 || sy < 0 || sx >= this.small.width || sy >= this.small.height) return null
    const i = (sy * this.small.width + sx) * 4
    if (this.small.data[i + 3]! < 16) return null
    return [this.small.data[i]!, this.small.data[i + 1]!, this.small.data[i + 2]!]
  }
}

// ---- as an effect layer ----------------------------------------------------

interface Slot {
  key: string
  dev: RawDeveloper
}

// Two pictures stay ready: the layer being edited (its slider steps reuse the
// blurs of the same input) and any other Camera Raw layer in the stack.
const slots: { edit: Slot | null; other: Slot | null } = { edit: null, other: null }
let outputListener: ((c: HTMLCanvasElement) => void) | null = null

/** Called with each result of the layer being edited (for its histogram). */
export function setRawListener(listener: ((c: HTMLCanvasElement) => void) | null): void {
  outputListener = listener
}

export const rawAvailable = (): boolean => context() !== null

/** The developer of the layer being edited: its input is the picture below. */
export const rawEditing = (): RawDeveloper | null => slots.edit?.dev ?? null

/** Drops what the edited layer kept on the GPU. */
export function rawRelease(): void {
  slots.edit?.dev.dispose()
  slots.edit = null
}

function copyInto(out: HTMLCanvasElement, src: HTMLCanvasElement): void {
  const g = out.getContext('2d')!
  g.save()
  g.globalCompositeOperation = 'copy'
  g.drawImage(src, 0, 0)
  g.restore()
}

/**
 * The effect layer's pass. `key` names the input while it stays the same.
 * Without the GPU the picture passes through unchanged. `nonce` marks the
 * layer whose panel is open.
 */
export function rawDevelopInto(out: HTMLCanvasElement, src: HTMLCanvasElement, params: Record<string, unknown>, key?: string): boolean {
  const values: RawValues = rawDefaults()
  for (const k of Object.keys(values)) if (typeof params[k] === 'number') values[k] = params[k] as number
  const v = rawEffective(values, rawOffSet(typeof params[RAW_OFF_KEY] === 'number' ? (params[RAW_OFF_KEY] as number) : 0))
  const editing = typeof params.nonce === 'number'
  const name = editing ? 'edit' : 'other'
  const id = key ? `${key}:${src.width}x${src.height}` : ''
  let slot = slots[name]
  if (!slot || !id || slot.key !== id) {
    slot?.dev.dispose()
    const dev = RawDeveloper.create(src)
    slot = dev ? { key: id, dev } : null
    slots[name] = slot
  }
  if (!slot || rawIsIdentity(v) || !slot.dev.render(v, out)) copyInto(out, src)
  if (editing) outputListener?.(out)
  return true
}

const clampRound = (v: number, limit = 100): number => Math.round(Math.max(-limit, Math.min(limit, v)))

function hueRgb(h: number): [number, number, number] {
  const f = (n: number): number => {
    const k = (n + h / 60) % 6
    return 1 - Math.max(0, Math.min(k, 4 - k, 1))
  }
  return [f(5), f(3), f(1)]
}

/** Keeps a small copy of a result, to be read a moment later. */
export function rawHistogramCopy(src: HTMLCanvasElement, scratch: HTMLCanvasElement): void {
  const k = Math.min(1, 200 / Math.max(src.width, src.height))
  const w = Math.max(1, Math.round(src.width * k))
  const h = Math.max(1, Math.round(src.height * k))
  if (scratch.width !== w) scratch.width = w
  if (scratch.height !== h) scratch.height = h
  const g = scratch.getContext('2d', { willReadFrequently: true })!
  g.globalCompositeOperation = 'copy'
  g.drawImage(src, 0, 0, w, h)
}

/** Red, green and blue histograms of that copy. */
export function rawHistogramRead(scratch: HTMLCanvasElement): [Uint32Array, Uint32Array, Uint32Array] {
  const g = scratch.getContext('2d', { willReadFrequently: true })!
  const d = g.getImageData(0, 0, scratch.width, scratch.height).data
  const out: [Uint32Array, Uint32Array, Uint32Array] = [new Uint32Array(256), new Uint32Array(256), new Uint32Array(256)]
  for (let i = 0; i < d.length; i += 4) {
    if (d[i + 3]! < 16) continue
    out[0][d[i]!]!++
    out[1][d[i + 1]!]!++
    out[2][d[i + 2]!]!++
  }
  return out
}
