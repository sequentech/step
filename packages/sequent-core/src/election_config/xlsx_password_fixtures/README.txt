SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only

Fixtures for xlsx_password_tests.rs: one small workbook of dummy data, and the
same workbook saved with a password by two tools.

plain.xlsx     Written with openpyxl 3.1.5: the sheets of sound() in
               build_tests.rs.
agile.xlsx     plain.xlsx encrypted with msoffcrypto-tool 5.4.2, which writes
               what Excel's "Encrypt with Password" writes: agile encryption,
               AES-256 with SHA-512.
standard.xlsx  plain.xlsx opened in LibreOffice 26.8 and saved with "Save with
               password": standard encryption, AES-128 with SHA-1. LibreOffice
               writes the workbook out again, so this one matches plain.xlsx
               cell for cell rather than byte for byte.

The password is a made-up one, written in the tests that open these files. It
protects nothing.
