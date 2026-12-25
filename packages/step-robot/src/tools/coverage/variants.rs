// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! The variant check: the levels of the field index against the Rust enums.
//!
//! sequent-core's `battery_enum_schema` example writes the JSON Schema of the
//! presentation and status structs (`roots`, by field-index scope) and of the
//! enums stored as text (`types`); the committed copy for each product is
//! `coverage/rust-enums/<product>.json`, which the core lane compares with the
//! example's output. A row of finite levels maps to its enum through the
//! struct field it names, or through `coverage/enum-map.json` where the field
//! is stored as text or in a struct without a schema. The serialized variant
//! names must be the documented levels: a variant with no level needs an
//! `unreachable` record with a rationale quoting the line it cites, and a level that names
//! no variant is an error. A row of finite levels with no Rust enum is listed
//! under `no_enum` with such a rationale; a row of `false` and `true`
//! is a boolean and needs no entry.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use indexmap::IndexMap;
use serde_json::{json, Map, Value as Json};

use super::split::Split;
use super::{get, py_str, relative, Row};
use crate::libraries::py;

/// The format of the schema and mapping files and of enum-variants.json.
pub const VERSION: u64 = 1;
/// The committed schemas, one file per product, under the battery.
pub const SCHEMA_DIR: &str = "coverage/rust-enums";
/// The explicit mapping, under the battery.
pub const MAP: &str = "coverage/enum-map.json";
/// The output written beside coverage.md.
pub const OUTPUT: &str = "enum-variants.json";
/// The crate whose sources declare the enums.
const SOURCES: &str = "packages/sequent-core/src";
/// The levels of a boolean row.
const BOOLEAN: [&str; 2] = ["false", "true"];
const NULL: &str = "null";

/// The committed schema of one product.
pub fn schema_path(base: &Path, product: &str) -> PathBuf {
    base.join(SCHEMA_DIR).join(format!("{product}.json"))
}

/// What a schema node holds once `$ref`s and `Option`s are resolved.
#[derive(Debug, PartialEq, Eq)]
pub enum Shape {
    /// An enum of these serialized variants, with its definition name.
    Enum(Option<String>, Vec<String>),
    /// `true` or `false`.
    Boolean,
    /// Anything else.
    Other,
}

/// The definitions of every root and type, by name.
type Definitions = BTreeMap<String, Json>;

fn reference(node: &Json) -> Option<&str> {
    node.get("$ref")
        .and_then(Json::as_str)
        .and_then(|target| target.rsplit('/').next())
}

fn is_null(node: &Json) -> bool {
    node.get("type").and_then(Json::as_str) == Some(NULL)
}

/// The alternative of an `Option` (`anyOf` or `allOf` of one schema and
/// `null`). A node with properties of its own is a struct, whose one `allOf`
/// is a struct flattened into it, not its only alternative.
fn only_alternative(node: &Json) -> Option<&Json> {
    if node.get("properties").is_some() {
        return None;
    }
    ["anyOf", "allOf"].iter().find_map(|key| {
        let alternatives: Vec<&Json> = node
            .get(*key)?
            .as_array()?
            .iter()
            .filter(|item| !is_null(item))
            .collect();
        match alternatives.as_slice() {
            [single] => Some(*single),
            _ => None,
        }
    })
}

/// Follows `$ref`s and `Option`s; returns the node and the last definition name.
fn resolve<'a>(mut node: &'a Json, definitions: &'a Definitions) -> (&'a Json, Option<String>) {
    let mut name = None;
    for _ in 0..definitions.len() + 2 {
        if let Some(target) = reference(node) {
            match definitions.get(target) {
                Some(found) => {
                    name = Some(target.to_string());
                    node = found;
                }
                None => return (node, name),
            }
        } else if let Some(single) = only_alternative(node) {
            node = single;
        } else {
            break;
        }
    }
    (node, name)
}

fn is_type(node: &Json, wanted: &str) -> bool {
    match node.get("type") {
        Some(Json::String(kind)) => kind == wanted,
        Some(Json::Array(kinds)) => {
            kinds.iter().any(|k| k == wanted) && kinds.iter().all(|k| k == wanted || k == NULL)
        }
        _ => false,
    }
}

fn enum_values(node: &Json) -> Option<Vec<String>> {
    let values = node.get("enum")?.as_array()?;
    Some(
        values
            .iter()
            .filter(|value| !value.is_null())
            .map(py_str)
            .collect(),
    )
}

