// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The texts of all modules, by the keys that realms use to replace them. One file for each language, with a `key=text` in
//! each line, where `\n` starts a new line. English has all keys.

macro_rules! files {
    ($folder:literal: $($tag:literal)*) => {
        &[$(($tag, include_str!(concat!("../texts/", $folder, $tag, ".txt")))),*]
    };
}

/// A language, and the file with its texts.
pub type File = (&'static str, &'static str);

/// What all pages and messages say.
pub const SHARED: &[File] = files!("": "ca" "en" "es" "eu" "fr" "gl" "nl" "tl");

/// What the pages of the voting portal say in place of it.
pub const VOTING: &[File] = files!("voting/": "ca" "en" "es" "eu" "fr" "gl" "nl" "tl");

#[cfg(test)]
mod tests {
    use super::*;
    use ironkeep::ik_core::text::Texts;
    use std::{
        collections::{BTreeMap, BTreeSet},
        fs,
        path::Path,
    };

    /// Texts by key, and what is wrong with the file.
    fn read((language, file): File) -> (BTreeMap<&'static str, &'static str>, Vec<String>) {
        let (mut texts, mut problems) = (BTreeMap::new(), Vec::new());
        for line in file.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
            let Some((key, text)) = line.split_once('=') else {
                problems.push(format!("{language}: no text in {line}"));
                continue;
            };
            if key.trim() != key || key.is_empty() || texts.insert(key, text).is_some() {
                problems.push(format!("{language}: {key} is there twice, or has spaces around it"));
            }
            // In English, `@` names another text. Elsewhere nothing of it would be seen.
            if (text.starts_with('@') && language != "en") || text.contains(['\t', '\r']) {
                problems.push(format!("{language}: {key} has something in it that does not belong there"));
            }
        }
        (texts, problems)
    }

    /// The numbers of the gaps. Those in the address of a link count too.
    fn gaps(text: &str) -> BTreeSet<u32> {
        let after = text.match_indices('{').filter_map(|(at, _)| text.get(at + 1..));
        after.filter_map(|text| text.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect()
    }

    #[test]
    fn files_are_well_formed() {
        let problems: Vec<_> = SHARED.iter().chain(VOTING).flat_map(|file| read(*file).1).collect();
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// Other languages may leave a gap out, but nothing fills one that English does not have.
    #[test]
    fn languages_have_the_gaps_of_english() {
        let mut problems = Vec::new();
        for files in [SHARED, VOTING] {
            let english = files.iter().find(|(language, _)| *language == "en").map(|file| read(*file).0).unwrap();
            for file in files {
                for (key, text) in read(*file).0 {
                    // What another text says is checked there.
                    let ours = english.get(key).filter(|text| !text.starts_with('@'));
                    let Some(ours) = ours.map(|text| gaps(text)) else { continue };
                    if !gaps(text).is_subset(&ours) {
                        problems.push(format!("{}: {key} has other gaps than {ours:?}: {text}", file.0));
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// Left out: for this, Ironkeep says in all languages the same as for a wrong password.
    /// And a key that was written wrong, which has the right name here.
    const LEFT_OUT: [&str; 3] = [
        "eu: accountTemporarilyDisabledMessage",
        "gl: accountTemporarilyDisabledMessage",
        "tl: nvalidPasswordNotUsernameMessage",
    ];

    /// As long as the modules for Keycloak are there: each of their keys is here.
    #[test]
    fn no_key_is_lost() {
        let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../keycloak-extensions");
        let mut folders = vec![old];
        let mut missing = BTreeSet::new();
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let (path, name) = (entry.path(), entry.file_name());
                let name = name.to_string_lossy();
                if path.is_dir() {
                    // An example that nothing uses, and results of builds.
                    if !matches!(&*name, "keycloak-man-example" | "target" | "node_modules") {
                        folders.push(path);
                    }
                } else if let Some(tag) =
                    name.strip_prefix("messages_").and_then(|name| name.strip_suffix(".properties"))
                {
                    let files = SHARED.iter().chain(VOTING).filter(|(language, _)| *language == tag);
                    let ours: BTreeSet<_> = files.flat_map(|file| read(*file).0.into_keys()).collect();
                    let old = fs::read_to_string(&path).unwrap();
                    let keys = old.lines().map(str::trim_start).filter(|line| !line.starts_with(['#', '!']));
                    let keys = keys.filter_map(|line| Some(line.split_once('=')?.0.trim()));
                    missing.extend(keys.filter(|key| !ours.contains(key)).map(|key| format!("{tag}: {key}")));
                }
            }
        }
        missing.retain(|key| !LEFT_OUT.contains(&key.as_str()));
        assert!(missing.is_empty(), "{missing:#?}");
    }

    /// What is between the brackets after `&[`, as the number of arguments.
    fn arguments(list: &str) -> usize {
        let (mut depth, mut is_quoted, mut before) = (0, false, ' ');
        let (mut count, mut has_some) = (0, false);
        for c in list.chars() {
            match c {
                '"' if before != '\\' => is_quoted = !is_quoted,
                _ if is_quoted => {}
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => break,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    count += 1;
                    has_some = false;
                }
                _ => {}
            }
            before = c;
            has_some |= !c.is_whitespace() && (c != ',' || depth > 0);
        }
        count + usize::from(has_some)
    }

    /// All keys that our crates ask for by their name, with the number of arguments that they give.
    fn asked() -> Vec<(String, String, usize)> {
        let mut folders = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("..")];
        let mut all = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|kind| kind == "rs") {
                    let code = fs::read_to_string(&path).unwrap();
                    for call in [".get(", ".optional(", ".rich("] {
                        for (_, call) in code
                            .split(call)
                            .skip(1)
                            .filter_map(|rest| rest.trim_start().split_once('"'))
                            .filter(|(before, _)| before.is_empty())
                        {
                            let Some((key, rest)) = call.split_once('"') else { continue };
                            let Some(list) =
                                rest.strip_prefix(',').and_then(|rest| rest.trim_start().strip_prefix("&["))
                            else {
                                continue;
                            };
                            all.push((path.display().to_string(), key.to_owned(), arguments(list)));
                        }
                    }
                }
            }
        }
        all
    }

    #[test]
    fn every_text_that_we_ask_for_is_there() {
        ironkeep::install(vec![crate::EXTENSION]);
        let texts = Texts::ours("en");
        let patterns = texts.patterns(|_| true);
        let mut problems = BTreeSet::new();
        let asked = asked();
        assert!(!asked.is_empty());
        for (file, key, arguments) in asked {
            if texts.optional(&key, &[]).is_none() {
                problems.insert(format!("{file}: there is no {key}"));
            }
            let wanted = patterns.get(&*key).and_then(|text| gaps(text).last().copied());
            if wanted.is_some_and(|last| last as usize >= arguments) {
                problems.insert(format!("{file}: {key} needs more than {arguments} arguments"));
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }
}
