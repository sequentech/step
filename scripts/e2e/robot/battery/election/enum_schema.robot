# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only

*** Settings ***
Documentation    The coverage gate's variant check reads the serialized variants of the configuration
...              enums from coverage/rust-enums/<product>.json. This case runs sequent-core's
...              battery_enum_schema example, built from the checkout's own types, and requires the
...              committed file to be its output, so a variant added in Rust reaches the check
...              (coverage/README.md, "Rust enum variants").
Library          EnumSchema
Test Tags        lane-core    layer:core-library

*** Test Cases ***
The committed Rust enum schema is the one sequent-core's types give
    The committed Rust enum schema matches sequent-core's types
