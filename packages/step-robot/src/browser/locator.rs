// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Locators and the options of their actions. Ported from the Python
//! client's `locator.py` and `frame.py`: a locator is a frame and a selector
//! string, every action is one strict call to the server, which waits for the
//! element and checks it is actionable, and the selector grows exactly as the
//! Python client grows it (`>> internal:has-text=…`, `>> nth=0`, …).

use std::path::PathBuf;

use serde_json::{json, Value};

use super::client::{ElementHandle, Page};
use super::error::{Error, Result};
use super::protocol::{
    escape_for_text_selector, get_by_label_selector, get_by_role_selector, get_by_text_selector,
    json_string, parse_serialized_value, serialize_argument, Arg, RoleOptions, TextMatch,
};

/// No timeout: the calls the Python client makes with `NO_TIMEOUT`.
pub(crate) const NO_TIMEOUT: f64 = 0.0;

/// Declares an options struct: every field optional, a setter per field.
macro_rules! options {
    ($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident : $type:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default)]
        pub struct $name {
            $($(#[$field_meta])* pub $field: Option<$type>,)*
        }

        impl $name {
            $(
                $(#[$field_meta])*
                pub fn $field(mut self, value: impl Into<$type>) -> Self {
                    self.$field = Some(value.into());
                    self
                }
            )*
        }
    };
}
pub(crate) use options;

/// A point, in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// From the left.
    pub x: f64,
    /// From the top.
    pub y: f64,
}

/// A rectangle, in CSS pixels: `bounding_box()`'s result and a screenshot's `clip`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Rect {
    fn to_json(self) -> Value {
        json!({"x": self.x, "y": self.y, "width": self.width, "height": self.height})
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            x: value.get("x")?.as_f64()?,
            y: value.get("y")?.as_f64()?,
            width: value.get("width")?.as_f64()?,
            height: value.get("height")?.as_f64()?,
        })
    }
}

/// The state `wait_for` waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitState {
    /// In the DOM.
    Attached,
    /// Not in the DOM.
    Detached,
    /// In the DOM and visible (Python's default).
    Visible,
    /// Not in the DOM, or not visible.
    Hidden,
}

impl WaitState {
    fn as_str(self) -> &'static str {
        match self {
            WaitState::Attached => "attached",
            WaitState::Detached => "detached",
            WaitState::Visible => "visible",
            WaitState::Hidden => "hidden",
        }
    }
}

options! {
    /// `click(...)`'s options.
    Click {
        /// `timeout=` in milliseconds.
        timeout: f64,
        /// `force=`: skip the actionability checks.
        force: bool,
        /// `trial=`: check only, do not click.
        trial: bool,
        /// `position=`: relative to the element's top left corner.
        position: Point,
        /// `button=`: `left`, `right` or `middle`.
        button: String,
        /// `click_count=`.
        click_count: i64,
        /// `delay=` between mousedown and mouseup, in milliseconds.
        delay: f64,
        /// `modifiers=`: `Alt`, `Control`, `ControlOrMeta`, `Meta`, `Shift`.
        modifiers: Vec<String>,
        /// `no_wait_after=`.
        no_wait_after: bool,
    }
}

options! {
    /// `check(...)` and `uncheck(...)`'s options.
    Check {
        /// `timeout=` in milliseconds.
        timeout: f64,
        /// `force=`.
        force: bool,
        /// `trial=`.
        trial: bool,
        /// `position=`.
        position: Point,
    }
}

options! {
    /// `fill(...)` and `clear(...)`'s options.
    Fill {
        /// `timeout=` in milliseconds.
        timeout: f64,
        /// `force=`.
        force: bool,
    }
}

options! {
    /// `press(...)`, `press_sequentially(...)` and `type(...)`'s options.
    Press {
        /// `timeout=` in milliseconds.
        timeout: f64,
        /// `delay=` between keys, in milliseconds.
        delay: f64,
        /// `no_wait_after=`.
        no_wait_after: bool,
    }
}

options! {
    /// The options of a call whose only option is `timeout=`.
    Wait {
        /// `timeout=` in milliseconds.
        timeout: f64,
    }
}

impl Wait {
    /// `timeout=ms`.
    pub fn ms(timeout: f64) -> Self {
        Self {
            timeout: Some(timeout),
        }
    }
}

