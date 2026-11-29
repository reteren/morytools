//! `tools/list`: names, descriptions and JSON Schemas of every tool.
//!
//! The model reads every byte of this on every turn, so it is kept short
//! (D-101): only what changes a call is described, defaults in a few words.
//! Rarely used arguments are accepted but not listed (`gpu`, `previewSize`,
//! `limitColors`, `previewBackground`, the app's `edits` list, `cpu`, most
//! `params`). Titles and annotations go to the client, not to the model.

use serde_json::{json, Map, Value};

/// What a tool does to the machine, for the client's annotations. The spec's
/// defaults are: destructive, not idempotent, open world.
#[derive(Clone, Copy)]
enum Kind {
    /// Only looks.
    Read,
    /// Writes a new file, never over an existing one.
    Write,
    /// Changes the given file (a backup is kept).
    Edit,
    /// Writes a new file from the internet.
    Net,
    /// Downloads and removes packs: the spec's defaults hold.
    Packs,
}

fn tool(name: &str, title: &str, description: &str, props: Value, required: &[&str], kind: Kind) -> Value {
    let mut schema = json!({ "type": "object", "properties": props });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    let mut t = json!({ "name": name, "title": title, "description": description, "inputSchema": schema });
    let hints = match kind {
        Kind::Read => json!({ "readOnlyHint": true, "openWorldHint": false }),
        Kind::Write => json!({ "destructiveHint": false, "openWorldHint": false }),
        Kind::Edit => json!({ "openWorldHint": false }),
        Kind::Net => json!({ "destructiveHint": false }),
        Kind::Packs => Value::Null,
    };
    if !hints.is_null() {
        t["annotations"] = hints;
    }
    t
}

fn typed(kind: &str, desc: &str) -> Value {
    if desc.is_empty() {
        json!({ "type": kind })
    } else {
        json!({ "type": kind, "description": desc })
    }
}
fn s(desc: &str) -> Value {
    typed("string", desc)
}
fn n(desc: &str) -> Value {
    typed("number", desc)
}
fn i(desc: &str) -> Value {
    typed("integer", desc)
}
fn b(desc: &str) -> Value {
    typed("boolean", desc)
}
fn obj(desc: &str) -> Value {
    typed("object", desc)
}
fn e(values: &[&str]) -> Value {
    json!({ "type": "string", "enum": values })
}
fn list(item: &str, desc: &str) -> Value {
    let mut v = json!({ "type": "array", "items": { "type": item } });
    if !desc.is_empty() {
        v["description"] = json!(desc);
    }
    v
}

const FILTERS: [&str; 4] = ["lanczos", "bicubic", "bilinear", "nearest"];

/// `output` and `preview`, common to the tools that write a picture.
fn out(mut props: Value) -> Value {
    let m: &mut Map<String, Value> = props.as_object_mut().expect("object");
    m.insert("output".into(), s(""));
    m.insert("preview".into(), b("Image of the result (default true)"));
    props
}

