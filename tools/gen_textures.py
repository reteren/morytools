"""Generate Foundry skin textures; commit the PNG outputs. Rerun: python tools/gen_textures.py."""

from __future__ import annotations

import math
import random
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont


OUT = Path(__file__).resolve().parents[1] / "src" / "assets" / "foundry"
STEEL = (134, 130, 124)
WELL = (63, 63, 59)
# Muted, brown-maroon rust like the Winamp reference skin (2.0.2): low saturation, no orange.
RUST = ((60, 38, 34), (98, 60, 52), (126, 84, 72), (152, 114, 100))


def clamp(value: float) -> int:
    return max(0, min(255, round(value)))


def shade(color: tuple[int, int, int], amount: float) -> tuple[int, int, int]:
    return tuple(clamp(channel + amount) for channel in color)


def blend(a: tuple[int, int, int], b: tuple[int, int, int], opacity: float) -> tuple[int, int, int]:
    return tuple(clamp(x * (1 - opacity) + y * opacity) for x, y in zip(a, b))


class PeriodicNoise:
    """Bilinear value noise whose sample lattice wraps in both directions."""

    def __init__(self, width: int, height: int, grid: int, seed: int):
        self.width = width
        self.height = height
        self.grid_x = max(1, width // grid)
        self.grid_y = max(1, height // grid)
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


def plate(base: int = 1100, anchors: tuple[tuple[int, int, int], ...] = ((13, 23, 3), (81, 37, 4), (104, 83, 3), (38, 108, 2))) -> Image.Image:
    size = 128
    image = Image.new("RGB", (size, size))
    pixels = image.load()
    broad = PeriodicNoise(size, size, 32, base + 1)
    medium = PeriodicNoise(size, size, 16, base + 2)
    brush = PeriodicNoise(size, size, 8, base + 3)
    smudge_shape = PeriodicNoise(size, size, 16, base + 7)
    rng = random.Random(base + 4)
    row_offsets = [rng.uniform(-1.1, 1.1) for _ in range(size)]
    smudge_rng = random.Random(base + 8)
    smudges = tuple(
        (smudge_rng.uniform(0, size), smudge_rng.uniform(0, size), smudge_rng.uniform(16, 32),
         smudge_rng.uniform(10, 22), smudge_rng.uniform(6, 11), smudge_rng.uniform(-0.4, 0.4))
        for _ in range(3)
    )
    for y in range(size):
        for x in range(size):
            mottle = 9.0 * broad.at(x, y) + 3.4 * medium.at(x, y)
            streak = 0.9 * brush.at(x / 3, y) + row_offsets[y]
            grain = rng.uniform(-1.8, 1.8)
            grime = 0.0
            for cx, cy, rx, ry, darkness, tilt in smudges:
                dx = (x - cx + size / 2) % size - size / 2
                dy = (y - cy + size / 2) % size - size / 2
                ux = (dx + tilt * dy) / rx
                uy = (dy - tilt * dx) / ry
                soft_radius = math.hypot(ux, uy) + 0.12 * smudge_shape.at(x, y)
                grime -= darkness * math.exp(-1.8 * soft_radius * soft_radius)
            pixels[x, y] = shade(STEEL, mottle + streak + grain + max(-13, grime))

    # Small connected stains with dark cores and thin, low-opacity ochre halos.
    stains = random.Random(base + 5)
    for anchor_x, anchor_y, count in anchors:
        for _ in range(count):
            cx = anchor_x + stains.uniform(-12, 12)
            cy = anchor_y + stains.uniform(-10, 10)
            radius = stains.uniform(1.7, 3.0)
            lobes = []
            for _ in range(stains.choice((2, 2, 3))):
                angle = stains.uniform(0, math.tau)
                lobes.append((
                    stains.uniform(-0.48, 0.48) * radius,
                    stains.uniform(-0.48, 0.48) * radius,
                    radius * stains.uniform(0.72, 1.08),
                    radius * stains.uniform(0.68, 1.02),
                    math.cos(angle), math.sin(angle),
                ))
            for py_unwrapped in range(math.floor(cy) - 7, math.floor(cy) + 8):
                for px_unwrapped in range(math.floor(cx) - 7, math.floor(cx) + 8):
                    dx, dy = px_unwrapped - cx, py_unwrapped - cy
                    distance = min(
                        math.hypot(
                            ((dx - ox) * ca + (dy - oy) * sa) / rx,
                            (-(dx - ox) * sa + (dy - oy) * ca) / ry,
                        )
                        for ox, oy, rx, ry, ca, sa in lobes
                    )
                    if distance >= 1.7:
                        continue
                    px, py = px_unwrapped % size, py_unwrapped % size
                    if distance < 1.0:
                        color = RUST[0] if distance < 0.48 else RUST[1]
                        opacity = 0.57 + 0.15 * (1 - distance)
                    else:
                        color = RUST[2] if distance < 1.28 else RUST[3]
                        opacity = 0.17 * (1.7 - distance) / 0.7
                    pixels[px, py] = blend(pixels[px, py], color, opacity)

    for _ in range(22 if anchors else 0):
        anchor_x, anchor_y, _ = stains.choice(anchors)
        if stains.random() < 0.75:
            x = (anchor_x + stains.randrange(-17, 18)) % size
            y = (anchor_y + stains.randrange(-14, 15)) % size
        else:
            x, y = stains.randrange(size), stains.randrange(size)
        pixels[x, y] = blend(pixels[x, y], RUST[1], stains.uniform(0.35, 0.58))

    grime = random.Random(base + 6)
    for _ in range(20):
        x, y = grime.randrange(size), grime.randrange(size)
        pixels[x, y] = blend(pixels[x, y], (56, 54, 51), grime.uniform(0.25, 0.52))
    return image


# Rust palettes: (edge, body, mid, highlight). Different ages of corrosion.
# Muted since 2.0.2 (author: "rust paler, as in the reference"): browns and maroons, little orange.
OLD_RUST = ((56, 36, 32), (94, 58, 50), (122, 82, 70), (150, 112, 98))
FRESH_RUST = ((68, 38, 32), (112, 62, 50), (138, 84, 68), (162, 112, 94))
OCHRE_RUST = ((64, 48, 38), (106, 80, 62), (132, 104, 84), (156, 132, 110))
SCALE = ((40, 34, 32), (66, 52, 48), (94, 70, 62), (124, 98, 88))

FRAME_SIZE = 416
FRAME_BORDER = 16


def plate_frame(seed: int, palette: tuple[tuple[int, int, int], ...], depth: float, gaps: float,
                runnels: int, blisters: float) -> Image.Image:
    """A nine-slice rust border. The middle strip of every side (384 texels, 768 px on
    screen) tiles along its length, so the noise along an edge is periodic over that span:
    long enough that a tall scrolling plate does not show the same dent every few rows.

    depth    typical reach of the crust from the edge, in texels
    gaps     0..1, how much of the edge is clean steel between rust patches
    runnels  drips running down from the top edge and the sides
    blisters 0..1, bright flaking spots inside the crust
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
        # Clean stretches fade in and out over a long run of the edge instead of
        # switching at a threshold, so a crust thins out rather than stopping dead.
        t = max(0.0, min(1.0, (coverage - (gaps - 0.22)) / 0.44))
        t = t * t * (3 - 2 * t)
        reach = 1.2 + (reach - 1.2) * t
        if corner:
            reach += 3.0
        # Never reach the inner edge of the 16-texel strip: that edge is a hard cut.
        return max(0.6, min(12.5, reach))

    for y in range(size):
        for x in range(size):
            if border <= x < size - border and border <= y < size - border:
                continue
            corner = (x < border or x >= size - border) and (y < border or y >= size - border)
            best, depth_here = 0.0, 0.0
            for side, distance, along in (
                (0, y, x), (1, size - 1 - y, x), (2, x, y), (3, size - 1 - x, y),
            ):
                if distance >= border:
                    continue
                reach = reach_at(side, along, corner)
                local = max(0.0, min(1.0, (reach - distance) / 3.4))
                if local > best:
                    best, depth_here = local, distance
            if best <= 0:
                continue
            u, v = (x - border) % middle, (y - border) % middle
            fleck = 0.7 * detail.at(u, v) + 0.3 * crust.at(u, v)
            # fade out before the strip's inner boundary (texel 16)
            inner_fade = max(0.0, min(1.0, (15.0 - depth_here) / 4.0))
            alpha = clamp((235 if depth_here < 1.5 else 200) * best * inner_fade * (0.86 + 0.2 * fleck))
            if alpha < 4:
                continue
            if depth_here < 1.5:
                color = palette[0] if fleck < 0.3 else palette[1]
            elif fleck < -0.3:
                color = palette[0]
            elif fleck > 0.62 - blisters * 0.4 and depth_here >= 3:
                color = palette[3]
            elif fleck < 0.1:
                color = palette[1]
            else:
                color = palette[2]
            pixels[x, y] = (*color, alpha)

    # Drips: top ones stay inside the border band, side streaks run down the side strips.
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
                fade = 1 - step / length
                alpha = clamp(70 + 120 * fade - 20 * offset)
                color = palette[1] if step < length * 0.4 else palette[2]
                if alpha > old[3]:
                    pixels[xx, yy] = (*color, alpha)
    return image


FRAMES = {
    # name: (seed, palette, depth, gaps, runnels, blisters); shipped as rust-<n>-{t,b,l,r}.png
    "plate-frame.png": (2200, OLD_RUST, 10.0, 0.18, 5, 0.3),     # thick old crust
    "plate-frame-2.png": (2300, FRESH_RUST, 7.5, 0.35, 3, 0.6),  # fresh orange, patchy
    "plate-frame-3.png": (2400, OCHRE_RUST, 6.0, 0.55, 7, 0.2),  # ochre stains and streaks
    "plate-frame-4.png": (2500, SCALE, 8.5, 0.25, 2, 0.5),       # dark mill scale, flaking
    "plate-frame-5.png": (2600, OLD_RUST, 4.5, 0.62, 4, 0.4),    # mostly clean, rust in spots
}


def rust_sheet(seed: int = 4100) -> Image.Image:
    """Steel eaten by rust over most of its face, as the reference's panels.

    Stylised, not noisy (2.0.4, author: "less dither, bigger and more
    stylised"): large patches in a few flat tones, a dark rim where the crust
    meets the steel, steel islands with a stained halo, a few drips and pits
    in clusters. No per-pixel random. Tiles both ways; 384 texels, shown at
    768 px (1 texel = 2 px)."""
    size = 384
    base = plate(seed, ()).resize((size, size), Image.Resampling.NEAREST)
    image = Image.new("RGB", (size, size))
    pixels, steel = image.load(), base.load()
    big = PeriodicNoise(size, size, 128, seed + 1)
    mid = PeriodicNoise(size, size, 48, seed + 2)
    small = PeriodicNoise(size, size, 16, seed + 3)
    edge_bite = PeriodicNoise(size, size, 6, seed + 4)
    tone_big = PeriodicNoise(size, size, 32, seed + 5)
    tone_small = PeriodicNoise(size, size, 12, seed + 6)
    crumb = PeriodicNoise(size, size, 5, seed + 8)
    grain = PeriodicNoise(size, size, 2, seed + 9)
    rng = random.Random(seed + 7)
    # Dark core, body, lit crust, pale flake: muted maroon-brown.
    tones = ((58, 38, 34), (88, 56, 48), (112, 76, 66), (138, 108, 96))
    rim = (46, 32, 30)
    for y in range(size):
        for x in range(size):
            cover = 0.6 * big.at(x, y) + 0.3 * mid.at(x, y) + 0.1 * small.at(x, y)
            # Most of the face is crust; the patch edge is bitten, not dithered.
            edge = cover + 0.3 + 0.07 * edge_bite.at(x, y)
            px = steel[x, y]
            if edge > 0.035:
                t = 0.55 * tone_big.at(x, y) + 0.3 * tone_small.at(x, y) + 0.22 * crumb.at(x, y)
                band = 0 if t < -0.32 else 1 if t < 0.05 else 2 if t < 0.38 else 3
                color = tones[band]
                # Crust thins towards the steel: one lighter step before the rim.
                pixels[x, y] = shade(blend(px, color, 0.9 if edge > 0.09 else 0.72), 7 * grain.at(x, y))
            elif edge > 0:
                pixels[x, y] = blend(px, rim, 0.8)
            else:
                # Bare steel: a stained halo near the crust, clean further in.
                halo = max(0.0, 1 + edge / 0.1)
                pixels[x, y] = blend(px, tones[1], 0.3 * halo)
    # Pits: a few clusters of 2×2 dark dots inside the crust.
    for _ in range(70):
        cx, cy = rng.randrange(size), rng.randrange(size)
        for _ in range(rng.randrange(2, 6)):
            x, y = (cx + rng.randrange(-5, 6)) % size, (cy + rng.randrange(-5, 6)) % size
            for dx in (0, 1):
                for dy in (0, 1):
                    xx, yy = (x + dx) % size, (y + dy) % size
                    pixels[xx, yy] = blend(pixels[xx, yy], rim, 0.7)
    # Drips: 2-texel streaks running down from the crust.
    for _ in range(18):
        x0, y0 = rng.randrange(size), rng.randrange(size)
        length = rng.randrange(10, 30)
        for step in range(length):
            yy = (y0 + step) % size
            fade = 0.6 * (1 - step / length)
            for dx in (0, 1):
                xx = (x0 + dx) % size
                pixels[xx, yy] = blend(pixels[xx, yy], tones[0], fade)
    return image


def tread() -> Image.Image:
    """Dark iron checker (diamond) plate for recesses: short raised bars, alternating
    direction in a checkerboard, each with a lit upper edge and a cast shadow."""
    size = 16
    base = (56, 54, 50)
    image = Image.new("RGB", (size, size))
    pixels = image.load()
    broad = PeriodicNoise(size, size, 8, 7701)
    rng = random.Random(7702)
    for y in range(size):
        for x in range(size):
            pixels[x, y] = shade(base, 3 * broad.at(x, y) + rng.uniform(-1.2, 1.2))

    def put(x: int, y: int, amount: float) -> None:
        x, y = x % size, y % size
        pixels[x, y] = shade(pixels[x, y], amount)

    for x0, y0, rising in ((1, 1, True), (9, 9, True), (9, 1, False), (1, 9, False)):
        for i in range(5):
            if rising:  # "/"
                x, y = x0 + i, y0 + 4 - i
                put(x, y, 30)          # lit ridge
                put(x + 1, y, 14)      # body
                put(x + 1, y + 1, -14)  # shadow
            else:  # "\"
                x, y = x0 + i, y0 + i
                put(x + 1, y, 30)
                put(x, y, 14)
                put(x + 1, y + 1, -14)
    for _ in range(4):
        x, y = rng.randrange(size), rng.randrange(size)
        pixels[x, y] = blend(pixels[x, y], OLD_RUST[1], rng.uniform(0.3, 0.55))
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


def beam_h() -> Image.Image:
    image = Image.new("RGB", (64, 5))
    pixels = image.load()
    noise = PeriodicNoise(64, 8, 8, 4401)
    rng = random.Random(4402)
    rows = ((205, 201, 193), (145, 141, 134), (123, 119, 113), (101, 98, 92), (43, 42, 40))
    for y in range(5):
        for x in range(64):
            amount = 3.5 * noise.at(x, y) + rng.uniform(-1.4, 1.4)
            pixels[x, y] = shade(rows[y], amount)
    for cx, span in ((9, 3), (41, 4), (57, 2)):
        for x in range(cx, cx + span):
            for y in (1, 2, 3):
                if rng.random() < 0.27:
                    continue
                pixels[x % 64, y] = blend(pixels[x % 64, y], RUST[1 if y < 3 else 2], 0.45)
    return image


def rivet() -> Image.Image:
    image = Image.new("RGBA", (4, 4), (0, 0, 0, 0))
    image.putdata([
        (0, 0, 0, 0), (207, 203, 195, 190), (156, 151, 143, 230), (0, 0, 0, 0),
        (191, 186, 176, 235), (169, 164, 155, 255), (139, 135, 127, 255), (83, 51, 35, 122),
        (145, 141, 133, 230), (132, 128, 121, 255), (94, 91, 85, 255), (61, 29, 14, 155),
        (0, 0, 0, 0), (92, 88, 81, 215), (43, 42, 40, 230), (0, 0, 0, 0),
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
    image = Image.new("RGB", (8, 8), (134, 130, 124))
    pixels = image.load()
    for y in range(8):
        for x in range(8):
            dx, dy = x - 3.5, y - 3.5
            distance = math.hypot(dx, dy)
            if distance < 2.05:
                pixels[x, y] = (38, 37, 34) if y < 4 else (49, 47, 43)
            elif distance < 2.8:
                if y >= 4:
                    pixels[x, y] = (174, 169, 159)
                elif y <= 3:
                    pixels[x, y] = (83, 81, 77)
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
        "plate.png": plate(1100, ()),
        "plate-2.png": plate(1200, ()),
        "plate-3.png": plate(1300, ()),
        "tread.png": tread(),
        "well.png": well(),
        "beam-h.png": horizontal,
        "beam-v.png": horizontal.transpose(Image.Transpose.ROTATE_90),
        "rivet.png": rivet(),
        "hazard.png": hazard(),
        "grille.png": grille(),
        "noise.png": dust_noise(),
        "rust-sheet.png": rust_sheet(),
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