options! {
    /// `wait_for(...)`'s options.
    WaitFor {
        /// `state=`; Playwright waits for `visible` without one.
        state: WaitState,
        /// `timeout=` in milliseconds.
        timeout: f64,
    }
}

options! {
    /// `filter(...)`'s options, also `locator(selector, has_text=…, has=…)`'s.
    Filter {
        /// `has_text=`.
        has_text: TextMatch,
        /// `has_not_text=`.
        has_not_text: TextMatch,
        /// `has=`: a locator relative to this one.
        has: Locator,
        /// `has_not=`.
        has_not: Locator,
        /// `visible=`.
        visible: bool,
    }
}

options! {
    /// `screenshot(...)`'s options, for pages and locators (`full_page` and
    /// `clip` are the page's only).
    Screenshot {
        /// `path=`: also write the image there; its extension sets the type.
        path: PathBuf,
        /// `timeout=` in milliseconds.
        timeout: f64,
        /// `type=`: `png` or `jpeg`.
        kind: String,
        /// `quality=` for JPEG.
        quality: i64,
        /// `omit_background=`.
        omit_background: bool,
        /// `full_page=` (pages).
        full_page: bool,
        /// `clip=` (pages).
        clip: Rect,
        /// `animations=`: `allow` or `disabled`.
        animations: String,
        /// `caret=`: `hide` or `initial`.
        caret: String,
        /// `scale=`: `css` or `device`.
        scale: String,
        /// `mask=`: locators painted over.
        mask: Vec<Locator>,
        /// `mask_color=`: a CSS color.
        mask_color: String,
    }
}

impl Screenshot {
    /// The protocol params, as `Page.screenshot` and `ElementHandle.screenshot` send them.
    pub(crate) fn params(&self, page_only: bool) -> Result<Value> {
        let kind = match (&self.kind, &self.path) {
            (Some(kind), _) => Some(kind.clone()),
            (None, Some(path)) => Some(screenshot_type(path)?),
            (None, None) => None,
        };
        let mask = self.mask.as_ref().map(|mask| {
            mask.iter()
                .map(|locator| json!({"frame": {"guid": locator.frame}, "selector": locator.selector}))
                .collect::<Vec<_>>()
        });
        let mut params = json!({
            "type": kind,
            "quality": self.quality,
            "omitBackground": self.omit_background,
            "caret": self.caret,
            "animations": self.animations,
            "scale": self.scale,
            "mask": mask,
            "maskColor": self.mask_color,
        });
        if page_only {
            params["fullPage"] = json!(self.full_page);
            params["clip"] = self.clip.map(Rect::to_json).unwrap_or(Value::Null);
        }
        Ok(params)
    }

    /// Decodes the server's image and writes it to `path`, when given.
    pub(crate) fn finish(&self, result: &Value) -> Result<Vec<u8>> {
        use base64::Engine as _;
        let binary = base64::engine::general_purpose::STANDARD
            .decode(
                result
                    .get("binary")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            )
            .map_err(|error| Error::new(format!("Malformed screenshot: {error}")))?;
        if let Some(path) = &self.path {
            if let Some(parent) = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                std::fs::create_dir_all(parent)
                    .map_err(|error| Error::new(format!("{}: {error}", parent.display())))?;
            }
            std::fs::write(path, &binary)
                .map_err(|error| Error::new(format!("{}: {error}", path.display())))?;
        }
        Ok(binary)
    }
}

/// `determine_screenshot_type`: the type a path's extension names.
fn screenshot_type(path: &std::path::Path) -> Result<String> {
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "png" => Ok("png".into()),
        "jpg" | "jpeg" => Ok("jpeg".into()),
        "webp" => Ok("webp".into()),
        _ => Err(Error::new(format!(
            "path: unsupported mime type \"{}\"",
            if extension.is_empty() {
                "null".to_string()
            } else {
                format!("image/{extension}")
            }
        ))),
    }
}

/// A locator: elements of a page found by a selector, resolved on each action.
#[derive(Clone)]
pub struct Locator {
    pub(crate) page: Page,
    pub(crate) frame: String,
    pub(crate) selector: String,
}

impl std::fmt::Debug for Locator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "<Locator frame={} selector={:?}>",
            self.frame, self.selector
        )
    }
}

impl PartialEq for Locator {
    fn eq(&self, other: &Self) -> bool {
        self.frame == other.frame && self.selector == other.selector
    }
}