/// The serialized variants of one `oneOf` or `anyOf` alternative: unit
/// variants as `enum` or `const`, a newtype or struct variant as an object of
/// one required property (serde's external tag).
fn alternative_variants(node: &Json, definitions: &Definitions) -> Option<Vec<String>> {
    let (node, _) = resolve(node, definitions);
    if is_null(node) {
        return Some(Vec::new());
    }
    if let Some(values) = enum_values(node) {
        return Some(values);
    }
    if let Some(value) = node.get("const") {
        return Some(vec![py_str(value)]);
    }
    let required = node.get("required")?.as_array()?;
    match required.as_slice() {
        [tag] if is_type(node, "object") => Some(vec![py_str(tag)]),
        _ => None,
    }
}

/// What a schema node holds.
pub fn shape(node: &Json, definitions: &Definitions) -> Shape {
    let (node, name) = resolve(node, definitions);
    if is_type(node, "boolean") {
        return Shape::Boolean;
    }
    if let Some(values) = enum_values(node) {
        return Shape::Enum(name, values);
    }
    for key in ["oneOf", "anyOf"] {
        let Some(alternatives) = node.get(key).and_then(Json::as_array) else {
            continue;
        };
        let mut variants = Vec::new();
        for alternative in alternatives {
            match alternative_variants(alternative, definitions) {
                Some(found) => variants.extend(found),
                None => return Shape::Other,
            }
        }
        return Shape::Enum(name, variants);
    }
    Shape::Other
}

/// The node of a field below a struct node: through properties, `Option`s,
/// map values (`additionalProperties`) and list items.
fn field<'a>(node: &'a Json, name: &str, definitions: &'a Definitions) -> Option<&'a Json> {
    let mut node = resolve(node, definitions).0;
    for _ in 0..3 {
        if let Some(found) = node.get("properties").and_then(|p| p.get(name)) {
            return Some(found);
        }
        // A struct flattened in, or the fields of an enum's alternatives.
        let alternative = ["oneOf", "anyOf", "allOf"]
            .iter()
            .filter_map(|key| node.get(*key).and_then(Json::as_array))
            .flatten()
            .find_map(|item| {
                resolve(item, definitions)
                    .0
                    .get("properties")
                    .and_then(|p| p.get(name))
            });
        if alternative.is_some() {
            return alternative;
        }
        let inner = node
            .get("additionalProperties")
            .filter(|inner| inner.is_object())
            .or_else(|| node.get("items").filter(|inner| inner.is_object()))?;
        node = resolve(inner, definitions).0;
    }
    None
}

/// The committed schema, read.
pub struct Schema {
    roots: IndexMap<String, Json>,
    definitions: Definitions,
    /// The names of the `types` section.
    types: BTreeSet<String>,
}

impl Schema {
    /// Reads a schema document; conflicting definitions of one name are errors.
    pub fn from_json(document: &Json) -> std::result::Result<Self, Vec<String>> {
        let mut errors = Vec::new();
        if get(document, "version").and_then(Json::as_u64) != Some(VERSION) {
            errors.push(format!("its version is not {VERSION}"));
        }
        let mut definitions = Definitions::new();
        let mut define =
            |name: &str, schema: &Json, errors: &mut Vec<String>| match definitions.get(name) {
                Some(known) if known != schema => errors.push(format!(
                    "two different types are both called {name}; the check cannot tell them apart"
                )),
                _ => {
                    definitions.insert(name.to_string(), schema.clone());
                }
            };
        let mut roots = IndexMap::new();
        let mut types = BTreeSet::new();
        let section = |key: &str| {
            get(document, key)
                .and_then(Json::as_object)
                .cloned()
                .unwrap_or_default()
        };
        for (key, schema) in section("roots") {
            for (name, found) in schema
                .get("definitions")
                .and_then(Json::as_object)
                .into_iter()
                .flatten()
            {
                define(name, found, &mut errors);
            }
            roots.insert(key, schema);
        }
        for (name, schema) in section("types") {
            for (inner, found) in schema
                .get("definitions")
                .and_then(Json::as_object)
                .into_iter()
                .flatten()
            {
                define(inner, found, &mut errors);
            }
            let mut own = schema.clone();
            if let Some(map) = own.as_object_mut() {
                for key in ["$schema", "title", "definitions"] {
                    map.shift_remove(key);
                }
            }
            define(&name, &own, &mut errors);
            types.insert(name);
        }
        if roots.is_empty() && definitions.is_empty() {
            errors.push("it holds no roots and no types".into());
        }
        if errors.is_empty() {
            Ok(Self {
                roots,
                definitions,
                types,
            })
        } else {
            Err(errors)
        }
    }

