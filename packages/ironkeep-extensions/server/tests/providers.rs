// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The tables of `README.md` say where each provider of the modules for Keycloak went. These tests compare them with the Java
//! factories in `../keycloak-extensions` and with what the program registers, so that neither side can forget the other.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use ironkeep::Extension;
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

fn workspace() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

/// What a provider is, without the `Factory` and the like that Java puts behind it, and the id that realms and options use.
type Provider = (String, String);

/// Where a row of the tables says that a provider is.
#[derive(Debug)]
enum Place {
    /// `tests` is `None` where the row admits that there are none.
    Here {
        code: Vec<String>,
        tests: Option<Vec<String>>,
    },
    LeftOut {
        why: String,
    },
}

/// The reason of rows that nobody has completed yet. They may lag behind the code. All others have to be true.
const UNFINISHED: &str = "Not finished yet.";

/// What a row has in place of the files with the tests, as long as nobody has written any.
const UNTESTED: &str = "None yet.";

/// The rows whose first cell is a module and whose third is a provider id in backquotes.
fn tables() -> BTreeMap<Provider, Place> {
    let readme = fs::read_to_string(workspace().join("README.md")).unwrap();
    let mut rows = BTreeMap::new();
    let quoted = |cell: &str| -> Vec<String> {
        cell.split('`').skip(1).step_by(2).map(str::to_owned).filter(|name| name.contains('/')).collect()
    };
    for line in readme.lines().filter(|line| line.starts_with("| `")) {
        let cells: Vec<&str> = line.trim().trim_matches('|').split('|').map(str::trim).collect();
        let id = |cell: &str| cell.trim_matches('`').to_owned();
        let (provider, place) = match cells[..] {
            [_, what, name, _, code, tests] => {
                let tests = (tests != UNTESTED).then(|| quoted(tests));
                ((what.to_owned(), id(name)), Place::Here { code: quoted(code), tests })
            }
            [_, what, name, _, why] => ((what.to_owned(), id(name)), Place::LeftOut { why: why.to_owned() }),
            _ => continue,
        };
        assert!(rows.insert(provider.clone(), place).is_none(), "{provider:?} is in the tables twice");
    }
    assert!(!rows.is_empty(), "the tables of README.md are gone");
    rows
}

