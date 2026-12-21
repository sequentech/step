// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Small image operations (no OpenCV): resize, CLAHE, unsharp, quality metrics,
//! perspective crops, Otsu, connected components.

use image::imageops::FilterType;
use image::{GrayImage, Luma, Rgb, RgbImage};
use imageproc::geometric_transformations::{warp_into, Interpolation, Projection};

/// A point (x, y) in pixels.
pub type Pt = (f32, f32);

/// Resize by a factor (area-ish filter when shrinking, bilinear-ish when growing).
pub fn scale_rgb(img: &RgbImage, s: f32) -> RgbImage {
    let w = ((img.width() as f32 * s).round() as u32).max(1);
    let h = ((img.height() as f32 * s).round() as u32).max(1);
    if s < 1.0 {
        image::imageops::thumbnail(img, w, h)
    } else {
        image::imageops::resize(img, w, h, FilterType::Triangle)
    }
}

/// Grayscale (BT.601).
pub fn gray(img: &RgbImage) -> GrayImage {
    image::imageops::grayscale(img)
}

/// Gray -> RGB.
pub fn to_rgb(g: &GrayImage) -> RgbImage {
    let mut out = RgbImage::new(g.width(), g.height());
    for (o, p) in out.pixels_mut().zip(g.pixels()) {
        *o = Rgb([p[0], p[0], p[0]]);
    }
    out
}

/// Variance of the 4-neighbour Laplacian (blur metric).
pub fn laplacian_var(g: &GrayImage) -> f64 {
    let (w, h) = (g.width() as usize, g.height() as usize);
    if w < 3 || h < 3 {
        return 0.0;
    }
    let raw = g.as_raw();
    let (mut s, mut s2, mut n) = (0f64, 0f64, 0f64);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let i = y * w + x;
            let v = f64::from(raw[i - 1])
                + f64::from(raw[i + 1])
                + f64::from(raw[i - w])
                + f64::from(raw[i + w])
                - 4.0 * f64::from(raw[i]);
            s += v;
            s2 += v * v;
            n += 1.0;
        }
    }
    let m = s / n;
    s2 / n - m * m
}

/// Share of glare pixels (HSV V >= v_min and S <= s_max).
pub fn glare_share(img: &RgbImage, v_min: u8, s_max: u8) -> f64 {
    let n = u64::from(img.width()) * u64::from(img.height());
    if n == 0 {
        return 0.0;
    }
    let mut c = 0u64;
    for p in img.pixels() {
        let mx = p[0].max(p[1]).max(p[2]);
        let mn = p[0].min(p[1]).min(p[2]);
        if mx >= v_min {
            let s = if mx == 0 {
                0
            } else {
                (u32::from(mx - mn) * 255 / u32::from(mx)) as u8
            };
            if s <= s_max {
                c += 1;
            }
        }
    }
    c as f64 / n as f64
}