    /// Every enum-typed field below the roots, as `scope.field` (the name a
    /// field-index row would have, through `Option`s, map values and list
    /// items as [`Schema::row_shape`] walks them), with its enum's name.
    ///
    /// The walk also reaches the element of a tuple (`field[0]`, `field[1]`,
    /// ...), the values of a map flattened into its struct (`scope.*`), the
    /// fields of a struct flattened in as alternatives (`oneOf`, `anyOf`,
    /// `allOf` of objects, at the struct's own path), and the fields of an
    /// enum's struct and newtype variants (`field.<variant>.<inner>`, as
    /// serde's external tag lays them out); an internal tag's own property is
    /// the variant's name, not a field.
    pub fn enum_fields(&self) -> BTreeMap<String, String> {
        let mut found = BTreeMap::new();
        // A struct that is a root of its own is walked under its own scope,
        // the one its rows name, and not again inside another root.
        let titles: Vec<String> = self
            .roots
            .values()
            .filter_map(|schema| schema.get("title").and_then(Json::as_str))
            .map(str::to_string)
            .collect();
        for (root, schema) in &self.roots {
            let own = schema
                .get("title")
                .and_then(Json::as_str)
                .map(str::to_string);
            let mut seen: Vec<String> = titles
                .iter()
                .filter(|title| Some(*title) != own.as_ref())
                .cloned()
                .collect();
            self.walk(schema, root, false, &mut seen, &mut found);
        }
        found
    }

    /// The node below map values and list items, which add no segment: a
    /// field of type `HashMap<String, Status>` or `Vec<Status>` holds
    /// `Status`. The node returned is not resolved, so its shape keeps the
    /// enum's definition name.
    fn element<'a>(&'a self, node: &'a Json) -> &'a Json {
        let mut current = node;
        for _ in 0..3 {
            let resolved = resolve(current, &self.definitions).0;
            if resolved.get("properties").is_some() {
                break;
            }
            let inner = resolved
                .get("additionalProperties")
                .filter(|inner| inner.is_object())
                .or_else(|| resolved.get("items").filter(|inner| inner.is_object()));
            match inner {
                Some(inner) => current = inner,
                None => break,
            }
        }
        current
    }

