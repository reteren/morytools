"""Generate Foundry skin textures; commit the PNG outputs. Rerun: python tools/gen_textures.py."""

from __future__ import annotations

import math
import random
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont


OUT = Path(__file__).resolve().parents[1] / "src" / "assets" / "foundry"
STEEL = (134, 130, 124)
WELL = (63, 63, 59)
RUST = ((61, 29, 14), (107, 51, 24), (154, 74, 34), (192, 106, 50))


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


def plate() -> Image.Image:
    size = 128
    image = Image.new("RGB", (size, size))
    pixels = image.load()
    broad = PeriodicNoise(size, size, 32, 1101)
    medium = PeriodicNoise(size, size, 16, 1102)
    brush = PeriodicNoise(size, size, 8, 1103)
    smudge_shape = PeriodicNoise(size, size, 16, 1107)
    rng = random.Random(1104)
    row_offsets = [rng.uniform(-1.1, 1.1) for _ in range(size)]
    smudges = ((21, 31, 25, 16, 9.5, -0.25), (96, 76, 30, 21, 10.0, 0.35),
               (42, 115, 20, 13, 7.0, 0.15))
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
    stains = random.Random(1105)
    anchors = ((13, 23, 3), (81, 37, 4), (104, 83, 3), (38, 108, 2))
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

    for _ in range(22):
        anchor_x, anchor_y, _ = stains.choice(anchors)
        if stains.random() < 0.75:
            x = (anchor_x + stains.randrange(-17, 18)) % size
            y = (anchor_y + stains.randrange(-14, 15)) % size
        else:
            x, y = stains.randrange(size), stains.randrange(size)
        pixels[x, y] = blend(pixels[x, y], RUST[1], stains.uniform(0.35, 0.58))

    grime = random.Random(1106)
    for _ in range(48):
        x, y = grime.randrange(size), grime.randrange(size)
        pixels[x, y] = blend(pixels[x, y], (56, 54, 51), grime.uniform(0.25, 0.52))
    return image


def plate_frame() -> Image.Image:
    image = Image.new("RGBA", (64, 64), (0, 0, 0, 0))
    pixels = image.load()
    top = PeriodicNoise(32, 32, 8, 2201)
    bottom = PeriodicNoise(32, 32, 8, 2202)
    left = PeriodicNoise(32, 32, 8, 2203)
    right = PeriodicNoise(32, 32, 8, 2204)
    detail = PeriodicNoise(32, 32, 4, 2205)
    crust = PeriodicNoise(32, 32, 2, 2206)
    for y in range(64):
        for x in range(64):
            if 16 <= x < 48 and 16 <= y < 48:
                continue
            corner = (x < 16 or x >= 48) and (y < 16 or y >= 48)
            edges = []
            if y < 16:
                edges.append((y, top.at(x, 0), x))
            if y >= 48:
                edges.append((63 - y, bottom.at(x, 0), x))
            if x < 16:
                edges.append((x, left.at(y, 0), y))
            if x >= 48:
                edges.append((63 - x, right.at(y, 0), y))
            strength = 0.0
            depth_position = 0.0
            for distance, variation, along in edges:
                reach = 10.5 + 2.4 * variation + 3.4 * detail.at(along, 0)
                reach += 2.0 * crust.at(along, 0)
                reach += 2.7 if corner else 0
                reach = max(6.0, min(16.0, reach))
                local = max(0.0, min(1.0, (reach - distance) / 3.2))
                if local > strength:
                    strength, depth_position = local, distance
            # Thick oxidation, with a jagged inner boundary and a softened last few texels.
            if strength <= 0:
                continue
            texture = 0.88 + 0.18 * detail.at(x, y) + 0.12 * crust.at(x, y)
            alpha = clamp((230 if depth_position < 2 else 205) * strength * texture)
            if alpha < 3:
                continue
            fleck = 0.7 * detail.at(x, y) + 0.3 * crust.at(x, y)
            if depth_position < 2:
                color = RUST[0] if fleck < 0.25 else RUST[1]
            elif fleck < -0.35:
                color = RUST[0] if depth_position < 6 else RUST[1]
            elif fleck > 0.42 and depth_position >= 5:
                color = RUST[3]
            elif depth_position < 6 or fleck < 0.15:
                color = RUST[1]
            else:
                color = RUST[2]
            pixels[x, y] = (*color, alpha)

    # Runnels extend from the top crust; two more travel down the side strips.
    for center, length, width in ((7, 13, 2), (24, 14, 1), (42, 9, 2), (57, 12, 1)):
        for y in range(4, min(16, length + 1)):
            drift = round(0.75 * math.sin(y * 0.62 + center))
            for offset in range(width):
                x = center + drift + offset
                old = pixels[x, y]
                alpha = clamp(173 - 4.5 * y - 22 * offset)
                pixels[x, y] = (*(RUST[1] if y < 8 else RUST[2]), max(old[3], alpha))
    for x, start, length in ((8, 21, 13), (55, 29, 15)):
        for y in range(start, start + length):
            px = x + round(0.6 * math.sin(y * 0.51))
            old = pixels[px, y]
            alpha = clamp(165 - 2.5 * (y - start))
            pixels[px, y] = (*(RUST[1] if y < start + 6 else RUST[2]), max(old[3], alpha))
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


