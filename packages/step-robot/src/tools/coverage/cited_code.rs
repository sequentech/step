// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! What a quoted citation may point at: product code, never a comment, a
//! string, a test, a story, generated code or the harness's own sources.
//!
//! A citation is evidence that the product does something: a comment or a
//! string says whatever its author wrote, a test or a story shows what a test
//! does, generated GraphQL types mirror a schema, and the harness's own
//! sources (step-robot, the Election Test Explorer) are the thing being
//! checked. [`refused_path`] refuses such files by their path,
//! [`test_only_module`] a Rust file that only a `#[cfg(test)] mod name;`
//! declares, and [`refused_place`] a quote that starts inside a comment or a
//! string literal, holds no code outside them, or lies in a Rust
//! `#[cfg(test)]` item, found by a small lexer of each cited language
//! ([`classify`]). [`chain_bound`] bounds where a narrowed quote may be found.

use std::path::Path;

/// The packages a citation never cites: the harness itself.
const HARNESS_PACKAGES: [&str; 2] = ["packages/step-robot/", "packages/election-test-explorer/"];

/// Packages of test and load-testing tooling, not the product.
const TOOLING_PACKAGES: [&str; 6] = [
    "packages/test-support/",
    "packages/ui-test-kit/",
    "packages/ui-e2e/",
    "packages/loadtesting/",
    "packages/voting-load/",
    "packages/workbench/",
];

/// Why `path` (a repository path under `packages/`) cannot be cited, or `None`.
pub fn refused_path(path: &str) -> Option<&'static str> {
    if HARNESS_PACKAGES
        .iter()
        .any(|package| path.starts_with(package))
    {
        return Some(
            "which is the battery's own harness, not the product (cite the product's code)",
        );
    }
    if TOOLING_PACKAGES
        .iter()
        .any(|package| path.starts_with(package))
    {
        return Some("which is test or load-testing tooling, not the product's code");
    }
    let parts: Vec<&str> = path.split('/').collect();
    let file = parts.last().copied().unwrap_or_default();
    let directories = &parts[..parts.len().saturating_sub(1)];
    // The battery's own tools that live in a product package (sequent-core's
    // examples/battery_enum_schema.rs, examples/battery_audit_ballot/...).
    if let Some(examples) = parts.iter().position(|part| *part == "examples") {
        if parts[examples + 1..]
            .iter()
            .any(|part| part.starts_with("battery_"))
        {
            return Some("which is one of the battery's own tools, not the product");
        }
    }
    if directories.iter().any(|part| {
        [
            "tests",
            "test",
            "__tests__",
            "__mocks__",
            "__stories__",
            "e2e",
        ]
        .contains(part)
    }) || file.ends_with("_test.rs")
        || file.ends_with("_tests.rs")
        || file == "tests.rs"
        || file.starts_with("test_") && file.ends_with(".py")
        || file.ends_with("_test.py")
        || [".test.", ".spec.", ".stories."]
            .iter()
            .any(|infix| file.contains(infix))
    {
        return Some("which is a test or a story, not the product's code");
    }
    if directories.contains(&"gql")
        || file.contains(".generated.")
        || directories.contains(&"__generated__")
        || directories.contains(&"generated")
    {
        return Some(
            "which is generated code (cite the code that uses it, or the schema's source)",
        );
    }
    if directories
        .iter()
        .any(|part| ["translations", "locales", "i18n"].contains(part))
    {
        return Some(
            "which is a translation table: it says what a text reads, not what the product does",
        );
    }
    None
}

/// Whether the Rust file `path` (a repository path under `root`) is a module
/// that only a `#[cfg(test)] mod name;` declares, itself or through a parent
/// module: its code is a test's.
pub fn test_only_module(root: &Path, path: &str) -> bool {
    test_only_module_at(root, path, 0)
}

