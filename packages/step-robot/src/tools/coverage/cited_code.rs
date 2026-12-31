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
//! [`rust_module`] a Rust file that only a `#[cfg(test)] mod name;`
//! declares or that no `mod` declares, and [`Cited::refused`] a quote that starts inside a comment or a
//! string literal, holds any comment, holds no identifier but keywords
//! outside comments and strings, or lies in a Rust `#[cfg(test)]` item, found
//! by a small lexer of each cited language ([`classify`]).
//! [`Cited::bound`] bounds where a narrowed quote may be found, by the
//! syntax of the anchor before it, and refuses an anchor nothing bounds.
//!
//! [`Cited::code_view`] is what the enum map's mention check reads: the
//! quote's code, without its comments and string literals. A string literal
//! counts there only when its whole text is one word and it is a serialized
//! value ([`Cited::value_literal`]): in SQL a value of `IN (…)`, after `=` or
//! `DEFAULT`; elsewhere a serde or strum attribute's value
//! (`#[serde(rename = "PAUSED")]`), a match pattern (`"PAUSED" =>`,
//! `Some("PAUSED") =>`, `matches!(s, "PAUSED")`, `case "PAUSED":`), an
//! alternative (`| "PAUSED"`) or a comparison's side (`=== "PAUSED"`); never
//! a plain assignment, a JSX prop, a call's argument, `#[doc = "…"]` or a
//! message (`RAISE NOTICE 'PAUSED'`).

use std::path::{Path, PathBuf};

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

/// Directories that hold tests, test helpers, fixtures, mocks or stories.
const TEST_DIRECTORIES: [&str; 15] = [
    "tests",
    "test",
    "testing",
    "test_utils",
    "test-utils",
    "testutils",
    "fixtures",
    "__fixtures__",
    "__tests__",
    "__mocks__",
    "mocks",
    "__stories__",
    "e2e",
    "nightwatch",
    ".storybook",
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
    if directories
        .iter()
        .any(|part| ["examples", "benches", "bench"].contains(part))
        || file == "bench.rs"
    {
        return Some("which is an example or a benchmark, not the product's code");
    }
    if directories
        .iter()
        .any(|part| TEST_DIRECTORIES.contains(part))
        || file.ends_with("_test.rs")
        || file.ends_with("_tests.rs")
        || ["tests.rs", "test.rs", "test_utils.rs", "fixtures.rs"].contains(&file)
        || file.starts_with("setupTests.")
        || file.to_ascii_lowercase().starts_with("mock")
        || directories.contains(&"mock")
        || file.starts_with("test_") && file.ends_with(".py")
        || file.ends_with("_test.py")
        || [".test.", ".spec.", ".stories.", ".fixture.", ".fixtures."]
            .iter()
            .any(|infix| file.contains(infix))
    {
        return Some("which is a test or a story, not the product's code");
    }
    if file.ends_with(".d.ts") {
        return Some("which declares types only: cite the code that implements them");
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

/// What a Rust file is to its crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    /// A crate root (`lib.rs`, `main.rs`, `build.rs`, a `src/bin/` file) or a
    /// module a product module declares.
    Product,
    /// A module that only a `#[cfg(test)] mod name;` (or `#[cfg(any(test,
    /// …))]`, …) declares, itself or through a parent module: a test's code.
    TestOnly,
    /// A file its parent module (`mod.rs`, `lib.rs`, `main.rs` or `name.rs`
    /// beside its directory) does not declare with `mod name;` (or
    /// `mod r#name;`), no `#[path = "…"]` or `include!("…")` names and no
    /// Cargo `[lib]` or `[[bin]]` target is: no build compiles it.
    Undeclared,
}

/// What the Rust file `path` (a repository path under `root`) is to its
/// crate ([`Module`]).
pub fn rust_module(root: &Path, path: &str) -> Result<Module, String> {
    rust_module_at(root, path, 0)
}

fn rust_module_at(root: &Path, path: &str, depth: usize) -> Result<Module, String> {
    if depth > 12 || !path.ends_with(".rs") {
        return Ok(Module::Product);
    }
    let Some((directory, file)) = path.rsplit_once('/') else {
        return Ok(Module::Product);
    };
    let stem = file.trim_end_matches(".rs");
    let declared = declared_elsewhere(root);
    if ["lib", "main", "build"].contains(&stem)
        || directory.ends_with("/src/bin")
        || declared.roots.contains(path)
    {
        return Ok(Module::Product);
    }
    // The module's name and the directory its declaring file owns.
    let (name, owner) = if stem == "mod" {
        match directory.rsplit_once('/') {
            Some((parent, name)) => (name, parent),
            None => return Ok(Module::Undeclared),
        }
    } else {
        (stem, directory)
    };
    let mut candidates = vec![
        format!("{owner}/mod.rs"),
        format!("{owner}/lib.rs"),
        format!("{owner}/main.rs"),
    ];
    // A crate root a Cargo manifest names (`[lib] path = "src/core.rs"`).
    candidates.extend(
        declared
            .roots
            .iter()
            .filter(|root_path| root_path.rsplit_once('/').map(|(folder, _)| folder) == Some(owner))
            .cloned(),
    );
    if let Some((above, last)) = owner.rsplit_once('/') {
        candidates.push(format!("{above}/{last}.rs"));
    }
    let declaration = regex::Regex::new(&format!(r"\bmod\s+(?:r#)?{}\s*;", regex::escape(name)))
        .map_err(|error| format!("cannot look for the declaration of module {name}: {error}"))?;
    let mut parents = 0;
    for candidate in candidates {
        let Ok(text) = std::fs::read_to_string(root.join(&candidate)) else {
            continue;
        };
        parents += 1;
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
                return Ok(Module::TestOnly);
            }
            return rust_module_at(root, &candidate, depth + 1);
        }
    }
    // A `#[path = "…"] mod name;` or an `include!("…")` elsewhere.
    if let Some((from, test_only)) = declared.modules.get(path) {
        return if *test_only {
            Ok(Module::TestOnly)
        } else {
            rust_module_at(root, from, depth + 1)
        };
    }
    // With no parent module at all there is nothing to tell it by.
    Ok(if parents == 0 {
        Module::Product
    } else {
        Module::Undeclared
    })
}

/// The Rust files declared otherwise than by a `mod name;` beside them,
/// under `root`'s `packages/`.
#[derive(Default)]
struct Declared {
    /// The crate roots a Cargo manifest's `[lib]` or `[[bin]]` `path` names.
    roots: std::collections::HashSet<String>,
    /// The modules a `#[path = "…"] mod name;` or an `include!("…")` names:
    /// the file that declares each, and whether it does under a test-only
    /// `cfg`.
    modules: std::collections::HashMap<String, (String, bool)>,
}

/// [`Declared`] for `root`, read once per root.
fn declared_elsewhere(root: &Path) -> std::sync::Arc<Declared> {
    static FOUND: std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, std::sync::Arc<Declared>>>,
    > = std::sync::LazyLock::new(Default::default);
    let mut found = FOUND
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    found
        .entry(root.to_path_buf())
        .or_insert_with(|| std::sync::Arc::new(read_declared(root)))
        .clone()
}

fn read_declared(root: &Path) -> Declared {
    let mut declared = Declared::default();
    let (Ok(path_attribute), Ok(include)) = (
        regex::Regex::new(r#"#\[\s*path\s*=\s*"([^"]+)"\s*\]"#),
        regex::Regex::new(r#"\binclude!\s*\(\s*"([^"]+)"\s*\)"#),
    ) else {
        return declared;
    };
    let mut directories = vec![root.join("packages")];
    while let Some(directory) = directories.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if !(name.starts_with('.') || name == "target" || name == "node_modules") {
                    directories.push(path);
                }
                continue;
            }
            let Some(relative) = path
                .strip_prefix(root)
                .ok()
                .and_then(|relative| relative.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let folder = relative.rsplit_once('/').map_or("", |(folder, _)| folder);
            if name == "Cargo.toml" {
                let Some(manifest) = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| text.parse::<toml::Table>().ok())
                else {
                    continue;
                };
                let library = manifest.get("lib").into_iter();
                let binaries = manifest
                    .get("bin")
                    .and_then(toml::Value::as_array)
                    .into_iter()
                    .flatten();
                for target in library.chain(binaries) {
                    if let Some(target_path) = target.get("path").and_then(toml::Value::as_str) {
                        declared.roots.insert(joined(folder, target_path));
                    }
                }
            } else if name.ends_with(".rs") {
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                if !text.contains("#[path") && !text.contains("include!") {
                    continue;
                }
                let kinds = classify(&text, "rs");
                let tested = test_items(&text, &kinds);
                for found in path_attribute
                    .captures_iter(&text)
                    .chain(include.captures_iter(&text))
                {
                    let (Some(whole), Some(target)) = (found.get(0), found.get(1)) else {
                        continue;
                    };
                    if kinds[whole.start()] != Lexeme::Code {
                        continue;
                    }
                    let test_only = tested
                        .iter()
                        .any(|(start, end)| (*start..*end).contains(&whole.start()));
                    declared
                        .modules
                        .entry(joined(folder, target.as_str()))
                        .or_insert((relative.clone(), test_only));
                }
            }
        }
    }
    declared
}

/// `path` relative to the repository directory `folder`, without `.` and
/// `..` steps.
fn joined(folder: &str, path: &str) -> String {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// What a byte of a source file is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lexeme {
    Code,
    Comment,
    /// A string literal, a regular expression literal or JSX text.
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

/// The words of each language that name nothing of the product: a quote of
/// only these (`} else {`, `return None;`) is found once by chance, not
/// because it is the code the citation means.
fn keyword(syntax: Syntax, word: &str) -> bool {
    const RUST: &str =
        "as async await break const continue crate dyn else enum extern false fn for \
        if impl in let loop match mod move mut pub ref return self Self static struct super trait \
        true type unsafe use where while Some None Ok Err \
        bool char str String Vec Option Result Box u8 u16 u32 u64 u128 usize i8 i16 i32 i64 \
        i128 isize f32 f64 HashMap HashSet BTreeMap BTreeSet Value \
        Default Clone clone Debug Error new vec unwrap expect iter collect map";
    const SCRIPT: &str = "as async await break case catch class const continue default delete do \
        else enum export extends false finally for from function if implements import in \
        instanceof interface let new null of return super switch this throw true try type typeof \
        undefined var void while yield string number boolean bigint any unknown never object \
        Array Promise Record Partial map filter forEach length push toString Error";
    const PYTHON: &str = "False None True and as assert async await break class continue def del \
        elif else except finally for from global if import in is lambda nonlocal not or pass \
        raise return self try while with yield str int float bool dict list tuple set bytes \
        Optional List Dict Any";
    const SQL: &str = "add alter and as begin by case check column constraint create default \
        delete drop else end exists from if in insert into is join key not null on or primary \
        references select table then update values when where";
    const GRAPHQL: &str = "enum extend false fragment input interface mutation null on query \
        scalar schema subscription true type union";
    let (words, word) = match syntax {
        Syntax::Rust => (RUST, word.to_string()),
        Syntax::Script => (SCRIPT, word.to_string()),
        Syntax::Python => (PYTHON, word.to_string()),
        Syntax::Sql => (SQL, word.to_ascii_lowercase()),
        Syntax::GraphQl => (GRAPHQL, word.to_string()),
    };
    words.split_whitespace().any(|keyword| keyword == word)
}

fn identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

/// Each byte of `text` as code, comment or string literal, in the syntax of
/// `extension` (all code for an unknown one). Close enough for citations:
/// Rust's nested block comments, raw strings and char literals (not
/// lifetimes); JavaScript's template literals (their `${}` as code),
/// regular expression literals and JSX (its text as text, its `{}` as
/// code); Python's triple quotes; SQL's doubled quotes.
pub fn classify(text: &str, extension: &str) -> Vec<Lexeme> {
    lex(text, extension).0
}

/// [`classify`], and the JSX elements of a JavaScript file ([`Script::elements`]).
fn lex(text: &str, extension: &str) -> (Vec<Lexeme>, Vec<(usize, usize, usize)>) {
    let bytes = text.as_bytes();
    let mut kinds = vec![Lexeme::Code; bytes.len()];
    let Some(syntax) = syntax(extension) else {
        return (kinds, Vec::new());
    };
    if syntax == Syntax::Script {
        let jsx = ["tsx", "jsx", "js"].contains(&extension);
        let mut script = Script {
            bytes,
            kinds: &mut kinds,
            jsx,
            elements: Vec::new(),
        };
        script.code(0, false);
        let elements = script.elements;
        return (kinds, elements);
    }
    let starts = |at: usize, what: &[u8]| bytes[at..].starts_with(what);
    // The tag of the SQL function or `DO` body being lexed (`AS $$`): code.
    let mut body: Option<&[u8]> = None;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if let Some(tag_end) = (syntax == Syntax::Sql && byte == b'$')
            .then(|| dollar_tag(bytes, at))
            .flatten()
        {
            let tag = &bytes[at..tag_end];
            if body == Some(tag) {
                body = None;
                at = tag_end;
                continue;
            }
            let opener = word_ending(bytes, &kinds, at).to_ascii_lowercase();
            if body.is_none() && (opener == "as" || opener == "do") {
                body = Some(tag);
                at = tag_end;
                continue;
            }
            // A dollar-quoted string (`$$it's$$`, `$x$…$x$`).
            let end = (tag_end..bytes.len())
                .find(|end| bytes[*end..].starts_with(tag))
                .map_or(bytes.len(), |end| end + tag.len());
            kinds[at..end].fill(Lexeme::Text);
            at = end;
            continue;
        }
        // JavaScript has its own lexer ([`Script`]): Rust is the rest.
        let line_comment = match syntax {
            Syntax::Python | Syntax::GraphQl => byte == b'#',
            Syntax::Sql => starts(at, b"--"),
            _ => starts(at, b"//"),
        };
        if line_comment {
            let end = bytes[at..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(bytes.len(), |offset| at + offset);
            kinds[at..end].fill(Lexeme::Comment);
            at = end;
            continue;
        }
        if syntax != Syntax::Python && syntax != Syntax::GraphQl && starts(at, b"/*") {
            let end = block_comment(bytes, at, syntax == Syntax::Rust);
            kinds[at..end].fill(Lexeme::Comment);
            at = end;
            continue;
        }
        let end = match (syntax, byte) {
            (Syntax::Rust, b'r') if raw_string(bytes, at).is_some() => raw_string(bytes, at),
            (Syntax::Rust, b'b') if bytes.get(at + 1) == Some(&b'r') => raw_string(bytes, at + 1),
            (Syntax::Rust, b'b') if bytes.get(at + 1) == Some(&b'"') => {
                Some(quoted(bytes, at + 1, b'"', true))
            }
            (Syntax::Rust, b'\'') => char_literal(text, at),
            (Syntax::Rust, b'"') => Some(quoted(bytes, at, b'"', true)),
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
            // PostgreSQL's escape string, whose backslash escapes (`E'it\'s'`).
            (Syntax::Sql, b'E' | b'e') if bytes.get(at + 1) == Some(&b'\'') => {
                Some(quoted(bytes, at + 1, b'\'', true))
            }
            _ => None,
        };
        // An identifier ending in `r` or `b` is not a string's prefix.
        let prefixed =
            matches!(byte, b'r' | b'b' | b'E' | b'e') && at > 0 && identifier_byte(bytes[at - 1]);
        match end {
            Some(end) if !prefixed => {
                let end = end.min(bytes.len());
                kinds[at..end].fill(Lexeme::Text);
                at = end;
            }
            _ => at += 1,
        }
    }
    if syntax == Syntax::Rust {
        doc_attributes(text, &mut kinds);
    }
    (kinds, Vec::new())
}

/// Marks Rust's `#[doc = …]`, `#![doc = …]` and `#[cfg_attr(…, doc = …)]`
/// attributes as comments: they are documentation written another way.
fn doc_attributes(text: &str, kinds: &mut [Lexeme]) {
    let bytes = text.as_bytes();
    let (Ok(attribute), Ok(doc)) = (
        regex::Regex::new(r"#!?\[\s*(?:doc\s*=|cfg_attr\s*\()"),
        regex::Regex::new(r"\bdoc\s*="),
    ) else {
        return;
    };
    for found in attribute.find_iter(text) {
        if kinds[found.start()] != Lexeme::Code {
            continue;
        }
        let open = found.start()
            + if bytes[found.start() + 1] == b'!' {
                2
            } else {
                1
            };
        let end = matching(bytes, kinds, open);
        let documents = text
            .get(found.start()..end)
            .is_some_and(|attribute| doc.is_match(attribute));
        if documents {
            kinds[found.start()..end].fill(Lexeme::Comment);
        }
    }
}

/// The end of the block comment at `at`; Rust's nest.
fn block_comment(bytes: &[u8], at: usize, nests: bool) -> usize {
    let mut depth = 0usize;
    let mut end = at;
    while end < bytes.len() {
        if bytes[end..].starts_with(b"/*") {
            depth += 1;
            end += 2;
        } else if bytes[end..].starts_with(b"*/") {
            end += 2;
            if !nests || depth <= 1 {
                break;
            }
            depth -= 1;
        } else {
            end += 1;
        }
    }
    end.min(bytes.len())
}

/// What the last token of JavaScript code was: whether a `/` or a `<` that
/// follows it starts an operand (a regular expression, a JSX element) or is
/// an operator.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    /// An operator, an opening bracket, a keyword such as `return`, or the
    /// start of the text: an operand comes next.
    Operator,
    /// An identifier, a literal or a closing bracket.
    Operand,
}

