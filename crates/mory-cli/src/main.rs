//! `morytools-cli` — every tool without the UI.
//!
//! ```text
//! morytools-cli tools
//! morytools-cli crop <input> [--rect x,y,w,h] [--half|--quarter|--scale 1.5|--size 800x600]
//!                    [--filter lanczos|bicubic|bilinear|nearest]
//!                    [--start ms] [--end ms] [--speed 2] [--cpu] [-o <output>]
//!                    [--no-video] [--no-audio] [--audio-start ms] [--audio-end ms]
//!                    [--audio-speed N] [--record] [--fit pad|shortest|stretch]
//!                    (video and audio go through the FFmpeg pack)
//! morytools-cli rip <input> --quad x1,y1,x2,y2,x3,y3,x4,y4 [--quad …] [--size WxH] [-o <output.png>]
//! morytools-cli ico <input> [--sizes 16,32,48,256|--windows|--favicon|--all] [--cur x,y] [--png]
//!                   [--filter lanczos|nearest] [-o <output.ico|.cur|.zip>]
//!                   (an .ico / .cur input without -o lists its images)
//! morytools-cli meta <input> [--json] | meta <input> --strip [all|gps|camera|copyright] [-o <output>]
//!                    (video and audio go through the FFmpeg pack)
//! morytools-cli palette <input> [--colors 2-32] [--median] [--no-extremes] [-o <out.png|gpl|ase|hex|css|json>]
//! morytools-cli sheet slice <input> [--cell WxH|--auto] [--margin X,Y] [--spacing X,Y] [--skip-empty]
//!                          [--gif|--webp] [--fps N] [-o <out.zip|gif|webp>]
//! morytools-cli sheet pack <inputs...> [--grid [--columns N]] [--trim] [--padding N] [--extrude N] [--pot]
//!                         [--max N] [--every N] [--simple-json] [-o <out.png>]   (+ out.json next to it)
//! morytools-cli convert <input> <format> [--quality N] [--lossless] [--speed 1-10] [--dds bc1|bc3|bc7|rgba]
//!                       [--no-mips] [--svg-scale N] [--video-quality 0-100] [--audio-kbps N] [--fps N]
//!                       [--width N] [--every N] [--start ms] [--end ms] [--reencode] [--once] [--cpu] [-o <output>]
//!                       [--dpi N] [--trace] (a picture into SVG paths, not embedded)
//!                       (pictures, GIF / WebP / zip of frames; video and audio through the FFmpeg pack;
//!                       documents through LibreOffice, PDF / XPS pages through MuPDF, e-books through Calibre, vector through Inkscape and Ghostscript)
//! morytools-cli text <style|a,b,c|all|list> <text…> [--intensity 0-100] [--seed N] [--latin|--no-latin]
//!                    [--mode blend|words|layers]   (several styles: mixed)
//!                    [--png <out.png> [--size N] [--width N] [--height N] [--color RRGGBB] [--bg RRGGBB]] (a picture, transparent without --bg)
//!                    (text from the arguments, or from stdin when there is none)
//! morytools-cli ascii <picture> [--columns N|--px N] [--chars " .:#@"] [--match shape|braille|text|brightness] [--text T]
//!                     [--font F] [--bold] [--size N] [--brightness N] [--contrast N] [--edges 0-100] [--cutout 0-100]
//!                     [--invert] [--dither] [--colors]
//!                     [--color RRGGBB] [--bg RRGGBB] [-o out.txt|html|png]   (printed without -o)
//! morytools-cli upscale <input> [--model realesrgan-x4plus] [--scale 1.5..8] [--tta] [-o <output>]
//! morytools-cli nobg <input> [--hard] [--cpu] [--no-clean] [-o <output.png>]
//! morytools-cli pack list | download <id> | install <zip> | remove <id>
//! morytools-cli compress <input> [--strength 0-100] [--size-mb N] [--cpu] [--preset fast|balanced|slow]
//!                        [--max-kbps N] [--fps N] [--audio auto|copy|encode|remove] [--audio-kbps N]
//!                        [--rate HZ] [--channels 1|2] [-o <output>]
//! morytools-cli pdf info <in> [--password P] | merge <pdf or picture…> | split <in> (--ranges 1-3,5|--every N|--each)
//!                   | pages <in> --keep 3,1-2 [--rotate 90] | rotate <in> 90|180|270 [--pages 1,3]
//!                   | compress <in> [--level low|recommended|extreme] | repair <in> | pdfa <in>
//!                   | protect <in> [--user P] [--owner P] [--no-print] [--no-copy] [--no-edit]
//!                   | unlock <in> --password P | ocr <in> --lang eng+rus
//!                   | numbers <in> [--format "{n} / {total}"] [--position bottom] [--size N] [--start N] [--from N]
//!                   | watermark <in> (--text T|--image F) [--opacity 0.3] [--angle 45] [--size N] [--tile]
//!                   | crop <in> --rect l,t,r,b (shares of the page) [--pages 1,3]
//!                   | redact <in> --area page,x,y,w,h […] | compare <a> <b>     [-o <output>]
//!                   (through the MuPDF pack; PDF/A through Ghostscript, OCR with the ocr-<lang> packs)
//! morytools-cli menu-preview [image|animated|video|audio|vector|pdf|document|ebook|<ext>] [--all] [--lang xx]
//! ```
//!
//! Without `-o`, the output goes next to the input as `<name>_cropped.<ext>`.
//! Argument parsing is hand-rolled on purpose: a handful of flags does not
//! justify a dependency, and the real UI is the app.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use mory_core::naming::{render_template, NameParts, DEFAULT_TEMPLATE};
use mory_core::{JobContext, MediaKind, MoryError, ToolId};
use mory_tools::compress;
use mory_tools::crop_stretch::{self, CropRect, CropStretchParams, OutputSize, ResampleFilter};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("tools") => {
            for t in mory_tools::registry() {
                println!(
                    "{:<18} {:<8} phase {}",
                    t.id.as_str(),
                    format!("{:?}", t.status).to_lowercase(),
                    t.phase
                );
            }
            Ok(())
        }
        Some("crop") => cmd_crop(&args[1..]),
        Some("editor-filter") => cmd_editor_filter(&args[1..]),
        Some("compress") => cmd_compress(&args[1..]),
        Some("rip") => cmd_rip(&args[1..]),
        Some("upscale") => cmd_upscale(&args[1..]),
        Some("ico") => cmd_ico(&args[1..]),
        Some("meta") => cmd_meta(&args[1..]),
        Some("palette") => cmd_palette(&args[1..]),
        Some("sheet") => cmd_sheet(&args[1..]),
        Some("convert") => cmd_convert(&args[1..]),
        Some("pdf") => cmd_pdf(&args[1..]),
        Some("text") => cmd_text(&args[1..]),
        Some("ascii") => cmd_ascii(&args[1..]),
        Some("nobg") => cmd_nobg(&args[1..]),
        Some("pack") => cmd_pack(&args[1..]),
        Some("probe") => cmd_probe(&args[1..]),
        Some("menu-preview") => cmd_menu_preview(&args[1..]),
        _ => {
            eprintln!("usage: morytools-cli tools | crop <input> [--rect x,y,w,h] [--half|--quarter|--scale N|--size WxH] [--filter lanczos|bicubic|bilinear|nearest] [--start ms] [--end ms] [--speed N] [--cpu] [--no-video|--no-audio] [--audio-start|--audio-end|--audio-speed N] [--record] [--fit F] [-o out] | compress <input> [--strength N] [--size-mb N] [--cpu] [--preset fast|balanced|slow] [--max-kbps N] [--fps N] [--audio auto|copy|encode|remove] [--audio-kbps N] [--rate HZ] [--channels 1|2] [-o out] | rip <input> --quad x1,y1,…,y4 [--quad …] [--size WxH] [-o out.png] | ico <input> [--sizes 16,32,…|--windows|--favicon|--all] [--cur x,y] [--png] [--filter lanczos|nearest] [-o out] | meta <input> [--json] [--strip all|gps|camera|copyright] [-o out] | palette <input> [--colors N] [--median] [--no-extremes] [-o out.gpl] | sheet slice <input> [--cell WxH|--auto] [--margin X,Y] [--spacing X,Y] [--skip-empty] [--gif|--webp] [--fps N] [-o out] | sheet pack <inputs...> [--grid] [--columns N] [--trim] [--padding N] [--extrude N] [--pot] [--max N] [--every N] [--simple-json] [-o out.png] | convert <input> <format> [--quality N] [--lossless] [--speed N] [--dds bc1|bc3|bc7|rgba] [--no-mips] [--svg-scale N] [-o out] | text <style|a,b,c|all|list> <text…> [--intensity N] [--seed N] [--latin|--no-latin] [--mode blend|words|layers] [--png out.png [--size N] [--width N] [--height N] [--color RRGGBB] [--bg RRGGBB]] | ascii <picture> [--columns N|--px N] [--chars S] [--match shape|braille|text|brightness] [--text T] [--font F] [--bold] [--size N] [--brightness N] [--contrast N] [--edges N] [--cutout N] [--invert] [--dither] [--colors] [--color RRGGBB] [--bg RRGGBB] [-o out.txt|html|png] | upscale <input> [--model M] [--scale N] [--tta] [-o out] | nobg <input> [--hard] [--cpu] [--no-clean] [-o out.png] | pack list|download <id>|install <zip>|remove <id> | probe <video|audio> | pdf <op> <input> … | menu-preview <kind|ext> [--all] [--lang xx]");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error [{}]: {e}", e.code());
            ExitCode::FAILURE
        }
    }
}

