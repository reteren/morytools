"""Generate Foundry skin textures; commit the PNG outputs. Rerun: python tools/gen_textures.py."""

from __future__ import annotations

import colorsys
import math
import random
from pathlib import Path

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



# ---- palette (author, 2026-11-03) -------------------------------------------
# The author's approximate colours, each widened by three nearby shades. Every
# texture picks its texels from these pools, so the whole skin shares one
# palette. Reference breakdown: docs/FOUNDRY-REFERENCE.md.

def hex_color(value: str) -> Color:
    value = value.lstrip("#")
    return tuple(int(value[i:i + 2], 16) for i in (0, 2, 4))


def luma(color: Color) -> float:
    r, g, b = color
    return (0.299 * r + 0.587 * g + 0.114 * b) / 255


def with_lightness(color: Color, delta: float) -> Color:
    h, l, s = colorsys.rgb_to_hls(*(c / 255 for c in color))
    r, g, b = colorsys.hls_to_rgb(h, max(0.0, min(1.0, l + delta)), s)
    return clamp(r * 255), clamp(g * 255), clamp(b * 255)


def widen(colors: list[str], step: float) -> list[Color]:
    """Each colour plus three shades: a step darker, a step lighter, and halfway
    to the next colour by lightness. Sorted dark to light, duplicates dropped."""
    base = sorted({hex_color(c) for c in colors}, key=luma)
    out: set[Color] = set()
    for i, color in enumerate(base):
        neighbour = base[min(i + 1, len(base) - 1)]
        out.update({color, with_lightness(color, -step), with_lightness(color, step),
                    blend(color, neighbour, 0.5)})
    return sorted(out, key=luma)


RUST_DARK = widen(["#321915", "#2b0e0a", "#51271b", "#290200", "#34110b", "#461c10", "#4c2111"], 0.025)
RUST_MID = widen(["#795d52", "#785d4c", "#644435", "#563927", "#503721", "#7c5f51", "#71604e",
                  "#563c2f", "#655234"], 0.03)
# "Rotting" iron: light rust, almost the iron's own grey, where corrosion starts.
RUST_ROT = widen(["#584c40", "#5f4e44", "#857a68", "#8c8074", "#897b72", "#8b7f6f", "#95897d",
                  "#756b6a", "#716664", "#72655d", "#767062", "#92756d"], 0.03)
IRON_DARK_HEX = ["#6d6f6a", "#605d56", "#64615c", "#6b6b6a", "#696562", "#7d7772", "#5f595d", "#666867"]
IRON_LIGHT_HEX = ["#b7b7b7", "#c7c5c4", "#d1d0cf", "#c4c4c4", "#a6a6a4", "#989da0", "#bfbdc0"]
# The author's darks stop at #7d7772 and the lights start at #989da0: two
# bridging greys keep the iron from jumping between the two families.
IRON = widen(IRON_DARK_HEX + IRON_LIGHT_HEX + ["#86888a", "#8f8f8d"], 0.03)
IRON_DARK = [c for c in IRON if luma(c) < 0.47]
IRON_LIGHT = [c for c in IRON if luma(c) >= 0.6]
# Outline and the deepest shadow: near-black with a little red in it, never #000.
SOOT = ((24, 14, 12), (34, 24, 21), (46, 38, 34))

# The corrosion ladder: clean iron -> rotting iron -> rust -> dark crust.
LADDER = (RUST_ROT, RUST_MID, RUST_DARK)
# Where each stage starts on the 0..1 corrosion scale.
ROT_FROM, RUST_FROM, CRUST_FROM = 0.16, 0.52, 0.8


def pick(pool: list[Color], light: float, rng: random.Random, spread: float = 0.9) -> Color:
    """A colour from a dark-to-light pool at relative lightness `light` (0..1),
    stochastically dithered between the two nearest entries, with a little
    sideways jitter so neighbouring texels of one tone differ in hue."""
    position = max(0.0, min(1.0, light)) * (len(pool) - 1) + rng.uniform(-spread, spread)
    index = math.floor(position)
    if rng.random() < position - index:
        index += 1
    return pool[max(0, min(len(pool) - 1, index))]


