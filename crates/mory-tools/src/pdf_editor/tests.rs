use super::*;

const A4: PageInfo = PageInfo { width: 595.0, height: 842.0, rotation: 0 };

fn line(text: &str) -> TextLine {
    TextLine { text: text.into(), x: 0.0, y: 0.0, width: 10.0, height: 10.0 }
}

#[test]
fn split_groups_by_mode() {
    assert_eq!(split_groups(SplitMode::Each, "", 0, 3).unwrap(), vec![vec![0], vec![1], vec![2]]);
    assert_eq!(split_groups(SplitMode::Every, "", 2, 5).unwrap(), vec![vec![0, 1], vec![2, 3], vec![4]]);
    assert_eq!(
        split_groups(SplitMode::Ranges, "1-2, 4 ; 3-", 0, 5).unwrap(),
        vec![vec![0, 1], vec![3], vec![2, 3, 4]]
    );
    assert!(split_groups(SplitMode::Ranges, "0-2", 0, 5).is_err());
    assert!(split_groups(SplitMode::Ranges, "4-2", 0, 5).is_err());
    assert!(split_groups(SplitMode::Ranges, "1-9", 0, 5).is_err());
    assert!(split_groups(SplitMode::Ranges, "x", 0, 5).is_err());
    assert!(split_groups(SplitMode::Ranges, " ", 0, 5).is_err());
}

#[test]
fn page_range_clamps_to_the_document() {
    assert_eq!(PageRange { from: 2, to: None }.indices(4), vec![1, 2, 3]);
    assert_eq!(PageRange { from: 0, to: Some(9) }.indices(2), vec![0, 1]);
    assert!(PageRange { from: 5, to: None }.indices(3).is_empty());
}

#[test]
fn permissions_keep_reserved_bits() {
    let none = permissions(false, false, false);
    assert_eq!(none & (4 | 8 | 16 | 32), 0);
    assert_eq!(none & 0b1100_0000, 0b1100_0000);
    let all = permissions(true, true, true);
    assert_eq!(all & (4 | 8 | 16 | 32 | 256 | 512 | 1024 | 2048), 4 | 8 | 16 | 32 | 256 | 512 | 1024 | 2048);
    assert!(permissions(true, false, false) & 2048 != 0);
}

#[test]
fn page_numbers_follow_template_range_and_position() {
    let pages = vec![A4; 4];
    let params = NumberParams {
        template: "{n} / {total}".into(),
        start: 1,
        range: PageRange { from: 2, to: None },
        position: Position::BottomRight,
        margin: 20.0,
        ..Default::default()
    };
    let marks = number_marks(&params, &pages);
    assert_eq!(marks.len(), 3);
    match &marks[0] {
        Mark::Text { page, text, x, y, anchor, .. } => {
            assert_eq!((*page, text.as_str(), *anchor), (1, "1 / 3", Anchor::Right));
            assert_eq!((*x, *y), (575.0, 822.0));
        }
        m => panic!("{m:?}"),
    }
    let top = NumberParams { position: Position::Top, size: 10.0, margin: 20.0, ..Default::default() };
    match &number_marks(&top, &pages)[0] {
        Mark::Text { x, y, anchor, .. } => {
            assert_eq!((*x, *anchor), (297.5, Anchor::Center));
            assert!((*y - 27.2).abs() < 0.01);
        }
        m => panic!("{m:?}"),
    }
}

