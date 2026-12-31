// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::pipes::error::{Error, Result};
use sequent_core::serialization::deserialize_with_path::deserialize_reader;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;

use crate::pipes::pipe_inputs::InputElectionConfig;
use sequent_core::plaintext::DecodedVoteChoice;

pub trait HasId {
    fn id(&self) -> &str;
}

/// Parses a JSON file as it reads it, without holding its contents: an
/// election config can be gigabytes. A parse error names the JSON path,
/// line and column where parsing failed, not the contents.
pub fn parse_file<T: for<'a> Deserialize<'a>>(file: File) -> Result<T> {
    deserialize_reader(BufReader::new(file)).map_err(|err| {
        if err.inner().is_io() {
            Error::IO(err.into_inner().into())
        } else {
            Error::UnexpectedError(format!("Parse error: {err}"))
        }
    })
}

// unmarked choices
// contest_id -> (candidate_id -> dcv)
pub(crate) fn get_contest_dvc_map(
    election_input: &InputElectionConfig,
) -> HashMap<String, HashMap<String, DecodedVoteChoice>> {
    let mut ret = HashMap::new();

    for contest in &election_input.contest_list {
        let mut map = HashMap::new();
        for candidate in &contest.contest.candidates {
            let choice = DecodedVoteChoice {
                id: candidate.id.clone(),
                selected: -1,
                write_in_text: None,
            };
            map.insert(candidate.id.clone(), choice);
        }

        ret.insert(contest.id.to_string(), map);
    }

    ret
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, Write};

    #[derive(Deserialize, Debug, PartialEq)]
    struct Sample {
        id: String,
        values: Vec<String>,
    }

    fn file_with(contents: &str) -> File {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(contents.as_bytes()).unwrap();
        file.rewind().unwrap();
        file
    }

    #[test]
    fn parse_file_reads_the_value() {
        let sample: Sample = parse_file(file_with(r#"{"id": "a", "values": ["x", "y"]}"#)).unwrap();
        assert_eq!(
            sample,
            Sample {
                id: "a".to_string(),
                values: vec!["x".to_string(), "y".to_string()],
            }
        );
    }

    /// A config file can be gigabytes: the error names where parsing failed,
    /// not the whole file.
    #[test]
    fn parse_file_errors_do_not_carry_the_contents() {
        let values = vec![format!("\"{}\"", "file-contents-marker"); 10_000].join(",");
        let contents = format!("{{\"id\": \"a\", \"values\": [{values}, 7]}}");
        let error = parse_file::<Sample>(file_with(&contents))
            .unwrap_err()
            .to_string();
        assert!(!error.contains("file-contents-marker"), "{error}");
        assert!(error.len() < 1_000, "{} bytes", error.len());
        assert!(error.contains("values[10000]"), "{error}");
        assert!(error.contains("line 1"), "{error}");
    }
}