fn flag_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn cmd_editor_filter(args: &[String]) -> Result<(), MoryError> {
    let input = args.first().ok_or_else(|| MoryError::InvalidParams("missing input PNG".into()))?;
    let output = args.get(1).ok_or_else(|| MoryError::InvalidParams("missing output PNG".into()))?;
    let json = flag_value(args, "--filter")
        .ok_or_else(|| MoryError::InvalidParams("missing --filter JSON".into()))?;
    let filter = serde_json::from_str(json)
        .map_err(|e| MoryError::InvalidParams(format!("invalid filter JSON: {e}")))?;
    mory_tools::editor::filters::apply(
        Path::new(input),
        flag_value(args, "--selection").map(Path::new),
        Path::new(output),
        &filter,
        &JobContext::detached(),
    )
}

fn parse_u32(args: &[String], name: &str) -> Result<Option<u32>, MoryError> {
    flag_value(args, name)
        .map(|v| v.parse::<u32>().map_err(|_| MoryError::InvalidParams(format!("{name} expects a number"))))
        .transpose()
}

fn default_output(input: &Path, tool: ToolId) -> PathBuf {
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let ext = input.extension().and_then(|s| s.to_str()).unwrap_or("png");
    let name = render_template(
        DEFAULT_TEMPLATE,
        &NameParts { stem, tool_suffix: tool.file_suffix(), ..Default::default() },
    );
    input.with_file_name(format!("{name}.{ext}"))
}

