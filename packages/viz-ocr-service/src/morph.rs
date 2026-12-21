// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Morphological MRZ line finder (port of the Python reference `mrz_locate`): blackhat,
//! Scharr-x, close, Otsu, erode/dilate, external contours, min-area rectangles. Used when
//! the text detector finds no MRZ pair (soft or small MRZ on real camera frames).

use crate::ocr::{rect_box, DetBox};
use image::{GrayImage, Luma, RgbImage};

/// Separable rectangular min/max filter (`kw` x `kh`), edge-replicated.
fn rect_filter(g: &GrayImage, kw: u32, kh: u32, max: bool) -> GrayImage {
    let (w, h) = g.dimensions();
    let pick = |a: u8, b: u8| if max { a.max(b) } else { a.min(b) };
    let mut tmp = GrayImage::new(w, h);
    let (rw, rh) = ((kw / 2) as i64, (kh / 2) as i64);
    for y in 0..h {
        for x in 0..w {
            let mut v = g.get_pixel(x, y)[0];
            for d in -rw..=rw {
                let xx = (x as i64 + d).clamp(0, w as i64 - 1) as u32;
                v = pick(v, g.get_pixel(xx, y)[0]);
            }
            tmp.put_pixel(x, y, Luma([v]));
        }
    }
    let mut out = GrayImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let mut v = tmp.get_pixel(x, y)[0];
            for d in -rh..=rh {
                let yy = (y as i64 + d).clamp(0, h as i64 - 1) as u32;
                v = pick(v, tmp.get_pixel(x, yy)[0]);
            }
            out.put_pixel(x, y, Luma([v]));
        }
    }
    out
}

fn close(g: &GrayImage, kw: u32, kh: u32) -> GrayImage {
    rect_filter(&rect_filter(g, kw, kh, true), kw, kh, false)
}

/// Candidate text-line boxes in `work` coordinates, found at working width `ww`.
pub fn lines(work: &RgbImage, ww: u32) -> Vec<DetBox> {
    let g0 = crate::imgops::gray(work);
    let s = ww as f32 / g0.width() as f32;
    let hh = ((g0.height() as f32 * s).round() as u32).max(8);
    let g = image::imageops::resize(&g0, ww, hh, image::imageops::FilterType::Triangle);
    let g = imageproc::filter::gaussian_blur_f32(&g, 0.8);
    let k = ww as f32 / 1000.0;
    let odd = |v: f32, m: u32| ((v as u32).max(m)) | 1;
    // blackhat = close(g) - g
    let c = close(&g, odd(15.0 * k, 3), odd(5.0 * k, 3));
    let (w, h) = g.dimensions();
    let black = GrayImage::from_fn(w, h, |x, y| {
        Luma([c.get_pixel(x, y)[0].saturating_sub(g.get_pixel(x, y)[0])])
    });
    // |Scharr x|, min-max normalised
    let mut gx = vec![0f32; (w * h) as usize];
    let at = |x: i64, y: i64| {
        black.get_pixel(
            x.clamp(0, w as i64 - 1) as u32,
            y.clamp(0, h as i64 - 1) as u32,
        )[0] as f32
    };
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let v = (3.0 * (at(x + 1, y - 1) - at(x - 1, y - 1))
                + 10.0 * (at(x + 1, y) - at(x - 1, y))
                + 3.0 * (at(x + 1, y + 1) - at(x - 1, y + 1)))
            .abs();
            lo = lo.min(v);
            hi = hi.max(v);
            gx[(y as u32 * w + x as u32) as usize] = v;
        }
    }
    let span = (hi - lo).max(1e-6);
    let gxi = GrayImage::from_fn(w, h, |x, y| {
        Luma([(255.0 * (gx[(y * w + x) as usize] - lo) / span) as u8])
    });
    let closed = close(&gxi, odd(25.0 * k, 5), ((3.0 * k) as u32).max(1) | 1);
    let t = crate::imgops::otsu(&closed);
    let th = GrayImage::from_fn(w, h, |x, y| {
        Luma([if closed.get_pixel(x, y)[0] > t {
            255
        } else {
            0
        }])
    });
    let th = rect_filter(&rect_filter(&th, 3, 3, false), 3, 3, true);
    let inv = 1.0 / s;
    let mut out = Vec::new();
    for c in imageproc::contours::find_contours::<i32>(&th) {
        if c.parent.is_some() || c.points.len() < 4 {
            continue;
        }
        let rect = imageproc::geometry::min_area_rect(&c.points);
        let Some(b) = rect_box(&rect) else { continue };
        if b.h < 2.0 || b.w < 0.05 * ww as f32 {
            continue;
        }
        out.push(crate::ocr::make_box(
            b.cx * inv,
            b.cy * inv,
            b.w * inv,
            b.h * inv,
            b.angle,
        ));
    }
    out
}
