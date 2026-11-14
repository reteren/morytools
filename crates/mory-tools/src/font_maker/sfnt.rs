//! A minimal TrueType writer: the ten tables Windows, browsers and design apps
//! need for a static font with quadratic outlines. No hinting, no kerning yet.

use super::{family_name, postscript_name, Outline, Point, Project, UNITS_PER_EM};

#[derive(Default)]
struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn i16(&mut self, v: i16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn i64(&mut self, v: i64) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn pad4(&mut self) {
        while !self.0.len().is_multiple_of(4) {
            self.0.push(0);
        }
    }
}

fn i16c(v: i32) -> i16 {
    v.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

/// One glyph of the font, in glyph order.
struct G {
    contours: Vec<Vec<Point>>,
    advance: u16,
}

impl G {
    fn bbox(&self) -> Option<[i32; 4]> {
        let mut pts = self.contours.iter().flatten();
        let first = pts.next()?;
        Some(pts.fold([first.x, first.y, first.x, first.y], |b, p| {
            [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)]
        }))
    }
}

/// The .notdef box: a rectangle with a hole.
fn notdef(project: &Project) -> G {
    let top = project.metrics.cap_height.max(100);
    let rect = |x0: i32, y0: i32, x1: i32, y1: i32, clockwise: bool| {
        let mut c = vec![
            Point { x: x0, y: y0, on: true },
            Point { x: x0, y: y1, on: true },
            Point { x: x1, y: y1, on: true },
            Point { x: x1, y: y0, on: true },
        ];
        if !clockwise {
            c.reverse();
        }
        c
    };
    G { contours: vec![rect(50, 0, 450, top, true), rect(100, 50, 400, top - 50, false)], advance: 500 }
}

fn encode_glyph(g: &G) -> Vec<u8> {
    let Some(b) = g.bbox() else { return Vec::new() };
    let mut w = W::default();
    w.i16(g.contours.len() as i16);
    for v in b {
        w.i16(i16c(v));
    }
    let mut end = 0usize;
    for c in &g.contours {
        end += c.len();
        w.u16((end - 1) as u16);
    }
    w.u16(0); // no instructions
    let mut flags = Vec::new();
    let mut xs = W::default();
    let mut ys = W::default();
    let (mut px, mut py) = (0i32, 0i32);
    for p in g.contours.iter().flatten() {
        let (x, y) = (i16c(p.x) as i32, i16c(p.y) as i32);
        let (dx, dy) = (x - px, y - py);
        (px, py) = (x, y);
        let mut f = if p.on { 0x01u8 } else { 0 };
        if dx == 0 {
            f |= 0x10;
        } else if dx.abs() <= 255 {
            f |= 0x02 | if dx > 0 { 0x10 } else { 0 };
            xs.u8(dx.unsigned_abs() as u8);
        } else {
            xs.i16(dx as i16);
        }
        if dy == 0 {
            f |= 0x20;
        } else if dy.abs() <= 255 {
            f |= 0x04 | if dy > 0 { 0x20 } else { 0 };
            ys.u8(dy.unsigned_abs() as u8);
        } else {
            ys.i16(dy as i16);
        }
        flags.push(f);
    }
    w.0.extend(flags);
    w.0.extend(xs.0);
    w.0.extend(ys.0);
    w.pad4();
    w.0
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, c| {
        let mut b = [0u8; 4];
        b[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(b))
    })
}

