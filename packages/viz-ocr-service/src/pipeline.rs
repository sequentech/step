// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Pipeline: decode → quality → MRZ locate (downscaled) → MRZ crop + page
//! rectification from the full-resolution original (MRZ similarity) → MRZ read →
//! page OCR → anchor → re-read (raw + CLAHE) and vote → normalise → tier.
//!
//! Never panics on bad input and never returns an error: anything unreadable is
//! tier C with a reason code. Reasons and logs carry no names, numbers, dates or
//! images.

use crate::anchor::{Anchor, AnchorParams, Decision, Line, PageGeo, Source};
use crate::api::{Distance, FieldOut, ImageOut, PipelineOut, ReadRequest, ReadResponse};
use crate::imgops::{
    clahe, glare_share, gray, laplacian_var, scale_rgb, to_rgb, unsharp, warp_quad, Pt,
};
use crate::mrz::{self, Mrz};
use crate::ocr::{self, DetBox, DetParams, Engine};
use crate::reread;
use crate::text::{fold, key, norm_name, ratio};
use crate::tier::{self, TierInput, TierParams};
use anyhow::Result;
use image::{GrayImage, RgbImage};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

/// Version string reported in responses.
pub const VERSION: &str = concat!("viz-ocr-rs ", env!("CARGO_PKG_VERSION"));

/// ID-3 page size (mm).
const PAGE_W_MM: f32 = 125.0;
/// ID-3 page size (mm).
const PAGE_H_MM: f32 = 88.0;
/// MRZ character pitch (mm).
const MRZ_PITCH_MM: f32 = 2.54;

/// Pipeline configuration (hashed into `config_sha256`).
#[derive(Debug, Clone, serde::Serialize)]
pub struct Config {
    /// Accepted document type.
    pub document_type: &'static str,
    /// Min image side.
    pub min_side: u32,
    /// Max pixels.
    pub max_pixels: u64,
    /// Long side of the working copy used for detection and quality.
    pub work_max_side: u32,
    /// Decoded images with a longer side are downscaled to it right after decode
    /// (memory cap: a 40 MP photo and its rotated copies would not fit the pod).
    pub native_max_side: u32,
    /// Blur threshold (Laplacian variance on the working copy).
    pub blur_min: f64,
    /// Glare: min HSV value.
    pub glare_v_min: u8,
    /// Glare: max HSV saturation.
    pub glare_s_max: u8,
    /// Glare: max image share.
    pub glare_max_share: f64,
    /// Glare: max share on/next to the field.
    pub field_glare_max_share: f64,
    /// MRZ line pairing: max relative width difference.
    pub pair_width_tol: f32,
    /// MRZ crop: line pitch in pixels (text ~32 px high).
    pub mrz_line_px: f32,
    /// Canonical page px/mm (VIZ names ~24 px cap height).
    pub page_ppm: f32,
    /// MRZ ink left offset from the page edge (mm).
    pub mrz_left_mm: f32,
    /// MRZ line-2 ink bottom offset from the page bottom (mm).
    pub mrz_bottom_mm: f32,
    /// Canonical page padding (mm).
    pub pad_mm: f32,
    /// Re-read crop height (px).
    pub reread_height_px: u32,
    /// Min recognition confidence for a page line.
    pub min_line_conf: f32,
    /// Internal deadline (ms); the caller times out at 4 s.
    pub deadline_ms: u64,
    /// MRZ read stage budget (ms): no new variant or run re-read starts after it.
    pub mrz_read_budget_ms: u64,
    /// MRZ locate stage budget (ms, all orientations): no new search pass starts after it.
    pub mrz_locate_budget_ms: u64,
    /// How a frame is read when its MRZ rows read upside down (`VIZ_OCR_UPSIDE_DOWN`).
    pub upside_down: UpsideDown,
    /// Anchor parameters.
    pub anchor: AnchorParams,
    /// Tier thresholds.
    pub tier: TierParams,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            document_type: "philippinePassport",
            min_side: 400,
            max_pixels: 40_000_000,
            work_max_side: 1280,
            native_max_side: 4096,
            blur_min: 60.0,
            glare_v_min: 252,
            glare_s_max: 20,
            glare_max_share: 0.04,
            field_glare_max_share: 0.10,
            pair_width_tol: 0.30,
            mrz_line_px: 56.0,
            page_ppm: 12.0,
            mrz_left_mm: 6.6,
            mrz_bottom_mm: 6.4,
            pad_mm: 2.0,
            reread_height_px: 72,
            min_line_conf: 0.3,
            mrz_read_budget_ms: 1100,
            mrz_locate_budget_ms: 1500,
            deadline_ms: std::env::var("VIZ_OCR_DEADLINE_MS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3500),
            // A bad value stops `init`; here it falls back to the default.
            upside_down: UpsideDown::from_env().unwrap_or_default(),
            anchor: AnchorParams::default(),
            tier: TierParams::default(),
        }
    }
}

/// How a frame is read when its MRZ rows read upside down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpsideDown {
    /// The frame turns 180° and the MRZ search starts again on it, so it reads as the
    /// same photo taken upright.
    #[default]
    SearchAgain,
    /// The band found upside down turns with the frame: one MRZ search less on such
    /// frames, but the crop keeps the detector boxes found upside down.
    KeepBand,
}

impl UpsideDown {
    /// Environment variable that sets it.
    pub const ENV: &'static str = "VIZ_OCR_UPSIDE_DOWN";
    /// Every value, in the order the error message lists them.
    pub const ALL: [Self; 2] = [Self::SearchAgain, Self::KeepBand];

    /// From `VIZ_OCR_UPSIDE_DOWN`; unset or empty is the default.
    ///
    /// # Errors
    /// When the value is not one of [`UpsideDown::ALL`].
    pub fn from_env() -> Result<Self> {
        Self::from_setting(std::env::var(Self::ENV).ok().as_deref())
    }

    /// A setting's value; `None` or blank is the default.
    ///
    /// # Errors
    /// When the value is not one of [`UpsideDown::ALL`].
    pub fn from_setting(v: Option<&str>) -> Result<Self> {
        match v.map(str::trim) {
            None | Some("") => Ok(Self::default()),
            Some(s) => s.parse().map_err(|e| anyhow::anyhow!("{}: {e}", Self::ENV)),
        }
    }
}

impl std::fmt::Display for UpsideDown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SearchAgain => "search_again",
            Self::KeepBand => "keep_band",
        })
    }
}

impl std::str::FromStr for UpsideDown {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let s = s.trim();
        Self::ALL
            .into_iter()
            .find(|v| v.to_string().eq_ignore_ascii_case(s))
            .ok_or_else(|| {
                let all: Vec<String> = Self::ALL.iter().map(ToString::to_string).collect();
                anyhow::anyhow!("unknown value {s:?}, expected one of: {}", all.join(", "))
            })
    }
}

static CONFIG_SHA: OnceLock<String> = OnceLock::new();

