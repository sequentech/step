// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Exact synthetic login aliases, in Annex A order. A Post is an overseas
//! office, not a country (one Post can cover several countries and several
//! Posts can serve one country). The corresponding workbook usernames are
//! `sbei-<alias>-1` through `-3`. Do not infer aliases from uploaded text.
//!
//! Sources: 2028 OVCS bid, Annex A (PDF pp. 140–145), and Bid Bulletin no. 1
//! (PDF p. 45). All 77 Posts in the 2025 janitor workbook's Posts sheet are a
//! subset of this list. The seven conditional offices are demo-eligible, not
//! represented as confirmed deployments. Eligibility alone creates no users.
//!
//! <https://www.comelec.gov.ph/php-tpls-attachments/Procurement/ProcurementProjects/09142026_SBACRefNoOVCS072026/09142026_SBACRefNoOVCS072026_BidDocs.pdf#page=140>
//! <https://www.comelec.gov.ph/php-tpls-attachments/Procurement/ProcurementProjects/09142026_SBACRefNoOVCS072026/10212026_SBACRefNoOVCS072026_BidBull.pdf#page=45>
//! 2025: `packages/windmill/external-bin/janitor/extra_files-2025-02-19.xlsx`.

pub(super) const POSTS: &[&str] = &[
    // Asia–Pacific
    "bangkok",
    "beijing",
    "brunei",
    "busan", // Subject to opening.
    "canberra",
    "chongqing",
    "dhaka",
    "dili",
    "guangzhou",
    "hanoi",
    "hochiminh", // Subject to opening.
    "hongkong",
    "islamabad",
    "jakarta",
    "kualalumpur",
    "macau",
    "manado",
    "kaohsiung",
    "taichung",
    "taipei",
    "melbourne",
    "nagoya",
    "newdelhi",
    "osaka",
    "phnompenh",
    "portmoresby",
    "seoul",
    "shanghai",
    "singapore",
    "suva", // Subject to opening.
    "sydney",
    "tokyo",
    "vientiane",
    "wellington",
    "xiamen",
    "yangon",
    // Europe
    "ankara",
    "astana", // Subject to opening.
    "athens",
    "barcelona",
    "berlin",
    "berne",
    "brussels",
    "bucharest",
    "budapest",
    "copenhagen",
    "dublin",
    "frankfurt",
    "geneva",
    "helsinki",
    "istanbul",
    "lisbon",
    "london",
    "madrid",
    "milan",
    "moscow",
    "oslo",
    "paris",
    "prague",
    "rome",
    "stockholm",
    "thehague",
    "vatican",
    "vienna",
    "warsaw",
    // Middle East and Africa
    "abudhabi",
    "abuja",
    "accra", // Subject to opening.
    "amman",
    "beirut",
    "cairo",
    "damascus",
    "doha",
    "dubai",
    "jeddah",
    "kuwait",
    "manama",
    "muscat",
    "nairobi",
    "pretoria",
    "rabat",
    "riyadh",
    "tehran",
    "telaviv",
    "tripoli",
    // Americas
    "agana",
    "bogota",
    "brasilia",
    "buenosaires",
    "calgary",
    "chicago",
    "honolulu",
    "houston",
    "losangeles",
    "mexico",
    "miami", // Subject to opening.
    "newyork",
    "ottawa",
    "sanfrancisco",
    "santiago",
    "seattle", // Subject to opening.
    "toronto",
    "vancouver",
    "washingtondc",
];
