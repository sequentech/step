// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::{latin1, problem, Code, Origin, Problem, Sheet, SqlDump, SqlValue};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use simple_rijndael::{impls::RijndaelCbc, paddings::Padding, Errors};
use std::collections::BTreeSet;

pub(super) const SHEET_KEY: &str = "encryptedsqlcolumns";
const TABLE_HEADER: &str = "SqlTable";
const COLUMN_HEADER: &str = "SqlColumn";
const BLOCK_SIZE: usize = 32;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SqlColumnCredentials {
    pub(super) password: String,
    pub(super) iv: String,
}

struct Column<'a> {
    table: &'a str,
    name: &'a str,
    index: usize,
}

fn columns<'a>(
    dump: &SqlDump,
    sheet: &'a Sheet,
) -> Result<Vec<Column<'a>>, Problem> {
    let origin = Origin::sheet(&sheet.name);
    let expected = [TABLE_HEADER, COLUMN_HEADER];
    let headers: Vec<&str> = sheet
        .headers
        .iter()
        .map(String::as_str)
        .filter(|header| !header.is_empty())
        .collect();
    if headers.len() != expected.len()
        || !expected.iter().all(|header| headers.contains(header))
    {
        return Err(Problem::error(
            Code::InvalidValue,
            origin.to_string(),
            "the sheet must have SqlTable and SqlColumn headers",
        )
        .at(&origin));
    }
    let mut seen = BTreeSet::new();
    sheet
        .rows
        .iter()
        .map(|row| {
            let invalid = |header: &str, message: &str| {
                let origin = row.origin(Some(header));
                Problem::error(Code::InvalidValue, origin.to_string(), message)
                    .at(&origin)
            };
            let table_name = row.text(TABLE_HEADER).ok_or_else(|| {
                invalid(TABLE_HEADER, "enter the SQL table name")
            })?;
            let column = row.text(COLUMN_HEADER).ok_or_else(|| {
                invalid(COLUMN_HEADER, "enter the SQL column name")
            })?;
            let table = dump.tables.get(table_name).ok_or_else(|| {
                invalid(
                    TABLE_HEADER,
                    "the SQL dump has no table with this name",
                )
            })?;
            let index = table
                .columns
                .iter()
                .position(|name| name == column)
                .ok_or_else(|| {
                    invalid(
                        COLUMN_HEADER,
                        "the SQL table has no column with this name",
                    )
                })?;
            if !seen.insert((table_name, column)) {
                return Err(invalid(
                    COLUMN_HEADER,
                    "the sheet lists this SQL column more than once",
                ));
            }
            Ok(Column {
                table: table_name,
                name: column,
                index,
            })
        })
        .collect()
}

pub(super) fn decrypt(
    dump: &mut SqlDump,
    sheet: &Sheet,
    credentials: Option<&SqlColumnCredentials>,
) -> Result<(), Problem> {
    let configured = columns(dump, sheet)?;
    if configured.is_empty() {
        return Ok(());
    }
    let origin = Origin::sheet(&sheet.name);
    let credentials = credentials.ok_or_else(|| {
        Problem::error(
            Code::MissingField,
            origin.to_string(),
            "enter the SQL column password and shared IV",
        )
        .at(&origin)
        .id("historical.sql-column-credentials-required")
    })?;
    let invalid_credentials = || {
        Problem::error(
            Code::InvalidValue,
            origin.to_string(),
            "the password and IV must each be exactly 32 ASCII bytes",
        )
        .at(&origin)
    };
    let valid = |value: &str| value.len() == BLOCK_SIZE && value.is_ascii();
    if !valid(&credentials.password) || !valid(&credentials.iv) {
        return Err(invalid_credentials());
    }
    let cipher = RijndaelCbc::<ReferenceZeroPadding>::new(
        credentials.password.as_bytes(),
        BLOCK_SIZE,
    )
    .map_err(|_| invalid_credentials())?;

    for column in configured {
        let table = dump.tables.get_mut(column.table).ok_or_else(|| {
            Problem::error(
                Code::InvalidValue,
                origin.to_string(),
                "the configured SQL table is absent",
            )
            .at(&origin)
        })?;
        let declared_charset = table
            .column_charsets
            .get(column.name)
            .or(table.charset.as_ref())
            .map(|charset| charset.to_ascii_lowercase());
        for (row, cells) in table.rows.iter_mut().enumerate() {
            let Some(cell) = cells.get_mut(column.index) else {
                continue;
            };
            let SqlValue::Bytes(encoded) = cell else {
                continue;
            };
            let invalid = |message: &str| {
                problem(
                    column.table,
                    row,
                    column.name,
                    Code::InvalidValue,
                    message,
                )
            };
            let text =
                decrypt_cell(&cipher, credentials.iv.as_bytes(), encoded)
                    .map_err(invalid)?;
            if let Some(charset) = declared_charset.as_deref() {
                validate_charset(&text, charset).map_err(invalid)?;
            }
            *cell = SqlValue::DecryptedText(text);
        }
    }
    Ok(())
}