fn test_only_module_at(root: &Path, path: &str, depth: usize) -> bool {
    if depth > 12 || !path.ends_with(".rs") {
        return false;
    }
    let Some((directory, file)) = path.rsplit_once('/') else {
        return false;
    };
    let stem = file.trim_end_matches(".rs");
    if ["lib", "main", "build"].contains(&stem) {
        return false;
    }
    // The module's name and the directory its declaring file owns.
    let (name, owner) = if stem == "mod" {
        match directory.rsplit_once('/') {
            Some((parent, name)) => (name, parent),
            None => return false,
        }
    } else {
        (stem, directory)
    };
    let mut candidates = vec![
        format!("{owner}/mod.rs"),
        format!("{owner}/lib.rs"),
        format!("{owner}/main.rs"),
    ];
    if let Some((above, last)) = owner.rsplit_once('/') {
        candidates.push(format!("{above}/{last}.rs"));
    }
    let declaration = regex::Regex::new(&format!(r"\bmod\s+{}\s*;", regex::escape(name)))
        .unwrap_or_else(|_| unreachable!("an escaped module name is a valid pattern"));
    for candidate in candidates {
        let Ok(text) = std::fs::read_to_string(root.join(&candidate)) else {
            continue;
        };
        let kinds = classify(&text, "rs");
        let tested = test_items(&text, &kinds);
        for found in declaration.find_iter(&text) {
            if kinds[found.start()] != Lexeme::Code {
                continue;
            }
            if tested
                .iter()
                .any(|(start, end)| (*start..*end).contains(&found.start()))
            {
                return true;
            }
            return test_only_module_at(root, &candidate, depth + 1);
        }
    }
    false
}

/// What a byte of a source file is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lexeme {
    Code,
    Comment,
    Text,
}

/// The cited languages' syntax, by file extension.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Syntax {
    Rust,
    Script,
    Python,
    Sql,
    GraphQl,
}

fn syntax(extension: &str) -> Option<Syntax> {
    match extension {
        "rs" => Some(Syntax::Rust),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Some(Syntax::Script),
        "py" => Some(Syntax::Python),
        "sql" => Some(Syntax::Sql),
        "graphql" => Some(Syntax::GraphQl),
        _ => None,
    }
}

/// Each byte of `text` as code, comment or string literal, in the syntax of
/// `extension` (all code for an unknown one). Close enough for citations:
/// Rust's nested block comments, raw strings and char literals (not
/// lifetimes), JavaScript's template literals (as text, `${}` included),
/// Python's triple quotes, SQL's doubled quotes.
pub fn classify(text: &str, extension: &str) -> Vec<Lexeme> {
    let bytes = text.as_bytes();
    let mut kinds = vec![Lexeme::Code; bytes.len()];
    let Some(syntax) = syntax(extension) else {
        return kinds;
    };
    let starts = |at: usize, what: &[u8]| bytes[at..].starts_with(what);
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let line_comment = match syntax {
            Syntax::Rust | Syntax::Script => starts(at, b"//"),
            Syntax::Python | Syntax::GraphQl => byte == b'#',
            Syntax::Sql => starts(at, b"--"),
        };
        if line_comment {
            let end = text[at..]
                .find('\n')
                .map_or(bytes.len(), |offset| at + offset);
            kinds[at..end].fill(Lexeme::Comment);
            at = end;
            continue;
        }
        if syntax != Syntax::Python && syntax != Syntax::GraphQl && starts(at, b"/*") {
            // Rust's block comments nest.
            let mut depth = 0usize;
            let mut end = at;
            while end < bytes.len() {
                if starts(end, b"/*") {
                    depth += 1;
                    end += 2;
                } else if starts(end, b"*/") {
                    end += 2;
                    if syntax != Syntax::Rust || depth <= 1 {
                        break;
                    }
                    depth -= 1;
                } else {
                    end += 1;
                }
            }
            let end = end.min(bytes.len());
            kinds[at..end].fill(Lexeme::Comment);
            at = end;
            continue;
        }
        let end = match (syntax, byte) {
            (Syntax::Rust, b'r') if raw_string(bytes, at).is_some() => raw_string(bytes, at),
            (Syntax::Rust, b'b') if bytes.get(at + 1) == Some(&b'"') => {
                Some(quoted(bytes, at + 1, b'"', true))
            }
            (Syntax::Rust, b'\'') => char_literal(text, at),
            (Syntax::Rust, b'"') => Some(quoted(bytes, at, b'"', true)),
            // A JavaScript string ends at its line's end: an apostrophe in JSX
            // text opens no string past it.
            (Syntax::Script, b'"' | b'\'') => Some(quoted_line(bytes, at, byte)),
            (Syntax::Script, b'`') => {
                at = template(bytes, at, &mut kinds);
                continue;
            }
            (Syntax::Python | Syntax::GraphQl, b'"' | b'\'') if starts(at, &[byte, byte, byte]) => {
                let close = [byte, byte, byte];
                Some(
                    (at + 3..bytes.len())
                        .find(|end| bytes[*end..].starts_with(&close))
                        .map_or(bytes.len(), |end| end + 3),
                )
            }
            (Syntax::Python, b'"' | b'\'') | (Syntax::GraphQl, b'"') => {
                Some(quoted(bytes, at, byte, true))
            }
            (Syntax::Sql, b'\'') => Some(quoted(bytes, at, b'\'', false)),
            _ => None,
        };
        // An identifier ending in `r` or `b` is not a string's prefix.
        let prefixed = matches!(byte, b'r' | b'b')
            && at > 0
            && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
        match end {
            Some(end) if !prefixed => {
                let end = end.min(bytes.len());
                kinds[at..end].fill(Lexeme::Text);
                at = end;
            }
            _ => at += 1,
        }
    }
    kinds
}