    /// What a field holds, each with the suffix its path gets: the element
    /// below map values and list items (no suffix), or each element of a
    /// tuple (`[0]`, `[1]`, ...: `items` as a list, or `prefixItems`).
    fn held<'a>(&'a self, node: &'a Json) -> Vec<(String, &'a Json)> {
        let element = self.element(node);
        let resolved = resolve(element, &self.definitions).0;
        let tuple = resolved
            .get("prefixItems")
            .or_else(|| resolved.get("items"))
            .and_then(Json::as_array);
        match tuple {
            Some(items) => items
                .iter()
                .enumerate()
                .flat_map(|(index, item)| {
                    self.held(item)
                        .into_iter()
                        .map(move |(suffix, inner)| (format!("[{index}]{suffix}"), inner))
                })
                .collect(),
            None => vec![(String::new(), element)],
        }
    }

    /// Records the enum fields below `node` at `path`. `alternative` is
    /// whether `node` is one alternative of a `oneOf`, `anyOf` or `allOf`,
    /// where a property of one inline value is an internal tag.
    fn walk(
        &self,
        node: &Json,
        path: &str,
        alternative: bool,
        seen: &mut Vec<String>,
        found: &mut BTreeMap<String, String>,
    ) {
        // The field's own type and, below a map or a list, its element's:
        // each is walked once on a path, so a recursive type ends.
        let (_, outer) = resolve(node, &self.definitions);
        let (node, inner) = resolve(self.element(node), &self.definitions);
        let mut names: Vec<String> = outer.into_iter().chain(inner).collect();
        names.dedup();
        if names.iter().any(|name| seen.contains(name)) || seen.len() > 64 {
            return;
        }
        seen.extend(names.iter().cloned());
        let properties = node
            .get("properties")
            .and_then(Json::as_object)
            .into_iter()
            .flatten()
            .map(|(field, child)| (format!("{path}.{field}"), child));
        // A map flattened into the struct: its values sit beside the fields.
        let flattened = node
            .get("properties")
            .and(node.get("additionalProperties"))
            .filter(|extra| extra.is_object())
            .map(|extra| (format!("{path}.*"), extra));
        for (child_path, child) in properties.chain(flattened) {
            for (suffix, held) in self.held(child) {
                let held_path = format!("{child_path}{suffix}");
                match shape(held, &self.definitions) {
                    Shape::Enum(None, variants) if alternative && variants.len() == 1 => {}
                    Shape::Enum(enum_name, _) => {
                        found.insert(held_path.clone(), enum_name.unwrap_or(held_path.clone()));
                        // The fields of its struct and newtype variants.
                        self.walk(held, &held_path, false, seen, found);
                    }
                    Shape::Boolean => {}
                    Shape::Other => self.walk(held, &held_path, false, seen, found),
                }
            }
        }
        // Alternatives of objects: a struct flattened in, or an enum's
        // variants, whose fields sit at this path.
        for key in ["oneOf", "anyOf", "allOf"] {
            for item in node.get(key).and_then(Json::as_array).into_iter().flatten() {
                self.walk(item, path, true, seen, found);
            }
        }
        seen.truncate(seen.len() - names.len());
    }

    /// The enums of the `types` section and their own definitions' names.
    pub fn type_names(&self) -> &BTreeSet<String> {
        &self.types
    }

    /// The variants of a named enum, or `None` when it is not an enum.
    pub fn named(&self, name: &str) -> Option<Vec<String>> {
        let schema = self.definitions.get(name)?;
        match shape(schema, &self.definitions) {
            Shape::Enum(_, variants) => Some(variants),
            _ => None,
        }
    }

    /// What the struct field a row names holds: the root of the longest scope
    /// prefix, then each remaining scope segment and the field.
    pub fn row_shape(&self, scope: &str, field_name: &str) -> Option<Shape> {
        let parts: Vec<&str> = scope.split('.').chain([field_name]).collect();
        let (root, schema) = self
            .roots
            .iter()
            .filter(|(root, _)| {
                let own: Vec<&str> = root.split('.').collect();
                parts.len() > own.len() && parts[..own.len()] == own[..]
            })
            .max_by_key(|(root, _)| root.split('.').count())?;
        let mut node = schema;
        for part in &parts[root.split('.').count()..] {
            node = field(node, part, &self.definitions)?;
        }
        Some(shape(self.element(node), &self.definitions))
    }
}

/// One entry of enum-map.json that applies to this product.
#[derive(Clone, Debug)]
struct MapEntry {
    place: String,
    data: Map<String, Json>,
}

impl MapEntry {
    fn text(&self, key: &str) -> String {
        self.data.get(key).map(py_str).unwrap_or_default()
    }
}

/// The explicit mapping, read.
#[derive(Default)]
pub struct Mapping {
    rows: Vec<MapEntry>,
    no_enum: Vec<MapEntry>,
    unreachable: Vec<MapEntry>,
    /// Enum fields and types of the schema that no row names, each with why.
    unindexed: Vec<MapEntry>,
}

impl Mapping {
    /// The entries of a mapping document for one product, and the format errors.
    pub fn from_json(document: &Json, product: &str, place: &str) -> (Self, Vec<String>) {
        let mut errors = Vec::new();
        if get(document, "version").and_then(Json::as_u64) != Some(VERSION) {
            errors.push(format!("{place}: its version is not {VERSION}"));
        }
        let mut section = |key: &str, needed: &[&str]| -> Vec<MapEntry> {
            let mut found = Vec::new();
            for (n, item) in get(document, key)
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                let at = format!("{place}#{key}[{n}]");
                let Some(data) = item.as_object() else {
                    errors.push(format!("{at}: must be a JSON object"));
                    continue;
                };
                if data
                    .get("product")
                    .is_some_and(|p| p.as_str() != Some(product))
                {
                    continue;
                }
                for key in needed {
                    if data
                        .get(*key)
                        .and_then(Json::as_str)
                        .is_none_or(|text| text.trim().is_empty())
                    {
                        errors.push(format!("{at}: {key} must be text"));
                    }
                }
                found.push(MapEntry {
                    place: at,
                    data: data.clone(),
                });
            }
            found
        };
        let mapping = Self {
            rows: section("rows", &["row", "enum", "reason"]),
            no_enum: section("no_enum", &["row", "rationale"]),
            unreachable: section("unreachable", &["enum", "variant", "rationale"]),
            unindexed: section("unindexed", &["enum", "rationale"]),
        };
        (mapping, errors)
    }

    fn row(&self, name: &str) -> Option<&MapEntry> {
        self.rows.iter().find(|entry| entry.text("row") == name)
    }

    fn no_enum(&self, name: &str) -> Option<&MapEntry> {
        self.no_enum.iter().find(|entry| entry.text("row") == name)
    }

    fn unindexed(&self, field: Option<&str>, enum_name: &str) -> Option<&MapEntry> {
        self.unindexed.iter().find(|entry| {
            entry.text("enum") == enum_name && entry.text("field") == field.unwrap_or_default()
        })
    }

    fn unreachable(&self, name: &str, variant: &str) -> Option<&MapEntry> {
        self.unreachable
            .iter()
            .find(|entry| entry.text("enum") == name && entry.text("variant") == variant)
    }
}