/// The JavaScript and TypeScript lexer.
struct Script<'a> {
    bytes: &'a [u8],
    kinds: &'a mut [Lexeme],
    /// Whether the file may hold JSX (`.tsx`, `.jsx`, `.js`).
    jsx: bool,
    /// Each JSX element found: where it starts, where its opening tag ends
    /// and where it ends.
    elements: Vec<(usize, usize, usize)>,
}

/// The words after which an operand comes, not an operator.
const OPERAND_KEYWORDS: [&str; 14] = [
    "return",
    "typeof",
    "case",
    "do",
    "else",
    "in",
    "of",
    "new",
    "delete",
    "void",
    "throw",
    "yield",
    "await",
    "instanceof",
];

impl Script<'_> {
    fn fill(&mut self, from: usize, to: usize, kind: Lexeme) {
        let to = to.min(self.bytes.len());
        if from < to {
            self.kinds[from..to].fill(kind);
        }
    }

    /// Lexes code from `at`: to the end of the text, or, when `nested`
    /// (inside `${` or a JSX `{`), to the `}` that closes it, whose position
    /// it returns.
    fn code(&mut self, mut at: usize, nested: bool) -> usize {
        let bytes = self.bytes;
        let mut depth = 0usize;
        let mut last = Last::Operator;
        while at < bytes.len() {
            let byte = bytes[at];
            if byte.is_ascii_whitespace() {
                at += 1;
                continue;
            }
            if bytes[at..].starts_with(b"//") {
                let end = bytes[at..]
                    .iter()
                    .position(|byte| *byte == b'\n')
                    .map_or(bytes.len(), |offset| at + offset);
                self.fill(at, end, Lexeme::Comment);
                at = end;
                continue;
            }
            if bytes[at..].starts_with(b"/*") {
                let end = block_comment(bytes, at, false);
                self.fill(at, end, Lexeme::Comment);
                at = end;
                continue;
            }
            match byte {
                b'"' | b'\'' => {
                    let end = quoted_line(bytes, at, byte);
                    self.fill(at, end, Lexeme::Text);
                    at = end;
                    last = Last::Operand;
                }
                b'`' => {
                    at = self.template(at);
                    last = Last::Operand;
                }
                b'/' if last == Last::Operator => match regex_literal(bytes, at) {
                    Some(end) => {
                        self.fill(at, end, Lexeme::Text);
                        at = end;
                        last = Last::Operand;
                    }
                    None => at += 1,
                },
                b'<' if self.jsx && last == Last::Operator && jsx_element(bytes, at) => {
                    at = self.element(at);
                    last = Last::Operand;
                }
                b'{' | b'(' | b'[' => {
                    if byte == b'{' {
                        depth += 1;
                    }
                    at += 1;
                    last = Last::Operator;
                }
                b'}' => {
                    if depth == 0 && nested {
                        return at;
                    }
                    depth = depth.saturating_sub(1);
                    at += 1;
                    // A block's end: what follows starts a statement.
                    last = Last::Operator;
                }
                b')' | b']' => {
                    at += 1;
                    last = Last::Operand;
                }
                // TypeScript's non-null assertion (`value!`) and a postfix
                // `++` or `--` end an operand: a `/` after them divides.
                b'!' if last == Last::Operand && bytes.get(at + 1) != Some(&b'=') => at += 1,
                b'+' | b'-' if last == Last::Operand && bytes.get(at + 1) == Some(&byte) => {
                    at += 2;
                }
                _ if identifier_byte(byte) => {
                    let end = bytes[at..]
                        .iter()
                        .position(|byte| !identifier_byte(*byte))
                        .map_or(bytes.len(), |offset| at + offset);
                    let word = std::str::from_utf8(&bytes[at..end]).unwrap_or_default();
                    last = if OPERAND_KEYWORDS.contains(&word) {
                        Last::Operator
                    } else {
                        Last::Operand
                    };
                    at = end;
                }
                _ => {
                    at += 1;
                    last = Last::Operator;
                }
            }
        }
        bytes.len()
    }

    /// Lexes the template literal at `at`, its `${…}` as code, and returns
    /// its end.
    fn template(&mut self, at: usize) -> usize {
        let bytes = self.bytes;
        self.kinds[at] = Lexeme::Text;
        let mut end = at + 1;
        while end < bytes.len() {
            match bytes[end] {
                b'\\' => {
                    self.fill(end, end + 2, Lexeme::Text);
                    end += 2;
                }
                b'`' => {
                    self.kinds[end] = Lexeme::Text;
                    return end + 1;
                }
                b'$' if bytes.get(end + 1) == Some(&b'{') => {
                    self.fill(end, end + 2, Lexeme::Text);
                    let close = self.code(end + 2, true);
                    self.fill(close, close + 1, Lexeme::Text);
                    end = close + 1;
                }
                _ => {
                    self.kinds[end] = Lexeme::Text;
                    end += 1;
                }
            }
        }
        bytes.len()
    }

    /// Lexes the JSX element whose `<` is at `at` and returns its end: its
    /// tags and their `{}` as code, its attributes' strings and its text as
    /// text.
    fn element(&mut self, at: usize) -> usize {
        let (tag_end, closed) = self.tag(at);
        let end = if closed {
            tag_end
        } else {
            self.children(tag_end)
        };
        self.elements.push((at, tag_end, end));
        end
    }

    /// Lexes an element's children from `at` and returns the end of its
    /// closing tag.
    fn children(&mut self, mut end: usize) -> usize {
        let bytes = self.bytes;
        while end < bytes.len() {
            match bytes[end] {
                b'<' if bytes.get(end + 1) == Some(&b'/') => {
                    // The closing tag.
                    return bytes[end..]
                        .iter()
                        .position(|byte| *byte == b'>')
                        .map_or(bytes.len(), |offset| end + offset + 1);
                }
                b'<' => end = self.element(end),
                b'{' => end = self.code(end + 1, true) + 1,
                _ => {
                    self.kinds[end] = Lexeme::Text;
                    end += 1;
                }
            }
        }
        bytes.len()
    }

    /// Lexes the opening tag at `at`: its end, and whether it closes itself
    /// (`<br />`).
    fn tag(&mut self, at: usize) -> (usize, bool) {
        let bytes = self.bytes;
        let mut end = tag_name_end(bytes, at);
        // A generic component's type arguments (`<FunctionField<IUser>`).
        if bytes.get(end) == Some(&b'<') {
            let mut depth = 0usize;
            while end < bytes.len() {
                match bytes[end] {
                    b'<' => depth += 1,
                    b'>' => {
                        depth -= 1;
                        if depth == 0 {
                            end += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                end += 1;
            }
        }
        while end < bytes.len() {
            // A comment between attributes.
            if bytes[end..].starts_with(b"//") {
                let close = bytes[end..]
                    .iter()
                    .position(|byte| *byte == b'\n')
                    .map_or(bytes.len(), |offset| end + offset);
                self.fill(end, close, Lexeme::Comment);
                end = close;
                continue;
            }
            if bytes[end..].starts_with(b"/*") {
                let close = block_comment(bytes, end, false);
                self.fill(end, close, Lexeme::Comment);
                end = close;
                continue;
            }
            match bytes[end] {
                quote @ (b'"' | b'\'') => {
                    let close = bytes[end + 1..]
                        .iter()
                        .position(|byte| *byte == quote)
                        .map_or(bytes.len(), |offset| end + 1 + offset + 1);
                    self.fill(end, close, Lexeme::Text);
                    end = close;
                }
                b'{' => end = self.code(end + 1, true) + 1,
                b'/' if bytes.get(end + 1) == Some(&b'>') => return (end + 2, true),
                b'>' => return (end + 1, false),
                _ => end += 1,
            }
        }
        (bytes.len(), true)
    }
}

/// The end of the name of the tag whose `<` is at `at`.
fn tag_name_end(bytes: &[u8], at: usize) -> usize {
    bytes[at + 1..]
        .iter()
        .position(|byte| !(identifier_byte(*byte) || matches!(byte, b'.' | b':' | b'-')))
        .map_or(bytes.len(), |offset| at + 1 + offset)
}

/// Whether the `<` at `at`, where an operand may start, opens a JSX element
/// (`<Field`, `<>`) and not a generic function's type parameters
/// (`<T,>(…)`, `<T extends U>(…)`, `<T>(…) => T` in a type).
fn jsx_element(bytes: &[u8], at: usize) -> bool {
    match bytes.get(at + 1) {
        Some(b'>') => true,
        Some(byte) if byte.is_ascii_alphabetic() => {
            let rest = &bytes[tag_name_end(bytes, at)..];
            let after = rest
                .iter()
                .position(|byte| !byte.is_ascii_whitespace())
                .map_or(&[][..], |offset| &rest[offset..]);
            if after.starts_with(b",") || after.starts_with(b"extends ") {
                return false;
            }
            // `<T>(x: T) => x` is a generic function; `<b>(it's)</b>` an
            // element whose text starts with a bracket: it has a closing tag.
            if after.starts_with(b">(") {
                let name = &bytes[at + 1..tag_name_end(bytes, at)];
                let mut closing = b"</".to_vec();
                closing.extend_from_slice(name);
                return (at..bytes.len()).any(|position| {
                    bytes[position..].starts_with(&closing)
                        && tag_name_end(bytes, position + 1) == position + closing.len()
                });
            }
            true
        }
        _ => false,
    }
}

/// The end of the regular expression literal at `at` (`/[`]+/g`), or `None`
/// when the `/` opens none on its line.
fn regex_literal(bytes: &[u8], at: usize) -> Option<usize> {
    let mut end = at + 1;
    let mut class = false;
    if matches!(bytes.get(end), Some(b'/' | b'*')) {
        return None;
    }
    while end < bytes.len() {
        match bytes[end] {
            b'\n' => return None,
            b'\\' => end += 2,
            b'[' => {
                class = true;
                end += 1;
            }
            b']' => {
                class = false;
                end += 1;
            }
            b'/' if !class => {
                end += 1;
                while end < bytes.len() && bytes[end].is_ascii_alphabetic() {
                    end += 1;
                }
                return Some(end);
            }
            _ => end += 1,
        }
    }
    None
}

/// The end of a JavaScript `'` or `"` string at `at`: after its closing quote,
/// or at the end of its line, which an unclosed one never passes.
fn quoted_line(bytes: &[u8], at: usize, quote: u8) -> usize {
    let mut end = at + 1;
    while end < bytes.len() {
        match bytes[end] {
            // A backslash escapes the next character, a line's end too (a
            // continued line), `\r\n` as well as `\n`.
            b'\\' if bytes[end + 1..].starts_with(b"\r\n") => end += 3,
            b'\\' => end += 2,
            b'\n' => return end,
            byte if byte == quote => return end + 1,
            _ => end += 1,
        }
    }
    bytes.len()
}

/// The end (after it) of the SQL dollar quote's tag at `at` (`$$`,
/// `$body$`), or `None` when the `$` opens none (`$1`).
fn dollar_tag(bytes: &[u8], at: usize) -> Option<usize> {
    if at > 0 && identifier_byte(bytes[at - 1]) {
        return None;
    }
    let mut end = at + 1;
    if bytes.get(end).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    while bytes
        .get(end)
        .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
    {
        end += 1;
    }
    (bytes.get(end) == Some(&b'$')).then_some(end + 1)
}

/// The code word that ends before `at`, past whitespace and comments.
fn word_ending<'a>(bytes: &'a [u8], kinds: &[Lexeme], at: usize) -> &'a str {
    let Some(end) = (0..at)
        .rev()
        .find(|p| kinds[*p] == Lexeme::Code && !bytes[*p].is_ascii_whitespace())
        .map(|p| p + 1)
    else {
        return "";
    };
    let start = (0..end)
        .rev()
        .find(|p| !identifier_byte(bytes[*p]))
        .map_or(0, |p| p + 1);
    std::str::from_utf8(&bytes[start..end]).unwrap_or_default()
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
        // Past the escaped character, which may be a quote (`'\''`).
        let close = (at + 3..bytes.len().min(at + 12)).find(|end| bytes[*end] == b'\'')?;
        return Some(close + 1);
    }
    // One character, then the closing quote.
    let width = text.get(at + 1..)?.chars().next()?.len_utf8();
    (bytes.get(at + 1 + width) == Some(&b'\'')).then_some(at + 2 + width)
}

