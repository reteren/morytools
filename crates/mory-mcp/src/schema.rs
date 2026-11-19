//! `tools/list`: names, descriptions and JSON Schemas of every tool.

use serde_json::{json, Map, Value};

fn tool(
    name: &str,
    title: &str,
    description: &str,
    props: Value,
    required: &[&str],
    read_only: bool,
) -> Value {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": props,
            "required": required,
        },
        "annotations": {
            "title": title,
            "readOnlyHint": read_only,
            "destructiveHint": false,
            "idempotentHint": read_only,
            "openWorldHint": false,
        },
    })
}

fn s(desc: &str) -> Value {
    json!({ "type": "string", "description": desc })
}
fn n(desc: &str) -> Value {
    json!({ "type": "number", "description": desc })
}
fn i(desc: &str) -> Value {
    json!({ "type": "integer", "description": desc })
}
fn b(desc: &str) -> Value {
    json!({ "type": "boolean", "description": desc })
}
fn e(desc: &str, values: &[&str]) -> Value {
    json!({ "type": "string", "enum": values, "description": desc })
}
fn nums(desc: &str) -> Value {
    json!({ "type": "array", "items": { "type": "number" }, "description": desc })
}
fn strs(desc: &str) -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "description": desc })
}
fn obj(desc: &str) -> Value {
    json!({ "type": "object", "description": desc, "additionalProperties": true })
}

/// Common to the tools that write a file.
fn out_props(mut props: Value, params_doc: &str) -> Value {
    let m: &mut Map<String, Value> = props.as_object_mut().expect("object");
    m.insert(
        "output".into(),
        s("Output path. Default: next to the input as <name>_<tool>.<ext>, never overwriting an existing file."),
    );
    m.insert("preview".into(), b("Return a small picture of the result (default true)."));
    m.insert("previewSize".into(), i("Longest side of that picture, px (default 384)."));
    m.insert(
        "params".into(),
        obj(&format!(
            "Advanced: raw engine parameters (camelCase JSON, exactly what the morytools app sends), deep-merged over what the other arguments built. {params_doc}"
        )),
    );
    props
}

