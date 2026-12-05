// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! PP-OCRv4 detection (DB post-processing) and recognition (CTC greedy with
//! per-character confidence) on ONNX Runtime.

use anyhow::{anyhow, Context, Result};
use image::{GrayImage, Luma, RgbImage};
use imageproc::point::Point;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;
use std::sync::{Condvar, Mutex, OnceLock};

/// A detected text region (rotated rectangle) in input-image coordinates.
#[derive(Debug, Clone)]
pub struct DetBox {
    /// Corners TL, TR, BR, BL (reading order for near-horizontal text).
    pub quad: [(f32, f32); 4],
    /// Centre.
    pub cx: f32,
    /// Centre.
    pub cy: f32,
    /// Long side.
    pub w: f32,
    /// Short side.
    pub h: f32,
    /// Angle of the long side in degrees, in (-45, 45].
    pub angle: f32,
    /// Mean probability.
    pub score: f32,
}

impl DetBox {
    /// Axis-aligned bounding box (x, y, w, h).
    pub fn aabb(&self) -> (f32, f32, f32, f32) {
        let x0 = self.quad.iter().map(|p| p.0).fold(f32::MAX, f32::min);
        let y0 = self.quad.iter().map(|p| p.1).fold(f32::MAX, f32::min);
        let x1 = self.quad.iter().map(|p| p.0).fold(f32::MIN, f32::max);
        let y1 = self.quad.iter().map(|p| p.1).fold(f32::MIN, f32::max);
        (x0, y0, x1 - x0, y1 - y0)
    }
}

/// A recognised line.
#[derive(Debug, Clone, Default)]
pub struct Rec {
    /// Text.
    pub text: String,
    /// Mean character confidence (0 for empty).
    pub conf: f32,
    /// Minimum character confidence (0 for empty).
    pub min_conf: f32,
}

/// One det + rec session pair.
pub struct Engine {
    det: Session,
    rec: Session,
    chars: Vec<String>,
}

/// Detection parameters.
#[derive(Debug, Clone, Copy)]
pub struct DetParams {
    /// Upscale so the short side is at least this.
    pub min_side: u32,
    /// Then cap the long side.
    pub max_side: u32,
    /// Bitmap threshold.
    pub thresh: f32,
    /// Box score threshold.
    pub box_thresh: f32,
    /// Unclip ratio.
    pub unclip: f32,
}

impl Default for DetParams {
    fn default() -> Self {
        Self {
            min_side: 736,
            max_side: 2000,
            thresh: 0.3,
            box_thresh: 0.5,
            unclip: 1.6,
        }
    }
}

fn normalise_bgr(img: &RgbImage, w: usize, h: usize, out_w: usize) -> Vec<f32> {
    // CHW, BGR order (PaddleOCR trains on cv2 BGR), (v/255 - 0.5) / 0.5; zero padding.
    let mut v = vec![0f32; 3 * h * out_w];
    for (x, y, p) in img.enumerate_pixels() {
        let (x, y) = (x as usize, y as usize);
        if x >= w || y >= h {
            continue;
        }
        for (c, src) in [2usize, 1, 0].iter().enumerate() {
            v[c * h * out_w + y * out_w + x] = f32::from(p[*src]) / 127.5 - 1.0;
        }
    }
    v
}

impl Engine {
    /// Load both models with `threads` intra-op threads each.
    ///
    /// # Errors
    /// When a model cannot be loaded or carries no character list.
    pub fn load(dir: &Path, threads: usize) -> Result<Self> {
        let mk = |f: &str| -> Result<Session> {
            Session::builder()?
                .with_optimization_level(GraphOptimizationLevel::Level3)?
                .with_intra_threads(threads)?
                .with_inter_threads(1)?
                .commit_from_file(dir.join(f))
                .with_context(|| format!("loading {f}"))
        };
        let det = mk("det.onnx")?;
        let rec = mk("rec.onnx")?;
        let chars_raw = rec
            .metadata()?
            .custom("character")?
            .ok_or_else(|| anyhow!("rec model has no character list"))?;
        let mut chars: Vec<String> = chars_raw.lines().map(str::to_string).collect();
        chars.push(" ".into());
        Ok(Self { det, rec, chars })
    }