fn cmd_crop(args: &[String]) -> Result<(), MoryError> {
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let crop = flag_value(args, "--rect")
        .map(|v| {
            let parts: Vec<u32> = v
                .split(',')
                .map(|n| n.trim().parse::<u32>())
                .collect::<Result<_, _>>()
                .map_err(|_| MoryError::InvalidParams("--rect expects x,y,w,h".into()))?;
            match parts[..] {
                [x, y, width, height] => Ok(CropRect { x, y, width, height }),
                _ => Err(MoryError::InvalidParams("--rect expects x,y,w,h".into())),
            }
        })
        .transpose()?;
    let speed = flag_value(args, "--speed")
        .map(|v| v.parse::<f64>().map_err(|_| MoryError::InvalidParams("--speed expects a number".into())))
        .transpose()?
        .unwrap_or(1.0);
    let video = mory_tools::needs_ffmpeg(&mory_core::media::extension(&input));
    let (crop_w, crop_h) = match crop {
        Some(rect) => (rect.width, rect.height),
        None if video => {
            let info = mory_tools::av::probe(&packs().ffprobe()?, &input, &JobContext::detached())?;
            info.video.map_or((0, 0), |v| (v.width, v.height))
        }
        None => crop_stretch::probe_animation(&input)?
            .map(|info| (info.width, info.height))
            .map_or_else(|| mory_tools::imageio::dimensions(&input), Ok)?,
    };
    let output_size = output_size(args, crop_w, crop_h)?;
    let filter = match flag_value(args, "--filter") {
        Some(name) => ResampleFilter::parse(name)
            .ok_or_else(|| MoryError::InvalidParams(format!("unknown filter '{name}'")))?,
        None => ResampleFilter::default(),
    };
    let params = CropStretchParams {
        crop,
        output: output_size,
        filter,
        start_ms: parse_u32(args, "--start")?.map(u64::from),
        end_ms: parse_u32(args, "--end")?.map(u64::from),
        speed,
        tracks: track_params(args)?,
    };
    let output = flag_value(args, "-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_output(&input, ToolId::CropStretch));
    let out = if video {
        let packs = packs();
        let ctx = JobContext::new(Default::default(), |p| {
            eprint!(
                "
{:5.1}%",
                p * 100.0
            )
        });
        let out = mory_tools::av::crop_stretch::run(
            &packs.ffmpeg()?,
            &packs.ffprobe()?,
            &input,
            &output,
            &params,
            args.iter().any(|a| a == "--cpu"),
            &ctx,
        )?;
        eprintln!();
        out
    } else {
        crop_stretch::run(&input, &output, &params, &JobContext::detached())?
    };
    println!(
        "{} -> {} ({}x{}, {} bytes)",
        input.display(),
        output.display(),
        out.width,
        out.height,
        out.bytes
    );
    if let Some(info) = if video { None } else { crop_stretch::probe_animation(&output)? } {
        println!("{} frames, {} ms", info.frame_count, info.duration_ms);
    }
    Ok(())
}

/// Video and audio: `--no-video`, `--no-audio`, `--audio-start/--audio-end/--audio-speed`,
/// `--record`, `--fit pad|shortest|stretch`.
fn track_params(args: &[String]) -> Result<mory_tools::crop_stretch::TrackParams, MoryError> {
    use mory_tools::crop_stretch::{LengthFit, TimeEdit, TrackParams};
    let flag = |name: &str| args.iter().any(|a| a == name);
    let audio_speed = flag_value(args, "--audio-speed")
        .map(|v| {
            v.parse::<f64>().map_err(|_| MoryError::InvalidParams("--audio-speed expects a number".into()))
        })
        .transpose()?;
    let audio_start = parse_u32(args, "--audio-start")?.map(u64::from);
    let audio_end = parse_u32(args, "--audio-end")?.map(u64::from);
    let audio = (audio_speed.is_some() || audio_start.is_some() || audio_end.is_some()).then(|| TimeEdit {
        start_ms: audio_start,
        end_ms: audio_end,
        speed: audio_speed.unwrap_or(1.0),
        pieces: Vec::new(),
    });
    let fit = match flag_value(args, "--fit") {
        None | Some("pad") => LengthFit::Pad,
        Some("shortest") => LengthFit::Shortest,
        Some("stretch") => LengthFit::Stretch,
        Some(other) => return Err(MoryError::InvalidParams(format!("unknown --fit '{other}'"))),
    };
    Ok(TrackParams {
        drop_video: flag("--no-video"),
        drop_audio: flag("--no-audio"),
        audio,
        record: flag("--record"),
        fit,
        pieces: Vec::new(),
    })
}

/// `%LOCALAPPDATA%\morytools\packs`, the same folder the app uses.
fn packs() -> mory_sidecar::packs::Packs {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    mory_sidecar::packs::Packs::new(base.join("morytools").join("packs"))
}

fn cmd_pack(args: &[String]) -> Result<(), MoryError> {
    use mory_sidecar::install;
    let packs = packs();
    let ctx = JobContext::new(Default::default(), |p| eprint!("\r{:5.1}%", p * 100.0));
    match (args.first().map(String::as_str), args.get(1)) {
        (Some("list"), _) | (None, _) => {
            for s in install::SOURCES {
                match install::read_manifest(&packs, s.id) {
                    Some(m) => println!(
                        "{:<12} installed {} ({} files, {} bytes)",
                        s.id,
                        m.version,
                        m.files.len(),
                        m.size
                    ),
                    None => println!("{:<12} not installed (download {} bytes)", s.id, s.size),
                }
            }
        }
        (Some("download"), Some(id)) => {
            let source =
                install::source(id).ok_or_else(|| MoryError::InvalidParams(format!("unknown pack {id}")))?;
            std::fs::create_dir_all(packs.root())?;
            let ext = source.url.rsplit('.').next().unwrap_or("zip");
            let zip = packs.root().join(format!(".download-{id}.{ext}"));
            let result = install::download(source, &zip, &ctx, 0.8)
                .and_then(|()| install::install_zip(&packs, &zip, &ctx, 0.8));
            let _ = std::fs::remove_file(&zip);
            let m = result?;
            eprintln!();
            println!("installed {} {}", m.id, m.version);
        }
        (Some("install"), Some(zip)) => {
            let m = install::install_zip(&packs, Path::new(zip), &ctx, 0.0)?;
            eprintln!();
            println!("installed {} {} ({} files)", m.id, m.version, m.files.len());
        }
        (Some("remove"), Some(id)) => install::remove(&packs, id)?,
        _ => {
            return Err(MoryError::InvalidParams(
                "pack list | download <id> | install <zip> | remove <id>".into(),
            ))
        }
    }
    Ok(())
}

fn cmd_nobg(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::remove_bg::{self, RemoveBgParams};
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let packs = packs();
    let id = mory_sidecar::packs::BIREFNET;
    let file = packs.dir(id).join("models").join(format!("{id}.onnx"));
    let model = remove_bg::Model {
        runtime: packs.onnxruntime()?,
        file,
        brush: packs.dir(mory_sidecar::packs::SAM2).join("models"),
        gpu: !args.iter().any(|a| a == "--cpu"),
    };
    let params = RemoveBgParams {
        decontaminate: !args.iter().any(|a| a == "--no-clean"),
        hard_edges: args.iter().any(|a| a == "--hard"),
        strokes: Vec::new(),
    };
    let output = flag_value(args, "-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_output(&input, ToolId::RemoveBackground).with_extension("png"));
    let ctx = JobContext::new(Default::default(), |p| eprint!("\r{:5.1}%", p * 100.0));
    let started = std::time::Instant::now();
    let out = remove_bg::run(&model, &input, &output, &params, &ctx)?;
    eprintln!();
    println!(
        "{} -> {} ({}x{}, {} bytes, {} ms)",
        input.display(),
        output.display(),
        out.width,
        out.height,
        out.bytes,
        started.elapsed().as_millis()
    );
    Ok(())
}

fn cmd_probe(args: &[String]) -> Result<(), MoryError> {
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let info = mory_tools::av::probe(&packs().ffprobe()?, &input, &JobContext::detached())?;
    println!("{}", serde_json::to_string_pretty(&info).map_err(|e| MoryError::Other(e.to_string()))?);
    Ok(())
}

fn cmd_upscale(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::upscale::{self, UpscaleParams};
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let packs = packs();
    let exe = packs.realesrgan()?;
    let models = upscale::list_models(&[(packs.dir(mory_sidecar::packs::REALESRGAN).join("models"), true)]);
    let scale = match flag_value(args, "--scale") {
        Some(s) => s.parse::<f64>().map_err(|_| MoryError::InvalidParams(format!("bad --scale {s}")))?,
        None => 4.0,
    };
    let params = UpscaleParams {
        model: flag_value(args, "--model").unwrap_or("realesrgan-x4plus").to_string(),
        scale,
        tta: args.iter().any(|a| a == "--tta"),
    };
    let output =
        flag_value(args, "-o").map(PathBuf::from).unwrap_or_else(|| default_output(&input, ToolId::Upscale));
    let ctx = JobContext::new(Default::default(), |p| eprint!("\r{:5.1}%", p * 100.0));
    let started = std::time::Instant::now();
    let out = upscale::run(
        &exe,
        &models,
        &input,
        &output,
        &std::env::temp_dir().join("morytools-cli"),
        &params,
        &ctx,
    )?;
    eprintln!();
    println!(
        "{} -> {} ({}x{}, {} bytes, {} ms)",
        input.display(),
        output.display(),
        out.width,
        out.height,
        out.bytes,
        started.elapsed().as_millis()
    );
    Ok(())
}

fn cmd_ico(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::ico_generator::{self, Hotspot, IcoOutput, IcoParams, IcoStorage, SizeParams};
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let ext = mory_core::media::extension(&input);
    if matches!(ext.as_str(), "ico" | "cur") && flag_value(args, "-o").is_none() {
        for e in ico_generator::entries(&input)? {
            let i = e.info;
            let hotspot = i.hotspot.map(|(x, y)| format!(" hotspot {x},{y}")).unwrap_or_default();
            let storage = if i.png { "png" } else { "bmp" };
            // A cursor keeps its hotspot where an icon keeps the bit depth.
            let depth =
                if i.hotspot.is_none() { format!(" {}-bit", i.bits_per_pixel) } else { String::new() };
            println!("{}x{}{depth} {storage}{hotspot}", i.width, i.height);
        }
        return Ok(());
    }
    let filter = match flag_value(args, "--filter") {
        None => ResampleFilter::Lanczos,
        Some(f) => ResampleFilter::parse(f).ok_or_else(|| {
            MoryError::InvalidParams("--filter expects lanczos|bicubic|bilinear|nearest".into())
        })?,
    };
    let list: Vec<u32> = if let Some(v) = flag_value(args, "--sizes") {
        v.split(',')
            .map(|s| s.trim().parse::<u32>())
            .collect::<Result<_, _>>()
            .map_err(|_| MoryError::InvalidParams("--sizes expects 16,32,48".into()))?
    } else if args.iter().any(|a| a == "--all") {
        ico_generator::SIZES.to_vec()
    } else {
        ico_generator::WINDOWS_SIZES.to_vec()
    };
    let hotspot = flag_value(args, "--cur")
        .map(|v| {
            v.split_once(',')
                .and_then(|(x, y)| Some(Hotspot { x: x.trim().parse().ok()?, y: y.trim().parse().ok()? }))
                .ok_or_else(|| MoryError::InvalidParams("--cur expects x,y as fractions 0-1".into()))
        })
        .transpose()?;
    let output = if args.iter().any(|a| a == "--favicon") {
        IcoOutput::Favicon
    } else if hotspot.is_some() {
        IcoOutput::Cur
    } else {
        IcoOutput::Ico
    };
    let params = IcoParams {
        output,
        sizes: list.into_iter().map(|size| SizeParams { size, filter, source: None }).collect(),
        storage: if args.iter().any(|a| a == "--png") { IcoStorage::Png } else { IcoStorage::Auto },
        hotspot,
    };
    let out_path = flag_value(args, "-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_output(&input, ToolId::IcoGenerator).with_extension(output.extension()));
    let out = ico_generator::run(&input, &out_path, &params, &JobContext::detached())?;
    println!("{} -> {} ({} bytes)", input.display(), out_path.display(), out.bytes);
    Ok(())
}

fn pair(args: &[String], name: &str, seps: &[char]) -> Result<Option<(u32, u32)>, MoryError> {
    flag_value(args, name)
        .map(|v| {
            v.split_once(seps)
                .and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)))
                .ok_or_else(|| MoryError::InvalidParams(format!("{name} expects two numbers")))
        })
        .transpose()
}