/// CLAHE (contrast-limited adaptive histogram equalisation), OpenCV-like.
pub fn clahe(g: &GrayImage, clip: f32, tiles: u32) -> GrayImage {
    let (w, h) = (g.width(), g.height());
    if w < tiles * 2 || h < tiles * 2 {
        return g.clone();
    }
    let tw = w.div_ceil(tiles);
    let th = h.div_ceil(tiles);
    let mut luts = vec![[0u8; 256]; (tiles * tiles) as usize];
    for ty in 0..tiles {
        for tx in 0..tiles {
            let (x0, y0) = (tx * tw, ty * th);
            let (x1, y1) = ((x0 + tw).min(w), (y0 + th).min(h));
            let mut hist = [0u32; 256];
            for y in y0..y1 {
                for x in x0..x1 {
                    hist[g.get_pixel(x, y)[0] as usize] += 1;
                }
            }
            let area = ((x1 - x0) * (y1 - y0)).max(1);
            let limit = ((clip * area as f32 / 256.0) as u32).max(1);
            let mut excess = 0u32;
            for v in &mut hist {
                if *v > limit {
                    excess += *v - limit;
                    *v = limit;
                }
            }
            let add = excess / 256;
            let rem = (excess % 256) as usize;
            for (i, v) in hist.iter_mut().enumerate() {
                *v += add + u32::from(i < rem);
            }
            let mut acc = 0u32;
            let lut = &mut luts[(ty * tiles + tx) as usize];
            for (i, v) in hist.iter().enumerate() {
                acc += v;
                lut[i] = ((acc as f32 * 255.0 / area as f32).round()).min(255.0) as u8;
            }
        }
    }
    let mut out = GrayImage::new(w, h);
    let t = tiles as f32;
    for y in 0..h {
        let fy = (y as f32 + 0.5) / th as f32 - 0.5;
        let ty0 = fy.floor().clamp(0.0, t - 1.0) as u32;
        let ty1 = (ty0 + 1).min(tiles - 1);
        let ay = (fy - ty0 as f32).clamp(0.0, 1.0);
        for x in 0..w {
            let fx = (x as f32 + 0.5) / tw as f32 - 0.5;
            let tx0 = fx.floor().clamp(0.0, t - 1.0) as u32;
            let tx1 = (tx0 + 1).min(tiles - 1);
            let ax = (fx - tx0 as f32).clamp(0.0, 1.0);
            let v = g.get_pixel(x, y)[0] as usize;
            let l = |tx: u32, ty: u32| f32::from(luts[(ty * tiles + tx) as usize][v]);
            let top = l(tx0, ty0) * (1.0 - ax) + l(tx1, ty0) * ax;
            let bot = l(tx0, ty1) * (1.0 - ax) + l(tx1, ty1) * ax;
            out.put_pixel(x, y, Luma([(top * (1.0 - ay) + bot * ay).round() as u8]));
        }
    }
    out
}

/// Unsharp mask: 2*img - blur(img, sigma).
pub fn unsharp(img: &RgbImage, sigma: f32) -> RgbImage {
    let blur = imageproc::filter::gaussian_blur_f32(img, sigma);
    let mut out = img.clone();
    for (o, b) in out.pixels_mut().zip(blur.pixels()) {
        for k in 0..3 {
            o[k] = (2 * i32::from(o[k]) - i32::from(b[k])).clamp(0, 255) as u8;
        }
    }
    out
}

/// Warp the quad `src` (TL, TR, BR, BL in `img` coords) to an upright `w` x `h`
/// image. When the quad is much larger than the output, the source region is
/// first downscaled with an area filter (avoids aliasing on 4K captures).
pub fn warp_quad(img: &RgbImage, src: [Pt; 4], w: u32, h: u32) -> Option<RgbImage> {
    if w == 0 || h == 0 || w > 8000 || h > 8000 {
        return None;
    }
    let side = |a: Pt, b: Pt| ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt();
    let sw = side(src[0], src[1]).max(side(src[3], src[2]));
    let sh = side(src[0], src[3]).max(side(src[1], src[2]));
    let ratio = (sw / w as f32).min(sh / h as f32);
    let (mut base, mut quad) = (None, src);
    if ratio > 1.6 {
        // crop the bounding box, shrink it, and warp from the shrunk copy
        let xs = src.iter().map(|p| p.0);
        let ys = src.iter().map(|p| p.1);
        let x0 = xs.clone().fold(f32::MAX, f32::min).max(0.0).floor() as u32;
        let y0 = ys.clone().fold(f32::MAX, f32::min).max(0.0).floor() as u32;
        let x1 = (xs.fold(f32::MIN, f32::max).ceil() as u32 + 2).min(img.width());
        let y1 = (ys.fold(f32::MIN, f32::max).ceil() as u32 + 2).min(img.height());
        if x1 > x0 + 2 && y1 > y0 + 2 {
            let crop = image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image();
            let s = 1.0 / (ratio / 1.2);
            let small = scale_rgb(&crop, s);
            let sx = small.width() as f32 / crop.width() as f32;
            let sy = small.height() as f32 / crop.height() as f32;
            quad = src.map(|p| ((p.0 - x0 as f32) * sx, (p.1 - y0 as f32) * sy));
            base = Some(small);
        }
    }
    let srcimg = base.as_ref().unwrap_or(img);
    let dst = [
        (0.0, 0.0),
        (w as f32, 0.0),
        (w as f32, h as f32),
        (0.0, h as f32),
    ];
    // Projection maps output -> input when built from (dst, src) and applied via warp_into's inverse.
    let proj = Projection::from_control_points(quad, dst)?;
    let mut out = RgbImage::new(w, h);
    warp_into(
        srcimg,
        &proj,
        Interpolation::Bilinear,
        Rgb([255, 255, 255]),
        &mut out,
    );
    Some(out)
}

