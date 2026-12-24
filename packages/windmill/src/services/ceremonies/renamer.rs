// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

pub const FOLDER_MAX_CHARS: usize = 200;

const UUID_LEN: usize = 36;

/// Renames tally folder names with a map from ids (UUIDs) to display names.
///
/// Folder names carry the id of their election, contest or area, so each
/// UUID-shaped run in a name is looked up in a hash map instead of trying
/// every entry of the map on every folder. Keys that are not UUIDs are rare
/// and still applied one by one.
pub struct FolderRenamer<'a> {
    by_uuid: HashMap<&'a str, &'a str>,
    other: Vec<(&'a str, &'a str)>,
}

impl<'a> FolderRenamer<'a> {
    pub fn new(replacements: &'a HashMap<String, String>) -> Self {
        let mut by_uuid = HashMap::new();
        let mut other = vec![];
        for (from, to) in replacements {
            if is_uuid_shaped(from.as_bytes()) {
                by_uuid.insert(from.as_str(), to.as_str());
            } else {
                other.push((from.as_str(), to.as_str()));
            }
        }
        FolderRenamer { by_uuid, other }
    }

    /// The new name of a folder, sanitized. It replaces every occurrence of a
    /// key, as `str::replace` does for each key of the map.
    pub fn rename(&self, dir_name: &str) -> String {
        let mut new_dir_name = self.replace_uuids(dir_name);
        for (from, to) in &self.other {
            new_dir_name = new_dir_name.replace(from, to);
        }
        sanitize_filename(&new_dir_name)
    }

    fn replace_uuids(&self, name: &str) -> String {
        if self.by_uuid.is_empty() || name.len() < UUID_LEN {
            return name.to_string();
        }
        let bytes = name.as_bytes();
        let mut renamed = String::with_capacity(name.len());
        let mut copied = 0;
        let mut index = 0;
        while index + UUID_LEN <= bytes.len() {
            let window = &bytes[index..index + UUID_LEN];
            if is_uuid_shaped(window) {
                // An ASCII window starts and ends on char boundaries.
                if let Some(to) = self.by_uuid.get(&name[index..index + UUID_LEN]) {
                    renamed.push_str(&name[copied..index]);
                    renamed.push_str(to);
                    index += UUID_LEN;
                    copied = index;
                    continue;
                }
            }
            index += 1;
        }
        renamed.push_str(&name[copied..]);
        renamed
    }

    /// Renames every folder component of a path relative to the tally root.
    /// The last component is renamed too when `is_dir`; a file keeps its name.
    pub fn rename_relative_path(&self, relative: &Path, is_dir: bool) -> PathBuf {
        let components: Vec<_> = relative.components().collect();
        let last = components.len().saturating_sub(1);
        components
            .iter()
            .enumerate()
            .map(|(position, component)| match component {
                Component::Normal(name) if is_dir || position < last => {
                    let name = name.to_string_lossy();
                    std::ffi::OsString::from(self.rename(&name))
                }
                other => other.as_os_str().to_os_string(),
            })
            .collect()
    }
}

/// 8-4-4-4-12 hexadecimal digits separated by dashes.
fn is_uuid_shaped(bytes: &[u8]) -> bool {
    bytes.len() == UUID_LEN
        && bytes
            .iter()
            .enumerate()
            .all(|(position, byte)| match position {
                8 | 13 | 18 | 23 => *byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            })
}