impl Locator {
    /// `Locator(frame, selector, has_text=…, has_not_text=…, has=…, has_not=…, visible=…)`.
    pub(crate) fn new(page: Page, frame: String, selector: String, filter: &Filter) -> Self {
        let mut selector = selector;
        if let Some(text) = &filter.has_text {
            selector.push_str(&format!(
                " >> internal:has-text={}",
                escape_for_text_selector(text, false)
            ));
        }
        if let Some(text) = &filter.has_not_text {
            selector.push_str(&format!(
                " >> internal:has-not-text={}",
                escape_for_text_selector(text, false)
            ));
        }
        if let Some(inner) = &filter.has {
            selector.push_str(&format!(
                " >> internal:has={}",
                json_string(&inner.selector)
            ));
        }
        if let Some(inner) = &filter.has_not {
            selector.push_str(&format!(
                " >> internal:has-not={}",
                json_string(&inner.selector)
            ));
        }
        if let Some(visible) = filter.visible {
            selector.push_str(&format!(" >> visible={visible}"));
        }
        Self {
            page,
            frame,
            selector,
        }
    }

    fn derived(&self, selector: String) -> Self {
        Self::new(
            self.page.clone(),
            self.frame.clone(),
            selector,
            &Filter::default(),
        )
    }

    /// The selector the server receives.
    pub fn selector(&self) -> &str {
        &self.selector
    }

    /// The page the locator belongs to.
    pub fn page(&self) -> &Page {
        &self.page
    }

    /// `locator(selector)`: elements matching `selector` inside these.
    pub fn locator(&self, selector: &str) -> Locator {
        self.locator_with(selector, Filter::default())
    }

    /// `locator(selector, has_text=…, has=…)`.
    pub fn locator_with(&self, selector: &str, filter: Filter) -> Locator {
        Self::new(
            self.page.clone(),
            self.frame.clone(),
            format!("{} >> {selector}", self.selector),
            &filter,
        )
    }

    /// `locator(other_locator)`: `other` searched inside these elements.
    pub fn chain(&self, other: &Locator) -> Locator {
        self.derived(format!(
            "{} >> internal:chain={}",
            self.selector,
            json_string(&other.selector)
        ))
    }

    /// `get_by_role(role, name=…, exact=…, checked=…, …)` inside these elements.
    pub fn get_by_role(&self, role: &str, options: &RoleOptions) -> Locator {
        self.locator(&get_by_role_selector(role, options))
    }

    /// `get_by_text(text, exact=…)` inside these elements.
    pub fn get_by_text(&self, text: impl Into<TextMatch>, exact: bool) -> Locator {
        self.locator(&get_by_text_selector(&text.into(), Some(exact)))
    }

    /// `get_by_label(text, exact=…)` inside these elements.
    pub fn get_by_label(&self, text: impl Into<TextMatch>, exact: bool) -> Locator {
        self.locator(&get_by_label_selector(&text.into(), Some(exact)))
    }

    /// `filter(has_text=…, has_not_text=…, has=…, has_not=…, visible=…)`.
    pub fn filter(&self, filter: Filter) -> Locator {
        Self::new(
            self.page.clone(),
            self.frame.clone(),
            self.selector.clone(),
            &filter,
        )
    }

    /// `.first`.
    pub fn first(&self) -> Locator {
        self.derived(format!("{} >> nth=0", self.selector))
    }

    /// `.last`.
    pub fn last(&self) -> Locator {
        self.derived(format!("{} >> nth=-1", self.selector))
    }

    /// `nth(index)`; negative counts from the end.
    pub fn nth(&self, index: i64) -> Locator {
        self.derived(format!("{} >> nth={index}", self.selector))
    }

    fn call(&self, api: &str, method: &str, params: Value, timeout: f64) -> Result<Value> {
        self.page
            .conn()
            .call(&self.frame, method, params, timeout)
            .map_err(|error| error.in_call(api))
    }

    fn timeout(&self, timeout: Option<f64>) -> f64 {
        self.page.timeout(timeout)
    }

    /// `count()`: how many elements match now.
    ///
    /// # Errors
    /// When the page is gone or the selector is invalid.
    pub fn count(&self) -> Result<usize> {
        let result = self.call(
            "Locator.count",
            "queryCount",
            json!({"selector": self.selector}),
            NO_TIMEOUT,
        )?;
        Ok(result
            .get("value")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize)
    }