def mock_panel(plate_image: Image.Image, frame: Image.Image) -> Image.Image:
    width, height, border = 320, 160, 16
    panel = Image.new("RGB", (width, height))
    for y in range(0, height, plate_image.height):
        for x in range(0, width, plate_image.width):
            panel.paste(plate_image, (x, y))
    panel = panel.convert("RGBA")

    # Tile the 32-texel edge strips exactly as CSS border-image: round does here.
    for x in range(border, width - border, 32):
        panel.alpha_composite(frame.crop((16, 0, 48, 16)), (x, 0))
        panel.alpha_composite(frame.crop((16, 48, 48, 64)), (x, height - border))
    for y in range(border, height - border, 32):
        panel.alpha_composite(frame.crop((0, 16, 16, 48)), (0, y))
        panel.alpha_composite(frame.crop((48, 16, 64, 48)), (width - border, y))
    for source, destination in (
        ((0, 0, 16, 16), (0, 0)),
        ((48, 0, 64, 16), (width - border, 0)),
        ((0, 48, 16, 64), (0, height - border)),
        ((48, 48, 64, 64), (width - border, height - border)),
    ):
        panel.alpha_composite(frame.crop(source), destination)
    return panel


def preview(images: dict[str, Image.Image]) -> Image.Image:
    canvas = Image.new("RGB", (1240, 1490), (34, 33, 31))
    draw = ImageDraw.Draw(canvas)
    font = ImageFont.load_default(size=16)

    def tile(name: str, x: int, y: int, repeat: bool = True, base: Image.Image | None = None) -> None:
        source = images[name]
        factor = 3 if repeat else 1
        cell = Image.new("RGBA", (source.width * factor, source.height * factor), (94, 91, 86, 255))
        if base is not None:
            cell.alpha_composite(base.convert("RGBA"))
        for row in range(factor):
            for column in range(factor):
                cell.alpha_composite(source.convert("RGBA"), (column * source.width, row * source.height))
        scaled = cell.resize((cell.width * 2, cell.height * 2), Image.Resampling.NEAREST)
        canvas.paste(scaled.convert("RGB"), (x, y))
        draw.text((x, y - 23), name + ("  3x3" if repeat else ""), fill=(225, 219, 207), font=font)

    tile("plate.png", 20, 45)
    tile("well.png", 815, 45)
    tile("noise.png", 815, 490)
    # Show the transparent frame over the actual plate material.
    tile("plate-frame.png", 815, 950, repeat=False, base=images["plate.png"].crop((0, 0, 64, 64)))
    tile("beam-h.png", 20, 860)
    tile("beam-v.png", 450, 860)
    tile("hazard.png", 600, 860)
    tile("grille.png", 750, 860)
    tile("rivet.png", 900, 860, repeat=False)
    panel = mock_panel(images["plate.png"], images["plate-frame.png"])
    panel = panel.resize((panel.width * 2, panel.height * 2), Image.Resampling.NEAREST)
    canvas.paste(panel.convert("RGB"), (520, 1130))
    draw.text((520, 1107), "mock panel  320x160 texels", fill=(225, 219, 207), font=font)
    return canvas


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    horizontal = beam_h()
    images = {
        "plate.png": plate(),
        "plate-frame.png": plate_frame(),
        "well.png": well(),
        "beam-h.png": horizontal,
        "beam-v.png": horizontal.transpose(Image.Transpose.ROTATE_90),
        "rivet.png": rivet(),
        "hazard.png": hazard(),
        "grille.png": grille(),
        "noise.png": dust_noise(),
    }
    for name, image in images.items():
        image.save(OUT / name, optimize=True)
    preview(images).save(OUT / "preview.png", optimize=True)


if __name__ == "__main__":
    main()