fn cmd_text(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::text_styler::{self, Latin, MixMode, TextImageParams, TextParams};
    let style = args.first().map(String::as_str).unwrap_or("list");
    if style == "list" {
        for p in text_styler::PRESETS {
            println!("{:<18} {}", p.id, p.group);
        }
        return Ok(());
    }
    let mut p = TextParams::default();
    if let Some(k) = parse_u32(args, "--intensity")? {
        p.intensity = k.min(100) as u8;
    }
    if let Some(seed) = parse_u32(args, "--seed")? {
        p.seed = seed;
    }
    if args.iter().any(|a| a == "--latin") {
        p.latin = Latin::Always;
    } else if args.iter().any(|a| a == "--no-latin") {
        p.latin = Latin::Never;
    }
    // Words that are not options or their values.
    let mut words = Vec::new();
    let mut skip = false;
    for a in &args[1..] {
        if skip {
            skip = false;
        } else if matches!(
            a.as_str(),
            "--intensity"
                | "--seed"
                | "--png"
                | "--size"
                | "--color"
                | "--bg"
                | "--width"
                | "--height"
                | "--mode"
        ) {
            skip = true;
        } else if !a.starts_with("--") {
            words.push(a.as_str());
        }
    }
    let text = if words.is_empty() {
        let mut input = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
        input.trim_end_matches(['\r', '\n']).to_string()
    } else {
        words.join(" ")
    };
    // Several styles (a,b,c): mixed.
    let mode = match flag_value(args, "--mode") {
        None | Some("blend") | Some("letters") => MixMode::Blend,
        Some("words") => MixMode::Words,
        Some("layers") => MixMode::Layers,
        Some(m) => return Err(MoryError::InvalidParams(format!("unknown mix mode {m}"))),
    };
    let mixed: Vec<String> = style.split(',').map(String::from).collect();
    let styled = |text: &str| -> Result<String, MoryError> {
        if mixed.len() > 1 {
            text_styler::mix(text, &mixed, mode, &p)
        } else {
            text_styler::style(style, text, &p)
        }
    };
    if let Some(out) = flag_value(args, "--png") {
        let mut image = TextImageParams { background: rgb_flag(args, "--bg")?, ..Default::default() };
        if let Some(c) = rgb_flag(args, "--color")? {
            image.color = c;
        }
        if let Some(size) = parse_u32(args, "--size")? {
            image.font_size = size;
        }
        image.width = parse_u32(args, "--width")?;
        image.height = parse_u32(args, "--height")?;
        let (w, h) = text_styler::render(&styled(&text)?, &image, Path::new(out))?;
        println!("{out} ({w}x{h})");
        return Ok(());
    }
    if style == "all" {
        for styled in text_styler::style_all(&text, &p)? {
            println!("{:<18} {}", styled.id, styled.text);
        }
    } else {
        println!("{}", styled(&text)?);
    }
    Ok(())
}

fn cmd_ascii(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::ascii_art::{self, AsciiColor, AsciiMatch, AsciiParams};
    let input =
        PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing picture".into()))?);
    let has = |name: &str| args.iter().any(|a| a == name);
    let mut p = AsciiParams {
        matching: match flag_value(args, "--match") {
            Some("brightness") => AsciiMatch::Brightness,
            None | Some("shape") => AsciiMatch::Shape,
            Some("braille") => AsciiMatch::Braille,
            Some("text") => AsciiMatch::Text,
            Some(m) => return Err(MoryError::InvalidParams(format!("unknown match {m}"))),
        },
        bold: has("--bold"),
        invert: has("--invert"),
        dither: has("--dither"),
        background: rgb_flag(args, "--bg")?,
        ..Default::default()
    };
    if has("--colors") {
        p.color_by = AsciiColor::Picture;
    }
    if let Some(c) = rgb_flag(args, "--color")? {
        p.color = c;
    }
    if let Some(chars) = flag_value(args, "--chars") {
        p.chars = chars.into();
    }
    if let Some(font) = flag_value(args, "--font") {
        p.font = font.into();
    }
    if let Some(text) = flag_value(args, "--text") {
        p.text = text.into();
    }
    for (name, value) in [
        ("--columns", &mut p.columns),
        ("--size", &mut p.font_size),
        ("--px", &mut p.size),
        ("--edges", &mut p.edges),
        ("--cutout", &mut p.cutout),
    ] {
        if let Some(n) = parse_u32(args, name)? {
            *value = n;
        }
    }
    for (name, value) in [("--brightness", &mut p.brightness), ("--contrast", &mut p.contrast)] {
        if let Some(v) = flag_value(args, name) {
            *value =
                v.parse().map_err(|_| MoryError::InvalidParams(format!("{name} expects -100 to 100")))?;
        }
    }
    if let Some(out) = flag_value(args, "-o") {
        let a = ascii_art::run(&input, Path::new(out), &p, &JobContext::detached())?;
        println!("{out} ({} x {} characters)", a.columns, a.rows);
    } else {
        println!("{}", ascii_art::convert(&input, &p, &JobContext::detached())?.text);
    }
    Ok(())
}