    /// `all()`: a locator for each element matching now.
    ///
    /// # Errors
    /// As [`Locator::count`].
    pub fn all(&self) -> Result<Vec<Locator>> {
        Ok((0..self.count()?)
            .map(|index| self.nth(index as i64))
            .collect())
    }

    /// `click()`.
    ///
    /// # Errors
    /// `TimeoutError` when the one element is not actionable in time; `Error`
    /// when the selector matches several (strict mode).
    pub fn click(&self) -> Result<()> {
        self.click_with(Click::default())
    }

    /// `click(timeout=…, force=…, …)`.
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn click_with(&self, options: Click) -> Result<()> {
        let params = json!({
            "selector": self.selector,
            "strict": true,
            "force": options.force,
            "noWaitAfter": options.no_wait_after,
            "modifiers": options.modifiers,
            "position": options.position.map(|p| json!({"x": p.x, "y": p.y})),
            "delay": options.delay,
            "button": options.button,
            "clickCount": options.click_count,
            "trial": options.trial,
        });
        self.call(
            "Locator.click",
            "click",
            params,
            self.timeout(options.timeout),
        )
        .map(drop)
    }

    fn check_call(&self, api: &str, method: &str, options: Check) -> Result<()> {
        let params = json!({
            "selector": self.selector,
            "strict": true,
            "force": options.force,
            "position": options.position.map(|p| json!({"x": p.x, "y": p.y})),
            "trial": options.trial,
        });
        self.call(api, method, params, self.timeout(options.timeout))
            .map(drop)
    }

    /// `check()`: checks a checkbox or radio, and fails when it did not get checked.
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn check(&self) -> Result<()> {
        self.check_with(Check::default())
    }

    /// `check(timeout=…, force=…)`.
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn check_with(&self, options: Check) -> Result<()> {
        self.check_call("Locator.check", "check", options)
    }

    /// `uncheck()`.
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn uncheck(&self) -> Result<()> {
        self.uncheck_with(Check::default())
    }

    /// `uncheck(timeout=…, force=…)`.
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn uncheck_with(&self, options: Check) -> Result<()> {
        self.check_call("Locator.uncheck", "uncheck", options)
    }

    fn fill_call(&self, api: &str, value: &str, options: Fill) -> Result<()> {
        let params = json!({"selector": self.selector, "strict": true, "value": value, "force": options.force});
        self.call(api, "fill", params, self.timeout(options.timeout))
            .map(drop)
    }

    /// `fill(value)`.
    ///
    /// # Errors
    /// As [`Locator::click`], or when the element is not an input.
    pub fn fill(&self, value: &str) -> Result<()> {
        self.fill_call("Locator.fill", value, Fill::default())
    }

    /// `fill(value, timeout=…, force=…)`.
    ///
    /// # Errors
    /// As [`Locator::fill`].
    pub fn fill_with(&self, value: &str, options: Fill) -> Result<()> {
        self.fill_call("Locator.fill", value, options)
    }

    /// `clear()`: fills the empty string.
    ///
    /// # Errors
    /// As [`Locator::fill`].
    pub fn clear(&self) -> Result<()> {
        self.fill_call("Locator.clear", "", Fill::default())
    }

    /// `press(key)`: `Enter`, `Space`, `Control+A`…
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn press(&self, key: &str) -> Result<()> {
        self.press_with(key, Press::default())
    }

    /// `press(key, timeout=…, delay=…)`.
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn press_with(&self, key: &str, options: Press) -> Result<()> {
        let params = json!({
            "selector": self.selector,
            "strict": true,
            "key": key,
            "delay": options.delay,
            "noWaitAfter": options.no_wait_after,
        });
        self.call(
            "Locator.press",
            "press",
            params,
            self.timeout(options.timeout),
        )
        .map(drop)
    }

    fn type_call(&self, api: &str, text: &str, options: Press) -> Result<()> {
        let params = json!({"selector": self.selector, "strict": true, "text": text, "delay": options.delay});
        self.call(api, "type", params, self.timeout(options.timeout))
            .map(drop)
    }

    /// `press_sequentially(text)`: focuses the element and types each key.
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn press_sequentially(&self, text: &str) -> Result<()> {
        self.type_call("Locator.press_sequentially", text, Press::default())
    }

