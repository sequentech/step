// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The pure parts of Playwright's client: selector builders and escapes, the
//! `SerializedValue` format of `evaluate` arguments and results, URL globs and
//! error texts. Ported from the Python client 1.65.3 (`_impl/isomorphic/
//! locator_utils.py`, `string_utils.py`, `url_match.py`, `protocol/
//! serializers.py`, `js_handle.py`, `errors.py`), so the selectors and values
//! the server receives are the ones the Python client sends.

use serde_json::{json, Map, Value};

/// Text to match: a string (case-insensitive substring, or whole-string when
/// `exact`) or a JavaScript regular expression, like Python's `str | re.Pattern`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextMatch {
    /// A plain string.
    Text(String),
    /// A regular expression: its source and its `i`, `s` and `m` flags.
    Regex {
        /// The pattern source, as `re.Pattern.pattern`.
        pattern: String,
        /// `re.IGNORECASE`, the `i` flag.
        ignore_case: bool,
        /// `re.DOTALL`, the `s` flag.
        dot_all: bool,
        /// `re.MULTILINE`, the `m` flag.
        multiline: bool,
    },
}

impl TextMatch {
    /// `re.compile(pattern)`.
    pub fn regex(pattern: impl Into<String>) -> Self {
        Self::regex_flags(pattern, "")
    }

    /// `re.compile(pattern, flags)` with JavaScript flag letters `i`, `s`, `m`.
    pub fn regex_flags(pattern: impl Into<String>, flags: &str) -> Self {
        Self::Regex {
            pattern: pattern.into(),
            ignore_case: flags.contains('i'),
            dot_all: flags.contains('s'),
            multiline: flags.contains('m'),
        }
    }

    /// The regex matching `text` whole, ignoring surrounding white space:
    /// `re.compile(rf"^\s*{re.escape(text)}\s*$")`, which the battery uses as
    /// its exact-title filter.
    pub fn trimmed_exact(text: &str) -> Self {
        Self::regex(format!(r"^\s*{}\s*$", regex_escape(text)))
    }
}

impl From<&str> for TextMatch {
    fn from(text: &str) -> Self {
        Self::Text(text.to_string())
    }
}

impl From<String> for TextMatch {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&String> for TextMatch {
    fn from(text: &String) -> Self {
        Self::Text(text.clone())
    }
}

/// `JSON.stringify` of a string, which leaves non-ASCII characters as they are
/// (Python's `json.dumps(text, ensure_ascii=False)`).
pub fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| format!("\"{text}\""))
}

fn regex_flags(ignore_case: bool, dot_all: bool, multiline: bool) -> String {
    let mut flags = String::new();
    if ignore_case {
        flags.push('i');
    }
    if dot_all {
        flags.push('s');
    }
    if multiline {
        flags.push('m');
    }
    flags
}

/// `escape_regex_for_selector`: `/source/flags`, with an unescaped quote
/// escaped and `>>` kept from splitting the selector.
fn escape_regex_for_selector(pattern: &str, flags: &str) -> String {
    // Python: re.sub(r'(^|[^\\])(\\\\)*(["\'`])', r"\1\2\\\3", pattern). The
    // regex crate matches leftmost-first without overlaps, as `re.sub` does.
    static QUOTE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        #[allow(clippy::expect_used)]
        regex::Regex::new(r#"(^|[^\\])((?:\\\\)*)(["'`])"#).expect("valid pattern")
    });
    let escaped = QUOTE
        .replace_all(pattern, "${1}${2}\\${3}")
        .replace(">>", "\\>\\>");
    format!("/{escaped}/{flags}")
}

/// `escape_for_text_selector`: a JSON string with `s` (exact) or `i`, or a regex.
pub fn escape_for_text_selector(text: &TextMatch, exact: bool) -> String {
    match text {
        TextMatch::Text(text) => format!("{}{}", json_string(text), if exact { "s" } else { "i" }),
        TextMatch::Regex {
            pattern,
            ignore_case,
            dot_all,
            multiline,
        } => escape_regex_for_selector(pattern, &regex_flags(*ignore_case, *dot_all, *multiline)),
    }
}

/// `escape_for_attribute_selector`: a quoted value with `\` and `"` escaped,
/// then `s` or `i`, or a regex.
pub fn escape_for_attribute_selector(value: &TextMatch, exact: bool) -> String {
    match value {
        TextMatch::Text(text) => format!(
            "\"{}\"{}",
            text.replace('\\', "\\\\").replace('"', "\\\""),
            if exact { "s" } else { "i" }
        ),
        regex @ TextMatch::Regex { .. } => escape_for_text_selector(regex, exact),
    }
}