pub fn tools() -> Vec<Value> {
    let input = || s("");
    vec![
        // ------------------------------------------------------------ Repix
        tool(
            "repix",
            "Repix",
            "Picture → pixel-art PNG sprite (hard alpha). Cuts the background (packs onnxruntime+birefnet; mask \
             cached per file), fits it in a size² square, keeps a pixel when ≥threshold of its patch is object. \
             AI 'pixel art': size \"auto\". Unsure? repix_variants first.",
            out(json!({
                "input": input(),
                "inputs": list("string", "Batch, with outputDir"),
                "outputDir": s(""),
                "size": { "anyOf": [{ "type": "integer" }, { "const": "auto" }],
                    "description": "1-1024, default 64; auto = the picture's pseudo-pixel grid" },
                "threshold": n("0-1, default 0.5; higher trims fringe, lower keeps thin parts"),
                "colors": i("Palette limit 2-256 (default none)"),
                "dither": b("With colors"),
                "removeBackground": b("Default true"),
                "grid": b("Pixel grid on the preview"),
            })),
            &[],
            Kind::Write,
        ),
        tool(
            "repix_variants",
            "Repix: compare",
            "Renders combinations of Repix settings of one picture (max 24) on one numbered sheet with a table; the \
             mask is computed once. Default sizes: auto, 32, 64, 96. size/threshold/colors/dither are the base for \
             lists not given.",
            json!({
                "input": input(),
                "sizes": { "type": "array", "items": { "type": ["integer", "string"] }, "description": "px or \"auto\"" },
                "thresholds": list("number", ""),
                "colorCounts": list("integer", "0 = no limit"),
                "compareDither": b("Each limited palette also dithered"),
                "size": i(""),
                "threshold": n(""),
                "colors": i(""),
                "dither": b(""),
                "removeBackground": b(""),
                "outputDir": s("Default: a temp folder"),
            }),
            &["input"],
            Kind::Write,
        ),
        tool(
            "repix_inspect",
            "Repix: read",
            "A sprite as text: legend (char, #hex, count; '.' transparent), x ruler, numbered rows, and a zoomed grid \
             preview. Over 128² needs region.",
            json!({
                "input": input(),
                "region": obj("{x,y,width,height}"),
                "map": b("false = legend only"),
                "preview": b(""),
            }),
            &["input"],
            Kind::Read,
        ),
        tool(
            "repix_edit",
            "Repix: edit",
            "Edits a sprite in order; in place with a backup unless output. x right, y down; rect [x0,y0,x1,y1] \
             inclusive; color \"#rrggbb\", null erases. ops [{op,...}]: paint{x,y,rows:[\"..AB\"],legend?} \
             (repix_inspect chars, '.' clears, ' ' keeps) · pixels{color,pixels:[[x,y]]} · erase{pixels} · \
             fill{at:[x,y],color,tolerance?,global?,selection?} · replace{from,to,tolerance?} · \
             rect{rect,color,filled?} · line{from,to,color} · clear{rect} · outline{color,diagonal?} · flip{axis} · \
             shift{dx,dy}",
            json!({
                "input": input(),
                "ops": list("object", ""),
                "output": s(""),
                "preview": b(""),
            }),
            &["input", "ops"],
            Kind::Edit,
        ),
        // ------------------------------------------------------------ look
        tool(
            "view_image",
            "View image",
            "Shows a picture (PNG, JPEG, GIF, WebP, BMP, TIFF, TGA, ICO, HEIC, AVIF…); small ones enlarged crisply, \
             alpha on a checker.",
            json!({
                "input": input(),
                "maxSize": i("Default 768"),
                "background": s("checker, white, black, none or #hex"),
                "grid": b(""),
            }),
            &["input"],
            Kind::Read,
        ),
        tool(
            "image_info",
            "File info",
            "Kind, size, dimensions, alpha, animation, pixel-art grid, which tools open it; video/audio streams.",
            json!({ "input": input() }),
            &["input"],
            Kind::Read,
        ),
        tool("morytools_status", "Status", "Version and which packs and tools are ready.", json!({}), &[], Kind::Read),
        tool(
            "packs",
            "Packs",
            "Engine packs (ffmpeg, realesrgan, onnxruntime, birefnet, mupdf, ytdlp…): list, download, install from \
             a file, remove. Download only when the user agrees.",
            json!({
                "action": e(&["list", "download", "install", "remove"]),
                "id": s(""),
                "file": s("Archive, for install"),
            }),
            &[],
            Kind::Packs,
        ),
        // ------------------------------------------------------------ tools
        tool(
            "crop_stretch",
            "Crop & Stretch",
            "Crops and resizes pictures, GIF/WebP animations and video/audio. Only width or height keeps the aspect.",
            out(json!({
                "input": input(),
                "crop": obj("{x,y,width,height}"),
                "width": i(""),
                "height": i(""),
                "scale": n("e.g. 0.5"),
                "keepAspect": b("Default true"),
                "filter": e(&FILTERS),
                "startMs": i("Animation/video trim"),
                "endMs": i(""),
                "speed": n(""),
                "params": obj("CropStretchParams, e.g. {tracks:{dropAudio:true}}"),
            })),
            &["input"],
            Kind::Write,
        ),
        tool(
            "compress",
            "Compress",
            "Smaller file, same format (PNG, JPEG, WebP, GIF, TIFF, BMP, ICO, video, audio). Error noGain when it \
             would not be smaller.",
            out(json!({
                "input": input(),
                "strength": i("0 gentle - 100 smallest, default 40"),
                "targetMb": n("Video/audio"),
                "params": obj("CompressParams"),
            })),
            &["input"],
            Kind::Write,
        ),
        tool(
            "texture_rip",
            "Texture Ripper",
            "Unwarps quads of a photo into flat rectangles, laid out in one PNG.",
            out(json!({
                "input": input(),
                "quads": { "type": "array", "items": { "type": "array" },
                    "description": "[[[x,y]×4 clockwise from top-left], …]" },
                "width": i("Per piece; default from the quad"),
                "height": i(""),
            })),
            &["input", "quads"],
            Kind::Write,
        ),
        tool(
            "upscale",
            "Upscale",
            "AI upscale with Real-ESRGAN on the GPU. Without input lists the models.",
            out(json!({
                "input": input(),
                "model": s("Default realesrgan-x4plus; anime: realesrgan-x4plus-anime"),
                "scale": n("1-16, default 4"),
                "tta": b("Slower, slightly better"),
            })),
            &[],
            Kind::Write,
        ),
        tool(
            "remove_background",
            "Remove background",
            "Cuts the background away (BiRefNet), full size PNG with alpha.",
            out(json!({
                "input": input(),
                "hardEdges": b(""),
                "cleanEdges": b("Default true"),
            })),
            &["input"],
            Kind::Write,
        ),
        tool(
            "ico_generate",
            "ICO Generator",
            "ICO, CUR (hotspot) or favicon zip from a picture or SVG. An .ico/.cur alone lists its entries.",
            out(json!({
                "input": input(),
                "sizes": list("integer", "Default 16-256"),
                "preset": e(&["windows", "all", "favicon"]),
                "hotspot": obj("{x,y} 0-1, makes a CUR"),
                "png": b("PNG entries"),
                "filter": e(&FILTERS),
            })),
            &["input"],
            Kind::Write,
        ),
        tool(
            "metadata",
            "Metadata",
            "Reads EXIF/XMP/ICC/tags, or strips them into a copy.",
            json!({
                "input": input(),
                "action": e(&["read", "strip"]),
                "mode": e(&["all", "gps", "camera", "keep-copyright"]),
                "output": s(""),
            }),
            &["input"],
            Kind::Write,
        ),
        tool(
            "palette",
            "Color Picker",
            "Main colours with shares; with similarTo, the shades near that colour and how much of the picture \
             they cover. export: .gpl .ase .hex .css .json .png",
            json!({
                "input": input(),
                "colors": i("2-32, default 8"),
                "method": e(&["kmeans", "median-cut"]),
                "ignoreExtremes": b(""),
                "similarTo": s("#rrggbb"),
                "export": s(""),
            }),
            &["input"],
            Kind::Write,
        ),
        tool(
            "sprite_sheet_slice",
            "Sheet: slice",
            "Cuts a sheet into frames (zip of PNG) or a GIF/WebP, by grid or auto-detected sprites.",
            json!({
                "input": input(),
                "cell": list("integer", "[w,h], default [32,32]"),
                "margin": list("integer", "[x,y]"),
                "spacing": list("integer", "[x,y]"),
                "auto": b(""),
                "skipEmpty": b(""),
                "as": e(&["frames", "gif", "webp"]),
                "fps": n(""),
                "output": s(""),
            }),
            &["input"],
            Kind::Write,
        ),
        tool(
            "sprite_sheet_pack",
            "Sheet: pack",
            "Packs pictures, animation or video frames into one sheet PNG with an atlas JSON.",
            out(json!({
                "inputs": list("string", ""),
                "grid": b(""),
                "columns": i(""),
                "trim": b(""),
                "padding": i("Default 2"),
                "extrude": i(""),
                "powerOfTwo": b(""),
                "maxSize": i("Default 4096"),
                "everyNth": i(""),
                "json": e(&["texture-packer", "simple"]),
            })),
            &["inputs"],
            Kind::Write,
        ),
        tool(
            "convert",
            "Converter",
            "Converts pictures (incl. AVIF, DDS, PSD, QOI, SVG embed/trace), animations, video/audio, documents, \
             PDF/XPS pages, e-books, vector. Without format lists the targets and their packs.",
            out(json!({
                "input": input(),
                "format": s("Target extension"),
                "quality": i("JPEG/WebP/AVIF 0-100"),
                "lossless": b("WebP"),
                "trace": b("SVG: shapes, not pixels"),
                "params": obj("ConvertParams"),
            })),
            &["input"],
            Kind::Write,
        ),
        tool(
            "text_style",
            "Text Styler",
            "Unicode text styles (fancy fonts, glitch, symbols…). style \"list\" gives the ids, \"all\" shows each, \
             several ids mix. png renders a picture.",
            json!({
                "style": { "anyOf": [{ "type": "string" }, { "type": "array", "items": { "type": "string" } }] },
                "text": s(""),
                "intensity": i("0-100"),
                "seed": i(""),
                "mix": e(&["blend", "words", "layers"]),
                "png": s(""),
                "color": s(""),
                "background": s("Default transparent"),
                "fontSize": i(""),
            }),
            &[],
            Kind::Write,
        ),
        tool(
            "pdf_info",
            "PDF info",
            "Pages, sizes, rotation, lock; with compareWith the text differences of two PDFs.",
            json!({ "input": input(), "password": s(""), "compareWith": s("") }),
            &["input"],
            Kind::Read,
        ),
        tool(
            "pdf",
            "PDF Editor",
            "operation {op,...}, every field required unless '?'; pages 0-based: \
             assemble{pages:[{kind:\"page\",path,index,rotate}|{kind:\"image\",path}|{kind:\"blank\",width,height}]} \
             · split{input,mode:ranges|every|each,ranges,every} · compress{input,level:low|recommended|extreme} · \
             repair{input} · pdfA{input} · protect{input,userPassword,ownerPassword,allowPrint,allowCopy,allowEdit} \
             · unlock{input,password} · ocr{input,languages:[\"eng\"]} · crop{input,pages,rect:[l,t,r,b] 0-1} · \
             pageNumbers{input,params:{}} · watermark{input,params:{text}} · \
             stamp{input,marks:[{kind:\"text\",page,x,y,size,text}]} · redact{input,areas:[{page,x,y,width,height}]}",
            json!({ "operation": obj(""), "output": s("") }),
            &["operation"],
            Kind::Write,
        ),
        tool(
            "editor_filter",
            "Editor filter",
            "An Editor filter, optionally inside a grey mask. filter {kind,...}: gaussianBlur{radius} \
             motionBlur{angle,distance} pixelate{cell} twirl{angle,radius} spherize{amount,radius} \
             sharpen{amount,radius} addNoise{amount,mono,seed} brightnessContrast{brightness,contrast} \
             hueSaturation{hue,saturation,lightness} invert desaturate posterize{levels} threshold{level} \
             crystallize{cell} mezzotint{amount} pointillize{cell} fragment{distance} wind{strength,angle,frequency} \
             findEdges diffuse{mode} tiles{count,offset,fill,foreground,background} solarize emboss{angle,height,amount}",
            out(json!({
                "input": input(),
                "filter": obj(""),
                "selection": s("Grey PNG, white = affected"),
            })),
            &["input", "filter"],
            Kind::Write,
        ),
        // ------------------------------------------------------------ more of the app
        tool(
            "download",
            "Downloader",
            "Saves a YouTube, TikTok, Instagram or Facebook link the user gave as video or audio. probe: title and \
             sizes; update: refresh yt-dlp. Defaults follow the app's Downloader settings.",
            json!({
                "url": s(""),
                "action": e(&["fetch", "probe", "update"]),
                "mode": e(&["video", "audio"]),
                "height": i("Max height, 0 = best"),
                "audioFormat": e(&["mp3", "m4a"]),
                "bitrate": i("MP3 kbps"),
                "h264": b(""),
                "tags": b("Audio tags and cover"),
                "outputDir": s(""),
            }),
            &[],
            Kind::Net,
        ),
        tool(
            "video",
            "Video frames",
            "frame: PNG at atMs; frames: count evenly spaced stills on one numbered sheet; loops: seamless loop \
             candidates.",
            json!({
                "input": input(),
                "action": e(&["frame", "frames", "loops"]),
                "atMs": i(""),
                "height": i("Frame height"),
                "count": i("Default 12"),
                "outputDir": s("frames: keep the PNGs"),
                "output": s(""),
                "preview": b(""),
            }),
            &["input"],
            Kind::Write,
        ),
        tool(
            "psd",
            "PSD",
            "PSD/PSB or Editor project (.mtproj). info: layer tree; layers: each layer to PNG; merged: the stored \
             composite; build: a new .psd/.psb/.mtproj (output) from pictures.",
            json!({
                "input": input(),
                "action": e(&["info", "layers", "merged", "build"]),
                "layers": list("object", "Bottom first: {file,name?,x?,y?,opacity?,blend?,visible?}"),
                "width": i("Default: fits the layers"),
                "height": i(""),
                "outputDir": s(""),
                "output": s(""),
                "preview": b(""),
            }),
            &["action"],
            Kind::Write,
        ),
        tool(
            "font",
            "Font Maker",
            "Pixel fonts. build: glyphs → TTF (save keeps the .moryfont); render: text → PNG; import: TTF/OTF → \
             .moryfont; install: for this user, only when asked. glyphs {\"A\":[\".#.\",\"#.#\",\"###\"]}, rows top \
             first, non-'.' is ink; or {rows,baseline,left,right}.",
            json!({
                "action": e(&["build", "render", "import", "install"]),
                "glyphs": obj(""),
                "baseline": i("Rows below the baseline, default 0"),
                "name": s(""),
                "grid": i("Cells per em; default fits the glyphs"),
                "spacing": i("Gap in cells, default 1"),
                "input": s(".moryfont, or TTF/OTF to import"),
                "text": s(""),
                "size": i("px per em"),
                "color": s(""),
                "background": s(""),
                "output": s(""),
                "save": s(""),
                "preview": b(""),
            }),
            &[],
            Kind::Write,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tools that only look: nothing is written or changed.
    const READ_ONLY: [&str; 5] =
        ["view_image", "image_info", "morytools_status", "repix_inspect", "pdf_info"];

    #[test]
    fn the_list_stays_small() {
        let n = serde_json::to_string(&json!({ "tools": tools() })).unwrap().len();
        assert!(n < 20_000, "tools/list is {n} bytes");
    }

    #[test]
    fn no_runs_of_spaces() {
        for t in tools() {
            assert!(!t.to_string().contains("  "), "{}", t["name"]);
        }
    }

    #[test]
    fn hints_tell_looking_from_writing() {
        for t in tools() {
            let name = t["name"].as_str().unwrap();
            let a = &t["annotations"];
            assert!(a.get("title").is_none(), "{name}: the title is already top-level");
            let req = &t["inputSchema"]["required"];
            assert!(req.is_null() || !req.as_array().unwrap().is_empty(), "{name}: empty required");
            let ro = a["readOnlyHint"].as_bool().unwrap_or(false);
            assert_eq!(ro, READ_ONLY.contains(&name), "{name}: readOnlyHint");
            if name != "download" && name != "packs" {
                assert_eq!(a["openWorldHint"], json!(false), "{name}: offline");
            }
        }
        let names: Vec<String> = tools().iter().map(|t| t["name"].as_str().unwrap().to_string()).collect();
        for new in ["download", "video", "psd", "font"] {
            assert!(names.iter().any(|n| n == new), "{new} is listed");
        }
        let dl = tools().into_iter().find(|t| t["name"] == "download").unwrap();
        assert!(dl["annotations"].get("openWorldHint").is_none(), "download goes online");
    }
}