    /// `press_sequentially(text, delay=…, timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn press_sequentially_with(&self, text: &str, options: Press) -> Result<()> {
        self.type_call("Locator.press_sequentially", text, options)
    }

    /// `type(text)`, the deprecated name of `press_sequentially`.
    ///
    /// # Errors
    /// As [`Locator::click`].
    pub fn type_text(&self, text: &str) -> Result<()> {
        self.type_call("Locator.type", text, Press::default())
    }

    /// `select_option(values)`: selects the options whose value or label is one of `values`.
    ///
    /// # Errors
    /// As [`Locator::click`], or when no option matches in time.
    pub fn select_option(&self, values: &[&str]) -> Result<Vec<String>> {
        self.select_option_with(values, Wait::default())
    }

    /// `select_option(values, timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::select_option`].
    pub fn select_option_with(&self, values: &[&str], options: Wait) -> Result<Vec<String>> {
        let choices: Vec<Value> = values
            .iter()
            .map(|value| json!({"valueOrLabel": value}))
            .collect();
        let params = json!({"selector": self.selector, "strict": true, "options": choices});
        let result = self.call(
            "Locator.select_option",
            "selectOption",
            params,
            self.timeout(options.timeout),
        )?;
        Ok(strings(result.get("values")))
    }

    fn value_call(
        &self,
        api: &str,
        method: &str,
        extra: Option<(&str, &str)>,
        options: Wait,
    ) -> Result<Value> {
        let mut params = json!({"selector": self.selector, "strict": true});
        if let Some((name, value)) = extra {
            params[name] = json!(value);
        }
        let result = self.call(api, method, params, self.timeout(options.timeout))?;
        Ok(result.get("value").cloned().unwrap_or(Value::Null))
    }

    /// `inner_text()`.
    ///
    /// # Errors
    /// `TimeoutError` when no single element appears in time.
    pub fn inner_text(&self) -> Result<String> {
        self.inner_text_with(Wait::default())
    }

    /// `inner_text(timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::inner_text`].
    pub fn inner_text_with(&self, options: Wait) -> Result<String> {
        Ok(self
            .value_call("Locator.inner_text", "innerText", None, options)?
            .as_str()
            .unwrap_or_default()
            .to_string())
    }

    /// `text_content()`: `None` for a node without text content.
    ///
    /// # Errors
    /// As [`Locator::inner_text`].
    pub fn text_content(&self) -> Result<Option<String>> {
        self.text_content_with(Wait::default())
    }

    /// `text_content(timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::inner_text`].
    pub fn text_content_with(&self, options: Wait) -> Result<Option<String>> {
        Ok(self
            .value_call("Locator.text_content", "textContent", None, options)?
            .as_str()
            .map(String::from))
    }

    /// `input_value()`.
    ///
    /// # Errors
    /// As [`Locator::inner_text`], or when the element is not an input.
    pub fn input_value(&self) -> Result<String> {
        self.input_value_with(Wait::default())
    }

    /// `input_value(timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::input_value`].
    pub fn input_value_with(&self, options: Wait) -> Result<String> {
        Ok(self
            .value_call("Locator.input_value", "inputValue", None, options)?
            .as_str()
            .unwrap_or_default()
            .to_string())
    }

    /// `get_attribute(name)`: `None` when the element has no such attribute.
    ///
    /// # Errors
    /// As [`Locator::inner_text`].
    pub fn get_attribute(&self, name: &str) -> Result<Option<String>> {
        self.get_attribute_with(name, Wait::default())
    }

    /// `get_attribute(name, timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::inner_text`].
    pub fn get_attribute_with(&self, name: &str, options: Wait) -> Result<Option<String>> {
        Ok(self
            .value_call(
                "Locator.get_attribute",
                "getAttribute",
                Some(("name", name)),
                options,
            )?
            .as_str()
            .map(String::from))
    }

    fn flag(&self, api: &str, method: &str, timeout: f64) -> Result<bool> {
        let result = self.call(
            api,
            method,
            json!({"selector": self.selector, "strict": true}),
            timeout,
        )?;
        Ok(result
            .get("value")
            .and_then(Value::as_bool)
            .unwrap_or_default())
    }

    /// `is_visible()`: now, without waiting.
    ///
    /// # Errors
    /// When the selector matches several elements (strict mode).
    pub fn is_visible(&self) -> Result<bool> {
        self.flag("Locator.is_visible", "isVisible", NO_TIMEOUT)
    }

    /// `is_hidden()`: now, without waiting.
    ///
    /// # Errors
    /// As [`Locator::is_visible`].
    pub fn is_hidden(&self) -> Result<bool> {
        self.flag("Locator.is_hidden", "isHidden", NO_TIMEOUT)
    }

    /// `is_checked()`.
    ///
    /// # Errors
    /// As [`Locator::inner_text`], or when the element is not checkable.
    pub fn is_checked(&self) -> Result<bool> {
        self.is_checked_with(Wait::default())
    }

    /// `is_checked(timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::is_checked`].
    pub fn is_checked_with(&self, options: Wait) -> Result<bool> {
        self.flag(
            "Locator.is_checked",
            "isChecked",
            self.timeout(options.timeout),
        )
    }

    /// `is_enabled()`.
    ///
    /// # Errors
    /// As [`Locator::inner_text`].
    pub fn is_enabled(&self) -> Result<bool> {
        self.is_enabled_with(Wait::default())
    }

    /// `is_enabled(timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::inner_text`].
    pub fn is_enabled_with(&self, options: Wait) -> Result<bool> {
        self.flag(
            "Locator.is_enabled",
            "isEnabled",
            self.timeout(options.timeout),
        )
    }

    /// `is_disabled()`.
    ///
    /// # Errors
    /// As [`Locator::inner_text`].
    pub fn is_disabled(&self) -> Result<bool> {
        self.is_disabled_with(Wait::default())
    }

    /// `is_disabled(timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::inner_text`].
    pub fn is_disabled_with(&self, options: Wait) -> Result<bool> {
        self.flag(
            "Locator.is_disabled",
            "isDisabled",
            self.timeout(options.timeout),
        )
    }

    /// `wait_for()`: until one element is visible.
    ///
    /// # Errors
    /// `TimeoutError` with the server's call log.
    pub fn wait_for(&self) -> Result<()> {
        self.wait_for_with(WaitFor::default())
    }

    /// `wait_for(state=…, timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::wait_for`].
    pub fn wait_for_with(&self, options: WaitFor) -> Result<()> {
        let params = json!({
            "selector": self.selector,
            "strict": true,
            "omitReturnValue": true,
            "state": options.state.map(WaitState::as_str),
        });
        self.call(
            "Locator.wait_for",
            "waitForSelector",
            params,
            self.timeout(options.timeout),
        )
        .map(drop)
    }

    /// `element_handle()`: a handle to the one element, once attached.
    ///
    /// # Errors
    /// As [`Locator::wait_for`].
    pub fn element_handle(&self) -> Result<ElementHandle> {
        self.element_handle_with(Wait::default())
    }

    /// `element_handle(timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::wait_for`].
    pub fn element_handle_with(&self, options: Wait) -> Result<ElementHandle> {
        self.attached("Locator.element_handle", self.timeout(options.timeout))
    }

    fn attached(&self, api: &str, timeout: f64) -> Result<ElementHandle> {
        let params = json!({"selector": self.selector, "strict": true, "state": "attached"});
        let result = self.call(api, "waitForSelector", params, timeout)?;
        let guid = result
            .get("element")
            .and_then(|element| element.get("guid"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                Error::new(format!(
                    "Could not resolve {} to DOM Element",
                    self.selector
                ))
                .in_call(api)
            })?;
        Ok(ElementHandle::new(
            self.page.conn().clone(),
            guid.to_string(),
        ))
    }

    /// `_with_element`: runs `task` on the one element, with what is left of
    /// the timeout (0, no timeout, when there was none), then releases it.
    fn with_element<T>(
        &self,
        api: &str,
        timeout: Option<f64>,
        task: impl FnOnce(&ElementHandle, f64) -> Result<T>,
    ) -> Result<T> {
        let timeout = self.timeout(timeout);
        let started = std::time::Instant::now();
        let handle = self.attached(api, timeout)?;
        let left = if timeout > 0.0 {
            (timeout - started.elapsed().as_secs_f64() * 1000.0).max(1.0)
        } else {
            NO_TIMEOUT
        };
        let result = task(&handle, left).map_err(|error| error.in_call(api));
        let _ = handle.dispose();
        result
    }

    /// `bounding_box()`: `None` when the element is not drawn.
    ///
    /// # Errors
    /// As [`Locator::wait_for`].
    pub fn bounding_box(&self) -> Result<Option<Rect>> {
        self.bounding_box_with(Wait::default())
    }

    /// `bounding_box(timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::wait_for`].
    pub fn bounding_box_with(&self, options: Wait) -> Result<Option<Rect>> {
        self.with_element("Locator.bounding_box", options.timeout, |handle, _| {
            let result = handle.raw_call("boundingBox", json!({}), NO_TIMEOUT)?;
            Ok(result.get("value").and_then(Rect::from_json))
        })
    }

    /// `scroll_into_view_if_needed()`.
    ///
    /// # Errors
    /// As [`Locator::wait_for`], or when the element never becomes stable.
    pub fn scroll_into_view_if_needed(&self) -> Result<()> {
        self.scroll_into_view_if_needed_with(Wait::default())
    }

    /// `scroll_into_view_if_needed(timeout=…)`.
    ///
    /// # Errors
    /// As [`Locator::scroll_into_view_if_needed`].
    pub fn scroll_into_view_if_needed_with(&self, options: Wait) -> Result<()> {
        self.with_element(
            "Locator.scroll_into_view_if_needed",
            options.timeout,
            |handle, left| {
                handle
                    .raw_call("scrollIntoViewIfNeeded", json!({}), left)
                    .map(drop)
            },
        )
    }

    /// `evaluate(expression)`: runs the page function with the element as its argument.
    ///
    /// # Errors
    /// As [`Locator::wait_for`], or the page function's error.
    pub fn evaluate(&self, expression: &str) -> Result<Value> {
        self.evaluate_inner(expression, None)
    }

    /// `evaluate(expression, arg)`: the function receives the element and `arg`.
    ///
    /// # Errors
    /// As [`Locator::evaluate`].
    pub fn evaluate_with(&self, expression: &str, arg: impl Into<Arg>) -> Result<Value> {
        self.evaluate_inner(expression, Some(arg.into()))
    }

    fn evaluate_inner(&self, expression: &str, arg: Option<Arg>) -> Result<Value> {
        self.with_element("Locator.evaluate", None, |handle, _| {
            handle.evaluate_raw(expression, arg.as_ref())
        })
    }

    /// `evaluate_all(expression)`: runs the page function with the array of
    /// all matching elements.
    ///
    /// # Errors
    /// The page function's error.
    pub fn evaluate_all(&self, expression: &str) -> Result<Value> {
        self.eval_all("Locator.evaluate_all", expression, None)
    }

    /// `evaluate_all(expression, arg)`.
    ///
    /// # Errors
    /// As [`Locator::evaluate_all`].
    pub fn evaluate_all_with(&self, expression: &str, arg: impl Into<Arg>) -> Result<Value> {
        self.eval_all("Locator.evaluate_all", expression, Some(arg.into()))
    }

    fn eval_all(&self, api: &str, expression: &str, arg: Option<Arg>) -> Result<Value> {
        let params = json!({
            "selector": self.selector,
            "expression": expression,
            "arg": serialize_argument(arg.as_ref()),
        });
        let result = self.call(api, "evalOnSelectorAll", params, NO_TIMEOUT)?;
        parse_serialized_value(result.get("value").unwrap_or(&Value::Null))
            .map_err(|message| Error::new(message).in_call(api))
    }

    /// `all_inner_texts()`.
    ///
    /// # Errors
    /// When the page is gone.
    pub fn all_inner_texts(&self) -> Result<Vec<String>> {
        Ok(strings(Some(&self.eval_all(
            "Locator.all_inner_texts",
            "ee => ee.map(e => e.innerText)",
            None,
        )?)))
    }

    /// `all_text_contents()`.
    ///
    /// # Errors
    /// When the page is gone.
    pub fn all_text_contents(&self) -> Result<Vec<String>> {
        Ok(strings(Some(&self.eval_all(
            "Locator.all_text_contents",
            "ee => ee.map(e => e.textContent || '')",
            None,
        )?)))
    }

    /// `screenshot(path=…, mask=…, mask_color=…, …)`: the one element's image.
    ///
    /// # Errors
    /// As [`Locator::wait_for`], or when the path's type is not an image type.
    pub fn screenshot(&self, options: Screenshot) -> Result<Vec<u8>> {
        let params = options.params(false)?;
        self.with_element("Locator.screenshot", options.timeout, |handle, left| {
            let result = handle.raw_call("screenshot", params, left)?;
            options.finish(&result)
        })
    }
}

/// The strings of a JSON array; other items are left out.
fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}