/// The options of `get_by_role`, as the Python keyword arguments.
#[derive(Clone, Debug, Default)]
pub struct RoleOptions {
    /// `checked=`.
    pub checked: Option<bool>,
    /// `disabled=`.
    pub disabled: Option<bool>,
    /// `expanded=`.
    pub expanded: Option<bool>,
    /// `include_hidden=`.
    pub include_hidden: Option<bool>,
    /// `level=`.
    pub level: Option<i64>,
    /// `name=`: the accessible name.
    pub name: Option<TextMatch>,
    /// `pressed=`.
    pub pressed: Option<bool>,
    /// `selected=`.
    pub selected: Option<bool>,
    /// `exact=`: whether `name` (and `description`) match whole and case-sensitively.
    pub exact: Option<bool>,
    /// `description=`: the accessible description.
    pub description: Option<TextMatch>,
}

impl RoleOptions {
    /// `name=name`.
    pub fn name(name: impl Into<TextMatch>) -> Self {
        Self {
            name: Some(name.into()),
            ..Self::default()
        }
    }

    /// `name=name, exact=True`.
    pub fn exact_name(name: impl Into<TextMatch>) -> Self {
        Self {
            name: Some(name.into()),
            exact: Some(true),
            ..Self::default()
        }
    }
}

fn js_bool(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

/// `get_by_role_selector`: `internal:role=<role>[prop=value]…`.
pub fn get_by_role_selector(role: &str, options: &RoleOptions) -> String {
    let exact = options.exact.unwrap_or(false);
    let mut props: Vec<(&str, String)> = Vec::new();
    if let Some(checked) = options.checked {
        props.push(("checked", js_bool(checked).into()));
    }
    if let Some(disabled) = options.disabled {
        props.push(("disabled", js_bool(disabled).into()));
    }
    if let Some(selected) = options.selected {
        props.push(("selected", js_bool(selected).into()));
    }
    if let Some(expanded) = options.expanded {
        props.push(("expanded", js_bool(expanded).into()));
    }
    if let Some(include_hidden) = options.include_hidden {
        props.push(("include-hidden", js_bool(include_hidden).into()));
    }
    if let Some(level) = options.level {
        props.push(("level", level.to_string()));
    }
    if let Some(name) = &options.name {
        props.push(("name", escape_for_attribute_selector(name, exact)));
    }
    if let Some(description) = &options.description {
        props.push((
            "description",
            escape_for_attribute_selector(description, exact),
        ));
    }
    if let Some(pressed) = options.pressed {
        props.push(("pressed", js_bool(pressed).into()));
    }
    let props: String = props
        .iter()
        .map(|(name, value)| format!("[{name}={value}]"))
        .collect();
    format!("internal:role={role}{props}")
}

/// `get_by_text_selector`: `internal:text=…`.
pub fn get_by_text_selector(text: &TextMatch, exact: Option<bool>) -> String {
    format!(
        "internal:text={}",
        escape_for_text_selector(text, exact.unwrap_or(false))
    )
}

/// `get_by_label_selector`: `internal:label=…`.
pub fn get_by_label_selector(text: &TextMatch, exact: Option<bool>) -> String {
    format!(
        "internal:label={}",
        escape_for_text_selector(text, exact.unwrap_or(false))
    )
}

/// Python's `re.escape`: a backslash before each of `()[]{}?*+-|^$\.&~# \t\n\r\v\f`.
pub fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "()[]{}?*+-|^$\\.&~# \t\n\r\u{b}\u{c}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `String(value)` in JavaScript for a number of milliseconds: `500`, `0.5`.
pub fn js_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// `glob_to_regex_pattern`: a URL glob (`**/login`, `*.js`, `{a,b}`) as a
/// regex source. No base URL is resolved: contexts here have no `base_url`.
///
/// # Errors
/// For a nested or unmatched `{` or `}`, with Playwright's message.
pub fn glob_to_regex_pattern(glob: &str) -> Result<String, String> {
    const ESCAPED: &str = "$^+.*()|\\?{}[]";
    let chars: Vec<char> = glob.chars().collect();
    let mut tokens = String::from("^");
    let mut in_group = false;
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        if c == '\\' && i + 1 < chars.len() {
            if let Some(&next) = chars.get(i + 1) {
                if ESCAPED.contains(next) {
                    tokens.push('\\');
                }
                tokens.push(next);
            }
            i += 1;
        } else if c == '*' {
            let before = if i > 0 {
                chars.get(i - 1).copied()
            } else {
                None
            };
            let mut stars = 1;
            while chars.get(i + 1) == Some(&'*') {
                stars += 1;
                i += 1;
            }
            if stars > 1 {
                if chars.get(i + 1) == Some(&'/') {
                    tokens.push_str(if before == Some('/') {
                        "((.+/)|)"
                    } else {
                        "(.*/)"
                    });
                    i += 1;
                } else {
                    tokens.push_str("(.*)");
                }
            } else {
                tokens.push_str("([^/]*)");
            }
        } else if c == '{' {
            if in_group {
                return Err(format!(
                    "Invalid glob pattern {}: nested '{{' is not supported",
                    json_string(glob)
                ));
            }
            in_group = true;
            tokens.push('(');
        } else if c == '}' {
            if !in_group {
                return Err(format!(
                    "Invalid glob pattern {}: unmatched '}}'",
                    json_string(glob)
                ));
            }
            in_group = false;
            tokens.push(')');
        } else if c == ',' {
            tokens.push_str(if in_group { "|" } else { "\\," });
        } else {
            if ESCAPED.contains(c) {
                tokens.push('\\');
            }
            tokens.push(c);
        }
        i += 1;
    }
    if in_group {
        return Err(format!(
            "Invalid glob pattern {}: unmatched '{{'",
            json_string(glob)
        ));
    }
    tokens.push('$');
    Ok(tokens)
}