#[test]
fn watermark_text_centre_and_tiles() {
    let pages = vec![A4; 2];
    let centre = WatermarkParams { rotation: 0.0, ..Default::default() };
    let marks = watermark_marks(&centre, &pages).unwrap();
    assert_eq!(marks.len(), 2);
    match &marks[0] {
        Mark::Text { x, y, anchor, rotation, opacity, .. } => {
            assert_eq!((*x, *anchor, *opacity), (297.5, Anchor::Center, 0.3));
            assert!((*y - (421.0 + 60.0 * 0.36)).abs() < 0.01);
            assert_eq!(*rotation, 0.0);
        }
        m => panic!("{m:?}"),
    }
    // 45° counter-clockwise as seen: the mark turns by −45.
    let turned = watermark_marks(&WatermarkParams::default(), &pages[..1]).unwrap();
    assert!(matches!(turned[0], Mark::Text { rotation, .. } if rotation == -45.0));
    let tiled = WatermarkParams { tile: true, ..Default::default() };
    assert!(watermark_marks(&tiled, &pages[..1]).unwrap().len() > 4);
    let empty = WatermarkParams { text: "  ".into(), ..Default::default() };
    assert!(watermark_marks(&empty, &pages).is_err());
}

#[test]
fn diff_finds_changed_lines() {
    let a = vec![vec![line("Title"), line("old  line")], vec![line("same"), line("gone")]];
    let b = vec![vec![line("Title"), line("new line"), line("old line")], vec![line("same")]];
    let (removed, added) = diff_lines(&a, &b);
    assert_eq!(removed.iter().map(|c| (c.page, c.line.text.as_str())).collect::<Vec<_>>(), vec![(1, "gone")]);
    assert_eq!(
        added.iter().map(|c| (c.page, c.line.text.as_str())).collect::<Vec<_>>(),
        vec![(0, "new line")]
    );
    let (r, a2) = diff_lines(&a, &a);
    assert!(r.is_empty() && a2.is_empty());
}

#[test]
fn ops_name_their_input_and_output() {
    let op = PdfOp::Assemble {
        pages: vec![
            PageSource::Blank { width: 10.0, height: 10.0 },
            PageSource::Page { path: "a.pdf".into(), index: 0, rotate: 90 },
        ],
    };
    assert_eq!(op.input(), Some("a.pdf"));
    assert_eq!(op.output_extension(), "pdf");
    let split =
        PdfOp::Split { input: "b.pdf".into(), mode: SplitMode::Each, ranges: String::new(), every: 1 };
    assert_eq!((split.input(), split.output_extension()), (Some("b.pdf"), "zip"));
    // The UI sends ops as tagged JSON.
    let json = r#"{"op":"protect","input":"c.pdf","userPassword":"u","ownerPassword":"","allowPrint":true,"allowCopy":false,"allowEdit":false}"#;
    assert!(matches!(serde_json::from_str::<PdfOp>(json).unwrap(), PdfOp::Protect { allow_print: true, .. }));
    let mark = r#"{"kind":"text","page":0,"x":1,"y":2,"size":12,"text":"Hi"}"#;
    assert!(
        matches!(serde_json::from_str::<Mark>(mark).unwrap(), Mark::Text { opacity, .. } if opacity == 1.0)
    );
}

// ---- with the MuPDF pack (cargo test -p mory-tools -- --ignored pdf_editor) ----

fn tools() -> PdfTools {
    let packs = mory_sidecar::packs::Packs::new(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"))
            .join("morytools")
            .join("packs"),
    );
    let languages = ["eng", "rus"]
        .iter()
        .filter_map(|l| {
            let f = packs.dir(&format!("ocr-{l}")).join("tessdata").join(format!("{l}.traineddata"));
            f.is_file().then(|| (l.to_string(), f))
        })
        .collect();
    PdfTools { mutool: packs.mutool().ok(), ghostscript: packs.ghostscript().ok(), languages }
}

/// `n` A4 pages saying "Page k text" with mutool create.
fn sample(dir: &Path, name: &str, n: u32) -> PathBuf {
    let mutool = tools().mutool.expect("mupdf pack");
    let mut args = vec!["create".to_string(), "-o".into(), path_arg(&dir.join(name))];
    for k in 1..=n {
        let page = dir.join(format!("{name}-{k}.txt"));
        fs::write(
            &page,
            format!(
                "%%MediaBox 0 0 595 842\n%%Font F1 Helvetica\nBT /F1 30 Tf 72 700 Td (Page {k} text) Tj ET\n"
            ),
        )
        .unwrap();
        args.push(path_arg(&page));
    }
    runner::run(&mutool, &args, &JobContext::detached(), |_, _| None).unwrap();
    dir.join(name)
}

