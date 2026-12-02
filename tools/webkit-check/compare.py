"""Build side-by-side images and compare layout and RGBA bytes (requires Pillow)."""

import json
from itertools import groupby
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw


ROOT = Path(__file__).resolve().parents[2] / 'target' / 'webkit-check'
CHROMIUM = ROOT / 'chromium'
WEBKIT = ROOT / 'webkit'
OUT = ROOT / 'compare'


def read_json(path):
    return json.loads(path.read_text(encoding='utf-8'))


def write_json(name, data):
    (OUT / name).write_text(json.dumps(data, ensure_ascii=False, indent=2) + '\n', encoding='utf-8')


def rectangles(a, b):
    left = {control['key']: control['rect'] for control in a}
    right = {control['key']: control['rect'] for control in b}
    moved = []
    for key in sorted(left.keys() & right.keys()):
        deltas = [round(y - x, 4) for x, y in zip(left[key], right[key])]
        moved.append({'key': key, 'chromium': left[key], 'webkit': right[key],
                      'deltas': deltas, 'max': max(map(abs, deltas))})
    moved.sort(key=lambda entry: entry['max'], reverse=True)
    return {'matched': len(moved), 'chromiumOnly': sorted(left.keys() - right.keys()),
            'webkitOnly': sorted(right.keys() - left.keys()), 'over1px': sum(entry['max'] > 1 for entry in moved),
            'maximum': moved[0]['max'] if moved else None, 'matchedRects': moved}


def rgb_diff(a, b):
    diff = ImageChops.difference(a, b)
    hist = diff.histogram()
    max_rgb = max(channel[1] for channel in diff.getextrema())
    mean_rgb = sum((index % 256) * count for index, count in enumerate(hist)) / sum(hist)
    return {'max': max_rgb, 'mean': mean_rgb}


def labeled_pair(a, b, name):
    w, h = a.size
    pair = Image.new('RGB', (w * 2, h + 22), '#202329')
    pair.paste(a, (0, 22))
    pair.paste(b, (w, 22))
    draw = ImageDraw.Draw(pair)
    draw.text((5, 4), f'{name} / Chromium', fill='white')
    draw.text((w + 5, 4), f'{name} / WebKit', fill='white')
    return pair


def contact_sheets(pairs, name):
    columns, rows = 2, 4
    w, h = 820, 306
    for group in range(0, len(pairs), columns * rows):
        sheet = Image.new('RGB', (columns * w, rows * h), '#171717')
        for i, (label, path) in enumerate(pairs[group:group + columns * rows]):
            with Image.open(path) as img:
                tile = img.resize((w, h - 20), Image.Resampling.LANCZOS)
                x, y = i % columns * w, i // columns * h
                sheet.paste(tile, (x, y + 19))
                ImageDraw.Draw(sheet).text((x + 5, y + 3), f'{label} | Chromium left / WebKit right', fill='white')
        sheet.save(OUT / f'{name}-{group // (columns * rows) + 1}.png')


def ui():
    collection = {}
    for design in ('foundry', 'simple'):
        (OUT / design).mkdir(parents=True, exist_ok=True)
        pairs = {'empty': [], 'image': []}
        for path in sorted((CHROMIUM / design).glob('*.json')):
            left = read_json(path)
            right = read_json(WEBKIT / design / path.name)
            with Image.open(path.with_suffix('.png')) as left_png, Image.open(WEBKIT / design / path.with_suffix('.png').name) as right_png:
                a = left_png.convert('RGB')
                b = right_png.convert('RGB')
            pair_path = OUT / design / f'{path.stem}.png'
            labeled_pair(a, b, path.stem).save(pair_path)
            pairs['image' if path.stem.endswith('-image') else 'empty'].append((path.stem, pair_path))
            collection[f'{design}/{path.stem}'] = {**rectangles(left['controls'], right['controls']), 'screenshot': rgb_diff(a, b)}
        for kind, images in pairs.items():
            contact_sheets(images, f'{design}-{kind}')
    write_json('layout.json', collection)
    # CSS zoom has different rectangle semantics in the two engines. Compare the actual
    # Simple card fills on scan lines that miss the text and the rounded corners.
    if not (CHROMIUM / 'simple' / 'home.png').exists() or not (WEBKIT / 'simple' / 'home.png').exists():
        return
    scans = {}
    for path in (CHROMIUM, WEBKIT):
        with Image.open(path / 'simple' / 'home.png') as source:
            picture = source.convert('RGB')
        scans[path.name] = {}
        for axis, start, end, point in [('x', 0, 1180, 135), ('y', 110, 810, 1148)]:
            samples = (picture.getpixel((i, point) if axis == 'x' else (point, i)) for i in range(start, end))
            spans = []
            cursor = start
            for color, group in groupby(samples):
                count = sum(1 for _ in group)
                if color == (83, 83, 83) and count > 8:
                    spans.append([cursor, cursor + count])
                cursor += count
            scans[path.name][axis] = spans
    write_json('home-painted.json', scans)