fn rgb_flag(args: &[String], name: &str) -> Result<Option<[u8; 3]>, MoryError> {
    flag_value(args, name)
        .map(|v| {
            let n = u32::from_str_radix(v.trim_start_matches('#'), 16)
                .map_err(|_| MoryError::InvalidParams(format!("{name} expects RRGGBB")))?;
            Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8])
        })
        .transpose()
}

fn cmd_convert(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::converter::{self, ConvertParams, DdsFormat};
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let target = args.get(1).filter(|a| !a.starts_with('-')).ok_or_else(|| {
        let all: Vec<&str> = converter::formats().into_iter().map(|(f, _)| f).collect();
        MoryError::InvalidParams(format!("missing format: {}", all.join("|")))
    })?;
    let mut p = ConvertParams::default();
    if let Some(q) = parse_u32(args, "--quality")? {
        let q = q.min(100) as u8;
        (p.jpeg_quality, p.webp_quality, p.avif_quality) = (q, q, q);
    }
    p.webp_lossless = args.iter().any(|a| a == "--lossless");
    if let Some(s) = parse_u32(args, "--speed")? {
        p.avif_speed = s.min(10) as u8;
    }
    if let Some(f) = flag_value(args, "--dds") {
        p.dds_format = match f {
            "bc1" => DdsFormat::Bc1,
            "bc3" => DdsFormat::Bc3,
            "bc7" => DdsFormat::Bc7,
            "rgba" => DdsFormat::Rgba,
            _ => return Err(MoryError::InvalidParams("--dds bc1|bc3|bc7|rgba".into())),
        };
    }
    p.dds_mipmaps = !args.iter().any(|a| a == "--no-mips");
    if let Some(s) = flag_value(args, "--svg-scale") {
        p.svg_scale =
            s.parse().map_err(|_| MoryError::InvalidParams("--svg-scale expects a number".into()))?;
    }
    let output = flag_value(args, "-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_output(&input, ToolId::Converter).with_extension(target));
    if let Some(v) = parse_u32(args, "--video-quality")? {
        p.video_quality = v.min(100) as u8;
    }
    if let Some(k) = parse_u32(args, "--audio-kbps")? {
        p.audio_kbps = k;
    }
    if let Some(f) = flag_value(args, "--fps") {
        p.anim_fps = f.parse().map_err(|_| MoryError::InvalidParams("--fps expects a number".into()))?;
        p.frames_fps = p.anim_fps;
    }
    if let Some(w) = parse_u32(args, "--width")? {
        p.anim_width = w;
    }
    if let Some(n) = parse_u32(args, "--every")? {
        p.every_nth = n;
    }
    p.start_ms = parse_u32(args, "--start")?.map(u64::from);
    p.end_ms = parse_u32(args, "--end")?.map(u64::from);
    p.remux = !args.iter().any(|a| a == "--reencode");
    p.loop_forever = !args.iter().any(|a| a == "--once");
    p.cpu_only = args.iter().any(|a| a == "--cpu");
    if let Some(d) = parse_u32(args, "--dpi")? {
        p.pdf_dpi = d;
    }
    if args.iter().any(|a| a == "--trace") {
        p.svg_mode = converter::SvgMode::Trace;
    }
    let tools = {
        let packs = packs();
        converter::Tools {
            media: packs
                .ffmpeg()
                .ok()
                .zip(packs.ffprobe().ok())
                .map(|(ffmpeg, ffprobe)| converter::Media { ffmpeg, ffprobe }),
            soffice: packs.soffice().ok(),
            mutool: packs.mutool().ok(),
            ebook_convert: packs.ebook_convert().ok(),
            inkscape: packs.inkscape().ok(),
            ghostscript: packs.ghostscript().ok(),
            uniconvertor: packs.uniconvertor().ok(),
            pandoc: packs.pandoc().ok(),
        }
    };
    let work = std::env::temp_dir().join("morytools").join(format!("convert-cli-{}", std::process::id()));
    let out = converter::run(&input, &output, &p, &tools, &work, &JobContext::detached())?;
    println!(
        "{} -> {} ({}x{}, {} bytes)",
        input.display(),
        out.path.display(),
        out.width,
        out.height,
        out.bytes
    );
    Ok(())
}

fn cmd_sheet(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::sprite_sheet::{
        self, JsonFormat, PackLayout, PackParams, SliceMethod, SliceOutput, SliceParams,
    };
    let has = |f: &str| args.iter().any(|a| a == f);
    let ctx = JobContext::detached();
    match args.first().map(String::as_str) {
        Some("slice") => {
            let input =
                PathBuf::from(args.get(1).ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
            let (cell_w, cell_h) = pair(args, "--cell", &['x', 'X'])?.unwrap_or((32, 32));
            let (margin_x, margin_y) = pair(args, "--margin", &[','])?.unwrap_or((0, 0));
            let (spacing_x, spacing_y) = pair(args, "--spacing", &[','])?.unwrap_or((0, 0));
            let output = if has("--gif") {
                SliceOutput::Gif
            } else if has("--webp") {
                SliceOutput::Webp
            } else {
                SliceOutput::Frames
            };
            let params = SliceParams {
                method: if has("--auto") { SliceMethod::Auto } else { SliceMethod::Grid },
                cell_w,
                cell_h,
                margin_x,
                margin_y,
                spacing_x,
                spacing_y,
                skip_empty: has("--skip-empty"),
                output,
                fps: flag_value(args, "--fps").and_then(|v| v.parse().ok()).unwrap_or(12.0),
            };
            let out = flag_value(args, "-o")
                .map(PathBuf::from)
                .unwrap_or_else(|| input.with_extension(output.extension()));
            let r = sprite_sheet::slice(&input, &out, &params, &ctx)?;
            println!("{} -> {} ({} frames, {} bytes)", input.display(), out.display(), r.frames, r.bytes);
            Ok(())
        }
        Some("pack") => {
            let mut inputs = Vec::new();
            let mut i = 1;
            while let Some(a) = args.get(i) {
                if a.starts_with('-') {
                    // Flags with a value skip it.
                    let valued = matches!(
                        a.as_str(),
                        "--columns" | "--padding" | "--extrude" | "--max" | "--every" | "-o"
                    );
                    i += if valued { 2 } else { 1 };
                    continue;
                }
                inputs.push(PathBuf::from(a));
                i += 1;
            }
            let params = PackParams {
                layout: if has("--grid") { PackLayout::Grid } else { PackLayout::Maxrects },
                columns: parse_u32(args, "--columns")?,
                trim: has("--trim"),
                padding: parse_u32(args, "--padding")?.unwrap_or(2),
                extrude: parse_u32(args, "--extrude")?.unwrap_or(0),
                power_of_two: has("--pot"),
                max_size: parse_u32(args, "--max")?.unwrap_or(4096),
                every_nth: parse_u32(args, "--every")?.unwrap_or(1),
            };
            let first = inputs.first().ok_or_else(|| MoryError::InvalidParams("missing inputs".into()))?;
            let out = flag_value(args, "-o").map(PathBuf::from).unwrap_or_else(|| {
                let stem = first.file_stem().and_then(|s| s.to_str()).unwrap_or("sheet");
                first.with_file_name(format!("{stem}_sheet.png"))
            });
            let video = inputs.iter().any(|p| mory_tools::needs_ffmpeg(&mory_core::media::extension(p)));
            let ffmpeg = if video { Some(packs().ffmpeg()?) } else { None };
            let work =
                std::env::temp_dir().join("morytools").join(format!("sprite-cli-{}", std::process::id()));
            let atlas = sprite_sheet::pack(&inputs, &out, &params, ffmpeg.as_deref(), &work, &ctx)?;
            let format = if has("--simple-json") { JsonFormat::Simple } else { JsonFormat::TexturePacker };
            let json = sprite_sheet::write_atlas(&out, &atlas, format)?;
            println!(
                "{} frames -> {} ({}x{}) + {}",
                atlas.frames.len(),
                out.display(),
                atlas.width,
                atlas.height,
                json.display()
            );
            Ok(())
        }
        _ => Err(MoryError::InvalidParams("sheet slice <input> ... | sheet pack <inputs...> ...".into())),
    }
}

fn cmd_palette(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::color_picker::{self, PaletteMethod, PaletteParams};
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let params = PaletteParams {
        count: parse_u32(args, "--colors")?.unwrap_or(8),
        method: if args.iter().any(|a| a == "--median") {
            PaletteMethod::MedianCut
        } else {
            PaletteMethod::Kmeans
        },
        ignore_extremes: args.iter().any(|a| a == "--no-extremes"),
    };
    let colors = color_picker::palette(&input, &params, &JobContext::detached())?;
    for c in &colors {
        println!("#{}  {:5.1}%", color_picker::hex(c.rgb), c.share * 100.0);
    }
    if let Some(out) = flag_value(args, "-o") {
        let name = input.file_stem().and_then(|s| s.to_str()).unwrap_or("palette");
        let bytes = color_picker::export(&colors, name, Path::new(out))?;
        println!("-> {out} ({bytes} bytes)");
    }
    Ok(())
}

fn cmd_meta(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::metadata::{self, StripMode, StripParams};
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let image = metadata::is_image(&input);
    if args.iter().any(|a| a == "--strip") {
        let mode = match flag_value(args, "--strip").filter(|v| !v.starts_with('-')) {
            None | Some("all") => StripMode::All,
            Some("gps") => StripMode::Gps,
            Some("camera") => StripMode::Camera,
            Some("copyright") => StripMode::KeepCopyright,
            Some(other) => {
                return Err(MoryError::InvalidParams(format!("--strip {other}: all|gps|camera|copyright")))
            }
        };
        let output = flag_value(args, "-o")
            .map(PathBuf::from)
            .unwrap_or_else(|| default_output(&input, ToolId::Metadata));
        let ctx = JobContext::detached();
        let out = if image {
            metadata::strip_image(&input, &output, &StripParams { mode }, &ctx)?
        } else {
            if mode != StripMode::All {
                return Err(MoryError::InvalidParams("video and audio: only --strip all".into()));
            }
            metadata::av::strip(&packs().ffmpeg()?, &input, &output, &ctx)?
        };
        println!("{} -> {} ({} bytes)", input.display(), output.display(), out.bytes);
        return Ok(());
    }
    let report = if image {
        metadata::read_image(&input)?
    } else {
        metadata::av::read(&packs().ffprobe()?, &input, &JobContext::detached())?
    };
    if args.iter().any(|a| a == "--json") {
        println!("{}", serde_json::to_string_pretty(&report).map_err(|e| MoryError::Other(e.to_string()))?);
        return Ok(());
    }
    for group in &report.groups {
        println!("[{}]", group.id);
        for f in &group.fields {
            let mark = if f.private { " (private)" } else { "" };
            let value: String = f.value.chars().take(200).collect();
            println!("  {}: {value}{mark}", f.name);
        }
    }
    if let Some(p) = report.position {
        println!("position: {:.6}, {:.6}", p.lat, p.lon);
    }
    Ok(())
}

fn cmd_rip(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::texture_ripper::{self, Point, Region, RipParams};
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let size = flag_value(args, "--size")
        .map(|v| {
            v.split_once(['x', 'X'])
                .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
                .ok_or_else(|| MoryError::InvalidParams("--size expects WxH".into()))
        })
        .transpose()?;
    let mut regions = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        if arg != "--quad" {
            continue;
        }
        let bad = || MoryError::InvalidParams("--quad expects x1,y1,x2,y2,x3,y3,x4,y4".into());
        let n: Vec<f64> = args
            .get(i + 1)
            .ok_or_else(bad)?
            .split(',')
            .map(|s| s.trim().parse::<f64>())
            .collect::<Result<_, _>>()
            .map_err(|_| bad())?;
        let [x1, y1, x2, y2, x3, y3, x4, y4] = n[..] else { return Err(bad()) };
        let p = |x, y| Point { x, y };
        regions.push(Region {
            corners: [p(x1, y1), p(x2, y2), p(x3, y3), p(x4, y4)],
            width: size.map(|s| s.0),
            height: size.map(|s| s.1),
            rotate: 0,
            flip: false,
        });
    }
    let output = flag_value(args, "-o")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_output(&input, ToolId::TextureRipper).with_extension("png"));
    let out = texture_ripper::run(&input, &output, &RipParams { regions }, &JobContext::detached())?;
    println!(
        "{} -> {} ({}x{}, {} bytes)",
        input.display(),
        output.display(),
        out.width,
        out.height,
        out.bytes
    );
    Ok(())
}