/// One row and the enum it maps to: each field is reported on its own, so a
/// variant one row's cases cover is not credited to another row of the same
/// enum.
struct Mapped {
    enum_name: String,
    variants: Vec<String>,
    row: String,
    /// The variants this row documents as levels.
    documented: BTreeSet<String>,
    /// This row's split of each level.
    splits: BTreeMap<String, Split>,
}

/// The result of the check: enum-variants.json and the errors.
pub struct Checked {
    /// enum-variants.json.
    pub document: Json,
    /// Each error, one line.
    pub problems: Vec<String>,
}

/// Where `enum NAME` is declared under sequent-core's sources.
fn source_of(root: &Path, name: &str, files: &[PathBuf]) -> Json {
    let needle = regex::Regex::new(&format!(r"\benum\s+{}\b", regex::escape(name)));
    let Ok(needle) = needle else {
        return Json::Null;
    };
    files
        .iter()
        .find(|path| std::fs::read_to_string(path).is_ok_and(|text| needle.is_match(&text)))
        .and_then(|path| path.strip_prefix(root).ok())
        .map_or(Json::Null, |path| json!(path.to_string_lossy()))
}

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// The ways source code writes a serialized name: as it is, and as the
/// Rust or TypeScript identifier (`allowed-with-msg`: `AllowedWithMsg`,
/// `allowedWithMsg`, `allowed_with_msg`, `ALLOWED_WITH_MSG`). Matched with
/// their case, so `Alphabetical` is a spelling of `alphabetical` and
/// `ALPHABETICAL` is one too, but `alphaBetical` is not.
fn spellings(name: &str) -> Vec<String> {
    let words: Vec<&str> = name
        .split(['-', '_', '.'])
        .filter(|word| !word.is_empty())
        .collect();
    let capital = |word: &str| {
        let mut chars = word.chars();
        chars.next().map_or_else(String::new, |first| {
            first.to_uppercase().collect::<String>() + chars.as_str()
        })
    };
    let upper: String = words.iter().map(|word| capital(word)).collect();
    let lower: String = words
        .iter()
        .enumerate()
        .map(|(index, word)| {
            if index == 0 {
                (*word).to_string()
            } else {
                capital(word)
            }
        })
        .collect();
    let snake = words.join("_");
    let mut found = vec![name.to_string(), upper, lower, snake.to_uppercase(), snake];
    let mut seen = BTreeSet::new();
    found.retain(|spelling| !spelling.is_empty() && seen.insert(spelling.clone()));
    found
}

/// An entry whose cited lines do not mention what it justifies: the
/// variant of an unreachable entry, the field of a no_enum or unindexed
/// entry, or the enum of an unindexed type. The name must appear in the code
/// of a citation's last quote, not in a comment or a message
/// ([`super::cited_code::Cited::code_view`]: a string literal counts only
/// when it is the serialized value itself, such as a serde `rename` or a SQL
/// `CHECK`'s value, never a call's argument), as a whole word
/// (`voting_status` is not mentioned by `kiosk_voting_status`, nor
/// `weighted-voting` by `not-weighted-voting`) and with its
/// case, in one of its [`spellings`].
fn unmentioned(entry: &MapEntry, cited: &[(String, String)]) -> Vec<String> {
    let subject = ["variant", "field", "row"]
        .iter()
        .map(|key| entry.text(key))
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| entry.text("enum"));
    // A row is named scope.field: the field is its last segment.
    let term = subject.rsplit('.').next().unwrap_or(&subject).to_string();
    if mentions(&term, cited.iter().map(|(_, text)| text.as_str())) {
        return Vec::new();
    }
    let places: Vec<&str> = cited.iter().map(|(place, _)| place.as_str()).collect();
    vec![format!(
        "{}: the quoted code ({}) never names {term} as a whole word with its case ({}) outside comments, messages and call arguments; quote the code that shows why",
        entry.place,
        places.join(", "),
        spellings(&term).join(", ")
    )]
}