/// Whether a `cfg` predicate (`test`, `all(test, unix)`, `any(test, feature
/// = "x")`, `not(test)`) can hold only in a test build or a test feature's:
/// `test` appears in it outside any `not(…)`.
fn test_predicate(predicate: &str) -> bool {
    let bytes = predicate.as_bytes();
    let mut outside = String::new();
    let mut at = 0;
    while at < bytes.len() {
        // A string's text (`feature = "test"`) is a name, not the `test` predicate.
        if bytes[at] == b'"' {
            at = quoted(bytes, at, b'"', true);
            outside.push(' ');
            continue;
        }
        let word_start = at == 0 || !identifier_byte(bytes[at - 1]);
        if word_start && bytes[at..].starts_with(b"not") {
            let open = bytes[at + 3..]
                .iter()
                .position(|byte| !byte.is_ascii_whitespace())
                .map(|offset| at + 3 + offset);
            if let Some(open) = open.filter(|open| bytes[*open] == b'(') {
                let mut depth = 0usize;
                let mut end = bytes.len();
                for (position, byte) in bytes.iter().enumerate().skip(open) {
                    match byte {
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                end = position + 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                at = end;
                outside.push(' ');
                continue;
            }
        }
        outside.push(char::from(bytes[at]));
        at += 1;
    }
    outside
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| word == "test")
}

/// The byte ranges of Rust's test-only items in `text`: an item under
/// `#[cfg(test)]` (or `cfg(all(test, …))`, `cfg(any(test, …))`) or a test
/// function's attribute (`#[test]`, `#[tokio::test]`, `#[rstest]`,
/// `#[test_case(…)]`, `#[wasm_bindgen_test]`, `#[bench]`), from the attribute to
/// the item's end ([`attributed_end`]), and the rest of the module an inner
/// `#![cfg(test)]` opens.
fn test_items(text: &str, kinds: &[Lexeme]) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut items = Vec::new();
    let Ok(test_attribute) = regex::Regex::new(
        r"#\[\s*(?:\w+\s*::\s*)*(?:test|rstest|test_case|wasm_bindgen_test|bench)\s*[\](]",
    ) else {
        return items;
    };
    for found in test_attribute.find_iter(text) {
        if kinds[found.start()] == Lexeme::Code {
            let close = matching(bytes, kinds, found.start() + 1);
            items.push((found.start(), attributed_end(bytes, kinds, close)));
        }
    }
    for (attribute, _) in text
        .match_indices("#[cfg(")
        .chain(text.match_indices("#![cfg("))
    {
        if kinds[attribute] != Lexeme::Code {
            continue;
        }
        let inner = bytes[attribute + 1] == b'!';
        let open = attribute + if inner { 6 } else { 5 };
        let close = matching(bytes, kinds, open);
        // An unclosed `#[cfg(` runs to the end of the text, which may end inside a character.
        let predicate = text
            .get(open + 1..close.saturating_sub(1).max(open + 1))
            .unwrap_or_default();
        if !test_predicate(predicate) {
            continue;
        }
        if inner {
            items.push((attribute, enclosing_end(bytes, kinds, attribute)));
            continue;
        }
        let attribute_end = matching(bytes, kinds, attribute + 1);
        items.push((attribute, attributed_end(bytes, kinds, attribute_end)));
    }
    items
}

/// The words that start an item, whose end is its first `;` or its block's
/// `}`.
const ITEM_WORDS: [&str; 11] = [
    "fn", "struct", "enum", "union", "impl", "trait", "mod", "unsafe", "async", "extern", "default",
];

/// The words that start a statement, whose end is its `;` outside every
/// bracket (`let x = if c { a } else { b };`).
const STATEMENT_WORDS: [&str; 5] = ["let", "const", "static", "use", "type"];

/// The first code byte at or after `at`.
fn next_code(bytes: &[u8], kinds: &[Lexeme], at: usize) -> Option<usize> {
    (at..bytes.len()).find(|position| {
        kinds[*position] == Lexeme::Code && !bytes[*position].is_ascii_whitespace()
    })
}

/// The end of what the attribute that ends at `from` is on, past any other
/// attribute and its visibility (`pub`, `pub(crate)`): an item to its first
/// `;` or its block, a statement to its `;`, a macro's call to its closing
/// bracket (and a `;` or `,` right after it), and anything else (a field, a
/// variant, a match arm, an argument) to its `,` or `;`, the end of its block
/// when no `,` follows it, or where the list it is in closes.
fn attributed_end(bytes: &[u8], kinds: &[Lexeme], from: usize) -> usize {
    let mut at = from;
    // The first word of what the attributes are on.
    let word = loop {
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || kinds[at] != Lexeme::Code) {
            at += 1;
        }
        if bytes[at..].starts_with(b"#[") {
            at = matching(bytes, kinds, at + 1);
            continue;
        }
        let end = (at..bytes.len())
            .find(|position| !identifier_byte(bytes[*position]))
            .unwrap_or(bytes.len());
        let word = std::str::from_utf8(&bytes[at..end]).unwrap_or_default();
        if word == "pub" {
            at = end;
            if let Some(open) = next_code(bytes, kinds, at).filter(|open| bytes[*open] == b'(') {
                at = matching(bytes, kinds, open);
            }
            continue;
        }
        break word;
    };
    let after_word = next_code(bytes, kinds, at + word.len());
    // A macro's call: `name! { … }`, `name!(…);`.
    if !word.is_empty() && after_word.is_some_and(|bang| bytes[bang] == b'!') {
        let bang = after_word.unwrap_or(at);
        let open = next_code(bytes, kinds, bang + 1)
            .filter(|open| matches!(bytes[*open], b'(' | b'[' | b'{'));
        // `macro_rules! name {`: its name comes first.
        let open = open.or_else(|| {
            (bang..bytes.len()).find(|position| {
                kinds[*position] == Lexeme::Code && matches!(bytes[*position], b'(' | b'[' | b'{')
            })
        });
        let Some(open) = open else {
            return bytes.len();
        };
        let close = matching(bytes, kinds, open);
        return next_code(bytes, kinds, close)
            .filter(|next| matches!(bytes[*next], b';' | b','))
            .map_or(close, |next| next + 1);
    }
    // `const fn` and `const unsafe fn` are functions.
    let second = after_word.map_or("", |start| {
        let end = (start..bytes.len())
            .find(|position| !identifier_byte(bytes[*position]))
            .unwrap_or(bytes.len());
        std::str::from_utf8(&bytes[start..end]).unwrap_or_default()
    });
    if STATEMENT_WORDS.contains(&word) && !ITEM_WORDS.contains(&second) && second != ":" {
        let mut nesting = 0usize;
        for position in at..bytes.len() {
            if kinds[position] != Lexeme::Code {
                continue;
            }
            match bytes[position] {
                b'(' | b'[' | b'{' => nesting += 1,
                b')' | b']' | b'}' => nesting = nesting.saturating_sub(1),
                b';' if nesting == 0 => return position + 1,
                _ => {}
            }
        }
        return bytes.len();
    }
    // A field whose name is an item word (`default: bool,`) is a field.
    let field =
        after_word.is_some_and(|colon| bytes[colon] == b':' && bytes.get(colon + 1) != Some(&b':'));
    if !field
        && (ITEM_WORDS.contains(&word)
            || STATEMENT_WORDS.contains(&word)
            || at < bytes.len() && bytes[at] == b'{')
    {
        // To its first `;` or its first `{`'s matching `}`, outside
        // parentheses and brackets.
        let mut nesting = 0usize;
        for position in at..bytes.len() {
            if kinds[position] != Lexeme::Code {
                continue;
            }
            match bytes[position] {
                b'(' | b'[' => nesting += 1,
                b')' | b']' => nesting = nesting.saturating_sub(1),
                b';' if nesting == 0 => return position + 1,
                b'{' if nesting == 0 => return matching(bytes, kinds, position),
                _ => {}
            }
        }
        return bytes.len();
    }
    // A match arm: its body starts after its pattern's `=>` (a pattern holds
    // braces too: `Self::E { x } =>`).
    match arm_arrow(bytes, kinds, at) {
        Some(arrow) => listed_end(bytes, kinds, arrow + 2, true),
        None => listed_end(bytes, kinds, at, false),
    }
}

/// The `=>` that ends the match arm's pattern starting at `at`, or `None`
/// when a `,`, a `;` or the end of the list comes first: not an arm.
fn arm_arrow(bytes: &[u8], kinds: &[Lexeme], at: usize) -> Option<usize> {
    let mut nesting = 0usize;
    for position in at..bytes.len() {
        if kinds[position] != Lexeme::Code {
            continue;
        }
        match bytes[position] {
            b'(' | b'[' | b'{' => nesting += 1,
            b')' | b']' | b'}' if nesting == 0 => return None,
            b')' | b']' | b'}' => nesting -= 1,
            b',' | b';' if nesting == 0 => return None,
            b'=' if nesting == 0 && bytes.get(position + 1) == Some(&b'>') => {
                return Some(position)
            }
            _ => {}
        }
    }
    None
}

/// The end of a field, a variant or an argument from `at`, or of a match
/// arm's body (`body`): its `,` or `;`, the bracket that closes its list, or
/// a block that closes with no `,` after it (`X => { … }` then the next arm),
/// unless a method call, a `?` or an `else` goes on with it.
///
/// A type's `<…>` holds commas too: a `<` written against a name
/// (`HashMap<A, B>`) and not followed by a space, an `=` or a `<`, outside
/// any bracket. An arm's body is an expression, whose `<` is a comparison
/// (`a<b`) unless it follows `::` (`collect::<Vec<A, B>>()`).
fn listed_end(bytes: &[u8], kinds: &[Lexeme], at: usize, body: bool) -> usize {
    let mut nesting = 0usize;
    let mut angles = 0usize;
    for position in at..bytes.len() {
        if kinds[position] != Lexeme::Code {
            continue;
        }
        let before = bytes[position.saturating_sub(1)];
        let next = bytes.get(position + 1).copied().unwrap_or(b' ');
        match bytes[position] {
            b'(' | b'[' | b'{' => nesting += 1,
            b'<' if nesting == 0
                && if body {
                    before == b':'
                } else {
                    (identifier_byte(before) || before == b':')
                        && !(next.is_ascii_whitespace() || matches!(next, b'=' | b'<'))
                } =>
            {
                angles += 1;
            }
            b'>' if nesting == 0 && angles > 0 && !matches!(before, b'-' | b'=') => angles -= 1,
            b')' | b']' | b'}' if nesting == 0 => return position,
            b'}' if nesting == 1 && angles == 0 => {
                nesting = 0;
                let Some(next) = next_code(bytes, kinds, position + 1) else {
                    return position + 1;
                };
                match bytes[next] {
                    b',' => return next + 1,
                    b'.' | b'?' => {}
                    _ if bytes[next..].starts_with(b"else")
                        && !bytes
                            .get(next + 4)
                            .is_some_and(|byte| identifier_byte(*byte)) => {}
                    _ => return position + 1,
                }
            }
            b')' | b']' | b'}' => nesting -= 1,
            b',' | b';' if nesting == 0 && angles == 0 => return position + 1,
            _ => {}
        }
    }
    bytes.len()
}