fn models_dir() -> PathBuf {
    if let Ok(d) = std::env::var("VIZ_OCR_MODELS") {
        return PathBuf::from(d);
    }
    let baked = PathBuf::from("/opt/viz-ocr/models");
    if baked.join("det.onnx").exists() {
        return baked;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("models")
}

fn env_usize(k: &str, d: usize) -> usize {
    std::env::var(k)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(d)
}

/// Load the models into the engine pool (`VIZ_OCR_WORKERS`, default 1;
/// `VIZ_OCR_SPARE` spare engines for the parallel page OCR, default one per worker,
/// 0 reads sequentially; `VIZ_OCR_THREADS` intra-op threads, default 2) and hash
/// config + models. `VIZ_OCR_UPSIDE_DOWN` is checked first: `search_again` (default) or
/// `keep_band`, see [`UpsideDown`].
///
/// # Errors
/// When `VIZ_OCR_UPSIDE_DOWN` has an unknown value, or the models cannot be loaded.
pub fn init() -> Result<()> {
    UpsideDown::from_env()?;
    let dir = models_dir();
    ocr::init(
        &dir,
        env_usize("VIZ_OCR_WORKERS", 1),
        env_usize("VIZ_OCR_SPARE", env_usize("VIZ_OCR_WORKERS", 1)),
        env_usize("VIZ_OCR_THREADS", 2),
    )?;
    let mut h = Sha256::new();
    h.update(serde_json::to_vec(&Config::default())?);
    for f in ["det.onnx", "rec.onnx"] {
        h.update(std::fs::read(dir.join(f))?);
    }
    let _ = CONFIG_SHA.set(format!("{:x}", h.finalize()));
    Ok(())
}

/// Developer trace (feature `debug-trace`, synthetic fixtures only).
macro_rules! trace {
    ($($t:tt)*) => {
        #[cfg(feature = "debug-trace")]
        eprintln!($($t)*);
    };
}

/// Per-request state.
struct Ctx {
    cfg: Config,
    t0: Instant,
    reasons: Vec<String>,
    timings: BTreeMap<String, u64>,
    width: u32,
    height: u32,
}

impl Ctx {
    fn lap(&mut self, name: &str, since: Instant) {
        self.timings
            .insert(name.into(), since.elapsed().as_millis() as u64);
    }
    fn late(&self) -> bool {
        self.t0.elapsed().as_millis() as u64 > self.cfg.deadline_ms
    }
    fn reason(&mut self, r: &str) {
        if !self.reasons.iter().any(|x| x == r) {
            self.reasons.push(r.into());
        }
    }
}

/// MRZ band geometry in native pixels.
#[derive(Debug, Clone, Copy)]
struct Frame {
    /// Unit vector along the MRZ lines.
    u: Pt,
    /// Unit normal (downwards).
    v: Pt,
}

/// Mapping between canonical page mm and native pixels (similarity).
#[derive(Debug, Clone, Copy)]
struct PageMap {
    frame: Frame,
    /// Native point of (mrz_left_mm, PAGE_H_MM - mrz_bottom_mm).
    origin: Pt,
    /// Native px per mm.
    ppm: f32,
    mrz_left_mm: f32,
    mrz_bottom_y_mm: f32,
}

impl PageMap {
    fn native(&self, x_mm: f32, y_mm: f32) -> Pt {
        let dx = (x_mm - self.mrz_left_mm) * self.ppm;
        let dy = (y_mm - self.mrz_bottom_y_mm) * self.ppm;
        (
            self.origin.0 + dx * self.frame.u.0 + dy * self.frame.v.0,
            self.origin.1 + dx * self.frame.u.1 + dy * self.frame.v.1,
        )
    }
}

/// Run on decoded request bytes.
pub fn run(req: &ReadRequest, bytes: &[u8]) -> ReadResponse {
    run_with(Config::default(), req, bytes)
}

/// [`run`] with a given configuration (tests and tools).
pub fn run_with(cfg: Config, req: &ReadRequest, bytes: &[u8]) -> ReadResponse {
    let mut ctx = Ctx {
        cfg,
        t0: Instant::now(),
        reasons: Vec::new(),
        timings: BTreeMap::new(),
        width: 0,
        height: 0,
    };
    let mut out = Outcome::default();
    if req
        .document_type
        .as_deref()
        .is_some_and(|d| d != ctx.cfg.document_type)
    {
        ctx.reason("not_applicable");
    } else {
        match ocr::with_engine(|eng| Ok(process(&mut ctx, eng, req, bytes))) {
            Ok(o) => out = o,
            Err(_) => ctx.reason("ocr_unavailable"),
        }
    }
    finish(ctx, out)
}

/// A tier-C response with one reason.
pub fn run_failed(_req: &ReadRequest, reason: &str) -> ReadResponse {
    let mut ctx = Ctx {
        cfg: Config::default(),
        t0: Instant::now(),
        reasons: Vec::new(),
        timings: BTreeMap::new(),
        width: 0,
        height: 0,
    };
    ctx.reason(reason);
    finish(ctx, Outcome::default())
}

/// What the stages produced.
#[derive(Debug, Default)]
struct Outcome {
    tier: Option<char>,
    field: Option<FieldOut>,
    surname_distance: Option<usize>,
    given_distance: Option<usize>,
    cap_height_px: Option<f64>,
}

fn finish(mut ctx: Ctx, o: Outcome) -> ReadResponse {
    let mut fields = BTreeMap::new();
    fields.insert(
        "middle_name".to_string(),
        o.field.unwrap_or_else(FieldOut::uncertain),
    );
    let mut calibration = BTreeMap::new();
    calibration.insert(
        "surname".into(),
        Distance {
            distance: o.surname_distance,
        },
    );
    calibration.insert(
        "given_names".into(),
        Distance {
            distance: o.given_distance,
        },
    );
    ctx.timings
        .insert("total".into(), ctx.t0.elapsed().as_millis() as u64);
    ReadResponse {
        tier: o.tier.unwrap_or('C').to_string(),
        reasons: ctx.reasons,
        fields,
        calibration,
        image: ImageOut {
            cap_height_px: o.cap_height_px.map(|c| (c * 10.0).round() / 10.0),
            width: ctx.width,
            height: ctx.height,
        },
        timings_ms: ctx.timings,
        pipeline: PipelineOut {
            version: VERSION.into(),
            config_sha256: CONFIG_SHA.get().cloned().unwrap_or_default(),
        },
    }
}

fn decode(ctx: &mut Ctx, bytes: &[u8]) -> Option<RgbImage> {
    use image::ImageDecoder;
    let cur = std::io::Cursor::new(bytes);
    let reader = image::ImageReader::new(cur).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(512 * 1024 * 1024);
    let mut dec = reader.into_decoder().ok()?;
    dec.set_limits(limits).ok()?;
    let orientation = dec.orientation().ok();
    let (w, h) = dec.dimensions();
    if u64::from(w) * u64::from(h) > ctx.cfg.max_pixels {
        ctx.reason("image_too_large");
        return None;
    }
    // Downscale before the orientation fix so the full-size buffer is never copied.
    let full = image::DynamicImage::from_decoder(dec).ok()?.into_rgb8();
    let mut img = image::DynamicImage::ImageRgb8(cap_side(full, ctx.cfg.native_max_side));
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Some(img.into_rgb8())
}

/// Downscale (area average, aspect kept) so the longer side is at most `max_side`.
/// Consumes the input so the full-size buffer is freed as soon as possible. The
/// page is later warped to a fixed px/mm, so the OCR resolution does not depend on it.
pub fn cap_side(img: RgbImage, max_side: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    let long = w.max(h);
    if long <= max_side {
        return img;
    }
    let s = f64::from(max_side) / f64::from(long);
    let nw = ((f64::from(w) * s).round() as u32).clamp(1, max_side);
    let nh = ((f64::from(h) * s).round() as u32).clamp(1, max_side);
    image::imageops::thumbnail(&img, nw, nh)
}

/// Reason token for an uncertain middle name: `middle_uncertain_<why>`, restricted to
/// the Keycloak client's reason pattern `[a-z0-9_]{1,40}` (it drops anything else).
pub fn middle_uncertain_reason(why: &str) -> String {
    let mut t = String::from("middle_uncertain");
    let why: String = why
        .chars()
        .map(|c| c.to_ascii_lowercase())
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let why = why.trim_matches('_');
    if !why.is_empty() {
        t.push('_');
        t.push_str(why);
    }
    t.truncate(REASON_MAX);
    t.trim_end_matches('_').to_string()
}

/// Max reason token length the Keycloak client accepts.
pub const REASON_MAX: usize = 40;

fn process(ctx: &mut Ctx, eng: &mut Engine, req: &ReadRequest, bytes: &[u8]) -> Outcome {
    let t = Instant::now();
    let Some(mut native) = decode(ctx, bytes) else {
        ctx.reason("decode_failed");
        return Outcome::default();
    };
    ctx.width = native.width();
    ctx.height = native.height();
    if native.width().min(native.height()) < ctx.cfg.min_side {
        ctx.reason("image_too_small");
        return Outcome::default();
    }
    ctx.lap("decode", t);

    // Working copy (detection + quality).
    let t = Instant::now();
    let ws = (ctx.cfg.work_max_side as f32 / native.width().max(native.height()) as f32).min(1.0);
    let mut work = working_copy(&native, ws);
    let blur = laplacian_var(&gray(&work));
    let glare = glare_share(&work, ctx.cfg.glare_v_min, ctx.cfg.glare_s_max);
    if blur < ctx.cfg.blur_min {
        ctx.reason("quality_blurry");
    }
    let page_glare = glare > ctx.cfg.glare_max_share;
    if page_glare {
        ctx.reason("quality_glare");
    }
    ctx.lap("quality", t);

    // MRZ locate at 0 / 90cw / 90ccw (180 is decided from the MRZ rows).
    let t = Instant::now();
    let until = t + std::time::Duration::from_millis(ctx.cfg.mrz_locate_budget_ms);
    let Some(mut loc) = locate(ctx, eng, &work, &native, until) else {
        ctx.lap("mrz_locate", t);
        ctx.reason("mrz_not_found");
        return Outcome::default();
    };
    if let Some((w, n)) = loc.quarter.take() {
        work = w;
        native = n;
    }
    // Upright, the MRZ read reuses the row reads. Upside down, the frame turns; then either
    // the search starts again on it, as on a photo taken upright, or the band found upside
    // down turns with it (also when the new search finds nothing or reads upside down too).
    let mut searched_again = false;
    let (geo, rows) = if loc.facing == Facing::Upright {
        (loc.geo, Some(loc.rows))
    } else {
        let (ww, wh) = (work.width() as f32, work.height() as f32);
        let f = native.width() as f32 / ww;
        native = image::imageops::rotate180(&native);
        let again = match ctx.cfg.upside_down {
            UpsideDown::SearchAgain => {
                searched_again = true;
                // A working copy made again from the turned original, as from a photo taken
                // upright: the old copy turned would not have the same pixels, since the
                // downscale groups pixels from the top left corner.
                search_again(ctx, eng, &working_copy(&native, ws), &native)
            }
            UpsideDown::KeepBand => None,
        };
        match again {
            Some(mut l) => {
                if let Some((_, n)) = l.quarter.take() {
                    native = n;
                }
                (l.geo, Some(l.rows))
            }
            None => {
                let Some((_, g)) = settle(ctx, &native, loc.band.turned(ww, wh), f) else {
                    ctx.lap("mrz_locate", t);
                    ctx.reason("mrz_not_found");
                    return Outcome::default();
                };
                (g, None)
            }
        }
    };
    ctx.lap("mrz_locate", t);

    // Canonical page from the full-resolution original.
    let t = Instant::now();
    let p = ctx.cfg.page_ppm;
    let pad = ctx.cfg.pad_mm;
    let pm = geo.map;
    let quad = [
        pm.native(-pad, -pad),
        pm.native(PAGE_W_MM + pad, -pad),
        pm.native(PAGE_W_MM + pad, PAGE_H_MM + pad),
        pm.native(-pad, PAGE_H_MM + pad),
    ];
    let pw = ((PAGE_W_MM + 2.0 * pad) * p).round() as u32;
    let ph = ((PAGE_H_MM + 2.0 * pad) * p).round() as u32;
    let Some(page) = warp_quad(&native, quad, pw, ph) else {
        ctx.reason("rectify_failed");
        return Outcome::default();
    };
    ctx.lap("rectify", t);

    // MRZ read (line 2 by check digits; line 1 chosen later by filler noise) and the page
    // OCR (VIZ only: lines above the MRZ) are independent: the page OCR runs on a spare
    // engine in a second thread when one is free, else after the MRZ read.
    let mrz_top_px = (geo.mrz_top_mm + pad) * p;
    let (read_until, hard_until) = read_window(&ctx.cfg, ctx.t0, Instant::now(), searched_again);
    let (mrz_res, side) = std::thread::scope(|s| {
        let c: &Ctx = ctx;
        let page_ref = &page;
        let h = s.spawn(move || {
            let t = Instant::now();
            ocr::try_with_spare(|e| page_ocr(c, e, page_ref, mrz_top_px - p))
                .map(|l| (l, t.elapsed().as_millis() as u64))
        });
        let t = Instant::now();
        let r = read_mrz(eng, &geo, rows, read_until, hard_until);
        let r_ms = t.elapsed().as_millis() as u64;
        ((r, r_ms), h.join().ok().flatten())
    });
    let ((mut mrz, line1s), read_ms) = mrz_res;
    ctx.timings.insert("mrz_read".into(), read_ms);
    trace!(
        "mrz best {:?} line1s {:?} ppm {:.2} top {:.1}",
        mrz.as_ref().map(|m| (&m.raw_lines, m.checks.count())),
        line1s,
        geo.map.ppm,
        geo.mrz_top_mm
    );
    if ctx.late() {
        ctx.reason("timeout");
        return Outcome::default();
    }
    let lines = match side {
        Some((l, ms)) => {
            ctx.timings.insert("ocr".into(), ms);
            l
        }
        None => {
            let t = Instant::now();
            let l = page_ocr(ctx, eng, &page, mrz_top_px - p);
            ctx.lap("ocr", t);
            l
        }
    };

    if let Some(m) = &mut mrz {
        // Pick line 1 separately: plausible first (a name in it), then lowest filler noise
        // plus letters dropped against another clean read (Python `_dropped`),
        // ties by agreement with the VIZ.
        let texts: Vec<String> = lines.iter().map(|l| key(&l.text)).collect();
        let nat = m.nationality.clone();
        let score = |l1: &str| {
            (
                !mrz::line1_plausible(l1),
                !mrz::line1_header_ok(l1, &nat),
                mrz::line1_noise(l1) + mrz::dropped(l1, &line1s),
                -(printed_agreement(l1, &texts) as i64),
            )
        };
        if let Some(best) = line1s.iter().min_by_key(|l| score(l)) {
            if score(best) < score(&m.raw_lines[0]) {
                let l2 = m.raw_lines[1].clone();
                *m = mrz::parse_td3(best, &l2);
            }
        }
        if !m.checks.all() {
            ctx.reason("mrz_check_digits");
        }
    } else {
        ctx.reason("mrz_unreadable");
    }
    let mrz = mrz.unwrap_or_default();

    // Anchor.
    let t = Instant::now();
    let page_gray = gray(&page);
    let ap = ctx.cfg.anchor.clone();
    let anchor = Anchor {
        p: &ap,
        geo: PageGeo {
            ppm: p,
            pad: pad * p,
            mrz_top_mm: Some(geo.mrz_top_mm),
        },
    };
    let ink = |label: &Line, lines: &[Line]| ink_under(&page_gray, label, lines, p, &ap);
    let d = anchor.run(&lines, &mrz, &ink);
    trace!(
        "diag anchor present {:?} why {} sur_d {:?} giv_d {:?} names_from_viz {} checks {} sur_len {} giv_len {}",
        d.present,
        d.why,
        d.surname_distance,
        d.given_distance,
        d.names_from_viz,
        mrz.checks.count(),
        mrz.surname.chars().count(),
        mrz.given_names.chars().count()
    );
    #[cfg(feature = "debug-trace")]
    for l in &lines {
        trace!(
            "line {:?} conf {:.2} at ({:.1},{:.1}) mm",
            l.text,
            l.conf,
            l.x / p - pad,
            l.y / p - pad
        );
    }
    trace!(
        "decision present {:?} src {:?} why {} line {:?} d=({:?},{:?})",
        d.present,
        d.source,
        d.why,
        d.line.as_ref().map(|l| &l.text),
        d.surname_distance,
        d.given_distance
    );
    ctx.lap("anchor", t);
    let mut out = Outcome {
        surname_distance: d.surname_distance,
        given_distance: d.given_distance,
        ..Default::default()
    };
    if d.source == Source::NotApplicable {
        ctx.reason("not_applicable");
        out.tier = Some('C');
        return out;
    }
    if d.present.is_none() {
        ctx.reason(&middle_uncertain_reason(d.why));
    }

    // Re-read and vote.
    let t = Instant::now();
    let mut ti = TierInput {
        present: d.present,
        surname_distance: d.surname_distance,
        given_distance: d.given_distance,
        checks_ok: mrz.checks.all(),
        expect_ok: expect_ok(req, &mrz),
        expect_names_ok: expect_names_ok(req, &mrz),
        names_from_viz: d.names_from_viz,
        glare: page_glare,
        ..Default::default()
    };
    let field = match d.present {
        Some(true) => match reread_middle(ctx, eng, &native, &page, &pm, &d, &mut ti) {
            Some(f) => Some(f),
            None => {
                ti.present = None;
                ctx.reason("reread_unreadable");
                None
            }
        },
        Some(false) => {
            if let Some(g) = label_glare(ctx, &page, &d, &lines) {
                ti.glare |= g;
            }
            let conf = if ti.checks_ok { 0.95 } else { 0.5 };
            Some(FieldOut {
                value: Some(String::new()),
                folded: Some(String::new()),
                present: Some(false),
                confidence: conf,
            })
        }
        None => None,
    };
    ctx.lap("reread", t);
    if ctx.late() {
        ctx.reason("timeout");
        return out;
    }
    out.cap_height_px = ti.cap_height_px;
    let tier = tier::decide(&ti, &ctx.cfg.tier, &mut ctx.reasons);
    out.tier = Some(tier);
    out.field = if ti.present.is_none() {
        Some(FieldOut::uncertain())
    } else {
        field
    };
    out
}

/// The working copy of an original (detection and quality): scaled by `ws` when below 1.
fn working_copy(native: &RgbImage, ws: f32) -> RgbImage {
    if ws < 1.0 {
        scale_rgb(native, ws)
    } else {
        native.clone()
    }
}

/// An MRZ band found on a frame, and which way up its rows read.
struct Located {
    /// The working copy and the original turned a quarter, when the band was found there.
    quarter: Option<(RgbImage, RgbImage)>,
    band: Band,
    geo: MrzGeo,
    facing: Facing,
    /// Both rows read as taken (line 1, line 2).
    rows: [ocr::Rec; 2],
}

/// MRZ locate on a frame: the finders at 0 / 90cw / 90ccw (no step starts after `until` or
/// the deadline), the second look at a halved band, the one-line shift, and which way up
/// the rows read. None: no band whose MRZ geometry can be measured.
fn locate(
    ctx: &Ctx,
    eng: &mut Engine,
    work: &RgbImage,
    native: &RgbImage,
    until: Instant,
) -> Option<Located> {
    let mut found = None;
    // Turned copies, made when a step first needs them and dropped after the last step at
    // that rotation.
    let mut copies = std::collections::HashMap::new();
    let mut steps = search_steps();
    let mut level0 = None;
    while let Some((q, finder)) = steps.pop_front() {
        copies.retain(|k, _| *k == q || steps.iter().any(|s| s.0 == *k));
        let (w, n) = match q {
            Quarter::None => (work, native),
            Quarter::Cw | Quarter::Ccw => {
                let (w, n) = copies.entry(q).or_insert_with(|| q.turn(work, native));
                (&*w, &*n)
            }
        };
        let (band, level) = find(ctx, eng, w, n, finder);
        if let Some(b) = band {
            found = Some((q, b));
            break;
        }
        if finder == FINDERS[0] {
            trace!("diag locate level {q:?} {level}");
            match q {
                Quarter::None => {
                    level0 = Some(level);
                    if level < LEVEL_LINES_MIN {
                        quarter_turn_next(&mut steps);
                    }
                }
                Quarter::Cw if level0.is_some_and(|l| level > l) => turned_first(&mut steps),
                Quarter::Cw | Quarter::Ccw => {}
            }
        }
        if ctx.late() || Instant::now() > until {
            break;
        }
    }
    let (q, band) = found?;
    let quarter = copies.remove(&q);
    drop(copies);
    let (work, native) = quarter.as_ref().map_or((work, native), |(w, n)| (w, n));
    let band = unhalve(ctx, eng, work, native, band);
    let f = native.width() as f32 / work.width() as f32;
    let (band, geo) = settle(ctx, native, band, f)?;
    let (facing, rows) = facing(eng, &geo);
    Some(Located {
        quarter,
        band,
        geo,
        facing,
        rows,
    })
}

/// Time the stages after the MRZ locate take (the MRZ read budget, then rectify, anchor
/// and re-read, with a margin). The search on a frame turned upright starts no step later
/// than this before the deadline.
const SEARCH_AGAIN_RESERVE_MS: u64 = 1600;

/// Last moment a step of the search on the frame turned upright may start: the locate
/// budget from `now`, kept `SEARCH_AGAIN_RESERVE_MS` clear of the deadline. None when no
/// time is left.
fn search_again_until(cfg: &Config, t0: Instant, now: Instant) -> Option<Instant> {
    let by_budget = now + std::time::Duration::from_millis(cfg.mrz_locate_budget_ms);
    let by_deadline = t0
        + std::time::Duration::from_millis(cfg.deadline_ms.saturating_sub(SEARCH_AGAIN_RESERVE_MS));
    let until = by_budget.min(by_deadline);
    (until > now).then_some(until)
}

/// Time the MRZ read of a frame searched again keeps clear of the deadline: the overrun of
/// its last variant, then the re-read and the tier. Started late, the read would otherwise
/// run into the deadline and the frame end as a timeout.
const SEARCH_AGAIN_READ_TAIL_MS: u64 = 400;

/// The MRZ read's budget end and hard end (the limit of the line 1 rescue). Both end
/// `SEARCH_AGAIN_READ_TAIL_MS` before the deadline on a frame searched again; any other
/// frame gets the read budget from `now` and the deadline.
fn read_window(
    cfg: &Config,
    t0: Instant,
    now: Instant,
    searched_again: bool,
) -> (Instant, Instant) {
    let until = now + std::time::Duration::from_millis(cfg.mrz_read_budget_ms);
    let hard = t0 + std::time::Duration::from_millis(cfg.deadline_ms);
    if !searched_again {
        return (until, hard);
    }
    let cap = t0
        + std::time::Duration::from_millis(
            cfg.deadline_ms.saturating_sub(SEARCH_AGAIN_READ_TAIL_MS),
        );
    (until.min(cap), cap)
}

/// The frame turned upright, searched from the start as a photo taken upright is (lap
/// `mrz_relocate`). None when no time is left, nothing is found, or the rows read upside
/// down here too.
fn search_again(
    ctx: &mut Ctx,
    eng: &mut Engine,
    work: &RgbImage,
    native: &RgbImage,
) -> Option<Located> {
    let t = Instant::now();
    let until = search_again_until(&ctx.cfg, ctx.t0, t)?;
    let found = locate(ctx, eng, work, native, until).filter(|l| l.facing == Facing::Upright);
    trace!("diag search again found {}", found.is_some());
    ctx.lap("mrz_relocate", t);
    found
}

/// How the two lines of a band were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lines {
    /// Two text-line boxes.
    Paired,
    /// One box holding both lines, cut in half.
    Halved,
}

