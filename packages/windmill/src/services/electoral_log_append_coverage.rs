// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Every production write to an electoral log that does not go through the
//! outbox, with the reason it does not.
//!
//! An entry goes through [`super::electoral_log_outbox`]: it is stored with
//! the change it records and written to its board by the dispatcher. The test
//! below lists every call, in windmill's and harvest's production sources,
//! that writes to a board directly, or that queues an event without storing
//! it first. It fails on a call that has no reason here, and on a reason that
//! no longer matches a call.

#[cfg(test)]
mod tests {
    use regex::Regex;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    /// (file, enclosing function) -> why it is not an outbox entry.
    fn direct_writes() -> BTreeMap<(&'static str, &'static str), &'static str> {
        const LOG: &str = "windmill/src/services/electoral_log.rs";
        const DISPATCHER: &str = "windmill/src/tasks/electoral_log.rs";
        BTreeMap::from([
            (
                (LOG, "prepare_voter_secret_attribute_audit"),
                "a secret is shown or written only once its entry is in the log",
            ),
            (
                (LOG, "post_certificate_auth_event"),
                "a certificate authority import or delete: written after its commit",
            ),
            (
                (LOG, "write"),
                "writes the entries that the two functions above build",
            ),
            (
                (LOG, "import_from_csv"),
                "restores the entries of an exported log, already signed",
            ),
            (
                (DISPATCHER, "persist"),
                "the dispatcher, writing the events of the outbox",
            ),
            (
                (DISPATCHER, "persist_board_deliveries"),
                "the dispatcher's write, with its default transaction size",
            ),
            (
                (DISPATCHER, "persist_board_deliveries_within"),
                "the dispatcher's write",
            ),
        ])
    }

    fn packages() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf()
    }

    fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.to_string_lossy().into_owned();
            if path.is_dir() {
                sources(&path, out);
            } else if name.ends_with(".rs")
                && !name.ends_with("_tests.rs")
                && !name.ends_with("electoral_log_append_coverage.rs")
            {
                out.push(path);
            }
        }
    }

    /// The source without its comments and its `#[cfg(test)] mod ... { }`
    /// blocks, which rustfmt closes at the column where they start.
    fn production_code(source: &str) -> String {
        let mut code = String::new();
        let mut lines = source.lines().peekable();
        while let Some(line) = lines.next() {
            let indent = &line[..line.len() - line.trim_start().len()];
            if line.trim() == "#[cfg(test)]" {
                while lines
                    .peek()
                    .is_some_and(|next| next.trim_start().starts_with("#["))
                {
                    lines.next();
                }
                let is_module = lines.peek().is_some_and(|next| {
                    let next = next.trim();
                    next.ends_with('{')
                        && (next.starts_with("mod ")
                            || (next.starts_with("pub") && next.contains(" mod ")))
                });
                if is_module {
                    let end = format!("{indent}}}");
                    lines.by_ref().find(|line| *line == end);
                }
            } else if !line.trim_start().starts_with("//") {
                code.push_str(line);
                code.push('\n');
            }
        }
        code
    }

    /// The functions of `code` that call a direct write.
    fn writers(code: &str) -> BTreeSet<String> {
        let sink = Regex::new(
            r"(?x)
            \.insert_electoral_log_(?:messages|messages_batch|delivery|deliveries)\s*\(
            | \bpersist_board_deliveries(?:_within)?\s*\(
            | \.direct_entry\s*\(
            | \benqueue_electoral_log_event::new\b",
        )
        .unwrap();
        let function = Regex::new(r"\bfn\s+(\w+)").unwrap();
        sink.find_iter(code)
            .filter(|call| !code[..call.start()].ends_with("fn "))
            .map(|call| {
                function
                    .captures_iter(&code[..call.start()])
                    .last()
                    .map(|captures| captures[1].to_string())
                    .unwrap_or_default()
            })
            .collect()
    }

    #[test]
    fn every_direct_write_to_an_electoral_log_has_a_reason() {
        let root = packages();
        let mut found: BTreeSet<(String, String)> = BTreeSet::new();
        for crate_dir in ["windmill/src", "harvest/src"] {
            let mut files = Vec::new();
            sources(&root.join(crate_dir), &mut files);
            for file in files {
                let code = production_code(&std::fs::read_to_string(&file).unwrap());
                let name = file.strip_prefix(&root).unwrap().to_string_lossy();
                found.extend(
                    writers(&code)
                        .into_iter()
                        .map(|function| (name.to_string(), function)),
                );
            }
        }
        let expected = direct_writes();
        let without_reason: Vec<_> = found
            .iter()
            .filter(|(file, function)| !expected.contains_key(&(file.as_str(), function.as_str())))
            .collect();
        assert!(
            without_reason.is_empty(),
            "electoral-log entries written without the outbox: {without_reason:?}. Store the \
             entry with its change (`electoral_log_outbox::store_event`); see \"Writing an \
             electoral-log entry\" in docs/docusaurus/docs/07-developers/08-windmill/\
             developers_windmill.md"
        );
        let stale: Vec<_> = expected
            .keys()
            .filter(|(file, function)| !found.contains(&(file.to_string(), function.to_string())))
            .collect();
        assert!(stale.is_empty(), "no longer direct writes: {stale:?}");
    }

    #[test]
    fn a_new_direct_write_is_found_and_test_code_is_not() {
        let source = r#"
// persist_board_deliveries(client) in a comment
pub async fn persist_board_deliveries(client: &mut Client) {}

async fn sneaky(client: &mut Client) {
    persist_board_deliveries(client).await;
}

impl Route {
    async fn queues(app: &Celery) {
        app.send_task(enqueue_electoral_log_event::new(input)).await;
    }
}

#[cfg(test)]
mod tests {
    async fn in_a_test(client: &mut Client) {
        client.insert_electoral_log_messages(&messages).await;
    }
}

async fn after_the_tests(log: &ElectoralLog) {
    log.direct_entry(tenant_id, entry);
}
"#;
        assert_eq!(
            writers(&production_code(source)),
            BTreeSet::from(["after_the_tests", "queues", "sneaky"].map(str::to_string))
        );
    }
}