/// An `evaluate` argument: a JSON value, or a handle to a page object
/// (`ElementHandle`, `JSHandle`) which the page function receives as the object.
#[derive(Clone, Debug)]
pub enum Arg {
    /// A value, serialized like Python's `serialize_value`.
    Value(Value),
    /// A handle, by its object id.
    Handle(String),
}

impl From<Value> for Arg {
    fn from(value: Value) -> Self {
        Arg::Value(value)
    }
}

impl From<&str> for Arg {
    fn from(text: &str) -> Self {
        Arg::Value(Value::String(text.into()))
    }
}

impl From<String> for Arg {
    fn from(text: String) -> Self {
        Arg::Value(Value::String(text))
    }
}

impl From<bool> for Arg {
    fn from(value: bool) -> Self {
        Arg::Value(Value::Bool(value))
    }
}

impl From<i64> for Arg {
    fn from(value: i64) -> Self {
        Arg::Value(json!(value))
    }
}

impl From<f64> for Arg {
    fn from(value: f64) -> Self {
        Arg::Value(json!(value))
    }
}

/// `serialize_argument(arg)`: `{"value": SerializedValue, "handles": [{guid}]}`.
pub fn serialize_argument(arg: Option<&Arg>) -> Value {
    match arg {
        None => json!({"value": {"v": "null"}, "handles": []}),
        Some(Arg::Handle(guid)) => json!({"value": {"h": 0}, "handles": [{"guid": guid}]}),
        Some(Arg::Value(value)) => {
            let mut last_id = 0;
            json!({"value": serialize_value(value, &mut last_id), "handles": []})
        }
    }
}

/// `serialize_value` of a JSON value; arrays and objects take ids in visiting order.
pub fn serialize_value(value: &Value, last_id: &mut u64) -> Value {
    match value {
        Value::Null => json!({"v": "null"}),
        Value::Bool(b) => json!({"b": b}),
        Value::Number(number) => {
            if let Some(f) = number.as_f64().filter(|_| number.is_f64()) {
                if f == 0.0 && f.is_sign_negative() {
                    return json!({"v": "-0"});
                }
            }
            json!({ "n": number })
        }
        Value::String(text) => json!({ "s": text }),
        Value::Array(items) => {
            *last_id = last_id.saturating_add(1);
            let id = *last_id;
            let items: Vec<Value> = items
                .iter()
                .map(|item| serialize_value(item, last_id))
                .collect();
            json!({"a": items, "id": id})
        }
        Value::Object(map) => {
            *last_id = last_id.saturating_add(1);
            let id = *last_id;
            let entries: Vec<Value> = map
                .iter()
                .map(|(key, item)| json!({"k": key, "v": serialize_value(item, last_id)}))
                .collect();
            json!({"o": entries, "id": id})
        }
    }
}