/// Whether any text names `term`, in one of its spellings, as a whole word
/// and with its case.
pub(super) fn mentions<'a>(term: &str, texts: impl IntoIterator<Item = &'a str>) -> bool {
    let alternatives: Vec<String> = spellings(term)
        .iter()
        .map(|spelling| regex::escape(spelling))
        .collect();
    // A word's bytes are `\w` and `-`, so `voting_status` is not found in
    // `kiosk_voting_status`, nor `weighted-voting` in `not-weighted-voting`.
    let pattern = format!(r"(?:^|[^\w-])(?:{})(?:$|[^\w-])", alternatives.join("|"));
    let Ok(word) = regex::Regex::new(&pattern) else {
        return false;
    };
    texts.into_iter().any(|text| word.is_match(text))
}

fn is_boolean(levels: &[String]) -> bool {
    let mut sorted: Vec<&str> = levels.iter().map(String::as_str).collect();
    sorted.sort_unstable();
    sorted == BOOLEAN
}

/// Compares each row's levels with its enum and writes enum-variants.json.
///
/// `splits` gives each row's level splits, by row name.
pub fn compare(
    root: &Path,
    product: &str,
    schema: &Schema,
    mapping: &Mapping,
    rows: &[Row],
    splits: &BTreeMap<String, Vec<(String, Split)>>,
) -> Checked {
    let mut problems = Vec::new();
    // One entry per row that maps to an enum, and each enum's variants.
    let mut mapped_rows: Vec<Mapped> = Vec::new();
    let mut enums: IndexMap<String, Vec<String>> = IndexMap::new();
    let names: BTreeSet<String> = rows.iter().map(Row::name).collect();
    for entry in mapping.rows.iter().chain(&mapping.no_enum) {
        if !names.contains(&entry.text("row")) {
            problems.push(format!(
                "{}: {} is not a row of this product's field index",
                entry.place,
                entry.text("row")
            ));
        }
    }
    for entry in mapping
        .no_enum
        .iter()
        .chain(&mapping.unreachable)
        .chain(&mapping.unindexed)
    {
        let rationale = entry.text("rationale");
        let quoted = super::quoted_citations(&entry.place, &rationale, root);
        if quoted.errors.is_empty() {
            problems.extend(unmentioned(entry, &quoted.cited));
        }
        problems.extend(quoted.errors);
    }
    let branch = if product == crate::libraries::product::OVCS {
        "OVCS"
    } else {
        "10.1"
    };
    // Every row, not only those of two finite levels or more: a field whose
    // struct field (or mapping) is an enum must document its variants
    // whatever its cell says, or a new variant would go unseen.
    for row in rows {
        let name = row.name();
        let scope = row.scope.as_deref().unwrap_or_default();
        let finite = !row.discrete.is_empty();
        let levels: Vec<String> = if finite {
            row.discrete.clone()
        } else {
            super::index::branch_tokens(&row.values, branch)
        };
        let resolved = row_enum(schema, mapping, row, scope, &name, finite, &mut problems);
        let Some((enum_name, variants)) = resolved else {
            continue;
        };
        for level in &levels {
            if !variants.contains(level) {
                problems.push(format!(
                    "{name}: the documented level {level} is not a variant of {enum_name} ({})",
                    variants.join(", ")
                ));
            }
        }
        enums
            .entry(enum_name.clone())
            .or_insert_with(|| variants.clone());
        let mut row_splits: BTreeMap<String, Split> = BTreeMap::new();
        for (level, split) in splits.get(&name).into_iter().flatten() {
            row_splits.entry(level.clone()).or_default().merge(split);
        }
        mapped_rows.push(Mapped {
            enum_name: enum_name.clone(),
            documented: variants
                .iter()
                .filter(|variant| levels.contains(variant))
                .cloned()
                .collect(),
            variants: variants.clone(),
            row: name.clone(),
            splits: row_splits,
        });
        for variant in &variants {
            if levels.contains(variant) {
                if let Some(entry) = mapping.unreachable(&enum_name, variant) {
                    problems.push(format!(
                        "{}: {enum_name} {variant} is a documented level of {name}, so it is not unreachable",
                        entry.place
                    ));
                }
            } else if mapping.unreachable(&enum_name, variant).is_none() {
                problems.push(format!(
                    "{name}: {enum_name} has the variant {variant}, which the field index does not document; add it as a level or record it under unreachable in {MAP} with a rationale that quotes the line it cites (path `text`)"
                ));
            }
        }
    }
    for entry in &mapping.unreachable {
        let (enum_name, variant) = (entry.text("enum"), entry.text("variant"));
        match enums.get(&enum_name) {
            None => problems.push(format!(
                "{}: {enum_name} is not the enum of any row of this product",
                entry.place
            )),
            Some(known) if !known.contains(&variant) => problems.push(format!(
                "{}: {variant} is not a variant of {enum_name}",
                entry.place
            )),
            Some(_) => {}
        }
    }
    // The other direction: every enum field and every enum stored as text of
    // the committed schema is named by a row, or recorded under unindexed.
    let row_names: BTreeSet<String> = rows.iter().map(Row::name).collect();
    let fields = schema.enum_fields();
    for (field_name, enum_name) in &fields {
        let indexed = row_names.contains(field_name);
        match (indexed, mapping.unindexed(Some(field_name), enum_name)) {
            (false, None) => problems.push(format!(
                "{field_name}: the committed schema has this {enum_name} field, but no row of the field index names it; add a row, or record it under unindexed in {MAP} (field, enum) with a rationale that quotes the line it cites (path `text`)"
            )),
            (true, Some(entry)) => problems.push(format!(
                "{}: {field_name} is a row of the field index; remove the unindexed entry",
                entry.place
            )),
            _ => {}
        }
    }
    for type_name in schema.type_names() {
        let mapped = enums.contains_key(type_name);
        match (mapped, mapping.unindexed(None, type_name)) {
            (false, None) => problems.push(format!(
                "{type_name}: an enum the committed schema stores as text, but no row maps to it; map a row to it in {MAP} (rows), or record it under unindexed (enum) with a rationale that quotes the line it cites (path `text`)"
            )),
            (true, Some(entry)) => problems.push(format!(
                "{}: a row maps to {type_name}; remove the unindexed entry",
                entry.place
            )),
            _ => {}
        }
    }
    for entry in &mapping.unindexed {
        let (field_name, enum_name) = (entry.text("field"), entry.text("enum"));
        let known = if field_name.is_empty() {
            schema.type_names().contains(&enum_name)
        } else {
            fields.get(&field_name) == Some(&enum_name)
        };
        if !known {
            problems.push(format!(
                "{}: {} is not an enum {} of the committed schema",
                entry.place,
                if field_name.is_empty() {
                    &enum_name
                } else {
                    &field_name
                },
                if field_name.is_empty() {
                    "type".to_string()
                } else {
                    format!("field of {enum_name}")
                }
            ));
        }
    }
    let mut files = Vec::new();
    rust_files(&root.join(SOURCES), &mut files);
    files.sort();
    let mut sources: BTreeMap<String, Json> = BTreeMap::new();
    let document_enums: Vec<Json> = mapped_rows
        .iter()
        .map(|mapped| {
            let enum_name = &mapped.enum_name;
            let variants: Vec<Json> = mapped
                .variants
                .iter()
                .map(|variant| {
                    let documented = mapped.documented.contains(variant);
                    let mut split = mapped.splits.get(variant).cloned().unwrap_or_default();
                    if !documented && split.unreachable.is_none() {
                        split.unreachable = mapping
                            .unreachable(enum_name, variant)
                            .map(|entry| entry.text("rationale"));
                    }
                    let cases: Vec<Json> = split
                        .cases
                        .iter()
                        .map(|(suite, case)| json!({"source": suite, "name": case}))
                        .collect();
                    let state = split.state();
                    json!({
                        "variant": variant,
                        "documented": documented,
                        "state": state,
                        "credits": split.credit_list(),
                        "cases": cases,
                        "rationale": if state == super::split::STATE_UNREACHABLE { json!(split.unreachable) } else { Json::Null },
                    })
                })
                .collect();
            let source = sources
                .entry(enum_name.clone())
                .or_insert_with(|| source_of(root, enum_name, &files))
                .clone();
            json!({
                "enum": enum_name,
                "source": source,
                "rows": [mapped.row],
                "variants": variants,
            })
        })
        .collect();
    Checked {
        document: json!({"version": VERSION, "product": product, "enums": document_enums}),
        problems,
    }
}