pub fn tools() -> Vec<Value> {
    let input = || s("Absolute path of the input file.");
    vec![
        // ------------------------------------------------------------ Repix
        tool(
            "repix",
            "Repix: picture → pixel-art sprite",
            "Turns any picture into a crisp pixel-art sprite (morytools' Repix): cuts the background away with BiRefNet \
             (Remove background's model, needs the onnxruntime + birefnet packs; the mask is cached per file), fits the object \
             into a size×size square with transparent margins (no stretching), keeps a sprite pixel only when at least \
             `threshold` of its patch is object and gives it the hard colour of the patch centre (no blur), then optionally \
             limits the palette (median cut, optional Floyd–Steinberg dither). Always writes PNG, alpha is hard (0 or 255). \
             Typical: AI-made 'pixel art' with uneven pseudo-pixels → size 32–64, colors 8–24. \
             Tips: higher threshold (0.6–0.75) trims fringe and stray dots; lower (0.3–0.4) keeps thin parts (antennas, outlines). \
             A picture that is already transparent works with removeBackground:false. Returns the sprite's colours and a preview. \
             Use repix_variants first when unsure about size/threshold/colours.",
            out_props(
                json!({
                    "input": input(),
                    "inputs": strs("Several pictures at once (batch); use with outputDir."),
                    "outputDir": s("Folder for the sprites (batch, or instead of output)."),
                    "size": json!({
                        "anyOf": [{ "type": "integer", "minimum": 1, "maximum": 1024 }, { "type": "string", "enum": ["auto"] }],
                        "description": "Side of the square sprite, px: 1–1024 (the app offers 16, 32, 64, 128, 256). Default 64.                             \"auto\" finds the pseudo-pixel grid of blown-up / AI pixel art and puts one sprite pixel on each block                             (best for AI 'pixel art'; the answer says what it found)."
                    }),
                    "threshold": n("0–1: share of a sprite pixel's patch that must be object for the pixel to stay. Default 0.5."),
                    "removeBackground": b("Cut the background with BiRefNet (default true). If not given and the packs are missing, the sprite is made without it and a warning says so."),
                    "colors": i("Limit the palette to this many colours, 2–256; 0 = no limit (default: no limit)."),
                    "limitColors": b("Turn colour limiting on/off explicitly (colors > 0 turns it on)."),
                    "dither": b("Floyd–Steinberg dithering when limiting colours (default false; usually off for clean sprites)."),
                    "gpu": b("Run BiRefNet on DirectML (default true); false = CPU."),
                    "previewBackground": s("checker (default), white, black, none or #rrggbb."),
                    "grid": b("Draw the pixel grid on the preview (default false)."),
                }),
                "RepixParams: {size, removeBg, threshold, limitColors, colors, dither}.",
            ),
            &[],
            false,
        ),
        tool(
            "repix_variants",
            "Repix: compare settings",
            "Renders several Repix settings of ONE picture and returns them side by side in one image (numbered left→right, \
             top→bottom) with a table: size, threshold, colours, colours used, file path. The background mask is computed once \
             (and cached for later `repix` calls). Give lists: sizes, thresholds, colorCounts (0 = no limit); every combination \
             is rendered (max 24). With no lists: the auto size (pseudo-pixel grid) plus 32, 64, 96. Files go to outputDir or a temp folder.",
            json!({
                "input": input(),
                "sizes": { "type": "array", "items": { "anyOf": [{ "type": "number" }, { "type": "string", "enum": ["auto"] }] },
                    "description": "Sprite sizes, e.g. [\"auto\", 32, 64]. Default: auto (when a grid is found) + 32, 64, 96." },
                "thresholds": nums("Thresholds 0–1, e.g. [0.35, 0.5, 0.7]."),
                "colorCounts": nums("Palette sizes, 0 = no limit, e.g. [0, 16, 8]."),
                "compareDither": b("Also render each limited palette with dithering."),
                "size": i("Base size when `sizes` is not given."),
                "threshold": n("Base threshold when `thresholds` is not given."),
                "colors": i("Base palette when `colorCounts` is not given."),
                "dither": b("Base dithering."),
                "removeBackground": b("Default true."),
                "gpu": b("Default true."),
                "outputDir": s("Where the variant files go (default: %TEMP%\\morytools-mcp\\variants\\...)."),
                "columns": i("Tiles per row (default up to 4)."),
                "cellSize": i("Tile size in the sheet, px (64–512)."),
                "params": obj("Raw RepixParams merged over the base."),
            }),
            &["input"],
            false,
        ),
        tool(
            "repix_inspect",
            "Repix: read a sprite as text",
            "Prints a sprite as a character map so pixels can be addressed exactly: a legend (character → #rrggbb → pixel count, \
             most used colour = 'A', '.' = transparent), an x ruler (x mod 10) and one row per y with its number. Also returns the \
             legend as JSON for repix_edit's `paint` and a zoomed preview with a pixel grid (darker line every 8 px). \
             Sprites over 128×128 need `region`.",
            json!({
                "input": input(),
                "region": { "type": "object", "description": "Part of the sprite: {x, y, width, height}.", "properties": {
                    "x": { "type": "integer" }, "y": { "type": "integer" }, "width": { "type": "integer" }, "height": { "type": "integer" } } },
                "map": b("Print the map (default true); false = legend and stats only."),
                "preview": b("Zoomed preview with grid (default true)."),
                "previewSize": i("Longest side of the preview (default 640)."),
            }),
            &["input"],
            true,
        ),
        tool(
            "repix_edit",
            "Repix: edit sprite pixels",
            "Hand touch-up of a sprite (any PNG), applied in order. Writes in place by default and keeps a backup (path in the answer). \
             ops (coordinates are pixels, x→right, y→down, rects inclusive [x0,y0,x1,y1]; colours \"#rrggbb\", null/\"transparent\" erases):\n\
             • {op:\"paint\", x, y, rows:[\"..AAB.\", ...], legend?:{\"A\":\"#112233\"}} — rows of characters from (x,y); without \
             legend the sprite's own repix_inspect legend is used; '.' = transparent; ' ' or '_' = leave as is.\n\
             • {op:\"pixels\", color, pixels:[[x,y],...]} / {op:\"erase\", pixels:[[x,y],...]}\n\
             • {op:\"fill\", at:[x,y], color, tolerance?:0-100, global?:false, selection?:[x0,y0,x1,y1]} — paint bucket like the app \
             (global = every matching pixel)\n\
             • {op:\"replace\", from:\"#rrggbb\"|\"transparent\", to:\"#rrggbb\"|null, tolerance?:0-100} — recolour everywhere\n\
             • {op:\"rect\", rect, color, filled?:true} · {op:\"line\", from:[x,y], to:[x,y], color} · {op:\"clear\", rect}\n\
             • {op:\"outline\", color, diagonal?:false} — 1 px outline around the opaque shape\n\
             • {op:\"flip\", axis:\"horizontal\"|\"vertical\"} · {op:\"shift\", dx, dy}\n\
             Returns changed pixel count and a preview with grid.",
            json!({
                "input": s("Sprite to edit (PNG)."),
                "ops": { "type": "array", "items": { "type": "object" }, "description": "Operations, see the tool description." },
                "edits": { "type": "array", "items": { "type": "object" }, "description": "Alternative: the app's own edit list ({kind:\"pixels\"|\"fill\"|\"clear\", ...}), applied before ops." },
                "output": s("Write here instead of in place."),
                "preview": b("Default true."),
                "previewSize": i("Default 512."),
                "grid": b("Pixel grid on the preview (default true)."),
            }),
            &["input"],
            false,
        ),
        // ------------------------------------------------------------ look
        tool(
            "view_image",
            "View an image",
            "Returns any picture the engine reads (PNG, JPEG, GIF first frame, WebP, BMP, TIFF, TGA, ICO, HEIC/AVIF via Windows) \
             as an image you can see: big pictures scaled down, small ones (pixel art) enlarged crisply, transparency on a checkerboard.",
            json!({
                "input": input(),
                "maxSize": i("Longest side shown, px (default 768, max 2048)."),
                "background": s("checker (default), white, black, none or #rrggbb."),
                "grid": b("Pixel grid when enlarged ≥ 6×."),
            }),
            &["input"],
            true,
        ),
        tool(
            "image_info",
            "File info",
            "What a file is: kind, size, dimensions, alpha, animation (frames, duration), whether it looks like pixel art, \
             which morytools tools open it and what it converts to. Video/audio details through the ffmpeg pack.",
            json!({ "input": input() }),
            &["input"],
            true,
        ),
        tool(
            "morytools_status",
            "Status",
            "Server version, which tools are ready, installed packs and their folders.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "packs",
            "Packs (external engines)",
            "List, download, install from file or remove the packs (FFmpeg, Real-ESRGAN, onnxruntime, BiRefNet, MuPDF, LibreOffice, \
             Calibre, Inkscape, Ghostscript, UniConvertor, pandoc, OCR languages) in %LOCALAPPDATA%\\morytools\\packs — the same \
             folder the app uses. `download` goes to the internet: only when the user asked for it.",
            json!({
                "action": e("Default list.", &["list", "download", "install", "remove"]),
                "id": s("Pack id (download/remove)."),
                "file": s("Pack archive (install)."),
            }),
            &[],
            false,
        ),
        // ------------------------------------------------------------ tools
        tool(
            "crop_stretch",
            "Crop & Stretch",
            "Crop and/or resize pictures, animated GIF/WebP (timing kept, trim with startMs/endMs, speed) and video/audio \
             (FFmpeg pack). Width or height alone keeps the aspect (keepAspect, default true); both = stretch.",
            out_props(
                json!({
                    "input": input(),
                    "crop": { "type": "object", "description": "{x, y, width, height} in source pixels.", "properties": {
                        "x": { "type": "integer" }, "y": { "type": "integer" }, "width": { "type": "integer" }, "height": { "type": "integer" } } },
                    "width": i("Output width."),
                    "height": i("Output height."),
                    "scale": n("Output = crop × scale (e.g. 0.5)."),
                    "keepAspect": b("Default true."),
                    "filter": e("Resampling (default lanczos; nearest for pixel art).", &["lanczos", "bicubic", "bilinear", "nearest"]),
                    "startMs": i("Animation/video: start."),
                    "endMs": i("Animation/video: end."),
                    "speed": n("Animation/video speed (default 1)."),
                    "cpu": b("Video: no hardware encoder."),
                }),
                "CropStretchParams: {crop, output:{width,height}, filter, startMs, endMs, speed, tracks:{dropVideo, dropAudio, audio, record, fit, pieces}}.",
            ),
            &["input"],
            false,
        ),
        tool(
            "compress",
            "Compress",
            "Makes a file smaller without changing its format (PNG, JPEG, WebP, GIF, TIFF, BMP, ICO; video/audio via FFmpeg). \
             Refuses (noGain) when the result would not be smaller.",
            out_props(
                json!({
                    "input": input(),
                    "strength": i("0 = gentle (lossless where possible) … 100 = smallest. Default 40."),
                    "targetMb": n("Video/audio: target size in MB."),
                    "cpu": b("Video: no hardware encoder."),
                }),
                "CompressParams: {strength, png, jpeg, webp, gif, av:{targetMb, preset, audio, maxKbps, audioKbps, fps, sampleRate, channels, cpuOnly}}.",
            ),
            &["input"],
            false,
        ),
        tool(
            "texture_rip",
            "Texture Ripper",
            "Cuts flat textures out of a photo by perspective: each quad (4 corners, clockwise from top-left, source pixels) \
             becomes a straight rectangle; several quads are laid out in one PNG.",
            out_props(
                json!({
                    "input": input(),
                    "quads": { "type": "array", "description": "[[[x1,y1],[x2,y2],[x3,y3],[x4,y4]], ...] or flat [x1,y1,...,y4].", "items": { "type": "array" } },
                    "width": i("Output width of each piece (default: from the quad)."),
                    "height": i("Output height of each piece."),
                }),
                "RipParams: {regions:[{corners:[{x,y}×4], width, height, rotate, flip}]}.",
            ),
            &["input", "quads"],
            false,
        ),
        tool(
            "upscale",
            "Upscale (Real-ESRGAN)",
            "AI upscaling with Real-ESRGAN-ncnn-vulkan on the GPU (realesrgan pack). Without input (or listModels) lists the models.",
            out_props(
                json!({
                    "input": input(),
                    "model": s("Default realesrgan-x4plus (anime: realesrgan-x4plus-anime)."),
                    "scale": n("1–16 (default 4)."),
                    "tta": b("8× slower, slightly better."),
                    "listModels": b("Only list the installed models."),
                }),
                "UpscaleParams: {model, scale, tta}.",
            ),
            &[],
            false,
        ),
        tool(
            "remove_background",
            "Remove background",
            "Cuts the background away (BiRefNet on ONNX Runtime/DirectML; onnxruntime + birefnet packs) at full resolution; PNG with alpha.",
            out_props(
                json!({
                    "input": input(),
                    "hardEdges": b("No half-transparent pixels."),
                    "cleanEdges": b("Remove the background's colour from soft edges (default true)."),
                    "gpu": b("Default true."),
                }),
                "RemoveBgParams: {decontaminate, hardEdges, strokes}.",
            ),
            &["input"],
            false,
        ),
        tool(
            "ico_generate",
            "ICO Generator",
            "Windows icon (ICO), cursor (CUR, with hotspot) or favicon set (zip) from a picture or SVG. An .ico/.cur input without \
             output/sizes lists its entries.",
            out_props(
                json!({
                    "input": input(),
                    "sizes": nums("Sizes, e.g. [16, 32, 48, 256] (default the Windows set)."),
                    "preset": e("windows (default), all, favicon.", &["windows", "all", "favicon"]),
                    "hotspot": { "type": "object", "description": "Cursor hotspot {x, y} as 0–1 fractions; makes a CUR." },
                    "png": b("Store every entry as PNG."),
                    "filter": e("Default lanczos (nearest for pixel art).", &["lanczos", "bicubic", "bilinear", "nearest"]),
                }),
                "IcoParams: {output: ico|cur|favicon, sizes:[{size, filter, source}], storage: auto|png|bmp, hotspot}.",
            ),
            &["input"],
            false,
        ),
        tool(
            "metadata",
            "Metadata",
            "Reads EXIF/XMP/ICC/PNG text (photos) or container tags (video/audio), or writes a copy without them.",
            json!({
                "input": input(),
                "action": e("Default read.", &["read", "strip"]),
                "mode": e("strip: what to remove (default all).", &["all", "gps", "camera", "keep-copyright"]),
                "output": s("strip: output path."),
            }),
            &["input"],
            false,
        ),
        tool(
            "palette",
            "Color palette",
            "Main colours of a picture with their share; optional export to .gpl/.ase/.hex/.css/.json/.png.",
            json!({
                "input": input(),
                "colors": i("2–32 (default 8)."),
                "method": e("Default kmeans.", &["kmeans", "median-cut"]),
                "ignoreExtremes": b("Skip near-black and near-white."),
                "export": s("Write the palette here (format by extension)."),
                "params": obj("PaletteParams."),
            }),
            &["input"],
            false,
        ),
        tool(
            "sprite_sheet_slice",
            "Sprite sheet: slice",
            "Cuts a sheet into frames (zip of PNGs) or an animation (gif/webp): grid (cell, margin, spacing) or auto-detected sprites.",
            out_props(
                json!({
                    "input": input(),
                    "cell": nums("[w, h] of a cell (default [32, 32])."),
                    "margin": nums("[x, y] offset of the first cell."),
                    "spacing": nums("[x, y] gap between cells."),
                    "auto": b("Find the sprites instead of a grid."),
                    "skipEmpty": b("Leave out empty cells."),
                    "as": e("Default frames (zip).", &["frames", "gif", "webp"]),
                    "fps": n("Animation speed (default 12)."),
                }),
                "SliceParams.",
            ),
            &["input"],
            false,
        ),
        tool(
            "sprite_sheet_pack",
            "Sprite sheet: pack",
            "Packs pictures, animation frames or video frames into one sheet PNG + atlas JSON (TexturePacker hash or simple).",
            out_props(
                json!({
                    "inputs": strs("Pictures / an animation / a video."),
                    "grid": b("Grid layout instead of tight packing."),
                    "columns": i("Grid columns."),
                    "trim": b("Cut transparent edges of each frame."),
                    "padding": i("Default 2."),
                    "extrude": i("0–4."),
                    "powerOfTwo": b("Sheet side a power of two."),
                    "maxSize": i("Default 4096."),
                    "everyNth": i("Animations/video: every N-th frame."),
                    "json": e("Default texture-packer.", &["texture-packer", "simple"]),
                }),
                "PackParams.",
            ),
            &["inputs"],
            false,
        ),
        tool(
            "convert",
            "Converter",
            "Converts between formats: pictures (PNG, JPEG, WebP, AVIF, GIF, BMP, TIFF, TGA, ICO, DDS, PSD, QOI, SVG embed/trace…), \
             animations, video/audio (FFmpeg), documents (LibreOffice, pandoc), PDF/XPS pages (MuPDF), e-books (Calibre), \
             vector (Inkscape, Ghostscript, UniConvertor). Without `format` it lists the targets for this file and the packs they need.",
            out_props(
                json!({
                    "input": input(),
                    "format": s("Target extension, e.g. webp, png, mp4, pdf, docx, svg."),
                    "quality": i("JPEG/WebP/AVIF quality 0–100."),
                    "lossless": b("WebP lossless."),
                    "trace": b("SVG: trace into shapes instead of embedding pixels."),
                }),
                "ConvertParams (jpegQuality, webpQuality, avifQuality, avifSpeed, ddsFormat, ddsMipmaps, svgScale, videoQuality, audioKbps, animFps, animWidth, everyNth, startMs, endMs, remux, loopForever, cpuOnly, pdfDpi, svgMode…).",
            ),
            &["input"],
            false,
        ),
        tool(
            "text_style",
            "Text Styler",
            "Unicode text styles (fancy fonts, glitch, scripts, symbols…). style \"list\" lists them, \"all\" shows every style, \
             several styles mix (mix: blend|words|layers). `png` renders the text into a picture.",
            json!({
                "style": { "description": "Style id, [ids…] to mix, \"list\" or \"all\".", "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }] },
                "text": s("The text."),
                "intensity": i("0–100."),
                "seed": i("Random seed."),
                "mix": e("When several styles.", &["blend", "words", "layers"]),
                "png": s("Render into this PNG."),
                "color": s("#rrggbb text colour."),
                "background": s("#rrggbb (default transparent)."),
                "fontSize": i("px."),
                "width": i("px."),
                "height": i("px."),
                "params": obj("TextParams {intensity, seed, latin: auto|always|never}."),
            }),
            &[],
            true,
        ),
        tool(
            "pdf_info",
            "PDF info / compare",
            "Pages of a PDF (size, rotation, locked?) through the MuPDF pack; with compareWith, the text differences of two PDFs.",
            json!({ "input": input(), "password": s("For locked files."), "compareWith": s("Second PDF to compare.") }),
            &["input"],
            true,
        ),
        tool(
            "pdf",
            "PDF Editor",
            "Any PDF Editor operation (MuPDF pack; PDF/A via Ghostscript; OCR via ocr-<lang> packs). `operation` is the app's PdfOp JSON, \
             tag \"op\": assemble {pages:[{kind:\"page\",path,index,rotate}|{kind:\"image\",path}]} (merge/reorder/delete/rotate), \
             split {input, mode:\"ranges\"|\"every\"|\"each\", ranges:\"1-3,5\", every}, compress {input, level:\"low\"|\"recommended\"|\"extreme\"}, \
             repair {input}, pdfA {input}, protect {input, userPassword, ownerPassword, allowPrint, allowCopy, allowEdit}, \
             unlock {input, password}, ocr {input, languages:[\"eng\",\"rus\"]}, crop {input, pages:[0-based], rect:[l,t,r,b] shares}, \
             pageNumbers {input, params}, watermark {input, params}, stamp {...}, redact {input, areas:[{page,x,y,width,height}]}. \
             Page indices are 0-based.",
            json!({
                "operation": obj("PdfOp JSON with \"op\"."),
                "output": s("Output path (default next to the first input)."),
            }),
            &["operation"],
            false,
        ),
        tool(
            "editor_filter",
            "Editor filter",
            "Applies one of the Editor's filters (the same Rust code as the app) to a picture, optionally inside a selection mask \
             (grey PNG). filter = {kind, ...}: gaussianBlur{radius}, motionBlur{angle,distance}, pixelate{cell}, twirl{angle,radius}, \
             spherize{amount,radius}, sharpen{amount,radius}, addNoise{amount,mono,seed}, brightnessContrast{brightness,contrast}, \
             hueSaturation{hue,saturation,lightness}, invert, desaturate, posterize{levels}, threshold{level}, crystallize{cell}, \
             mezzotint{amount}, pointillize{cell}, fragment{distance}, wind{strength,angle,frequency}, findEdges, diffuse{mode}, \
             tiles{count,offset,fill,foreground,background}, solarize, emboss{angle,height,amount}.",
            out_props(
                json!({
                    "input": input(),
                    "filter": obj("{kind:\"gaussianBlur\", radius: 4} etc."),
                    "selection": s("Grey PNG mask of the same size (white = affected)."),
                }),
                "(unused here; the filter object is the parameters).",
            ),
            &["input", "filter"],
            false,
        ),
    ]
}