fn page_text(path: &Path) -> Vec<String> {
    let t = tools();
    let dir = tempfile::tempdir().unwrap();
    text(t.mutool.as_deref().unwrap(), path, dir.path(), &JobContext::detached())
        .unwrap()
        .into_iter()
        .map(|lines| lines.iter().map(|l| l.text.trim().to_string()).collect::<Vec<_>>().join("|"))
        .collect()
}

fn go(op: PdfOp, dir: &Path, out: &str) -> PdfOutcome {
    let output = dir.join(out);
    run(&op, &output, &tools(), &dir.join(format!("work-{out}")), &JobContext::detached()).unwrap()
}

#[test]
#[ignore]
fn assemble_reorders_rotates_merges_and_adds_blank_pages() {
    let dir = tempfile::tempdir().unwrap();
    let a = sample(dir.path(), "a.pdf", 3);
    let b = sample(dir.path(), "b.pdf", 1);
    let page = |p: &Path, index, rotate| PageSource::Page { path: path_arg(p), index, rotate };
    let op = PdfOp::Assemble {
        pages: vec![
            page(&a, 2, 0),
            page(&a, 0, 90),
            PageSource::Blank { width: 300.0, height: 200.0 },
            page(&b, 0, 270),
        ],
    };
    let out = go(op, dir.path(), "o.pdf");
    assert_eq!(out.pages.len(), 4);
    assert_eq!(out.pages[1], PageInfo { width: 842.0, height: 595.0, rotation: 90 });
    assert_eq!(out.pages[2], PageInfo { width: 300.0, height: 200.0, rotation: 0 });
    assert_eq!(out.pages[3].rotation, 270);
    assert_eq!(page_text(&out.path), vec!["Page 3 text", "Page 1 text", "", "Page 1 text"]);
}

/// A JPEG of `w` × `h` with an EXIF "turn 90° clockwise" tag.
fn turned_jpeg(path: &Path, w: u32, h: u32) {
    let mut jpeg = Vec::new();
    image::RgbImage::from_pixel(w, h, image::Rgb([200, 30, 30]))
        .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
        .unwrap();
    let mut exif = b"Exif  II*                ".to_vec();
    let len = (exif.len() + 2) as u16;
    let mut app1 = vec![0xFF, 0xE1];
    app1.extend(len.to_be_bytes());
    app1.append(&mut exif);
    jpeg.splice(2..2, app1);
    fs::write(path, jpeg).unwrap();
}

#[test]
#[ignore]
fn pictures_become_pages_upright_and_in_their_shape() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("a.png");
    image::RgbImage::from_pixel(400, 300, image::Rgb([10, 120, 10])).save(&png).unwrap();
    let jpg = dir.path().join("b.jpg");
    turned_jpeg(&jpg, 200, 100);
    let webp = dir.path().join("c.webp");
    image::RgbaImage::from_pixel(300, 150, image::Rgba([0, 0, 255, 128])).save(&webp).unwrap();
    assert!(Path::new(&pdf_picture(&png, dir.path(), 0).unwrap()) == png);
    assert!(pdf_picture(&jpg, dir.path(), 1).unwrap().ends_with("picture-1.jpg"));
    assert!(pdf_picture(&webp, dir.path(), 2).unwrap().ends_with("picture-2.png"));
    let image = |p: &Path| PageSource::Image { path: path_arg(p) };
    let out =
        go(PdfOp::Assemble { pages: vec![image(&png), image(&jpg), image(&webp)] }, dir.path(), "o.pdf");
    let size = |p: &PageInfo| (p.width.round(), p.height.round());
    assert_eq!(
        out.pages.iter().map(size).collect::<Vec<_>>(),
        vec![(842.0, 632.0), (421.0, 842.0), (842.0, 421.0)]
    );
}