    /// Detect text regions.
    ///
    /// # Errors
    /// On inference failure.
    pub fn detect(&mut self, img: &RgbImage, p: DetParams) -> Result<Vec<DetBox>> {
        let (w0, h0) = (img.width() as f32, img.height() as f32);
        let mut r = 1.0f32;
        if w0.min(h0) < p.min_side as f32 {
            r = p.min_side as f32 / w0.min(h0);
        }
        if w0.max(h0) * r > p.max_side as f32 {
            r = p.max_side as f32 / w0.max(h0);
        }
        let rw = (((w0 * r) / 32.0).round() as u32).max(1) * 32;
        let rh = (((h0 * r) / 32.0).round() as u32).max(1) * 32;
        let resized = image::imageops::resize(img, rw, rh, image::imageops::FilterType::Triangle);
        let (w, h) = (rw as usize, rh as usize);
        let input = Tensor::from_array((
            vec![1i64, 3, h as i64, w as i64],
            normalise_bgr(&resized, w, h, w),
        ))?;
        let outputs = self.det.run(ort::inputs![input])?;
        let (shape, prob) = outputs[0].try_extract_tensor::<f32>()?;
        let (ph, pw) = (shape[2] as usize, shape[3] as usize);
        // bitmap + 2x2 dilation
        let mut bin = GrayImage::new(pw as u32, ph as u32);
        for y in 0..ph {
            for x in 0..pw {
                let on = |xx: usize, yy: usize| prob[yy * pw + xx] > p.thresh;
                let v = on(x, y)
                    || (x > 0 && on(x - 1, y))
                    || (y > 0 && on(x, y - 1))
                    || (x > 0 && y > 0 && on(x - 1, y - 1));
                if v {
                    bin.put_pixel(x as u32, y as u32, Luma([255]));
                }
            }
        }
        let sx = w0 / pw as f32;
        let sy = h0 / ph as f32;
        let mut out = Vec::new();
        for c in imageproc::contours::find_contours::<i32>(&bin) {
            if c.parent.is_some() || c.points.len() < 4 {
                continue;
            }
            let rect = imageproc::geometry::min_area_rect(&c.points);
            let Some(mut b) = rect_box(&rect) else {
                continue;
            };
            if b.h < 3.0 {
                continue;
            }
            // fast score: mean probability inside the axis-aligned box
            let (bx, by, bw, bh) = b.aabb();
            let (x0, y0) = (bx.max(0.0) as usize, by.max(0.0) as usize);
            let (x1, y1) = (
                ((bx + bw) as usize).min(pw - 1),
                ((by + bh) as usize).min(ph - 1),
            );
            let (mut s, mut n) = (0f32, 0f32);
            let (ca, sa) = (b.angle.to_radians().cos(), b.angle.to_radians().sin());
            for yy in y0..=y1 {
                for xx in x0..=x1 {
                    // inside the rotated rectangle only
                    let (dx, dy) = (xx as f32 + 0.5 - b.cx, yy as f32 + 0.5 - b.cy);
                    if (dx * ca + dy * sa).abs() <= b.w / 2.0
                        && (-dx * sa + dy * ca).abs() <= b.h / 2.0
                    {
                        s += prob[yy * pw + xx];
                        n += 1.0;
                    }
                }
            }
            b.score = if n > 0.0 { s / n } else { 0.0 };
            if b.score < p.box_thresh {
                continue;
            }
            let d = b.w * b.h * p.unclip / (2.0 * (b.w + b.h));
            let (nw, nh) = (b.w + 2.0 * d, b.h + 2.0 * d);
            if nh < 5.0 {
                continue;
            }
            let mut ub = make_box(b.cx, b.cy, nw, nh, b.angle);
            ub.score = b.score;
            // to input coordinates
            ub.quad = ub.quad.map(|q| (q.0 * sx, q.1 * sy));
            ub.cx *= sx;
            ub.cy *= sy;
            ub.w *= sx;
            ub.h *= sy;
            out.push(ub);
        }
        Ok(out)
    }

    /// Recognise a single-line crop.
    ///
    /// # Errors
    /// On inference failure.
    pub fn recognise(&mut self, img: &RgbImage) -> Result<Rec> {
        if img.width() < 2 || img.height() < 2 {
            return Ok(Rec::default());
        }
        let h = 48usize;
        let w = ((img.width() as f32 * 48.0 / img.height() as f32).ceil() as usize).clamp(16, 3200);
        let resized = image::imageops::resize(
            img,
            w as u32,
            h as u32,
            image::imageops::FilterType::Triangle,
        );
        let out_w = w.max(64);
        let input = Tensor::from_array((
            vec![1i64, 3, h as i64, out_w as i64],
            normalise_bgr(&resized, w, h, out_w),
        ))?;
        let outputs = self.rec.run(ort::inputs![input])?;
        let (shape, probs) = outputs[0].try_extract_tensor::<f32>()?;
        let (t, k) = (shape[1] as usize, shape[2] as usize);
        let mut text = String::new();
        let mut confs = Vec::new();
        let mut last = 0usize;
        for i in 0..t {
            let row = &probs[i * k..(i + 1) * k];
            let (idx, p) =
                row.iter().enumerate().fold(
                    (0, f32::MIN),
                    |a, (j, v)| if *v > a.1 { (j, *v) } else { a },
                );
            if idx != 0 && idx != last {
                if let Some(c) = self.chars.get(idx - 1) {
                    text.push_str(c);
                    confs.push(p);
                }
            }
            last = idx;
        }
        let conf = if confs.is_empty() {
            0.0
        } else {
            confs.iter().sum::<f32>() / confs.len() as f32
        };
        let min_conf = confs
            .iter()
            .copied()
            .fold(if confs.is_empty() { 0.0 } else { 1.0 }, f32::min);
        Ok(Rec {
            text: text.trim().to_string(),
            conf,
            min_conf,
        })
    }
}