/// `parse_serialized_value` into JSON. JavaScript values JSON cannot hold
/// become their nearest JSON form: `undefined`, `NaN` and `±Infinity` are
/// `null`, dates and URLs their strings, a regex `"/source/flags"`, an error
/// `{"name", "message", "stack"}`, a typed array its numbers.
///
/// # Errors
/// For a handle or a value of an unknown shape, with the client's message.
pub fn parse_serialized_value(value: &Value) -> Result<Value, String> {
    let mut refs = std::collections::HashMap::new();
    parse_inner(value, &mut refs)
}

fn parse_inner(
    value: &Value,
    refs: &mut std::collections::HashMap<u64, Value>,
) -> Result<Value, String> {
    let Some(object) = value.as_object() else {
        return Err(format!(
            "Attempting to deserialize unexpected value: {value}"
        ));
    };
    if let Some(id) = object.get("ref").and_then(Value::as_u64) {
        return Ok(refs.get(&id).cloned().unwrap_or(Value::Null));
    }
    if let Some(n) = object.get("n") {
        return Ok(n.clone());
    }
    if let Some(s) = object.get("s") {
        return Ok(s.clone());
    }
    if let Some(b) = object.get("b") {
        return Ok(b.clone());
    }
    if let Some(v) = object.get("v").and_then(Value::as_str) {
        return Ok(if v == "-0" { json!(-0.0) } else { Value::Null });
    }
    if let Some(d) = object.get("d") {
        return Ok(d.clone());
    }
    if let Some(u) = object.get("u") {
        return Ok(u.clone());
    }
    if let Some(bi) = object.get("bi").and_then(Value::as_str) {
        return Ok(bi
            .parse::<i64>()
            .map(|n| json!(n))
            .unwrap_or_else(|_| json!(bi)));
    }
    if let Some(e) = object.get("e") {
        return Ok(json!({"name": e.get("n"), "message": e.get("m"), "stack": e.get("s")}));
    }
    if let Some(r) = object.get("r") {
        let pattern = r.get("p").and_then(Value::as_str).unwrap_or_default();
        let flags = r.get("f").and_then(Value::as_str).unwrap_or_default();
        return Ok(json!(format!("/{pattern}/{flags}")));
    }
    if let Some(ta) = object.get("ta") {
        return parse_typed_array(ta);
    }
    let id = object.get("id").and_then(Value::as_u64);
    if let Some(items) = object.get("a").and_then(Value::as_array) {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            out.push(parse_inner(item, refs)?);
        }
        let out = Value::Array(out);
        if let Some(id) = id {
            refs.insert(id, out.clone());
        }
        return Ok(out);
    }
    if let Some(entries) = object.get("o").and_then(Value::as_array) {
        let mut out = Map::new();
        for entry in entries {
            let key = entry
                .get("k")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let item = entry.get("v").unwrap_or(&Value::Null);
            out.insert(key, parse_inner(item, refs)?);
        }
        let out = Value::Object(out);
        if let Some(id) = id {
            refs.insert(id, out.clone());
        }
        return Ok(out);
    }
    if object.contains_key("h") {
        return Err("Unexpected handle".into());
    }
    if let Some(name) = object.get("fn") {
        return Ok(name.clone());
    }
    Err(format!(
        "Attempting to deserialize unexpected value: {value}"
    ))
}

fn parse_typed_array(ta: &Value) -> Result<Value, String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(ta.get("b").and_then(Value::as_str).unwrap_or_default())
        .map_err(|error| error.to_string())?;
    let kind = ta.get("k").and_then(Value::as_str).unwrap_or("ui8");
    let numbers: Vec<Value> = match kind {
        "i8" => bytes.iter().map(|&b| json!(b as i8)).collect(),
        "ui8" | "ui8c" => bytes.iter().map(|&b| json!(b)).collect(),
        "i16" | "ui16" | "i32" | "ui32" | "f32" | "f64" | "bi64" | "bui64" => {
            let width = match kind {
                "i16" | "ui16" => 2,
                "i32" | "ui32" | "f32" => 4,
                _ => 8,
            };
            bytes
                .chunks_exact(width)
                .map(|chunk| {
                    let mut raw = [0u8; 8];
                    for (slot, byte) in raw.iter_mut().zip(chunk) {
                        *slot = *byte;
                    }
                    match kind {
                        "i16" => json!(i16::from_le_bytes([raw[0], raw[1]])),
                        "ui16" => json!(u16::from_le_bytes([raw[0], raw[1]])),
                        "i32" => json!(i32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])),
                        "ui32" => json!(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])),
                        "f32" => json!(f32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]])),
                        "f64" => json!(f64::from_le_bytes(raw)),
                        "bi64" => json!(i64::from_le_bytes(raw)),
                        _ => json!(u64::from_le_bytes(raw)),
                    }
                })
                .collect()
        }
        other => return Err(format!("Unknown typed array kind {other}")),
    };
    Ok(Value::Array(numbers))
}

