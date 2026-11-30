//! A picture being brushed, kept in memory (D-106).
//!
//! The source, the mask and what the model saw stay loaded, so a stroke costs
//! only itself: no decoding, no strokes painted again, no BiRefNet. Strokes
//! are compared with the ones already painted: new ones are added, undone
//! ones are taken back from what they covered.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use image::{DynamicImage, GenericImageView, GrayImage, RgbImage};
use mory_core::{JobContext, MoryError, MoryResult};

use super::brush::{self, Eyes, Rect, Stroke, Zone};
use super::refine::{self, Plane};
use super::sam::{self, Candidate, Embedding};
use super::{Model, Provider};
use crate::imageio;

/// Pictures kept open.
const SESSIONS: usize = 2;
/// Windows of one picture kept as the model saw them (16 MB each).
const LOOKS: usize = 6;
/// Mask bytes kept for undo; beyond that, undo paints from the start again.
const UNDO_BYTES: usize = 256 << 20;
/// Longest side of the quick preview after a stroke.
pub const PREVIEW: u32 = 1600;

struct Step {
    stroke: Stroke,
    /// What the mask was under the zone: window and bytes.
    before: Option<(Rect, Vec<u8>)>,
}

pub struct Session {
    pub rgb: Arc<RgbImage>,
    /// The source's own transparency.
    pub own: Option<Arc<Vec<u8>>>,
    base: GrayImage,
    pub alpha: GrayImage,
    steps: Vec<Step>,
    looks: Vec<(Rect, Arc<Embedding>)>,
    provider: Option<Provider>,
    small: Option<Arc<RgbImage>>,
    /// The last answer for the mask as it is now: the one shown while the
    /// stroke was drawn is the one painted when it is done.
    answer: Option<(Stroke, Option<Arc<Zone>>)>,
}

struct Looking<'a> {
    model: &'a Model,
    rgb: &'a RgbImage,
    looks: &'a mut Vec<(Rect, Arc<Embedding>)>,
    provider: &'a mut Option<Provider>,
}

impl Looking<'_> {
    fn look(&mut self, view: Rect) -> MoryResult<Arc<Embedding>> {
        if let Some(i) = self.looks.iter().position(|(r, _)| *r == view) {
            let seen = self.looks.remove(i);
            let out = seen.1.clone();
            self.looks.push(seen);
            return Ok(out);
        }
        let seen = if (view.w, view.h) == self.rgb.dimensions() {
            sam::encode(self.model, self.rgb)?
        } else {
            let crop = image::imageops::crop_imm(self.rgb, view.x, view.y, view.w, view.h).to_image();
            sam::encode(self.model, &crop)?
        };
        *self.provider = Some(seen.provider);
        let seen = Arc::new(seen);
        if self.looks.len() >= LOOKS {
            // The whole picture is asked for most: it goes last.
            let whole = Rect::whole(self.rgb.width(), self.rgb.height());
            let oldest = self.looks.iter().position(|(r, _)| *r != whole).unwrap_or(0);
            self.looks.remove(oldest);
        }
        self.looks.push((view, seen.clone()));
        Ok(seen)
    }
}

impl Eyes for Looking<'_> {
    fn ask(&mut self, view: Rect, points: &[[f32; 2]], prior: Option<&Plane>) -> MoryResult<Vec<Candidate>> {
        let seen = self.look(view)?;
        let points: Vec<[f32; 2]> = points
            .iter()
            .map(|p| [(p[0] - view.x as f32) / view.w as f32, (p[1] - view.y as f32) / view.h as f32])
            .collect();
        sam::decode(self.model, &seen, &points, prior)
    }

    fn fast(&self) -> bool {
        *self.provider != Some(Provider::Cpu)
    }
}

impl Session {
    pub fn new(source: &DynamicImage, mask: GrayImage) -> MoryResult<Self> {
        if mask.dimensions() != source.dimensions() {
            return Err(MoryError::InvalidParams("the mask does not match the image".into()));
        }
        let own = source
            .color()
            .has_alpha()
            .then(|| Arc::new(source.to_rgba8().pixels().map(|p| p[3]).collect::<Vec<u8>>()));
        Ok(Self {
            rgb: Arc::new(source.to_rgb8()),
            own,
            alpha: mask.clone(),
            base: mask,
            steps: Vec::new(),
            looks: Vec::new(),
            provider: None,
            small: None,
            answer: None,
        })
    }