/// Apply a 3x3 projective matrix (row-major) to a point.
pub fn apply_h(m: &[f32; 9], p: Pt) -> Pt {
    let d = m[6] * p.0 + m[7] * p.1 + m[8];
    (
        (m[0] * p.0 + m[1] * p.1 + m[2]) / d,
        (m[3] * p.0 + m[4] * p.1 + m[5]) / d,
    )
}

/// Otsu threshold level.
pub fn otsu(g: &GrayImage) -> u8 {
    imageproc::contrast::otsu_level(g)
}

/// Connected-component bounding boxes of dark pixels (`< level`): (x, y, w, h, area).
pub fn dark_components(g: &GrayImage, level: u8) -> Vec<(u32, u32, u32, u32, u32)> {
    let bin = GrayImage::from_fn(g.width(), g.height(), |x, y| {
        Luma([if g.get_pixel(x, y)[0] < level { 255 } else { 0 }])
    });
    components(&bin)
}

/// Connected components (8-connectivity) of non-zero pixels: (x, y, w, h, area).
pub fn components(bin: &GrayImage) -> Vec<(u32, u32, u32, u32, u32)> {
    let labels = imageproc::region_labelling::connected_components(
        bin,
        imageproc::region_labelling::Connectivity::Eight,
        Luma([0u8]),
    );
    let mut st: Vec<(u32, u32, u32, u32, u32)> = Vec::new();
    for (x, y, l) in labels.enumerate_pixels() {
        let l = l[0] as usize;
        if l == 0 {
            continue;
        }
        if st.len() < l {
            st.resize(l, (u32::MAX, u32::MAX, 0, 0, 0));
        }
        let s = &mut st[l - 1];
        s.0 = s.0.min(x);
        s.1 = s.1.min(y);
        s.2 = s.2.max(x);
        s.3 = s.3.max(y);
        s.4 += 1;
    }
    st.into_iter()
        .filter(|s| s.4 > 0)
        .map(|(x0, y0, x1, y1, a)| (x0, y0, x1 - x0 + 1, y1 - y0 + 1, a))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clahe_keeps_size_and_stretches() {
        let g = GrayImage::from_fn(64, 64, |x, _| Luma([100 + (x % 20) as u8]));
        let c = clahe(&g, 2.0, 8);
        assert_eq!(c.dimensions(), (64, 64));
        let (mn, mx) = c
            .pixels()
            .fold((255u8, 0u8), |a, p| (a.0.min(p[0]), a.1.max(p[0])));
        assert!(mx - mn > 19);
    }

    #[test]
    fn warp_identity_quad() {
        let img = RgbImage::from_fn(100, 50, |x, _| Rgb([x as u8, 0, 0]));
        let out = warp_quad(
            &img,
            [(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)],
            100,
            50,
        )
        .unwrap();
        assert!((i32::from(out.get_pixel(50, 25)[0]) - 50).abs() <= 1);
    }

    #[test]
    fn components_count() {
        let mut b = GrayImage::new(20, 10);
        b.put_pixel(1, 1, Luma([255]));
        b.put_pixel(2, 2, Luma([255]));
        b.put_pixel(10, 5, Luma([255]));
        assert_eq!(components(&b).len(), 2);
    }
}