/// `to_snake_case`: `acceptDownloads` → `accept_downloads`.
pub fn to_snake_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (index, &c) in chars.iter().enumerate() {
        let previous = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
        let next = chars.get(index + 1).copied();
        let after_lower_or_digit =
            previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit());
        let starts_word = index > 0 && next.is_some_and(|n| n.is_ascii_lowercase());
        if c.is_ascii_uppercase() && (after_lower_or_digit || starts_word) {
            out.push('_');
        }
        out.push(c);
    }
    out.to_lowercase()
}

/// `patch_error_message`: the server's option names as the Python API names them.
pub fn patch_error_message(message: &str) -> String {
    static OPTION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        #[allow(clippy::expect_used)]
        regex::Regex::new(r"^(\w+)(: expected (?s:.*))").expect("valid pattern")
    });
    let message = match OPTION.captures(message) {
        Some(found) => format!(
            "{}{}",
            to_snake_case(found.get(1).map_or("", |m| m.as_str())),
            found.get(2).map_or("", |m| m.as_str())
        ),
        None => message.to_string(),
    };
    message.replace(
        "Pass { acceptDownloads: true }",
        "Pass 'accept_downloads=True'",
    )
}

/// `format_call_log`: the server's call log under the message, when it has one.
pub fn format_call_log(log: &[String]) -> String {
    if log.iter().all(String::is_empty) {
        return String::new();
    }
    format!("\nCall log:\n{}\n", log.join("\n"))
}

/// `format_log_recording`: a client-side waiter's log under its message.
pub fn format_log_recording(log: &[String]) -> String {
    if log.is_empty() {
        return String::new();
    }
    let header = " logs ";
    let left = (60 - header.len()) / 2;
    let right = 60 - header.len() - left;
    format!(
        "\n{}{header}{}\n{}\n{}",
        "=".repeat(left),
        "=".repeat(right),
        log.join("\n"),
        "=".repeat(60)
    )
}