#[test]
#[ignore]
fn split_into_a_zip_of_parts() {
    let dir = tempfile::tempdir().unwrap();
    let a = sample(dir.path(), "a.pdf", 5);
    let op = PdfOp::Split { input: path_arg(&a), mode: SplitMode::Ranges, ranges: "1-2,5".into(), every: 0 };
    let out = go(op, dir.path(), "o.zip");
    assert_eq!(out.parts, 2);
    let mut zip = zip::ZipArchive::new(fs::File::open(&out.path).unwrap()).unwrap();
    assert_eq!(zip.len(), 2);
    let part = dir.path().join("p2.pdf");
    std::io::copy(&mut zip.by_name("a_002.pdf").unwrap(), &mut fs::File::create(&part).unwrap()).unwrap();
    assert_eq!(page_text(&part), vec!["Page 5 text"]);
}

#[test]
#[ignore]
fn stamp_numbers_watermark_and_unicode_text() {
    let dir = tempfile::tempdir().unwrap();
    let a = sample(dir.path(), "a.pdf", 2);
    let numbered = go(
        PdfOp::PageNumbers {
            input: path_arg(&a),
            params: NumberParams { template: "Стр. {n} из {total}".into(), ..Default::default() },
        },
        dir.path(),
        "n.pdf",
    );
    assert_eq!(page_text(&numbered.path), vec!["Page 1 text|Стр. 1 из 2", "Page 2 text|Стр. 2 из 2"]);
    let marked = go(
        PdfOp::Watermark { input: path_arg(&numbered.path), params: WatermarkParams::default() },
        dir.path(),
        "w.pdf",
    );
    assert!(page_text(&marked.path)[0].contains("CONFIDENTIAL"));
    let pic = dir.path().join("sig.png");
    image::RgbaImage::from_pixel(8, 4, image::Rgba([0, 0, 255, 128])).save(&pic).unwrap();
    let stamped = go(
        PdfOp::Stamp {
            input: path_arg(&a),
            marks: vec![
                Mark::Text {
                    page: 1,
                    x: 100.0,
                    y: 300.0,
                    size: 20.0,
                    text: "Подпись 漢字✓".into(),
                    font: FontFace::Script,
                    anchor: Anchor::Left,
                    color: [0, 0, 128],
                    opacity: 1.0,
                    rotation: 0.0,
                },
                Mark::Image {
                    page: 0,
                    x: 50.0,
                    y: 50.0,
                    width: 80.0,
                    height: 40.0,
                    path: path_arg(&pic),
                    opacity: 0.5,
                    rotation: 30.0,
                },
                Mark::Ink {
                    page: 0,
                    strokes: vec![vec![[10.0, 10.0], [50.0, 60.0], [90.0, 20.0]]],
                    color: [0, 0, 0],
                    line_width: 2.0,
                    opacity: 1.0,
                },
                Mark::Ellipse {
                    page: 0,
                    x: 200.0,
                    y: 200.0,
                    width: 100.0,
                    height: 50.0,
                    stroke: Some([255, 0, 0]),
                    fill: None,
                    line_width: 2.0,
                    opacity: 1.0,
                    rotation: 0.0,
                },
            ],
        },
        dir.path(),
        "s.pdf",
    );
    assert_eq!(page_text(&stamped.path)[1], "Page 2 text|Подпись 漢字✓");
}

#[test]
#[ignore]
fn redact_removes_the_text_under_the_area() {
    let dir = tempfile::tempdir().unwrap();
    let a = sample(dir.path(), "a.pdf", 1);
    // "Page 1 text" sits around y = 142 (842 − 700) from x = 72.
    let out = go(
        PdfOp::Redact {
            input: path_arg(&a),
            areas: vec![Area { page: 0, x: 140.0, y: 110.0, width: 200.0, height: 45.0 }],
        },
        dir.path(),
        "r.pdf",
    );
    let t = &page_text(&out.path)[0];
    assert!(t.starts_with("Pag") && !t.contains("text"), "{t}");
}