/// The enum a row maps to and its variants, or `None` (a boolean, a row
/// recorded without an enum, a row of no finite levels whose field is no
/// enum, or an error already pushed). `finite` is whether the row documents
/// finite levels.
fn row_enum(
    schema: &Schema,
    mapping: &Mapping,
    row: &Row,
    scope: &str,
    name: &str,
    finite: bool,
    problems: &mut Vec<String>,
) -> Option<(String, Vec<String>)> {
    let walked = schema.row_shape(scope, &row.field);
    if let Some(entry) = mapping.row(name) {
        let enum_name = entry.text("enum");
        if let Some(Shape::Enum(Some(found), _)) = &walked {
            problems.push(format!(
                "{}: {name} already maps to {found} through its struct field; remove the entry",
                entry.place
            ));
        }
        return match schema.named(&enum_name) {
            Some(variants) => Some((enum_name, variants)),
            None => {
                problems.push(format!(
                    "{}: {enum_name} is not an enum of the committed schema",
                    entry.place
                ));
                None
            }
        };
    }
    let no_enum = mapping.no_enum(name);
    match (walked, no_enum) {
        (Some(Shape::Enum(found, variants)), None) => {
            Some((found.unwrap_or_else(|| name.to_string()), variants))
        }
        (Some(Shape::Enum(found, _)), Some(entry)) => {
            problems.push(format!(
                "{}: {name} maps to {} through its struct field; remove the no_enum entry",
                entry.place,
                found.unwrap_or_else(|| "an enum".into())
            ));
            None
        }
        (Some(Shape::Boolean), _) if !finite || is_boolean(&row.discrete) => None,
        (Some(Shape::Boolean), _) => {
            problems.push(format!(
                "{name}: the field is a boolean, so its levels are false and true, not {}",
                row.discrete.join(", ")
            ));
            None
        }
        (_, Some(_)) => None,
        (_, None) if !finite || is_boolean(&row.discrete) => None,
        (_, None) => {
            problems.push(format!(
                "{name}: documents finite levels but maps to no Rust enum; map it in {MAP} (rows) or record it under no_enum with a rationale that quotes the line it cites (path `text`)"
            ));
            None
        }
    }
}