/// Two MRZ lines found by the detector on the working copy.
#[derive(Debug, Clone)]
struct Band {
    l1: DetBox,
    l2: DetBox,
    lines: Lines,
}

impl Band {
    /// Both lines moved by (dx, dy).
    fn shifted(&self, dx: f32, dy: f32) -> Self {
        let mv = |b: &DetBox| {
            let mut d = b.clone();
            d.cx += dx;
            d.cy += dy;
            for q in &mut d.quad {
                q.0 += dx;
                q.1 += dy;
            }
            d
        };
        Self {
            l1: mv(&self.l1),
            l2: mv(&self.l2),
            lines: self.lines,
        }
    }

    /// The same two lines in the working copy turned 180° (`w` x `h`): the lower line
    /// becomes line 1, and each box keeps its angle with its corners in reading order.
    fn turned(&self, w: f32, h: f32) -> Self {
        let turn = |b: &DetBox| {
            let p = |q: (f32, f32)| (w - q.0, h - q.1);
            let mut d = b.clone();
            d.cx = w - b.cx;
            d.cy = h - b.cy;
            d.quad = [p(b.quad[2]), p(b.quad[3]), p(b.quad[0]), p(b.quad[1])];
            d
        };
        Self {
            l1: turn(&self.l2),
            l2: turn(&self.l1),
            lines: self.lines,
        }
    }
}

/// Detector input size for the second look at a halved band.
const TURNED_DET_SIDE: u32 = 1280;

/// A band cut from one merged box is often off (half a line out, or the box was another
/// text block). The detector sees the working copy turned 180° differently: two separate
/// lines found there, mapped back, replace the halved band.
fn unhalve(ctx: &Ctx, eng: &mut Engine, work: &RgbImage, native: &RgbImage, band: Band) -> Band {
    if band.lines == Lines::Paired || ctx.late() {
        return band;
    }
    let f = native.width() as f32 / work.width() as f32;
    let (w, h) = (work.width() as f32, work.height() as f32);
    let turned = image::imageops::rotate180(work);
    let paired = pair(ctx, &turned, detect_at(eng, &turned, TURNED_DET_SIDE))
        .filter(|b| b.lines == Lines::Paired)
        .map(|b| b.turned(w, h))
        .filter(|b| mrz_geometry(ctx, native, b, f).is_some());
    match paired {
        Some(b) => {
            trace!("diag unhalved band");
            b
        }
        None => band,
    }
}

