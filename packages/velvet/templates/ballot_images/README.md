<!--
 SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>

SPDX-License-Identifier: AGPL-3.0-only
-->

# Ballot images template

A reusable `BALLOT_IMAGES` template for a configuration workbook
([sequentech/meta#15511](https://github.com/sequentech/meta/issues/15511)).
`ballot_images_template.hbs` is the whole template. Two tests in
`tests/support/ballot_image_boundaries.rs` use synthetic ballots only:

- `a_workbook_ballot_images_template_imports_and_renders` builds a configured
  workbook, reads its exported reports and templates CSVs back the way the
  platform imports them, looks the template up as the tally does, and renders
  HTML.
- `the_workbook_ballot_images_template_renders_a_pdf_per_batch` renders the
  same looked-up template to PDF through the pipe's file output. It needs the
  test browser CI provides.

## Use it in a workbook copy

Work on a copy of the workbook, never on the live one.

1. Add a `Templates` sheet (if absent) with this row:

   | `alias` | `name` | `type` | `template.document` |
   | --- | --- | --- | --- |
   | `ballot-images` | `Ballot images` | `BALLOT_IMAGES` | the contents of `ballot_images_template.hbs` |

2. Add this row to the `Reports` sheet:

   | `report_type` | `template.alias` | `output_formats` |
   | --- | --- | --- |
   | `BALLOT_IMAGES` | `ballot-images` | `pdf` |

   Leave `election.external_id` blank. The tally asks for ballot images with
   no election, so it reads only event-wide rows. An election-scoped
   `BALLOT_IMAGES` row is ignored, and with two event-wide rows the one it
   picks is undefined: keep one.

The reader rejects a `template.alias` that no `Templates` row has, and a
repeated `alias`. Without a `Reports` row the platform's built-in template is
used.

## What the template receives

The pipe renders the document with:

| Path | Meaning |
| --- | --- |
| `extra_data.title` | Report title set by the platform. |
| `data.election_name`, `data.election_alias`, `data.area` | The election and area of this batch. |
| `data.execution_annotations.*` | Run stamps, e.g. `app_version`, `configuration_manifest_sha256`, `date_printed`. |
| `data.ballot_data[]` | One entry per ballot: `id`, `encoded_vote`, `is_blank`, `is_invalid`, `contest_choices[]`. |
| `contest_choices[]` | `contest.name`, `undervotes`, `overvotes`, `decoded_choices[]`. |
| `decoded_choices[]` | `choice.id`, `choice.selected` (`-1` unmarked, `0`+ marked), `candidate.name`. |

## Limits

- **No backslashes.** The reader turns a literal backslash-`n` or backslash-quote
  in `template.document` into a newline or a quote.
- **One cell.** A spreadsheet cell holds at most 50,000 characters; this
  template is about 3 KB.
- **No network assets or images.** Keep it self-contained; the logo and QR
  library are only available to the platform's system template.
- **No QR code.** The built-in template draws one; add it only after checking
  the system template still loads the QR library.
- **Escaping.** `{{value}}` escapes HTML; do not switch to `{{{value}}}` for
  names or other workbook text.
- **Samples are synthetic.** Never preview or test it with real ballots or
  voter data.
