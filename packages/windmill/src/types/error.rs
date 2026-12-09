// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use celery;
use celery::prelude::TaskError;
use handlebars;
use keycloak;
use sequent_core::util::integrity_check::HashFileVerifyError;
use serde_json;
quick_error! {
    #[derive(Debug)]
    pub enum Error {
        Anyhow(err: anyhow::Error) {
            from()
        }
        Csv(err: csv::Error) {
            from()
        }
        String(err: String) {
            from()
            from(err: &str) -> (err.into())
        }
        Postgres(err: tokio_postgres::Error) {
            from()
        }
        FileAccess(path: std::path::PathBuf, err: std::io::Error) {
            display("An error occurred while accessing the file at '{}': {}", path.display(), err)
        }
        TryFromIntError(err: std::num::TryFromIntError) {
            from()
        }
        HashFileVerifyError(err: HashFileVerifyError) {
            from()
            display("{}", err.to_string())
        }
    }
}

impl Error {
    /// The error and its causes, joined by `: `, with each PostgreSQL error
    /// in full: severity, SQLSTATE, message, and the detail, hint and context
    /// it has. A [`tokio_postgres::Error`] alone displays as "db error".
    pub fn full_message(&self) -> String {
        match self {
            Error::Anyhow(error) => chain_message(error.chain()),
            Error::Postgres(error) => chain_message(std::iter::successors(
                Some(error as &(dyn std::error::Error + 'static)),
                |error| error.source(),
            )),
            Error::String(message) => message.clone(),
            error => error.to_string(),
        }
    }
}

/// The messages of `chain`, an error and its causes, joined by `: `. A
/// PostgreSQL error is its server error in full, without the "db error"
/// wrapping it.
fn chain_message<'a>(chain: impl Iterator<Item = &'a (dyn std::error::Error + 'static)>) -> String {
    chain
        .filter(|error| {
            error
                .downcast_ref::<tokio_postgres::Error>()
                .is_none_or(|error| error.as_db_error().is_none())
        })
        .map(
            |error| match error.downcast_ref::<tokio_postgres::error::DbError>() {
                Some(error) => db_error_message(error),
                None => error.to_string(),
            },
        )
        .collect::<Vec<_>>()
        .join(": ")
}

/// What psql shows of a server error, with its SQLSTATE: `ERROR 40P01:
/// deadlock detected`, then a line for each of its detail, hint and
/// context.
fn db_error_message(error: &tokio_postgres::error::DbError) -> String {
    let mut message = format!(
        "{} {}: {}",
        error.severity(),
        error.code().code(),
        error.message()
    );
    for (label, value) in [
        ("DETAIL", error.detail()),
        ("HINT", error.hint()),
        ("CONTEXT", error.where_()),
    ] {
        if let Some(value) = value {
            message.push_str(&format!("\n{label}: {value}"));
        }
    }
    message
}

impl From<Error> for TaskError {
    fn from(err: Error) -> Self {
        match err {
            Error::Anyhow(err) => TaskError::UnexpectedError(format!("{:?}", err)),
            Error::String(err) => TaskError::UnexpectedError(err),
            Error::Csv(err) => TaskError::UnexpectedError(format!("{:?}", err)),
            Error::Postgres(err) => TaskError::UnexpectedError(format!("{:?}", err)),
            Error::FileAccess(path, err) => TaskError::UnexpectedError(format!(
                "An error occurred while accessing the file at '{}': {}",
                path.display(),
                err
            )),
            Error::TryFromIntError(err) => TaskError::UnexpectedError(format!("{err:?}")),
            Error::HashFileVerifyError(err) => TaskError::UnexpectedError(format!("{err:?}")),
        }
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Error::String(format!("{:?}", err))
    }
}

impl From<serde_path_to_error::Error<serde_json::Error>> for Error {
    fn from(err: serde_path_to_error::Error<serde_json::Error>) -> Self {
        Error::String(format!("{:?}", err))
    }
}

impl From<celery::error::CeleryError> for Error {
    fn from(err: celery::error::CeleryError) -> Self {
        Error::String(format!("{:?}", err))
    }
}

impl From<handlebars::RenderError> for Error {
    fn from(err: handlebars::RenderError) -> Self {
        Error::String(format!("{:?}", err))
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Error::String(format!("{:?}", err))
    }
}

impl From<keycloak::KeycloakError> for Error {
    fn from(err: keycloak::KeycloakError) -> Self {
        Error::String(format!("{:?}", err))
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    /// The causes the tally's error log used to drop with `{err}`.
    #[test]
    fn full_message_joins_each_cause() {
        let error: Error = anyhow::anyhow!("connection reset")
            .context("Error inserting the results_event row")
            .into();
        assert_eq!(
            error.full_message(),
            "Error inserting the results_event row: connection reset"
        );
    }

    /// Not `String("No such tally")`, which `Display` gives.
    #[test]
    fn full_message_of_a_message_is_the_message_unquoted() {
        assert_eq!(Error::from("No such tally").full_message(), "No such tally");
    }
}