def pixel_diff(a, b):
    diffs = [abs(x - y) for x, y in zip(a, b)]
    # Colors at very low alpha can differ after unpremultiplication without being visible.
    associated = []
    for i in range(0, len(a), 4):
        associated.extend(abs(a[i + c] * a[i + 3] - b[i + c] * b[i + 3]) / 255 for c in range(3))
        associated.append(diffs[i + 3])
    return {'max': max(diffs), 'mean': sum(diffs) / len(diffs), 'alphaMax': max(diffs[3::4]),
            'opaqueMax': max((diffs[i] for i in range(len(a)) if a[i | 3] == b[i | 3] == 255), default=None),
            'premultipliedMax': max(associated), 'premultipliedMean': sum(associated) / len(associated),
            'changedPixels': sum(any(diffs[i:i + 4]) for i in range(0, len(a), 4))}


def text_alignment(dirs):
    with Image.open(dirs[0] / 'text.png') as left, Image.open(dirs[1] / 'text.png') as right:
        a, b = left.getchannel('A'), right.getchannel('A')
    shifts = {}
    for offset in range(-5, 6):
        shifted = Image.new('L', a.size)
        shifted.paste(b, (0, offset))
        shifts[offset] = sum(ImageChops.difference(a, shifted).tobytes()) / (a.width * a.height)
    best = min(shifts, key=shifts.get)
    return {'boundingBoxes': [a.getbbox(), b.getbbox()], 'webkitShiftY': best,
            'alphaMeanBefore': shifts[0], 'alphaMeanAfter': shifts[best]}


def editor():
    dirs = [engine / 'editor-pixels' for engine in (CHROMIUM, WEBKIT)]
    a, b = [read_json(path / 'metrics.json')['cases'] for path in dirs]
    output = {}
    for name, info in a.items():
        screens = [value.get('width') and [value['width'], value['height']] for value in (info, b[name])]
        if not all(screens):
            output[name] = {'chromium': info, 'webkit': b[name]}
            continue
        sizes = [tuple(size) for size in screens]
        width, height = map(max, zip(*sizes))
        result = []
        for path, size in zip(dirs, sizes):
            data = (path / f'{name}.rgba').read_bytes()
            image = Image.frombytes('RGBA', size, data)
            if size != (width, height):
                padded = Image.new('RGBA', (width, height))
                padded.paste(image)
                data = padded.tobytes()
            result.append(data)
        output[name] = {'sizes': screens, **pixel_diff(*result)}
        baseline = 'renderer-control' if name.startswith('renderer-') else 'input'
        if sizes == [(128, 96), (128, 96)]:
            output[name]['againstBaseline'] = [pixel_diff(data, (path / f'{baseline}.rgba').read_bytes())
                                                for path, data in zip(dirs, result)]
    if 'mean' in output.get('text', {}) and output['text']['sizes'][0] == output['text']['sizes'][1]:
        output['text']['alignment'] = text_alignment(dirs)
    write_json('editor.json', output)
    with Image.open(dirs[0] / 'sheet.png') as a, Image.open(dirs[1] / 'sheet.png') as b:
        labeled_pair(a, b, 'Editor pixels').save(OUT / 'editor.png')


def scrollbar_control():
    diagnostic = ROOT / 'chromium-scrollbars'
    if not diagnostic.is_dir():
        return
    result = {}
    for path in sorted(diagnostic.glob('*/*.json')):
        key = path.relative_to(diagnostic)
        right = WEBKIT / key
        if right.exists():
            result[key.with_suffix('').as_posix()] = rectangles(read_json(path)['controls'], read_json(right)['controls'])
    write_json('scrollbars.json', result)


if __name__ == '__main__':
    OUT.mkdir(parents=True, exist_ok=True)
    if (CHROMIUM / 'foundry').is_dir():
        ui()
    if (CHROMIUM / 'editor-pixels' / 'metrics.json').is_file():
        editor()
    scrollbar_control()