/// All Java classes of the modules by their simple names, or nothing if this checkout has none.
fn classes() -> BTreeMap<String, String> {
    fn visit(folder: &Path, found: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(&path, found);
            } else if path.extension().is_some_and(|end| end == "java") {
                let name = path.file_stem().unwrap().to_string_lossy().into_owned();
                found.insert(name, fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut found = BTreeMap::new();
    for module in fs::read_dir(workspace().join("../keycloak-extensions")).into_iter().flatten().flatten() {
        visit(&module.path().join("src/main/java"), &mut found);
    }
    found
}

/// The value of an expression that is a text or a constant, in this class or in another.
fn constant(classes: &BTreeMap<String, String>, class: &str, expression: &str) -> Option<String> {
    let expression = expression.trim();
    if let Some(text) = expression.strip_prefix('"') {
        return text.strip_suffix('"').map(str::to_owned);
    }
    let (class, name) = expression.split_once('.').unwrap_or((class, expression));
    let source = classes.get(class)?;
    let value = Regex::new(&format!(r"String\s+{name}\s*=\s*([^;]+);")).unwrap();
    match value.captures(source) {
        Some(found) => constant(classes, class, &found[1]),
        // It may come from the class that this one extends.
        None => {
            let parent = Regex::new(r"class\s+\w+\s+extends\s+(\w+)").unwrap().captures(source)?[1].to_owned();
            constant(classes, &parent, name)
        }
    }
}

/// Every provider that the Java modules register, with the class that does.
fn java_providers() -> BTreeMap<Provider, String> {
    let classes = classes();
    let service = Regex::new(r"@AutoService\((\w+)\.class\)").unwrap();
    let id = Regex::new(r"String\s+get(?:Id|Name)\(\)\s*\{(?s:[^}]*?)return\s+([^;]+);").unwrap();
    let typed = Regex::new(r"super\(\s*(?:/\*.*?\*/\s*)?(\w+\.TOKEN_TYPE)").unwrap();
    let mut found = BTreeMap::new();
    for (class, source) in &classes {
        let Some(service) = service.captures(source) else { continue };
        let expression = id.captures(source).or_else(|| typed.captures(source));
        let expression = expression.unwrap_or_else(|| panic!("{class} does not say its id"))[1].to_owned();
        let name = constant(&classes, class, &expression).unwrap_or_else(|| panic!("{class}: what is {expression}?"));
        found.insert((what(&service[1]), name), class.clone());
    }
    let services = Path::new("src/main/resources/META-INF/services");
    for module in fs::read_dir(workspace().join("../keycloak-extensions")).into_iter().flatten().flatten() {
        for entry in fs::read_dir(module.path().join(services)).into_iter().flatten().flatten() {
            let interface = entry.file_name().to_string_lossy().into_owned();
            if interface.ends_with(".license") {
                continue;
            }
            for class in fs::read_to_string(entry.path()).unwrap().lines().filter(|line| !line.trim().is_empty()) {
                let class = class.trim().rsplit('.').next().unwrap();
                let expression = id.captures(&classes[class]).unwrap()[1].to_owned();
                let name = constant(&classes, class, &expression).unwrap();
                found.insert((what(interface.rsplit('.').next().unwrap()), name), class.to_owned());
            }
        }
    }
    found
}

/// `Authenticator` for an `AuthenticatorFactory`, `EmailSender` for an `EmailSenderProviderFactory`.
fn what(interface: &str) -> String {
    let short = interface.trim_end_matches("Factory");
    if short.is_empty() { interface.to_owned() } else { short.trim_end_matches("Provider").to_owned() }
}

/// Whether the program registers it; nothing for what no list knows, such as addresses.
fn is_registered(extensions: &[Extension], (what, id): &Provider) -> Option<bool> {
    let has_kind = |group: &str| {
        let mut rows = extensions.iter().flat_map(|extension| extension.core.kinds.lines());
        rows.any(|row| {
            let mut cells = row.split('\t');
            cells.next() == Some(group) && cells.next() == Some(id)
        })
    };
    let logins = || extensions.iter().map(|extension| extension.login);
    let cores = || extensions.iter().map(|extension| extension.core);
    Some(match what.as_str() {
        "Authenticator" => {
            has_kind("Authenticator")
                && (logins().any(|login| login.steps.iter().any(|step| step.id() == id))
                    || logins().any(|login| login.conditions.iter().any(|condition| condition.id() == id)))
        }
        "RequiredAction" => {
            // Only the settings of an action have rows among the kinds. The action itself has none.
            logins().any(|login| login.actions.iter().any(|action| action.alias() == id))
        }
        "FormAction" => has_kind("FormAction") && logins().any(|login| login.parts.iter().any(|part| part.id() == id)),
        "ActionTokenHandler" => logins().any(|login| login.links.iter().any(|link| link.id() == id)),
        "ProtocolMapper" => {
            has_kind("ProtocolMapper openid-connect")
                && cores().any(|core| core.mappers.iter().any(|mapper| mapper.id() == id))
        }
        "EventListener" => cores().any(|core| core.listeners.iter().any(|listener| listener.id() == id)),
        "EmailSender" => cores().any(|core| core.carriers.iter().any(|carrier| carrier.id() == id)),
        "EventStore" | "UserSession" => cores().any(|core| core.discretion.is_some()),
        _ => return None,
    })
}

#[test]
fn every_java_provider_has_a_row() {
    let java = java_providers();
    if java.is_empty() {
        eprintln!("skipped: this checkout has no packages/keycloak-extensions to compare with");
        return;
    }
    let rows = tables();
    let missing: Vec<_> = java.iter().filter(|(provider, _)| !rows.contains_key(*provider)).collect();
    assert!(missing.is_empty(), "README.md does not say where these went: {missing:#?}");
    let gone: Vec<_> = rows.keys().filter(|provider| !java.contains_key(*provider)).collect();
    assert!(gone.is_empty(), "README.md names providers that no Java module has: {gone:#?}");
}

#[test]
fn the_tables_are_true() {
    let extensions = sequent_ironkeep::extensions();
    let mut wrong = BTreeSet::new();
    for (provider, place) in tables() {
        let (what, id) = &provider;
        let registered = is_registered(&extensions, &provider);
        match place {
            Place::Here { code, tests } => {
                if registered == Some(false) {
                    wrong.insert(format!("{what} {id}: the program does not register it"));
                }
                if code.is_empty() || tests.as_ref().is_some_and(Vec::is_empty) {
                    wrong.insert(format!("{what} {id}: the row names no file with the code or none with its tests"));
                }
                for file in code.iter().chain(tests.iter().flatten()) {
                    if !workspace().join(file).exists() {
                        wrong.insert(format!("{what} {id}: there is no {file}"));
                    }
                }
                let says_id = |file: &String| {
                    let text = fs::read_to_string(workspace().join(file)).unwrap_or_default();
                    text.contains(id.as_str())
                };
                if registered.is_none() && !code.iter().any(says_id) {
                    wrong.insert(format!("{what} {id}: its code does not contain this id"));
                }
            }
            Place::LeftOut { why } if why == UNFINISHED => {
                if registered == Some(true) {
                    eprintln!(
                        "{what} {id}: it is registered by now, so its row belongs into the table of what is here"
                    );
                }
            }
            Place::LeftOut { why } => {
                if registered == Some(true) {
                    wrong.insert(format!("{what} {id}: it is registered, but the row says it was left out"));
                }
                if why.is_empty() {
                    wrong.insert(format!("{what} {id}: the row does not say why it was left out"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{:#?}", wrong);
}

#[test]
fn whatever_is_registered_has_a_row() {
    let rows = tables();
    let mut unknown = BTreeSet::<PathBuf>::new();
    for extension in sequent_ironkeep::extensions() {
        for row in extension.core.kinds.lines() {
            let cells: Vec<&str> = row.split('\t').collect();
            let [group, id, ..] = cells[..] else { continue };
            let what = group.split(' ').next().unwrap();
            if ["Authenticator", "RequiredAction", "FormAction", "ProtocolMapper"].contains(&what)
                && !rows.contains_key(&(what.to_owned(), id.to_owned()))
            {
                unknown.insert(Path::new(what).join(id));
            }
        }
    }
    assert!(unknown.is_empty(), "README.md does not mention these: {unknown:#?}");
}