/// A URL without its query and fragment, for logs: OAuth codes and tokens
/// travel there.
pub fn url_without_query(url: &str) -> String {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    url.get(..end).unwrap_or(url).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expectations recorded once from Playwright's Python client 1.65.3 (selectors,
    /// escapes and serialized values); kept as fixed data.
    fn expectations() -> Value {
        #[allow(clippy::expect_used)]
        serde_json::from_str(include_str!("testdata/python-1.65.3.json")).expect("valid JSON")
    }

    fn text_match(spec: &Value) -> TextMatch {
        match spec.get("text").and_then(Value::as_str) {
            Some(text) => TextMatch::from(text),
            None => TextMatch::regex_flags(
                spec["regex"].as_str().unwrap_or_default(),
                spec.get("flags")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
        }
    }

    fn cases<'a>(all: &'a Value, name: &str) -> &'a Vec<Value> {
        #[allow(clippy::expect_used)]
        all[name].as_array().expect("cases")
    }

    #[test]
    fn text_and_attribute_escapes_match_python() {
        let all = expectations();
        for case in cases(&all, "text_selector") {
            let exact = case["exact"].as_bool().unwrap_or_default();
            assert_eq!(
                escape_for_text_selector(&text_match(&case["input"]), exact),
                case["out"],
                "{case}"
            );
        }
        for case in cases(&all, "attribute_selector") {
            let exact = case["exact"].as_bool().unwrap_or_default();
            assert_eq!(
                escape_for_attribute_selector(&text_match(&case["input"]), exact),
                case["out"],
                "{case}"
            );
        }
    }

    #[test]
    fn role_selectors_match_python() {
        let all = expectations();
        for case in cases(&all, "role") {
            let options = &case["options"];
            let flag = |name: &str| options.get(name).and_then(Value::as_bool);
            let role = RoleOptions {
                checked: flag("checked"),
                disabled: flag("disabled"),
                expanded: flag("expanded"),
                include_hidden: flag("include_hidden"),
                level: options.get("level").and_then(Value::as_i64),
                name: options.get("name").map(text_match),
                pressed: flag("pressed"),
                selected: flag("selected"),
                exact: flag("exact"),
                description: options.get("description").map(text_match),
            };
            assert_eq!(
                get_by_role_selector(case["role"].as_str().unwrap_or_default(), &role),
                case["out"],
                "{case}"
            );
        }
    }

    #[test]
    fn text_and_label_selectors_match_python() {
        let all = expectations();
        for case in cases(&all, "get_by") {
            let text = text_match(&case["input"]);
            let exact = case["exact"].as_bool();
            let built = if case["kind"] == "text" {
                get_by_text_selector(&text, exact)
            } else {
                get_by_label_selector(&text, exact)
            };
            assert_eq!(built, case["out"], "{case}");
        }
    }

    #[test]
    fn values_serialize_like_python() {
        let all = expectations();
        for case in cases(&all, "serialize") {
            let label = case["label"].as_str().unwrap_or_default();
            let value = match label {
                "None" => Value::Null,
                "True" => json!(true),
                "False" => json!(false),
                "nan" | "inf" | "-inf" => continue,
                "-0.0" => json!(-0.0),
                "''" => json!(""),
                other => {
                    let json_text = other
                        .replace('\'', "\"")
                        .replace("None", "null")
                        .replace("True", "true");
                    #[allow(clippy::expect_used)]
                    serde_json::from_str(&json_text).expect("a JSON-like literal")
                }
            };
            assert_eq!(
                serialize_argument(Some(&Arg::Value(value))),
                case["out"],
                "{label}"
            );
        }
        assert_eq!(
            serialize_argument(None),
            json!({"value": {"v": "null"}, "handles": []})
        );
        assert_eq!(
            serialize_argument(Some(&Arg::Handle("element@1".into()))),
            json!({"value": {"h": 0}, "handles": [{"guid": "element@1"}]})
        );
    }

    #[test]
    fn serialized_values_parse_back() {
        let all = expectations();
        for case in cases(&all, "serialize") {
            let parsed = parse_serialized_value(&case["out"]["value"]);
            assert!(parsed.is_ok(), "{case}");
        }
        let nested = json!({"a": [{"n": 1}, {"o": [{"k": "x", "v": {"s": "y"}}], "id": 2}, {"ref": 2}], "id": 1});
        assert_eq!(
            parse_serialized_value(&nested),
            Ok(json!([1, {"x": "y"}, {"x": "y"}]))
        );
        assert_eq!(
            parse_serialized_value(&json!({"v": "undefined"})),
            Ok(Value::Null)
        );
        assert_eq!(
            parse_serialized_value(&json!({"ta": {"b": "AQI=", "k": "ui8"}})),
            Ok(json!([1, 2]))
        );
        assert_eq!(
            parse_serialized_value(&json!({"h": 0})),
            Err("Unexpected handle".into())
        );
    }

    #[test]
    fn regex_escape_matches_python_re_escape() {
        let all = expectations();
        for case in cases(&all, "re_escape") {
            assert_eq!(
                regex_escape(case["input"].as_str().unwrap_or_default()),
                case["out"],
                "{case}"
            );
        }
    }

    #[test]
    fn globs_match_python() {
        let all = expectations();
        for case in cases(&all, "glob") {
            assert_eq!(
                glob_to_regex_pattern(case["input"].as_str().unwrap_or_default()).ok(),
                case["out"].as_str().map(String::from),
                "{case}"
            );
        }
        assert!(glob_to_regex_pattern("{a").is_err());
    }

    #[test]
    fn error_texts_follow_the_python_client() {
        assert_eq!(
            patch_error_message("acceptDownloads: expected boolean"),
            "accept_downloads: expected boolean"
        );
        assert_eq!(format_call_log(&[]), "");
        assert_eq!(
            format_call_log(&["  - waiting for locator(\".x\")".into()]),
            "\nCall log:\n  - waiting for locator(\".x\")\n"
        );
        assert_eq!(
            format_log_recording(&["waiting for event \"download\"".into()]),
            "\n=========================== logs ===========================\nwaiting for event \"download\"\n============================================================"
        );
        assert_eq!(js_number(500.0), "500");
        assert_eq!(js_number(2.5), "2.5");
        assert_eq!(
            url_without_query("http://k/realms/x?code=1#state=2"),
            "http://k/realms/x"
        );
        assert_eq!(to_snake_case("noWaitAfter"), "no_wait_after");
    }
}