pub fn make_box(cx: f32, cy: f32, w: f32, h: f32, angle: f32) -> DetBox {
    let t = angle.to_radians();
    let (c, s) = (t.cos(), t.sin());
    let pt = |dx: f32, dy: f32| (cx + dx * c - dy * s, cy + dx * s + dy * c);
    let quad = [
        pt(-w / 2.0, -h / 2.0),
        pt(w / 2.0, -h / 2.0),
        pt(w / 2.0, h / 2.0),
        pt(-w / 2.0, h / 2.0),
    ];
    DetBox {
        quad,
        cx,
        cy,
        w,
        h,
        angle,
        score: 0.0,
    }
}

pub fn rect_box(r: &[Point<i32>; 4]) -> Option<DetBox> {
    let p: Vec<(f32, f32)> = r.iter().map(|q| (q.x as f32, q.y as f32)).collect();
    let cx = p.iter().map(|q| q.0).sum::<f32>() / 4.0;
    let cy = p.iter().map(|q| q.1).sum::<f32>() / 4.0;
    let e1 = (p[1].0 - p[0].0, p[1].1 - p[0].1);
    let e2 = (p[2].0 - p[1].0, p[2].1 - p[1].1);
    let l1 = (e1.0 * e1.0 + e1.1 * e1.1).sqrt();
    let l2 = (e2.0 * e2.0 + e2.1 * e2.1).sqrt();
    let (w, h, e) = if l1 >= l2 { (l1, l2, e1) } else { (l2, l1, e2) };
    if w < 1.0 {
        return None;
    }
    let mut a = e.1.atan2(e.0).to_degrees();
    while a > 45.0 {
        a -= 180.0;
    }
    while a <= -45.0 {
        a += 180.0;
    }
    // a vertical-ish long side ends up near +-90: keep it as is (not text we want)
    if a.abs() > 45.0 {
        return None;
    }
    // contour points are pixel indices: +1 px for the pixel extent
    Some(make_box(cx, cy, w + 1.0, h + 1.0, a))
}

/// A pool of engines (one per concurrent worker).
pub struct Pool {
    engines: Mutex<Vec<Engine>>,
    cv: Condvar,
}

static POOL: OnceLock<Pool> = OnceLock::new();
/// Spare engines (one per worker) for a request's second, independent read (the page OCR
/// runs beside the MRZ read).
static SPARE: OnceLock<Mutex<Vec<Engine>>> = OnceLock::new();

/// Initialise the global pool.
///
/// # Errors
/// When the models cannot be loaded.
pub fn init(dir: &Path, workers: usize, spare: usize, threads: usize) -> Result<()> {
    if POOL.get().is_some() {
        return Ok(());
    }
    let mut v = Vec::new();
    for _ in 0..workers.max(1) {
        v.push(Engine::load(dir, threads)?);
    }
    let _ = POOL.set(Pool {
        engines: Mutex::new(v),
        cv: Condvar::new(),
    });
    let mut s = Vec::new();
    for _ in 0..spare {
        s.push(Engine::load(dir, threads)?);
    }
    let _ = SPARE.set(Mutex::new(s));
    Ok(())
}

/// Run `f` with a spare engine when one is free right now (never waits); `None` otherwise.
pub fn try_with_spare<T>(f: impl FnOnce(&mut Engine) -> T) -> Option<T> {
    let mut eng = SPARE.get()?.lock().ok()?.pop()?;
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut eng)));
    if let Some(Ok(mut g)) = SPARE.get().map(Mutex::lock) {
        g.push(eng);
    }
    r.ok()
}

/// Run `f` with an engine from the pool.
///
/// # Errors
/// When the pool is not initialised or `f` fails.
pub fn with_engine<T>(f: impl FnOnce(&mut Engine) -> Result<T>) -> Result<T> {
    let pool = POOL
        .get()
        .ok_or_else(|| anyhow!("ocr engine not initialised"))?;
    let mut eng = {
        let mut g = pool.engines.lock().map_err(|_| anyhow!("pool poisoned"))?;
        loop {
            if let Some(e) = g.pop() {
                break e;
            }
            g = pool.cv.wait(g).map_err(|_| anyhow!("pool poisoned"))?;
        }
    };
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut eng)));
    if let Ok(mut g) = pool.engines.lock() {
        g.push(eng);
    }
    pool.cv.notify_one();
    r.map_err(|_| anyhow!("ocr panicked"))?
}