/// MRZ geometry of a band. Off by one line (one row blank: the pair was line 1 + the
/// margin above, or line 2 + the margin below, typically from a merged detector box):
/// the band moves one line pitch (towards the blank row first, then the other way) and
/// the first band with ink in both rows is kept, before the orientation check and the
/// page mapping use it.
fn settle(ctx: &Ctx, native: &RgbImage, band: Band, f: f32) -> Option<(Band, MrzGeo)> {
    let geo = mrz_geometry(ctx, native, &band, f)?;
    let balanced = |g: &MrzGeo| g.ink.0.min(g.ink.1) * 6 >= g.ink.0.max(g.ink.1);
    if balanced(&geo) {
        return Some((band, geo));
    }
    let (dx, dy) = (band.l2.cx - band.l1.cx, band.l2.cy - band.l1.cy);
    let first = if geo.ink.0 < geo.ink.1 { 1.0 } else { -1.0 };
    for dir in [first, -first] {
        let sb = band.shifted(dir * dx, dir * dy);
        if let Some(g) = mrz_geometry(ctx, native, &sb, f).filter(balanced) {
            trace!("diag shifted band {dir}");
            return Some((sb, g));
        }
    }
    Some((band, geo))
}

/// A quarter turn tried by the MRZ search (clockwise).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Quarter {
    None,
    Cw,
    Ccw,
}

impl Quarter {
    /// The working copy and the original turned (`None` is not turned).
    fn turn(self, work: &RgbImage, native: &RgbImage) -> (RgbImage, RgbImage) {
        match self {
            Quarter::Cw => (
                image::imageops::rotate90(work),
                image::imageops::rotate90(native),
            ),
            Quarter::Ccw => (
                image::imageops::rotate270(work),
                image::imageops::rotate270(native),
            ),
            Quarter::None => (work.clone(), native.clone()),
        }
    }
}

/// One MRZ finder on the working copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finder {
    /// The text detector at this input size.
    Det(u32),
    /// The Python reference's morphological line finder (blackhat + Scharr-x) at this
    /// working width.
    Morph(u32),
}

/// Finder order at one rotation: the detector at the working size, then smaller (a very
/// close shot), then the morphological finder at working widths 1000 / 1600 / 700
/// (Python `retry_work_widths`: small passport in a large frame, or a very close shot).
/// The detector at 1600 (the working copy upscaled) never found an MRZ the other finders
/// missed, on the real captures as taken or turned, and cost ~175 ms each time.
const FINDERS: [Finder; 5] = [
    Finder::Det(1280),
    Finder::Det(736),
    Finder::Morph(1000),
    Finder::Morph(1600),
    Finder::Morph(700),
];

/// Max pixels the morphological finder works on: 1600 wide, a portrait frame is ~4.5 MP
/// and one pass took 1.3 s, well past the locate budget.
const MORPH_MAX_PIXELS: u64 = 2_000_000;

/// The MRZ search steps: every finder at each rotation, one rotation after the other.
fn search_steps() -> std::collections::VecDeque<(Quarter, Finder)> {
    [Quarter::None, Quarter::Cw, Quarter::Ccw]
        .into_iter()
        .flat_map(|q| FINDERS.into_iter().map(move |f| (q, f)))
        .collect()
}

/// Little level text at the first detector size: the frame is likely turned a quarter,
/// so the first finder runs a quarter turn clockwise next, before the slower finders at
/// the current rotation spend the budget. That one turn levels the text either way: a
/// page turned a quarter the other way ends up upside down, which the MRZ rows settle.
/// The other steps keep their order.
fn quarter_turn_next(steps: &mut std::collections::VecDeque<(Quarter, Finder)>) {
    let step = (Quarter::Cw, FINDERS[0]);
    if let Some(i) = steps.iter().position(|s| *s == step) {
        steps.remove(i);
        steps.push_front(step);
    }
}

/// More level text a quarter turn clockwise than as taken: the remaining finders run at
/// the quarter turns before the ones as taken. The order within each rotation stays.
fn turned_first(steps: &mut std::collections::VecDeque<(Quarter, Finder)>) {
    let (turned, taken): (Vec<_>, Vec<_>) = steps.drain(..).partition(|s| s.0 != Quarter::None);
    steps.extend(turned);
    steps.extend(taken);
}

/// Level text lines (long side at least 3x the short side) found at the first detector
/// size below which a frame with no MRZ counts as turned a quarter. The detector keeps
/// only boxes within 45° of level, so a page turned a quarter leaves few.
const LEVEL_LINES_MIN: usize = 6;

/// One finder's MRZ pair (boxes in working-copy coordinates), and the number of level
/// text lines it saw. A pair only counts when the MRZ geometry (ink extents, px/mm) can
/// be measured from it; otherwise the next finder is tried (a wrong detector pair used
/// to end the search with `mrz_not_found`).
fn find(
    ctx: &Ctx,
    eng: &mut Engine,
    work: &RgbImage,
    native: &RgbImage,
    finder: Finder,
) -> (Option<Band>, usize) {
    let f = native.width() as f32 / work.width() as f32;
    let boxes = match finder {
        Finder::Det(max_side) => detect_at(eng, work, max_side),
        Finder::Morph(ww) => {
            let hh = u64::from(work.height()) * u64::from(ww) / u64::from(work.width().max(1));
            if u64::from(ww) * hh > MORPH_MAX_PIXELS {
                return (None, 0);
            }
            crate::morph::lines(work, ww)
        }
    };
    let level = boxes.iter().filter(|b| b.w >= 3.0 * b.h).count();
    let band = pair(ctx, work, boxes).filter(|b| mrz_geometry(ctx, native, b, f).is_some());
    #[cfg(feature = "debug-trace")]
    if let Some(b) = &band {
        trace!(
            "diag locate {finder:?} l1 ({:.0},{:.0}) w {:.0} h {:.0} | l2 ({:.0},{:.0}) w {:.0} h {:.0} | work {}x{}",
            b.l1.cx, b.l1.cy, b.l1.w, b.l1.h, b.l2.cx, b.l2.cy, b.l2.w, b.l2.h, work.width(), work.height()
        );
    }
    (band, level)
}

/// Join detector fragments on the same text line (an MRZ line split at a filler run,
/// glare or a fold) so the pair check sees whole lines (Python `merge_collinear`).
fn merge_collinear(mut v: Vec<DetBox>) -> Vec<DetBox> {
    loop {
        let mut hit = None;
        'o: for i in 0..v.len() {
            for j in 0..v.len() {
                let (a, b) = (&v[i], &v[j]);
                if i == j || a.w / a.h < 3.0 || b.w / b.h < 3.0 || (a.angle - b.angle).abs() > 4.0 {
                    continue;
                }
                let h = a.h.max(b.h);
                if a.h.min(b.h) < 0.5 * h {
                    continue;
                }
                let t = a.angle.to_radians();
                let (dx, dy) = (b.cx - a.cx, b.cy - a.cy);
                let along = dx * t.cos() + dy * t.sin();
                let normal = -dx * t.sin() + dy * t.cos();
                let gap = along.abs() - (a.w + b.w) / 2.0;
                if along > 0.0 && normal.abs() <= 0.5 * h && gap <= 2.5 * h {
                    hit = Some((i, j));
                    break 'o;
                }
            }
        }
        let Some((i, j)) = hit else { return v };
        let (a, b) = (v[i].clone(), v[j].clone());
        let t = a.angle.to_radians();
        let (u0, u1) = (t.cos(), t.sin());
        let left = (a.cx - a.w / 2.0 * u0, a.cy - a.w / 2.0 * u1);
        let right = (b.cx + b.w / 2.0 * u0, b.cy + b.w / 2.0 * u1);
        let mut m = a.clone();
        m.cx = (left.0 + right.0) / 2.0;
        m.cy = (left.1 + right.1) / 2.0;
        m.w = ((right.0 - left.0) * u0 + (right.1 - left.1) * u1).max(a.w);
        m.h = a.h.max(b.h);
        let (hx, hy) = (-u1 * m.h / 2.0, u0 * m.h / 2.0);
        let (wx, wy) = (u0 * m.w / 2.0, u1 * m.w / 2.0);
        m.quad = [
            (m.cx - wx - hx, m.cy - wy - hy),
            (m.cx + wx - hx, m.cy + wy - hy),
            (m.cx + wx + hx, m.cy + wy + hy),
            (m.cx - wx + hx, m.cy - wy + hy),
        ];
        let (hi, lo) = (i.max(j), i.min(j));
        v.remove(hi);
        v.remove(lo);
        v.push(m);
    }
}

/// Text-line boxes from the detector at input size `max_side` (none when inference fails).
fn detect_at(eng: &mut Engine, work: &RgbImage, max_side: u32) -> Vec<DetBox> {
    eng.detect(
        work,
        DetParams {
            min_side: 640,
            max_side,
            ..DetParams::default()
        },
    )
    .unwrap_or_default()
}

/// Pair two MRZ lines among text-line boxes (working-copy coordinates).
fn pair(ctx: &Ctx, work: &RgbImage, boxes: Vec<DetBox>) -> Option<Band> {
    // Min line width relative to the full working width, as in the Python reference
    // (min_width_frac 0.3): relative to the short side, VIZ name lines paired as an MRZ.
    let ww = work.width() as f32;
    let boxes = merge_collinear(boxes);
    let lines: Vec<&DetBox> = boxes
        .iter()
        .filter(|b| b.w / b.h >= 10.0 && b.w >= 0.3 * ww)
        .collect();
    let tol = ctx.cfg.pair_width_tol;
    let mut best: Option<(Band, f32)> = None;
    for a in &lines {
        for b in &lines {
            if std::ptr::eq(*a, *b) {
                continue;
            }
            if (a.w - b.w).abs() > tol * a.w.max(b.w) || (a.angle - b.angle).abs() > 4.0 {
                continue;
            }
            let t = a.angle.to_radians();
            let (dxw, dyw) = (b.cx - a.cx, b.cy - a.cy);
            let dy = -dxw * t.sin() + dyw * t.cos();
            // left ends aligned (MRZ lines both start at character 0)
            let la = a.cx - a.w / 2.0 * t.cos();
            let lb = b.cx - b.w / 2.0 * t.cos();
            let lh = a.h.max(b.h);
            if !(0.8 * lh < dy && dy < 4.0 * lh) || (la - lb).abs() > 0.15 * a.w.max(b.w) {
                continue;
            }
            let score = a.w + b.w + 0.1 * (a.cy + b.cy);
            if best.as_ref().is_none_or(|x| score > x.1) {
                best = Some((
                    Band {
                        l1: (*a).clone(),
                        l2: (*b).clone(),
                        lines: Lines::Paired,
                    },
                    score,
                ));
            }
        }
    }
    if let Some((b, _)) = best {
        return Some(b);
    }
    // Both lines merged into one box.
    let merged = boxes
        .iter()
        .filter(|b| (5.0..16.0).contains(&(b.w / b.h)) && b.w >= 0.4 * ww)
        .max_by(|a, b| a.cy.total_cmp(&b.cy))?;
    let t = merged.angle.to_radians();
    let (nx, ny) = (-t.sin(), t.cos());
    let q = merged.h / 4.0;
    let mk = |s: f32| {
        let mut d = merged.clone();
        d.cx += s * q * nx;
        d.cy += s * q * ny;
        d.h = merged.h / 2.0;
        d
    };
    Some(Band {
        l1: mk(-1.0),
        l2: mk(1.0),
        lines: Lines::Halved,
    })
}