fn cmd_compress(args: &[String]) -> Result<(), MoryError> {
    let input = PathBuf::from(args.first().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?);
    let strength = parse_u32(args, "--strength")?.unwrap_or(u32::from(compress::DEFAULT_STRENGTH));
    let strength =
        u8::try_from(strength).map_err(|_| MoryError::InvalidParams("--strength is 0-100".into()))?;
    let output =
        flag_value(args, "-o").map(PathBuf::from).unwrap_or_else(|| default_output(&input, ToolId::Compress));
    let mut params = compress::CompressParams::with_strength(strength);
    if let Some(mb) = flag_value(args, "--size-mb") {
        params.av.target_mb =
            Some(mb.parse().map_err(|_| MoryError::InvalidParams(format!("bad --size-mb {mb}")))?);
    }
    params.av.cpu_only = args.iter().any(|a| a == "--cpu");
    // Advanced video / audio.
    use mory_tools::av::compress::{AudioMode, EncoderPreset};
    params.av.preset = match flag_value(args, "--preset") {
        None | Some("balanced") => EncoderPreset::Balanced,
        Some("fast") => EncoderPreset::Fast,
        Some("slow") => EncoderPreset::Slow,
        Some(other) => return Err(MoryError::InvalidParams(format!("unknown --preset '{other}'"))),
    };
    params.av.audio = match flag_value(args, "--audio") {
        None | Some("auto") => AudioMode::Auto,
        Some("copy") => AudioMode::Copy,
        Some("encode") => AudioMode::Encode,
        Some("remove") => AudioMode::Remove,
        Some(other) => return Err(MoryError::InvalidParams(format!("unknown --audio '{other}'"))),
    };
    params.av.max_kbps = parse_u32(args, "--max-kbps")?;
    params.av.audio_kbps = parse_u32(args, "--audio-kbps")?;
    params.av.sample_rate = parse_u32(args, "--rate")?;
    params.av.channels = parse_u32(args, "--channels")?.map(|c| c.min(2) as u8);
    params.av.fps = flag_value(args, "--fps")
        .map(|v| v.parse::<f64>().map_err(|_| MoryError::InvalidParams("--fps expects a number".into())))
        .transpose()?;
    let started = std::time::Instant::now();
    let ctx = JobContext::new(Default::default(), |p| eprint!("\r{:5.1}%", p * 100.0));
    let out = match MediaKind::from_extension(&mory_core::media::extension(&input)) {
        MediaKind::Video | MediaKind::Audio => {
            let packs = packs();
            mory_tools::av::compress::run(
                &packs.ffmpeg()?,
                &packs.ffprobe()?,
                &input,
                &output,
                strength,
                &params.av,
                &ctx,
            )?
        }
        _ => compress::run(&input, &output, &params, &ctx)?,
    };
    eprintln!();
    println!(
        "{} -> {} ({}x{}, {} -> {} bytes, {:+.1}%, {} ms)",
        input.display(),
        output.display(),
        out.width,
        out.height,
        out.original_bytes,
        out.bytes,
        (out.bytes as f64 / out.original_bytes as f64 - 1.0) * 100.0,
        started.elapsed().as_millis()
    );
    Ok(())
}

