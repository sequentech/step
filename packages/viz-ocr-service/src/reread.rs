// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Letter geometry on the re-read crop: word spacing and Ñ restoration from a
//! real tilde blob (the recogniser's charset has no Ñ).

use crate::imgops::{components, otsu};
use image::{GrayImage, Luma};

/// Letters and tilde-like marks of a binarised single-line crop.
#[derive(Debug, Clone)]
pub struct Geometry {
    /// Median cap height (crop px).
    pub cap_h: f32,
    /// Median cap top.
    pub cap_top: f32,
    /// Letter boxes (x, y, w, h), left to right.
    pub letters: Vec<(f32, f32, f32, f32)>,
    /// Centre x of tilde marks.
    pub marks: Vec<f32>,
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// Letter geometry: dark components split into letters and tilde-like marks.
/// A mark only counts when it is a separate, complete blob (not touching the
/// crop border), wide and flat, just above the cap line, centred over one letter.
pub fn letter_geometry(g: &GrayImage) -> Option<Geometry> {
    let lvl = otsu(g);
    let bin = GrayImage::from_fn(g.width(), g.height(), |x, y| {
        Luma([if g.get_pixel(x, y)[0] <= lvl { 255 } else { 0 }])
    });
    let (bw, bh) = (g.width() as f32, g.height() as f32);
    let comps: Vec<(f32, f32, f32, f32)> = components(&bin)
        .into_iter()
        .filter(|c| c.4 >= 6)
        // drop huge blobs (background / border bleed)
        .filter(|c| (c.3 as f32) < 0.95 * bh)
        .map(|c| (c.0 as f32, c.1 as f32, c.2 as f32, c.3 as f32))
        .collect();
    if comps.is_empty() {
        return None;
    }
    let hmax = comps.iter().map(|c| c.3).fold(0.0, f32::max);
    let big: Vec<_> = comps.iter().filter(|c| c.3 > 0.5 * hmax).collect();
    let cap_h = median(big.iter().map(|c| c.3).collect());
    let cap_top = median(big.iter().map(|c| c.1).collect());
    let mut letters: Vec<_> = comps
        .iter()
        .copied()
        .filter(|c| {
            c.3 > 0.6 * cap_h && c.1 + c.3 > cap_top + 0.5 * cap_h && c.1 > cap_top - 0.5 * cap_h
        })
        .collect();
    letters.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut marks = Vec::new();
    for &(x, y, w, h) in &comps {
        if y <= 1.0 || x <= 1.0 || x + w >= bw - 1.0 {
            continue;
        }
        let gap = cap_top - (y + h);
        if !(-0.05 * cap_h..=0.45 * cap_h).contains(&gap) {
            continue;
        }
        if !((0.10 * cap_h..=0.40 * cap_h).contains(&h)
            && (0.35 * cap_h..=1.2 * cap_h).contains(&w)
            && w >= 1.5 * h)
        {
            continue;
        }
        let cx = x + w / 2.0;
        let under: Vec<_> = letters
            .iter()
            .filter(|l| l.0 + 0.2 * l.2 <= cx && cx <= l.0 + 0.8 * l.2)
            .collect();
        if under.len() == 1 && w <= 1.3 * under[0].2 {
            marks.push(cx);
        }
    }
    Some(Geometry {
        cap_h,
        cap_top,
        letters,
        marks,
    })
}

/// Words = 1 + gaps between letters wider than ~0.45 cap height.
pub fn word_count(g: &Geometry) -> usize {
    let Some(first) = g.letters.first() else {
        return 0;
    };
    let mut right = first.0 + first.2;
    let mut n = 1;
    for l in g.letters.iter().skip(1) {
        if l.0 - right > 0.45 * g.cap_h {
            n += 1;
        }
        right = right.max(l.0 + l.2);
    }
    n
}

/// Insert spaces at wide letter gaps when letters map 1:1 onto the characters.
pub fn insert_spaces(text: &str, g: &Geometry) -> Option<String> {
    let compact: Vec<char> = text.chars().filter(|c| *c != ' ').collect();
    if compact.len() != g.letters.len() || compact.is_empty() {
        return None;
    }
    let mut out = String::new();
    out.push(compact[0]);
    let mut right = g.letters[0].0 + g.letters[0].2;
    for k in 1..g.letters.len() {
        if g.letters[k].0 - right > 0.45 * g.cap_h {
            out.push(' ');
        }
        out.push(compact[k]);
        right = right.max(g.letters[k].0 + g.letters[k].2);
    }
    Some(out)
}

/// Put the tilde back on N only with positive visual evidence. Returns the text
/// and the number of restored letters.
pub fn restore_enye(text: &str, g: &Geometry) -> (String, usize) {
    if g.marks.is_empty() || !text.contains('N') {
        return (text.to_string(), 0);
    }
    let chars: Vec<char> = text.chars().collect();
    let compact: Vec<usize> = chars
        .iter()
        .enumerate()
        .filter(|(_, c)| **c != ' ')
        .map(|(i, _)| i)
        .collect();
    if compact.len() != g.letters.len() {
        return (text.to_string(), 0);
    }
    let mut out = chars.clone();
    let mut fixed = 0;
    for &mx in &g.marks {
        if let Some(k) = g
            .letters
            .iter()
            .position(|l| l.0 + 0.2 * l.2 <= mx && mx <= l.0 + 0.8 * l.2)
        {
            let idx = compact[k];
            if out[idx] == 'N' {
                out[idx] = 'Ñ';
                fixed += 1;
            }
        }
    }
    (out.into_iter().collect(), fixed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geo(letters: &[(f32, f32)], marks: &[f32]) -> Geometry {
        Geometry {
            cap_h: 20.0,
            cap_top: 10.0,
            letters: letters.iter().map(|&(x, w)| (x, 10.0, w, 20.0)).collect(),
            marks: marks.to_vec(),
        }
    }

    #[test]
    fn enye_only_with_mark_over_n() {
        // P E N A
        let g = geo(
            &[(0.0, 14.0), (16.0, 14.0), (32.0, 14.0), (48.0, 14.0)],
            &[39.0],
        );
        assert_eq!(restore_enye("PENA", &g), ("PEÑA".to_string(), 1));
        let g2 = geo(
            &[(0.0, 14.0), (16.0, 14.0), (32.0, 14.0), (48.0, 14.0)],
            &[],
        );
        assert_eq!(restore_enye("PENA", &g2).1, 0);
        // mark over a non-N letter: nothing
        let g3 = geo(
            &[(0.0, 14.0), (16.0, 14.0), (32.0, 14.0), (48.0, 14.0)],
            &[7.0],
        );
        assert_eq!(restore_enye("PENA", &g3).1, 0);
        // letters do not map 1:1: nothing
        assert_eq!(restore_enye("PEN", &g).1, 0);
    }

    #[test]
    fn spaces_from_gaps() {
        let g = geo(
            &[(0.0, 14.0), (16.0, 14.0), (50.0, 14.0), (66.0, 14.0)],
            &[],
        );
        assert_eq!(word_count(&g), 2);
        assert_eq!(insert_spaces("DELE", &g).as_deref(), Some("DE LE"));
    }
}