pub fn take_last_n_chars(s: &str, n: usize) -> String {
    s.chars()
        .rev()
        .take(n)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

pub fn take_first_n_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

// Function to sanitize filenames
fn sanitize_filename(filename: &str) -> String {
    let sanitized: String = filename
        .trim_end_matches(&[' ', '.'][..])
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();

    take_last_n_chars(&sanitized, FOLDER_MAX_CHARS)
}

/// Alias takes priority over name when deciding the election display name used
/// as the folder component in the tally output tree (and in report templates).
/// An empty alias is treated as absent.
pub fn resolve_display_name(name: &str, alias: &str) -> String {
    if alias.is_empty() {
        name.to_string()
    } else {
        alias.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- take_first_n_chars ---

    #[test]
    fn test_take_first_n_chars_shorter_than_n() {
        assert_eq!(take_first_n_chars("abc", 10), "abc");
    }

    #[test]
    fn test_take_first_n_chars_exactly_n() {
        assert_eq!(take_first_n_chars("abcde", 5), "abcde");
    }

    #[test]
    fn test_take_first_n_chars_longer_than_n() {
        assert_eq!(take_first_n_chars("abcdef", 3), "abc");
    }

    #[test]
    fn test_take_first_n_chars_unicode_counts_by_char() {
        // "Élection" is 8 chars; take 3 should give "Éle"
        assert_eq!(take_first_n_chars("Élection", 3), "Éle");
    }

    #[test]
    fn test_take_first_n_chars_empty() {
        assert_eq!(take_first_n_chars("", 5), "");
    }

    #[test]
    fn test_take_first_n_chars_zero() {
        assert_eq!(take_first_n_chars("abc", 0), "");
    }

    // --- take_last_n_chars ---

    #[test]
    fn test_take_last_n_chars_shorter_than_n() {
        assert_eq!(take_last_n_chars("abc", 10), "abc");
    }

    #[test]
    fn test_take_last_n_chars_exactly_n() {
        assert_eq!(take_last_n_chars("abcde", 5), "abcde");
    }

    #[test]
    fn test_take_last_n_chars_longer_than_n() {
        assert_eq!(take_last_n_chars("abcdef", 3), "def");
    }

    #[test]
    fn test_take_last_n_chars_empty() {
        assert_eq!(take_last_n_chars("", 5), "");
    }

    // --- sanitize_filename ---

    #[test]
    fn test_sanitize_filename_alphanumeric_and_underscore_kept() {
        assert_eq!(sanitize_filename("Election_2024"), "Election_2024");
    }

    #[test]
    fn test_sanitize_filename_spaces_become_underscores() {
        assert_eq!(sanitize_filename("My Election"), "My_Election");
    }

    #[test]
    fn test_sanitize_filename_punctuation_becomes_underscores() {
        // '!', ' ', '(' and ')' are all non-alphanumeric/non-underscore
        assert_eq!(sanitize_filename("Vote! (2024)"), "Vote___2024_");
    }

    #[test]
    fn test_sanitize_filename_unicode_letters_kept() {
        // Unicode letters satisfy is_alphanumeric() and pass through unchanged
        assert_eq!(sanitize_filename("Élection générale"), "Élection_générale");
    }

    #[test]
    fn test_sanitize_filename_truncates_to_folder_max_chars() {
        let long = "a".repeat(FOLDER_MAX_CHARS + 50);
        let result = sanitize_filename(&long);
        // truncation keeps the last FOLDER_MAX_CHARS chars
        assert_eq!(result.chars().count(), FOLDER_MAX_CHARS);
        assert_eq!(result, "a".repeat(FOLDER_MAX_CHARS));
    }

    #[test]
    fn test_sanitize_filename_empty() {
        assert_eq!(sanitize_filename(""), "");
    }

    #[test]
    fn test_sanitize_filename_trims_trailing_spaces() {
        assert_eq!(sanitize_filename("Election   "), "Election");
    }

    #[test]
    fn test_sanitize_filename_trims_trailing_dots() {
        assert_eq!(sanitize_filename("Election..."), "Election");
    }

    #[test]
    fn test_sanitize_filename_trims_mixed_trailing_spaces_and_dots() {
        assert_eq!(sanitize_filename("Election. . ."), "Election");
    }

    #[test]
    fn test_sanitize_filename_does_not_trim_leading_spaces_or_dots() {
        assert_eq!(sanitize_filename("  Election"), "__Election");
        assert_eq!(sanitize_filename(".-Election"), ".-Election");
    }

    #[test]
    fn test_sanitize_filename_only_spaces_and_dots() {
        assert_eq!(sanitize_filename("  ...  "), "");
    }

    /// The renaming loop before `FolderRenamer`: every key of the map tried
    /// on every folder name.
    fn rename_reference(replacements: &HashMap<String, String>, dir_name: &str) -> String {
        let mut new_dir_name = dir_name.to_string();
        for (from, to) in replacements {
            new_dir_name = new_dir_name.replace(from, to);
        }
        sanitize_filename(&new_dir_name)
    }

    fn uuid(kind: u32, index: u32) -> String {
        format!("{kind:08x}-0000-4000-8000-{index:012x}")
    }

    fn sample_map() -> HashMap<String, String> {
        HashMap::from([
            (uuid(1, 1), format!("General Election__{}", uuid(1, 1))),
            (uuid(2, 1), format!("Mayor (Round 1)__{}", uuid(2, 1))),
            (
                uuid(3, 1),
                format!("{:.30}__{}", "North District / Ward 7", uuid(3, 1)),
            ),
            (uuid(3, 2), format!("Área Sur__{}", uuid(3, 2))),
            ("plain-key".to_string(), "Plain Value".to_string()),
        ])
    }

    #[test]
    fn folder_renamer_matches_the_reference_loop() {
        let map = sample_map();
        let renamer = FolderRenamer::new(&map);
        let names = [
            format!("election__{}", uuid(1, 1)),
            format!("contest__{}", uuid(2, 1)),
            format!("area__{}", uuid(3, 1)),
            format!("area__{}", uuid(3, 2)),
            format!("area__{}", uuid(3, 3)),
            format!("tally_sheet__{}", uuid(9, 9)),
            format!("{}{}", uuid(3, 1), uuid(3, 2)),
            format!("x{}y{}z", uuid(2, 1), uuid(2, 1)),
            format!("area__{}", uuid(3, 1).to_uppercase()),
            "velvet-generate-reports".to_string(),
            "all_areas".to_string(),
            "with plain-key inside".to_string(),
            "trailing dots...".to_string(),
            "Ünïcödé name".to_string(),
            "a".repeat(250),
            String::new(),
        ];
        for name in names {
            assert_eq!(
                renamer.rename(&name),
                rename_reference(&map, &name),
                "{name}"
            );
        }
    }

    #[test]
    fn rename_relative_path_keeps_file_names() {
        let map = sample_map();
        let renamer = FolderRenamer::new(&map);
        let relative = PathBuf::from(format!(
            "output/velvet-generate-reports/election__{}/contest__{}/report.json",
            uuid(1, 1),
            uuid(2, 1)
        ));
        assert_eq!(
            renamer.rename_relative_path(&relative, false),
            PathBuf::from(format!(
                "output/velvet-generate-reports/election__General_Election__{}/contest__Mayor__Round_1___{}/report.json",
                uuid(1, 1),
                uuid(2, 1)
            ))
        );
        let file_named_like_an_id = PathBuf::from(uuid(1, 1));
        assert_eq!(
            renamer.rename_relative_path(&file_named_like_an_id, false),
            file_named_like_an_id
        );
        assert_eq!(
            renamer.rename_relative_path(&file_named_like_an_id, true),
            PathBuf::from(format!("General_Election__{}", uuid(1, 1)))
        );
    }

    /// 100,000 folders against an 80,000-entry map: the reference loop does
    /// 8,000,000,000 replaces (hours); the lookup takes well under a second.
    #[test]
    fn folder_renamer_scales_with_folders_not_with_the_map() {
        let map: HashMap<String, String> = (0..80_000)
            .map(|index| (uuid(3, index), format!("Area {index}__{}", uuid(3, index))))
            .collect();
        let renamer = FolderRenamer::new(&map);
        let names: Vec<String> = (0..100_000)
            .map(|index| format!("area__{}", uuid(3, index)))
            .collect();

        let started = std::time::Instant::now();
        let renamed: Vec<String> = names.iter().map(|name| renamer.rename(name)).collect();
        let elapsed = started.elapsed();
        println!("renamed {} folders in {elapsed:?}", renamed.len());

        assert_eq!(renamed[7], format!("area__Area_7__{}", uuid(3, 7)));
        assert_eq!(renamed[90_000], names[90_000]);
        assert!(elapsed < std::time::Duration::from_secs(20), "{elapsed:?}");

        let sample = 20;
        let started = std::time::Instant::now();
        for name in names.iter().take(sample) {
            assert_eq!(rename_reference(&map, name), renamer.rename(name));
        }
        println!(
            "reference loop: {sample} folders in {:?}, about {:?} for all",
            started.elapsed(),
            started.elapsed() * (names.len() / sample) as u32
        );
    }

    #[test]
    fn test_resolve_display_name_prefers_alias() {
        assert_eq!(
            resolve_display_name("General Election 2024", "GE 2024"),
            "GE 2024"
        );
    }

    #[test]
    fn test_resolve_display_name_falls_back_to_name_when_alias_empty() {
        assert_eq!(
            resolve_display_name("General Election 2024", ""),
            "General Election 2024"
        );
    }
}
