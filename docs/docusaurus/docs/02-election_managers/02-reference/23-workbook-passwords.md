---
id: workbook_passwords
title: Workbooks Saved with a Password
sidebar_position: 23
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

An election configuration workbook can be saved with a password, the same
password Excel or LibreOffice asks for before they open a file. The password
encrypts the whole `.xlsx`. Election Architect asks for it when it opens the
workbook and `step-cli` reads it from a file. Both decrypt the workbook on the
operator's computer and from then on read it exactly as if it had no password.
A workbook without a password opens as it always has, with no prompt.

The password is optional, and it protects the file only. It is not stored,
logged or written into anything built from the workbook. A configuration
package built from an encrypted workbook is the same as one built from the
same workbook saved without a password.

---

## Setting the password

**Excel:** File > Info > Protect Workbook > **Encrypt with Password**. Type the
password, confirm it and save the workbook.

**LibreOffice Calc:** File > Save As. Keep the **Excel 2007-365 (.xlsx)** file
type, tick **Save with password**, then type the password to open and confirm
it.

Only a password to open encrypts the workbook. Sheet protection, workbook
structure protection and a password to modify or to allow editing leave the
contents readable by anyone who has the file. A workbook with only those opens
without a prompt.

## Which encryption is accepted

| Written by                             | Encryption                                      | Accepted                     |
| -------------------------------------- | ----------------------------------------------- | ---------------------------- |
| Excel 2010 and later                   | Agile: AES-256 with SHA-512 in current versions | Yes                          |
| LibreOffice, Excel 2007                | Standard: AES-128 with SHA-1                    | Yes                          |
| Office set to a legacy encryption type | RC4 or RC4 CryptoAPI                            | No: `unsupported_encryption` |
| Office, encrypting for a certificate   | Agile without a password                        | No: `unsupported_encryption` |
| Third-party encryption modules         | Extensible encryption                           | No: `unsupported_encryption` |

A refused workbook can be opened in Excel or LibreOffice and saved again with
a password as above.

## Opening it in Election Architect

Election Architect asks for the password wherever it opens a workbook:
**Import Configuration** on **Getting Started** or from its keyboard shortcut,
and **Conversion Review** for the workbook imported with a historical SQL
dump. The **Open Protected Workbook** dialog appears only for an encrypted
workbook.

1. Type the password in **Workbook Password**. It is masked as you type.
2. Choose **Open**.

The workbook is decrypted in the browser. The password is not saved or
uploaded, and the dialog clears it as soon as it is submitted. If the password
is wrong, the dialog stays open for another try. **Cancel** leaves the
workbook unopened.

A workbook that cannot be decrypted is refused with a message, and nothing
from it is read. With agile encryption, the workbook's integrity check is
verified before anything is read, so a workbook damaged or changed after it was
encrypted is refused. Get a fresh copy of the workbook and open that.

Once open, the workbook's contents are part of the plan like any other
workbook's. A draft, a package or a workbook that Election Architect saves
from the plan does not carry the password. Set one again in Excel or
LibreOffice if a saved workbook needs it.

## Building with step-cli

`step-cli step build-election-event` reads the password from a file, never
from the command line, so it does not end up in the shell history or the
process list:

```sh
step-cli step build-election-event \
  --workbook event.xlsx \
  --workbook-password-file workbook-password.txt \
  --out out
```

The file holds the password and nothing else. One line break at its end is
ignored. Keep the file readable only by you, for example with `chmod 600`, and
delete it when the build is done.

- Without `--workbook-password-file`, an encrypted workbook is refused, and
  the error names the option.
- A wrong password is refused, and nothing is written.
- Given for a workbook without a password, the file is ignored with a warning.

`step-cli step embed-image` refuses an encrypted workbook, because it would
write the workbook back without its password. Embed the image in a copy saved
without the password, then save the result with a password again.

The Admin Portal's historical converter, in its event-import drawer, does not
ask for a password, and it refuses an encrypted workbook.

## Problems

Each refusal has its own problem code:

| Code                     | Meaning                                                                                  |
| ------------------------ | ---------------------------------------------------------------------------------------- |
| `password_required`      | The workbook is encrypted and no password was given                                      |
| `wrong_password`         | The password does not open the workbook                                                  |
| `unsupported_encryption` | The workbook uses an encryption from the refused rows above                              |
| `unreadable`             | The encrypted file is damaged                                                            |
| `integrity_mismatch`     | The workbook fails its integrity check: it was damaged or changed after it was encrypted |

## For developers

The decryption is in `sequent-core`, in `election_config::xlsx_password`.
`read_xlsx` refuses an encrypted workbook with `password_required`, and
`read_xlsx_with_password` opens it. The election-configuration WASM package
exports two functions:

- `workbookEncryption(bytes)` returns `"none"`, `"agile"`, `"standard"` or
  `"unsupported"`. It needs no password and reads only the file's structure.
- `decryptWorkbook(bytes, password)` returns the plain `.xlsx`, or throws a
  problem with one of the codes above.

The password and the keys derived from it never go into an error or a log, and
the keys are cleared from memory when they are dropped.