/// MRZ crop and the page mapping measured from its ink.
struct MrzGeo {
    crop: RgbImage,
    /// Row split (crop y).
    split: u32,
    map: PageMap,
    mrz_top_mm: f32,
    /// First ink column (crop px): left edge of character 0.
    ink_first: f32,
    /// Character pitch (crop px).
    pitch: f32,
    /// Dark pixels above / below the row split.
    ink: (usize, usize),
}

fn mrz_geometry(ctx: &Ctx, native: &RgbImage, band: &Band, f: f32) -> Option<MrzGeo> {
    let a = ((band.l1.angle + band.l2.angle) / 2.0).to_radians();
    let u = (a.cos(), a.sin());
    let v = (-a.sin(), a.cos());
    let c = (
        (band.l1.cx + band.l2.cx) / 2.0 * f,
        (band.l1.cy + band.l2.cy) / 2.0 * f,
    );
    let spacing = ((band.l2.cx - band.l1.cx) * v.0 + (band.l2.cy - band.l1.cy) * v.1) * f;
    if spacing < 4.0 {
        return None;
    }
    let wn = band.l1.w.max(band.l2.w) * f * 1.04;
    let hn = spacing + 1.3 * (band.l1.h + band.l2.h) / 2.0 * f;
    let s = ctx.cfg.mrz_line_px / spacing;
    let (ow, oh) = ((wn * s).round() as u32, (hn * s).round() as u32);
    let corner = |sx: f32, sy: f32| {
        (
            c.0 + sx * wn / 2.0 * u.0 + sy * hn / 2.0 * v.0,
            c.1 + sx * wn / 2.0 * u.1 + sy * hn / 2.0 * v.1,
        )
    };
    let crop = warp_quad(
        native,
        [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ],
        ow,
        oh,
    )?;
    // Ink extents.
    let g = gray(&crop);
    let lvl = crate::imgops::otsu(&g);
    let (w, h) = (g.width() as usize, g.height() as usize);
    let dark = |x: usize, y: usize| g.get_pixel(x as u32, y as u32)[0] <= lvl;
    let rows: Vec<usize> = (0..h)
        .map(|y| (0..w).filter(|&x| dark(x, y)).count())
        .collect();
    let (lo, hi) = (h * 3 / 10, h * 7 / 10);
    let mut split = lo;
    let mut minv = usize::MAX;
    for (y, r) in rows.iter().enumerate().take(hi).skip(lo) {
        let sm = r
            + rows.get(y.wrapping_sub(1)).copied().unwrap_or(*r)
            + rows.get(y + 1).copied().unwrap_or(*r);
        if sm < minv {
            minv = sm;
            split = y;
        }
    }
    let row_min = (w as f32 * 0.01) as usize;
    let ink_top = rows.iter().position(|&r| r > row_min)?;
    let ink_bottom = rows.iter().rposition(|&r| r > row_min)?;
    let col_min = ((h as f32 * 0.5 * 0.08) as usize).max(2);
    let mut first = usize::MAX;
    let mut last = 0usize;
    for (y0, y1) in [(0, split), (split, h)] {
        let cols: Vec<usize> = (0..w)
            .filter(|&x| (y0..y1).filter(|&y| dark(x, y)).count() > col_min)
            .collect();
        if let (Some(&a), Some(&b)) = (cols.first(), cols.last()) {
            first = first.min(a);
            last = last.max(b);
        }
    }
    if first >= last {
        return None;
    }
    let ink_w = (last - first) as f32;
    let ppm_c = ink_w / 43.6 / MRZ_PITCH_MM;
    let ppm = ppm_c / s;
    if !(3.0..=80.0).contains(&ppm) {
        return None;
    }
    let to_native = |x: f32, y: f32| {
        let (dx, dy) = ((x - ow as f32 / 2.0) / s, (y - oh as f32 / 2.0) / s);
        (c.0 + dx * u.0 + dy * v.0, c.1 + dx * u.1 + dy * v.1)
    };
    let mrz_bottom_y_mm = PAGE_H_MM - ctx.cfg.mrz_bottom_mm;
    let map = PageMap {
        frame: Frame { u, v },
        origin: to_native(first as f32, ink_bottom as f32),
        ppm,
        mrz_left_mm: ctx.cfg.mrz_left_mm,
        mrz_bottom_y_mm,
    };
    let mrz_top_mm = mrz_bottom_y_mm - (ink_bottom - ink_top) as f32 / ppm_c;
    let ink = (rows[..split].iter().sum(), rows[split..].iter().sum());
    trace!(
        "diag geo spacing/h {:.2} h {} split {split} ink_top {ink_top} ink_bottom {ink_bottom} ink {:?}",
        spacing / ((band.l1.h + band.l2.h) / 2.0 * f),
        h,
        ink
    );
    Some(MrzGeo {
        ink,
        crop,
        split: split as u32,
        map,
        mrz_top_mm,
        ink_first: first as f32,
        pitch: ink_w / 43.6,
    })
}

/// Which way up the MRZ crop reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Facing {
    Upright,
    UpsideDown,
}

/// Evidence that a row read is upright text: valid MRZ characters times the read
/// confidence, plus the '<' fillers, minus '>' (a '<' upside down). Read upside down, the
/// MRZ rows come out short, unsure and without a single '<'.
fn upright_score(r: &ocr::Rec) -> f32 {
    let c = mrz::clean(&r.text);
    let n = c.chars().count() as f32;
    let fillers = c.matches('<').count() as f32;
    let turned = r.text.matches('>').count() as f32;
    n * r.conf + fillers - turned
}

/// '<' fillers in the MRZ rows read as taken that settle them as upright. Upside down, a
/// '<' reads as '>' or nothing: no '<' came out of any of the turned real captures.
const UPRIGHT_FILLERS: usize = 3;

/// The MRZ crop's rows (split at the row gap) read as taken and, unless the fillers
/// already settle it, turned 180°: upside down when the turned reads score higher. Both
/// rows count, so a band off by one line (one row of margin) still decides on the row
/// that holds text. Also returns the reads as taken (line 1, line 2), which the MRZ read
/// reuses when the crop is upright.
fn facing(eng: &mut Engine, geo: &MrzGeo) -> (Facing, [ocr::Rec; 2]) {
    let crop = &geo.crop;
    let (w, h) = (crop.width(), crop.height());
    let top = image::imageops::crop_imm(crop, 0, 0, w, geo.split).to_image();
    let bottom = image::imageops::crop_imm(crop, 0, geo.split, w, h - geo.split).to_image();
    let mut read = |img: &RgbImage| eng.recognise(img).unwrap_or_default();
    let taken = [read(&top), read(&bottom)];
    let fillers: usize = taken
        .iter()
        .map(|r| mrz::clean(&r.text).matches('<').count())
        .sum();
    if fillers >= UPRIGHT_FILLERS {
        trace!("diag facing fillers {fillers}");
        return (Facing::Upright, taken);
    }
    let turned = [
        read(&image::imageops::rotate180(&bottom)),
        read(&image::imageops::rotate180(&top)),
    ];
    let score = |rows: &[ocr::Rec; 2]| rows.iter().map(upright_score).sum::<f32>();
    let (s_taken, s_turned) = (score(&taken), score(&turned));
    trace!("diag facing taken {s_taken:.1} turned {s_turned:.1}");
    let f = if s_turned > s_taken {
        Facing::UpsideDown
    } else {
        Facing::Upright
    };
    (f, taken)
}

fn fit44(t: &str, line2: bool) -> String {
    let n = t.chars().count();
    if n == mrz::TD3_LEN {
        return t.to_string();
    }
    let c: Vec<char> = t.chars().collect();
    if line2 && (30..mrz::TD3_LEN).contains(&n) {
        // '<' runs collapsed in the personal-number filler: keep the fixed fields and
        // the two trailing check digits.
        let head: String = c[..28].iter().collect();
        return format!("{head}{}{}{}", "<".repeat(14), c[n - 2], c[n - 1]);
    }
    let mut s: String = c.iter().take(mrz::TD3_LEN).collect();
    while s.chars().count() < mrz::TD3_LEN {
        s.push('<');
    }
    s
}