    fn zone(&mut self, model: &Model, stroke: &Stroke) -> MoryResult<Option<Arc<Zone>>> {
        if let Some((_, zone)) = self.answer.as_ref().filter(|(s, _)| s == stroke) {
            return Ok(zone.clone());
        }
        // The first look also says whether the encoder is fast.
        if self.provider.is_none() {
            self.prepare(model)?;
        }
        let mut eyes =
            Looking { model, rgb: &self.rgb, looks: &mut self.looks, provider: &mut self.provider };
        let zone = brush::zone(&mut eyes, &self.rgb, &self.alpha, stroke)?.map(Arc::new);
        self.answer = Some((stroke.clone(), zone.clone()));
        Ok(zone)
    }

    /// Loads the model and looks at the whole picture, ahead of the first stroke.
    pub fn prepare(&mut self, model: &Model) -> MoryResult<()> {
        let whole = Rect::whole(self.rgb.width(), self.rgb.height());
        Looking { model, rgb: &self.rgb, looks: &mut self.looks, provider: &mut self.provider }
            .look(whole)?;
        Ok(())
    }

    /// Makes the mask the one `strokes` paint.
    pub fn sync(&mut self, model: &Model, strokes: &[Stroke], ctx: &JobContext) -> MoryResult<()> {
        let same = self.steps.iter().zip(strokes).take_while(|(a, b)| a.stroke == **b).count();
        while self.steps.len() > same {
            self.answer = None;
            let step = self.steps.pop().expect("more steps than shared");
            match step.before {
                Some((rect, bytes)) => put(&mut self.alpha, rect, &bytes),
                None => {
                    self.steps.clear();
                    self.alpha = self.base.clone();
                    break;
                }
            }
        }
        for stroke in &strokes[self.steps.len()..] {
            ctx.check()?;
            let found = self.zone(model, stroke)?;
            self.answer = None;
            let before = match &found {
                Some(z) => {
                    let rect = Rect { x: z.x, y: z.y, w: z.cover.width, h: z.cover.height };
                    let bytes = get(&self.alpha, rect);
                    brush::paint(&mut self.alpha, z, stroke.keep);
                    (rect, bytes)
                }
                None => (Rect { x: 0, y: 0, w: 0, h: 0 }, Vec::new()),
            };
            self.steps.push(Step { stroke: stroke.clone(), before: Some(before) });
            self.trim();
        }
        Ok(())
    }

    /// Forgets the oldest undo bytes over the limit.
    fn trim(&mut self) {
        let size = |s: &Step| s.before.as_ref().map_or(0, |(_, b)| b.len());
        let mut total: usize = self.steps.iter().map(size).sum();
        for step in &mut self.steps {
            if total <= UNDO_BYTES {
                break;
            }
            total -= size(step);
            step.before = None;
        }
    }

    /// The photo at preview size.
    pub fn small(&mut self) -> Arc<RgbImage> {
        if let Some(small) = &self.small {
            return small.clone();
        }
        let (w, h) = self.rgb.dimensions();
        let small = if w.max(h) <= PREVIEW {
            self.rgb.clone()
        } else {
            let (sw, sh) = preview_size(w, h, PREVIEW);
            Arc::new(image::imageops::thumbnail(&*self.rgb, sw, sh))
        };
        self.small = Some(small.clone());
        small
    }

    /// The source's and the painted mask together, `w`×`h`.
    pub fn visible(&self) -> GrayImage {
        match &self.own {
            None => self.alpha.clone(),
            Some(own) => {
                let data = self.alpha.as_raw().iter().zip(own.iter());
                let data = data.map(|(a, o)| ((*a as u32 * *o as u32 + 127) / 255) as u8).collect();
                GrayImage::from_raw(self.alpha.width(), self.alpha.height(), data).expect("mask size")
            }
        }
    }