fn cmap(map: &[(u32, u16)]) -> Vec<u8> {
    // Runs of consecutive codes mapped to consecutive glyphs share a segment.
    let mut segs: Vec<(u16, u16, u16)> = Vec::new(); // start, end, first glyph
    for &(code, gid) in map.iter().filter(|(c, _)| *c < 0xFFFF) {
        let code = code as u16;
        match segs.last_mut() {
            Some(s) if s.1 + 1 == code && s.2 + (code - s.0) == gid => s.1 = code,
            _ => segs.push((code, code, gid)),
        }
    }
    segs.push((0xFFFF, 0xFFFF, 1));
    let n = segs.len() as u16;
    // Largest power of two not above the segment count.
    let pow = 1u16 << (15 - n.leading_zeros());
    let search = 2 * pow;
    let selector = pow.trailing_zeros() as u16;
    let mut w = W::default();
    w.u16(0).u16(1); // version, one subtable
    w.u16(3).u16(1).u32(12); // Windows, Unicode BMP
    w.u16(4).u16(16 + 8 * n).u16(0);
    w.u16(2 * n).u16(search).u16(selector).u16(2 * n - search);
    for s in &segs {
        w.u16(s.1);
    }
    w.u16(0);
    for s in &segs {
        w.u16(s.0);
    }
    for s in &segs {
        w.u16(if s.0 == 0xFFFF { 1 } else { s.2.wrapping_sub(s.0) });
    }
    for _ in &segs {
        w.u16(0);
    }
    w.0
}

fn name_table(project: &Project) -> Vec<u8> {
    let family = family_name(project);
    let version = "Version 1.000";
    let records = [
        (1u16, family.clone()),
        (2, "Regular".into()),
        (3, format!("morytools: {family} Regular")),
        (4, format!("{family} Regular")),
        (5, version.into()),
        (6, postscript_name(project)),
    ];
    let mut strings = Vec::new();
    let mut w = W::default();
    w.u16(0).u16(records.len() as u16).u16(6 + 12 * records.len() as u16);
    for (id, text) in &records {
        let bytes: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        w.u16(3).u16(1).u16(0x0409).u16(*id).u16(bytes.len() as u16).u16(strings.len() as u16);
        strings.extend(bytes);
    }
    w.0.extend(strings);
    w.0
}

fn unicode_ranges(codes: &[u32]) -> ([u32; 4], u32) {
    let mut r = [0u32; 4];
    let mut pages = 0u32;
    let mut bit = |b: u32| r[(b / 32) as usize] |= 1 << (b % 32);
    for &c in codes {
        match c {
            0x0000..=0x007F => {
                bit(0);
                pages |= 1;
            }
            0x0080..=0x00FF => {
                bit(1);
                pages |= 1;
            }
            0x0100..=0x017F => {
                bit(2);
                pages |= 1 << 1;
            }
            0x0180..=0x024F => bit(3),
            0x0400..=0x052F => {
                bit(9);
                pages |= 1 << 2;
            }
            0x2000..=0x206F => bit(31),
            0x20A0..=0x20CF => bit(33),
            0x2100..=0x214F => bit(35),
            0x2190..=0x21FF => bit(37),
            0x2200..=0x22FF => bit(38),
            _ => {}
        }
    }
    (r, pages)
}