/// The end of a JavaScript `'` or `"` string at `at`: after its closing quote,
/// or at the end of its line, which an unclosed one never passes.
fn quoted_line(bytes: &[u8], at: usize, quote: u8) -> usize {
    let mut end = at + 1;
    while end < bytes.len() {
        match bytes[end] {
            b'\\' if bytes.get(end + 1) != Some(&b'\n') => end += 2,
            b'\n' => return end,
            byte if byte == quote => return end + 1,
            _ => end += 1,
        }
    }
    bytes.len()
}

/// Classifies the JavaScript template literal opened at `at`, its `${…}`
/// expressions as code (strings and templates nested in them included), and
/// returns its end.
fn template(bytes: &[u8], at: usize, kinds: &mut [Lexeme]) -> usize {
    let mut end = at + 1;
    kinds[at] = Lexeme::Text;
    while end < bytes.len() {
        match bytes[end] {
            b'\\' => {
                let stop = (end + 2).min(bytes.len());
                kinds[end..stop].fill(Lexeme::Text);
                end = stop;
            }
            b'`' => {
                kinds[end] = Lexeme::Text;
                return end + 1;
            }
            b'$' if bytes.get(end + 1) == Some(&b'{') => {
                // Code up to the matching brace.
                end += 2;
                let mut depth = 0usize;
                while end < bytes.len() {
                    match bytes[end] {
                        b'{' => depth += 1,
                        b'}' if depth == 0 => break,
                        b'}' => depth -= 1,
                        b'`' => {
                            end = template(bytes, end, kinds);
                            continue;
                        }
                        quote @ (b'"' | b'\'') => {
                            let stop = quoted_line(bytes, end, quote).min(bytes.len());
                            kinds[end..stop].fill(Lexeme::Text);
                            end = stop;
                            continue;
                        }
                        _ => {}
                    }
                    end += 1;
                }
                end += 1;
            }
            _ => {
                kinds[end] = Lexeme::Text;
                end += 1;
            }
        }
    }
    bytes.len()
}

/// The end of the literal opened by `quote` at `at`: after its closing quote,
/// or the end of the text. `backslash` escapes; without it (SQL) a doubled
/// quote does.
fn quoted(bytes: &[u8], at: usize, quote: u8, backslash: bool) -> usize {
    let mut end = at + 1;
    while end < bytes.len() {
        match bytes[end] {
            b'\\' if backslash => end += 2,
            byte if byte == quote => {
                if !backslash && bytes.get(end + 1) == Some(&quote) {
                    end += 2;
                } else {
                    return end + 1;
                }
            }
            _ => end += 1,
        }
    }
    bytes.len()
}

/// The end of a Rust raw string (`r"…"`, `r#"…"#`, `br"…"`) starting at `at`.
fn raw_string(bytes: &[u8], at: usize) -> Option<usize> {
    let mut hashes = 0;
    let mut open = at + 1;
    while bytes.get(open) == Some(&b'#') {
        hashes += 1;
        open += 1;
    }
    if bytes.get(open) != Some(&b'"') {
        return None;
    }
    let mut close = vec![b'"'];
    close.extend(std::iter::repeat_n(b'#', hashes));
    Some(
        (open + 1..bytes.len())
            .find(|end| bytes[*end..].starts_with(&close))
            .map_or(bytes.len(), |end| end + close.len()),
    )
}