#[test]
#[ignore]
fn crop_rotated_page_keeps_the_visual_box() {
    let dir = tempfile::tempdir().unwrap();
    let a = sample(dir.path(), "a.pdf", 1);
    let turned = go(
        PdfOp::Assemble { pages: vec![PageSource::Page { path: path_arg(&a), index: 0, rotate: 90 }] },
        dir.path(),
        "t.pdf",
    );
    let out = go(
        PdfOp::Crop { input: path_arg(&turned.path), pages: vec![], rect: [0.0, 0.0, 0.5, 0.25] },
        dir.path(),
        "c.pdf",
    );
    let p = out.pages[0];
    assert!((p.width - 421.0).abs() < 1.0 && (p.height - 148.75).abs() < 1.0, "{p:?}");
}

#[test]
#[ignore]
fn protect_unlock_compress_repair_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let a = sample(dir.path(), "a.pdf", 2);
    let locked = go(
        PdfOp::Protect {
            input: path_arg(&a),
            user_password: "секрет".into(),
            owner_password: String::new(),
            allow_print: true,
            allow_copy: false,
            allow_edit: false,
        },
        dir.path(),
        "l.pdf",
    );
    let mutool = tools().mutool.unwrap();
    assert!(info(&mutool, &locked.path, None, &dir.path().join("i")).unwrap().needs_password);
    assert_eq!(info(&mutool, &locked.path, Some("секрет"), &dir.path().join("i")).unwrap().pages.len(), 2);
    let wrong = run(
        &PdfOp::Unlock { input: path_arg(&locked.path), password: "nope".into() },
        &dir.path().join("x.pdf"),
        &tools(),
        &dir.path().join("wx"),
        &JobContext::detached(),
    );
    assert!(matches!(wrong, Err(MoryError::WrongPassword)), "{wrong:?}");
    let open =
        go(PdfOp::Unlock { input: path_arg(&locked.path), password: "секрет".into() }, dir.path(), "u.pdf");
    assert_eq!(page_text(&open.path)[1], "Page 2 text");
    let repaired = go(PdfOp::Repair { input: path_arg(&open.path) }, dir.path(), "rp.pdf");
    assert_eq!(repaired.pages.len(), 2);
    // What the editor offers: Unlock for an encrypted file, Repair for a broken one, OCR without text.
    let look = |p: &Path, password: Option<&str>| info(&mutool, p, password, &dir.path().join("i")).unwrap();
    let opened = look(&locked.path, Some("секрет"));
    assert!(opened.encrypted && opened.has_text && !opened.repaired);
    let plain = look(&open.path, None);
    assert!(!plain.encrypted && plain.has_text && !plain.repaired);
    let bytes = fs::read(&open.path).unwrap();
    let cut = bytes.len() - 200;
    let broken = dir.path().join("broken.pdf");
    fs::write(&broken, &bytes[..cut]).unwrap();
    assert!(look(&broken, None).repaired);
    let fixed = go(PdfOp::Repair { input: path_arg(&broken) }, dir.path(), "fixed.pdf");
    assert!(!look(&fixed.path, None).repaired);
    let blank = go(
        PdfOp::Assemble { pages: vec![PageSource::Blank { width: 100.0, height: 100.0 }] },
        dir.path(),
        "blank.pdf",
    );
    assert!(!look(&blank.path, None).has_text);
}