fn cell_vec(bin: &GrayImage, x0: u32, x1: u32) -> Option<Vec<f32>> {
    if x1 <= x0 + 1 || x1 > bin.width() {
        return None;
    }
    let cell = image::imageops::crop_imm(bin, x0, 0, x1 - x0, bin.height()).to_image();
    let small = image::imageops::resize(&cell, 20, 28, image::imageops::FilterType::Triangle);
    let mut v: Vec<f32> = small.pixels().map(|p| f32::from(p[0])).collect();
    let m = v.iter().sum::<f32>() / v.len() as f32;
    v.iter_mut().for_each(|x| *x -= m);
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n < 1e-6 {
        return None;
    }
    v.iter_mut().for_each(|x| *x /= n);
    Some(v)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Binarised (ink = 255) copy of a row strip.
fn binarise(g: &GrayImage) -> GrayImage {
    let lvl = crate::imgops::otsu(g);
    GrayImage::from_fn(g.width(), g.height(), |x, y| {
        image::Luma([if g.get_pixel(x, y)[0] <= lvl { 255 } else { 0 }])
    })
}

fn pad_white(img: &RgbImage, p: u32) -> RgbImage {
    let mut bg: Vec<[u8; 3]> = img.pixels().map(|q| q.0).collect();
    bg.sort_by_key(|q| u32::from(q[0]) + u32::from(q[1]) + u32::from(q[2]));
    let fill = bg.get(bg.len() * 3 / 4).copied().unwrap_or([255, 255, 255]);
    let mut out = RgbImage::from_pixel(img.width() + 2 * p, img.height() + 2 * p, image::Rgb(fill));
    image::imageops::overlay(&mut out, img, i64::from(p), i64::from(p));
    out
}

/// Recognise a run of `n` non-filler MRZ cells; retry rescalings and keep the
/// first read of length n.
fn read_run(eng: &mut Engine, crop: &RgbImage, n: usize, until: Instant) -> Option<String> {
    let mut first = None;
    for v in 0..4 {
        if v > 0 && Instant::now() > until {
            break;
        }
        let img = match v {
            1 => scale_rgb(crop, 1.5),
            2 => scale_rgb(crop, 0.75),
            3 => unsharp(crop, 2.0),
            _ => crop.clone(),
        };
        let t = mrz::clean(&eng.recognise(&pad_white(&img, 8)).ok()?.text);
        if t.chars().count() == n {
            return Some(t);
        }
        first.get_or_insert(t);
    }
    first
}

/// Fixed-pitch reconstruction: cut each row into 44 cells, mark filler cells by
/// correlation with the '<' glyph (learned from the last cell of line 1, which is
/// filler for any name shorter than the field), and recognise only the
/// non-filler runs. The recogniser is unreliable on long '<' runs read whole.
fn read_by_cells(
    eng: &mut Engine,
    img: &RgbImage,
    geo: &MrzGeo,
    whole: &[String; 2],
    until: Instant,
) -> Option<[String; 2]> {
    let (w, h) = (img.width(), img.height());
    let (f, p) = (geo.ink_first, geo.pitch);
    let rows = [(0, geo.split), (geo.split, h - geo.split)];
    let cx = |i: usize| ((f - 0.2 * p + i as f32 * p).max(0.0) as u32).min(w);
    let mut bins = Vec::new();
    for (y, hh) in rows {
        let strip = image::imageops::crop_imm(img, 0, y, w, hh).to_image();
        bins.push((strip.clone(), binarise(&gray(&strip))));
    }
    let tmpl = cell_vec(&bins[0].1, cx(43), cx(44))?;
    let like = |b: &GrayImage, i: usize| {
        cell_vec(b, cx(i), cx(i + 1)).is_some_and(|v| dot(&v, &tmpl) > 0.6)
    };
    if !whole[0].ends_with("<<<") && (0..43).filter(|&i| like(&bins[0].1, i)).count() < 12 {
        return None;
    }
    let mut out: [String; 2] = [String::new(), String::new()];
    for (r, (strip, bin)) in bins.iter().enumerate() {
        let filler: Vec<bool> = (0..44).map(|i| like(bin, i)).collect();
        let mut chars = vec!['<'; 44];
        let mut i = 0;
        while i < 44 {
            if filler[i] {
                i += 1;
                continue;
            }
            let mut j = i;
            while j < 44 && !filler[j] {
                j += 1;
            }
            let (a, b) = (cx(i), cx(j));
            if b > a + 1 {
                let crop = image::imageops::crop_imm(strip, a, 0, b - a, strip.height()).to_image();
                let t = read_run(eng, &crop, j - i, until).unwrap_or_default();
                let wl: Vec<char> = whole[r].chars().collect();
                let tc: Vec<char> = if t.chars().count() == j - i {
                    t.chars().collect()
                } else if wl.len() == 44 {
                    wl[i..j].to_vec()
                } else {
                    let mut v: Vec<char> = t.chars().take(j - i).collect();
                    v.resize(j - i, '<');
                    v
                };
                chars[i..j].copy_from_slice(&tc);
            }
            i = j;
        }
        out[r] = chars.into_iter().collect();
    }
    Some(out)
}

/// Text segments on `img` detected at `scale` (boxes mapped back to `img`).
fn mrz_segments(eng: &mut Engine, img: &RgbImage, scale: f32) -> Vec<DetBox> {
    let src = if (scale - 1.0).abs() > 1e-3 {
        scale_rgb(img, scale)
    } else {
        img.clone()
    };
    let p = DetParams {
        min_side: 64,
        max_side: 2048,
        ..DetParams::default()
    };
    let Ok(mut boxes) = eng.detect(&src, p) else {
        return Vec::new();
    };
    if (scale - 1.0).abs() > 1e-3 {
        for b in &mut boxes {
            b.cx /= scale;
            b.cy /= scale;
            b.w /= scale;
            b.h /= scale;
            for q in &mut b.quad {
                q.0 /= scale;
                q.1 /= scale;
            }
        }
    }
    boxes
}

/// Detect text segments on the MRZ crop, read each and place it at its character index
/// (left edge relative to the first ink column, at the measured pitch); unread cells are
/// filler. Row by the segment centre against the row split. As in the Python reference:
/// detection at scales 1.0 / 0.6 / 0.8 until both rows have segments (soft crops merge
/// both lines or lose one at some scales), then each line detected on its own with the
/// other painted over with the background.
fn read_assembled(eng: &mut Engine, img: &RgbImage, geo: &MrzGeo) -> Option<[String; 2]> {
    let split = geo.split as f32;
    let row_of = |b: &DetBox| usize::from(b.cy >= split);
    let mut found: Option<Vec<DetBox>> = None;
    for sc in [1.0f32, 0.6, 0.8] {
        let boxes = mrz_segments(eng, img, sc);
        let rows = [
            boxes.iter().any(|b| row_of(b) == 0),
            boxes.iter().any(|b| row_of(b) == 1),
        ];
        // A box spanning both rows (merged lines) does not count as a row.
        let merged = boxes
            .iter()
            .any(|b| b.h > 1.4 * split.min(img.height() as f32 - split));
        if rows[0] && rows[1] && !merged {
            found = Some(boxes);
            break;
        }
    }
    if found.is_none() {
        let bg = {
            let g = gray(img);
            let mut v: Vec<u8> = g.pixels().map(|p| p[0]).collect();
            v.sort_unstable();
            v[v.len() / 2]
        };
        'sc: for sc in [1.0f32, 0.6] {
            let mut all = Vec::new();
            for r in 0..2usize {
                let mut painted = img.clone();
                for (_, y, px) in painted.enumerate_pixels_mut() {
                    let row = usize::from(y as f32 >= split);
                    if row != r {
                        *px = image::Rgb([bg, bg, bg]);
                    }
                }
                let segs: Vec<DetBox> = mrz_segments(eng, &painted, sc)
                    .into_iter()
                    .filter(|b| row_of(b) == r)
                    .collect();
                if segs.is_empty() {
                    continue 'sc;
                }
                all.extend(segs);
            }
            found = Some(all);
            break;
        }
    }
    let boxes = found?;
    let mut rows = [vec!['<'; 44], vec!['<'; 44]];
    let mut segs: Vec<_> = boxes.iter().map(|b| (b.aabb(), row_of(b))).collect();
    segs.sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
    for ((x, y, w, h), r) in segs {
        let x0 = x.max(0.0) as u32;
        let y0 = y.max(0.0) as u32;
        let x1 = ((x + w).ceil() as u32).min(img.width());
        let y1 = ((y + h).ceil() as u32).min(img.height());
        if x1 <= x0 + 2 || y1 <= y0 + 2 {
            continue;
        }
        let crop = image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image();
        let Ok(rec) = eng.recognise(&pad_white(&crop, 4)) else {
            continue;
        };
        let mut t: Vec<char> = mrz::clean(&rec.text).chars().collect();
        if t.is_empty() {
            continue;
        }
        let start = ((x - geo.ink_first) / geo.pitch).round();
        let n_exp = ((w / geo.pitch).round() as usize).clamp(1, 44);
        if t.len().abs_diff(n_exp) > 2 && t.iter().all(|&c| c == '<') {
            t = vec!['<'; n_exp];
        }
        for (k, c) in t.into_iter().enumerate() {
            let i = start as i64 + k as i64;
            if (0..44).contains(&i) {
                rows[r][i as usize] = c;
            }
        }
    }
    Some([rows[0].iter().collect(), rows[1].iter().collect()])
}

/// Read-budget extension (ms) for one more variant when only line 1 is unreadable.
const LINE1_RESCUE_MS: u64 = 900;

/// `taken`: the row reads of the plain crop when already made (the orientation check),
/// used for the first variant.
fn read_mrz(
    eng: &mut Engine,
    geo: &MrzGeo,
    mut taken: Option<[ocr::Rec; 2]>,
    until: Instant,
    hard_until: Instant,
) -> (Option<Mrz>, Vec<String>) {
    let crop = &geo.crop;
    let (w, h) = (crop.width(), crop.height());
    let mut best: Option<Mrz> = None;
    let mut line1s = Vec::new();
    for variant in ["raw", "clahe", "sharp"] {
        // Line 1 rescue: line 2 is verified (4/4) but no read of line 1 is a plausible
        // name line (whole-row reads collapse it on some soft frames); the next variant
        // gets a short extension, as the names (and so the middle name) hang on line 1.
        let need_l1 = best.as_ref().is_some_and(|x| {
            x.checks.all() && !line1s.iter().any(|l: &String| mrz::line1_plausible(l))
        });
        // The extension never passes the request deadline: a later read is discarded
        // as a timeout anyway.
        let until = if need_l1 {
            (until + std::time::Duration::from_millis(LINE1_RESCUE_MS))
                .min(hard_until)
                .max(until)
        } else {
            until
        };
        // Budget: the first variant always runs; later ones only while time is left.
        if best.is_some() && Instant::now() > until {
            break;
        }
        let img = match variant {
            "clahe" => to_rgb(&clahe(&gray(crop), 2.0, 8)),
            "sharp" => unsharp(crop, 2.0),
            _ => crop.clone(),
        };
        let reads = if variant == "raw" { taken.take() } else { None };
        let [a, b] = match reads {
            Some(r) => r,
            None => {
                let r1 = image::imageops::crop_imm(&img, 0, 0, w, geo.split).to_image();
                let r2 = image::imageops::crop_imm(&img, 0, geo.split, w, h - geo.split).to_image();
                let (Ok(a), Ok(b)) = (eng.recognise(&r1), eng.recognise(&r2)) else {
                    continue;
                };
                [a, b]
            }
        };
        let whole = [
            fit44(&mrz::clean(&a.text), false),
            fit44(&mrz::clean(&b.text), true),
        ];
        let mut cands = vec![whole.clone()];
        // Early stop: the plain row read is verified (4/4) and line 1 is clean.
        let wm = mrz::parse_td3(&whole[0], &whole[1]);
        if wm.checks.all()
            && mrz::line1_noise(&wm.raw_lines[0]) == 0
            && mrz::line1_plausible(&wm.raw_lines[0])
            && mrz::line1_header_ok(&wm.raw_lines[0], &wm.nationality)
        {
            line1s.push(wm.raw_lines[0].clone());
            best = Some(wm);
            break;
        }
        // Segments placed by x at the character pitch (Python `_assemble`): a whole-row read
        // collapses long filler runs on soft frames and shifts the name fields.
        // Extra detector + recogniser passes: only while the read budget lasts.
        if Instant::now() <= until {
            if let Some(asm) = read_assembled(eng, &img, geo) {
                if asm != whole {
                    cands.push(asm);
                }
            }
        }
        // Early stop: the assembled read is already verified with a clean line 1, so the
        // per-cell pass cannot improve it.
        let asm_ok = cands.len() > 1 && {
            let m = mrz::parse_td3(&cands[1][0], &cands[1][1]);
            m.checks.all()
                && mrz::line1_noise(&m.raw_lines[0]) == 0
                && mrz::line1_plausible(&m.raw_lines[0])
                && mrz::line1_header_ok(&m.raw_lines[0], &m.nationality)
        };
        if !asm_ok {
            if let Some(c) = read_by_cells(eng, &img, geo, &whole, until) {
                cands.insert(0, c);
            }
        }
        for [l1, l2] in cands {
            let m = mrz::parse_td3(&l1, &l2);
            // Booleans only (no MRZ text): which checks pass per variant / candidate.
            trace!(
                "diag rows l1 digits {} fill {} | l2 digits {} fill {}",
                l1.chars().filter(char::is_ascii_digit).count(),
                l1.chars().filter(|&c| c == '<').count(),
                l2.chars().filter(char::is_ascii_digit).count(),
                l2.chars().filter(|&c| c == '<').count()
            );
            trace!(
                "diag read {variant} len {}/{} checks doc {} dob {} exp {} comp {} l2_last_digit {}",
                l1.chars().count(),
                l2.chars().count(),
                m.checks.document_number,
                m.checks.date_of_birth,
                m.checks.expiry,
                m.checks.composite,
                l2.chars().last().is_some_and(|c| c.is_ascii_digit())
            );
            line1s.push(m.raw_lines[0].clone());
            if best
                .as_ref()
                .is_none_or(|x| m.checks.count() > x.checks.count())
            {
                best = Some(m);
            }
        }
        if let Some(x) = &best {
            if x.checks.all()
                && line1s
                    .iter()
                    .any(|l| mrz::line1_noise(l) == 0 && mrz::line1_header_ok(l, &x.nationality))
            {
                break;
            }
        }
    }
    (best, line1s)
}