def corrosion(c: float, light: float, rng: random.Random) -> tuple[int, Color | None, float]:
    """Where a texel sits on the ladder.

    c 0..1: 0 clean iron, ~0.33 rotting, ~0.66 rust, 1 dark crust. The stage
    boundaries are dithered so one stage fades into the next texel by texel.
    Returns (stage, colour, tint): stage 0 is iron, which the caller keeps,
    optionally greyed towards rot by `tint` (0..1) when corrosion is coming.
    """
    c = max(0.0, min(1.0, c)) + rng.uniform(-0.12, 0.12)
    # Rot gets the widest span on purpose (author: iron must not turn brown at
    # once, it rots first and only then rusts).
    if c < ROT_FROM:
        tint = max(0.0, c / ROT_FROM)
        return 0, pick(RUST_ROT, light, rng), tint * tint * 0.6
    stage = 1 if c < RUST_FROM else 2 if c < CRUST_FROM else 3
    if stage == 3 and rng.random() < 0.28:
        # The crust is never solid: flecks of brown rust stay in it (reference).
        return 3, pick(RUST_MID, light * 0.6, rng), 1.0
    return stage, pick(LADDER[stage - 1], light, rng), 1.0


def corrode(iron: Color, c: float, light: float, rng: random.Random) -> Color:
    stage, color, tint = corrosion(c, light, rng)
    if stage == 0:
        return blend(iron, color, tint) if tint > 0.02 else iron
    return color


def corrode_overlay(c: float, light: float, rng: random.Random) -> tuple[int, int, int, int] | None:
    """The same ladder for a transparent overlay over a plate: rot is a
    see-through stain, rust and crust are opaque."""
    stage, color, tint = corrosion(c, light, rng)
    if stage == 0:
        alpha = clamp(255 * tint)
        return (*color, alpha) if alpha >= 10 else None
    return (*color, 255 if stage > 1 else 225)