#[test]
#[ignore]
fn compress_shrinks_pictures_or_says_no_gain() {
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("big.png");
    image::RgbImage::from_fn(1600, 1200, |x, y| {
        image::Rgb([(x * 7 % 256) as u8, (y * 13 % 256) as u8, ((x ^ y) % 256) as u8])
    })
    .save(&png)
    .unwrap();
    let pdf = dir.path().join("img.pdf");
    let mutool = tools().mutool.unwrap();
    runner::run(
        &mutool,
        &["convert".into(), "-o".into(), path_arg(&pdf), path_arg(&png)],
        &JobContext::detached(),
        |_, _| None,
    )
    .unwrap();
    let out =
        go(PdfOp::Compress { input: path_arg(&pdf), level: CompressLevel::Recommended }, dir.path(), "c.pdf");
    assert!(out.bytes < fs::metadata(&pdf).unwrap().len());
    let again = run(
        &PdfOp::Compress { input: path_arg(&out.path), level: CompressLevel::Low },
        &dir.path().join("c2.pdf"),
        &tools(),
        &dir.path().join("w2"),
        &JobContext::detached(),
    );
    assert!(matches!(again, Err(MoryError::NoGain)) || again.is_ok());
}

#[test]
#[ignore]
fn pdf_a_and_ocr_with_the_packs() {
    let dir = tempfile::tempdir().unwrap();
    let a = sample(dir.path(), "a.pdf", 1);
    let pa = go(PdfOp::PdfA { input: path_arg(&a) }, dir.path(), "pa.pdf");
    // The output intent, seen in a decompressed copy.
    let plain = dir.path().join("plain.pdf");
    let mutool = tools().mutool.unwrap();
    runner::run(
        &mutool,
        &["clean".into(), "-d".into(), path_arg(&pa.path), path_arg(&plain)],
        &JobContext::detached(),
        |_, _| None,
    )
    .unwrap();
    let raw = String::from_utf8_lossy(&fs::read(&plain).unwrap()).into_owned();
    assert!(raw.contains("GTS_PDFA1") && raw.contains("pdfaid:part"), "no PDF/A marks");
    // A scan: the page as a picture, then OCR'd back into text.
    let png = dir.path().join("scan.png");
    runner::run(
        &mutool,
        &["draw".into(), "-r".into(), "150".into(), "-o".into(), path_arg(&png), path_arg(&a)],
        &JobContext::detached(),
        |_, _| None,
    )
    .unwrap();
    let scan = dir.path().join("scan.pdf");
    runner::run(
        &mutool,
        &["convert".into(), "-o".into(), path_arg(&scan), path_arg(&png)],
        &JobContext::detached(),
        |_, _| None,
    )
    .unwrap();
    assert_eq!(page_text(&scan), vec![""]);
    let out = go(PdfOp::Ocr { input: path_arg(&scan), languages: vec!["eng".into()] }, dir.path(), "ocr.pdf");
    assert!(page_text(&out.path)[0].contains("Page 1 text"), "{:?}", page_text(&out.path));
}

#[test]
#[ignore]
fn compare_reports_lines_on_both_sides() {
    let dir = tempfile::tempdir().unwrap();
    let a = sample(dir.path(), "a.pdf", 2);
    let b = sample(dir.path(), "b.pdf", 3);
    let mutool = tools().mutool.unwrap();
    let c = compare(&mutool, &a, &b, &dir.path().join("w"), &JobContext::detached()).unwrap();
    assert!(c.removed.is_empty());
    assert_eq!(c.added.len(), 1);
    assert_eq!((c.added[0].page, c.added[0].line.text.trim()), (2, "Page 3 text"));
    assert!(c.added[0].line.y > 100.0 && c.added[0].line.y < 160.0);
    assert_eq!((c.pages_a.len(), c.pages_b.len()), (2, 3));
}

#[test]
#[ignore]
fn render_thumbnails() {
    let dir = tempfile::tempdir().unwrap();
    let a = sample(dir.path(), "a.pdf", 3);
    let mutool = tools().mutool.unwrap();
    let all = render(&mutool, &a, &dir.path().join("r"), 36, None, &JobContext::detached()).unwrap();
    assert_eq!(all.len(), 3);
    let (w, h) = image::image_dimensions(&all[0]).unwrap();
    assert_eq!((w, h), (298, 421));
    let one = render(&mutool, &a, &dir.path().join("r1"), 72, Some(1), &JobContext::detached()).unwrap();
    assert_eq!(one.len(), 1);
}