/// Reads the committed schema and the mapping and compares them with the rows.
///
/// # Errors
/// When a file exists but cannot be read.
pub fn check(
    root: &Path,
    base: &Path,
    product: &str,
    rows: &[Row],
    splits: &BTreeMap<String, Vec<(String, Split)>>,
) -> Result<Checked> {
    let schema_file = schema_path(base, product);
    let map_file = base.join(MAP);
    let read = |path: &Path| -> Result<Option<std::result::Result<Json, String>>> {
        if !path.is_file() {
            return Ok(None);
        }
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Some(py::json_loads(&text).map_err(|error| error.message)))
    };
    let failed = |problems: Vec<String>| Checked {
        document: json!({"version": VERSION, "product": product, "enums": []}),
        problems,
    };
    let schema_place = relative(&schema_file);
    let schema = match read(&schema_file)? {
        None => {
            return Ok(failed(vec![format!(
                "{schema_place} does not exist; write it with sequent-core's battery_enum_schema example"
            )]))
        }
        Some(Err(error)) => return Ok(failed(vec![format!("{schema_place}: not JSON ({error})")])),
        Some(Ok(document)) => match Schema::from_json(&document) {
            Ok(schema) => schema,
            Err(errors) => {
                return Ok(failed(
                    errors
                        .into_iter()
                        .map(|error| format!("{schema_place}: {error}"))
                        .collect(),
                ))
            }
        },
    };
    let map_place = relative(&map_file);
    let (mapping, mut problems) = match read(&map_file)? {
        None => (Mapping::default(), Vec::new()),
        Some(Err(error)) => (
            Mapping::default(),
            vec![format!("{map_place}: not JSON ({error})")],
        ),
        Some(Ok(document)) => Mapping::from_json(&document, product, &map_place),
    };
    let mut checked = compare(root, product, &schema, &mapping, rows, splits);
    problems.append(&mut checked.problems);
    checked.problems = problems;
    Ok(checked)
}
