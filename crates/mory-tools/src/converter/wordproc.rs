//! 10f, two old word processors read into HTML, which LibreOffice then turns
//! into DOCX, ODT, PDF… (LibreOffice has no import for either: it opens an
//! Applix file as plain text, markup and all, and a KWord file not at all).
//!
//! * Applix Words (`.aw`): `<T "run" bold italic>` runs, `<P "style">` ends
//!   a paragraph, `^xy` is one byte (two letters a–p as nibbles), long lines
//!   continue after a `\`. Fields keep their value, not their code.
//! * KWord 1.x (`.kwd`): `maindoc.xml` in a zip (1.2+), in a gzipped tar
//!   (1.0–1.1) or bare; the body text frameset's paragraphs with their
//!   bold / italic / underline runs and heading styles.
//!
//! Text, paragraphs, headings and those three emphases survive; tables,
//! pictures, page layout, headers and footers do not (D-040).

use std::io::Read;

use mory_core::{MoryError, MoryResult};

fn bad(what: &str, why: impl std::fmt::Display) -> MoryError {
    MoryError::Image(format!("{what}: {why}"))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[derive(Default, Clone, Copy, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    underline: bool,
}

/// One paragraph being built: HTML of its runs.
#[derive(Default)]
struct Para(String);

impl Para {
    fn run(&mut self, text: &str, s: Style) {
        if text.is_empty() {
            return;
        }
        let body = escape(text).replace('\n', "<br>");
        let (mut open, mut close) = (String::new(), String::new());
        for (on, tag) in [(s.bold, "b"), (s.italic, "i"), (s.underline, "u")] {
            if on {
                open.push_str(&format!("<{tag}>"));
                close.insert_str(0, &format!("</{tag}>"));
            }
        }
        self.0.push_str(&open);
        self.0.push_str(&body);
        self.0.push_str(&close);
    }
}

/// The block tag for a paragraph style name: headings by number, code blocks.
fn block(style: &str) -> &'static str {
    let s = style.to_ascii_lowercase();
    let level = s.chars().rev().find(|c| c.is_ascii_digit()).and_then(|c| c.to_digit(10)).unwrap_or(0);
    if (s.contains("head") || s.contains("_h") || s.starts_with('h')) && (1..=6).contains(&level) {
        ["h1", "h2", "h3", "h4", "h5", "h6"][level as usize - 1]
    } else if s.contains("preformat") || s.contains("code") {
        "pre"
    } else {
        "p"
    }
}

fn page(paras: &[(String, &'static str)]) -> String {
    let mut html = String::from("<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"></head><body>\n");
    for (body, tag) in paras {
        html.push_str(&format!("<{tag}>{body}</{tag}>\n"));
    }
    html.push_str("</body></html>\n");
    html
}

// ---- Applix Words ----------------------------------------------------------------------

/// The text of a quoted tag argument starting at `chars[*i]` (on the quote).
fn quoted(chars: &[char], i: &mut usize) -> String {
    let mut out = String::new();
    *i += 1;
    while *i < chars.len() {
        let c = chars[*i];
        *i += 1;
        match c {
            '"' => break,
            '\\' if *i < chars.len() => {
                let next = chars[*i];
                *i += 1;
                out.push(if next == 'n' { '\n' } else { next });
            }
            '^' if *i + 1 < chars.len()
                && ('a'..='p').contains(&chars[*i])
                && ('a'..='p').contains(&chars[*i + 1]) =>
            {
                let byte = (chars[*i] as u8 - b'a') << 4 | (chars[*i + 1] as u8 - b'a');
                *i += 2;
                // The files are 7-bit with Latin-1 bytes escaped; tabs and
                // no-break spaces read as spaces.
                out.push(match byte {
                    0x09 | 0xa0 => ' ',
                    b => char::from(b),
                });
            }
            c => out.push(c),
        }
    }
    out
}

pub fn applix_to_html(bytes: &[u8]) -> MoryResult<String> {
    // Latin-1: every byte is the character of the same number.
    let raw: String = bytes.iter().map(|b| char::from(*b)).collect();
    if !raw.starts_with("*BEGIN WORDS") {
        return Err(bad("Applix Words", "not an Applix Words file"));
    }
    // A line ending in `\` goes on after the next line's leading space.
    let joined = raw.replace("\r\n", "\n").replace("\\\n ", "").replace("\\\n", "");
    let flow = joined
        .split_once("<start_flow>")
        .map(|(_, rest)| rest.split_once("<end_flow>").map_or(rest, |(f, _)| f))
        .ok_or_else(|| bad("Applix Words", "no text flow"))?;
    let chars: Vec<char> = flow.chars().collect();
    let mut paras = Vec::new();
    let mut para = Para::default();
    // Inside a field: its code (skipped) comes before <FV>, its value after.
    let mut in_code = false;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '<' {
            i += 1;
            continue;
        }
        i += 1;
        let name: String =
            chars[i..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '_').collect();
        i += name.len();
        let mut text = None;
        let mut words = String::new();
        while i < chars.len() && chars[i] != '>' {
            if chars[i] == '"' {
                let q = quoted(&chars, &mut i);
                text.get_or_insert(q);
            } else {
                words.push(chars[i]);
                i += 1;
            }
        }
        i += 1;
        match name.as_str() {
            "S_F" => in_code = true,
            "FV" => in_code = false,
            "T" if !in_code => {
                let has = |w: &str| words.split_whitespace().any(|x| x == w);
                let style = Style { bold: has("bold"), italic: has("italic"), underline: has("underline") };
                para.run(&text.unwrap_or_default(), style);
            }
            "P" => {
                let tag = block(text.as_deref().unwrap_or(""));
                paras.push((std::mem::take(&mut para).0, tag));
            }
            _ => {}
        }
    }
    if !para.0.is_empty() {
        paras.push((para.0, "p"));
    }
    Ok(page(&paras))
}

// ---- KWord -----------------------------------------------------------------------------

/// `maindoc.xml` out of a KWord file, whichever way it was stored.
fn kword_xml(bytes: &[u8]) -> MoryResult<String> {
    let err = |e: &dyn std::fmt::Display| bad("KWord", e);
    let xml = if bytes.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| err(&e))?;
        let mut entry = zip.by_name("maindoc.xml").map_err(|e| err(&e))?;
        let mut out = Vec::new();
        entry.read_to_end(&mut out)?;
        out
    } else if bytes.starts_with(&[0x1f, 0x8b]) {
        let tar = gunzip(bytes).ok_or_else(|| err(&"broken gzip"))?;
        tar_entry(&tar, "maindoc.xml").ok_or_else(|| err(&"no maindoc.xml inside"))?.to_vec()
    } else {
        bytes.to_vec()
    };
    String::from_utf8(xml).map_err(|e| err(&e))
}

/// A gzip member's data (header fields skipped, trailer ignored).
fn gunzip(bytes: &[u8]) -> Option<Vec<u8>> {
    let flags = *bytes.get(3)?;
    let mut at = 10;
    if flags & 4 != 0 {
        let extra = u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]) as usize;
        at += 2 + extra;
    }
    for flag in [8, 16] {
        if flags & flag != 0 {
            at += bytes.get(at..)?.iter().position(|b| *b == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    miniz_oxide::inflate::decompress_to_vec(bytes.get(at..)?).ok()
}

/// A file in a tar archive by name (`./` prefixes ignored).
fn tar_entry<'a>(tar: &'a [u8], wanted: &str) -> Option<&'a [u8]> {
    let mut at = 0;
    while at + 512 <= tar.len() {
        let header = &tar[at..at + 512];
        if header.iter().all(|b| *b == 0) {
            return None;
        }
        let name = String::from_utf8_lossy(&header[..100]);
        let name = name.trim_end_matches('\0');
        let size_field = String::from_utf8_lossy(&header[124..136]);
        let size = usize::from_str_radix(size_field.trim_matches(|c: char| c == '\0' || c == ' '), 8).ok()?;
        let data = at + 512;
        if name.trim_start_matches("./") == wanted {
            return tar.get(data..data + size);
        }
        at = data + size.div_ceil(512) * 512;
    }
    None
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

pub fn kword_to_html(bytes: &[u8]) -> MoryResult<String> {
    let xml = kword_xml(bytes)?;
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(&xml, options).map_err(|e| bad("KWord", e))?;
    if doc.root_element().tag_name().name() != "DOC" {
        return Err(bad("KWord", "not a KWord document"));
    }
    let attr = |n: roxmltree::Node, a: &str| n.attribute(a).unwrap_or("0").to_string();
    let mut paras = Vec::new();
    // Text framesets of the body: not headers, footers or footnotes.
    for frameset in doc.descendants().filter(|n| {
        n.has_tag_name("FRAMESET") && attr(*n, "frameType") == "1" && attr(*n, "frameInfo") == "0"
    }) {
        for p in frameset.children().filter(|n| n.has_tag_name("PARAGRAPH")) {
            let text: Vec<char> = child(p, "TEXT").and_then(|t| t.text()).unwrap_or("").chars().collect();
            // Runs by position; other kinds of FORMAT (pictures, variables,
            // anchors) stand on a placeholder character that is dropped.
            let mut styles = vec![Some(Style::default()); text.len()];
            for f in child(p, "FORMATS")
                .into_iter()
                .flat_map(|f| f.children())
                .filter(|f| f.has_tag_name("FORMAT"))
            {
                let pos: usize = attr(f, "pos").parse().unwrap_or(0);
                let len: usize = f.attribute("len").and_then(|l| l.parse().ok()).unwrap_or(1);
                let span = pos.min(text.len())..(pos + len).min(text.len());
                if attr(f, "id") != "1" && f.attribute("id").is_some() {
                    styles[span].iter_mut().for_each(|s| *s = None);
                    continue;
                }
                let value = |name: &str| child(f, name).and_then(|c| c.attribute("value")).unwrap_or("0");
                let style = Style {
                    bold: value("WEIGHT").parse::<u32>().unwrap_or(50) >= 63,
                    italic: value("ITALIC") == "1",
                    underline: !matches!(value("UNDERLINE"), "0" | ""),
                };
                styles[span].iter_mut().for_each(|s| *s = Some(style));
            }
            let mut para = Para::default();
            let mut run = String::new();
            let mut current = Style::default();
            for (c, s) in text.iter().zip(&styles) {
                let Some(s) = s else { continue };
                if *s != current {
                    para.run(&std::mem::take(&mut run), current);
                    current = *s;
                }
                run.push(*c);
            }
            para.run(&run, current);
            let style = child(p, "LAYOUT").and_then(|l| child(l, "NAME")).and_then(|n| n.attribute("value"));
            paras.push((para.0, block(style.unwrap_or(""))));
        }
    }
    if paras.is_empty() {
        return Err(bad("KWord", "no text in this document"));
    }
    Ok(page(&paras))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn applix_runs_fields_and_escapes() {
        let aw = "*BEGIN WORDS VERSION=430/320 ENCODING=7BIT\n<Applix Words>\n<start_styles>\n<T \"ignored\">\n<end_styles>\n<start_flow>\n\
<T \"Title\">\n<P \"html_h1\">\n<S_F fieldType:17>\n<T \"hyper_target \\\"x\\\"\">\n<FV>\n<T \"Link\" italic >\n<E_F>\n\
<T \" Gr^npe ^ajand a long li\\\n ne & <more>\" bold >\n<P \"Normal\">\n<end_flow>\n<end_document>\n";
        let html = applix_to_html(aw.as_bytes()).unwrap();
        assert!(html.contains("<h1>Title</h1>"), "{html}");
        assert!(
            html.contains("<p><i>Link</i><b> Grße  and a long line &amp; &lt;more&gt;</b></p>"),
            "{html}"
        );
        assert!(!html.contains("ignored") && !html.contains("hyper_target"));
        assert!(applix_to_html(b"hello").is_err());
    }

    const MAINDOC: &str = r#"<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE DOC >
<DOC editor="KWord" mime="application/x-kword" syntaxVersion="2"><FRAMESETS>
<FRAMESET frameType="1" frameInfo="0" name="Text Frameset 1"><FRAME/>
<PARAGRAPH><TEXT>Chapter</TEXT><LAYOUT><NAME value="Head 1"/></LAYOUT></PARAGRAPH>
<PARAGRAPH><TEXT>Plain bold #italic</TEXT><FORMATS>
<FORMAT id="1" pos="6" len="4"><WEIGHT value="75"/></FORMAT><FORMAT id="6" pos="11" len="1"/>
<FORMAT id="1" pos="12" len="6"><ITALIC value="1"/><UNDERLINE value="1"/></FORMAT></FORMATS>
<LAYOUT><NAME value="Standard"/></LAYOUT></PARAGRAPH></FRAMESET>
<FRAMESET frameType="1" frameInfo="1" name="Header"><PARAGRAPH><TEXT>Page header</TEXT></PARAGRAPH></FRAMESET>
</FRAMESETS></DOC>"#;

    fn check(html: &str) {
        assert!(html.contains("<h1>Chapter</h1>"), "{html}");
        assert!(html.contains("<p>Plain <b>bold</b> <i><u>italic</u></i></p>"), "{html}");
        assert!(!html.contains("Page header"));
    }

    #[test]
    fn kword_bare_zip_and_tar_gz() {
        check(&kword_to_html(MAINDOC.as_bytes()).unwrap());

        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("maindoc.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(MAINDOC.as_bytes()).unwrap();
        check(&kword_to_html(&zip.finish().unwrap().into_inner()).unwrap());

        // KWord 1.0: a gzipped tar with a documentinfo.xml before it.
        let mut tar = Vec::new();
        for (name, data) in [("documentinfo.xml", "<info/>"), ("maindoc.xml", MAINDOC)] {
            let mut header = [0u8; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            let size = format!("{:011o}\0", data.len());
            header[124..136].copy_from_slice(size.as_bytes());
            tar.extend_from_slice(&header);
            tar.extend_from_slice(data.as_bytes());
            tar.resize(tar.len().div_ceil(512) * 512, 0);
        }
        tar.extend_from_slice(&[0u8; 1024]);
        let mut gz = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
        gz.extend(miniz_oxide::deflate::compress_to_vec(&tar, 6));
        check(&kword_to_html(&gz).unwrap());

        assert!(kword_to_html(b"<html/>").is_err());
    }
}