fn printed_agreement(l1: &str, texts: &[String]) -> f64 {
    let p = mrz::parse_td3(l1, "");
    let mut s = 0.0;
    for name in [p.surname.replace(' ', ""), p.given_names.replace(' ', "")] {
        if !name.is_empty() {
            s += texts.iter().map(|t| ratio(&name, t)).fold(0.0, f64::max);
        }
    }
    s
}

fn page_ocr(ctx: &Ctx, eng: &mut Engine, page: &RgbImage, y_max_px: f32) -> Vec<Line> {
    let Ok(boxes) = eng.detect(
        page,
        DetParams {
            min_side: 736,
            max_side: 1600,
            ..DetParams::default()
        },
    ) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    let n_boxes = boxes.len();
    let (mut n_above, mut n_col) = (0usize, 0usize);
    for b in boxes {
        let (x, y, w, h) = b.aabb();
        if y + h / 2.0 >= y_max_px || w < 4.0 || h < 4.0 {
            continue;
        }
        n_above += 1;
        // Only the names column (left edge 28-75 mm, keystone shifts included) can
        // hold the names, their labels and the fields right under them.
        let left_mm = x / ctx.cfg.page_ppm - ctx.cfg.pad_mm;
        if !(28.0..=75.0).contains(&left_mm) {
            continue;
        }
        n_col += 1;
        let x0 = x.max(0.0) as u32;
        let y0 = y.max(0.0) as u32;
        let x1 = ((x + w).ceil() as u32).min(page.width());
        let y1 = ((y + h).ceil() as u32).min(page.height());
        if x1 <= x0 + 2 || y1 <= y0 + 2 {
            continue;
        }
        let crop = image::imageops::crop_imm(page, x0, y0, x1 - x0, y1 - y0).to_image();
        let Ok(r) = eng.recognise(&crop) else {
            continue;
        };
        if r.text.is_empty() || r.conf < ctx.cfg.min_line_conf {
            continue;
        }
        lines.push(Line {
            text: r.text,
            conf: r.conf,
            min_conf: r.min_conf,
            x,
            y,
            w,
            h,
        });
    }
    lines.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let _ = (n_boxes, n_above, n_col); // read only by the debug-trace line below
    trace!(
        "diag page_ocr boxes {n_boxes} above_mrz {n_above} in_column {n_col} kept {}",
        lines.len()
    );
    lines
}

fn ink_under(g: &GrayImage, label: &Line, lines: &[Line], ppm: f32, p: &AnchorParams) -> usize {
    let y0 = label.y + label.h + 0.2 * ppm;
    let next = lines
        .iter()
        .filter(|l| {
            l.y > label.y + label.h
                && (l.x - label.x).abs() <= p.column_tol_mm * ppm
                && crate::anchor::label_kind(&l.text).is_some()
        })
        .map(|l| l.y)
        .fold(f32::MAX, f32::min);
    let y1 = next
        .min(label.y + label.h + 6.0 * ppm)
        .min(g.height() as f32);
    let x0 = (label.x - ppm).max(0.0);
    let x1 = (label.x + label.w).min(g.width() as f32);
    if y1 <= y0 + 1.0 || x1 <= x0 + 1.0 {
        return 0;
    }
    let sub =
        image::imageops::crop_imm(g, x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32)
            .to_image();
    let min_h = p.ink_min_glyph_mm * ppm;
    crate::imgops::dark_components(&sub, p.ink_dark_max)
        .iter()
        .filter(|c| c.3 as f32 >= min_h)
        .count()
}

fn region_glare(ctx: &Ctx, page: &RgbImage, x: f32, y: f32, w: f32, h: f32) -> f64 {
    let x0 = x.max(0.0) as u32;
    let y0 = y.max(0.0) as u32;
    let x1 = ((x + w) as u32).min(page.width());
    let y1 = ((y + h) as u32).min(page.height());
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    let sub = image::imageops::crop_imm(page, x0, y0, x1 - x0, y1 - y0).to_image();
    glare_share(&sub, ctx.cfg.glare_v_min, ctx.cfg.glare_s_max)
}

fn label_glare(ctx: &Ctx, page: &RgbImage, d: &Decision, lines: &[Line]) -> Option<bool> {
    let label = lines
        .iter()
        .find(|l| crate::anchor::label_kind(&l.text) == Some(crate::anchor::LabelKind::Middle))?;
    let p = ctx.cfg.page_ppm;
    let _ = d;
    Some(
        region_glare(
            ctx,
            page,
            label.x,
            label.y,
            label.w.max(40.0 * p),
            label.h + 6.0 * p,
        ) > ctx.cfg.field_glare_max_share,
    )
}

fn expect_ok(req: &ReadRequest, m: &Mrz) -> bool {
    let Some(e) = &req.expect else { return true };
    let dob_ok = e
        .date_of_birth
        .as_deref()
        .is_none_or(|d| d.trim().is_empty() || d.trim() == m.date_of_birth);
    let doc_ok = e.document_number.as_deref().is_none_or(|d| {
        d.trim().is_empty() || d.trim().to_uppercase().replace('<', "") == m.document_number
    });
    dob_ok && doc_ok
}

fn expect_names_ok(req: &ReadRequest, m: &Mrz) -> bool {
    let Some(e) = &req.expect else { return true };
    if m.names_unsplit {
        return true; // names_from_viz caps the tier instead
    }
    let same = |exp: &Option<String>, got: &str| {
        exp.as_deref()
            .is_none_or(|s| s.trim().is_empty() || key(s) == got.replace(' ', ""))
    };
    same(&e.surname, &m.surname) && same(&e.given_names, &m.given_names)
}

/// One OCR read of the middle-name box.
struct Vote {
    text: String,
    conf: f32,
    min_conf: f32,
}

fn reread_middle(
    ctx: &mut Ctx,
    eng: &mut Engine,
    native: &RgbImage,
    page: &RgbImage,
    pm: &PageMap,
    d: &Decision,
    ti: &mut TierInput,
) -> Option<FieldOut> {
    let mid = d.line.as_ref()?;
    let p = ctx.cfg.page_ppm;
    let pad = ctx.cfg.pad_mm;
    // mm around the box: wide sideways (a cut-off tail), tight vertically (the
    // label sits ~1 mm above the value).
    let (padx, pady) = (1.0, 0.2);
    // page px -> page mm
    let mm = |px: f32| px / p - pad;
    let (x0, y0) = (mm(mid.x) - padx, mm(mid.y) - pady);
    let (x1, y1) = (mm(mid.x + mid.w) + padx, mm(mid.y + mid.h) + pady);
    let quad = [
        pm.native(x0, y0),
        pm.native(x1, y0),
        pm.native(x1, y1),
        pm.native(x0, y1),
    ];
    let hh = ctx.cfg.reread_height_px;
    let ww = (((x1 - x0) / (y1 - y0)) * hh as f32).round() as u32;
    let crop = warp_quad(native, quad, ww, hh)?;
    let native_h = (y1 - y0) * pm.ppm; // native px of the crop height
    let g = gray(&crop);
    let cl = to_rgb(&clahe(&g, 2.0, 4));
    let mut votes = vec![Vote {
        text: mid.text.clone(),
        conf: mid.conf,
        min_conf: mid.min_conf,
    }];
    for im in [&crop, &cl] {
        if let Ok(r) = eng.recognise(im) {
            votes.push(Vote {
                text: r.text,
                conf: r.conf,
                min_conf: r.min_conf,
            });
        }
    }
    // Vote on the folded form, weighted by confidence.
    let mut groups: BTreeMap<String, Vec<&Vote>> = BTreeMap::new();
    for v in &votes {
        let k = key(&v.text);
        if !k.is_empty() {
            groups.entry(k).or_default().push(v);
        }
    }
    #[cfg(feature = "debug-trace")]
    for v in &votes {
        trace!("vote {:?} conf {:.3} min {:.3}", v.text, v.conf, v.min_conf);
    }
    let total: f32 = votes.iter().map(|v| v.conf).sum::<f32>().max(1e-6);
    let (_, winners) = groups.iter().max_by(|a, b| {
        let sa: f32 = a.1.iter().map(|v| v.conf).sum();
        let sb: f32 = b.1.iter().map(|v| v.conf).sum();
        sa.total_cmp(&sb)
    })?;
    let geo = reread::letter_geometry(&g);
    let mut cands: Vec<String> = winners.iter().map(|v| norm_name(&v.text)).collect();
    let mut spacing_inferred = false;
    let mut printed;
    if let Some(gm) = &geo {
        let nw = reread::word_count(gm);
        let m: Vec<String> = cands
            .iter()
            .filter(|c| c.split(' ').count() == nw)
            .cloned()
            .collect();
        if !m.is_empty() {
            cands = m;
        }
        printed = best_printed(&cands, winners);
        if nw != printed.split(' ').count() {
            spacing_inferred = true;
            if let Some(fx) = reread::insert_spaces(&printed, gm) {
                if fx.split(' ').count() == nw {
                    printed = fx;
                }
            }
        }
    } else {
        printed = best_printed(&cands, winners);
    }
    let mut enye = false;
    if let Some(gm) = &geo {
        if !printed.contains('Ñ') {
            let (t, n) = reread::restore_enye(&printed, gm);
            if n > 0 {
                printed = t;
                enye = true;
            }
        }
        ti.cap_height_px = Some(f64::from(gm.cap_h * native_h / hh as f32));
    }
    let wsum: f32 = winners.iter().map(|v| v.conf).sum();
    let wmax = winners.iter().map(|v| v.conf).fold(0.0, f32::max);
    let conf = f64::from(wsum / total * wmax);
    // Reads agree on the text; the best read's weakest character must clear the bar.
    let min_char = winners.iter().map(|v| v.min_conf).fold(0.0, f32::max);
    let fg = region_glare(
        ctx,
        page,
        mid.x,
        mid.y - 0.2 * mid.h,
        mid.w * 1.6,
        mid.h * 1.4,
    );
    if fg > ctx.cfg.field_glare_max_share {
        ctx.reason("glare_near_field");
        ti.glare = true;
    }
    ti.has_value = !printed.is_empty();
    ti.reads_agree = winners.len() >= 2;
    ti.conf = conf;
    ti.min_char_conf = f64::from(min_char);
    ti.enye_restored = enye;
    ti.spacing_inferred = spacing_inferred;
    let printed = norm_name(&printed);
    Some(FieldOut {
        folded: Some(fold(&printed)),
        value: Some(printed),
        present: Some(true),
        confidence: (conf * 1000.0).round() / 1000.0,
    })
}