/// The TrueType font of `glyphs` (character, outline), any order.
pub fn ttf(project: &Project, glyphs: &[(char, Outline)]) -> Vec<u8> {
    let mut sorted: Vec<&(char, Outline)> = glyphs.iter().collect();
    sorted.sort_by_key(|(c, _)| *c as u32);
    let space = project.spacing.space.clamp(0, u16::MAX as i32) as u16;
    let mut order = vec![notdef(project), G { contours: Vec::new(), advance: space }];
    let mut map: Vec<(u32, u16)> = vec![(0x20, 1), (0xA0, 1)];
    for (c, o) in &sorted {
        map.push((*c as u32, order.len() as u16));
        order.push(G { contours: o.contours.clone(), advance: o.advance });
    }
    map.sort_by_key(|m| m.0);
    let codes: Vec<u32> = map.iter().map(|m| m.0).collect();

    // glyf + loca
    let mut glyf = Vec::new();
    let mut loca = W::default();
    for g in &order {
        loca.u32(glyf.len() as u32);
        glyf.extend(encode_glyph(g));
    }
    loca.u32(glyf.len() as u32);

    let boxes: Vec<Option<[i32; 4]>> = order.iter().map(G::bbox).collect();
    let all = boxes.iter().flatten().fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |b, g| {
        [b[0].min(g[0]), b[1].min(g[1]), b[2].max(g[2]), b[3].max(g[3])]
    });
    let max_points = order.iter().map(|g| g.contours.iter().map(Vec::len).sum::<usize>()).max().unwrap_or(0);
    let max_contours = order.iter().map(|g| g.contours.len()).max().unwrap_or(0);
    let adv_max = order.iter().map(|g| g.advance).max().unwrap_or(0);
    let inked: Vec<(u16, [i32; 4])> =
        order.iter().zip(&boxes).filter_map(|(g, b)| b.map(|b| (g.advance, b))).collect();
    let min_lsb = inked.iter().map(|(_, b)| b[0]).min().unwrap_or(0);
    let min_rsb = inked.iter().map(|(a, b)| *a as i32 - b[2]).min().unwrap_or(0);
    let max_extent = inked.iter().map(|(_, b)| b[2]).max().unwrap_or(0);
    let advances: Vec<u16> = order.iter().skip(1).map(|g| g.advance).filter(|&a| a > 0).collect();
    let avg = if advances.is_empty() {
        500
    } else {
        advances.iter().map(|&a| a as u32).sum::<u32>() / advances.len() as u32
    };

    let m = &project.metrics;
    let win_ascent = (m.ascender + 100).max(all[3]).max(1);
    let win_descent = (-m.descender + 100).max(-all[1]).max(0);

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + 2_082_844_800;
    let mut head = W::default();
    head.u32(0x0001_0000).u32(0x0001_0000).u32(0).u32(0x5F0F_3CF5);
    head.u16(0x0009).u16(UNITS_PER_EM as u16).i64(now).i64(now);
    for v in all {
        head.i16(i16c(v));
    }
    head.u16(0).u16(8).i16(2).i16(1).i16(0);

    let mut hhea = W::default();
    hhea.u32(0x0001_0000).i16(i16c(win_ascent)).i16(i16c(-win_descent)).i16(0);
    hhea.u16(adv_max).i16(i16c(min_lsb)).i16(i16c(min_rsb)).i16(i16c(max_extent));
    hhea.i16(1).i16(0).i16(0);
    for _ in 0..4 {
        hhea.i16(0);
    }
    hhea.i16(0).u16(order.len() as u16);

    let mut hmtx = W::default();
    for (g, b) in order.iter().zip(&boxes) {
        hmtx.u16(g.advance).i16(i16c(b.map_or(0, |b| b[0])));
    }

    let mut maxp = W::default();
    maxp.u32(0x0001_0000).u16(order.len() as u16).u16(max_points as u16).u16(max_contours as u16);
    maxp.u16(0).u16(0).u16(2);
    for _ in 0..8 {
        maxp.u16(0);
    }

    let (ranges, pages) = unicode_ranges(&codes);
    let mut os2 = W::default();
    os2.u16(4).i16(avg as i16).u16(400).u16(5).u16(0);
    os2.i16(650).i16(600).i16(0).i16(75).i16(650).i16(600).i16(0).i16(350);
    os2.i16(50).i16(i16c(m.x_height / 2)).i16(0);
    os2.0.extend([0u8; 10]);
    for r in ranges {
        os2.u32(r);
    }
    os2.0.extend(b"MORY");
    os2.u16(0x0040 | 0x0080);
    let first = codes.iter().copied().min().unwrap_or(0x20).min(0xFFFF) as u16;
    let last = codes.iter().copied().max().unwrap_or(0x20).min(0xFFFF) as u16;
    os2.u16(first).u16(last);
    os2.i16(i16c(m.ascender)).i16(i16c(m.descender)).i16(200);
    os2.u16(win_ascent as u16).u16(win_descent as u16);
    os2.u32(pages).u32(0);
    os2.i16(i16c(m.x_height)).i16(i16c(m.cap_height)).u16(0).u16(0x20).u16(0);

    let mut post = W::default();
    post.u32(0x0003_0000).u32(0).i16(-100).i16(50);
    for _ in 0..5 {
        post.u32(0);
    }

    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"OS/2", os2.0),
        (b"cmap", cmap(&map)),
        (b"glyf", glyf),
        (b"head", head.0),
        (b"hhea", hhea.0),
        (b"hmtx", hmtx.0),
        (b"loca", loca.0),
        (b"maxp", maxp.0),
        (b"name", name_table(project)),
        (b"post", post.0),
    ];
    tables.sort_by_key(|t| *t.0);

    let n = tables.len() as u16;
    let search = 16 * (1u16 << (15 - n.leading_zeros()));
    let mut font = W::default();
    font.u32(0x0001_0000).u16(n).u16(search).u16((search / 16).trailing_zeros() as u16).u16(n * 16 - search);
    let mut offset = 12 + 16 * tables.len() as u32;
    let mut head_at = 0usize;
    for (tag, data) in &tables {
        if *tag == b"head" {
            head_at = offset as usize;
        }
        font.0.extend(*tag);
        font.u32(checksum(data)).u32(offset).u32(data.len() as u32);
        offset += (data.len() as u32).div_ceil(4) * 4;
    }
    for (_, data) in &tables {
        font.0.extend(data);
        font.pad4();
    }
    let adjust = 0xB1B0_AFBAu32.wrapping_sub(checksum(&font.0));
    font.0[head_at + 8..head_at + 12].copy_from_slice(&adjust.to_be_bytes());
    font.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font_maker::{build_bytes, tests::sample_project, Format};

    fn be16(d: &[u8], at: usize) -> u16 {
        u16::from_be_bytes([d[at], d[at + 1]])
    }
    fn be32(d: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
    }
    fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> &'a [u8] {
        let n = be16(font, 4) as usize;
        for i in 0..n {
            let rec = 12 + 16 * i;
            if &font[rec..rec + 4] == tag {
                let (off, len) = (be32(font, rec + 8) as usize, be32(font, rec + 12) as usize);
                return &font[off..off + len];
            }
        }
        panic!("no table {tag:?}");
    }

    /// Glyph id of `code` through the format 4 cmap.
    fn lookup(cmap: &[u8], code: u16) -> u16 {
        let sub = &cmap[be32(cmap, 8) as usize..];
        let segs = be16(sub, 6) as usize / 2;
        for i in 0..segs {
            let end = be16(sub, 14 + 2 * i);
            let start = be16(sub, 16 + 2 * segs + 2 * i);
            if (start..=end).contains(&code) {
                let delta = be16(sub, 16 + 4 * segs + 2 * i);
                return code.wrapping_add(delta);
            }
        }
        0
    }

    #[test]
    fn ttf_tables_check_out() {
        let font = build_bytes(&sample_project(), Format::Ttf).unwrap();
        assert_eq!(be32(&font, 0), 0x0001_0000);
        // The whole file sums to the magic constant.
        assert_eq!(checksum(&font), 0xB1B0_AFBA);
        let maxp = table(&font, b"maxp");
        assert_eq!(be16(maxp, 4), 5, ".notdef, space, I, O, Ж");
        let cmap = table(&font, b"cmap");
        assert_eq!(lookup(cmap, 'I' as u16), 2);
        assert_eq!(lookup(cmap, 'O' as u16), 3);
        assert_eq!(lookup(cmap, 'Ж' as u16), 4);
        assert_eq!(lookup(cmap, ' ' as u16), 1);
        assert_eq!(lookup(cmap, 'A' as u16), 0);
        let hmtx = table(&font, b"hmtx");
        assert_eq!(be16(hmtx, 4), 300, "space advance");
        let loca = table(&font, b"loca");
        let glyf = table(&font, b"glyf");
        assert_eq!(be32(loca, 4 * 5) as usize, glyf.len());
        // O has two contours.
        let o = be32(loca, 4 * 3) as usize;
        assert_eq!(be16(glyf, o), 2);
        // The family name reads back the way the Editor's font list reads it.
        let names = crate::editor::fonts::face_families_for_test(&font);
        assert_eq!(names, vec!["My Font".to_string()]);
    }
}
