// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the page says about the camera and the device, for the log. It is about devices and not about people, and browsers can
//! send anything: only what is expected here gets through.

use ironkeep::ik_web::Params;

const LONGEST_LABEL: usize = 100;
const LONGEST_DETAIL: usize = 160;

const UNKNOWN: &str = "unknown";
const SIDES: &[&str] = &["front", "back"];
/// What the page found about a setting of the browser that is in the way: nothing, or somebody was asked to change it, or
/// went on without that.
const FINDINGS: &[&str] = &["no", "found", "continued"];
const ANSWERS: &[&str] = &["true", "false"];
const SYSTEMS: &[&str] = &["ipad", "iphone", "android", "chromeos", "windows", "mac", "linux", "other"];
const BROWSERS: &[&str] = &["samsung", "edge", "firefox", "opera", "webview", "chrome", "safari", "other"];
const ORIENTATIONS: &[&str] =
    &["portrait-primary", "portrait-secondary", "landscape-primary", "landscape-secondary", "portrait", "landscape"];

/// The camera of the scan, the device, and the camera of the check of the face.
pub fn describe(form: &Params) -> String {
    let get = |name| form.get(name).unwrap_or_default();
    let more = |name: &str, value: String| if value.is_empty() { value } else { format!(", {name}=\"{value}\"") };
    format!(
        "requested={}, facing={}, zoom={}, label=\"{}\"{}, {}{}{}",
        known(get("camera_requested"), SIDES),
        known(get("camera_facing"), SIDES),
        get("camera_zoom") == "true",
        label(get("camera_label")),
        more("detail", detail(get("camera_detail"))),
        device(form),
        more("face_label", label(get("face_camera_label"))),
        more("face_detail", detail(get("face_camera_detail"))),
    )
}

pub fn device(form: &Params) -> String {
    let get = |name| form.get(name).unwrap_or_default();
    format!(
        "desktop_site={}, ipad_browser={}, device={}, touch={}, ipad={}, orientation={}",
        known(get("device_desktop_site"), FINDINGS),
        known(get("device_ipad_browser"), FINDINGS),
        browser(get("device_ua")),
        touch(get("device_touch")),
        known(get("device_ipad"), ANSWERS),
        known(get("device_orientation"), ORIENTATIONS),
    )
}

fn known<'a>(value: &'a str, words: &[&str]) -> &'a str {
    if words.contains(&value) { value } else { UNKNOWN }
}

/// Such as `ipad-safari`.
fn browser(value: &str) -> &str {
    let is_known = |(system, browser): (&str, &str)| SYSTEMS.contains(&system) && BROWSERS.contains(&browser);
    if value.split_once('-').is_some_and(is_known) { value } else { UNKNOWN }
}

/// How many fingers the screen can tell apart.
fn touch(value: &str) -> String {
    let is_number = !value.is_empty() && value.bytes().all(|digit| digit.is_ascii_digit());
    let points = value.parse::<u8>().ok().filter(|_| is_number && value.len() <= 3);
    points.map_or_else(|| UNKNOWN.to_owned(), |points| points.to_string())
}

fn label(value: &str) -> String {
    only(value, LONGEST_LABEL, |letter| matches!(letter, ' '..='~') && !matches!(letter, '"' | '\\'))
}

/// Such as `1280x720 zoom=1 focus=continuous`.
fn detail(value: &str) -> String {
    only(value, LONGEST_DETAIL, |letter| letter.is_ascii_alphanumeric() || " .,=:-_".contains(letter))
}

fn only(value: &str, longest: usize, is_fine: impl Fn(char) -> bool) -> String {
    value.chars().take(longest).map(|letter| if is_fine(letter) { letter } else { '?' }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(pairs: &[(&str, &str)]) -> Params {
        pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect()
    }

    #[test]
    fn what_the_page_says_is_written_down() {
        let form = form(&[
            ("camera_requested", "front"),
            ("camera_facing", "back"),
            ("camera_label", "camera2 0, facing back"),
            ("camera_zoom", "true"),
            ("camera_detail", "1280x720 zoom=1"),
            ("device_desktop_site", "no"),
            ("device_ipad_browser", "continued"),
            ("device_ua", "ipad-safari"),
            ("device_touch", "05"),
            ("device_ipad", "true"),
            ("device_orientation", "portrait-primary"),
            ("face_camera_label", "Front"),
        ]);
        assert_eq!(
            describe(&form),
            "requested=front, facing=back, zoom=true, label=\"camera2 0, facing back\", detail=\"1280x720 zoom=1\", \
             desktop_site=no, ipad_browser=continued, device=ipad-safari, touch=5, ipad=true, \
             orientation=portrait-primary, face_label=\"Front\"",
        );
    }

    #[test]
    fn nothing_else_gets_into_the_log() {
        let long = "x".repeat(300);
        let form = form(&[
            ("camera_requested", "side\n"),
            ("camera_label", "a\"b\\c\nd\u{e9}"),
            ("camera_zoom", "TRUE"),
            ("camera_detail", "<b>"),
            ("device_ua", "ipad-JUAN"),
            ("device_touch", "256"),
            ("device_ipad", "maybe"),
            ("face_camera_detail", &long),
        ]);
        assert_eq!(
            describe(&form),
            format!(
                "requested=unknown, facing=unknown, zoom=false, label=\"a?b?c?d?\", detail=\"?b?\", \
                 desktop_site=unknown, ipad_browser=unknown, device=unknown, touch=unknown, ipad=unknown, \
                 orientation=unknown, face_detail=\"{}\"",
                "x".repeat(LONGEST_DETAIL),
            ),
        );
    }
}