/// The end of a Rust char literal at `at` (`'x'`, `'\\n'`, `'\\u{1F600}'`);
/// `None` for a lifetime or a label.
fn char_literal(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes.get(at + 1) == Some(&b'\\') {
        let close = (at + 2..bytes.len().min(at + 12)).find(|end| bytes[*end] == b'\'')?;
        return Some(close + 1);
    }
    // One character, then the closing quote.
    let width = text.get(at + 1..)?.chars().next()?.len_utf8();
    (bytes.get(at + 1 + width) == Some(&b'\'')).then_some(at + 2 + width)
}

/// The byte ranges of Rust's `#[cfg(test)]` (and `#[cfg(all(test, …))]`)
/// items in `text`: a module, a function, an impl, a `use` or a `mod name;`,
/// from the attribute to the item's closing brace or semicolon.
fn test_items(text: &str, kinds: &[Lexeme]) -> Vec<(usize, usize)> {
    static ATTRIBUTE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"#\[cfg\((?:test|all\([^\]]*\btest\b[^\]]*\))\)\]")
            .unwrap_or_else(|_| unreachable!("a valid pattern"))
    });
    let bytes = text.as_bytes();
    let mut items = Vec::new();
    for attribute in ATTRIBUTE.find_iter(text) {
        if kinds[attribute.start()] != Lexeme::Code {
            continue;
        }
        // The item past this and any other attributes: to its first `;` or
        // its first `{`'s matching `}`, outside parentheses and brackets.
        let mut at = attribute.end();
        let mut nesting = 0usize;
        let mut end = bytes.len();
        while at < bytes.len() {
            if kinds[at] != Lexeme::Code {
                at += 1;
                continue;
            }
            match bytes[at] {
                b'(' | b'[' => nesting += 1,
                b')' | b']' => nesting = nesting.saturating_sub(1),
                b';' if nesting == 0 => {
                    end = at + 1;
                    break;
                }
                b'{' if nesting == 0 => {
                    end = matching_brace(bytes, kinds, at);
                    break;
                }
                _ => {}
            }
            at += 1;
        }
        items.push((attribute.start(), end));
    }
    items
}