/// `--half`, `--quarter`, `--scale N` or `--size WxH`, applied to the crop.
fn output_size(args: &[String], width: u32, height: u32) -> Result<Option<OutputSize>, MoryError> {
    if args.iter().any(|a| a == "--half") {
        return Ok(Some(crop_stretch::fraction(width, height, 2)));
    }
    if args.iter().any(|a| a == "--quarter") {
        return Ok(Some(crop_stretch::fraction(width, height, 4)));
    }
    if let Some(v) = flag_value(args, "--scale") {
        let scale = v
            .parse::<f64>()
            .ok()
            .filter(|s| s.is_finite() && *s > 0.0)
            .ok_or_else(|| MoryError::InvalidParams("--scale expects a positive number".into()))?;
        let side = |n: u32| ((f64::from(n) * scale).round() as u32).max(1);
        return Ok(Some(OutputSize { width: side(width), height: side(height) }));
    }
    if let Some(v) = flag_value(args, "--size") {
        let parsed = v.split_once(['x', 'X']).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
        let (width, height) =
            parsed.ok_or_else(|| MoryError::InvalidParams("--size expects WxH, e.g. 800x600".into()))?;
        return Ok(Some(OutputSize { width, height }));
    }
    Ok(None)
}

/// 1-based "3,1-2" into 0-based page indices, in that order.
fn page_list(text: &str, count: usize) -> Result<Vec<u32>, MoryError> {
    use mory_tools::pdf_editor::{split_groups, SplitMode};
    Ok(split_groups(SplitMode::Ranges, text, 0, count)?.into_iter().flatten().collect())
}

/// A camelCase enum value from the command line ("bottomRight", "extreme").
fn enum_arg<T: serde::de::DeserializeOwned>(value: &str, name: &str) -> Result<T, MoryError> {
    serde_json::from_value(serde_json::Value::String(value.to_string()))
        .map_err(|_| MoryError::InvalidParams(format!("{name}: unknown value {value}")))
}