/// The end (after it) of the bracket that closes the one at `open`, counting
/// only code bytes.
fn matching(bytes: &[u8], kinds: &[Lexeme], open: usize) -> usize {
    let mut depth = 0usize;
    for (at, byte) in bytes.iter().enumerate().skip(open) {
        if kinds[at] != Lexeme::Code {
            continue;
        }
        match byte {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => {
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

/// Where the block `at` is in ends: its closing bracket, or the end of the
/// text at the top level.
fn enclosing_end(bytes: &[u8], kinds: &[Lexeme], at: usize) -> usize {
    let mut depth = 0isize;
    for (position, byte) in bytes.iter().enumerate().skip(at) {
        if kinds[position] != Lexeme::Code {
            continue;
        }
        match byte {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => {
                depth -= 1;
                if depth < 0 {
                    return position;
                }
            }
            _ => {}
        }
    }
    bytes.len()
}

/// Why a chain cannot narrow from an anchor.
pub const UNBOUNDED: &str =
    "opens no block and is in none, so nothing bounds the text after it; narrow from the line that opens the block (`impl Name {`, `fn name(`, `def name(`)";

/// A source file a citation quotes, lexed once.
pub struct Cited<'a> {
    text: &'a str,
    syntax: Option<Syntax>,
    kinds: Vec<Lexeme>,
    tests: Vec<(usize, usize)>,
    /// The JSX elements, as [`Script::elements`].
    elements: Vec<(usize, usize, usize)>,
}

impl<'a> Cited<'a> {
    /// `text`, a file of `extension`.
    pub fn new(text: &'a str, extension: &str) -> Self {
        let (kinds, elements) = lex(text, extension);
        let syntax = syntax(extension);
        let tests = if syntax == Some(Syntax::Rust) {
            test_items(text, &kinds)
        } else {
            Vec::new()
        };
        Self {
            text,
            syntax,
            kinds,
            tests,
            elements,
        }
    }

    /// Where the text an anchor at `at` (of `length` bytes) narrows ends, by
    /// the anchor's syntax:
    ///
    /// - in a JSX tag (`<Tab label="a">`): the element the tag opens.
    /// - with brackets (Rust, JavaScript, GraphQL): the bracket the anchor's
    ///   line leaves open (`impl Status {` … `}`, `let outcome = gate(` …
    ///   `)`, and the body after a signature or a condition it closes on the
    ///   same line: `) -> T {`, `) {`), else the block the anchor is in.
    ///   Brackets the anchor closes before it opens one (`} else {`) close
    ///   nothing for it.
    ///   Brackets a line both opens and closes (JSX's `label={…}`, a call on
    ///   one line) open nothing. An anchor at the top level that opens
    ///   nothing is refused ([`UNBOUNDED`]): its block is the whole file.
    /// - Python: the block its logical line opens with `:` (lines indented
    ///   deeper), the bracket it leaves open, else the block it is in (to
    ///   the first line indented less); at the top level it is refused.
    /// - SQL: the bracket its line leaves open, else its statement (to its
    ///   `;`).
    pub fn bound(&self, at: usize, length: usize) -> Result<usize, &'static str> {
        // The innermost element whose opening tag holds the anchor.
        let element = self
            .elements
            .iter()
            .filter(|(start, tag_end, _)| (*start..*tag_end).contains(&at))
            .min_by_key(|(start, _, end)| end - start);
        if let Some((_, _, end)) = element {
            return Ok(*end);
        }
        match self.syntax {
            Some(Syntax::Python) => self.indented_bound(at, length),
            Some(syntax) => self.bracket_bound(at, length, syntax),
            None => Err(UNBOUNDED),
        }
    }

    fn line_end(&self, from: usize) -> usize {
        let bytes = self.text.as_bytes();
        bytes
            .get(from..)
            .and_then(|rest| rest.iter().position(|byte| *byte == b'\n'))
            .map_or(bytes.len(), |offset| from + offset)
    }

    fn bracket_bound(
        &self,
        at: usize,
        length: usize,
        syntax: Syntax,
    ) -> Result<usize, &'static str> {
        let bytes = self.text.as_bytes();
        let kinds = &self.kinds;
        let line_end = self.line_end(at + length);
        // Depth relative to the anchor: above 0 inside a bracket its line
        // opened, below 0 once the block it is in has closed.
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
                // The anchor's own `}` of `} else {`: the block it is in
                // goes on.
                b'}' | b')' | b']' if depth == 0 && position < at + length => {}
                b'}' | b')' | b']' => {
                    depth -= 1;
                    if depth < 0 {
                        return Ok(position);
                    }
                    if opened && depth == 0 {
                        return Ok(self.body_after(position, syntax));
                    }
                }
                b';' if syntax == Syntax::Sql && depth == 0 => return Ok(position + 1),
                _ => {}
            }
        }
        if syntax == Syntax::Sql {
            // The last statement, without its `;`.
            return Ok(bytes.len());
        }
        Err(UNBOUNDED)
    }

    /// The end of what the bracket closing at `close` ends: past it, or, when
    /// it closes a signature or a condition (`fn f(` … `) -> T {`, `if a(` …
    /// `) {`), past the body that follows. In JavaScript, whose statements
    /// need no `;`, that body starts on the closing bracket's line.
    fn body_after(&self, close: usize, syntax: Syntax) -> usize {
        let bytes = self.text.as_bytes();
        let kinds = &self.kinds;
        if bytes[close] == b'}' || syntax == Syntax::Sql {
            return close + 1;
        }
        // Up to a `;` or the end of the enclosing bracket; a return type's own
        // brackets (`-> Result<()>`) are skipped.
        let mut depth = 0usize;
        for position in close + 1..bytes.len() {
            if bytes[position] == b'\n' && depth == 0 && syntax == Syntax::Script {
                break;
            }
            if kinds[position] != Lexeme::Code {
                continue;
            }
            match bytes[position] {
                b'{' if depth == 0 => return matching(bytes, kinds, position),
                b'(' | b'[' => depth += 1,
                b')' | b']' if depth > 0 => depth -= 1,
                // A `;` inside a return type's brackets (`-> [u8; 32]`) ends nothing.
                b';' if depth > 0 => {}
                b';' | b')' | b']' | b'}' => break,
                _ => {}
            }
        }
        close + 1
    }

    /// The indentation of the line that starts at `start`, or `None` for a
    /// line of only space, a comment or a string's continuation.
    fn indentation(&self, start: usize) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let width = bytes[start..]
            .iter()
            .position(|byte| *byte != b' ' && *byte != b'\t')
            .unwrap_or(bytes.len() - start);
        let first = start + width;
        (first < bytes.len() && bytes[first] != b'\n' && self.kinds[first] == Lexeme::Code)
            .then_some(width)
    }

    fn indented_bound(&self, at: usize, length: usize) -> Result<usize, &'static str> {
        let bytes = self.text.as_bytes();
        let kinds = &self.kinds;
        let line_start = bytes[..at.min(bytes.len())]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |offset| offset + 1);
        let indent = self.indentation(line_start).unwrap_or(0);
        let physical_end = self.line_end(at + length);
        // The logical line: on past the newlines inside brackets.
        let mut depth = 0isize;
        let mut open_at_physical_end = false;
        let mut end = bytes.len();
        for position in line_start..bytes.len() {
            if position == physical_end {
                open_at_physical_end = depth > 0;
            }
            if kinds[position] != Lexeme::Code {
                continue;
            }
            match bytes[position] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b'\n' if depth <= 0 && position >= physical_end => {
                    end = position;
                    break;
                }
                _ => {}
            }
        }
        let opens_block = (line_start..end)
            .rev()
            .find(|position| {
                kinds[*position] == Lexeme::Code && !bytes[*position].is_ascii_whitespace()
            })
            .is_some_and(|position| bytes[position] == b':');
        // The start of the first line after the logical line, that holds
        // code, and that `stop` accepts.
        let first_line = |stop: &dyn Fn(usize) -> bool| -> usize {
            let mut start = end + 1;
            while start < bytes.len() {
                if self.indentation(start).is_some_and(stop) {
                    return start;
                }
                start = self.line_end(start) + 1;
            }
            bytes.len()
        };
        if opens_block {
            return Ok(first_line(&|width| width <= indent));
        }
        if open_at_physical_end {
            return Ok(end.min(bytes.len()));
        }
        if indent == 0 {
            return Err(UNBOUNDED);
        }
        Ok(first_line(&|width| width < indent))
    }

    /// The quote of `length` bytes at `at`, without its leading and trailing
    /// whitespace, or `None` when it is only whitespace.
    fn trimmed(&self, at: usize, length: usize) -> Option<(usize, usize)> {
        let end = (at + length).min(self.text.len());
        let quote = self.text.get(at..end).unwrap_or_default();
        let start = at + (quote.len() - quote.trim_start().len());
        let end = at + quote.trim_end().len();
        (start < end).then_some((start, end))
    }

    /// Why the quote of `length` bytes at byte `at` cannot be cited, or
    /// `None`. Past its leading whitespace the quote must start in code (not
    /// in a comment, nor inside a string literal or JSX text: it may start at
    /// a literal's opening quote), hold no comment at all (Rust's `#[doc]`
    /// attributes are comments), hold an identifier that is not a keyword nor
    /// a common type's name outside comments and strings, or a serialized
    /// value ([`Self::value_literal`]), and lie outside a Rust test-only item.
    pub fn refused(&self, at: usize, length: usize) -> Option<&'static str> {
        let bytes = self.text.as_bytes();
        let kinds = &self.kinds;
        let Some((start, end)) = self.trimmed(at, length) else {
            return Some("which quotes only whitespace");
        };
        match kinds[start] {
            Lexeme::Comment => return Some("which is a comment, not code"),
            Lexeme::Text if !matches!(bytes[start], b'"' | b'\'' | b'`') => {
                return Some("which is inside a string literal, not code")
            }
            Lexeme::Text if start > 0 && kinds[start - 1] == Lexeme::Text => {
                return Some("which is inside a string literal, not code")
            }
            _ => {}
        }
        if kinds[start..end].contains(&Lexeme::Comment) {
            return Some("which holds a comment: quote the code alone");
        }
        if !self.names_something(start, end) {
            return Some(
                "which holds no identifier but keywords outside comments and string literals",
            );
        }
        if self
            .tests
            .iter()
            .any(|(item_start, item_end)| (*item_start..*item_end).contains(&start))
        {
            return Some("which is in a #[cfg(test)] item, not the product's code");
        }
        None
    }

    /// Whether code between `start` and `end` holds a word that is not a
    /// keyword (nor only digits), or a string literal that is a serialized
    /// value ([`Self::value_literal`]: a union type's line `| "PAUSED"`).
    fn names_something(&self, start: usize, end: usize) -> bool {
        let bytes = self.text.as_bytes();
        let syntax = self.syntax.unwrap_or(Syntax::Rust);
        if self.value_literals(start, end).next().is_some() {
            return true;
        }
        let mut at = start;
        while at < end {
            if self.kinds[at] != Lexeme::Code || !identifier_byte(bytes[at]) {
                at += 1;
                continue;
            }
            let word_end = (at..end)
                .find(|position| {
                    self.kinds[*position] != Lexeme::Code || !identifier_byte(bytes[*position])
                })
                .unwrap_or(end);
            let word = self.text.get(at..word_end).unwrap_or_default();
            // A raw identifier (`r#type`) is a name, whatever word it spells.
            let raw = syntax == Syntax::Rust
                && word == "r"
                && bytes.get(word_end) == Some(&b'#')
                && bytes
                    .get(word_end + 1)
                    .is_some_and(|byte| identifier_byte(*byte));
            if raw {
                return true;
            }
            if !word.bytes().all(|byte| byte.is_ascii_digit()) && !keyword(syntax, word) {
                return true;
            }
            at = word_end;
        }
        false
    }

    /// The quote of `length` bytes at `at` as the mention check reads it: its
    /// code, with each comment and string literal blanked, but for a string
    /// literal that is a serialized value ([`Self::value_literal`]): its word
    /// is kept.
    pub fn code_view(&self, at: usize, length: usize) -> String {
        let bytes = self.text.as_bytes();
        let end = (at + length).min(bytes.len());
        let mut view: Vec<u8> = (at..end)
            .map(|position| {
                if self.kinds[position] == Lexeme::Code {
                    bytes[position]
                } else {
                    b' '
                }
            })
            .collect();
        for (from, to) in self.value_literals(at, end) {
            view[from - at..to - at].copy_from_slice(&bytes[from..to]);
        }
        String::from_utf8_lossy(&view).into_owned()
    }

    /// [`Self::code_view`], with the words of the one-word literals that give
    /// a property its value (`{id: "x"}`, `{ PAUSED: "paused" } as const`,
    /// `Status { kind: "x" }`) or a JSX element its `value` prop (`value="x"`)
    /// kept too: code that handles the value, for an evidence citation.
    pub fn handling_view(&self, at: usize, length: usize) -> String {
        let bytes = self.text.as_bytes();
        let end = (at + length).min(bytes.len());
        let mut view = self.code_view(at, length).into_bytes();
        let mut position = at;
        while position < end {
            if self.kinds[position] != Lexeme::Text
                || (position > 0 && self.kinds[position - 1] == Lexeme::Text)
            {
                position += 1;
                continue;
            }
            let literal = position;
            let literal_end = (position..bytes.len())
                .find(|next| self.kinds[*next] != Lexeme::Text)
                .unwrap_or(bytes.len());
            position = literal_end;
            if literal_end > end || literal_end < literal + 2 {
                continue;
            }
            let (from, to) = (literal + 1, literal_end - 1);
            let one_word = matches!(bytes[literal], b'"' | b'\'')
                && bytes[to] == bytes[literal]
                && from < to
                && bytes[from..to]
                    .iter()
                    .all(|byte| identifier_byte(*byte) || matches!(byte, b'-' | b'.'));
            if one_word && (self.property_value(literal) || self.value_prop(literal)) {
                view[from - at..to - at].copy_from_slice(&bytes[from..to]);
            }
        }
        String::from_utf8_lossy(&view).into_owned()
    }

    /// Whether the literal at `start` is a property's value: after `key:`
    /// (a name or a string) that follows `{` or `,`.
    fn property_value(&self, start: usize) -> bool {
        let bytes = self.text.as_bytes();
        if self.syntax == Some(Syntax::Sql) {
            return false;
        }
        let Some(colon) = self.code_before(start).next() else {
            return false;
        };
        if bytes[colon] != b':' || bytes[colon.saturating_sub(1)] == b':' {
            return false;
        }
        let Some(key_end) = (0..colon)
            .rev()
            .find(|p| !bytes[*p].is_ascii_whitespace() && self.kinds[*p] != Lexeme::Comment)
        else {
            return false;
        };
        let key_start = if self.kinds[key_end] == Lexeme::Text {
            (0..=key_end)
                .rev()
                .find(|p| self.kinds[*p] != Lexeme::Text)
                .map_or(0, |p| p + 1)
        } else if identifier_byte(bytes[key_end]) {
            key_end + 1 - self.word_before(key_end + 1).len()
        } else {
            return false;
        };
        self.code_before(key_start)
            .next()
            .is_some_and(|before| matches!(bytes[before], b'{' | b','))
    }

    /// Whether the literal at `start` is a JSX element's `value` prop.
    fn value_prop(&self, start: usize) -> bool {
        let bytes = self.text.as_bytes();
        let Some(equals) = self.code_before(start).next() else {
            return false;
        };
        bytes[equals] == b'='
            && self.word_before(equals) == "value"
            && self
                .elements
                .iter()
                .any(|(element, tag_end, _)| *element < start && start < *tag_end)
    }

    /// The words of the string literals wholly between `start` and `end` that
    /// are serialized values ([`Self::value_literal`]).
    fn value_literals(
        &self,
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = (usize, usize)> + '_ {
        let length = self.text.len();
        let mut position = start;
        std::iter::from_fn(move || {
            while position < end {
                if self.kinds[position] != Lexeme::Text
                    || (position > 0 && self.kinds[position - 1] == Lexeme::Text)
                {
                    position += 1;
                    continue;
                }
                let literal = position;
                let literal_end = (position..length)
                    .find(|next| self.kinds[*next] != Lexeme::Text)
                    .unwrap_or(length);
                position = literal_end;
                if literal_end <= end {
                    if let Some(value) = self.value_literal(literal, literal_end) {
                        return Some(value);
                    }
                }
            }
            None
        })
    }

    /// The code bytes before `at` that are not whitespace, nearest first.
    fn code_before(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        let bytes = self.text.as_bytes();
        (0..at).rev().filter(move |position| {
            self.kinds[*position] == Lexeme::Code && !bytes[*position].is_ascii_whitespace()
        })
    }

    /// The code bytes from `at` on that are not whitespace.
    fn code_after(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        let bytes = self.text.as_bytes();
        (at..bytes.len()).filter(move |position| {
            self.kinds[*position] == Lexeme::Code && !bytes[*position].is_ascii_whitespace()
        })
    }

    /// The identifier that ends at `end` (exclusive).
    fn word_before(&self, end: usize) -> &str {
        let bytes = self.text.as_bytes();
        let start = (0..end)
            .rev()
            .find(|position| !identifier_byte(bytes[*position]))
            .map_or(0, |position| position + 1);
        self.text.get(start..end).unwrap_or_default()
    }

    /// The word inside the string literal from `start` to `end`, when the
    /// literal is a serialized value: its whole text is one word, and it is
    ///
    /// - in SQL, a value of an `IN (…)`, `AS ENUM (…)` or `ARRAY[…]` list
    ///   (pg_dump's `ARRAY['A'::text, …]` too), after `=`, `<>` or `!=`, after
    ///   `DEFAULT`, or after `ADD VALUE`;
    /// - elsewhere, the value of a [`VALUE_ATTRIBUTES`] name in a serde, strum
    ///   or sqlx attribute (`#[serde(rename = "PAUSED")]`), a TypeScript enum
    ///   member's (`FIFTEEN_MINUTES = "15m"`), a Rust `&str` constant's, a
    ///   match pattern (`"PAUSED" =>`, `Some("PAUSED") =>`,
    ///   `matches!(s, "PAUSED")`, `case "PAUSED":`), an alternative after
    ///   another literal, a `(`, a `=` or at the start of its line
    ///   (`| "PAUSED"`, a TypeScript union's), or a comparison's side
    ///   (`== "PAUSED"`, `"PAUSED" === s`).
    ///
    /// Never a plain assignment, a JSX prop, a call's argument (also when the
    /// call is compared: `getItem("isDemo") === "true"` names `true` alone), a
    /// closure's result (`|_| "PAUSED"`) or a message (`RAISE NOTICE 'PAUSED'`).
    fn value_literal(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        let bytes = self.text.as_bytes();
        let quote = bytes[start];
        if !matches!(quote, b'"' | b'\'') || end < start + 2 || bytes[end - 1] != quote {
            return None;
        }
        let (from, to) = (start + 1, end - 1);
        let word = &bytes[from..to];
        if word.is_empty()
            || !word
                .iter()
                .all(|byte| identifier_byte(*byte) || matches!(byte, b'-' | b'.'))
        {
            return None;
        }
        let value = Some((from, to));
        let previous = self.code_before(start).next();
        let byte_before = |position: usize| bytes[position.saturating_sub(1)];
        if self.syntax == Some(Syntax::Sql) {
            return self.sql_value(start, previous?).then_some((from, to));
        }
        if let Some(previous) = previous {
            match bytes[previous] {
                // A comparison: `==`, `!=`, `===`, `!==`.
                b'=' if matches!(byte_before(previous), b'=' | b'!') => return value,
                b'=' if self.attribute_value(start, previous)
                    || self.enum_member(previous)
                    || self.str_constant(previous, &self.text[from..to]) =>
                {
                    return value
                }
                b'|' if byte_before(previous) != b'|' && self.alternative(previous) => {
                    return value
                }
                _ => {}
            }
            if self.word_before(previous + 1) == "case" {
                return value;
            }
        }
        // After it: `=>`, `|` or a comparison; past one `)` only for `Some("X")`,
        // `Ok("X")` or `Err("X")`, a pattern, never a call's argument.
        let wrapped = previous.is_some_and(|open| {
            bytes[open] == b'(' && ["Some", "Ok", "Err"].contains(&self.word_before(open))
        });
        let mut after = self.code_after(end).peekable();
        if wrapped && after.peek().is_some_and(|close| bytes[*close] == b')') {
            after.next();
        }
        if let Some(next) = after.next() {
            let following = bytes.get(next + 1).copied();
            match (bytes[next], following) {
                (b'=', Some(b'>' | b'=')) | (b'!', Some(b'=')) => return value,
                (b'|', following) if following != Some(b'|') => {
                    // Another literal alternative follows, or it is a wrapped
                    // pattern's (`Some("X") | Some("Y")`).
                    let text_follows = (next + 1..bytes.len())
                        .find(|position| !bytes[*position].is_ascii_whitespace())
                        .is_some_and(|first| self.kinds[first] == Lexeme::Text);
                    if wrapped || text_follows {
                        return value;
                    }
                }
                _ => {}
            }
        }
        // `matches!(s, "X")`: a pattern after the scrutinee.
        let mut depth = 0usize;
        let mut comma = false;
        for position in self.code_before(start) {
            match bytes[position] {
                b')' | b']' | b'}' => depth += 1,
                b'(' | b'[' | b'{' if depth > 0 => depth -= 1,
                b',' if depth == 0 => comma = true,
                b'(' => {
                    let name_end = position;
                    let is_matches = name_end > 0
                        && bytes[name_end - 1] == b'!'
                        && self.word_before(name_end - 1) == "matches";
                    return (is_matches && comma).then_some((from, to));
                }
                b'[' | b'{' => return None,
                _ => {}
            }
        }
        None
    }

    /// Whether the `|` at `bar` separates alternatives: after another literal,
    /// a `(` or a `=`, or first on its line; not a closure's (`|_| "X"`).
    fn alternative(&self, bar: usize) -> bool {
        let bytes = self.text.as_bytes();
        let Some(before) = (0..bar)
            .rev()
            .find(|position| !matches!(bytes[*position], b' ' | b'\t'))
        else {
            return true;
        };
        match self.kinds[before] {
            Lexeme::Text => true,
            Lexeme::Comment => false,
            Lexeme::Code => matches!(bytes[before], b'(' | b'=' | b'\n'),
        }
    }

    /// Whether the name before the `=` at `equals` is one of
    /// [`VALUE_ATTRIBUTES`] inside a `#[serde(…)]`, `#[strum(…)]` or
    /// `#[sqlx(…)]` attribute that holds the literal at `literal`.
    fn attribute_value(&self, literal: usize, equals: usize) -> bool {
        let bytes = self.text.as_bytes();
        let name_end = self
            .code_before(equals)
            .next()
            .map_or(0, |position| position + 1);
        if !VALUE_ATTRIBUTES.contains(&self.word_before(name_end)) {
            return false;
        }
        let Some(attribute) = (0..literal).rev().find(|position| {
            self.kinds[*position] == Lexeme::Code && bytes[*position..].starts_with(b"#[")
        }) else {
            return false;
        };
        let Ok(serializer) = regex::Regex::new(r"^#\[\s*(?:serde|strum|sqlx)\s*\(") else {
            return false;
        };
        serializer.is_match(self.text.get(attribute..literal).unwrap_or_default())
            && matching(bytes, &self.kinds, attribute + 1) > literal
    }

    /// Whether the `=` at `equals` gives a member its value in a TypeScript
    /// `enum Name { … }`.
    fn enum_member(&self, equals: usize) -> bool {
        if self.syntax != Some(Syntax::Script) {
            return false;
        }
        let bytes = self.text.as_bytes();
        let mut depth = 0usize;
        for position in self.code_before(equals) {
            match bytes[position] {
                b')' | b']' | b'}' => depth += 1,
                b'(' | b'[' if depth > 0 => depth -= 1,
                b'{' if depth > 0 => depth -= 1,
                b'{' => {
                    let mut words = self.code_before(position);
                    let Some(name_end) = words.next() else {
                        return false;
                    };
                    let name = self.word_before(name_end + 1);
                    let keyword_end = (0..name_end + 1 - name.len()).rev().find(|p| {
                        self.kinds[*p] == Lexeme::Code && !bytes[*p].is_ascii_whitespace()
                    });
                    return !name.is_empty()
                        && keyword_end.is_some_and(|end| self.word_before(end + 1) == "enum");
                }
                b'(' | b'[' | b';' => return false,
                _ => {}
            }
        }
        false
    }

    /// Whether the `=` at `equals` gives a Rust `&str` constant or static
    /// named for it the `value` (`pub const OPEN: &str = "open";`, also under
    /// doc comments and attributes).
    fn str_constant(&self, equals: usize, value: &str) -> bool {
        if self.syntax != Some(Syntax::Rust) {
            return false;
        }
        let bytes = self.text.as_bytes();
        let mut statement = self
            .code_before(equals)
            .find(|position| matches!(bytes[*position], b';' | b'{' | b'}'))
            .map_or(0, |position| position + 1);
        // Past its doc comments and attributes.
        while let Some(start) = next_code(bytes, &self.kinds, statement).filter(|s| *s < equals) {
            if !bytes[start..].starts_with(b"#[") {
                statement = start;
                break;
            }
            statement = matching(bytes, &self.kinds, start + 1);
        }
        let code: String = (statement..equals)
            .map(|position| match self.kinds[position] {
                Lexeme::Code => char::from(bytes[position]),
                _ => ' ',
            })
            .collect();
        let Ok(constant) = regex::Regex::new(
            r"^(?:pub(?:\s*\([^)]*\))?\s+)?(?:const|static)\s+(\w+)\s*:\s*&\s*(?:'static\s+)?str$",
        ) else {
            return false;
        };
        // A constant named for its value (`OPEN: &str = "open"`,
        // `STATUS_OPEN`), not a message's (`MESSAGE: &str = "Open"`).
        constant.captures(code.trim()).is_some_and(|captures| {
            let name = captures[1].to_ascii_uppercase();
            let spelled = value.to_ascii_uppercase().replace(['-', '.'], "_");
            name == spelled || name.ends_with(&format!("_{spelled}"))
        })
    }

    /// Whether the SQL literal at `start`, after the code byte `previous`, is
    /// a value: see [`Self::value_literal`].
    fn sql_value(&self, start: usize, previous: usize) -> bool {
        let bytes = self.text.as_bytes();
        let byte_before = |position: usize| bytes[position.saturating_sub(1)];
        let compared = match bytes[previous] {
            b'=' => !matches!(byte_before(previous), b'<' | b'>' | b':'),
            b'>' => byte_before(previous) == b'<',
            _ => false,
        };
        if compared
            || self
                .word_before(previous + 1)
                .eq_ignore_ascii_case("default")
        {
            return true;
        }
        // `ADD VALUE 'X'` (`ADD VALUE IF NOT EXISTS 'X'`): the words before it.
        let mut words = Vec::new();
        let mut position = previous + 1;
        while words.len() < 6 {
            let word = self.word_before(position);
            if word.is_empty() {
                break;
            }
            words.push(word.to_ascii_lowercase());
            position = match (0..position - word.len())
                .rev()
                .find(|p| !bytes[*p].is_ascii_whitespace())
            {
                Some(p) => p + 1,
                None => break,
            };
        }
        if words
            .windows(2)
            .any(|pair| pair[0] == "value" && pair[1] == "add")
        {
            return true;
        }
        // A list's value: back past its other values (string literals, not
        // code), their casts (`::text`, `::character varying`, a cast value in
        // parentheses: `('A'::character varying)::text`), commas and comments,
        // to `IN (`, `ENUM (` or `ARRAY[`.
        let mut position = start;
        let mut parentheses = 0usize;
        'walk: while position > 0 {
            position -= 1;
            let byte = bytes[position];
            if byte.is_ascii_whitespace() || self.kinds[position] != Lexeme::Code || byte == b',' {
                continue;
            }
            if identifier_byte(byte) {
                // A cast's type, of one or more words (`character varying`).
                let mut word_start = position + 1 - self.word_before(position + 1).len();
                for _ in 0..4 {
                    if word_start >= 2 && bytes[word_start - 2..word_start] == *b"::" {
                        position = word_start - 2;
                        continue 'walk;
                    }
                    let Some(before) = (0..word_start)
                        .rev()
                        .find(|p| !bytes[*p].is_ascii_whitespace())
                    else {
                        return false;
                    };
                    if !identifier_byte(bytes[before]) {
                        break;
                    }
                    word_start = before + 1 - self.word_before(before + 1).len();
                }
                return false;
            }
            if byte == b')' {
                parentheses += 1;
                continue;
            }
            if byte == b'(' && parentheses > 0 {
                parentheses -= 1;
                continue;
            }
            // A value in parentheses opens on its own: `[('A'::x)::text`.
            if byte == b'('
                && self
                    .code_before(position)
                    .next()
                    .is_some_and(|before| matches!(bytes[before], b',' | b'(' | b'['))
                && !self.code_before(position).next().is_some_and(|before| {
                    let word = self.word_before(before + 1).to_ascii_lowercase();
                    word == "in" || word == "enum"
                })
            {
                continue;
            }
            let opener = match byte {
                b'(' => ["in", "enum"].as_slice(),
                b'[' => ["array"].as_slice(),
                _ => return false,
            };
            return self.code_before(position).next().is_some_and(|word_end| {
                let word = self.word_before(word_end + 1).to_ascii_lowercase();
                opener.contains(&word.as_str())
            });
        }
        false
    }
}