/// The end (after it) of the brace that closes the one at `open`, counting
/// only code bytes.
fn matching_brace(bytes: &[u8], kinds: &[Lexeme], open: usize) -> usize {
    let mut depth = 0usize;
    for (at, byte) in bytes.iter().enumerate().skip(open) {
        if kinds[at] != Lexeme::Code {
            continue;
        }
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    bytes.len()
}

/// How far a quote narrowed by an anchor may be from it in a language without
/// braces (Python, SQL): at most this many lines.
pub const CHAIN_LINES: usize = 80;

/// Where the text an anchor at `at` (of `length` bytes) narrows ends: the
/// bracket the anchor's line leaves open (`impl Status {` … `}`,
/// `let outcome = gate(` … `)`), else the block the anchor is in (to the end
/// of the file at the top level). Brackets a line both opens and closes
/// (JSX's `label={…}`, a call on one line) open nothing. A language without
/// braces (Python, SQL) has the next [`CHAIN_LINES`] lines.
pub fn chain_bound(text: &str, extension: &str, at: usize, length: usize) -> usize {
    let bytes = text.as_bytes();
    if !matches!(
        syntax(extension),
        Some(Syntax::Rust | Syntax::Script | Syntax::GraphQl)
    ) {
        return text[at..]
            .match_indices('\n')
            .nth(CHAIN_LINES)
            .map_or(bytes.len(), |(offset, _)| at + offset);
    }
    let kinds = classify(text, extension);
    let line_end = text[at + length..]
        .find('\n')
        .map_or(bytes.len(), |offset| at + length + offset);
    // Depth relative to the anchor: above 0 inside a bracket its line opened,
    // below 0 once the block it is in has closed.
    let mut depth = 0isize;
    let mut opened = false;
    for position in at..bytes.len() {
        if position == line_end {
            opened = depth > 0;
        }
        if kinds[position] != Lexeme::Code {
            continue;
        }
        match bytes[position] {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => {
                depth -= 1;
                if depth < 0 {
                    return position;
                }
                if opened && depth == 0 {
                    return body_after(bytes, &kinds, position);
                }
            }
            _ => {}
        }
    }
    bytes.len()
}

/// The end of what the bracket closing at `close` ends: past it, or, when it
/// closes a signature or a condition (`fn f(` … `) -> T {`, `if a(` … `) {`),
/// past the body that follows.
fn body_after(bytes: &[u8], kinds: &[Lexeme], close: usize) -> usize {
    if bytes[close] == b'}' {
        return close + 1;
    }
    // Up to a `;` or the end of the enclosing bracket; a return type's own
    // brackets (`-> Result<()>`) are skipped.
    let mut depth = 0usize;
    for position in close + 1..bytes.len() {
        if kinds[position] != Lexeme::Code {
            continue;
        }
        match bytes[position] {
            b'{' if depth == 0 => return matching_brace(bytes, kinds, position),
            b'(' | b'[' => depth += 1,
            b')' | b']' if depth > 0 => depth -= 1,
            b';' | b')' | b']' | b'}' => break,
            _ => {}
        }
    }
    close + 1
}

/// Why the quote of `length` bytes at byte `at` of `text` (a file of
/// `extension`) cannot be cited, or `None`. Past its leading whitespace the
/// quote must start in code (not in a comment, nor inside a string literal: it
/// may start at a literal's opening quote), hold code that is not only
/// punctuation outside comments and strings (so a string's text alone is no
/// citation), and lie outside a Rust `#[cfg(test)]` item.
pub fn refused_place(
    text: &str,
    extension: &str,
    at: usize,
    length: usize,
) -> Option<&'static str> {
    let kinds = classify(text, extension);
    let bytes = text.as_bytes();
    let end = (at + length).min(bytes.len());
    let quote = &text[at..end];
    let start = at + (quote.len() - quote.trim_start().len());
    let end = at + quote.trim_end().len();
    if start >= end {
        return Some("which quotes only whitespace");
    }
    match kinds[start] {
        Lexeme::Comment => return Some("which is a comment, not code"),
        Lexeme::Text if start == 0 || kinds[start - 1] == Lexeme::Text => {
            return Some("which is inside a string literal, not code")
        }
        _ => {}
    }
    let code = (start..end).any(|position| {
        kinds[position] == Lexeme::Code
            && (bytes[position].is_ascii_alphanumeric()
                || bytes[position] == b'_'
                || bytes[position] >= 0x80)
    });
    if !code {
        return Some("which holds no code outside comments and string literals");
    }
    if extension == "rs"
        && test_items(text, &kinds)
            .iter()
            .any(|(item_start, item_end)| (*item_start..*item_end).contains(&start))
    {
        return Some("which is in a #[cfg(test)] item, not the product's code");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(text: &str, extension: &str, quote: &str) -> Option<&'static str> {
        let at = text.find(quote).expect("the quote is in the text");
        refused_place(text, extension, at, quote.len())
    }

    #[test]
    fn comments_and_strings_are_refused_code_is_not() {
        let rust = "fn a() {\n    let x = \"value // not a comment\"; // trailing note\n    /* block\n  inner */ call();\n}\n";
        assert_eq!(place(rust, "rs", "let x"), None);
        assert_eq!(
            place(rust, "rs", "x = \"value"),
            None,
            "a literal after code"
        );
        assert!(
            place(rust, "rs", "\"value").is_some(),
            "a string's text alone is no code"
        );
        assert!(place(rust, "rs", "value //").unwrap().contains("string"));
        assert!(place(rust, "rs", "trailing note")
            .unwrap()
            .contains("comment"));
        assert!(place(rust, "rs", "inner").unwrap().contains("comment"));
        assert_eq!(place(rust, "rs", "call()"), None);
        let doc = "/// The policy\npub enum Policy {}\n";
        assert!(place(doc, "rs", "The policy").unwrap().contains("comment"));
        assert_eq!(place(doc, "rs", "pub enum"), None);
        let raw = "let s = r#\"in \"raw\" text\"#; let after = 1;\nlet c = '\"'; let d = 2;\nfn f<'a>(x: &'a str) {}\n";
        assert!(place(raw, "rs", "in \"raw").unwrap().contains("string"));
        assert_eq!(place(raw, "rs", "let after"), None);
        assert_eq!(place(raw, "rs", "let d"), None, "a char literal of a quote");
        assert_eq!(
            place(raw, "rs", "x: &'a str"),
            None,
            "a lifetime is no literal"
        );
    }

    #[test]
    fn script_python_and_sql_comments() {
        let ts =
            "const a = 'x' // note\nconst t = `tmpl ${a}`\n/* old\nconst b = 1 */\nconst c = 2\n";
        assert!(place(ts, "ts", "note").unwrap().contains("comment"));
        assert!(place(ts, "ts", "tmpl").unwrap().contains("string"));
        assert!(place(ts, "ts", "const b").unwrap().contains("comment"));
        assert_eq!(place(ts, "ts", "const c"), None);
        let py = "x = 1  # said\n\"\"\"doc\nstring\"\"\"\ny = 2\n";
        assert!(place(py, "py", "said").unwrap().contains("comment"));
        assert!(place(py, "py", "string").unwrap().contains("string"));
        assert_eq!(place(py, "py", "y = 2"), None);
        let sql = "-- old\nSELECT 'it''s -- not' FROM t; -- yes\n";
        assert!(place(sql, "sql", "old").unwrap().contains("comment"));
        assert_eq!(place(sql, "sql", "FROM t"), None);
        assert!(place(sql, "sql", "yes").unwrap().contains("comment"));
    }

    #[test]
    fn test_modules_are_refused() {
        let rust = "pub fn real() {}\n#[cfg(test)]\nmod tests {\n    fn inner() { let x = '}'; }\n    fn helper() {}\n}\npub fn after() {}\n";
        assert_eq!(place(rust, "rs", "pub fn real"), None);
        assert!(place(rust, "rs", "fn helper")
            .unwrap()
            .contains("cfg(test)"));
        // Review round 7: a #[cfg(test)] item outside a module.
        let items = "#[cfg(test)]\nfn only_in_tests() { real(); }\n#[cfg(all(test, feature = \"x\"))]\nimpl A { fn b() {} }\n#[cfg(test)]\nstatic T: [u8; 2] = [1, 2];\n#[cfg(not(test))]\nfn product() {}\n";
        assert!(place(items, "rs", "fn only_in_tests")
            .unwrap()
            .contains("cfg(test)"));
        assert!(place(items, "rs", "fn b()").unwrap().contains("cfg(test)"));
        assert!(place(items, "rs", "static T")
            .unwrap()
            .contains("cfg(test)"));
        assert_eq!(place(items, "rs", "fn product"), None);
        assert_eq!(place(rust, "rs", "pub fn after"), None);
    }

    /// Review round 7: only the quote's first byte was classified, so a
    /// leading space put a comment or a string's text in code, and a quote
    /// from a string's opening quote cited any message.
    #[test]
    fn a_quote_needs_code_past_its_leading_space() {
        let rust = "fn a() {\n    // the policy holds\n    /// documented\n    /* block note */\n    let m = \"Unique message text\";\n    bail!(\"Another message\");\n}\n";
        for quote in [
            " // the policy holds",
            "    /// documented",
            " /* block note */",
            "\"Unique message text\"",
            " \"Unique message text\";",
        ] {
            assert!(place(rust, "rs", quote).is_some(), "{quote:?}");
        }
        assert_eq!(place(rust, "rs", "let m = \"Unique message text\""), None);
        assert_eq!(place(rust, "rs", "bail!(\"Another message\")"), None);
        assert!(place(rust, "rs", "   ").is_some());
    }

    /// Review round 7: an apostrophe in JSX text opened a string to the end
    /// of the file, and a template literal's `${}` was text.
    #[test]
    fn script_strings_end_at_their_line_and_templates_hold_code() {
        let tsx = "const A = () => <p>Don't do this</p>\nconst policy = choose(a)\nconst t = `x ${pick(\"y\")} z`\nconst u = `p ${`q ${deep(1)}`} r`\n";
        assert_eq!(place(tsx, "tsx", "const policy = choose(a)"), None);
        assert_eq!(place(tsx, "tsx", "pick("), None);
        assert!(place(tsx, "tsx", "\"y\"").is_some());
        assert!(place(tsx, "tsx", " z`").is_some());
        assert_eq!(place(tsx, "tsx", "deep(1)"), None);
        assert_eq!(place(tsx, "tsx", "const u"), None);
    }

    /// Review round 7: a file only a `#[cfg(test)] mod name;` declares is a test's.
    #[test]
    fn a_module_only_tests_declare_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("packages/core/src");
        std::fs::create_dir_all(source.join("tally/fixtures")).unwrap();
        std::fs::write(
            source.join("lib.rs"),
            "pub mod tally;\n#[cfg(test)]\nmod helpers;\n",
        )
        .unwrap();
        std::fs::write(
            source.join("tally.rs"),
            "pub mod count;\n#[cfg(test)]\n#[allow(unused)]\nmod fixtures;\n",
        )
        .unwrap();
        for file in ["helpers.rs", "tally/count.rs", "tally/fixtures/mod.rs"] {
            std::fs::write(source.join(file), "pub fn f() {}\n").unwrap();
        }
        std::fs::write(source.join("tally/fixtures/deep.rs"), "pub fn g() {}\n").unwrap();
        std::fs::write(source.join("tally/fixtures/mod.rs"), "pub mod deep;\n").unwrap();
        let only = |path: &str| test_only_module(root.path(), path);
        assert!(only("packages/core/src/helpers.rs"));
        assert!(only("packages/core/src/tally/fixtures/mod.rs"));
        assert!(
            only("packages/core/src/tally/fixtures/deep.rs"),
            "through its parent"
        );
        assert!(!only("packages/core/src/tally.rs"));
        assert!(!only("packages/core/src/tally/count.rs"));
        assert!(!only("packages/core/src/lib.rs"));
    }

    /// Review round 7: a narrowed quote was the first match anywhere after its anchor.
    #[test]
    fn a_chain_is_bounded_by_its_anchors_block() {
        let rust = "impl A {\n    fn f() { x = 1; }\n}\nimpl B {\n    fn f() { x = 1; }\n}\n";
        let a = rust.find("impl A").unwrap();
        let bound = chain_bound(rust, "rs", a, "impl A {".len());
        assert_eq!(&rust[bound - 1..bound], "}");
        assert!(!rust[a..bound].contains("impl B"));
        // An anchor that opens no block: the block it is in.
        let inner = rust.find("fn f()").unwrap();
        let bound = chain_bound(rust, "rs", inner, "fn f()".len());
        assert!(rust[inner..bound].contains("x = 1"));
        assert!(!rust[inner..bound].contains("impl B"));
        // A call the anchor's line opens.
        let call = "fn g() {\n    let x = gate(\n        &a,\n    );\n    other(\n        &a,\n    );\n}\n";
        let at = call.find("let x").unwrap();
        let bound = chain_bound(call, "rs", at, "let x = gate(".len());
        assert_eq!(call[at..bound].matches("&a,").count(), 1);
        // A signature the anchor's line opens: its body.
        let signature =
            "pub fn f(\n    a: u8,\n) -> Result<()> {\n    x = 1;\n}\nfn g() { x = 1; }\n";
        let bound = chain_bound(signature, "rs", 0, "pub fn f(".len());
        assert!(signature[..bound].contains("x = 1"));
        assert!(!signature[..bound].contains("fn g"));
        // Without braces, the lines.
        let py = "a = 1\n".repeat(200);
        let bound = chain_bound(&py, "py", 0, 1);
        assert_eq!(py[..bound].matches('\n').count(), CHAIN_LINES);
    }

    #[test]
    fn harness_tests_stories_and_generated_paths_are_refused() {
        for path in [
            "packages/step-robot/src/libraries/benchmark.rs",
            "packages/election-test-explorer/diff.mjs",
            "packages/windmill/tests/import.rs",
            "packages/windmill/src/services/import_test.rs",
            "packages/windmill/src/services/import_tests.rs",
            "packages/windmill/src/services/tests.rs",
            "packages/admin-portal/src/a.test.tsx",
            "packages/ui-essentials/src/Button.stories.tsx",
            "packages/admin-portal/src/gql/graphql.ts",
            // Review round 7.
            "packages/test-support/src/lib.rs",
            "packages/ui-test-kit/src/index.ts",
            "packages/ui-e2e/src/a.ts",
            "packages/loadtesting/src/main.rs",
            "packages/voting-load/src/main.rs",
            "packages/workbench/src/main.rs",
            "packages/sequent-core/examples/battery_enum_schema.rs",
            "packages/sequent-core/examples/battery_audit_ballot/main.rs",
            "packages/ui-essentials/src/components/Candidate/__stories__/Candidate.tsx",
            "packages/admin-portal/src/services/generated/api.ts",
            "packages/admin-portal/src/translations/en.ts",
            "packages/voting-portal/src/locales/es.ts",
        ] {
            assert!(refused_path(path).is_some(), "{path}");
        }
        for path in [
            "packages/windmill/src/services/import/import_election_event.rs",
            "packages/admin-portal/src/resources/Election/ElectionDataForm.tsx",
            "packages/sequent-core/src/ballot.rs",
            "packages/sequent-core/examples/demo.rs",
        ] {
            assert_eq!(refused_path(path), None, "{path}");
        }
    }
}