/// Printed form: prefer a reading that kept diacritics, else the most confident.
fn best_printed(cands: &[String], winners: &[&Vote]) -> String {
    let conf_of = |c: &str| {
        winners
            .iter()
            .filter(|v| norm_name(&v.text) == c)
            .map(|v| v.conf)
            .fold(0.0, f32::max)
    };
    cands
        .iter()
        .max_by(|a, b| {
            (fold(a) != **a, conf_of(a))
                .partial_cmp(&(fold(b) != **b, conf_of(b)))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .cloned()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_token(s: &str) -> bool {
        (1..=REASON_MAX).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    }

    #[test]
    fn middle_uncertain_reason_matches_keycloak_pattern() {
        assert_eq!(
            middle_uncertain_reason("label_empty"),
            "middle_uncertain_label_empty"
        );
        assert_eq!(middle_uncertain_reason(""), "middle_uncertain");
        assert_eq!(
            middle_uncertain_reason("Odd:why-1"),
            "middle_uncertain_odd_why_1"
        );
        // Every anchor `why` must fit whole (no truncation) and match [a-z0-9_]{1,40}.
        for why in crate::anchor::WHY_CODES {
            let t = middle_uncertain_reason(why);
            assert!(is_token(&t), "{t}");
            assert_eq!(t, format!("middle_uncertain_{why}"), "truncated: {why}");
        }
        assert!(is_token(&middle_uncertain_reason(&"x".repeat(100))));
    }

    fn line(cx: f32, cy: f32) -> DetBox {
        crate::ocr::make_box(cx, cy, 400.0, 20.0, 2.0)
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn band_turned_keeps_reading_order_and_turns_back() {
        let band = Band {
            l1: line(300.0, 600.0),
            l2: line(302.0, 630.0),
            lines: Lines::Paired,
        };
        let t = band.turned(640.0, 720.0);
        assert!(t.l1.cy < t.l2.cy, "line 1 stays the upper line");
        assert!(close((t.l1.cx, t.l1.cy), (338.0, 90.0)));
        assert!(close((t.l2.cx, t.l2.cy), (340.0, 120.0)));
        let tl = t.l1.quad[0];
        assert!(tl.0 < t.l1.cx && tl.1 < t.l1.cy, "top-left corner first");
        assert_eq!(t.l1.angle, band.l2.angle);
        assert_eq!(t.lines, Lines::Paired);
        let back = t.turned(640.0, 720.0);
        for (a, b) in [(&band.l1, &back.l1), (&band.l2, &back.l2)] {
            assert!(close((a.cx, a.cy), (b.cx, b.cy)));
            assert_eq!((a.w, a.h, a.angle), (b.w, b.h, b.angle));
            assert!(a.quad.iter().zip(&b.quad).all(|(p, q)| close(*p, *q)));
        }
    }

    #[test]
    fn band_shifted_moves_both_lines_and_corners() {
        let band = Band {
            l1: line(300.0, 600.0),
            l2: line(302.0, 630.0),
            lines: Lines::Halved,
        };
        let s = band.shifted(2.0, -30.0);
        assert!(close((s.l1.cx, s.l1.cy), (302.0, 570.0)));
        assert!(close((s.l2.cx, s.l2.cy), (304.0, 600.0)));
        assert!(close(
            s.l1.quad[2],
            (band.l1.quad[2].0 + 2.0, band.l1.quad[2].1 - 30.0)
        ));
        assert_eq!(s.lines, Lines::Halved);
    }

    #[test]
    fn upright_score_prefers_fillers_to_turned_reads() {
        let rec = |text: &str, conf: f32| ocr::Rec {
            text: text.into(),
            conf,
            min_conf: conf,
        };
        let up = rec("P<PHLDELA<CRUZ<<JUAN<SANTOS<<<<<<<<<<<<<<<<<", 0.95);
        let down = rec(">>>>>>>>SOTNAS>NAUJ>>ZURC>ALED>LHP>P", 0.6);
        assert!(upright_score(&up) > upright_score(&down));
        assert!(upright_score(&down) < upright_score(&rec("", 0.0)));
        assert_eq!(upright_score(&rec("", 0.0)), 0.0);
    }

    #[test]
    fn little_level_text_tries_a_quarter_turn_next() {
        let mut steps = search_steps();
        assert_eq!(steps.len(), 3 * FINDERS.len());
        assert_eq!(steps.pop_front(), Some((Quarter::None, FINDERS[0])));
        let rest: Vec<_> = steps.iter().copied().collect();
        quarter_turn_next(&mut steps);
        assert_eq!(steps[0], (Quarter::Cw, FINDERS[0]));
        let others: Vec<_> = rest
            .iter()
            .filter(|s| **s != (Quarter::Cw, FINDERS[0]))
            .copied()
            .collect();
        assert_eq!(steps.iter().skip(1).copied().collect::<Vec<_>>(), others);
        // Already next: a second call changes nothing.
        let before: Vec<_> = steps.iter().copied().collect();
        quarter_turn_next(&mut steps);
        assert_eq!(steps.iter().copied().collect::<Vec<_>>(), before);
        // Already tried: nothing to move.
        steps.pop_front();
        let before: Vec<_> = steps.iter().copied().collect();
        quarter_turn_next(&mut steps);
        assert_eq!(steps.iter().copied().collect::<Vec<_>>(), before);
    }

    #[test]
    fn more_level_text_turned_runs_the_turned_finders_first() {
        let mut steps = search_steps();
        steps.pop_front();
        quarter_turn_next(&mut steps);
        steps.pop_front();
        turned_first(&mut steps);
        let n = FINDERS.len();
        assert_eq!(steps.len(), 3 * n - 2);
        let turned: Vec<_> = steps.iter().take(2 * n - 1).collect();
        assert!(turned.iter().all(|s| s.0 != Quarter::None));
        assert!(steps.iter().skip(2 * n - 1).all(|s| s.0 == Quarter::None));
        assert_eq!(steps[0], (Quarter::Cw, FINDERS[1]));
        assert_eq!(steps[n - 1], (Quarter::Ccw, FINDERS[0]));
        assert_eq!(steps[2 * n - 1], (Quarter::None, FINDERS[1]));
    }

    #[test]
    fn quarter_turn_swaps_the_sides() {
        let (work, native) = (RgbImage::new(40, 30), RgbImage::new(80, 60));
        for q in [Quarter::Cw, Quarter::Ccw] {
            let (w, n) = q.turn(&work, &native);
            assert_eq!((w.dimensions(), n.dimensions()), ((30, 40), (60, 80)));
        }
        let (w, n) = Quarter::None.turn(&work, &native);
        assert_eq!((w.dimensions(), n.dimensions()), ((40, 30), (80, 60)));
    }

    #[test]
    fn cap_side_downscales_long_side_and_keeps_aspect() {
        let img = RgbImage::from_pixel(7744, 5164, image::Rgb([200, 100, 50]));
        let out = cap_side(img, 4096);
        assert_eq!(out.width(), 4096);
        assert_eq!(out.height(), 2731);
        assert_eq!(out.get_pixel(10, 10), &image::Rgb([200, 100, 50]));
        let portrait = cap_side(RgbImage::new(3000, 6000), 4096);
        assert_eq!((portrait.width(), portrait.height()), (2048, 4096));
        let small = cap_side(RgbImage::new(1280, 720), 4096);
        assert_eq!((small.width(), small.height()), (1280, 720));
    }

    #[test]
    fn decode_caps_a_40mp_image() {
        let img = RgbImage::from_fn(7744, 5164, |x, y| {
            image::Rgb([(x % 251) as u8, (y % 241) as u8, 128])
        });
        let mut jpg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 80)
            .encode_image(&img)
            .expect("encode");
        drop(img);
        let mut ctx = Ctx {
            cfg: Config::default(),
            t0: Instant::now(),
            reasons: Vec::new(),
            timings: BTreeMap::new(),
            width: 0,
            height: 0,
        };
        let out = decode(&mut ctx, &jpg).expect("decoded");
        assert_eq!((out.width(), out.height()), (4096, 2731));
        assert!(ctx.reasons.is_empty(), "{:?}", ctx.reasons);
    }

    #[test]
    fn upside_down_setting_reads_every_value_and_defaults_to_search_again() {
        assert_eq!(UpsideDown::default(), UpsideDown::SearchAgain);
        for v in UpsideDown::ALL {
            assert_eq!(v.to_string().parse::<UpsideDown>().expect("parse"), v);
            assert_eq!(
                UpsideDown::from_setting(Some(&v.to_string())).expect("set"),
                v
            );
        }
        assert_eq!(UpsideDown::SearchAgain.to_string(), "search_again");
        assert_eq!(UpsideDown::KeepBand.to_string(), "keep_band");
        for unset in [None, Some(""), Some("  ")] {
            assert_eq!(
                UpsideDown::from_setting(unset).expect("default"),
                UpsideDown::SearchAgain
            );
        }
        assert_eq!(
            UpsideDown::from_setting(Some(" KEEP_BAND\n")).expect("case and spaces"),
            UpsideDown::KeepBand
        );
        let cfg = Config {
            upside_down: UpsideDown::KeepBand,
            ..Config::default()
        };
        let json = serde_json::to_value(&cfg).expect("json");
        assert_eq!(json["upside_down"], "keep_band");
    }

    #[test]
    fn upside_down_setting_names_the_variable_and_the_values_on_a_bad_value() {
        for bad in ["upright", "auto", "searchagain", "true", "1", "keep band"] {
            let e = UpsideDown::from_setting(Some(bad))
                .expect_err(bad)
                .to_string();
            assert!(e.contains(UpsideDown::ENV), "{e}");
            assert!(e.contains(&format!("{bad:?}")), "{e}");
            assert!(e.contains("search_again, keep_band"), "{e}");
            assert!(bad.parse::<UpsideDown>().is_err(), "{bad}");
        }
    }

    #[test]
    fn search_again_keeps_the_time_the_read_needs() {
        let cfg = Config {
            deadline_ms: 3500,
            mrz_locate_budget_ms: 1500,
            ..Config::default()
        };
        let t0 = Instant::now();
        let ms = std::time::Duration::from_millis;
        // Early: the whole locate budget.
        assert_eq!(
            search_again_until(&cfg, t0, t0 + ms(300)),
            Some(t0 + ms(1800))
        );
        // Later: cut where the read still fits before the deadline.
        let stop = t0 + ms(3500 - SEARCH_AGAIN_RESERVE_MS);
        assert_eq!(search_again_until(&cfg, t0, t0 + ms(1000)), Some(stop));
        // No time left: no second search.
        assert_eq!(search_again_until(&cfg, t0, stop), None);
        assert_eq!(search_again_until(&cfg, t0, t0 + ms(3000)), None);
        let short = Config {
            deadline_ms: 1000,
            ..cfg
        };
        assert_eq!(search_again_until(&short, t0, t0), None);
    }

    #[test]
    fn a_read_after_a_search_again_ends_before_the_deadline() {
        let cfg = Config {
            deadline_ms: 3500,
            mrz_read_budget_ms: 1100,
            ..Config::default()
        };
        let t0 = Instant::now();
        let ms = std::time::Duration::from_millis;
        // Any other frame keeps the read budget from now and the deadline, even late.
        assert_eq!(
            read_window(&cfg, t0, t0 + ms(1000), false),
            (t0 + ms(2100), t0 + ms(3500))
        );
        assert_eq!(
            read_window(&cfg, t0, t0 + ms(2600), false),
            (t0 + ms(3700), t0 + ms(3500))
        );
        // Searched again: the hard end moves in; the budget too once it would pass it.
        let cap = t0 + ms(3500 - SEARCH_AGAIN_READ_TAIL_MS);
        assert_eq!(
            read_window(&cfg, t0, t0 + ms(1000), true),
            (t0 + ms(2100), cap)
        );
        assert_eq!(read_window(&cfg, t0, t0 + ms(2600), true), (cap, cap));
        assert_eq!(read_window(&cfg, t0, t0 + ms(3400), true), (cap, cap));
    }
}