/// The attribute names whose string value is a serialized value: serde's,
/// strum's and sqlx's, in their own attributes.
const VALUE_ATTRIBUTES: [&str; 6] = [
    "rename",
    "alias",
    "serialize",
    "deserialize",
    "to_string",
    "rename_all",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn place(text: &str, extension: &str, quote: &str) -> Option<&'static str> {
        let at = text.find(quote).expect("the quote is in the text");
        Cited::new(text, extension).refused(at, quote.len())
    }

    fn bound(text: &str, extension: &str, anchor: &str) -> Result<usize, &'static str> {
        let at = text.find(anchor).expect("the anchor is in the text");
        Cited::new(text, extension).bound(at, anchor.len())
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
        assert_eq!(place(doc, "rs", "pub enum Policy"), None);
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

    /// Review round 8: `cfg(any(test, …))` items, an `all(test …)` whose
    /// other predicates hold a bracket, and a file an inner `#![cfg(test)]`
    /// makes a test's were product code; `all(not(test), …)` is product code.
    #[test]
    fn every_test_only_cfg_is_refused() {
        let items = "#[cfg(any(test, feature = \"testing\"))]\npub fn fixture() {}\n#[cfg(all(test, target_os = \"linux\"))]\npub fn linux_only() {}\n#[cfg(all(not(test), unix))]\npub fn product() {}\n#[cfg(any(not(test), doc))]\npub fn documented() {}\n";
        assert!(place(items, "rs", "pub fn fixture")
            .unwrap()
            .contains("cfg(test)"));
        assert!(place(items, "rs", "pub fn linux_only")
            .unwrap()
            .contains("cfg(test)"));
        assert_eq!(place(items, "rs", "pub fn product"), None);
        assert_eq!(place(items, "rs", "pub fn documented"), None);
        let inner = "#![cfg(test)]\nuse super::*;\npub fn helper() {}\n";
        assert!(place(inner, "rs", "pub fn helper")
            .unwrap()
            .contains("cfg(test)"));
        assert!(test_predicate("all(test, feature = \"a[b]\")"));
        assert!(!test_predicate("not(test)"));
        assert!(!test_predicate("feature = \"attest\""));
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

    /// Review round 8: one identifier byte outside a comment made a quote
    /// code, so code with a trailing comment cited the comment's words.
    #[test]
    fn a_quote_holds_no_comment() {
        let rust =
            "fn a() {\n    x; // PAUSED is never set\n    y /* PAUSED */ = 1;\n    z = 2;\n}\n";
        for quote in ["x; // PAUSED is never set", "y /* PAUSED */ = 1;"] {
            assert!(
                place(rust, "rs", quote)
                    .unwrap()
                    .contains("holds a comment"),
                "{quote:?}"
            );
        }
        assert_eq!(place(rust, "rs", "z = 2;"), None);
        let ts = "const a = 1 // PAUSED\nconst b = 2\n";
        assert!(place(ts, "ts", "const a = 1 // PAUSED")
            .unwrap()
            .contains("holds a comment"));
        assert_eq!(place(ts, "ts", "const b = 2"), None);
    }

    /// Review round 8: a quote of keywords alone (`} else {`) passed when it
    /// was unique.
    #[test]
    fn a_quote_names_something_but_keywords() {
        let rust =
            "fn a() {\n    if x {\n    } else {\n        return None;\n    }\n    Ok(())\n}\n";
        for quote in ["} else {", "return None;", "Ok(())"] {
            assert!(
                place(rust, "rs", quote).unwrap().contains("keywords"),
                "{quote:?}"
            );
        }
        assert_eq!(place(rust, "rs", "if x {"), None);
        let ts = "} else {\n  return null\n}\nconst value = 1\n";
        assert!(place(ts, "ts", "return null").unwrap().contains("keywords"));
        assert_eq!(place(ts, "ts", "const value = 1"), None);
        let sql = "SELECT * FROM ballots WHERE x IS NOT NULL;\n";
        assert!(place(sql, "sql", "IS NOT NULL")
            .unwrap()
            .contains("keywords"));
        assert_eq!(place(sql, "sql", "FROM ballots"), None);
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

    /// Review round 8: JSX text was code, an apostrophe in it hid the
    /// brackets after it on its line, and a backtick in a regular
    /// expression opened a template to the end of the file.
    #[test]
    fn jsx_text_and_regular_expressions_are_literals() {
        let tsx = "const A = () => (\n  <Box label={pick(a)}>\n    PAUSED is never set\n    <p>Don't {show(b)}</p>\n  </Box>\n)\nconst quote = /[`']+/g\nconst after = choose(c)\nconst less = a < b\nconst gen = <T,>(x: T) => x\ninterface I {\n  run: <T>(id: string) => Promise<T>\n  name: string\n}\nconst B = () => (\n  <Field<IUser>\n    // a note\n    render={(record) => show(record)}\n  />\n)\nconst last = done(d)\n";
        assert!(place(tsx, "tsx", "PAUSED is never set")
            .unwrap()
            .contains("string"));
        assert_eq!(place(tsx, "tsx", "show(b)"), None, "JSX's {{}} is code");
        assert_eq!(place(tsx, "tsx", "pick(a)"), None);
        assert_eq!(place(tsx, "tsx", "<Box label"), None, "a tag is code");
        assert_eq!(place(tsx, "tsx", "const after = choose(c)"), None);
        assert_eq!(place(tsx, "tsx", "const less = a < b"), None);
        assert_eq!(place(tsx, "tsx", "const gen"), None);
        assert_eq!(
            place(tsx, "tsx", "name: string"),
            None,
            "after a generic type"
        );
        assert_eq!(
            place(tsx, "tsx", "render={(record)"),
            None,
            "a generic component"
        );
        assert!(place(tsx, "tsx", "a note").unwrap().contains("comment"));
        assert_eq!(place(tsx, "tsx", "const last = done(d)"), None);
        let kinds = classify(tsx, "tsx");
        let text = |what: &str| {
            let at = tsx.find(what).unwrap();
            kinds[at..at + what.len()].to_vec()
        };
        assert!(text("[`']+").iter().all(|kind| *kind == Lexeme::Text));
        assert!(text("Don't ").iter().all(|kind| *kind == Lexeme::Text));
        // The brackets after an apostrophe still count.
        let component = "function A() {\n  return (\n    <div>\n      {list.map((item) => <p key={item}>Don't</p>)}\n    </div>\n  )\n}\nfunction B() {\n  return <p>x</p>\n}\n";
        let bounded = bound(component, "tsx", "function A() {").unwrap();
        assert!(!component[..bounded].contains("function B"));
        // Division is no regular expression.
        let ts = "const r = a / b / c\nconst s = `x`\n";
        assert_eq!(place(ts, "ts", "const s"), None);
    }

    /// Review round 8: what the mention check reads is the quote's code: a
    /// comment, a message or a call's string argument names nothing, a
    /// literal that is the value itself does.
    #[test]
    fn the_code_view_keeps_only_code_and_value_literals() {
        let view = |text: &str, extension: &str, quote: &str| {
            let at = text.find(quote).unwrap();
            Cited::new(text, extension).code_view(at, quote.len())
        };
        let rust = "log(\"PAUSED\");\n#[doc = \"PAUSED\"]\n#[serde(rename = \"PAUSED\")]\nmatch s { \"PAUSED\" => 1 }\nbail!(\"PAUSED never set\");\nif s == \"PAUSED\" {}\n";
        assert!(!view(rust, "rs", "log(\"PAUSED\");").contains("PAUSED"));
        assert!(!view(rust, "rs", "#[doc = \"PAUSED\"]").contains("PAUSED"));
        assert!(!view(rust, "rs", "bail!(\"PAUSED never set\");").contains("PAUSED"));
        assert!(view(rust, "rs", "#[serde(rename = \"PAUSED\")]").contains("PAUSED"));
        assert!(view(rust, "rs", "match s { \"PAUSED\" => 1 }").contains("PAUSED"));
        assert!(view(rust, "rs", "if s == \"PAUSED\" {}").contains("PAUSED"));
        let sql = "status TEXT CHECK (status IN ('PAUSED', 'OPEN'))\n";
        assert!(view(sql, "sql", "CHECK (status IN ('PAUSED', 'OPEN'))").contains("PAUSED"));
        let tsx = "const A = () => <p>PAUSED</p>\nconst b = t('PAUSED')\n";
        assert!(!view(tsx, "tsx", "<p>PAUSED</p>").contains("PAUSED"));
        assert!(!view(tsx, "tsx", "t('PAUSED')").contains("PAUSED"));
    }

    /// Review round 7: a file only a `#[cfg(test)] mod name;` declares is a test's.
    #[test]
    fn a_module_only_tests_declare_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("packages/core/src");
        std::fs::create_dir_all(source.join("tally/fixtures")).unwrap();
        std::fs::write(
            source.join("lib.rs"),
            "pub mod tally;\n#[cfg(test)]\nmod helpers;\n#[cfg(any(test, feature = \"testing\"))]\npub mod support;\n",
        )
        .unwrap();
        std::fs::write(
            source.join("tally.rs"),
            "pub mod count;\n#[cfg(test)]\n#[allow(unused)]\nmod fixtures;\n",
        )
        .unwrap();
        for file in [
            "helpers.rs",
            "support.rs",
            "tally/count.rs",
            "tally/fixtures/mod.rs",
        ] {
            std::fs::write(source.join(file), "pub fn f() {}\n").unwrap();
        }
        std::fs::write(source.join("tally/fixtures/deep.rs"), "pub fn g() {}\n").unwrap();
        std::fs::write(source.join("tally/fixtures/mod.rs"), "pub mod deep;\n").unwrap();
        let only = |path: &str| rust_module(root.path(), path).unwrap() == Module::TestOnly;
        assert!(only("packages/core/src/helpers.rs"));
        assert!(only("packages/core/src/support.rs"));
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
        let bounded = bound(rust, "rs", "impl A {").unwrap();
        assert_eq!(&rust[bounded - 1..bounded], "}");
        assert!(!rust[a..bounded].contains("impl B"));
        // An anchor that opens no block: the block it is in.
        let inner = rust.find("fn f()").unwrap();
        let bounded = bound(rust, "rs", "fn f()").unwrap();
        assert!(rust[inner..bounded].contains("x = 1"));
        assert!(!rust[inner..bounded].contains("impl B"));
        // A call the anchor's line opens.
        let call = "fn g() {\n    let x = gate(\n        &a,\n    );\n    other(\n        &a,\n    );\n}\n";
        let at = call.find("let x").unwrap();
        let bounded = bound(call, "rs", "let x = gate(").unwrap();
        assert_eq!(call[at..bounded].matches("&a,").count(), 1);
        // A signature the anchor's line opens: its body.
        let signature =
            "pub fn f(\n    a: u8,\n) -> Result<()> {\n    x = 1;\n}\nfn g() { x = 1; }\n";
        let bounded = bound(signature, "rs", "pub fn f(").unwrap();
        assert!(signature[..bounded].contains("x = 1"));
        assert!(!signature[..bounded].contains("fn g"));
    }

    /// Review round 8: in JavaScript without semicolons a call's anchor ran
    /// on into the next statement's block; a top-level anchor that opens
    /// nothing was bounded by the end of the file; Python and SQL had a flat
    /// 80 lines.
    #[test]
    fn a_chain_is_bounded_by_real_syntax_or_refused() {
        let ts = "function f() {\n  const x = gate(\n    a,\n  )\n  if (ready) {\n    a,\n  }\n}\n";
        let at = ts.find("const x").unwrap();
        let bounded = bound(ts, "ts", "const x = gate(").unwrap();
        assert_eq!(ts[at..bounded].matches("a,").count(), 1);
        assert!(!ts[at..bounded].contains("ready"));
        // A signature's body on the closing line still counts.
        let signature =
            "export function f(\n  a: A,\n): Promise<B> {\n  return a\n}\nconst a = 1\n";
        let bounded = bound(signature, "ts", "export function f(").unwrap();
        assert!(signature[..bounded].contains("return a"));
        assert!(!signature[..bounded].contains("const a"));
        // Top-level anchors that open nothing.
        assert_eq!(
            bound("use a::b;\nfn f() { x(); }\n", "rs", "use a::b;"),
            Err(UNBOUNDED)
        );
        assert_eq!(
            bound("import a from 'a'\nconst x = 1\n", "ts", "import a"),
            Err(UNBOUNDED)
        );
        // Python: the block a line opens, the block it is in, else refused.
        let py = "def f(a):\n    if a:\n        x = 1\n\n        y = 2\n    z = 3\n\ndef g():\n    x = 1\n";
        let bounded = bound(py, "py", "def f(a):").unwrap();
        assert!(py[..bounded].contains("z = 3"));
        assert!(!py[..bounded].contains("def g"));
        let at = py.find("if a:").unwrap();
        let bounded = bound(py, "py", "if a:").unwrap();
        assert!(py[at..bounded].contains("y = 2"));
        assert!(!py[at..bounded].contains("z = 3"));
        let at = py.find("x = 1").unwrap();
        let bounded = bound(py, "py", "x = 1").unwrap();
        assert!(py[at..bounded].contains("y = 2"));
        assert!(!py[at..bounded].contains("z = 3"));
        let signature = "def h(\n    a,\n) -> int:\n    return a\nx = 2\n";
        let bounded = bound(signature, "py", "def h(").unwrap();
        assert!(signature[..bounded].contains("return a"));
        assert!(!signature[..bounded].contains("x = 2"));
        assert_eq!(bound("a = 1\nb = 2\n", "py", "a = 1"), Err(UNBOUNDED));
        // SQL: the bracket the line opens, else its statement.
        let sql =
            "CREATE TABLE a (\n  status TEXT,\n  kind TEXT\n);\nCREATE TABLE b (status TEXT);\n";
        let bounded = bound(sql, "sql", "CREATE TABLE a (").unwrap();
        assert!(sql[..bounded].contains("kind"));
        assert!(!sql[..bounded].contains("TABLE b"));
        let statement = "UPDATE a SET\n  status = 1\nWHERE id = 2;\nUPDATE b SET status = 3;\n";
        let bounded = bound(statement, "sql", "UPDATE a SET").unwrap();
        assert!(statement[..bounded].contains("WHERE id"));
        assert!(!statement[..bounded].contains("UPDATE b"));
    }

    /// The words of `quote` in `text` that the mention check reads.
    fn view(text: &str, extension: &str, quote: &str) -> String {
        let at = text.find(quote).expect("the quote is in the text");
        Cited::new(text, extension).code_view(at, quote.len())
    }

    /// Review round 9: a one-word string after any name and `=` counted (a plain assignment, a
    /// JSX prop), every SQL literal counted (`RAISE NOTICE`), and a match pattern inside
    /// brackets (`Some("X") =>`, `matches!(s, "X")`) did not.
    #[test]
    fn only_serialized_values_count_as_a_string_literal_mention() {
        let rust = "#[serde(alias = \"PAUSED\")]\n#[strum(serialize = \"PAUSED\")]\nlet s = \"PAUSED\";\nmatch s { Some(\"PAUSED\") => 1, \"PAUSED\" | \"OPEN\" => 2 }\nif matches!(s, \"PAUSED\") {}\n";
        for quote in [
            "#[serde(alias = \"PAUSED\")]",
            "#[strum(serialize = \"PAUSED\")]",
            "Some(\"PAUSED\") =>",
            "\"PAUSED\" | \"OPEN\" =>",
            "matches!(s, \"PAUSED\")",
        ] {
            assert!(view(rust, "rs", quote).contains("PAUSED"), "{quote}");
        }
        assert!(!view(rust, "rs", "let s = \"PAUSED\";").contains("PAUSED"));
        let tsx = "if (\"PAUSED\" === s) {}\nswitch (s) {\n  case \"PAUSED\":\n}\nconst t = \"PAUSED\"\nconst A = () => <Tab label=\"PAUSED\" />\ntype S =\n  | \"PAUSED\"\n  | \"OPEN\"\n";
        for quote in ["if (\"PAUSED\" === s)", "case \"PAUSED\":", "| \"PAUSED\""] {
            assert!(view(tsx, "tsx", quote).contains("PAUSED"), "{quote}");
        }
        for quote in ["const t = \"PAUSED\"", "<Tab label=\"PAUSED\" />"] {
            assert!(!view(tsx, "tsx", quote).contains("PAUSED"), "{quote}");
        }
        // A union's line is a value, not a quote of keywords alone.
        assert_eq!(place(tsx, "tsx", "| \"PAUSED\""), None);
        let sql = "status TEXT DEFAULT 'PAUSED' CHECK (status IN ('OPEN', 'PAUSED'));\nUPDATE a SET status = 'PAUSED';\nRAISE NOTICE 'PAUSED';\nSELECT f('PAUSED');\n";
        for quote in [
            "DEFAULT 'PAUSED'",
            "IN ('OPEN', 'PAUSED')",
            "status = 'PAUSED'",
        ] {
            assert!(view(sql, "sql", quote).contains("PAUSED"), "{quote}");
        }
        assert!(!view(sql, "sql", "RAISE NOTICE 'PAUSED'").contains("PAUSED"));
        assert!(!view(sql, "sql", "SELECT f('PAUSED')").contains("PAUSED"));
    }

    /// Review round 9: `#[doc = "…"]` is documentation, as a `///` comment is.
    #[test]
    fn a_doc_attribute_is_a_comment() {
        let rust = "#[doc = \"PAUSED is never set\"]\npub enum Status { Open }\n";
        assert!(place(rust, "rs", "#[doc = \"PAUSED is never set\"]")
            .unwrap()
            .contains("comment"));
        assert_eq!(place(rust, "rs", "pub enum Status"), None);
    }

    /// Review round 9: a test-only field, variant or match arm ran on to the next item's `;`
    /// or block, so the product code after it was refused as a test's.
    #[test]
    fn a_test_only_field_variant_or_arm_ends_at_its_comma() {
        let rust = "pub(crate) enum Relation {\n    Production,\n    #[cfg(test)]\n    StatisticsTest,\n}\n\nimpl Relation {\n    fn sql(self) -> &'static str {\n        match self {\n            Self::Production => \"a\",\n            #[cfg(test)]\n            Self::StatisticsTest => \"b\",\n        }\n    }\n}\n\npub(crate) fn count_distinct_voters_by_channel_query(\n    relation: Relation,\n) -> String {\n    String::new()\n}\npub struct Endpoints {\n    #[cfg(any(test, feature = \"test-support\"))]\n    pub aws: Option<HashMap<String, String>>,\n    pub fake_provider: Option<String>,\n}\n";
        for quote in [
            "StatisticsTest,",
            "Self::StatisticsTest => \"b\"",
            "pub aws",
        ] {
            assert!(
                place(rust, "rs", quote).unwrap().contains("cfg(test)"),
                "{quote}"
            );
        }
        for quote in [
            "impl Relation {",
            "pub(crate) fn count_distinct_voters_by_channel_query(",
            "pub fake_provider: Option<String>,",
        ] {
            assert_eq!(place(rust, "rs", quote), None, "{quote}");
        }
    }

    /// Review round 9: test functions under `#[test]` or `#[tokio::test]` alone, raw byte
    /// strings, JSX text that starts with a bracket and an apostrophe, and a division after
    /// a postfix `!` or `++`.
    #[test]
    fn test_functions_raw_byte_strings_and_more_lexer_holes() {
        let rust = "#[test]\nfn checks() { run(); }\n#[tokio::test(flavor = \"multi_thread\")]\nasync fn checks_async() { run(); }\nlet b = br#\"x \"PAUSED\" y\"#; let after = 1;\npub fn product() {}\n";
        assert!(place(rust, "rs", "fn checks()")
            .unwrap()
            .contains("cfg(test)"));
        assert!(place(rust, "rs", "async fn checks_async")
            .unwrap()
            .contains("cfg(test)"));
        assert!(place(rust, "rs", "PAUSED").unwrap().contains("string"));
        assert_eq!(place(rust, "rs", "let after = 1;"), None);
        assert_eq!(place(rust, "rs", "pub fn product"), None);
        let tsx = "const A = () => <b>(it's {show(a)})</b>\nconst r = value! / b / c\nconst s = i++ / n / 2\nconst after = pick(d)\n";
        assert_eq!(place(tsx, "tsx", "show(a)"), None);
        assert!(place(tsx, "tsx", "it's").unwrap().contains("string"));
        assert_eq!(place(tsx, "tsx", "b / c"), None, "a division");
        assert_eq!(place(tsx, "tsx", "n / 2"), None, "a division");
        assert_eq!(place(tsx, "tsx", "const after = pick(d)"), None);
        // A generic function is still no element.
        let ts = "const gen = <T>(x: T) => x\nconst after = 1\n";
        assert_eq!(place(ts, "tsx", "const after = 1"), None);
    }

    /// Review round 9: a quote of a common type's name alone names nothing of the product.
    #[test]
    fn a_common_type_alone_names_nothing() {
        let rust = "pub field: Option<String>,\npub other: Vec<bool>,\npub status: Status,\n";
        assert!(place(rust, "rs", "Option<String>")
            .unwrap()
            .contains("keywords"));
        assert!(place(rust, "rs", "Vec<bool>").unwrap().contains("keywords"));
        assert_eq!(place(rust, "rs", "pub status: Status,"), None);
        let ts = "let a: string\nlet b: Promise<boolean>\n";
        assert!(place(ts, "ts", "Promise<boolean>")
            .unwrap()
            .contains("keywords"));
    }

    /// Review round 9: a JSX tag's anchor reached its siblings; an anchor that starts by
    /// closing a block (`} else {`) or a return type with a `;` (`-> [u8; 32] {`) bounded
    /// nothing.
    #[test]
    fn a_tag_bounds_its_element_and_closing_anchors_bound_their_block() {
        let tsx = "const A = () => (\n  <Tabs>\n    <Tab label=\"a\" />\n    <Tab label=\"b\" disabled />\n    <Hidden>\n      <Input source=\"x\" />\n    </Hidden>\n    <Input source=\"y\" />\n  </Tabs>\n)\n";
        let at = tsx.find("<Tab label=\"a\"").unwrap();
        let bounded = bound(tsx, "tsx", "<Tab label=\"a\"").unwrap();
        assert!(!tsx[at..bounded].contains("disabled"));
        let at = tsx.find("<Hidden>").unwrap();
        let bounded = bound(tsx, "tsx", "<Hidden>").unwrap();
        assert!(tsx[at..bounded].contains("source=\"x\""));
        assert!(!tsx[at..bounded].contains("source=\"y\""));
        let rust = "fn f() {\n    if a {\n        x();\n    } else if ready {\n        y();\n    }\n    z();\n}\nfn hash(\n    a: u8,\n) -> [u8; 32] {\n    w();\n}\nfn g() { w(); }\n";
        let at = rust.find("} else if ready {").unwrap();
        let bounded = bound(rust, "rs", "} else if ready {").unwrap();
        assert!(rust[at..bounded].contains("y();"));
        assert!(!rust[at..bounded].contains("z();"));
        let bounded = bound(rust, "rs", "fn hash(").unwrap();
        let at = rust.find("fn hash").unwrap();
        assert!(rust[at..bounded].contains("w();"));
        assert!(!rust[at..bounded].contains("fn g"));
    }

    /// Review round 9c: an unclosed `#[cfg(` whose text ends inside a wide
    /// character sliced a `str` off a character boundary and panicked.
    #[test]
    fn an_unclosed_cfg_before_a_wide_character_does_not_panic() {
        for text in [
            "#[cfg(test é",
            "#[cfg(not é",
            "#[cfg(é",
            "fn a() {}\n#![cfg(é",
        ] {
            let cited = Cited::new(text, "rs");
            let _ = cited.refused(0, 2);
            let _ = cited.code_view(0, text.len());
        }
        assert!(!test_predicate("noté"));
    }

    /// Review round 9c: a closure's result (`|_| "X"`) passed as an
    /// alternative, and a call's argument passed when the call was compared or
    /// matched (`getItem("isDemo") === "true"`, `log("X") == x`).
    #[test]
    fn closures_and_compared_calls_name_no_value() {
        let rust = "let a = v.map(|_| \"PAUSED\");\nlet b = r.unwrap_or_else(|_| \"OPEN\".to_string());\nif log(\"CLOSED\") == x {}\nmatch s { Some(\"ENDED\") | Some(\"DONE\") => 1 }\n";
        assert!(!view(rust, "rs", "v.map(|_| \"PAUSED\")").contains("PAUSED"));
        assert!(!view(rust, "rs", "|_| \"OPEN\".to_string()").contains("OPEN"));
        assert!(!view(rust, "rs", "log(\"CLOSED\") == x").contains("CLOSED"));
        let arms = view(rust, "rs", "Some(\"ENDED\") | Some(\"DONE\") =>");
        assert!(arms.contains("ENDED") && arms.contains("DONE"), "{arms}");
        let ts = "const demo = sessionStorage.getItem(\"isDemo\") === \"true\"\nconst f = (a = \"PAUSED\") => a\ntype S = \"OPEN\" | \"CLOSED\"\n";
        let compared = view(ts, "ts", "sessionStorage.getItem(\"isDemo\") === \"true\"");
        assert!(
            compared.contains("true") && !compared.contains("isDemo"),
            "{compared}"
        );
        assert!(!view(ts, "ts", "(a = \"PAUSED\") => a").contains("PAUSED"));
        let union = view(ts, "ts", "\"OPEN\" | \"CLOSED\"");
        assert!(
            union.contains("OPEN") && union.contains("CLOSED"),
            "{union}"
        );
    }

    /// Review round 9c: `alias =` and the other value attributes counted
    /// anywhere; they count inside serde, strum and sqlx attributes only.
    #[test]
    fn value_attributes_count_inside_serializer_attributes_only() {
        let rust = "#[serde(alias = \"PAUSED\")]\n#[sqlx(rename = \"OPEN\")]\n#[other(alias = \"CLOSED\")]\nlet x = f(alias = \"ENDED\");\n";
        assert!(view(rust, "rs", "#[serde(alias = \"PAUSED\")]").contains("PAUSED"));
        assert!(view(rust, "rs", "#[sqlx(rename = \"OPEN\")]").contains("OPEN"));
        assert!(!view(rust, "rs", "#[other(alias = \"CLOSED\")]").contains("CLOSED"));
        assert!(!view(rust, "rs", "f(alias = \"ENDED\")").contains("ENDED"));
    }

    /// Review round 9c: a TypeScript enum member whose key is not its value,
    /// a Rust `&str` constant, and SQL's enum types, `ADD VALUE`, `<>` and
    /// pg_dump's `ARRAY['A'::text, …]` were refused as values.
    #[test]
    fn enum_members_constants_and_sql_enum_values_count() {
        let ts = "export enum Range {\n  FIFTEEN_MINUTES = \"15m\",\n  ONE_HOUR = \"1h\",\n}\nclass A {\n  x = \"PAUSED\"\n}\n";
        assert!(view(ts, "ts", "FIFTEEN_MINUTES = \"15m\"").contains("15m"));
        assert!(view(ts, "ts", "ONE_HOUR = \"1h\"").contains("1h"));
        assert!(!view(ts, "ts", "x = \"PAUSED\"").contains("PAUSED"));
        let rust = "pub const OPEN: &str = \"open\";\nconst SHUT: &'static str = \"shut\";\nlet s: &str = \"paused\";\n";
        assert!(view(rust, "rs", "pub const OPEN: &str = \"open\";").contains("open"));
        assert!(view(rust, "rs", "const SHUT: &'static str = \"shut\";").contains("shut"));
        assert!(!view(rust, "rs", "let s: &str = \"paused\";").contains("paused"));
        let sql = "CREATE TYPE s AS ENUM ('a1', 'b1');\nALTER TYPE s ADD VALUE 'c1';\nALTER TYPE s ADD VALUE IF NOT EXISTS 'd1';\nSELECT 1 WHERE x <> 'e1';\nCHECK ((status = ANY (ARRAY['f1'::text, 'g1'::text])));\nRAISE NOTICE 'h1';\n";
        let listed = view(sql, "sql", "AS ENUM ('a1', 'b1')");
        assert!(listed.contains("a1") && listed.contains("b1"), "{listed}");
        assert!(view(sql, "sql", "ADD VALUE 'c1'").contains("c1"));
        assert!(view(sql, "sql", "ADD VALUE IF NOT EXISTS 'd1'").contains("d1"));
        assert!(view(sql, "sql", "x <> 'e1'").contains("e1"));
        let array = view(sql, "sql", "ARRAY['f1'::text, 'g1'::text]");
        assert!(array.contains("f1") && array.contains("g1"), "{array}");
        assert!(!view(sql, "sql", "RAISE NOTICE 'h1'").contains("h1"));
    }

    /// Review round 9c: a test-only macro call, a block arm with no comma
    /// after it, a test-only guard's `<` and a test-only `let` with blocks ran
    /// on past their end, or stopped short of it.
    #[test]
    fn test_only_macros_arms_guards_and_lets_end_where_they_end() {
        let rust = "#[cfg(test)]\nsetup_macro! {\n    a => b;\n}\npub fn after_macro() {}\nfn f(x: X) {\n    match x {\n        #[cfg(test)]\n        X::A => {\n            only_test();\n        }\n        X::B => product_b(),\n    }\n    match x {\n        #[cfg(test)]\n        X::C if a < b => guarded_test(),\n        X::D => product_d(),\n    }\n    #[cfg(test)]\n    let y = if c { a } else { test_else() };\n    product_after_let();\n}\n#[cfg(test)]\nconst fn helper() -> u8 {\n    1\n}\npub fn after_const() {}\n";
        for quote in [
            "a => b;",
            "only_test();",
            "guarded_test()",
            "test_else()",
            "fn helper",
        ] {
            assert!(
                place(rust, "rs", quote).is_some_and(|why| why.contains("cfg(test)")),
                "{quote}: {:?}",
                place(rust, "rs", quote)
            );
        }
        for quote in [
            "pub fn after_macro",
            "X::B => product_b(),",
            "X::D => product_d(),",
            "product_after_let();",
            "pub fn after_const",
        ] {
            assert_eq!(place(rust, "rs", quote), None, "{quote}");
        }
    }

    /// Review round 9c: SQL's type names were keywords, so a quote whose only
    /// name is a column called `text` or `date` was refused.
    #[test]
    fn a_column_named_like_a_type_names_something() {
        let sql = "CREATE TABLE t (\n  date DATE,\n  text TEXT,\n  json JSON\n);\n";
        for quote in ["date DATE,", "text TEXT,", "json JSON"] {
            assert_eq!(place(sql, "sql", quote), None, "{quote}");
        }
    }

    /// Review round 9c: more test attributes and paths, a test feature named
    /// `test`, and four lexer holes: `'\''`, a JavaScript string continued by
    /// a backslash, a PostgreSQL `E'…'` string, and `#[cfg_attr(…, doc = …)]`.
    #[test]
    fn more_test_attributes_paths_and_lexer_holes() {
        let rust = "#[rstest]\nfn a() {}\n#[test_case(1)]\nfn b(n: u8) {}\n#[wasm_bindgen_test]\nfn c() {}\n#[bench]\nfn d(b: &mut Bencher) {}\n#[cfg(feature = \"test\")]\npub fn e() {}\nlet q = '\\''; let after_quote = 1;\n#[cfg_attr(feature = \"x\", doc = \"PAUSED never\")]\n#[cfg_attr(feature = \"x\", derive(Clone))]\npub struct S;\n'outer: loop { break 'outer; }\npub r#type: Option<String>,\n";
        for quote in ["fn a()", "fn b(n: u8)", "fn c()", "fn d(b"] {
            assert!(
                place(rust, "rs", quote).is_some_and(|why| why.contains("cfg(test)")),
                "{quote}"
            );
        }
        assert_eq!(place(rust, "rs", "pub fn e()"), None);
        assert_eq!(place(rust, "rs", "let after_quote = 1;"), None);
        assert!(place(
            rust,
            "rs",
            "#[cfg_attr(feature = \"x\", doc = \"PAUSED never\")]"
        )
        .unwrap()
        .contains("comment"));
        assert_eq!(
            place(rust, "rs", "#[cfg_attr(feature = \"x\", derive(Clone))]"),
            None
        );
        assert_eq!(place(rust, "rs", "break 'outer;"), None);
        assert_eq!(place(rust, "rs", "pub r#type"), None);
        assert_eq!(
            place(rust, "rs", "r#type"),
            None,
            "a raw identifier is a name"
        );
        let ts = "const s = \"a\\\nb\"; const after = pick(x)\n";
        assert_eq!(place(ts, "ts", "const after = pick(x)"), None);
        let sql = "SELECT E'it\\'s'; SELECT after_column FROM t;\n";
        assert_eq!(place(sql, "sql", "SELECT after_column FROM t;"), None);
        for path in [
            "packages/braid/src/bench.rs",
            "packages/windmill/src/mock_server.rs",
            "packages/admin-portal/src/MockProvider.tsx",
            "packages/windmill/src/mock/provider.rs",
        ] {
            assert!(refused_path(path).is_some(), "{path}");
        }
    }

    /// Review round 9c: common names alone (`vec![]`, `.clone()`, `Error::new`)
    /// name nothing of the product.
    #[test]
    fn common_names_alone_name_nothing() {
        let rust = "let a = vec![];\nlet b = x.clone();\nreturn Error::new;\n";
        for quote in ["vec![]", ".clone()", "Error::new"] {
            assert!(
                place(rust, "rs", quote).unwrap().contains("keywords"),
                "{quote}"
            );
        }
    }

    /// Review round 9c: a Rust file its parent module does not declare is
    /// compiled by no build, so it is no product code.
    #[test]
    fn an_undeclared_rust_file_is_not_the_products() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("packages/core/src");
        std::fs::create_dir_all(source.join("bin")).unwrap();
        std::fs::write(source.join("lib.rs"), "pub mod declared;\n").unwrap();
        for file in ["declared.rs", "orphan.rs", "bin/tool.rs"] {
            std::fs::write(source.join(file), "pub fn f() {}\n").unwrap();
        }
        let module = |path: &str| rust_module(root.path(), path).unwrap();
        assert_eq!(module("packages/core/src/orphan.rs"), Module::Undeclared);
        assert_eq!(module("packages/core/src/declared.rs"), Module::Product);
        assert_eq!(module("packages/core/src/bin/tool.rs"), Module::Product);
        assert_eq!(module("packages/core/src/lib.rs"), Module::Product);
    }

    /// Review round 9d: a test-only arm whose pattern holds braces ended at
    /// the pattern, one whose body is `if … { } else { }` at its first `}`,
    /// one whose body compares unspaced (`a<b`) ran on past its comma, and a
    /// test-only field named `default` ran on to the next `;`.
    #[test]
    fn test_only_arms_end_after_their_body_and_fields_named_like_items_are_fields() {
        let rust = "fn f(x: E) -> u8 {\n    match x {\n        #[cfg(test)]\n        Self::E { x } => test_only_e(),\n        Self::F => product_f(),\n        #[cfg(test)]\n        Self::G => if a { b() } else { test_only_else() },\n        Self::H => product_h(),\n        #[cfg(test)]\n        Self::I => a<b,\n        Self::J => product_j(),\n    }\n}\nstruct S {\n    #[cfg(test)]\n    default: bool,\n    product_field: u8,\n}\nfn after() { product_after(); }\n";
        for quote in ["test_only_e()", "test_only_else()", "Self::I => a<b"] {
            assert!(
                place(rust, "rs", quote).is_some_and(|why| why.contains("cfg(test)")),
                "{quote}: {:?}",
                place(rust, "rs", quote)
            );
        }
        for quote in [
            "Self::F => product_f(),",
            "Self::H => product_h(),",
            "Self::J => product_j(),",
            "product_field: u8,",
            "product_after();",
        ] {
            assert_eq!(place(rust, "rs", quote), None, "{quote}");
        }
    }

    /// Review round 9d: a `&str` constant under a doc comment or an attribute
    /// was not read as one; and a message constant (`MESSAGE: &str = "Open"`)
    /// is no serialized value: a constant counts when named for its value.
    #[test]
    fn str_constants_under_docs_count_when_named_for_their_value() {
        let rust = "/// The open status.\n#[allow(dead_code)]\npub const OPEN: &str = \"open\";\n/// Closed.\npub(crate) const STATUS_CLOSED: &'static str = \"closed\";\nconst MESSAGE: &str = \"Open\";\n";
        assert!(view(rust, "rs", "pub const OPEN: &str = \"open\";").contains("open"));
        assert!(view(rust, "rs", "STATUS_CLOSED: &'static str = \"closed\";").contains("closed"));
        assert!(!view(rust, "rs", "const MESSAGE: &str = \"Open\";").contains("Open"));
    }

    /// Review round 9d: a module named by `mod r#name;`, `#[path = "…"]` or
    /// `include!("…")`, and a crate root a Cargo `[lib]` or `[[bin]]` path
    /// names, were refused as undeclared.
    #[test]
    fn modules_declared_by_path_include_raw_names_or_cargo_are_declared() {
        let root = tempfile::tempdir().unwrap();
        let package = root.path().join("packages/core");
        std::fs::create_dir_all(package.join("src/other")).unwrap();
        std::fs::write(
            package.join("Cargo.toml"),
            "[package]\nname = \"core\"\n\n[lib]\npath = \"src/core.rs\"\n\n[[bin]]\nname = \"run\"\npath = \"src/run.rs\"\n",
        )
        .unwrap();
        std::fs::write(
            package.join("src/core.rs"),
            "mod r#type;\n#[path = \"other/moved.rs\"]\nmod moved;\ninclude!(\"generated.rs\");\n#[cfg(test)]\n#[path = \"other/fixture.rs\"]\nmod fixture;\n",
        )
        .unwrap();
        for file in [
            "run.rs",
            "type.rs",
            "other/moved.rs",
            "generated.rs",
            "other/fixture.rs",
            "orphan.rs",
        ] {
            std::fs::write(package.join("src").join(file), "pub fn f() {}\n").unwrap();
        }
        // The crate root is `core.rs`: the parent of `src/` files is it, not
        // a `lib.rs`; `orphan.rs` is declared by neither.
        std::fs::write(package.join("src/lib.rs"), "pub mod unrelated;\n").unwrap();
        let module = |path: &str| rust_module(root.path(), path).unwrap();
        for product in [
            "core.rs",
            "run.rs",
            "type.rs",
            "other/moved.rs",
            "generated.rs",
        ] {
            assert_eq!(
                module(&format!("packages/core/src/{product}")),
                Module::Product,
                "{product}"
            );
        }
        assert_eq!(
            module("packages/core/src/other/fixture.rs"),
            Module::TestOnly
        );
        assert_eq!(module("packages/core/src/orphan.rs"), Module::Undeclared);
    }

    /// Review round 9d: a JavaScript string continued by a backslash before a
    /// `\r\n` ended there, SQL's dollar quotes were not strings, and an SQL
    /// list's values cast to `character varying`, cast in parentheses or
    /// split by a comment were not read as its values.
    #[test]
    fn crlf_continuations_dollar_quotes_and_cast_list_values() {
        let ts = "const s = \"a\\\r\nb'\"; const after = pick(x)\r\n";
        assert_eq!(place(ts, "ts", "const after = pick(x)"), None);
        let sql = "COMMENT ON TABLE t IS $$it's$$; SELECT after_column FROM t;\nCREATE FUNCTION f() RETURNS int AS $body$\nBEGIN\n  RETURN body_code();\nEND;\n$body$ LANGUAGE plpgsql;\nSELECT x FROM t WHERE s IN ('a1'::character varying, 'b1'::character varying);\nCHECK (s = ANY (ARRAY[('c1'::character varying)::text, ('d1'::character varying)::text]));\nSELECT y FROM t WHERE s IN ('e1', /* the second */ 'f1');\n";
        assert_eq!(place(sql, "sql", "SELECT after_column FROM t;"), None);
        assert_eq!(
            place(sql, "sql", "RETURN body_code();"),
            None,
            "a function body is code"
        );
        assert!(
            place(sql, "sql", "it's").is_some(),
            "a dollar-quoted string is text"
        );
        let varying = view(
            sql,
            "sql",
            "('a1'::character varying, 'b1'::character varying)",
        );
        assert!(
            varying.contains("a1") && varying.contains("b1"),
            "{varying}"
        );
        let nested = view(
            sql,
            "sql",
            "ARRAY[('c1'::character varying)::text, ('d1'::character varying)::text]",
        );
        assert!(nested.contains("c1") && nested.contains("d1"), "{nested}");
        let commented = view(sql, "sql", "IN ('e1', /* the second */ 'f1')");
        assert!(
            commented.contains("e1") && commented.contains("f1"),
            "{commented}"
        );
    }

    /// Review round 9d: a property's value and a JSX `value` prop handle the
    /// value they hold, for an evidence citation; a message does not.
    #[test]
    fn property_values_and_value_props_handle_their_value() {
        let tsx = "const options = [{id: \"paused\"}, { PAUSED: \"open\" } as const]\nconst a = <option value=\"closed\">x</option>\nconst b = cond ? x : \"ended\"\nlog(\"stopped\")\n";
        let handled = |quote: &str| {
            let at = tsx.find(quote).unwrap();
            Cited::new(tsx, "tsx").handling_view(at, quote.len())
        };
        assert!(handled("{id: \"paused\"}").contains("paused"));
        assert!(handled("{ PAUSED: \"open\" }").contains("open"));
        assert!(handled("<option value=\"closed\">").contains("closed"));
        assert!(!handled("cond ? x : \"ended\"").contains("ended"));
        assert!(!handled("log(\"stopped\")").contains("stopped"));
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
            // Review round 8.
            "packages/sequent-core/src/testing/mod.rs",
            "packages/sequent-core/src/fixtures/ballots.rs",
            "packages/sequent-core/benches/tally.rs",
            "packages/sequent-core/examples/demo.rs",
            "packages/windmill/src/test_utils.rs",
            "packages/admin-portal/src/mocks/handlers.ts",
            // Review round 9.
            "packages/windmill/src/services/fixtures.rs",
            "packages/admin-portal/src/setupTests.ts",
            "packages/ui-essentials/.storybook/preview.tsx",
            "packages/admin-portal/src/election.fixture.ts",
            "packages/admin-portal/src/react-app-env.d.ts",
            "packages/braid/bench/mix.rs",
            "packages/voting-portal/nightwatch/commands/login.ts",
            "packages/strand/src/wasm/test.rs",
        ] {
            assert!(refused_path(path).is_some(), "{path}");
        }
        for path in [
            "packages/windmill/src/services/import/import_election_event.rs",
            "packages/admin-portal/src/resources/Election/ElectionDataForm.tsx",
            "packages/sequent-core/src/ballot.rs",
            "packages/sequent-core/src/services/attestation.rs",
        ] {
            assert_eq!(refused_path(path), None, "{path}");
        }
    }
}
