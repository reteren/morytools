"""Generate Foundry skin textures; commit the PNG outputs. Rerun: python tools/gen_textures.py.
Needs Pillow and numpy."""

from __future__ import annotations

import json
import math
import random
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont


OUT = Path(__file__).resolve().parents[1] / "src" / "assets" / "foundry"
WELL = (63, 63, 59)

Color = tuple[int, int, int]


def clamp(value: float) -> int:
    return max(0, min(255, round(value)))


def shade(color: Color, amount: float) -> Color:
    return tuple(clamp(channel + amount) for channel in color)


def blend(a: Color, b: Color, opacity: float) -> Color:
    return tuple(clamp(x * (1 - opacity) + y * opacity) for x, y in zip(a, b))


def hex_color(value: str) -> Color:
    value = value.lstrip("#")
    return tuple(int(value[i:i + 2], 16) for i in (0, 2, 4))


def luma(color) -> float:
    r, g, b = color
    return (0.299 * r + 0.587 * g + 0.114 * b) / 255


class PeriodicNoise:
    """Bilinear value noise whose sample lattice wraps in both directions
    (scalar version, for the small hand-made textures)."""

    def __init__(self, width: int, height: int, grid: int, seed: int):
        self.width = width
        self.height = height
        self.grid_x = max(1, width // grid)
        self.grid_y = max(1, height // grid)
        rng = random.Random(seed)
        self.values = [[rng.uniform(-1, 1) for _ in range(self.grid_x)] for _ in range(self.grid_y)]

    def at(self, x: float, y: float) -> float:
        sx = (x % self.width) * self.grid_x / self.width
        sy = (y % self.height) * self.grid_y / self.height
        ix, iy = math.floor(sx), math.floor(sy)
        fx, fy = sx - ix, sy - iy
        fx, fy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)
        a = self.values[iy % self.grid_y][ix % self.grid_x]
        b = self.values[iy % self.grid_y][(ix + 1) % self.grid_x]
        c = self.values[(iy + 1) % self.grid_y][ix % self.grid_x]
        d = self.values[(iy + 1) % self.grid_y][(ix + 1) % self.grid_x]
        return (a * (1 - fx) + b * fx) * (1 - fy) + (c * (1 - fx) + d * fx) * fy


def noise(width: int, height: int, cell_x: float, seed: int, cell_y: float | None = None) -> np.ndarray:
    """The same value noise as a (height, width) array in -1..1, tiling both
    ways. `cell_y` larger or smaller than `cell_x` stretches it: brushed metal."""
    gx = max(1, round(width / cell_x))
    gy = max(1, round(height / (cell_y or cell_x)))
    values = np.random.default_rng(seed).uniform(-1, 1, (gy, gx))
    sx = np.arange(width) * gx / width
    sy = np.arange(height) * gy / height
    ix, iy = np.floor(sx).astype(int), np.floor(sy).astype(int)
    fx, fy = sx - ix, sy - iy
    fx, fy = fx * fx * (3 - 2 * fx), (fy * fy * (3 - 2 * fy))[:, None]
    x0, x1 = ix % gx, (ix + 1) % gx
    y0, y1 = (iy % gy)[:, None], ((iy + 1) % gy)[:, None]
    top = values[y0, x0] * (1 - fx) + values[y0, x1] * fx
    bottom = values[y1, x0] * (1 - fx) + values[y1, x1] * fx
    return top * (1 - fy) + bottom * fy


def smoothstep(t: np.ndarray) -> np.ndarray:
    t = np.clip(t, 0.0, 1.0)
    return t * t * (3 - 2 * t)


# ---- palette (author, 2026-11-03) -------------------------------------------
# Every colour the author gave, split into cold and warm runs. A texel's colour
# is not picked from a short list: it is interpolated along these runs by its
# lightness, its temperature (cold bluish-lilac iron <-> warm yellowish iron)
# and its corrosion, and only then snapped to PALETTE, the dense set of shades
# sampled from the same runs (several hundred, see `build_palette`). That is
# what gives the long soft transitions (author, 2.1.2 review: "30 shades at
# least; transitions too few and too sharp").
# Reference breakdown: docs/FOUNDRY-REFERENCE.md.

def run(hexes: list[str]) -> np.ndarray:
    return np.array(sorted((hex_color(h) for h in hexes), key=luma), dtype=float)


IRON_COLD = run(["#5f595d", "#666867", "#6d6f6a", "#86888a", "#989da0", "#a6a6a4", "#bfbdc0", "#c4c4c4", "#d1d0cf"])
IRON_WARM = run(["#605d56", "#64615c", "#696562", "#6b6b6a", "#7d7772", "#8f8f8d", "#b7b7b7", "#c7c5c4", "#d1d0cf"])
# Rotting iron: greyish browns; the cold run is lilac-grey, the warm run olive-yellow.
ROT_COLD = run(["#5f4e44", "#716664", "#72655d", "#756b6a", "#897b72", "#92756d", "#95897d"])
ROT_WARM = run(["#584c40", "#767062", "#857a68", "#8b7f6f", "#8c8074", "#95897d"])
MID_COLD = run(["#563c2f", "#644435", "#795d52", "#7c5f51"])
MID_WARM = run(["#503721", "#563927", "#655234", "#71604e", "#785d4c"])
DARK = run(["#290200", "#2b0e0a", "#321915", "#34110b", "#461c10", "#4c2111", "#51271b"])
SOOT = ((24, 14, 12), (34, 24, 21), (46, 38, 34))

# Where each stage peaks on the 0..1 corrosion scale. Rot gets the widest span:
# iron rots grey-brown first and only then rusts (author).
ROT_AT, RUST_AT = 0.4, 0.72
# The darkest crust is never pure DARK: the saturated maroon (#3c1a12 and its
# neighbours) read as a hard brush stroke (author, 2.1.2). It is mixed with
# dark brown rust and only reached in the hearts of the thickest crust.
CRUST_SOFTEN = 0.6


def along(colors: np.ndarray, t: np.ndarray) -> np.ndarray:
    """Colour at relative lightness t (0..1) along a dark-to-light run."""
    positions = np.linspace(0, 1, len(colors))
    t = np.clip(t, 0, 1)
    return np.stack([np.interp(t, positions, colors[:, k]) for k in range(3)], axis=-1)


def warm_cold(cold: np.ndarray, warm: np.ndarray, light: np.ndarray, temperature: np.ndarray) -> np.ndarray:
    w = ((np.clip(temperature, -1, 1) + 1) / 2)[..., None]
    return along(cold, light) * (1 - w) + along(warm, light) * w


def surface(c: np.ndarray, light: np.ndarray, temperature: np.ndarray) -> np.ndarray:
    """Continuous colour of a texel: corrosion c (0 iron .. 1 crust), lightness
    (0..1, the iron's own; rust keeps a compressed version of it) and
    temperature (-1 cold .. 1 warm)."""
    c = np.clip(c, 0, 1)
    # Iron warms as it starts to rot (a yellowish stain before the rust).
    t_iron = temperature + 0.6 * smoothstep(c / ROT_AT)
    iron = warm_cold(IRON_COLD, IRON_WARM, light, t_iron)
    rust_light = 0.5 + (light - 0.5) * 0.65
    rot = warm_cold(ROT_COLD, ROT_WARM, rust_light, temperature)
    mid = warm_cold(MID_COLD, MID_WARM, rust_light, temperature)
    dark = along(DARK, rust_light) * (1 - CRUST_SOFTEN) + warm_cold(MID_COLD, MID_WARM, rust_light * 0.5, temperature) * CRUST_SOFTEN
    a = smoothstep(c / ROT_AT)[..., None]
    b = smoothstep((c - ROT_AT) / (RUST_AT - ROT_AT))[..., None]
    d = smoothstep((c - RUST_AT) / (1 - RUST_AT))[..., None]
    color = iron * (1 - a) + rot * a
    color = color * (1 - b) + mid * b
    return color * (1 - d) + dark * d


def build_palette() -> np.ndarray:
    """Every shade a texture may use: the surface() colours sampled densely
    over corrosion x lightness x temperature, plus iron fading into soot (the
    girders' undersides). Near-duplicates (closer than 3 RGB units) merged."""
    cs = np.linspace(0, 1, 26)
    ls = np.linspace(0, 1, 18)
    ts = np.linspace(-1, 1, 5)
    c, l, t = np.meshgrid(cs, ls, ts, indexing="ij")
    colors = surface(c.ravel(), l.ravel(), t.ravel())
    soot = np.array(SOOT, dtype=float)
    iron = warm_cold(IRON_COLD, IRON_WARM, np.linspace(0, 0.5, 8), np.zeros(8))
    fades = [iron * (1 - k) + soot[i % 3] * k for i in range(3) for k in np.linspace(0.2, 1, 5)]
    colors = np.vstack([colors, *fades, soot])
    kept = np.empty((0, 3))
    for color in np.unique(np.round(colors), axis=0):
        if not len(kept) or np.abs(kept - color).sum(1).min() > 3:
            kept = np.vstack([kept, color])
    return kept


PALETTE = build_palette()


def snap(colors: np.ndarray, palette: np.ndarray | None = None) -> np.ndarray:
    """Nearest palette entry (PALETTE by default) for every texel of an (h, w, 3) array."""
    pal = PALETTE if palette is None else palette
    flat = colors.reshape(-1, 3)
    out = np.empty_like(flat)
    for start in range(0, len(flat), 40000):
        chunk = flat[start:start + 40000]
        d = ((chunk[:, None, :] - pal[None, :, :]) ** 2).sum(-1)
        out[start:start + 40000] = pal[d.argmin(1)]
    return out.reshape(colors.shape)


def to_image(colors: np.ndarray, alpha: np.ndarray | None = None, palette: np.ndarray | None = None) -> Image.Image:
    rgb = snap(colors, palette).astype(np.uint8)
    if alpha is None:
        return Image.fromarray(rgb, "RGB")
    a = np.clip(np.round(alpha * 255), 0, 255).astype(np.uint8)
    rgb[a == 0] = 0
    return Image.fromarray(np.dstack([rgb, a]), "RGBA")


# Small fixed sets for the hand-made bits (rivet, grille, tread).
IRON = [tuple(int(v) for v in c) for c in np.round(warm_cold(IRON_COLD, IRON_WARM, np.linspace(0, 1, 24), np.zeros(24)))]
IRON_DARK = [c for c in IRON if luma(c) < 0.47]
IRON_LIGHT = [c for c in IRON if luma(c) >= 0.6]
RUST_MID = [tuple(int(v) for v in c) for c in MID_WARM]
RUST_DARK = [tuple(int(v) for v in c) for c in DARK]


def pick(pool: list[Color], light: float, rng: random.Random, spread: float = 0.9) -> Color:
    position = max(0.0, min(1.0, light)) * (len(pool) - 1) + rng.uniform(-spread, spread)
    index = math.floor(position)
    if rng.random() < position - index:
        index += 1
    return pool[max(0, min(len(pool) - 1, index))]


def temperature_map(width: int, height: int, seed: int) -> np.ndarray:
    """Slow cold/warm drift over the iron: some stretches bluish-lilac, some
    yellowish (author: "sometimes cold, a bit rotten; sometimes warm")."""
    return np.clip(0.95 * noise(width, height, 160, seed) + 0.35 * noise(width, height, 40, seed + 1), -1, 1)


def iron_light(width: int, height: int, seed: int, level: float = 0.52, contrast: float = 1.0,
               sheen_amount: float = 0.17) -> np.ndarray:
    """Relative lightness of bare iron, 0..1, tiling both ways, 1 texel = 1 px.

    What makes it read as metal rather than concrete (author, 2026-11-03):
    light lies in long horizontal sheen bands (rolled, brushed sheet), every
    row has its own brush streaks, and there are thin scratches and pits with
    a lit lip. Concrete is the opposite: round, soft, the same every way."""
    rng = np.random.default_rng(seed)
    v = level + contrast * (
        sheen_amount * noise(width, height, max(16, width / 2), seed + 1, max(8, height / 4))
        + 0.08 * noise(width, height, max(16, width / 2), seed + 2, max(3, height / 14))
        + 0.05 * noise(width, height, 32, seed + 3)
        + 0.05 * noise(width, height, 48, seed + 4, 1)
    ) + rng.uniform(-0.05, 0.05, (height, width))
    r = random.Random(seed + 5)

    def add(xs, ys, amount: float) -> None:
        np.add.at(v, (np.asarray(ys) % height, np.asarray(xs) % width), amount)

    # Brush streaks: runs along a row, a touch lighter or darker.
    for _ in range(width * height // 110):
        x0, y0 = r.randrange(width), r.randrange(height)
        length = r.randrange(10, 60)
        add(np.arange(x0, x0 + length), np.full(length, y0), r.choice((-1, 1)) * r.uniform(0.03, 0.07) * contrast)
    # Scratches: thin bright lines with a darker texel under them.
    for _ in range(max(1, width * height // 22000)):
        x0, y0 = r.randrange(width), r.randrange(height)
        dx = r.uniform(0.85, 1.0) * r.choice((-1, 1))
        dy = r.uniform(-0.4, 0.4)
        steps = np.arange(r.randrange(16, 50))
        xs, ys = np.round(x0 + dx * steps).astype(int), np.round(y0 + dy * steps).astype(int)
        add(xs, ys, 0.1 * contrast)
        add(xs, ys + 1, -0.06 * contrast)
    # Pits: a darker texel with a lit lower-right lip.
    for _ in range(width * height // 900):
        x, y = r.randrange(width), r.randrange(height)
        add([x], [y], -0.18 * contrast)
        add([x + 1], [y + 1], 0.07 * contrast)
    return np.clip(v, 0, 1)


def dither(shape: tuple[int, int], seed: int, amount: float) -> np.ndarray:
    return np.random.default_rng(seed).uniform(-amount, amount, shape)


def grain(shape: tuple[int, int], seed: int) -> np.ndarray:
    """Texel-scale mottle, about -1..1: clumps of 1-3 texels plus single-texel
    noise. Added to corrosion and to rust lightness it keeps the pixel-art
    grain (author liked it, 2.0.5) while the colour ladder itself stays smooth."""
    h, w = shape
    return 0.55 * noise(w, h, 3, seed) + 0.25 * noise(w, h, 1.5, seed + 1) + dither(shape, seed + 2, 0.45)


def plate(base: int = 1100) -> Image.Image:
    """Bare iron plate, 256 texels shown at 256 px. Clean: rust lives on the
    edges (the rust strips). A 256 px tile repeats on a tall panel, so its
    sheen is low: a big bright band would show the repeat."""
    size = 256
    light = iron_light(size, size, base, level=0.5, sheen_amount=0.06)
    temp = 0.6 * temperature_map(size, size, base + 7)
    return to_image(surface(np.zeros((size, size)), light, temp))


FRAME_SIZE = 832
FRAME_BORDER = 32


def plate_frame(seed: int, bias: float, depth: float, gaps: float,
                runnels: int, blisters: float) -> Image.Image:
    """A nine-slice rust border, 32 texels deep (32 px). The middle strip of
    every side (768 texels) tiles along its length.

    From the edge in: crust, rust, then rotting iron as a see-through stain
    over the plate, then clean iron; every step a long soft gradient.

    bias     shifts the whole ladder: + older and darker, - younger, more rot
    depth    typical reach of the crust from the edge, in texels
    gaps     0..1, how much of the edge is clean steel between rust patches
    runnels  drips running down from the top edge and the sides
    blisters 0..1, rotting (light) flakes inside the crust
    """
    size, border = FRAME_SIZE, FRAME_BORDER
    middle = size - 2 * border
    index = np.arange(size)
    u = (index - border) % middle

    def edge(i: int) -> np.ndarray:
        side = noise(middle, 1, 24, seed + i)[0][u]
        fine = noise(middle, 1, 8, seed + 20 + i)[0][u]
        swell = noise(middle, 1, 192, seed + 30 + i)[0][u]
        patch = noise(middle, 1, 48, seed + 10 + i)[0][u] * 0.5 + 0.5
        reach = depth + 6.0 * side + 4.4 * fine + 7.0 * swell
        t = smoothstep((patch - (gaps - 0.22)) / 0.44)
        return 2.4 + (reach - 2.4) * t

    reach = [edge(i) for i in range(4)]
    y, x = np.mgrid[0:size, 0:size]
    corner = ((x < border) | (x >= size - border)) & ((y < border) | (y >= size - border))
    best = np.zeros((size, size))
    for distance, r in ((y, reach[0][x]), (size - 1 - y, reach[1][x]), (x, reach[2][y]), (size - 1 - x, reach[3][y])):
        r = np.clip(r + 6.0 * corner, 1.2, 22.0)
        # 1 at the edge, ~0.4 at the crust's reach, 0 well past it: the rot runs
        # on beyond the rust before the iron is clean.
        local = (r + 9.0 - distance) / (r + 9.0)
        best = np.maximum(best, np.where(distance < border, local, 0))
    inner = np.minimum(np.minimum(y, size - 1 - y), np.minimum(x, size - 1 - x))
    fleck = 0.7 * noise(size, size, 8, seed + 40) + 0.3 * noise(size, size, 3, seed + 41)
    inner_fade = np.clip((30.0 - inner) / 8.0, 0, 1)
    g = grain((size, size), seed + 42)
    c = (np.clip(best, 0, 1) ** 1.25 + 0.14 * fleck + bias + 0.14 * g) * inner_fade
    if blisters:
        flake = (fleck > 0.62 - blisters * 0.4) & (inner >= 6)
        c = np.where(flake, np.minimum(c, 0.42), c)

    rng = random.Random(seed)
    for _ in range(runnels * middle // 192):
        if rng.random() < 0.35:
            x0 = rng.choice((rng.randrange(4, 14), size - 1 - rng.randrange(4, 14)))
            y0 = rng.randrange(border, size - border - 40)
            length = rng.randrange(16, 40)
        else:
            x0 = rng.randrange(border, size - border)
            y0 = rng.randrange(4, 12)
            length = rng.randrange(10, border - y0)
        width = rng.choice((1, 2, 2, 3))
        phase = rng.uniform(0, math.tau)
        for step in range(length):
            yy = y0 + step
            for offset in range(width):
                xx = x0 + offset + round(1.4 * math.sin(step * 0.28 + phase))
                if not (0 <= xx < size and yy < size) or (border <= xx < size - border and border <= yy < size - border):
                    continue
                # strongest at the source, thinning to a rot stain at the tip
                c[yy, xx] = max(c[yy, xx], 0.9 - 0.6 * step / length - 0.08 * abs(offset - width / 2))

    c[(x >= border) & (x < size - border) & (y >= border) & (y < size - border)] = 0
    light = 0.5 + 0.25 * fleck + 0.14 * grain((size, size), seed + 43)
    temp = temperature_map(size, size, seed + 44)
    alpha = smoothstep(c / 0.34) * np.where(c > 0.02, 1, 0)
    return to_image(surface(c, light, temp), alpha)


FRAMES = {
    # name: (seed, bias, depth, gaps, runnels, blisters); shipped as rust-<n>-{t,b,l,r}.png
    "plate-frame.png": (2200, 0.06, 18.0, 0.18, 5, 0.3),     # thick old crust
    "plate-frame-2.png": (2300, 0.0, 14.0, 0.35, 3, 0.6),    # patchy, flaking
    "plate-frame-3.png": (2400, -0.08, 12.0, 0.55, 7, 0.2),  # mostly rot, streaks
    "plate-frame-4.png": (2500, 0.1, 15.0, 0.25, 2, 0.5),    # dark scale
    "plate-frame-5.png": (2600, -0.04, 9.0, 0.62, 4, 0.4),   # mostly clean, rust in spots
}


def rust_sheet(seed: int = 4100, density: float = 0.34) -> Image.Image:
    """The home rack: iron with rust patches on it; every patch's rim is
    rotting iron, its heart rust, crust only at the very core. 768 texels,
    shown at 768 px. Tiles both ways."""
    size = 768
    light = iron_light(size, size, seed, level=0.46)
    temp = temperature_map(size, size, seed + 7)
    cover = (0.55 * noise(size, size, 128, seed + 1) + 0.32 * noise(size, size, 48, seed + 2)
             + 0.18 * noise(size, size, 16, seed + 3) + density)
    c = (cover + 0.22) / 0.7 + 0.08 * noise(size, size, 6, seed + 4) + 0.12 * grain((size, size), seed + 5)
    c = np.clip(c, 0, 1)
    # Drips: rust running down out of a patch, thinning out.
    rng = random.Random(seed + 6)
    for _ in range(40):
        x0, y0 = rng.randrange(size), rng.randrange(size)
        if c[y0, x0] < 0.45:
            continue
        length = rng.randrange(14, 48)
        for step in range(length):
            yy = (y0 + step) % size
            for xx in (x0, (x0 + 1) % size):
                c[yy, xx] = max(c[yy, xx], c[y0, x0] - 0.55 * step / length)
    rust_mottle = 0.12 * grain((size, size), seed + 8) * np.clip(c * 2, 0, 1)
    return to_image(surface(c, 0.2 + 0.7 * light + rust_mottle, temp))


def girder(width: int, rows: list[float], bias: list[float], seed: int, rust: float,
           edge_rust: list[float] | None = None) -> Image.Image:
    """A girder seen side-on, 1 texel = 1 px (halved to 2 px later). `rows` is
    the lightness of each texel row from the lit top edge to the dark
    underside (< 0 goes into soot); `bias` per row, how readily that row
    rusts; `rust` scales the crust.

    Drawn with the same recipe as the rack and the plates (2.1.8): crust in
    broad soft patches, the same grain strength, rust with its own soft
    lightness. Until 2.1.7 the crust was chosen almost texel by texel (fine
    noise, strong grain, a different crust pattern every two rows) and the
    rust copied the girder's striped light, so neighbouring texels jumped
    from near-white iron to dark rust: measured neighbour contrast was ~5x
    the rest of the skin, and the author saw the frame as "more pixelated"."""
    depth = len(rows)
    rows_a = np.array(rows)[:, None]
    bias_a = np.array(bias)[:, None]
    streaks = iron_light(width, max(16, depth), seed, level=0.0, contrast=0.45)[:depth]
    # Same brightness band as the plates: lit edge bright, body mid grey.
    level = np.clip(0.18 + 0.62 * (rows_a + streaks), 0, 1)
    temp = temperature_map(width, depth, seed + 7)
    # Ragged patches over about two thirds of the length (2.0.6), not round spots.
    patches = (0.45 * noise(width, depth, 64, seed + 3, depth * 2)
               + 0.35 * noise(width, depth, 20, seed + 4, max(4, depth / 2))
               + 0.2 * noise(width, depth, 7, seed + 5, 3))
    if edge_rust is None:
        c = (patches + bias_a) * rust
        c = np.clip((c + 0.42) / 0.8 + 0.12 * grain((depth, width), seed + 6), 0, 1)
    else:
        # 2.2.0 (author): rust only where the girder meets the interface, none
        # towards the open edge of the window. `edge_rust` is the corrosion
        # each row reaches; ragged patches vary it along the length, and the
        # ladder turns it into rot first, then rust, as it nears the edge.
        reach = np.array(edge_rust)[:, None]
        c = np.clip(reach * (0.55 + 0.75 * (0.5 + 0.5 * patches))
                    + 0.08 * grain((depth, width), seed + 6) - 0.03, 0, 1)
    # Rust does not keep the girder's lit rows: it has its own soft light.
    rust_light = 0.3 + 0.6 * level.mean() + 0.12 * noise(width, depth, 10, seed + 8) + 0.05 * grain((depth, width), seed + 9)
    light = level * (1 - smoothstep(c / 0.5)) + rust_light * smoothstep(c / 0.5)
    colors = surface(c, np.clip(light, 0, 1), temp)
    soot = np.array(SOOT[1], dtype=float)
    under = np.clip(-rows_a * 6, 0, 1)[..., None]  # rows below 0 fall into soot
    colors = colors * (1 - under * 0.7) + soot * under * 0.7
    colors[-1] = colors[-1] * 0.55 + soot * 0.45
    return to_image(colors)


def doubled(rows: list[float]) -> list[float]:
    """A row profile at twice the texels: every step gets its in-between."""
    out: list[float] = []
    for i, value in enumerate(rows):
        nxt = rows[min(i + 1, len(rows) - 1)]
        out += [value, (value + nxt) / 2 if i + 1 < len(rows) else value]
    return out


def beam_h() -> Image.Image:
    """A girder between zones, 5 texels high: lit top edge, body, dark
    underside. Interface on both sides, so a little rust along both long
    edges and clean iron in the middle (2.2.0). 192 texels long."""
    rows = [0.92, 0.7, 0.55, 0.4, -0.05]
    rust = [0.5, 0.22, 0.1, 0.22, 0.5]
    return girder(384, resampled(rows, 10), resampled(rows, 10), 4401, 1.0, resampled(rust, 10))


def resampled(profile: list[float], count: int) -> list[float]:
    """A row profile stretched to `count` rows by linear interpolation."""
    return list(np.interp(np.linspace(0, len(profile) - 1, count), np.arange(len(profile)), profile))


# ---- the window frame bar: iron going to rust at the interface (2.2.1) ----
# The author: the iron first goes white-grey and dark-blue / light-blue
# metallic, and only then, softly, into the rust that lines the inside of the
# frame. That cool tarnish is a run of its own, used only by the frame bar, in
# a palette of its own (PALETTE + the bar's shades), so every other texture
# keeps exactly its colours.
BLUE_STEEL = run(["#4a525c", "#56606b", "#636e7a", "#717d89", "#808b97", "#909ba6", "#a2abb4", "#b5bcc3", "#c8cdd2"])


def bar_surface(c: np.ndarray, light: np.ndarray, temperature: np.ndarray) -> np.ndarray:
    """The bar's colour: clean iron (c 0), a cool blue-steel tarnish (c ~0.1-0.3),
    then the usual ladder (rot, rust, soft crust) squeezed into the rest. Rust
    keeps only part of the cylinder's light: a crust does not shine."""
    c = np.clip(c, 0, 1)
    tarnish = smoothstep(c / 0.12) * (1 - smoothstep((c - 0.3) / 0.16))
    rest = np.clip((c - 0.2) / 0.8, 0, 1)
    dull = smoothstep(rest / 0.4)
    rust_light = light * (1 - 0.45 * dull) + 0.25 * dull
    base = surface(rest, np.clip(rust_light, 0, 1), temperature)
    blue = along(BLUE_STEEL, light)
    w = (0.7 * tarnish)[..., None]
    return base * (1 - w) + blue * w


def build_bar_palette() -> np.ndarray:
    """PALETTE plus the bar's own shades (tarnish, and every stage in shadow)."""
    cs = np.linspace(0, 1, 40)
    ls = np.linspace(0, 1, 20)
    ts = np.linspace(-1, 1, 5)
    c, l, t = np.meshgrid(cs, ls, ts, indexing="ij")
    colors = [bar_surface(c.ravel(), l.ravel(), t.ravel())]
    soot = np.array(SOOT[1], dtype=float)
    for cc in (0.0, 0.15, 0.25, 0.5, 0.8):
        dim = bar_surface(np.full(20, cc), np.linspace(0, 0.4, 20), np.zeros(20))
        colors += [dim * (1 - k) + soot * k for k in np.linspace(0.2, 0.75, 6)]
    kept = PALETTE.copy()
    for color in np.unique(np.round(np.vstack(colors)), axis=0):
        if np.abs(kept - color).sum(1).min() > 3:
            kept = np.vstack([kept, color])
    return kept


BAR_PALETTE = build_bar_palette()


def bar_light(length: int, depth: int, seed: int) -> np.ndarray:
    """Lightness of the round bar, 0..1. Across: a lit cylinder (diffuse light
    from above, a specular band on the upper shoulder, a faint reflected band
    low down, occlusion at both edges). Along: slow sheen drift, shorter
    patches of wear, brushing, scratches and pits."""
    t = (np.arange(depth) + 0.5) / depth * 2 - 1  # -1 top edge .. 1 bottom edge
    ny, nz = t, np.sqrt(np.clip(1 - t * t, 0, 1))
    ly, lz = -0.55, 0.835  # light from above and in front
    diffuse = np.clip(ny * ly + nz * lz, 0, 1)
    spec = np.exp(-(((t + 0.42) / 0.16) ** 2))
    bounce = 0.12 * np.exp(-(((t - 0.7) / 0.14) ** 2))
    edge = smoothstep((1 - np.abs(t)) / 0.22)
    across = (0.08 + 0.62 * diffuse + 0.32 * spec + bounce) * (0.35 + 0.65 * edge)
    light = np.repeat(across[:, None], length, axis=1)
    light = (light + 0.08 * noise(length, depth, 90, seed + 1, depth * 4)
             + 0.05 * noise(length, depth, 24, seed + 2, depth)
             + 0.025 * noise(length, depth, 6, seed + 6, depth / 3))
    return light + iron_light(length, depth, seed + 3, level=0.0, contrast=0.45, sheen_amount=0.0)


def bar_shadow(colors: np.ndarray, light: np.ndarray) -> np.ndarray:
    """Below the iron ramp's darkest grey the bar falls into soot (its shadow side)."""
    soot = np.array(SOOT[1], dtype=float)
    dark = smoothstep((0.3 - light) / 0.3)[..., None]
    return colors * (1 - 0.75 * dark) + soot * 0.75 * dark


def drip(c: np.ndarray, x: int, y: int, dx: int, dy: int, length: int, start: float, rng: random.Random,
         wrap_x: bool = True) -> None:
    """A rust run from (x, y) in direction (dx, dy): strongest at its source,
    thinning to a faint stain; it wanders a texel now and then."""
    h, w = c.shape
    for step in range(length):
        if rng.random() < 0.18:
            if dx:
                y += rng.choice((-1, 1))
            else:
                x += rng.choice((-1, 1))
        if not 0 <= y < h:
            return
        if not wrap_x and not 0 <= x < w:
            return
        xx = x % w
        # never thinner than rot: a run fades brown, not into the blue tarnish
        value = 0.34 + (start - 0.34) * (1 - step / length) ** 0.8
        c[y, xx] = max(c[y, xx], value)
        x, y = x + dx, y + dy


def bar_rust(length: int, depth: int, seed: int, rust_side: str | None, drip_along: bool) -> np.ndarray:
    """Corrosion of the bar, 0..1 (see round_bar)."""
    c = np.zeros((depth, length))
    if rust_side:
        rows = np.arange(depth)[:, None]
        d = rows if rust_side == "top" else depth - 1 - rows
        # How deep the transition reaches, varying along the bar at three scales.
        front = (7.0 + 2.6 * noise(length, 1, 48, seed + 10) + 1.6 * noise(length, 1, 14, seed + 11)
                 + 0.8 * noise(length, 1, 4, seed + 12))
        # A long, soft ramp: crust only in the edge row or two, then rust, rot,
        # the blue tarnish, and clean iron by the middle of the bar.
        base = np.clip((front + 2 - d) / (front + 2), 0, 1) ** 1.1 * 0.84
        # Patches of several sizes: the gradient is uneven, blotchy in places.
        patches = (0.13 * noise(length, depth, 10, seed + 13, 4) + 0.1 * noise(length, depth, 3, seed + 14, 2)
                   + 0.06 * noise(length, depth, 30, seed + 15, depth))
        c = np.clip(base * (1 + 0.08 * more) + patches * smoothstep(base / 0.25), 0, 1)
    # Rare stains, each its own shape, some with a run or two.
    rng = random.Random(seed + 20)
    yy, xx = np.mgrid[0:depth, 0:length]
    for k in range(max(2, length // 110)):
        cx, cy = rng.uniform(0, length), rng.uniform(depth * 0.25, depth * 0.75)
        rx, ry = rng.uniform(1.5, 4.5), rng.uniform(1.0, 2.6)
        peak = rng.uniform(0.45, 0.8)
        ddx = (xx - cx + length / 2) % length - length / 2
        r = np.sqrt((ddx / rx) ** 2 + ((yy - cy) / ry) ** 2) + 0.35 * noise(length, depth, 3, seed + 30 + k)
        c = np.maximum(c, peak * smoothstep(1.2 - r))
        for _ in range(rng.choice((0, 1, 1, 2))):
            if drip_along:
                drip(c, round(cx), round(cy + rng.uniform(-1, 1)), -1, 0, rng.randrange(6, 22), peak * 0.85, rng)
            else:
                drip(c, round(cx + rng.uniform(-rx, rx)), round(cy), 0, 1, rng.randrange(3, depth), peak * 0.85, rng)
    return np.clip(c + 0.03 * grain((depth, length), seed + 7) * smoothstep(c / 0.1), 0, 1)


def round_bar(length: int, depth: int, seed: int, rust_side: str | None = None,
              drip_along: bool = False) -> Image.Image:
    """A round iron bar seen side-on, drawn directly at its final texels (2 px
    each on screen). Not drawn at 1 px and halved like the other surfaces:
    averaging 2x2 wiped the dither between neighbouring tones and left flat
    bands with steps between them across the bar (2.2.0).

    rust_side "top" / "bottom" (2.2.1): the edge that meets the interface. From
    it the iron goes, unevenly and in patches of several sizes, through a cool
    blue-steel tarnish and rot into the rust that lines the inside of the
    frame. A few rare stains, all different, sit on the bar too.
    drip_along: runs go along the bar (-x) instead of across it (+y): on the
    side bars, turned a quarter, -x is down on screen."""
    light = bar_light(length, depth, seed)
    temp = np.clip(1.1 * temperature_map(length, depth, seed + 5), -1, 1)
    c = bar_rust(length, depth, seed, rust_side, drip_along)
    # Stochastic dither of about one palette step: neighbouring tones mix
    # texel by texel where the light crosses from one to the next.
    lit = light + dither((depth, length), seed + 4, 0.045)
    colors = bar_shadow(bar_surface(c, np.clip(lit, 0, 1), temp), lit)
    return to_image(colors, palette=BAR_PALETTE)


def corner_stain(seed: int, at_end: bool, rust_side: str, drip_along: bool, length: int = 48, depth: int = 16) -> Image.Image:
    """A see-through rust stain for one end of a frame bar, in the bar's own
    coordinates (length along x, 16 rows across, lit like the bar): rust
    gathers in the window's corners and runs from them (2.2.1)."""
    light = bar_light(length, depth, seed)
    temp = np.clip(1.1 * temperature_map(length, depth, seed + 5), -1, 1)
    yy, xx = np.mgrid[0:depth, 0:length].astype(float)
    ex = length - 1 if at_end else 0
    ey = 0 if rust_side == "top" else depth - 1
    reach = 20 + 5 * noise(length, depth, 8, seed + 1)
    r = np.sqrt((xx - ex) ** 2 + ((yy - ey) / 2.2) ** 2)
    c = np.clip((reach - r) / reach, 0, 1) ** 0.9
    c = np.clip(c + (0.12 * noise(length, depth, 3, seed + 2) + 0.08 * noise(length, depth, 8, seed + 3))
                * smoothstep(c / 0.2), 0, 1)
    rng = random.Random(seed + 4)
    for _ in range(rng.choice((2, 3))):
        if drip_along:
            x0 = ex - rng.randrange(1, 6) if at_end else ex + rng.randrange(1, 6)
            drip(c, x0, rng.randrange(2, depth - 2), -1, 0, rng.randrange(10, 30), rng.uniform(0.7, 0.9), rng, wrap_x=False)
        else:
            x0 = ex - rng.randrange(1, 12) if at_end else ex + rng.randrange(1, 12)
            drip(c, x0, 0, 0, 1, rng.randrange(6, depth), rng.uniform(0.7, 0.9), rng, wrap_x=False)
    lit = light + dither((depth, length), seed + 6, 0.045)
    colors = bar_shadow(bar_surface(c, np.clip(lit, 0, 1), temp), lit)
    return to_image(colors, smoothstep((c - 0.04) / 0.22), palette=BAR_PALETTE)


def frame_h() -> Image.Image:
    """The bottom girder of the window: a round iron bar 16 texels thick
    (32 px, `--frame`) and 384 texels long (768 px), 2 px per texel. Its top
    edge meets the interface and rusts (2.2.1)."""
    return round_bar(384, 16, 4501, rust_side="top")


def frame_side(right: bool) -> Image.Image:
    """A side girder: the bar turned a quarter counter-clockwise, so its lit
    top lands on the left (light from the top-left everywhere) and its x runs
    up the screen. The interface edge is the right column on the left girder
    (the bar's bottom rows) and the left column on the right one (its top)."""
    bar = round_bar(384, 16, 4511 if right else 4521, rust_side="top" if right else "bottom", drip_along=True)
    return bar.transpose(Image.Transpose.ROTATE_90)


def elbow(cx: float, cy: float, seed: int, size: int = 16) -> Image.Image:
    """A bend of the round frame bar for a bottom corner of the window (2.2.3),
    so the side girder turns into the bottom one instead of butting into it.

    The square is the end of the bottom girder under a side girder; the bend
    is a quarter torus round (cx, cy), the inner corner where the page is, of
    the bar's thickness. Light is the bars' own cylinder model taken in 3D,
    light (-0.55, -0.55, 0.835) in screen x, y, z: at the vertical end it is
    exactly the side girder's profile (lit on the left), at the horizontal end
    exactly the bottom girder's (lit on top), and it turns smoothly between.
    Rust on the inner side continues the girders' interface rust."""
    yy, xx = np.mgrid[0:size, 0:size].astype(float) + 0.5
    vx, vy = xx - cx, yy - cy
    r = np.hypot(vx, vy)
    ux, uy = vx / np.maximum(r, 1e-6), vy / np.maximum(r, 1e-6)
    t = np.clip(r / size * 2 - 1, -1, 1)  # -1 inner surface .. 1 outer surface
    nz = np.sqrt(np.clip(1 - t * t, 0, 1))
    lin = t * (ux * -0.55 + uy * -0.55)  # in-plane part of n . L
    diffuse = np.clip(lin + nz * 0.835, 0, 1)
    t_lit = -lin / 0.55  # the straight bars' "across" coordinate: -1 on the lit edge
    spec = np.exp(-(((t_lit + 0.42) / 0.16) ** 2))
    bounce = 0.12 * np.exp(-(((t_lit - 0.7) / 0.14) ** 2))
    edge = smoothstep((1 - np.abs(t)) / 0.22)
    light = (0.08 + 0.62 * diffuse + 0.32 * spec + bounce) * (0.35 + 0.65 * edge)
    # Past the outer surface (the very corner of the window) only shadow.
    light = light * np.clip(1 - (r - size) / 3, 0, 1)
    light = light + iron_light(size, size, seed, level=0.0, contrast=0.45, sheen_amount=0.0)
    temp = np.clip(1.1 * temperature_map(size, size, seed + 5), -1, 1)
    # Interface rust from the inner side, as on the girders (front ~7 texels).
    front = 7.0 + 1.5 * noise(size, size, 6, seed + 1)
    c = np.clip((front + 2 - r) / (front + 2), 0, 1) ** 1.1 * 0.84
    c = np.clip(c + 0.1 * noise(size, size, 3, seed + 2) * smoothstep(c / 0.25), 0, 1)
    lit = light + dither((size, size), seed + 4, 0.045)
    colors = bar_shadow(bar_surface(c, np.clip(lit, 0, 1), temp), lit)
    return to_image(colors, palette=BAR_PALETTE)


# The window resizes since 2.3.9 (D-058): the frame tube is drawn for the
# largest window we expect (5K) and shown at 2 px per texel, the girders cut
# out of it from the bottom corners (App.svelte), so the bends always sit in
# the corners and nothing is stretched.
FRAME_MAX_WINDOW = (5120, 2880)


def frame_whole(seed: int = 4501, window: tuple[int, int] | None = None) -> Image.Image:
    """The window frame below the title bar as one object (2.2.4): the left
    girder, a bend, the bottom girder, a bend, the right girder, one round
    iron tube drawn in one picture for the fixed window.

    The author: the joints were worse than ever; make the frame one object and
    make the joints soft, colours in the same tone family on both sides of a
    joint. Until 2.2.3 the frame was pieces (side bars, bottom bar, bends,
    corner stains), each with its own noise, sheen, rust and tint, so the
    tone jumped at every joint.

    Everything here is measured along the tube by one coordinate s (texels,
    from the top of the left girder, round the bottom, up the right one) and
    across it by a (0 at the edge that meets the page, 1 at the window edge).
    All the along-the-bar variation (sheen drift, brushing, temperature, rust
    front, stains) is drawn once on a straight strip of that length and read
    back through (s, a), so nothing can jump at a joint. The light is the
    girders' lit cylinder taken in 3D with the light (-0.55, -0.55, 0.835):
    the left girder is lit on its outer side, the bottom and the right ones
    on the side towards the page, as before, and the bends turn between them.
    A bend's cross-sections follow a rounded square (|p|_4), so the bend fills
    its corner square without a dark wedge. The joints get a light rust that
    carries on through the bend from one girder into the next."""
    layout = json.loads(LAYOUT.read_text(encoding="utf-8"))["frame"]
    if window:
        # The same frame for a bigger window: title bar and girder sizes stay.
        layout = {**layout, "w": window[0], "sideH": window[1] - layout["y"] - layout["bottomH"]}
    width = round(layout["w"]) // 2  # texels
    side = round(layout["sideH"]) // 2
    thick = round(layout["sideW"]) // 2
    height = side + thick
    # A bend turns round a centre inside the page (inner radius R0), so no
    # point of the visible frame sits on the bend's axis, where the direction
    # of the tube is undefined (2.2.4: with the centre at the inner corner the
    # light and the s coordinate jumped in the texels round it).
    r0 = 6
    arc = (r0 + thick / 2) * np.pi / 2  # centreline length of a bend
    straight_side = side - r0
    straight_bottom = width - 2 * (thick + r0)
    total = round(2 * straight_side + 2 * arc + straight_bottom)  # length of the tube along s
    s_bottom = straight_side + arc  # where the bottom girder starts
    s_right = s_bottom + straight_bottom + arc  # where the right girder starts (going up)

    yy, xx = np.mgrid[0:height, 0:width].astype(float) + 0.5
    s = np.full((height, width), np.nan)
    a = np.zeros((height, width))
    ox = np.zeros((height, width))
    oy = np.zeros((height, width))
    in_frame = (xx < thick) | (xx > width - thick) | (yy >= side)
    yc = side - r0
    for is_left in (True, False):
        xc = thick + r0 if is_left else width - thick - r0
        dx = (xc - xx) if is_left else (xx - xc)
        dy = yy - yc
        bend = in_frame & (dx > 0) & (dy > 0)
        straight_v = in_frame & (dy <= 0) & ((xx < thick) if is_left else (xx > width - thick))
        if is_left:
            s[straight_v] = yy[straight_v]
            a[straight_v] = ((thick - xx) / thick)[straight_v]
            ox[straight_v] = -1
        else:
            s[straight_v] = (s_right + (yc - yy))[straight_v]
            a[straight_v] = ((xx - (width - thick)) / thick)[straight_v]
            ox[straight_v] = 1
        dxp, dyp = np.maximum(dx, 0), np.maximum(dy, 0)
        rho = (dxp ** 4 + dyp ** 4) ** 0.25  # rounded-square bend: it fills its corner
        phi = np.arctan2(dyp, dxp) / (np.pi / 2)  # 0 on the side girder, 1 on the bottom one
        s[bend] = (straight_side + phi * arc)[bend] if is_left else (s_bottom + straight_bottom + (1 - phi) * arc)[bend]
        a[bend] = np.clip((rho - r0) / thick, 0, 1)[bend]
        gx, gy = dxp ** 3, dyp ** 3
        g = np.maximum(np.hypot(gx, gy), 1e-9)
        ox[bend] = ((-gx if is_left else gx) / g)[bend]
        oy[bend] = (gy / g)[bend]
    flat = in_frame & (yy >= side) & (xx >= thick + r0) & (xx <= width - thick - r0)
    s[flat] = (s_bottom + (xx - (thick + r0)))[flat]
    a[flat] = ((yy - side) / thick)[flat]
    oy[flat] = 1
    tube = ~np.isnan(s)
    s = np.where(tube, s, 0)

    # Light across the tube, physically, from its local outward direction.
    tc = 2 * np.clip(a, 0, 1) - 1
    nz = np.sqrt(np.clip(1 - tc * tc, 0, 1))
    lin = tc * (ox * -0.55 + oy * -0.55)
    diffuse = np.clip(lin + nz * 0.835, 0, 1)
    t_lit = -lin / 0.55
    spec = np.exp(-(((t_lit + 0.42) / 0.16) ** 2))
    bounce = 0.12 * np.exp(-(((t_lit - 0.7) / 0.14) ** 2))
    edge = smoothstep((1 - np.abs(tc)) / 0.22)
    across = (0.08 + 0.62 * diffuse + 0.32 * spec + bounce) * (0.35 + 0.65 * edge)

    # Everything along the tube, drawn once on a straight strip and read back.
    si = np.clip(np.round(s).astype(int), 0, total - 1)
    ri = np.clip((a * thick).astype(int), 0, thick - 1)  # row 0 meets the page
    detail = (0.08 * noise(total, thick, 90, seed + 1, thick * 4) + 0.05 * noise(total, thick, 24, seed + 2, thick)
              + 0.025 * noise(total, thick, 6, seed + 6, thick / 3)
              + iron_light(total, thick, seed + 3, level=0.0, contrast=0.45, sheen_amount=0.0))
    temp_strip = np.clip(1.1 * temperature_map(total, thick, seed + 5), -1, 1)
    rust_strip = frame_rust(total, thick, seed, joints=(0, straight_side + arc / 2, s_right - arc / 2, total),
                            rustier_until=s_bottom)
    light = across + detail[ri, si] + dither((height, width), seed + 4, 0.045)
    colors = bar_shadow(bar_surface(rust_strip[ri, si], np.clip(light, 0, 1), temp_strip[ri, si]), light)
    return to_image(colors, np.where(tube, 1.0, 0.0), palette=BAR_PALETTE)


def frame_rust(length: int, depth: int, seed: int, joints: tuple[float, ...],
               rustier_until: float = 0.0) -> np.ndarray:
    """Corrosion along the straightened frame tube (row 0 meets the page): the
    girders' interface rust (2.2.1), a few rare stains of their own shape, and
    a light rust round every joint that runs on through it from one girder to
    the next, fading out along both (2.2.4). No runs: on a straightened tube
    "down" differs from girder to girder.

    rustier_until (2.2.7, author: the right girder is rusty enough, the left
    one needs just a little more): along s up to there, the left girder, the
    rust reaches a little deeper and is a little heavier, fading out through
    the bend so the joint stays soft."""
    rows = np.arange(depth)[:, None]
    s = np.arange(length)[None, :]
    front = (7.0 + 2.6 * noise(length, 1, 48, seed + 10) + 1.6 * noise(length, 1, 14, seed + 11)
             + 0.8 * noise(length, 1, 4, seed + 12))
    near_joint = sum(np.exp(-(((s - j) / 26.0) ** 2)) for j in joints)
    front = front + 4.0 * near_joint  # the rust reaches a little deeper at a joint
    more = 1 - smoothstep((s - (rustier_until - 40)) / 50.0) if rustier_until else 0 * s
    front = front + 1.8 * more
    base = np.clip((front + 2 - rows) / (front + 2), 0, 1) ** 1.1 * 0.84
    patches = (0.13 * noise(length, depth, 10, seed + 13, 4) + 0.1 * noise(length, depth, 3, seed + 14, 2)
               + 0.06 * noise(length, depth, 30, seed + 15, depth))
    c = np.clip(base * (1 + 0.08 * more) + patches * smoothstep(base / 0.25), 0, 1)
    # A light veil of rot over the whole cross-section at a joint.
    c = np.maximum(c, 0.3 * near_joint * (0.85 + 0.3 * noise(length, depth, 8, seed + 16, 4)))
    rng = random.Random(seed + 20)
    yy, xx = np.mgrid[0:depth, 0:length]
    for k in range(max(2, length // 260)):
        cx, cy = rng.uniform(0, length), rng.uniform(depth * 0.25, depth * 0.75)
        rx, ry = rng.uniform(1.5, 4.5), rng.uniform(1.0, 2.6)
        peak = rng.uniform(0.45, 0.75)
        r = np.sqrt(((xx - cx) / rx) ** 2 + ((yy - cy) / ry) ** 2) + 0.35 * noise(length, depth, 3, seed + 30 + k)
        c = np.maximum(c, peak * smoothstep(1.2 - r))
    return np.clip(c + 0.03 * grain((depth, length), seed + 7) * smoothstep(c / 0.1), 0, 1)


def corners() -> dict[str, Image.Image]:
    """Rust in the four corners of the window frame, as overlays for the ends
    of the bars (CSS layers). Turned a quarter, a bar's x = 0 end is the
    bottom of a side girder and x = length - 1 its top."""
    r90 = Image.Transpose.ROTATE_90
    return {
        # The bends where the side girders turn into the bottom one (2.2.3).
        "elbow-bl.png": elbow(16, 0, 4661),
        "elbow-br.png": elbow(0, 0, 4662),
        "corner-bl.png": corner_stain(4651, at_end=False, rust_side="top", drip_along=False),
        "corner-br.png": corner_stain(4652, at_end=True, rust_side="top", drip_along=False),
        "corner-lt.png": corner_stain(4653, True, "bottom", True).transpose(r90),
        "corner-lb.png": corner_stain(4654, False, "bottom", True).transpose(r90),
        "corner-rt.png": corner_stain(4655, True, "top", True).transpose(r90),
        "corner-rb.png": corner_stain(4656, False, "top", True).transpose(r90),
    }


def frame_top() -> Image.Image:
    """The top girder of the window, which is also its title bar (2.0.9): 14
    texels (28 px), a lit top edge, a broad flat web the name and the window
    buttons sit on, a dark underside. Rust only along the lower edge, where
    it meets the interface; the outer top edge stays clean (2.2.0)."""
    rows = [0.9, 0.8] + [0.62 - 0.012 * i for i in range(10)] + [0.2, -0.05]
    rust = [0.02] * 6 + [0.04, 0.06, 0.1, 0.16, 0.25, 0.38, 0.55, 0.7]
    return girder(384, doubled(rows), doubled(rows), 4601, 1.0, doubled(rust))


def rust_halo(outward: bool, seed: int = 4700) -> Image.Image:
    """A nine-slice of rust gathering at an edge, for `border-image`.

    outward=True: round a button, thickest at the button's edge and thinning
    away from it (the middle, under the button, is empty).
    outward=False: inside the window frame, thickest at the frame.

    Crust at the edge, then rust, then a see-through rotting stain, then
    nothing, in a long soft gradient. Corners get both edges' rust. Border 40
    texels, middle 128 (shown 1:1: `40 / 40px`)."""
    border, middle = 40, 128
    size = 2 * border + middle
    y, x = np.mgrid[0:size, 0:size].astype(float)
    if outward:
        dx = np.maximum(np.maximum(border - x, x - (size - border - 1)), 0)
        dy = np.maximum(np.maximum(border - y, y - (size - border - 1)), 0)
        near_x = np.where(dx > 0, 1 - dx / border, 1.0)
        near_y = np.where(dy > 0, 1 - dy / border, 1.0)
        both = (dx > 0) & (dy > 0)
        strength = np.where(both, np.minimum(1.0, near_x * near_y * 1.35), np.where(dx > 0, near_x, near_y))
        strength = np.where((dx == 0) & (dy == 0), 0.0, strength)
    else:
        dx = np.minimum(x, size - 1 - x)
        dy = np.minimum(y, size - 1 - y)
        strength = np.minimum(1.0, np.clip(1 - dx / border, 0, 1) + np.clip(1 - dy / border, 0, 1))
        strength = np.where((dx >= border) & (dy >= border), 0.0, strength)
    seed = seed + (0 if outward else 1)
    clump = noise(size, size, 32, seed + 2)
    fleck = noise(size, size, 6, seed + 3)
    g = grain((size, size), seed + 4)
    # Peaks in brown rust; only clumps reach the crust.
    c = np.clip(strength, 0, 1) ** 1.5 * (0.8 + 0.3 * clump) + 0.1 * fleck + 0.22 * g
    c = np.where(strength > 0, np.clip(c, 0, 1), 0)
    light = 0.5 + 0.25 * fleck + 0.12 * g
    alpha = smoothstep(c / 0.34) * np.where(c > 0.02, 1, 0)
    return to_image(surface(c, light, temperature_map(size, size, seed + 5)), alpha)


LAYOUT = Path(__file__).resolve().parent / "home-layout.json"


def home_rack(seed: int = 4100) -> Image.Image:
    """The home rack baked in one piece (2.2.2), for the fixed window: iron,
    the sheet's own rust patches, rust gathering round every button and in
    from the frame, all as one corrosion field.

    The author: the rust round the buttons was tied to the buttons, not to the
    interface: it was a small nine-slice (halo-out) stretched round each card,
    so it stopped in a straight line where the image ended, showed seams where
    it repeated and stepped where two halos overlapped. The window has a fixed
    size now, so the layout is known (tools/home-layout.json, measured by
    tools/measure_home.mjs) and the rust can simply be painted where it is.
    Halos join by a soft union (1 - product of what each leaves clean), so
    where two meet they thicken smoothly instead of stepping.

    Drawn at 1 px per texel and halved like the other surfaces."""
    layout = json.loads(LAYOUT.read_text(encoding="utf-8"))
    w, h = round(layout["rack"]["w"]), round(layout["rack"]["h"])
    yy, xx = np.mgrid[0:h, 0:w].astype(float)
    light = iron_light(w, h, seed, level=0.46)
    temp = temperature_map(w, h, seed + 7)

    # The sheet's own patches, as on the old tiled sheet (density 0.02).
    cover = (0.55 * noise(w, h, 128, seed + 1) + 0.32 * noise(w, h, 48, seed + 2)
             + 0.18 * noise(w, h, 16, seed + 3) + 0.02)
    sheet = np.clip((cover + 0.22) / 0.7 + 0.08 * noise(w, h, 6, seed + 4), 0, 1)

    # Irregular reach: the rust front wanders at two scales.
    wander = 1 + 0.35 * noise(w, h, 40, seed + 9) + 0.15 * noise(w, h, 12, seed + 10)
    clump = noise(w, h, 32, seed + 11)
    reach = 40.0  # px: as far as the old halos reached
    parts = []
    for card in layout["cards"]:
        x0, y0 = card["x"], card["y"]
        x1, y1 = x0 + card["w"], y0 + card["h"]
        dx = np.maximum(np.maximum(x0 - xx, xx - x1), 0)
        dy = np.maximum(np.maximum(y0 - yy, yy - y1), 0)
        d = np.hypot(dx, dy) * wander
        # Rust gathers in the corners a little.
        corner = (dx > 0) & (dy > 0)
        s = np.clip(1 - d / reach, 0, 1) ** 1.5 * np.where(corner, 1.15, 1.0)
        parts.append(s * (0.8 + 0.3 * clump))
    # In from the frame, thickest at it, more in the corners.
    ex = np.minimum(xx, w - 1 - xx) * wander
    ey = np.minimum(yy, h - 1 - yy) * wander
    frame = np.clip(np.clip(1 - ex / reach, 0, 1) + np.clip(1 - ey / reach, 0, 1), 0, 1) ** 1.5
    parts.append(frame * (0.85 + 0.3 * clump))
    parts.append(sheet)
    # Smooth maximum: where two halos (or a halo and a patch) meet the rust
    # is as thick as the thicker one, rounded off, never stepped and never
    # piled up as a sum (2.2.2 first try: a union crusted every gap).
    k = 14.0
    stack = np.clip(np.stack(parts), 0, 1)
    c = np.log(np.exp(k * stack).sum(0)) / k - np.log(len(parts)) / k * 0.0
    c = np.clip(c - 0.06, 0, 1)
    c = np.clip(c + 0.1 * noise(w, h, 6, seed + 12) * smoothstep(c / 0.3) + 0.12 * grain((h, w), seed + 5), 0, 1)
    # Runs: rust running down out of the thicker patches.
    rng = random.Random(seed + 6)
    for _ in range(70):
        x0, y0 = rng.randrange(w), rng.randrange(h)
        if c[y0, x0] < 0.5:
            continue
        length = rng.randrange(14, 48)
        for step in range(length):
            y = y0 + step
            if y >= h:
                break
            for x in (x0, min(w - 1, x0 + 1)):
                c[y, x] = max(c[y, x], c[y0, x0] - 0.55 * step / length)
    rust_mottle = 0.12 * grain((h, w), seed + 8) * np.clip(c * 2, 0, 1)
    return to_image(surface(c, 0.2 + 0.7 * light + rust_mottle, temp))


# The home screen's rust field for a resizable window (2.3.9, D-058): the
# area under the header at the largest window (5K, as the frame), with the
# rack of cards in its middle. Shown centred; the cards sit in the middle too.
HOME_MAX_AREA = (FRAME_MAX_WINDOW[0] - 64, FRAME_MAX_WINDOW[1] - 106 - 32)


def home_field(seed: int = 4100, area: tuple[int, int] | None = None) -> Image.Image:
    """The home screen's iron and rust as one field for any window size up to
    5K (2.3.9). The author: when the window grows the background must still
    be rust, made the same way, densest round the buttons and thinner away
    from them, but rust everywhere, patchier in some places, heavier in
    others, never a box of rust floating in clean iron.

    The rack of cards (1116 x 672 at the minimum window) sits in the middle.
    Corrosion is the smooth maximum of: a halo round every card (as in
    home_rack), and the sheet's own patches, whose density falls off softly
    with the distance from the cards and wanders at a large scale. The rust
    creeping in from the window frame is not painted here: the frame moves
    with the window size, so it stays a CSS wash on the field (Home.svelte).

    Drawn at 1 px per texel and halved like the other surfaces."""
    layout = json.loads(LAYOUT.read_text(encoding="utf-8"))
    rw, rh = round(layout["rack"]["w"]), round(layout["rack"]["h"])
    w, h = area or (rw, rh)
    ox, oy = (w - rw) // 2, (h - rh) // 2
    k = 14.0
    count = 16  # parts in home_rack's smooth maximum: keeps its light rot everywhere
    light = iron_light(w, h, seed, level=0.46)
    temp = temperature_map(w, h, seed + 7)

    # How far from the cluster of cards, px (0 inside it).
    cards = [(c["x"] + ox, c["y"] + oy, c["x"] + ox + c["w"], c["y"] + oy + c["h"]) for c in layout["cards"]]
    bx0, by0 = min(c[0] for c in cards), min(c[1] for c in cards)
    bx1, by1 = max(c[2] for c in cards), max(c[3] for c in cards)
    xs = np.arange(w, dtype=float)
    ys = np.arange(h, dtype=float)[:, None]
    dist = np.hypot(np.maximum(np.maximum(bx0 - xs, xs - bx1), 0), np.maximum(np.maximum(by0 - ys, ys - by1), 0))
    near = np.exp(-((dist / 650.0) ** 2))  # 1 at the cards, ~0 a screen away
    zones = noise(w, h, 700, seed + 21)  # whole stretches rustier or cleaner
    del dist

    # The sheet's own patches: as home_rack round the cards, thinner further out.
    cover = (0.55 * noise(w, h, 128, seed + 1) + 0.32 * noise(w, h, 48, seed + 2)
             + 0.18 * noise(w, h, 16, seed + 3) + 0.02)
    offset = 0.06 + 0.16 * near + 0.07 * zones
    sheet = np.clip((cover + offset) / 0.7 + 0.08 * noise(w, h, 6, seed + 4), 0, 1)
    del cover, offset, zones, near
    acc = (count - 1) + np.exp(k * sheet)
    del sheet

    # Halos round the cards, only near each card (elsewhere a halo is 0).
    wander_full = 1 + 0.35 * noise(w, h, 40, seed + 9) + 0.15 * noise(w, h, 12, seed + 10)
    clump_full = noise(w, h, 32, seed + 11)
    reach = 40.0
    pad = int(reach * 2)
    for x0, y0, x1, y1 in cards:
        sx0, sy0 = max(0, int(x0) - pad), max(0, int(y0) - pad)
        sx1, sy1 = min(w, int(np.ceil(x1)) + pad), min(h, int(np.ceil(y1)) + pad)
        yy, xx = np.mgrid[sy0:sy1, sx0:sx1].astype(float)
        dx = np.maximum(np.maximum(x0 - xx, xx - x1), 0)
        dy = np.maximum(np.maximum(y0 - yy, yy - y1), 0)
        d = np.hypot(dx, dy) * wander_full[sy0:sy1, sx0:sx1]
        corner = (dx > 0) & (dy > 0)
        part = np.clip(1 - d / reach, 0, 1) ** 1.5 * np.where(corner, 1.15, 1.0)
        part = np.clip(part * (0.8 + 0.3 * clump_full[sy0:sy1, sx0:sx1]), 0, 1)
        acc[sy0:sy1, sx0:sx1] += np.exp(k * part) - 1
    del wander_full, clump_full

    c = np.log(acc) / k
    del acc
    c = np.clip(c - 0.06, 0, 1)
    c = np.clip(c + 0.1 * noise(w, h, 6, seed + 12) * smoothstep(c / 0.3) + 0.12 * grain((h, w), seed + 5), 0, 1)
    # Runs out of the thicker patches, as many per area as on the rack.
    rng = random.Random(seed + 6)
    for _ in range(round(70 * (w * h) / (rw * rh))):
        x0, y0 = rng.randrange(w), rng.randrange(h)
        if c[y0, x0] < 0.5:
            continue
        length = rng.randrange(14, 48)
        for step in range(length):
            y = y0 + step
            if y >= h:
                break
            for x in (x0, min(w - 1, x0 + 1)):
                c[y, x] = max(c[y, x], c[y0, x0] - 0.55 * step / length)
    rust_mottle = 0.12 * grain((h, w), seed + 8) * np.clip(c * 2, 0, 1)
    return to_image(surface(c, 0.2 + 0.7 * light + rust_mottle, temp))


def garage_door(seed: int = 4800) -> Image.Image:
    """A sectional garage door that covers the home rack and rolls up when
    the home screen appears (2.2.5; author: "inside the frame a garage door
    opens: as simple as it can be, iron, a little rusty, a handle at the
    bottom in the middle, and it goes up fast").

    Drawn at its final texels, 2 px each, the size of the rack (fixed window,
    tools/home-layout.json): eight panels, each with a shadowed joint and a lit
    lip at its top and two shallow ribs; a heavier bottom rail; a pull handle
    on two brackets in the middle of the bottom panel. Brushed iron in the
    shared palette; light rust gathering along the bottom and the sides and a
    few runs from the panel joints."""
    layout = json.loads(LAYOUT.read_text(encoding="utf-8"))["rack"]
    w, h = round(layout["w"]) // 2, round(layout["h"]) // 2
    yy, xx = np.mgrid[0:h, 0:w].astype(float)
    rail = 8
    panels = 8
    panel_h = (h - rail) / panels
    v = (yy % panel_h) / panel_h  # 0..1 down each panel
    py = (yy % panel_h)
    # Each panel a little lighter at the top, like a slightly bowed sheet.
    light = 0.6 - 0.1 * v
    light = np.where(py < 1, 0.18, light)  # the joint's shadow
    light = np.where((py >= 1) & (py < 2), 0.86, light)  # the next panel's lit lip
    for rib in (1 / 3, 2 / 3):
        r = np.round(rib * panel_h)
        light = np.where(py == r, light + 0.16, light)
        light = np.where(py == r + 1, light - 0.12, light)
    bottom = yy >= h - rail
    light = np.where(bottom, 0.42 - 0.03 * (yy - (h - rail)), light)
    light = np.where(yy == h - rail, 0.8, light)
    light = np.where(yy == h - rail - 1, 0.2, light)
    light = light + iron_light(w, h, seed, level=0.0, contrast=0.4, sheen_amount=0.05)
    light = light + 0.04 * noise(w, h, 120, seed + 1, 40)

    # Rust: along the bottom, a little up the sides, runs from the joints.
    rng = random.Random(seed + 2)
    front = 40 + 10 * noise(w, 1, 40, seed + 3) + 5 * noise(w, 1, 10, seed + 4)
    c = np.clip((yy - (h - front)) / front, 0, 1) ** 1.2 * 0.88
    side_reach = 6 + 3 * noise(1, h, 30, seed + 5)
    c = np.maximum(c, np.clip(1 - np.minimum(xx, w - 1 - xx) / side_reach, 0, 1) ** 1.5 * 0.6)
    c = c + (0.12 * noise(w, h, 10, seed + 6, 4) + 0.08 * noise(w, h, 3, seed + 7)) * smoothstep(c / 0.25)
    for _ in range(12):  # soft runs, two texels wide, from a few joints
        x0 = rng.randrange(8, w - 8)
        y0 = round(rng.randrange(1, panels) * panel_h) + 2
        length, start = rng.randrange(6, 20), rng.uniform(0.5, 0.7)
        drip(c, x0, y0, 0, 1, length, start, rng, wrap_x=False)
        drip(c, x0 + 1, y0, 0, 1, max(3, length - 4), start * 0.85, rng, wrap_x=False)
    c = np.clip(c + 0.03 * grain((h, w), seed + 8) * smoothstep(c / 0.1), 0, 1)

    # The pull handle: a bar on two brackets, centred in the bottom panel.
    hx0, hx1 = w // 2 - 30, w // 2 + 30
    hy = round(h - rail - panel_h * 0.55)
    for bx in (hx0, hx1 - 6):  # brackets bolted to the panel
        light[hy - 2:hy + 9, bx:bx + 6] = 0.4
        light[hy - 2, bx:bx + 6] = 0.8
        light[hy - 2:hy + 9, bx] = 0.7
        light[hy + 8, bx:bx + 6] = 0.12
        light[hy - 2:hy + 9, bx + 5] = 0.18
        light[hy + 3, bx + 2:bx + 4] = 0.08  # the bolt
        c[hy - 2:hy + 9, bx:bx + 6] = 0.0
    bar = (slice(hy + 1, hy + 6), slice(hx0 + 6, hx1 - 6))
    light[bar] = 0.5
    light[hy + 1, hx0 + 6:hx1 - 6] = 0.95
    light[hy + 2, hx0 + 6:hx1 - 6] = 0.75
    light[hy + 4, hx0 + 6:hx1 - 6] = 0.3
    light[hy + 5, hx0 + 6:hx1 - 6] = 0.1
    c[bar] = 0.0
    light[hy + 6:hy + 9, hx0 + 8:hx1 - 4] -= 0.25  # its shadow on the panel
    light[hy + 9:hy + 11, hx0 + 4:hx1] -= 0.12

    temp = np.clip(1.1 * temperature_map(w, h, seed + 9), -1, 1)
    lit = light + dither((h, w), seed + 10, 0.045)
    colors = bar_shadow(bar_surface(c, np.clip(lit, 0, 1), temp), lit)
    return to_image(colors, palette=BAR_PALETTE)


def tread() -> Image.Image:
    """Dark iron checker (diamond) plate for recesses: short raised bars, alternating
    direction in a checkerboard, each with a lit upper edge and a cast shadow."""
    size = 16
    image = Image.new("RGB", (size, size))
    pixels = image.load()
    broad = PeriodicNoise(size, size, 8, 7701)
    rng = random.Random(7702)
    light = [[0.12 + 0.06 * broad.at(x, y) + rng.uniform(-0.04, 0.04) for x in range(size)] for y in range(size)]

    def put(x: int, y: int, amount: float) -> None:
        light[y % size][x % size] += amount

    for x0, y0, rising in ((1, 1, True), (9, 9, True), (9, 1, False), (1, 9, False)):
        for i in range(5):
            if rising:  # "/"
                x, y = x0 + i, y0 + 4 - i
                put(x, y, 0.55)
                put(x + 1, y, 0.3)
                put(x + 1, y + 1, -0.1)
            else:  # "\"
                x, y = x0 + i, y0 + i
                put(x + 1, y, 0.55)
                put(x, y, 0.3)
                put(x + 1, y + 1, -0.1)
    pool = list(SOOT) + IRON_DARK
    for y in range(size):
        for x in range(size):
            pixels[x, y] = pick(pool, light[y][x], rng, spread=0.4)
    for _ in range(4):
        x, y = rng.randrange(size), rng.randrange(size)
        pixels[x, y] = blend(pixels[x, y], pick(RUST_MID, 0.4, rng), 0.5)
    return image


def well() -> Image.Image:
    size = 64
    image = Image.new("RGB", (size, size))
    pixels = image.load()
    broad = PeriodicNoise(size, size, 16, 3301)
    fine = PeriodicNoise(size, size, 4, 3302)
    rng = random.Random(3303)
    for y in range(size):
        for x in range(size):
            amount = 2.8 * broad.at(x, y) + 0.8 * fine.at(x, y) + rng.uniform(-1.1, 1.1)
            pixels[x, y] = shade(WELL, amount)
    for x1, y1, x2, y2 in ((12, 14, 29, 13), (38, 41, 57, 42), (18, 52, 27, 51)):
        steps = max(abs(x2 - x1), abs(y2 - y1))
        for step in range(steps + 1):
            x = round(x1 + (x2 - x1) * step / steps)
            y = round(y1 + (y2 - y1) * step / steps)
            pixels[x, y] = shade(pixels[x, y], 2.1)
    return image


def rivet() -> Image.Image:
    lit, body, dark = IRON_LIGHT[-1], IRON[len(IRON) // 2], IRON_DARK[0]
    rust_a, rust_b = RUST_MID[2], RUST_DARK[3]
    image = Image.new("RGBA", (4, 4), (0, 0, 0, 0))
    image.putdata([
        (0, 0, 0, 0), (*lit, 190), (*IRON_LIGHT[2], 230), (0, 0, 0, 0),
        (*IRON_LIGHT[4], 235), (*IRON_LIGHT[0], 255), (*body, 255), (*rust_a, 122),
        (*body, 230), (*IRON[len(IRON) // 3], 255), (*dark, 255), (*rust_b, 155),
        (0, 0, 0, 0), (*IRON_DARK[2], 215), (*SOOT[2], 230), (0, 0, 0, 0),
    ])
    return image


def hazard() -> Image.Image:
    image = Image.new("RGB", (16, 16))
    pixels = image.load()
    yellow = (240, 192, 42)
    black = (26, 23, 18)
    for y in range(16):
        for x in range(16):
            pixels[x, y] = yellow if (x + y) % 8 < 4 else black
    for x, y in ((2, 2), (10, 10), (6, 13), (14, 5), (12, 1)):
        if (x + y) % 8 < 4:
            pixels[x, y] = blend(yellow, (126, 105, 54), 0.25)
    return image


def grille() -> Image.Image:
    """One punched hole. Only the hole and its lip are drawn: the plate round
    it is transparent, so the iron and the rust under the grille (rustField)
    run on between the holes (2.9.0, author: "a clean square of iron round
    the holes, the rust breaks off"). The lip is shade and light laid over
    whatever is below, not grey paint."""
    image = Image.new("RGBA", (8, 8), (0, 0, 0, 0))
    pixels = image.load()
    for y in range(8):
        for x in range(8):
            dx, dy = x - 3.5, y - 3.5
            distance = math.hypot(dx, dy)
            if distance < 2.05:
                pixels[x, y] = (*(SOOT[1] if y < 4 else SOOT[2]), 255)
            elif distance < 2.8:
                # Upper lip in the shadow of the hole, lower lip catching light.
                pixels[x, y] = (0, 0, 0, 105) if y <= 3 else (255, 250, 240, 80)
    return image


def dust_noise() -> Image.Image:
    size = 64
    image = Image.new("RGBA", (size, size))
    pixels = image.load()
    coarse = PeriodicNoise(size, size, 8, 5501)
    rng = random.Random(5503)
    for y in range(size):
        for x in range(size):
            value = coarse.at(x, y)
            alpha = clamp(rng.uniform(-3, 9) + 3 * abs(value))
            if rng.random() < 0.012:
                alpha = rng.randint(18, 34)
            grey = 205 if rng.random() + value * 0.2 > 0.5 else 45
            pixels[x, y] = (grey, grey, grey, min(40, alpha))
    return image


def mock_panel(plate_image: Image.Image, frame: Image.Image, width: int = 300, height: int = 140) -> Image.Image:
    """Composite a plate with a frame the way CSS border-image: round lays it out."""
    border, size = FRAME_BORDER * frame.width // FRAME_SIZE, frame.width
    middle = size - 2 * border
    panel = Image.new("RGBA", (width, height))
    for y in range(0, height, plate_image.height):
        for x in range(0, width, plate_image.width):
            panel.paste(plate_image.convert("RGBA"), (x, y))
    for x in range(border, width - border, middle):
        panel.alpha_composite(frame.crop((border, 0, size - border, border)), (x, 0))
        panel.alpha_composite(frame.crop((border, size - border, size - border, size)), (x, height - border))
    for y in range(border, height - border, middle):
        panel.alpha_composite(frame.crop((0, border, border, size - border)), (0, y))
        panel.alpha_composite(frame.crop((size - border, border, size, size - border)), (width - border, y))
    for source, destination in (
        ((0, 0, border, border), (0, 0)),
        ((size - border, 0, size, border), (width - border, 0)),
        ((0, size - border, border, size), (0, height - border)),
        ((size - border, size - border, size, size), (width - border, height - border)),
    ):
        panel.alpha_composite(frame.crop(source), destination)
    return panel


def preview(images: dict[str, Image.Image]) -> Image.Image:
    """Review sheet (not shipped): every frame on a plate, over the tread recess, at 2x."""
    plates = [images["plate.png"], images["plate-2.png"], images["plate-3.png"]]
    frames = [name for name in images if name.startswith("plate-frame")]
    tread_tile = images["tread.png"]
    cols, pw, ph, gap = 3, 140, 70, 8
    rows = math.ceil(len(frames) / cols)
    sheet = Image.new("RGB", (cols * (pw + gap) + gap, rows * (ph + gap) + gap))
    for y in range(0, sheet.height, tread_tile.height):
        for x in range(0, sheet.width, tread_tile.width):
            sheet.paste(tread_tile, (x, y))
    for i, name in enumerate(frames):
        panel = mock_panel(plates[i % 3], images[name], pw, ph)
        sheet.paste(panel.convert("RGB"), (gap + (i % cols) * (pw + gap), gap + (i // cols) * (ph + gap)))
    sheet = sheet.resize((sheet.width * 2, sheet.height * 2), Image.Resampling.NEAREST)
    draw = ImageDraw.Draw(sheet)
    font = ImageFont.load_default(size=14)
    for i, name in enumerate(frames):
        draw.text((2 * (gap + (i % cols) * (pw + gap)) + 40, 2 * (gap + (i // cols) * (ph + gap)) + 60),
                  name, fill=(30, 28, 26), font=font)
    return sheet


def halved(image: Image.Image) -> Image.Image:
    """Shown at 2 px per texel again (author, 2.1.3 review: "fewer pixels, I
    liked the pixelation; keep the same transitions"). The surface is drawn at
    1 px per texel as before, then every 2x2 block becomes one texel: its mean
    colour (alpha-weighted), snapped back to PALETTE. The transitions and the
    shades stay; the texels are twice as big."""
    a = np.asarray(image.convert("RGBA"), dtype=float)
    h, w = a.shape[0] // 2, a.shape[1] // 2
    blocks = a[: h * 2, : w * 2].reshape(h, 2, w, 2, 4)
    alpha = blocks[..., 3] / 255
    weight = alpha.sum((1, 3))
    rgb = (blocks[..., :3] * alpha[..., None]).sum((1, 3)) / np.maximum(weight, 1e-6)[..., None]
    if image.mode == "RGB":
        return to_image(rgb)
    return to_image(rgb, weight / 4)





# The Editor's keys are lamps set into the iron, like the checkbox lamp
# (2.6.7, author: "sunk in, not sticking out; a light shadow, no rounded
# edges; like that indicator"). One flat yellow face (2.6.5: #ECBD2A), the
# socket drawn as the `--sunken` bevel at texel scale.
LED_FACE = hex_color("#ecbd2a")
LED_LIGHT = hex_color("#fff0a8")
LED_DARK = hex_color("#b88a10")
SOCKET_RIM = hex_color("#2a2321")  # --steel-0, the hole's shaded edge
SOCKET_LIP = hex_color("#b7b7b7")  # --steel-4, the hole's lit edge


def led_key(width: int, height: int, shift: int = 0, seed: int = 6400) -> Image.Image:
    """A flat yellow key, very slightly raised (2.7.6, author: "a little convex,
    only one pixel on the edges contrasting, no more"). Unlike the other
    textures this one is drawn at 1 px a texel, so the bevel is a single
    screen pixel: a dark outline two pixels wide all round (one 2 px texel, as
    before, so the key stays separated from the rust), then one lighter pixel
    along the top and left of the face and one darker pixel along its bottom
    and right. The face is LED_FACE alone; CSS slices 3 px off each side.

    `shift` > 0 is hover (the face a little lighter); `shift` < 0 is pressed
    and the current tool: the face a little darker and the bevel turned over,
    the key pushed in. `seed` is unused, kept for the call sites."""
    del seed
    face = np.array(LED_FACE, dtype=float)
    if shift > 0:
        face = face + (np.array(LED_LIGHT, dtype=float) - face) * 0.18
    elif shift < 0:
        face = face + (np.array(LED_DARK, dtype=float) - face) * 0.25
    lit = face + (np.array(LED_LIGHT, dtype=float) - face) * 0.55
    shade = face + (np.array(LED_DARK, dtype=float) - face) * 0.6
    if shift < 0:
        lit, shade = shade, lit
    colors = np.tile(face, (height, width, 1))
    ys, xs = np.mgrid[0:height, 0:width]
    colors[(xs == width - 3) | (ys == height - 3)] = shade
    colors[((xs == 2) | (ys == 2)) & (xs < width - 3) & (ys < height - 3)] = lit
    rim = (xs < 2) | (ys < 2) | (xs >= width - 2) | (ys >= height - 2)
    colors[rim] = SOCKET_RIM
    return Image.fromarray(np.round(np.clip(colors, 0, 255)).astype(np.uint8), "RGB")


def scroll_thumb(seed: int = 4950) -> dict[str, Image.Image]:
    """The scrollbar's slider as a short round iron bar (2.2.9, author: more
    metallic, a rounded piece with contrasting edges, like a girder, so it no
    longer melts into the plates behind it). Drawn like the frame bar at its
    final texels, 7 across (14 px, the scrollbar's width): lit on its upper /
    left side, its rims fall into soot. A body that tiles along the bar and two
    rounded end caps; the horizontal slider is the same, turned."""
    depth, length, cap = 7, 96, 4
    light = bar_light(length, depth, seed) * 1.08 + 0.04
    # Hard rims: the lit edge a thin bright line on a dark lip, the far edge in soot.
    light = light * np.array([0.62, 1.1, 1.08, 1.0, 0.9, 0.62, 0.3])[:, None]
    temp = np.clip(1.1 * temperature_map(length, depth, seed + 5), -1, 1)
    c = np.clip(0.06 + 0.06 * noise(length, depth, 12, seed + 6, 3), 0, 1)  # a faint blue tarnish
    lit = light + dither((depth, length), seed + 4, 0.045)
    body = to_image(bar_shadow(bar_surface(c, np.clip(lit, 0, 1), temp), lit), palette=BAR_PALETTE)

    def end(at_start: bool) -> Image.Image:
        # The bar's profile, rounded off over `cap` texels, the tip in shade.
        t = (np.arange(depth) + 0.5) / depth * 2 - 1
        x = (np.arange(cap) + 0.5) / cap  # 0 at the tip .. 1 at the body
        if not at_start:
            x = x[::-1]
        rows = light[:, :cap] if at_start else light[:, -cap:]
        shade = 0.55 + 0.45 * smoothstep(x / 0.9)
        lc = rows * shade[None, :] + dither((depth, cap), seed + (7 if at_start else 8), 0.045)
        cc = np.full((depth, cap), 0.06)
        tt = np.zeros((depth, cap))
        colors = bar_shadow(bar_surface(cc, np.clip(lc, 0, 1), tt), lc)
        inside = (np.abs(t)[:, None] ** 4 + (1 - x)[None, :] ** 4) <= 1.0
        return to_image(colors, np.where(inside, 1.0, 0.0), palette=BAR_PALETTE)

    r90 = Image.Transpose.ROTATE_90
    first, last = end(True), end(False)
    # Turned a quarter (counter-clockwise) the lit top goes left and x = 0 goes down.
    return {
        "thumb-h.png": body,
        "thumb-h-l.png": first,
        "thumb-h-r.png": last,
        "thumb-v.png": body.transpose(r90),
        "thumb-v-t.png": last.transpose(r90),
        "thumb-v-b.png": first.transpose(r90),
    }


def key_grain(seed: int = 5200, texels: int = 32) -> Image.Image:
    """The grain of a key's face (3.0.2, author: no brushed metal on the keys,
    but still metal, coloured like the scrollbar slider). A cast, shot-blasted
    face instead of lines: no direction at all. Soft blotches of a slightly
    lighter and darker skin, fine pits and a few bright points, all see-through
    so the slider-coloured gradient under it shows. Tiles both ways: the
    blotches are blurred on a torus, the pits are texel noise."""
    rng = np.random.default_rng(seed)
    size = texels
    # Blotches: white noise blurred with a wrapped Gaussian (periodic via FFT).
    field = rng.standard_normal((size, size))
    f = np.fft.fftfreq(size)
    fy, fx = np.meshgrid(f, f, indexing="ij")
    blot = np.real(np.fft.ifft2(np.fft.fft2(field) * np.exp(-(fx ** 2 + fy ** 2) * (2 * math.pi * 2.2) ** 2 / 2)))
    blot = blot / (np.abs(blot).max() + 1e-9)  # -1 .. 1
    shade = 0.08 * blot  # + lighter skin, - darker skin
    pits = rng.random((size, size))
    shade = np.where(pits < 0.06, shade - 0.15, shade)  # dark pits
    shade = np.where(pits > 0.975, shade + 0.18, shade)  # bright points
    shade += 0.035 * rng.standard_normal((size, size))  # fine sand
    rgba = np.zeros((size, size, 4))
    light = shade > 0
    rgba[light, :3] = 255
    rgba[~light, :3] = (24, 20, 19)  # soot, a little red like steel-0
    rgba[..., 3] = np.clip(np.abs(shade), 0, 1) * 255
    texel = Image.fromarray(np.round(rgba).astype(np.uint8), "RGBA")
    return texel.resize((size * 2, size * 2), Image.NEAREST)


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    horizontal = beam_h()
    images = {
        # Clean steel: rust lives on the edges (the rust strips), never as dots over the plate.
        "plate.png": plate(1100),
        "plate-2.png": plate(1200),
        "plate-3.png": plate(1300),
        "tread.png": tread(),
        "well.png": well(),
        "beam-h.png": horizontal,
        "beam-v.png": horizontal.transpose(Image.Transpose.ROTATE_90),
        "rivet.png": rivet(),
        "key-grain.png": key_grain(),
        "hazard.png": hazard(),
        "grille.png": grille(),
        "noise.png": dust_noise(),
        # Lighter in the open (2.0.8): the crust gathers at the frame and round
        # the buttons through the halos below.
        "rust-sheet.png": rust_sheet(density=0.02),
        # The home rack, baked for the fixed window (2.2.2).
        # The home rack in its rust field, for any window up to 5K (2.3.9).
        "rack-home.png": home_field(area=HOME_MAX_AREA),
        # The door over the rack that rolls up when the home screen opens (2.2.5).
        "garage-door.png": garage_door(),
        "halo-out.png": rust_halo(outward=True),
        "halo-in.png": rust_halo(outward=False),
        # The whole frame below the title bar, one object (2.2.4).
        "frame.png": frame_whole(window=FRAME_MAX_WINDOW),
        "frame-top.png": frame_top(),
        # The scrollbar slider, a short round bar (2.2.9).
        **scroll_thumb(),
        # The Editor's keys: flat yellow lamps raised by one pixel (2.7.6);
        # the tool key, and the wider layer key, each lit three ways. Drawn at
        # 1 px a texel (see led_key).
        **{f"led{suffix}.png": led_key(12, 12, shift) for suffix, shift in (("", 0), ("-hover", 1), ("-down", -2))},
        **{f"led-wide{suffix}.png": led_key(16, 12, shift, 6401) for suffix, shift in (("", 0), ("-hover", 1), ("-down", -2))},
    }
    # Drawn at 1 px and averaged 2x2 (2.1.4); the round frame bar is drawn at
    # its final texels instead (see round_bar).
    surfaces = [n for n in images if n.startswith(("plate", "beam-", "frame-top", "rust-sheet", "halo-", "rack-home"))]
    for name in surfaces:
        images[name] = halved(images[name])
    frames = {name: halved(plate_frame(*params)) for name, params in FRAMES.items()}
    border = FRAME_BORDER // 2
    inner = FRAME_SIZE // 2 - border
    size = FRAME_SIZE // 2
    for index, frame in enumerate(frames.values(), start=1):
        images[f"rust-{index}-t.png"] = frame.crop((border, 0, inner, border))
        images[f"rust-{index}-b.png"] = frame.crop((border, inner, inner, size))
        images[f"rust-{index}-l.png"] = frame.crop((0, border, border, inner))
        images[f"rust-{index}-r.png"] = frame.crop((inner, border, size, inner))
        # Its corners too, where the two crusts meet (2.2.9: Settings' frame
        # looked torn off at its top corners, the strips thinning out there).
        images[f"rust-{index}-tl.png"] = frame.crop((0, 0, border, border))
        images[f"rust-{index}-tr.png"] = frame.crop((inner, 0, size, border))
        images[f"rust-{index}-bl.png"] = frame.crop((0, inner, border, size))
        images[f"rust-{index}-br.png"] = frame.crop((inner, inner, size, size))
    for pattern in ("frame-h.png", "frame-v*.png", "corner-*.png", "elbow-*.png", "title-keys.png"):
        for stale in OUT.glob(pattern):
            stale.unlink()
    for stale in OUT.glob("plate-frame*.png"):
        stale.unlink()
    for name, image in images.items():
        image.save(OUT / name, optimize=True)
    preview({**images, **frames}).save(OUT / "preview.png", optimize=True)
    print(f"palette: {len(PALETTE)} shades, frame bar: {len(BAR_PALETTE)}")


if __name__ == "__main__":
    main()