    /// What `stroke` would change if it ended now, 0–1, at most `longest` a side.
    pub fn change(&mut self, model: &Model, stroke: &Stroke, longest: u32) -> MoryResult<Option<Plane>> {
        let Some(z) = self.zone(model, stroke)? else { return Ok(None) };
        let (w, h) = self.alpha.dimensions();
        let (sw, sh) = preview_size(w, h, longest);
        let mut out = vec![0f32; (sw * sh) as usize];
        for y in 0..sh {
            let sy = (2 * y + 1) * h / (2 * sh);
            let Some(zy) = sy.checked_sub(z.y).filter(|v| *v < z.cover.height) else { continue };
            for x in 0..sw {
                let sx = (2 * x + 1) * w / (2 * sw);
                let Some(zx) = sx.checked_sub(z.x).filter(|v| *v < z.cover.width) else { continue };
                let a = self.alpha.get_pixel(sx, sy)[0] as f32 / 255.0;
                let open = if stroke.keep { 1.0 - a } else { a };
                out[(y * sw + x) as usize] = z.cover.data[(zy * z.cover.width + zx) as usize] * open;
            }
        }
        Ok(Some(Plane::new(sw, sh, out)))
    }
}

pub(super) fn preview_size(w: u32, h: u32, longest: u32) -> (u32, u32) {
    let scale = (longest as f32 / w.max(h) as f32).min(1.0);
    (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1))
}

/// The mask at preview size.
pub(super) fn shrink(mask: &GrayImage, w: u32, h: u32) -> Plane {
    let small =
        if mask.dimensions() == (w, h) { mask.clone() } else { image::imageops::thumbnail(mask, w, h) };
    refine::from_gray(&small)
}

fn get(mask: &GrayImage, r: Rect) -> Vec<u8> {
    let w = mask.width() as usize;
    let mut out = Vec::with_capacity(r.w as usize * r.h as usize);
    for y in r.y..r.y + r.h {
        let start = y as usize * w + r.x as usize;
        out.extend_from_slice(&mask.as_raw()[start..start + r.w as usize]);
    }
    out
}

fn put(mask: &mut GrayImage, r: Rect, bytes: &[u8]) {
    let w = mask.width() as usize;
    let raw: &mut [u8] = mask;
    for (row, line) in bytes.chunks_exact(r.w.max(1) as usize).enumerate() {
        let start = (r.y as usize + row) * w + r.x as usize;
        raw[start..start + line.len()].copy_from_slice(line);
    }
}

type Key = (PathBuf, Option<SystemTime>, PathBuf);

static OPEN: Mutex<Vec<(Key, Arc<Mutex<Session>>)>> = Mutex::new(Vec::new());

/// The session of `input` with the mask at `mask`, opened when it is not.
pub fn open(input: &Path, mask: &Path) -> MoryResult<Arc<Mutex<Session>>> {
    let modified = std::fs::metadata(input).and_then(|m| m.modified()).ok();
    let key: Key = (input.to_path_buf(), modified, mask.to_path_buf());
    let find = |list: &mut Vec<(Key, Arc<Mutex<Session>>)>| {
        let i = list.iter().position(|(k, _)| *k == key)?;
        let entry = list.remove(i);
        let session = entry.1.clone();
        list.push(entry);
        Some(session)
    };
    if let Some(found) = find(&mut lock(&OPEN)) {
        return Ok(found);
    }
    let source = imageio::load_oriented(input)?;
    let gray = image::open(mask).map_err(imageio::img_err)?.to_luma8();
    let session = Arc::new(Mutex::new(Session::new(&source, gray)?));
    let mut list = lock(&OPEN);
    // Opened by another call meanwhile: one session per picture.
    if let Some(found) = find(&mut list) {
        return Ok(found);
    }
    if list.len() >= SESSIONS {
        list.remove(0);
    }
    list.push((key, session.clone()));
    Ok(session)
}

pub fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_go_back_where_they_were() {
        let mut m = GrayImage::from_fn(9, 7, |x, y| image::Luma([(x * 10 + y) as u8]));
        let want = m.clone();
        let r = Rect { x: 2, y: 1, w: 5, h: 4 };
        let bytes = get(&m, r);
        m.pixels_mut().for_each(|p| p[0] = 255);
        put(&mut m, r, &bytes);
        assert_eq!(m.get_pixel(3, 2), want.get_pixel(3, 2));
        assert_eq!(m.get_pixel(0, 0)[0], 255);
    }

    #[test]
    fn a_mask_of_another_size_is_refused() {
        let source = DynamicImage::new_rgb8(10, 10);
        assert!(Session::new(&source, GrayImage::new(9, 10)).is_err());
    }
}