fn cmd_pdf(args: &[String]) -> Result<(), MoryError> {
    use mory_tools::pdf_editor::{self as pdf, CompressLevel, PageSource, PdfOp, PdfTools, SplitMode};
    let op = args.first().map(String::as_str).unwrap_or("");
    let rest = args.get(1..).unwrap_or(&[]);
    let inputs: Vec<String> = rest.iter().take_while(|a| !a.starts_with('-')).cloned().collect();
    let input = inputs.first().cloned().ok_or_else(|| MoryError::InvalidParams("missing input".into()))?;
    let packs = packs();
    let tools = PdfTools {
        mutool: packs.mutool().ok(),
        ghostscript: packs.ghostscript().ok(),
        languages: packs.ocr_languages(),
    };
    let mutool = tools.mutool.clone().ok_or_else(|| MoryError::PackMissing("mupdf".into()))?;
    let work = std::env::temp_dir().join("morytools").join(format!("pdf-cli-{}", std::process::id()));
    let ctx = JobContext::detached();
    let count = || -> Result<usize, MoryError> {
        Ok(pdf::info(&mutool, Path::new(&input), None, &work)?.pages.len())
    };
    let page = |index, rotate| PageSource::Page { path: input.clone(), index, rotate };
    let number = |name: &str, default: f32| -> Result<f32, MoryError> {
        flag_value(rest, name)
            .map(|v| v.parse().map_err(|_| MoryError::InvalidParams(format!("{name} expects a number"))))
            .transpose()
            .map(|v| v.unwrap_or(default))
    };
    let op = match op {
        "info" => {
            let info = pdf::info(&mutool, Path::new(&input), flag_value(rest, "--password"), &work)?;
            if info.needs_password {
                println!("{input}: locked (needs a password)");
            }
            for (i, p) in info.pages.iter().enumerate() {
                println!("page {}: {} x {} pt, rotated {}", i + 1, p.width, p.height, p.rotation);
            }
            return Ok(());
        }
        "compare" => {
            let b = inputs.get(1).ok_or_else(|| MoryError::InvalidParams("compare <a> <b>".into()))?;
            let c = pdf::compare(&mutool, Path::new(&input), Path::new(b), &work, &ctx)?;
            for ch in &c.removed {
                println!("- p{}: {}", ch.page + 1, ch.line.text.trim());
            }
            for ch in &c.added {
                println!("+ p{}: {}", ch.page + 1, ch.line.text.trim());
            }
            println!("{} removed, {} added", c.removed.len(), c.added.len());
            return Ok(());
        }
        "merge" => {
            let mut pages = Vec::new();
            for file in &inputs {
                if MediaKind::from_path(Path::new(file)).is_raster() {
                    pages.push(PageSource::Image { path: file.clone() });
                    continue;
                }
                let n = pdf::info(&mutool, Path::new(file), None, &work)?.pages.len() as u32;
                pages.extend((0..n).map(|index| PageSource::Page { path: file.clone(), index, rotate: 0 }));
            }
            PdfOp::Assemble { pages }
        }
        "pages" => {
            let keep =
                flag_value(rest, "--keep").ok_or_else(|| MoryError::InvalidParams("--keep 3,1-2".into()))?;
            let rotate = parse_u32(rest, "--rotate")?.unwrap_or(0) as i32;
            PdfOp::Assemble {
                pages: page_list(keep, count()?)?.into_iter().map(|i| page(i, rotate)).collect(),
            }
        }
        "rotate" => {
            let angle: i32 = inputs.get(1).and_then(|a| a.parse().ok()).unwrap_or(90);
            let n = count()?;
            let chosen = flag_value(rest, "--pages").map(|p| page_list(p, n)).transpose()?;
            let pages = (0..n as u32)
                .map(|i| page(i, if chosen.as_ref().is_none_or(|c| c.contains(&i)) { angle } else { 0 }))
                .collect();
            PdfOp::Assemble { pages }
        }
        "split" => {
            let (mode, every) = if rest.iter().any(|a| a == "--each") {
                (SplitMode::Each, 1)
            } else if let Some(n) = parse_u32(rest, "--every")? {
                (SplitMode::Every, n)
            } else {
                (SplitMode::Ranges, 0)
            };
            PdfOp::Split {
                input: input.clone(),
                mode,
                ranges: flag_value(rest, "--ranges").unwrap_or("").into(),
                every,
            }
        }
        "compress" => PdfOp::Compress {
            input: input.clone(),
            level: flag_value(rest, "--level")
                .map(|l| enum_arg(l, "--level"))
                .transpose()?
                .unwrap_or(CompressLevel::Recommended),
        },
        "repair" => PdfOp::Repair { input: input.clone() },
        "pdfa" => PdfOp::PdfA { input: input.clone() },
        "protect" => PdfOp::Protect {
            input: input.clone(),
            user_password: flag_value(rest, "--user").unwrap_or("").into(),
            owner_password: flag_value(rest, "--owner").unwrap_or("").into(),
            allow_print: !rest.iter().any(|a| a == "--no-print"),
            allow_copy: !rest.iter().any(|a| a == "--no-copy"),
            allow_edit: !rest.iter().any(|a| a == "--no-edit"),
        },
        "unlock" => PdfOp::Unlock {
            input: input.clone(),
            password: flag_value(rest, "--password").unwrap_or("").into(),
        },
        "ocr" => PdfOp::Ocr {
            input: input.clone(),
            languages: flag_value(rest, "--lang").unwrap_or("eng").split('+').map(str::to_string).collect(),
        },
        "numbers" => {
            let mut p = pdf::NumberParams::default();
            if let Some(f) = flag_value(rest, "--format") {
                p.template = f.into();
            }
            if let Some(pos) = flag_value(rest, "--position") {
                p.position = enum_arg(pos, "--position")?;
            }
            p.size = number("--size", p.size)?;
            p.start = parse_u32(rest, "--start")?.unwrap_or(1);
            p.range.from = parse_u32(rest, "--from")?.unwrap_or(1);
            PdfOp::PageNumbers { input: input.clone(), params: p }
        }
        "watermark" => {
            let mut p = pdf::WatermarkParams::default();
            if let Some(t) = flag_value(rest, "--text") {
                p.text = t.into();
            }
            p.image = flag_value(rest, "--image").map(str::to_string);
            p.opacity = number("--opacity", p.opacity)?;
            p.rotation = number("--angle", p.rotation)?;
            p.size = number("--size", p.size)?;
            p.tile = rest.iter().any(|a| a == "--tile");
            PdfOp::Watermark { input: input.clone(), params: p }
        }
        "crop" => {
            let rect: Vec<f32> = flag_value(rest, "--rect")
                .unwrap_or("")
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            let rect: [f32; 4] =
                rect.try_into().map_err(|_| MoryError::InvalidParams("--rect l,t,r,b".into()))?;
            let pages =
                flag_value(rest, "--pages").map(|p| page_list(p, count()?)).transpose()?.unwrap_or_default();
            PdfOp::Crop { input: input.clone(), pages, rect }
        }
        "redact" => {
            let mut areas = Vec::new();
            for (i, a) in rest.iter().enumerate() {
                if a != "--area" {
                    continue;
                }
                let v: Vec<f32> = rest
                    .get(i + 1)
                    .map_or("", |s| s.as_str())
                    .split(',')
                    .filter_map(|v| v.trim().parse().ok())
                    .collect();
                let [page, x, y, width, height] = v[..] else {
                    return Err(MoryError::InvalidParams("--area page,x,y,w,h".into()));
                };
                areas.push(pdf::Area { page: (page as u32).saturating_sub(1), x, y, width, height });
            }
            PdfOp::Redact { input: input.clone(), areas }
        }
        other => return Err(MoryError::InvalidParams(format!("unknown pdf op {other:?}"))),
    };
    let output = flag_value(rest, "-o").map(PathBuf::from).unwrap_or_else(|| {
        default_output(Path::new(&input), ToolId::PdfEditor).with_extension(op.output_extension())
    });
    let out = pdf::run(&op, &output, &tools, &work, &ctx);
    let _ = std::fs::remove_dir_all(&work);
    let out = out?;
    let what =
        if out.parts > 0 { format!("{} files", out.parts) } else { format!("{} pages", out.pages.len()) };
    println!("{input} -> {} ({what}, {} bytes)", out.path.display(), out.bytes);
    Ok(())
}

/// Prints the Explorer submenu that would be registered for a file kind, or
/// for one extension (`menu-preview djvu`): then "Convert to" lists only the
/// pairs the converter's engines make for it. `--all` pretends every tool is
/// implemented and every pack installed, to preview the final menu.
/// `--lang ru` writes the labels in that UI language (English by default).
fn cmd_menu_preview(args: &[String]) -> Result<(), MoryError> {
    let arg = args.first().filter(|a| !a.starts_with("--")).map(String::as_str).unwrap_or("image");
    let by_name = mory_shell::MENU_KINDS.into_iter().find(|k| format!("{k:?}").eq_ignore_ascii_case(arg));
    let (kind, exts): (MediaKind, Vec<&str>) = match by_name {
        Some(kind) => (kind, kind.extensions().to_vec()),
        None => match MediaKind::from_extension(arg) {
            MediaKind::Unknown => (MediaKind::Image, MediaKind::Image.extensions().to_vec()),
            kind => (kind, vec![arg.trim_start_matches('.')]),
        },
    };
    let all = args.iter().any(|a| a == "--all");
    // For a kind, the first extension a tool opens decides; the real menu is
    // written per extension (`--register-shell`).
    let ready = |tool: ToolId| all || exts.iter().any(|ext| mory_tools::opens(tool, ext));
    let packs = packs();
    // What the kind's first extension converts into (the real menu is per extension).
    let groups = mory_tools::converter::formats();
    let targets: Vec<mory_shell::ConvertTarget> = exts
        .first()
        .map(|ext| mory_tools::converter::targets(ext))
        .unwrap_or_default()
        .iter()
        .filter(|t| all || t.packs.iter().all(|p| packs.is_installed(p)))
        .map(|t| {
            let group = groups.iter().find(|(f, _)| *f == t.format).map_or("other", |(_, g)| *g);
            mory_shell::ConvertTarget::new(t.format, group)
        })
        .collect();
    let enabled = mory_core::settings::Settings::default().shell.tools;
    let lang = args.iter().position(|a| a == "--lang").and_then(|i| args.get(i + 1));
    let texts = mory_core::i18n::Texts::new(lang.map_or("en", String::as_str));
    let items = mory_shell::build_menu(kind, &enabled, &ready, &targets, &texts);
    println!("morytools ▸ ({kind:?})");
    print!("{}", mory_shell::registry::describe(&items, r"C:\Program Files\morytools\morytools.exe"));
    Ok(())
}