fn decrypt_cell(
    cipher: &RijndaelCbc<ReferenceZeroPadding>,
    iv: &[u8],
    encoded: &[u8],
) -> Result<String, &'static str> {
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "encrypted value is not valid Base64")?;
    if bytes.is_empty() {
        // The source format encodes empty plaintext as empty ciphertext.
        return Ok(String::new());
    }
    if !bytes.len().is_multiple_of(BLOCK_SIZE) {
        return Err("encrypted value must contain whole 32-byte blocks");
    }
    let plaintext = cipher
        .decrypt(iv, bytes)
        .map_err(|_| "encrypted value could not be decrypted")?;
    String::from_utf8(plaintext)
        .map_err(|_| "decrypted value is not valid UTF-8")
}

fn validate_charset(text: &str, charset: &str) -> Result<(), &'static str> {
    // SET NAMES applies to the Base64 literal. Check the declared column
    // charset against the decoded text without decoding the text again.
    let valid = match charset {
        "utf8mb4" => true,
        "utf8" | "utf8mb3" => text.chars().all(|ch| ch.len_utf8() <= 3),
        "ascii" => text.is_ascii(),
        "latin1" => text.chars().all(|ch| {
            ch.is_ascii()
                || ('\u{a0}'..='\u{ff}').contains(&ch)
                || (0x80..=0x9f).any(|byte| latin1(byte) == ch)
        }),
        _ => {
            return Err(
                "declared charset for the encrypted column is unsupported",
            )
        }
    };
    if valid {
        Ok(())
    } else {
        Err("decrypted text cannot be represented in the declared column charset")
    }
}

/// Match py3rijndael ZeroPadding: remove at most the final block minus one
/// byte. The bundled library's ZeroPadding decoder does not strip zero bytes.
struct ReferenceZeroPadding(usize);

impl Padding for ReferenceZeroPadding {
    fn new(block_size: usize) -> Self {
        Self(block_size)
    }

    fn size(&self) -> usize {
        self.0
    }

    fn encode(&self, mut bytes: Vec<u8>) -> Vec<u8> {
        bytes.resize(bytes.len().next_multiple_of(self.size()), 0);
        bytes
    }

    fn decode(&self, mut bytes: Vec<u8>) -> Result<Vec<u8>, Errors> {
        if !bytes.len().is_multiple_of(self.size()) {
            return Err(Errors::InvalidDataSize);
        }
        let tail = bytes
            .iter()
            .rev()
            .take(self.size() - 1)
            .take_while(|&&byte| byte == 0)
            .count();
        bytes.truncate(bytes.len() - tail);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_sql_cell_matches_reference_zero_padding() {
        let cipher = RijndaelCbc::<ReferenceZeroPadding>::new(
            b"0123456789abcdef0123456789abcdef",
            BLOCK_SIZE,
        )
        .unwrap();
        let iv = b"fedcba9876543210fedcba9876543210";
        for (encoded, plaintext) in [
            ("", ""),
            (
                "zSrvw129kj1h/h3tSgs2fF4gqk+vgiMDJWUlpZPTx8A=",
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            ),
            (
                "zSrvw129kj1h/h3tSgs2fF4gqk+vgiMDJWUlpZPTx8Co2mfFwTCfHcsvuLWALIB+N2gWiOgtlypX4SP6+TVlPw==",
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\0",
            ),
            (
                "zSrvw129kj1h/h3tSgs2fF4gqk+vgiMDJWUlpZPTx8B6VZ9dEhOGjobIFVpKf+NRkN2e3qb638BcdZZ26EzaI1EYsbxk0pakjNZlniALugfP2SVqv/VNGrwcmOy1MMln",
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
            ),
        ] {
            assert_eq!(decrypt_cell(&cipher, iv, encoded.as_bytes()).unwrap(), plaintext);
        }
    }
}
