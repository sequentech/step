// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! What a quoted citation may point at: product code, never a comment, a
//! string, a test, a story, generated code or the harness's own sources.
//!
//! A citation is evidence that the product does something: a comment or a
//! string says whatever its author wrote, a test or a story shows what a test
//! does, generated GraphQL types mirror a schema, and the harness's own
//! sources (step-robot, the Election Test Explorer) are the thing being
//! checked. [`refused_path`] refuses such files by their path, and
//! [`refused_place`] a quote that starts inside a comment, a string literal or
//! a Rust `#[cfg(test)]` module, found by a small lexer of each cited
//! language ([`classify`]).

/// The packages a citation never cites: the harness itself.
const HARNESS_PACKAGES: [&str; 2] = ["packages/step-robot/", "packages/election-test-explorer/"];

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
    let parts: Vec<&str> = path.split('/').collect();
    let file = parts.last().copied().unwrap_or_default();
    let directories = &parts[..parts.len().saturating_sub(1)];
    if directories
        .iter()
        .any(|part| ["tests", "test", "__tests__", "__mocks__", "e2e"].contains(part))
        || file.ends_with("_test.rs")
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
    {
        return Some(
            "which is generated code (cite the code that uses it, or the schema's source)",
        );
    }
    None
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
            (Syntax::Rust | Syntax::Script, b'"') => Some(quoted(bytes, at, b'"', true)),
            (Syntax::Script, b'\'') => Some(quoted(bytes, at, b'\'', true)),
            (Syntax::Script, b'`') => Some(quoted(bytes, at, b'`', true)),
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

/// The byte ranges of Rust's `#[cfg(test)]` modules in `text`.
fn test_modules(text: &str, kinds: &[Lexeme]) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut modules = Vec::new();
    for (attribute, _) in text.match_indices("#[cfg(test)]") {
        if kinds[attribute] != Lexeme::Code {
            continue;
        }
        // The item the attribute applies to: a `mod name {`, past other attributes.
        let after = &text[attribute + "#[cfg(test)]".len()..];
        let item = after.trim_start();
        let mut rest = item;
        while rest.starts_with("#[") {
            match rest.find(']') {
                Some(end) => rest = rest[end + 1..].trim_start(),
                None => break,
            }
        }
        let rest = rest.strip_prefix("pub ").unwrap_or(rest);
        let Some(module) = rest.strip_prefix("mod ") else {
            continue;
        };
        let Some(open) = module.find(['{', ';']) else {
            continue;
        };
        if module.as_bytes()[open] == b';' {
            continue;
        }
        let open = text.len() - module.len() + open;
        let mut depth = 0usize;
        let mut end = bytes.len();
        for (at, byte) in bytes.iter().enumerate().skip(open) {
            if kinds[at] != Lexeme::Code {
                continue;
            }
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = at + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        modules.push((attribute, end));
    }
    modules
}

/// Why the quote at byte `at` of `text` (a file of `extension`) cannot be
/// cited, or `None`: it starts in a comment, in a string literal (a quote may
/// start at a literal's opening quote), or in a Rust `#[cfg(test)]` module.
pub fn refused_place(text: &str, extension: &str, at: usize) -> Option<&'static str> {
    let kinds = classify(text, extension);
    match kinds.get(at) {
        Some(Lexeme::Comment) => return Some("which is a comment, not code"),
        Some(Lexeme::Text) if at == 0 || kinds[at - 1] == Lexeme::Text => {
            return Some("which is inside a string literal, not code")
        }
        _ => {}
    }
    if extension == "rs"
        && test_modules(text, &kinds)
            .iter()
            .any(|(start, end)| (*start..*end).contains(&at))
    {
        return Some("which is in a #[cfg(test)] module, not the product's code");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(text: &str, extension: &str, quote: &str) -> Option<&'static str> {
        let at = text.find(quote).expect("the quote is in the text");
        refused_place(text, extension, at)
    }

    #[test]
    fn comments_and_strings_are_refused_code_is_not() {
        let rust = "fn a() {\n    let x = \"value // not a comment\"; // trailing note\n    /* block\n  inner */ call();\n}\n";
        assert_eq!(place(rust, "rs", "let x"), None);
        assert_eq!(
            place(rust, "rs", "\"value"),
            None,
            "a literal from its quote"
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
        assert_eq!(place(rust, "rs", "pub fn after"), None);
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
        ] {
            assert!(refused_path(path).is_some(), "{path}");
        }
        for path in [
            "packages/windmill/src/services/import/import_election_event.rs",
            "packages/admin-portal/src/resources/Election/ElectionDataForm.tsx",
            "packages/sequent-core/src/ballot.rs",
        ] {
            assert_eq!(refused_path(path), None, "{path}");
        }
    }
}