class PeriodicNoise:
    """Bilinear value noise whose sample lattice wraps in both directions.
    `grid_y` (default `grid`) lets the noise stretch along x: brushed metal."""

    def __init__(self, width: int, height: int, grid: int, seed: int, grid_y: int | None = None):
        self.width = width
        self.height = height
        self.grid_x = max(1, width // grid)
        self.grid_y = max(1, height // (grid_y or grid))
        rng = random.Random(seed)
        self.values = [
            [rng.uniform(-1, 1) for _ in range(self.grid_x)]
            for _ in range(self.grid_y)
        ]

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


def iron_light_map(width: int, height: int, seed: int, level: float = 0.52, contrast: float = 1.0,
                   sheen_amount: float = 0.17) -> list[list[float]]:
    """Relative lightness of bare iron, 0..1, tiling both ways.

    What makes it read as metal rather than concrete (author, 2026-11-03):
    light lies in long horizontal sheen bands (anisotropic, like rolled and
    brushed sheet), every row has its own brush streaks, and there are sharp
    scratches and pits with a lit lip. Concrete is the opposite: round, soft,
    same in every direction."""
    rng = random.Random(seed)
    sheen = PeriodicNoise(width, height, max(8, width // 2), seed + 1, grid_y=max(4, height // 4))
    band = PeriodicNoise(width, height, max(8, width // 2), seed + 2, grid_y=max(2, height // 12))
    mottle = PeriodicNoise(width, height, 16, seed + 3)
    brush = PeriodicNoise(width, height, 24, seed + 4, grid_y=1)
    v = [[0.0] * width for _ in range(height)]
    for y in range(height):
        for x in range(width):
            v[y][x] = (level + contrast * (sheen_amount * sheen.at(x, y) + 0.09 * band.at(x, y)
                                           + 0.05 * mottle.at(x, y) + 0.06 * brush.at(x, y))
                       + rng.uniform(-0.05, 0.05))

    def add(x: int, y: int, amount: float) -> None:
        v[y % height][x % width] += amount

    # Brush streaks: short runs along a row, a touch lighter or darker.
    for _ in range(width * height // 40):
        x0, y0 = rng.randrange(width), rng.randrange(height)
        amount = rng.choice((-1, 1)) * rng.uniform(0.04, 0.09) * contrast
        for i in range(rng.randrange(5, 28)):
            add(x0 + i, y0, amount)
    # Scratches: thin bright lines with a dark texel under them.
    for _ in range(max(1, width * height // 5000)):
        x0, y0 = rng.randrange(width), rng.randrange(height)
        dx = rng.uniform(0.85, 1.0) * rng.choice((-1, 1))
        dy = rng.uniform(-0.45, 0.45)
        for i in range(rng.randrange(8, 26)):
            x, y = round(x0 + dx * i), round(y0 + dy * i)
            add(x, y, 0.13 * contrast)
            add(x, y + 1, -0.08 * contrast)
    # Pits: a dark texel with a lit lower-right lip.
    for _ in range(width * height // 300):
        x, y = rng.randrange(width), rng.randrange(height)
        add(x, y, -0.26 * contrast)
        add(x + 1, y + 1, 0.1 * contrast)
    # Dents: a short dark-then-light pair, like a hammer mark catching light.
    for _ in range(width * height // 1500):
        x, y = rng.randrange(width), rng.randrange(height)
        for i in range(rng.randrange(2, 5)):
            add(x + i, y, -0.1 * contrast)
            add(x + i, y + 1, 0.1 * contrast)
    return v


def plate(base: int = 1100) -> Image.Image:
    """Bare iron plate, 128 texels, shown at 256 px. Clean: rust lives on the
    edges (the rust strips), not as dots over the plate."""
    size = 128
    # A small tile (256 px) repeats on a tall panel, so its sheen is kept low:
    # a big bright band would show the repeat every 256 px.
    light = iron_light_map(size, size, base, level=0.5, sheen_amount=0.06)
    rng = random.Random(base + 9)
    image = Image.new("RGB", (size, size))
    pixels = image.load()
    for y in range(size):
        for x in range(size):
            pixels[x, y] = pick(IRON, light[y][x], rng, spread=0.6)
    return image


FRAME_SIZE = 416
FRAME_BORDER = 16


def plate_frame(seed: int, bias: float, depth: float, gaps: float,
                runnels: int, blisters: float) -> Image.Image:
    """A nine-slice rust border. The middle strip of every side (384 texels, 768 px on
    screen) tiles along its length, so the noise along an edge is periodic over that span:
    long enough that a tall scrolling plate does not show the same dent every few rows.

    The crust is a ladder from the edge inwards: dark crust at the edge, rust,
    then rotting iron as a see-through stain over the plate, then clean iron.

    bias     shifts the whole ladder: + older and darker, - younger, more rot
    depth    typical reach of the crust from the edge, in texels
    gaps     0..1, how much of the edge is clean steel between rust patches
    runnels  drips running down from the top edge and the sides
    blisters 0..1, rotting (light) flakes inside the crust
    """
    size, border = FRAME_SIZE, FRAME_BORDER
    middle = size - 2 * border
    image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    pixels = image.load()
    rng = random.Random(seed)
    sides = [PeriodicNoise(middle, 8, 12, seed + i) for i in range(4)]
    patch = [PeriodicNoise(middle, 8, 24, seed + 10 + i) for i in range(4)]
    detail = PeriodicNoise(middle, middle, 4, seed + 20)
    crust = PeriodicNoise(middle, middle, 2, seed + 21)
    # a slow swell along each edge: long thick stretches and long thin ones
    swell = [PeriodicNoise(middle, 8, 96, seed + 30 + i) for i in range(4)]

    def reach_at(side: int, along: float, corner: bool) -> float:
        u = along - border  # periodic over the middle strip, continuous through the corners
        reach = depth + 3.0 * sides[side].at(u, 0) + 2.2 * detail.at(u, side * 7) + 3.5 * swell[side].at(u, 0)
        coverage = patch[side].at(u, 0) * 0.5 + 0.5
        t = max(0.0, min(1.0, (coverage - (gaps - 0.22)) / 0.44))
        t = t * t * (3 - 2 * t)
        reach = 1.2 + (reach - 1.2) * t
        if corner:
            reach += 3.0
        return max(0.6, min(11.0, reach))

    for y in range(size):
        for x in range(size):
            if border <= x < size - border and border <= y < size - border:
                continue
            corner = (x < border or x >= size - border) and (y < border or y >= size - border)
            inner = min(y, size - 1 - y, x, size - 1 - x)  # texels from the outer edge
            best = 0.0
            for side, distance, along in (
                (0, y, x), (1, size - 1 - y, x), (2, x, y), (3, size - 1 - x, y),
            ):
                if distance >= border:
                    continue
                reach = reach_at(side, along, corner)
                # 1 at the edge, ~0.4 at the crust's reach, 0 a few texels further:
                # the rot runs on past the rust before the iron is clean.
                local = (reach + 3.5 - distance) / (reach + 3.5)
                best = max(best, local)
            if best <= 0:
                continue
            u, v = (x - border) % middle, (y - border) % middle
            fleck = 0.7 * detail.at(u, v) + 0.3 * crust.at(u, v)
            # fade out before the strip's inner boundary (texel 16)
            inner_fade = max(0.0, min(1.0, (15.0 - inner) / 3.0))
            c = (best ** 1.25 + 0.16 * fleck + bias) * inner_fade
            if blisters and fleck > 0.62 - blisters * 0.4 and inner >= 3:
                c = min(c, 0.4)  # a flake of rotting iron showing through the crust
            texel = corrode_overlay(c, 0.5 + 0.35 * fleck, rng)
            if texel:
                pixels[x, y] = texel

    # Drips: rust running down from the top edge and down the side strips.
    for _ in range(runnels * middle // 96):
        if rng.random() < 0.35:
            x0 = rng.choice((rng.randrange(2, 7), size - 1 - rng.randrange(2, 7)))
            y0 = rng.randrange(border, size - border - 20)
            length = rng.randrange(8, 20)
        else:
            x0 = rng.randrange(border, size - border)
            y0 = rng.randrange(2, 6)
            length = rng.randrange(5, border - y0)
        width = rng.choice((1, 1, 2))
        phase = rng.uniform(0, math.tau)
        for step in range(length):
            yy = y0 + step
            if yy >= size:
                break
            for offset in range(width):
                xx = x0 + offset + round(0.7 * math.sin(step * 0.55 + phase))
                if not 0 <= xx < size:
                    continue
                if border <= xx < size - border and border <= yy < size - border:
                    continue
                old = pixels[xx, yy]
                # dark at the source, through rust, to a rotting stain at the tip
                c = 0.95 - 0.7 * step / length - 0.1 * offset
                texel = corrode_overlay(c, 0.45, rng)
                if texel and texel[3] > old[3]:
                    pixels[xx, yy] = texel
    return image


FRAMES = {
    # name: (seed, bias, depth, gaps, runnels, blisters); shipped as rust-<n>-{t,b,l,r}.png
    "plate-frame.png": (2200, 0.08, 9.0, 0.18, 5, 0.3),     # thick old crust
    "plate-frame-2.png": (2300, 0.0, 7.0, 0.35, 3, 0.6),    # patchy, flaking
    "plate-frame-3.png": (2400, -0.08, 6.0, 0.55, 7, 0.2),  # mostly rot, streaks
    "plate-frame-4.png": (2500, 0.14, 7.5, 0.25, 2, 0.5),   # dark scale
    "plate-frame-5.png": (2600, -0.04, 4.5, 0.62, 4, 0.4),  # mostly clean, rust in spots
}


def rust_sheet(seed: int = 4100, density: float = 0.34) -> Image.Image:
    """The home rack: iron with rust patches on it, every patch ringed by
    rotting iron before it reaches clean metal. Pixel-dithered (author, 2.0.5:
    the flat "stylised" try looked cartoonish). Tiles both ways; 384 texels,
    shown at 768 px (1 texel = 2 px)."""
    size = 384
    light = iron_light_map(size, size, seed, level=0.46)
    image = Image.new("RGB", (size, size))
    pixels = image.load()
    big = PeriodicNoise(size, size, 64, seed + 1)
    mid = PeriodicNoise(size, size, 24, seed + 2)
    small = PeriodicNoise(size, size, 8, seed + 3)
    fleck = PeriodicNoise(size, size, 3, seed + 4)
    rng = random.Random(seed + 6)
    for y in range(size):
        for x in range(size):
            iron = pick(IRON, light[y][x], rng, spread=0.6)
            cover = 0.55 * big.at(x, y) + 0.32 * mid.at(x, y) + 0.18 * small.at(x, y) + density
            # A wide ramp: a patch's rim is rot, its heart is crust.
            c = (cover + 0.2) / 0.62 + 0.18 * fleck.at(x, y) + rng.uniform(-0.1, 0.1)
            pixels[x, y] = corrode(iron, c, 0.25 + 0.6 * light[y][x], rng)
    # Pits inside the crust and drips running down from it.
    for _ in range(500):
        x, y = rng.randrange(size), rng.randrange(size)
        pixels[x, y] = blend(pixels[x, y], SOOT[1], rng.uniform(0.3, 0.6))
    for _ in range(26):
        x0, y0 = rng.randrange(size), rng.randrange(size)
        length = rng.randrange(6, 22)
        for step in range(length):
            yy = (y0 + step) % size
            pixels[x0, yy] = corrode(pixels[x0, yy], 0.8 - 0.6 * step / length, 0.4, rng)
    return image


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
        pixels[x, y] = corrode(pixels[x, y], rng.uniform(0.3, 0.7), 0.3, rng)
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


def girder(width: int, rows: list[float], bias: list[float], seed: int, rust: float) -> Image.Image:
    """A girder seen side-on. `rows` is the lightness of each row from the lit
    top edge to the dark underside (0..1 on the iron ramp; < 0 goes into soot);
    `bias` per row, how readily that row rusts; `rust` scales the crust."""
    depth = len(rows)
    image = Image.new("RGB", (width, depth))
    pixels = image.load()
    grain = iron_light_map(width, max(8, depth), seed, level=0.0, contrast=0.6)
    cover = PeriodicNoise(width, 8, 24, seed + 3)
    fine = PeriodicNoise(width, 8, 6, seed + 4)
    # Each row gets its own run of crust, so a girder seen end-on is not striped.
    rowwise = PeriodicNoise(width, 8, 12, seed + 5)
    rng = random.Random(seed + 2)
    for y in range(depth):
        for x in range(width):
            level = rows[y] + grain[y % len(grain)][x]
            if level < 0.05:
                iron = pick(list(SOOT), 0.5 + level * 4, rng, spread=0.4)
            else:
                iron = pick(IRON, level, rng, spread=0.5)
            c = (0.45 * cover.at(x, 0) + 0.4 * rowwise.at(x + 29 * y, 0) + 0.25 * fine.at(x, y)
                 + bias[y] + rng.uniform(-0.2, 0.2)) * rust
            # -0.35 is where rot starts; +0.5 is a solid crust.
            color = corrode(iron, (c + 0.35) / 0.85, 0.3 + 0.5 * max(0.0, rows[y]), rng)
            if y == depth - 1:
                color = blend(color, SOOT[1], 0.45)
            pixels[x, y] = color
    return image


def beam_h() -> Image.Image:
    """A girder, 5 texels high: lit top edge, body, dark underside. Rusty over
    about two thirds of its length (2.0.6). 192 texels long."""
    return girder(192, [0.88, 0.58, 0.46, 0.33, -0.05], [-0.25, 0.1, 0.18, 0.22, 0.05], 4401, 1.0)


def frame_h() -> Image.Image:
    """The girder round the window (2.0.7): 8 texels deep, shown at 2 px per texel."""
    return girder(192, [0.9, 0.78, 0.62, 0.56, 0.5, 0.42, 0.24, -0.05],
                  [-0.3, -0.05, 0.12, 0.18, 0.2, 0.22, 0.2, 0.05], 4501, 1.0)


def frame_top() -> Image.Image:
    """The top girder of the window, which is also its title bar (2.0.9): 14
    texels deep (28 px), a lit top edge, a broad flat web the name and the
    window buttons sit on, a dark underside. Rust mostly along the edges, so
    the web stays readable. 192 long."""
    rows = [0.9, 0.8] + [0.62 - 0.012 * i for i in range(10)] + [0.2, -0.05]
    bias = [-0.15, -0.2] + [-0.42] * 3 + [-0.5] * 4 + [-0.38] * 3 + [0.12, 0.0]
    return girder(192, rows, bias, 4601, 1.0)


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


def rust_halo(outward: bool, seed: int = 4700) -> Image.Image:
    """A nine-slice of rust gathering at an edge, for `border-image`.

    outward=True: round a button, thickest at the button's edge and thinning
    away from it (the middle, under the button, is empty).
    outward=False: inside the window frame, thickest at the frame.

    The thinning walks down the corrosion ladder texel by texel: crust at the
    edge, then rust, then a see-through rotting stain, then nothing. Corners
    get both edges' rust, as rust gathers in corners. Border 20 texels,
    middle 64 (shown at 2 px per texel: `20 / 40px`)."""
    border, middle = 20, 64
    size = 2 * border + middle
    image = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    pixels = image.load()
    rng = random.Random(seed + (0 if outward else 1))
    clump = PeriodicNoise(middle, middle, 16, seed + 2)
    fleck = PeriodicNoise(middle, middle, 3, seed + 3)
    for y in range(size):
        for x in range(size):
            if outward:
                dx = max(border - x, x - (size - border - 1), 0)
                dy = max(border - y, y - (size - border - 1), 0)
                if dx == 0 and dy == 0:
                    continue
                near_x = 1 - dx / border if dx else 1.0
                near_y = 1 - dy / border if dy else 1.0
                strength = near_x * near_y if dx and dy else (near_x if dx else near_y)
                if dx and dy:
                    strength = min(1.0, strength * 1.35)
            else:
                dx, dy = min(x, size - 1 - x), min(y, size - 1 - y)
                if dx >= border and dy >= border:
                    continue
                strength = max(0.0, 1 - dx / border) + max(0.0, 1 - dy / border)
                strength = min(1.0, strength)
            u, v = (x - border) % middle, (y - border) % middle
            c = max(0.0, strength) ** 1.5 * (0.95 + 0.3 * clump.at(u, v)) + 0.12 * fleck.at(u, v)
            texel = corrode_overlay(c, 0.5 + 0.3 * fleck.at(u, v), rng)
            if texel:
                pixels[x, y] = texel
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
    image = Image.new("RGB", (8, 8), IRON[len(IRON) // 2])
    pixels = image.load()
    for y in range(8):
        for x in range(8):
            dx, dy = x - 3.5, y - 3.5
            distance = math.hypot(dx, dy)
            if distance < 2.05:
                pixels[x, y] = SOOT[1] if y < 4 else SOOT[2]
            elif distance < 2.8:
                if y >= 4:
                    pixels[x, y] = IRON_LIGHT[3]
                elif y <= 3:
                    pixels[x, y] = IRON_DARK[1]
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
    border, size = FRAME_BORDER, frame.width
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
        "hazard.png": hazard(),
        "grille.png": grille(),
        "noise.png": dust_noise(),
        # Lighter in the open (2.0.8): the crust gathers at the frame and round
        # the buttons through the halos below.
        "rust-sheet.png": rust_sheet(density=0.02),
        "halo-out.png": rust_halo(outward=True),
        "halo-in.png": rust_halo(outward=False),
        "frame-h.png": frame_h(),
        "frame-top.png": frame_top(),
        "frame-v.png": frame_h().transpose(Image.Transpose.ROTATE_90),
    }
    frames = {name: plate_frame(*params) for name, params in FRAMES.items()}
    border = FRAME_BORDER
    inner = FRAME_SIZE - border
    for index, frame in enumerate(frames.values(), start=1):
        images[f"rust-{index}-t.png"] = frame.crop((border, 0, inner, border))
        images[f"rust-{index}-b.png"] = frame.crop((border, inner, inner, FRAME_SIZE))
        images[f"rust-{index}-l.png"] = frame.crop((0, border, border, inner))
        images[f"rust-{index}-r.png"] = frame.crop((inner, border, FRAME_SIZE, inner))
    for stale in OUT.glob("plate-frame*.png"):
        stale.unlink()
    for name, image in images.items():
        image.save(OUT / name, optimize=True)
    preview({**images, **frames}).save(OUT / "preview.png", optimize=True)


if __name__ == "__main__":
    main()
