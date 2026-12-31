// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
//use serde::Deserialize;
use serde::de::{Deserialize, DeserializeOwned, IntoDeserializer};
use serde_json::{self, Value};
use serde_path_to_error;
use serde_path_to_error::Error;

pub fn deserialize_str<'de, T>(
    contents: &'de str,
) -> Result<T, Error<serde_json::Error>>
where
    T: Deserialize<'de>,
{
    let jd = &mut serde_json::Deserializer::from_str(contents);

    serde_path_to_error::deserialize(jd)
}

/// Like `deserialize_str`, but reads from `reader` as it parses, so the
/// caller doesn't hold the whole document in memory next to the value it
/// becomes. Like `deserialize_str`, it stops at the end of the first value
/// and doesn't check what follows. Pass a buffered reader: `serde_json`
/// reads one byte at a time.
pub fn deserialize_reader<R, T>(
    reader: R,
) -> Result<T, Error<serde_json::Error>>
where
    R: std::io::Read,
    T: DeserializeOwned,
{
    let jd = &mut serde_json::Deserializer::from_reader(reader);

    serde_path_to_error::deserialize(jd)
}

pub fn deserialize_value<T>(value: Value) -> Result<T, Error<serde_json::Error>>
where
    T: DeserializeOwned, // Use DeserializeOwned since we consume the Value
{
    // Create a Deserializer from serde_json::Value
    let jd = value.into_deserializer();

    // Attempt to deserialize into type T, converting any errors using
    // serde_path_to_error
    serde_path_to_error::deserialize(jd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(serde::Deserialize, Debug, PartialEq)]
    struct Sample {
        id: String,
        values: Vec<u64>,
        nested: HashMap<String, Option<bool>>,
    }

    fn both(
        contents: &str,
    ) -> (Result<Sample, String>, Result<Sample, String>) {
        (
            deserialize_str::<Sample>(contents).map_err(|err| format!("{err}")),
            deserialize_reader::<_, Sample>(std::io::BufReader::new(
                contents.as_bytes(),
            ))
            .map_err(|err| format!("{err}")),
        )
    }

    /// Same values, and the same errors at the same paths, as parsing the
    /// whole string. Only the reported column can differ: for a value of
    /// the wrong type the reader reports the one after it.
    #[test]
    fn reading_parses_like_the_string() {
        for contents in [
            r#"{"id":"a","values":[1,2,3],"nested":{"x":true,"y":null}}"#,
            "{\"id\": \"\\u00e9 é 中\",\n \"values\": [],\n \"nested\": {}}\n",
            // trailing content is not checked, by either
            r#"{"id":"a","values":[],"nested":{}} trailing"#,
            r#"{"id":"a","values":[1,"two"],"nested":{}}"#,
            r#"{"id":"a","values":[1],"nested":{"x":3}}"#,
            r#"{"id":"a","values":[1]"#,
            "",
        ] {
            let without_position = |result: Result<Sample, String>| {
                result.map_err(|error| {
                    error.split(" at line ").next().unwrap().to_string()
                })
            };
            let (from_str, from_reader) = both(contents);
            assert_eq!(
                without_position(from_reader),
                without_position(from_str),
                "{contents}"
            );
        }
        assert!(both(r#"{"id":"a","values":[],"nested":{}} trailing"#)
            .1
            .is_ok());
        let error = both(r#"{"id":"a","values":[1,"two"],"nested":{}}"#)
            .1
            .unwrap_err();
        assert!(error.contains("values[1]"), "{error}");
    }
}
