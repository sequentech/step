// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::election_config::{
    archive, build, sources::Sources, xlsx_write::write_xlsx, BuildOptions,
    TemplateSet,
};

fn apply_test_candidate_rows(
    rows: &[Row],
    candidates: &mut BTreeMap<String, Row>,
) -> Result<(), Problem> {
    apply_candidate_rows(
        rows,
        candidates,
        &mut super::super::workbook_photo::Budget::default(),
    )
}

fn fixture() -> (Vec<u8>, Vec<u8>) {
    let mut sql=String::from("CREATE TABLE `allbgy` (`ID_BARANGAY` text, `AREANAME` text); INSERT INTO `allbgy` VALUES ('B01','Area One');\nCREATE TABLE `allmun` (`ID_CITY` text, `AREANAME` text); INSERT INTO `allmun` VALUES ('001002','City One');\nCREATE TABLE `polling_centers` (`ID` text, `POLLING_PLACE` text); INSERT INTO `polling_centers` VALUES ('P01','Post One');\nCREATE TABLE `pop` (`CLUSTERPOLLCENTER` text, `POLLCENTER_CODE` text, `PROV_CODE` text, `MUN_CODE` text, `BRGY_CODE` text); INSERT INTO `pop` VALUES ('B01','P01','001','002','003');\nCREATE TABLE `trans_route` (`TRANS_SOURCE_ID` text, `TRANS_DEST_ID` text); INSERT INTO `trans_route` VALUES ('0010020003','DEST01');\nCREATE TABLE `seat` (`DISTRICTCODE` text, `CONTEST` text, `ELIGIBLEAMOUNT` int, `GEOCODE` text); INSERT INTO `seat` VALUES ('S01','Example Seat',1,'G01');\nCREATE TABLE `contest` (`POSTCODE` text, `POSTNAME` text, `SORT_ORDER` int); INSERT INTO `contest` VALUES ('C01','Example Seat',1);\nCREATE TABLE `candidate` (`CAND_CODE` text, `NAMEONBALLOT` text, `POST_CODE` text, `DISTRICTCODE` text, `NOMINATEDBY` text); INSERT INTO `candidate` VALUES ('0007','Example Candidate','C01','S01','PR01');\nCREATE TABLE `party_list` (`CODE_PARTY` text, `SHORT_NAME` text, `NAME_PARTY` text); INSERT INTO `party_list` VALUES ('PR01','EP','Example Party');\nCREATE TABLE `geographical` (`GEOCODE` text); INSERT INTO `geographical` VALUES ('G01');\nCREATE TABLE `voters` (`ID` text); INSERT INTO `voters` VALUES ('private-voter-id');\n");
    for name in [
        "allprov",
        "canvass_center",
        "district_type",
        "ref_typeboard",
    ] {
        sql.push_str(&format!("CREATE TABLE `{name}` (`ID` text);\n"));
    }
    let workbook = Workbook::new(vec![
        rows_sheet(
            "ElectionEvent",
            vec![row(
                "ElectionEvent",
                0,
                vec![
                    ("name", json!("Synthetic Event")),
                    ("description", json!("Test")),
                    ("annotations.miru_election_event_id", json!("evt-001")),
                ],
            )],
        ),
        rows_sheet(
            "Elections",
            vec![row(
                "Elections",
                0,
                vec![
                    ("election_post", json!("Post One")),
                    ("alias", json!("e1")),
                    ("name", json!("Example Election")),
                    ("description", json!("Test")),
                ],
            )],
        ),
        rows_sheet(
            "Areas",
            vec![row(
                "Areas",
                0,
                vec![
                    ("name", json!("Area One")),
                    ("description", json!("Test")),
                ],
            )],
        ),
        rows_sheet("CcsServers", vec![]),
        rows_sheet(
            "ScheduledEvents",
            vec![
                row(
                    "ScheduledEvents",
                    0,
                    vec![
                        ("election_alias", json!("e1")),
                        ("type", json!("START_VOTING_PERIOD")),
                        ("date", json!("2027-01-01T10:00:00+08:00")),
                    ],
                ),
                row(
                    "ScheduledEvents",
                    1,
                    vec![
                        ("election_alias", json!("e1")),
                        ("type", json!("END_VOTING_PERIOD")),
                        ("date", json!("2027-01-02T10:00:00+08:00")),
                    ],
                ),
            ],
        ),
    ])
    .unwrap();
    (sql.into_bytes(), write_xlsx(&workbook).unwrap())
}
fn reviewed() -> HistoricalOptions {
    HistoricalOptions {
        census: CensusPolicy::ConfigurationOnly,
        ballot: BallotPolicy::SeatPluralityAtLarge,
        scope: ScopePolicy::ConfiguredSeatsOnly,
        schedule_offset_minutes: None,
        ..HistoricalOptions::default()
    }
}
#[test]
fn refuses_undefined_census_eligibility_without_exposing_voter_values() {
    let (sql, xlsx) = fixture();
    let refused =
        adapt(&sql, &xlsx, &HistoricalOptions::default()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::NotApproved);
    assert!(refused.report.problems[0].path.contains("voters"));
    assert!(!format!("{:?}", refused.report).contains("private-voter-id"));
    assert_eq!(refused.summary.source_rows["voters"], 1);
}
#[test]
fn preserves_codes_reconciles_explicit_exclusions_and_builds_repeatable_native_archive(
) {
    let (sql, xlsx) = fixture();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    assert_eq!(adapted.summary.selected_candidates, 1);
    assert_eq!(adapted.summary.excluded_voters, 1);
    assert_eq!(
        adapted.workbook.rows("candidates")[0]
            .text("annotations.miru:candidate-id"),
        Some("0007")
    );
    assert_eq!(adapted.summary.generated_rows["AreaContests"], 1);
    let templates = TemplateSet::builtin().unwrap();
    let options = BuildOptions::default();
    let a = build(&adapted.workbook, &templates, &options, &Sources::default())
        .unwrap();
    let schema: crate::election_config::ImportElectionEventSchema =
        serde_json::from_value(a.export.clone()).unwrap();
    assert!(!crate::election_config::validate(&schema).has_errors());
    assert_eq!(
        a.export["candidates"][0]["annotations"]["miru:candidate-id"],
        json!("0007")
    );
    let b = build(&adapted.workbook, &templates, &options, &Sources::default())
        .unwrap();
    let provenance: Value = serde_json::from_str(
        a.export["election_event"]["annotations"]["import:provenance"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(provenance["sourceRows"]["voters"], json!(1));
    assert_eq!(provenance["excludedVoters"], json!(1));
    assert_eq!(
        provenance["decisions"]["census"],
        json!("configuration-only")
    );
    let a = archive::layout(&a);
    let b = archive::layout(&b);
    assert_eq!(
        archive::zip(&a.importable).unwrap(),
        archive::zip(&b.importable).unwrap()
    );
    assert!(a
        .importable
        .iter()
        .any(|f| f.name.starts_with("export_election_event-")));
    assert!(a
        .importable
        .iter()
        .any(|f| f.name.starts_with("export_scheduled_events-")));
    assert!(!a
        .importable
        .iter()
        .any(|f| f.name.starts_with("export_voters-")));
}
fn preserving() -> HistoricalOptions {
    HistoricalOptions {
        census: CensusPolicy::PreserveSourceVoters,
        voter_area_join: Some(VoterAreaJoin::PopulationPrecinctTuple),
        ballot: BallotPolicy::SeatPluralityAtLarge,
        scope: ScopePolicy::ConfiguredSeatsOnly,
        schedule_offset_minutes: None,
        ..HistoricalOptions::default()
    }
}
/// A representative overseas source: three areas reached through one post, and 80
/// unique voters over four `(COUNTRY=PROV_CODE, EMBASSY=MUN_CODE, PRECINCT)` tuples,
/// 20 per tuple, status cycling `O/P/S/X` (20 of each). Precinct `0001A` appears
/// under two embassies AND two countries, so it must resolve to three different
/// areas — the full-tuple join. Every voter carries maternal name, suffix and a
/// full date of birth, so the optional-attribute mapping is exercised. `extra` lets
/// a test append raw pop rows and voter rows (`(extra_pop, extra_voters)`).
fn overseas_voter_fixture(
    extra_pop: &str,
    extra_voters: &str,
) -> (Vec<u8>, Vec<u8>) {
    overseas_voter_fixture_with(extra_pop, extra_voters, "WASHINGTON D.C.")
}

/// The overseas fixture with the description (the embassy label) of its
/// `UNITED STATES` area replaced.
fn overseas_voter_fixture_with(
    extra_pop: &str,
    extra_voters: &str,
    us_description: &str,
) -> (Vec<u8>, Vec<u8>) {
    let mut sql = String::new();
    sql.push_str("CREATE TABLE `allbgy` (`ID_BARANGAY` text, `AREANAME` text); INSERT INTO `allbgy` VALUES ('B06','KINGDOM OF THAILAND'),('B02','PEOPLES REPUBLIC OF BANGLADESH'),('B91','UNITED STATES');\n");
    sql.push_str("CREATE TABLE `allmun` (`ID_CITY` text, `AREANAME` text); INSERT INTO `allmun` VALUES ('9006','City A'),('9002','City B'),('9101','City C');\n");
    sql.push_str("CREATE TABLE `polling_centers` (`ID` text, `POLLING_PLACE` text); INSERT INTO `polling_centers` VALUES ('P01','Post One');\n");
    sql.push_str(&format!("CREATE TABLE `pop` (`CLUSTERPOLLCENTER` text, `POLLCENTER_CODE` text, `PROV_CODE` text, `MUN_CODE` text, `BRGY_CODE` text, `PRECINCT` text); INSERT INTO `pop` VALUES ('B06','P01','90','06','001','0001A'),('B06','P01','90','06','001','0002A'),('B02','P01','90','02','001','0001A'),('B91','P01','91','01','001','0001A'){extra_pop};\n"));
    sql.push_str("CREATE TABLE `trans_route` (`TRANS_SOURCE_ID` text, `TRANS_DEST_ID` text); INSERT INTO `trans_route` VALUES ('90060001','DESTA'),('90020001','DESTB'),('91010001','DESTC');\n");
    sql.push_str("CREATE TABLE `seat` (`DISTRICTCODE` text, `CONTEST` text, `ELIGIBLEAMOUNT` int, `GEOCODE` text); INSERT INTO `seat` VALUES ('S01','Example Seat',1,'G01');\n");
    sql.push_str("CREATE TABLE `contest` (`POSTCODE` text, `POSTNAME` text, `SORT_ORDER` int); INSERT INTO `contest` VALUES ('C01','Example Seat',1);\n");
    sql.push_str("CREATE TABLE `candidate` (`CAND_CODE` text, `NAMEONBALLOT` text, `POST_CODE` text, `DISTRICTCODE` text, `NOMINATEDBY` text); INSERT INTO `candidate` VALUES ('0007','Example Candidate','C01','S01','PR01');\n");
    sql.push_str("CREATE TABLE `party_list` (`CODE_PARTY` text, `SHORT_NAME` text, `NAME_PARTY` text); INSERT INTO `party_list` VALUES ('PR01','EP','Example Party');\n");
    sql.push_str("CREATE TABLE `geographical` (`GEOCODE` text); INSERT INTO `geographical` VALUES ('G01');\n");
    let tuples = [
        ("90", "06", "0001A"),
        ("90", "06", "0002A"),
        ("90", "02", "0001A"),
        ("91", "01", "0001A"),
    ];
    let statuses = ["O", "P", "S", "X"];
    let mut values: Vec<String> = (0..80usize)
        .map(|i| {
            let (country, embassy, precinct) = tuples[i / 20];
            let status = statuses[i % 4];
            let suffix = if i % 2 == 0 { "Jr" } else { "" };
            let month = (i % 12) + 1;
            let day = (i % 28) + 1;
            format!("('v-{i:04}','First{i}','Last{i}','Mid{i}','{suffix}','1990','{month}','{day}','{country}','{embassy}','{precinct}','{status}')")
        })
        .collect();
    if !extra_voters.is_empty() {
        values.push(extra_voters.to_string());
    }
    sql.push_str(&format!("CREATE TABLE `voters` (`ID` text, `FIRSTNAME` text, `LASTNAME` text, `MATERNALNAME` text, `SUFFIX` text, `DOBYEAR` text, `DOBMONTH` text, `DOBDAY` text, `COUNTRY` text, `EMBASSY` text, `PRECINCT` text, `ABROADSTATUS` text); INSERT INTO `voters` VALUES {};\n", values.join(",")));
    for name in [
        "allprov",
        "canvass_center",
        "district_type",
        "ref_typeboard",
    ] {
        sql.push_str(&format!("CREATE TABLE `{name}` (`ID` text);\n"));
    }
    let area = |n: usize, name: &str, description: &str| {
        row(
            "Areas",
            n,
            vec![("name", json!(name)), ("description", json!(description))],
        )
    };
    let schedule = |n: usize, kind: &str, date: &str| {
        row(
            "ScheduledEvents",
            n,
            vec![
                ("election_alias", json!("e1")),
                ("type", json!(kind)),
                ("date", json!(date)),
            ],
        )
    };
    let workbook = Workbook::new(vec![
        rows_sheet(
            "ElectionEvent",
            vec![row(
                "ElectionEvent",
                0,
                vec![
                    ("name", json!("Synthetic Event")),
                    ("description", json!("Test")),
                    ("annotations.miru_election_event_id", json!("evt-001")),
                ],
            )],
        ),
        rows_sheet(
            "Elections",
            vec![row(
                "Elections",
                0,
                vec![
                    ("election_post", json!("Post One")),
                    ("alias", json!("e1")),
                    ("name", json!("Example Election")),
                    ("description", json!("Test")),
                ],
            )],
        ),
        rows_sheet(
            "Areas",
            vec![
                area(0, "KINGDOM OF THAILAND", "BANGKOK PE"),
                area(1, "PEOPLES REPUBLIC OF BANGLADESH", "DHAKA PE"),
                area(2, "UNITED STATES", us_description),
            ],
        ),
        rows_sheet("CcsServers", vec![]),
        rows_sheet(
            "ScheduledEvents",
            vec![
                schedule(0, "START_VOTING_PERIOD", "2027-01-01T10:00:00+08:00"),
                schedule(1, "END_VOTING_PERIOD", "2027-01-02T10:00:00+08:00"),
            ],
        ),
    ])
    .unwrap();
    (sql.into_bytes(), write_xlsx(&workbook).unwrap())
}
#[test]
fn preserve_source_voters_builds_the_full_census_joined_by_the_whole_location_tuple(
) {
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let adapted = adapt(&sql, &xlsx, &preserving()).unwrap();
    assert_eq!(adapted.summary.preserved_voters, 80);
    assert_eq!(adapted.summary.excluded_voters, 0);

    let templates = TemplateSet::builtin().unwrap();
    let built = build(
        &adapted.workbook,
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();

    // Assert the final serialized census (what becomes export_voters-*.csv).
    let v = &built.voters;
    assert_eq!(v.rows.len(), 80, "every source voter is preserved");
    let col = |name: &str| {
        v.column(name)
            .unwrap_or_else(|| panic!("census column {name} is missing"))
    };
    // Canonical COMELEC attribute keys the enrollment matcher reads must be present
    // (not source_* variants), so imported voters match at enrollment.
    let (username, area_name, status, email) = (
        col("username"),
        col("area_name"),
        col("source_abroad_status"),
        col("email"),
    );
    // Canonical enrollment keys AND raw source codes both present.
    let (country, embassy) = (col("country"), col("embassy"));
    let (src_country, src_embassy, src_precinct) = (
        col("source_country"),
        col("source_embassy"),
        col("source_precinct"),
    );
    let (middle, suffix, dob) =
        (col("middleName"), col("suffix"), col("dateOfBirth"));

    // 80 unique ids, exactly the source ids.
    let ids: std::collections::BTreeSet<&str> =
        v.rows.iter().map(|r| r[username].as_str()).collect();
    assert_eq!(ids.len(), 80);
    assert!(ids.contains("v-0000") && ids.contains("v-0079"));

    // Full-tuple join: every source tuple has exactly 20 voters, all mapped to the
    // right area, with the canonical embassy/country derived from that area (the same
    // normalization the registration option lists use). Source precinct 0001A under
    // embassy 06 / embassy 02 / country 91 resolves to three different areas.
    // Count-based so a non-matching tuple fails loudly.
    for (c, e, p, area, emb, cty) in [
        (
            "90",
            "06",
            "0001A",
            "KINGDOM OF THAILAND",
            "Bangkok PE",
            "Kingdom Of Thailand/Bangkok PE",
        ),
        (
            "90",
            "06",
            "0002A",
            "KINGDOM OF THAILAND",
            "Bangkok PE",
            "Kingdom Of Thailand/Bangkok PE",
        ),
        (
            "90",
            "02",
            "0001A",
            "PEOPLES REPUBLIC OF BANGLADESH",
            "Dhaka PE",
            "Peoples Republic Of Bangladesh/Dhaka PE",
        ),
        (
            "91",
            "01",
            "0001A",
            "UNITED STATES",
            "Washington D.C.",
            "United States/Washington D.C.",
        ),
    ] {
        let matching: Vec<_> = v
            .rows
            .iter()
            .filter(|r| {
                r[src_country] == c
                    && r[src_embassy] == e
                    && r[src_precinct] == p
            })
            .collect();
        assert_eq!(
            matching.len(),
            20,
            "tuple {c}/{e}/{p} should have 20 voters"
        );
        assert!(
            matching
                .iter()
                .all(|r| r[area_name] == area && r[embassy] == emb && r[country] == cty),
            "tuple {c}/{e}/{p} must map to area {area} / embassy {emb} / country {cty}"
        );
    }

    // Optional attributes are preserved with fidelity under the canonical keys, and
    // the raw source components are kept alongside for audit.
    let first = v.rows.iter().find(|r| r[username] == "v-0000").unwrap();
    assert_eq!(first[middle], "Mid0");
    assert_eq!(first[suffix], "Jr");
    assert_eq!(first[dob], "1990-01-01", "DOB parts compose to yyyy-MM-dd");
    assert_eq!(first[col("source_maternal_name")], "Mid0");
    assert_eq!(first[col("source_suffix")], "Jr");
    assert_eq!(first[col("source_dob_year")], "1990");
    assert_eq!(first[col("source_dob_month")], "1");
    assert_eq!(first[col("source_dob_day")], "1");

    // Raw O/P/S/X preserved verbatim, 20 of each; status never reinterpreted.
    for s in ["O", "P", "S", "X"] {
        assert_eq!(v.rows.iter().filter(|r| r[status] == s).count(), 20);
    }
    // No invented contact or credentials: email blank, no mobile/password columns.
    assert!(v.rows.iter().all(|r| r[email].is_empty()));
    assert!(v.column("password").is_none());
    assert!(v.column("mobile").is_none());

    let provenance: Value = serde_json::from_str(
        built.export["election_event"]["annotations"]["import:provenance"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(provenance["preservedVoters"], json!(80));
    assert_eq!(
        provenance["decisions"]["census"],
        json!("preserve-source-voters")
    );

    // The serialized CSV artifact itself carries exactly header + 80 rows.
    let layout = archive::layout(&built);
    let csv = layout
        .importable
        .iter()
        .find(|f| f.name.starts_with("export_voters-"))
        .expect("census csv is emitted");
    let lines = std::str::from_utf8(&csv.bytes)
        .unwrap()
        .lines()
        .filter(|l| !l.is_empty())
        .count();
    assert_eq!(lines, 81, "one header row plus 80 voter rows");
}
#[test]
fn a_voter_with_no_in_scope_area_is_surfaced_not_dropped() {
    // An 81st voter whose precinct no pop row provides must raise a visible per-row
    // error rather than being silently excluded.
    let (sql, xlsx) = overseas_voter_fixture(
        "",
        "('v-9999','Orphan','Voter','Mid','','1990','1','1','90','06','9999','O')",
    );
    let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::DanglingReference);
    assert!(refused.report.problems[0].path.contains("voters"));
}
#[test]
fn a_precinct_key_shared_by_two_areas_is_a_conflict_not_a_guess() {
    // A second pop row with the same (province, municipality, precinct) key but a
    // different barangay/area must be rejected, so voters are never misassigned.
    let (sql, xlsx) =
        overseas_voter_fixture(",('B02','P01','90','06','001','0001A')", "");
    let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::DuplicateId);
    assert!(refused.report.problems[0].path.contains("pop"));
}
#[test]
fn a_duplicate_voter_id_is_rejected() {
    let (sql, xlsx) = overseas_voter_fixture(
        "",
        "('v-0000','Dup','Licate','Mid','','1990','1','1','90','06','0001A','O')",
    );
    let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::DuplicateId);
    assert!(refused.report.problems[0].path.contains("voters"));
}
#[test]
fn an_incomplete_or_impossible_date_of_birth_is_surfaced() {
    for (date, column, reason) in [
        ("'invalid','02','29'", "DOBYEAR", "must be numeric"),
        ("'1984',NULL,'09'", "DOBMONTH", "is missing"),
        ("'1990','99','99'", "DOBMONTH", "between 1 and 12"),
        ("'1981','02','29'", "DOBDAY", "not a real calendar date"),
    ] {
        let (sql, xlsx) = overseas_voter_fixture(
            "",
            &format!(
                "('v-9000','Bad','Date','Mid','',{date},'90','06','0001A','O')"
            ),
        );
        let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
        let issue = &refused.report.problems[0];
        assert_eq!(issue.code, Code::InvalidValue);
        assert_eq!(
            issue.path,
            format!("SQL table voters row 81 column {column}")
        );
        assert!(issue.message.contains(reason));
    }
}
#[test]
fn every_failing_voter_row_is_reported_not_only_the_first() {
    // Three independent failures (orphan location, duplicate id, impossible date)
    // must each be identified by its own row, so an operator can fix the whole
    // source in one pass. Valid voters are never silently dropped either way.
    let (sql, xlsx) = overseas_voter_fixture(
        "",
        "('v-9999','Orphan','Voter','Mid','','1990','1','1','90','06','9999','O'),\
         ('v-0000','Dup','Licate','Mid','','1990','1','1','90','06','0001A','O'),\
         ('v-9000','Bad','Date','Mid','','1990','99','99','90','06','0001A','O')",
    );
    let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
    let found: Vec<(Code, &str)> = refused
        .report
        .problems
        .iter()
        .map(|p| (p.code, p.path.as_str()))
        .collect();
    assert_eq!(
        found,
        vec![
            (
                Code::DanglingReference,
                "SQL table voters row 81 column PRECINCT"
            ),
            (Code::DuplicateId, "SQL table voters row 82 column ID"),
            (
                Code::InvalidValue,
                "SQL table voters row 83 column DOBMONTH"
            ),
        ]
    );
}
#[test]
fn the_voter_area_join_is_an_explicit_recorded_decision() {
    // The location join is a named contract, recorded in the event provenance so a
    // reviewer can see which source columns were equated.
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let adapted = adapt(&sql, &xlsx, &preserving()).unwrap();
    let event = &adapted.workbook.rows("electionevent")[0];
    let provenance: Value = serde_json::from_str(
        event
            .get("annotations.import:provenance")
            .and_then(Value::as_str)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        provenance["decisions"]["voterAreaJoin"],
        json!("population-precinct-tuple")
    );
}
#[test]
fn preserving_voters_without_a_join_decision_is_not_approved() {
    // Control: preserving() succeeds; only the join decision is removed.
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let options = HistoricalOptions {
        voter_area_join: None,
        ..preserving()
    };
    let refused = adapt(&sql, &xlsx, &options).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::NotApproved);
    assert_eq!(
        refused.report.problems[0].path,
        "historical voter area join"
    );
    assert!(refused.summary.generated_rows.is_empty());
}
#[test]
fn a_voter_with_no_date_of_birth_imports_with_it_left_blank() {
    let (sql, xlsx) = overseas_voter_fixture(
        "",
        "('v-9001','No','Dob','Mid','','','','','90','06','0001A','O')",
    );
    let adapted = adapt(&sql, &xlsx, &preserving()).unwrap();
    assert_eq!(adapted.summary.preserved_voters, 81);
    let voters = adapted.workbook.rows("voters");
    let voter = voters
        .iter()
        .find(|r| r.text("username") == Some("v-9001"))
        .unwrap();
    assert_eq!(
        voter.get("dateOfBirth").and_then(Value::as_str),
        Some(""),
        "a fully-absent DOB is left unset, never guessed"
    );
}
#[test]
fn refuses_a_dangling_precinct_reference_before_building() {
    let (sql, xlsx) = fixture();
    let sql = String::from_utf8(sql)
        .unwrap()
        .replace("('B01','P01','001'", "('B01','MISSING','001'");
    let refused = adapt(sql.as_bytes(), &xlsx, &reviewed()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::DanglingReference);
    assert!(!refused.report.problems[0].message.contains("MISSING"));
}

fn null_cluster_source() -> (String, Vec<u8>) {
    let (sql, xlsx) = fixture();
    let sql = String::from_utf8(sql)
        .unwrap()
        .replace(
            "`ID_BARANGAY` text, `AREANAME` text",
            "`ID_BARANGAY` text, `AREANAME` text, `ID_CITY` text",
        )
        .replace("('B01','Area One')", "('001002003','Area One','001002')")
        .replace(
            "('B01','P01','001','002','003')",
            "(NULL,'P01','001','002','003')",
        );
    (sql, xlsx)
}

#[test]
fn null_precinct_cluster_uses_exact_geography_without_changing_routes() {
    let (sql, full) = null_cluster_source();
    let exact = sql.replace("(NULL,'P01'", "('001002003','P01'");
    let options = HistoricalOptions {
        schedule_offset_minutes: Some(480),
        ..reviewed()
    };
    for workbook in [full, defaults_workbook()] {
        let reference = adapt(exact.as_bytes(), &workbook, &options).unwrap();
        let post = post_qualification(sql.as_bytes());
        for source in [&sql, &post] {
            let result = adapt(source.as_bytes(), &workbook, &options).unwrap();
            for sheet in ["areas", "areacontests", "contests", "candidates"] {
                assert_eq!(
                    result.workbook.rows(sheet)[0].cells,
                    reference.workbook.rows(sheet)[0].cells,
                    "{sheet}"
                );
            }
            let area = &result.workbook.rows("areas")[0];
            assert_eq!(area.text("external_id"), Some("barangay:001002003"));
            assert_eq!(
                area.text("annotations.miru:area-station-id"),
                Some("0010020003")
            );
            assert_eq!(
                area.text("annotations.legacy_destination_id"),
                Some("DEST01")
            );
            assert_eq!(
                result.summary.precincts[0].workbook_area_rows,
                reference.summary.precincts[0].workbook_area_rows
            );
        }
    }
}

#[test]
fn null_precinct_cluster_never_replaces_an_explicit_value() {
    let (sql, xlsx) = null_cluster_source();
    let sql = sql + "INSERT INTO `allbgy` VALUES ('B01','Area One',NULL);";
    let explicit = sql.replace("(NULL,'P01'", "('B01','P01'");
    let result = adapt(explicit.as_bytes(), &xlsx, &reviewed()).unwrap();
    assert_eq!(
        result.workbook.rows("areas")[0].text("external_id"),
        Some("barangay:B01")
    );
    let bad_explicit = sql.replace("(NULL,'P01'", "('UNKNOWN','P01'");
    refused_code(
        bad_explicit.as_bytes(),
        &xlsx,
        &reviewed(),
        Code::DanglingReference,
    );
}

#[test]
fn null_precinct_cluster_refuses_missing_ambiguous_or_conflicting_geography() {
    let (sql, full) = null_cluster_source();
    let cases = [
        (
            sql.replace("('001002003','Area One'", "('0010020003','Area One'"),
            Code::DanglingReference,
            "pop row 1 column CLUSTERPOLLCENTER",
        ),
        (
            sql.clone() + "INSERT INTO `allbgy` VALUES ('001002003','Other Area','001002');",
            Code::DuplicateId,
            "allbgy row 2 column ID_BARANGAY",
        ),
        (
            sql.replace("'Area One','001002'", "'Area One','001003'"),
            Code::ConflictingColumns,
            "pop row 1 column CLUSTERPOLLCENTER",
        ),
        (
            sql.replace("`AREANAME` text, `ID_CITY` text", "`AREANAME` text")
                .replace("'Area One','001002'", "'Area One'"),
            Code::MissingField,
            "allbgy row 1 column ID_CITY",
        ),
        (
            sql.replace("'002','003')", "'002','')"),
            Code::MissingField,
            "pop row 1 column BRGY_CODE",
        ),
    ];
    let options = HistoricalOptions {
        schedule_offset_minutes: Some(480),
        ..reviewed()
    };
    for workbook in [full, defaults_workbook()] {
        for (source, code, path) in &cases {
            let problem =
                refused_code(source.as_bytes(), &workbook, &options, *code);
            assert!(problem.path.ends_with(path), "{} != {path}", problem.path);
        }
    }
}

fn post_qualification_route_source() -> (String, Vec<u8>) {
    let (sql, xlsx) = null_cluster_source();
    let sql = post_qualification(sql.as_bytes())
        .replace(
            "`BRGY_CODE` text);",
            "`BRGY_CODE` text, `CLUSTER` text, `GROUPNUMBER` text, `CLUSTEREDPRECINCT` text, `CODE` text);",
        )
        .replace(
            "(NULL,'P01','001','002','003')",
            "(NULL,'P01','001','002','003','17','0017','0017A','0010020030017A')",
        )
        .replace("`TRANS_DEST_ID` text);", "`TRANS_DEST_ID` text, `TYPE` text);")
        .replace(
            "('0010020003','DEST01')",
            "('001002','CCS01','CCS'),('0010020017','00042','OVCS')",
        );
    (sql, xlsx)
}

#[test]
fn post_qualification_cluster_route_keeps_the_exact_station_and_destination() {
    let (sql, full) = post_qualification_route_source();
    let without_suffix = sql.replace("0017A", "0017");
    let options = HistoricalOptions {
        schedule_offset_minutes: Some(480),
        ..reviewed()
    };
    for workbook in [full, defaults_workbook()] {
        for source in [&sql, &without_suffix] {
            let result = adapt(source.as_bytes(), &workbook, &options).unwrap();
            let area = &result.workbook.rows("areas")[0];
            assert_eq!(area.text("external_id"), Some("barangay:001002003"));
            assert_eq!(
                area.text("annotations.miru:area-station-id"),
                Some("0010020017")
            );
            assert_eq!(
                area.text("annotations.legacy_destination_id"),
                Some("00042")
            );
        }
    }
}

#[test]
fn post_qualification_cluster_route_does_not_override_the_legacy_exact_route() {
    let (sql, xlsx) = post_qualification_route_source();
    // Even with a different cluster route in the dump, retain the old exact
    // station and do not require cluster corroboration for it.
    let sql = sql.replace("'17','0017'", "'17','0018'")
        + "INSERT INTO `trans_routes` VALUES ('0010020003','00099','OVCS');";
    let result = adapt(sql.as_bytes(), &xlsx, &reviewed()).unwrap();
    let area = &result.workbook.rows("areas")[0];
    assert_eq!(
        area.text("annotations.miru:area-station-id"),
        Some("0010020003")
    );
    assert_eq!(
        area.text("annotations.legacy_destination_id"),
        Some("00099")
    );
}

#[test]
fn post_qualification_cluster_route_refuses_unproven_or_conflicting_routes() {
    let (sql, xlsx) = post_qualification_route_source();
    let cases = [
        (
            sql.replace(",('0010020017','00042','OVCS')", ""),
            Code::DanglingReference,
            "trans_routes row 1 column TRANS_SOURCE_ID",
        ),
        (
            sql.replace("'00042','OVCS'", "'00042','CCS'"),
            Code::InvalidValue,
            "trans_routes row 2 column TYPE",
        ),
        (
            sql.clone() + "INSERT INTO `trans_routes` VALUES ('0010020017','00043','OVCS');",
            Code::DuplicateId,
            "trans_routes row 3 column TRANS_SOURCE_ID",
        ),
        (
            sql.replace("'17','0017'", "'17','0018'"),
            Code::ConflictingColumns,
            "pop row 1 column GROUPNUMBER",
        ),
        (
            sql.replace("'17','0017'", "'17','+17'"),
            Code::InvalidValue,
            "pop row 1 column GROUPNUMBER",
        ),
        (
            sql.replace("0017A", "0018A"),
            Code::ConflictingColumns,
            "pop row 1 column CLUSTEREDPRECINCT",
        ),
        (
            sql.replace("0017A", "00170A"),
            Code::ConflictingColumns,
            "pop row 1 column CLUSTEREDPRECINCT",
        ),
        (
            sql.replace("0017A", "0017!"),
            Code::ConflictingColumns,
            "pop row 1 column CLUSTEREDPRECINCT",
        ),
        (
            sql.replace("'0010020030017A'", "'0010020040017A'"),
            Code::ConflictingColumns,
            "pop row 1 column CODE",
        ),
        (
            sql.clone()
                + "INSERT INTO `pop` VALUES (NULL,'P01','001','002','003','18','0018','0018A','0010020030018A');"
                + "INSERT INTO `trans_routes` VALUES ('0010020018','00043','OVCS');",
            Code::ConflictingColumns,
            "sheet Areas",
        ),
    ];
    for (source, code, path) in cases {
        let problem = refused_code(source.as_bytes(), &xlsx, &reviewed(), code);
        assert!(problem.path.ends_with(path), "{} != {path}", problem.path);
    }
}

#[test]
fn historical_affiliation_ignores_only_blank_codes() {
    let (sql, xlsx) = fixture();
    let sql = String::from_utf8(sql).unwrap();
    let nomination = "'Example Candidate','C01','S01','PR01'";
    let blank =
        sql.replace(nomination, "'Example Candidate','C01','S01','  \t  '");
    let export = built_export(blank.as_bytes(), &xlsx);
    assert!(export["candidates"][0]["annotations"]
        ["miru:candidate-affiliation-id"]
        .is_null());

    let export = built_export(sql.as_bytes(), &xlsx);
    assert_eq!(
        export["candidates"][0]["annotations"]["miru:candidate-affiliation-id"],
        "PR01"
    );

    for code in ["UNKNOWN", " PR01 "] {
        let unknown = sql.replace(
            nomination,
            &format!("'Example Candidate','C01','S01','{code}'"),
        );
        let problem = refused_code(
            unknown.as_bytes(),
            &xlsx,
            &reviewed(),
            Code::DanglingReference,
        );
        assert!(problem.path.ends_with("candidate row 1 column NOMINATEDBY"));
    }
}

/// meta#15538: a party-list organization is the nominee itself, and the
/// source leaves its NOMINATEDBY explicitly blank. Its candidate row carries
/// the three MIRU affiliation keys present and empty, which MIRU's EML
/// template renders without <Affiliation>; no party is made up. NULL, blank
/// on another contest, resolved codes and unresolved codes are unchanged.
#[test]
fn a_party_list_organization_has_an_explicitly_empty_affiliation() {
    let (sql, xlsx) = fixture();
    let sql = String::from_utf8(sql).unwrap();
    let party_list = sql.replace("'Example Seat'", "'PARTY LIST'");
    let nomination = "'Example Candidate','C01','S01','PR01'";
    let nominated = |source: &str, value: &str| {
        let row = format!("'Example Candidate','C01','S01',{value}");
        source.replace(nomination, &row)
    };
    let affiliation = |export: &Value, key: &str| {
        let key = format!("miru:candidate-affiliation-{key}");
        let annotations = &export["candidates"][0]["annotations"];
        annotations[key.as_str()].clone()
    };
    let keys = ["id", "registered-name", "party"];

    for blank in ["''", "'   '"] {
        let source = nominated(&party_list, blank);
        let export = built_export(source.as_bytes(), &xlsx);
        for key in keys {
            assert_eq!(affiliation(&export, key), json!(""), "{blank} {key}");
        }
    }
    // NULL on the party-list contest, and blank on another contest: no
    // affiliation keys, so a transmission package stays blocked for them.
    for (source, value) in [(&party_list, "NULL"), (&sql, "''")] {
        let source = nominated(source, value);
        let export = built_export(source.as_bytes(), &xlsx);
        for key in keys {
            assert!(affiliation(&export, key).is_null(), "{value} {key}");
        }
    }
    // A resolved code keeps its party, even on the party-list contest.
    let export = built_export(party_list.as_bytes(), &xlsx);
    assert_eq!(affiliation(&export, "id"), json!("PR01"));
    assert_eq!(
        affiliation(&export, "registered-name"),
        json!("Example Party")
    );
    // A code without a party row is still refused.
    let unknown = nominated(&party_list, "'UNKNOWN'");
    let problem = refused_code(
        unknown.as_bytes(),
        &xlsx,
        &reviewed(),
        Code::DanglingReference,
    );
    assert!(problem.path.ends_with("candidate row 1 column NOMINATEDBY"));
}

#[test]
fn historical_affiliation_uses_exact_registered_name_when_short_name_is_missing(
) {
    let (source, xlsx) = fixture();
    let source = String::from_utf8(source).unwrap();
    for (short, display) in [
        ("NULL", "Example Party"),
        ("'  '", "Example Party"),
        ("' EP '", " EP "),
    ] {
        let sql = source.replace(
            "('PR01','EP','Example Party')",
            &format!("('PR01',{short},'Example Party')"),
        );
        let export = built_export(sql.as_bytes(), &xlsx);
        let annotations = &export["candidates"][0]["annotations"];
        assert_eq!(annotations["miru:candidate-affiliation-id"], "PR01");
        assert_eq!(
            annotations["miru:candidate-affiliation-registered-name"],
            "Example Party"
        );
        assert_eq!(annotations["miru:candidate-affiliation-party"], display);
    }

    for registered in ["NULL", "'   '"] {
        let bad = source.replace(
            "('PR01','EP','Example Party')",
            &format!("('PR01',NULL,{registered})"),
        );
        let problem = refused_code(
            bad.as_bytes(),
            &xlsx,
            &reviewed(),
            Code::MissingField,
        );
        assert!(problem.path.ends_with("party_list row 1 column NAME_PARTY"));
    }
}

#[test]
fn outside_seat_candidates_require_explicit_scope_review() {
    let sql = with_second_seat(fixture().0, "('S02','Second Seat',1,'G01')")
        + "INSERT INTO `candidate` VALUES ('0008','Another Example','C02','S02',NULL);";
    let xlsx = fixture().1;
    let mut options = first_seat_only(sql.as_bytes(), &xlsx);
    options.scope = ScopePolicy::RequireCompleteCoverage;
    let refused = adapt(sql.as_bytes(), &xlsx, &options).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::NotApproved);
    assert_eq!(refused.summary.outside_scope_candidates, 1);
}
/// A second, valid contest `C02` with seat `S02`, so a candidate can be valid and
/// still outside the seats an election selects.
fn with_second_seat(sql: Vec<u8>, seat: &str) -> String {
    String::from_utf8(sql).unwrap()
        + &format!(
            "INSERT INTO `seat` VALUES {seat};\nINSERT INTO `contest` VALUES ('C02','Second Seat',2);\n"
        )
}
/// The workbook's only election takes seat row 1 (`S01`) and leaves `S02` out.
fn first_seat_only(sql: &[u8], xlsx: &[u8]) -> HistoricalOptions {
    HistoricalOptions {
        election_mappings: vec![ElectionMapping {
            workbook_row: 2,
            seat_rows: vec![1],
        }],
        ..bound_options(sql, xlsx)
    }
}

fn vice_president_source() -> (String, Vec<u8>) {
    let (sql, xlsx) = fixture();
    let sql = String::from_utf8(sql)
        .unwrap()
        .replace(
            "('S01','Example Seat',1,'G01')",
            "('S01','VICE PRESIDENT',1,'G01')",
        )
        .replace("('C01','Example Seat',1)", "('C01','VICE-PRESIDENT',7)")
        + "INSERT INTO `candidate` VALUES ('0008','Second Example','C01','S01',NULL);";
    (sql, xlsx)
}

#[test]
fn historical_vice_president_alias_preserves_candidate_placement_and_labels() {
    let (sql, xlsx) = vice_president_source();
    let export = built_export(sql.as_bytes(), &xlsx);
    let exact =
        sql.replace("('C01','VICE-PRESIDENT',7)", "('C01','VICE PRESIDENT',7)");
    let exact_export = built_export(exact.as_bytes(), &xlsx);
    let post = post_qualification(sql.as_bytes());
    let post_export = built_export(post.as_bytes(), &xlsx);
    for section in ["contests", "candidates", "area_contests"] {
        assert_eq!(export[section], exact_export[section], "{section}");
        assert_eq!(post_export[section], exact_export[section], "{section}");
    }

    let contest = &export["contests"][0];
    assert_eq!(localized(contest, "en", "name"), "VICE PRESIDENT");
    assert_eq!(
        contest["annotations"]["miru:contest-name"],
        "VICE PRESIDENT"
    );
    assert_eq!(contest["presentation"]["sort_order"], 7);
    let candidates = export["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    for (candidate, (id, name)) in candidates
        .iter()
        .zip([("0007", "Example Candidate"), ("0008", "Second Example")])
    {
        assert_eq!(candidate["contest_id"], contest["id"]);
        assert_eq!(candidate["annotations"]["miru:candidate-id"], id);
        assert_eq!(localized(candidate, "en", "name"), name);
    }
}

#[test]
fn historical_vice_president_alias_does_not_override_an_exact_contest() {
    let (sql, xlsx) = vice_president_source();
    let sql = sql + "INSERT INTO `contest` VALUES ('C02','VICE PRESIDENT',9);";
    let problem = refused_code(
        sql.as_bytes(),
        &xlsx,
        &reviewed(),
        Code::ConflictingColumns,
    );
    assert_eq!(problem.details["contest"], "C01");
    assert_eq!(problem.details["seatContest"], "C02");

    let exact = sql.replace("'C01','S01'", "'C02','S01'");
    let export = built_export(exact.as_bytes(), &xlsx);
    assert_eq!(export["contests"][0]["presentation"]["sort_order"], 9);
    assert_eq!(export["candidates"].as_array().unwrap().len(), 2);
}

#[test]
fn historical_vice_president_alias_does_not_accept_ambiguous_or_other_names() {
    let (sql, xlsx) = vice_president_source();
    let duplicate = sql.clone()
        + "INSERT INTO `contest` VALUES ('C02','VICE-PRESIDENT',9);";
    let problem = refused_code(
        duplicate.as_bytes(),
        &xlsx,
        &reviewed(),
        Code::DuplicateId,
    );
    assert!(problem.path.ends_with("contest row 2 column POSTNAME"));

    for (seat, contest) in [
        ("PRESIDENT ELECT", "PRESIDENT-ELECT"),
        ("VICE-PRESIDENT", "VICE PRESIDENT"),
        ("Vice President", "VICE-PRESIDENT"),
    ] {
        let sql = sql
            .replace(
                "('S01','VICE PRESIDENT',1,'G01')",
                &format!("('S01','{seat}',1,'G01')"),
            )
            .replace(
                "('C01','VICE-PRESIDENT',7)",
                &format!("('C01','{contest}',7)"),
            );
        let problem = refused_code(
            sql.as_bytes(),
            &xlsx,
            &reviewed(),
            Code::DanglingReference,
        );
        assert!(problem.path.ends_with("seat row 1 column CONTEST"));
        assert_eq!(problem.details["reference"], seat);
    }
}

#[test]
fn a_valid_unselected_contest_is_excluded_and_counted_under_configured_seats_only(
) {
    let sql = with_second_seat(fixture().0, "('S02','Second Seat',1,'G01')")
        + "INSERT INTO `candidate` VALUES ('0008','Outside Example','C02','S02',NULL);";
    let xlsx = fixture().1;
    let adapted = adapt(
        sql.as_bytes(),
        &xlsx,
        &first_seat_only(sql.as_bytes(), &xlsx),
    )
    .unwrap();
    assert_eq!(adapted.summary.selected_candidates, 1);
    assert_eq!(adapted.summary.outside_scope_candidates, 1);
    let candidates = adapted.workbook.rows("candidates");
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].text("annotations.miru:candidate-id"),
        Some("0007")
    );
    assert_eq!(adapted.summary.generated_rows["Contests"], 1);
}
#[test]
fn every_candidate_reference_is_checked_against_the_whole_source_before_scope_filtering(
) {
    struct Case {
        name: &'static str,
        candidate: &'static str,
        second_seat: &'static str,
        code: Code,
        column: &'static str,
        offending: &'static str,
    }
    let cases = [
        Case {
            name: "missing contest",
            candidate: "('0008','Dangling Example','C99','S01',NULL)",
            second_seat: "('S02','Second Seat',1,'G01')",
            code: Code::DanglingReference,
            column: "candidate row 2 column POST_CODE",
            offending: "C99",
        },
        Case {
            name: "missing seat",
            candidate: "('0008','Dangling Example','C01','S99',NULL)",
            second_seat: "('S02','Second Seat',1,'G01')",
            code: Code::DanglingReference,
            column: "candidate row 2 column DISTRICTCODE",
            offending: "S99",
        },
        Case {
            name: "seat of another contest",
            candidate: "('0008','Mismatched Example','C01','S02',NULL)",
            second_seat: "('S02','Second Seat',1,'G01')",
            code: Code::ConflictingColumns,
            column: "candidate row 2 column DISTRICTCODE",
            offending: "S02",
        },
        Case {
            name: "contest of another seat",
            candidate: "('0008','Mismatched Example','C02','S01',NULL)",
            second_seat: "('S02','Second Seat',1,'G01')",
            code: Code::ConflictingColumns,
            column: "candidate row 2 column DISTRICTCODE",
            offending: "S01",
        },
        Case {
            name: "seat naming no contest",
            candidate: "('0008','Unresolved Example','C02','S02',NULL)",
            second_seat: "('S02','Unknown Seat',1,'G01')",
            code: Code::DanglingReference,
            column: "seat row 2 column CONTEST",
            offending: "Unknown Seat",
        },
    ];
    for case in cases {
        let sql = with_second_seat(fixture().0, case.second_seat)
            + &format!("INSERT INTO `candidate` VALUES {};", case.candidate);
        let xlsx = fixture().1;
        // Every scope: the narrowest selection, every seat, and complete coverage.
        let mut complete = reviewed();
        complete.scope = ScopePolicy::RequireCompleteCoverage;
        for options in
            [first_seat_only(sql.as_bytes(), &xlsx), reviewed(), complete]
        {
            let rejected = adapt(sql.as_bytes(), &xlsx, &options).unwrap_err();
            let problem = &rejected.report.problems[0];
            assert_eq!(problem.code, case.code, "{}", case.name);
            assert!(
                problem.path.ends_with(case.column),
                "{}: {}",
                case.name,
                problem.path
            );
            assert!(
                problem.message.contains(case.offending),
                "{}: {}",
                case.name,
                problem.message
            );
            assert_eq!(
                problem.details.get("reference").map(String::as_str),
                Some(case.offending),
                "{}",
                case.name
            );
            assert_eq!(rejected.summary.outside_scope_candidates, 0);
            assert!(rejected.summary.generated_rows.is_empty());
            assert!(!format!("{:?}", rejected.report).contains("Example"));
        }
    }
}
#[test]
fn a_null_code_on_either_side_of_a_candidate_reference_is_refused_where_it_is()
{
    let (source, xlsx) = fixture();
    let source = String::from_utf8(source).unwrap();
    for (from, to, path) in [
        (
            "('C01','Example Seat',1)",
            "(NULL,'Example Seat',1)",
            "contest row 1 column POSTCODE",
        ),
        (
            "'Example Candidate','C01','S01'",
            "'Example Candidate',NULL,'S01'",
            "candidate row 1 column POST_CODE",
        ),
        (
            "'Example Candidate','C01','S01'",
            "'Example Candidate','C01',NULL",
            "candidate row 1 column DISTRICTCODE",
        ),
        (
            "('S01','Example Seat',1,'G01')",
            "('S01',NULL,1,'G01')",
            "seat row 1 column CONTEST",
        ),
    ] {
        assert!(source.contains(from), "fixture replacement {from}");
        let modified = source.replace(from, to);
        let problem = refused_code(
            modified.as_bytes(),
            &xlsx,
            &reviewed(),
            Code::MissingField,
        );
        assert!(problem.path.ends_with(path), "{path}: {}", problem.path);
    }
}
#[test]
fn malformed_sql_reports_hashes_and_location_without_any_workbook_read() {
    let refused = adapt(
        b"SELECT 'private-record' INTO OUTFILE '/tmp/data';",
        b"invalid",
        &reviewed(),
    )
    .unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::Unreadable);
    assert_eq!(refused.summary.sql_sha256.len(), 64);
    assert!(!refused.report.problems[0]
        .message
        .contains("private-record"));
}

#[test]
fn repeated_posts_with_distinct_aliases_require_associations_instead_of_discarding_contexts(
) {
    let (sql, xlsx) = fixture();
    let workbook = read_xlsx(&xlsx).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    let elections = sheets.iter_mut().find(|s| s.key == "elections").unwrap();
    let mut duplicate = elections.rows[0].clone();
    duplicate.number = 3;
    set(&mut duplicate, "alias", json!("e2"));
    elections.rows.push(duplicate);
    let xlsx = write_xlsx(&Workbook::new(sheets).unwrap()).unwrap();
    let refused = adapt(&sql, &xlsx, &reviewed()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::NotApproved);
    assert_eq!(refused.summary.election_contexts.len(), 2);
    let mut options = reviewed();
    options.source_digests = Some(SourceDigests {
        sql_sha256: refused.summary.sql_sha256,
        workbook_sha256: refused.summary.workbook_sha256,
    });
    options.election_mappings = vec![
        ElectionMapping {
            workbook_row: 2,
            seat_rows: vec![1],
        },
        ElectionMapping {
            workbook_row: 3,
            seat_rows: vec![1],
        },
    ];
    let accepted = adapt(&sql, &xlsx, &options).unwrap();
    assert_eq!(accepted.workbook.rows("elections").len(), 2);
    assert_eq!(accepted.workbook.rows("contests").len(), 2);
    assert_eq!(accepted.workbook.rows("candidates").len(), 2);
    assert_eq!(accepted.workbook.rows("scheduledevents").len(), 2);
    assert!(accepted
        .workbook
        .rows("scheduledevents")
        .iter()
        .all(|r| r.text("election.external_id").unwrap().ends_with(":e1")));
}

#[test]
fn timezone_less_dates_require_an_explicit_reviewed_offset() {
    let (sql, xlsx) = fixture();
    let workbook = read_xlsx(&xlsx).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    let schedule = sheets
        .iter_mut()
        .find(|s| s.key == "scheduledevents")
        .unwrap();
    for row in &mut schedule.rows {
        set(row, "date", json!("2027-01-01 10:00:00"));
    }
    let xlsx = write_xlsx(&Workbook::new(sheets).unwrap()).unwrap();
    let refused = adapt(&sql, &xlsx, &reviewed()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::NotApproved);
    assert!(refused.report.problems[0].path.contains("column date"));
    let mut options = reviewed();
    options.schedule_offset_minutes = Some(480);
    let accepted = adapt(&sql, &xlsx, &options).unwrap();
    assert_eq!(
        accepted.workbook.rows("scheduledevents")[0].text("scheduled_datetime"),
        Some("2027-01-01T10:00:00+08:00")
    );
}

#[test]
fn reviewed_associations_cannot_be_reused_after_source_bytes_change() {
    let (sql, xlsx) = fixture();
    let mut options = reviewed();
    options.election_mappings = vec![ElectionMapping {
        workbook_row: 2,
        seat_rows: vec![1],
    }];
    options.source_digests = Some(SourceDigests {
        sql_sha256: format!("{:x}", Sha256::digest(&sql)),
        workbook_sha256: format!("{:x}", Sha256::digest(&xlsx)),
    });
    assert!(adapt(&sql, &xlsx, &options).is_ok());
    let changed = [
        sql.as_slice(),
        b"
-- source changed
",
    ]
    .concat();
    let refused = adapt(&changed, &xlsx, &options).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::IntegrityMismatch);
}

#[test]
fn partial_associations_cannot_drop_an_election_context() {
    let (sql, xlsx) = fixture();
    let mut options = reviewed();
    options.election_mappings = vec![ElectionMapping {
        workbook_row: 999,
        seat_rows: vec![1],
    }];
    options.source_digests = Some(SourceDigests {
        sql_sha256: format!("{:x}", Sha256::digest(&sql)),
        workbook_sha256: format!("{:x}", Sha256::digest(&xlsx)),
    });
    let refused = adapt(&sql, &xlsx, &options).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::InvalidValue);
}

#[test]
fn explicit_area_associations_are_hash_bound_and_preserve_the_workbook_row() {
    let (sql, xlsx) = fixture();
    let workbook = read_xlsx(&xlsx).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    set(
        &mut sheets.iter_mut().find(|s| s.key == "areas").unwrap().rows[0],
        "name",
        json!("Reviewed area label"),
    );
    let xlsx = write_xlsx(&Workbook::new(sheets).unwrap()).unwrap();
    let mut options = reviewed();
    let rejected = adapt(&sql, &xlsx, &options).unwrap_err();
    assert_eq!(rejected.report.problems[0].code, Code::DanglingReference);
    options.source_digests = Some(SourceDigests {
        sql_sha256: format!("{:x}", Sha256::digest(&sql)),
        workbook_sha256: format!("{:x}", Sha256::digest(&xlsx)),
    });
    options.area_mappings = vec![AreaMapping {
        workbook_row: 2,
        precinct_rows: vec![1],
    }];
    let adapted = adapt(&sql, &xlsx, &options).unwrap();
    assert_eq!(
        adapted.workbook.rows("areas")[0].text("name"),
        Some("Reviewed area label")
    );
    assert_eq!(adapted.workbook.rows("areacontests").len(), 1);
    options.source_digests = None;
    assert_eq!(
        adapt(&sql, &xlsx, &options).unwrap_err().report.problems[0].code,
        Code::NotApproved
    );
}

#[test]
fn incomplete_post_coverage_requires_an_explicit_bound_exclusion() {
    let (mut sql, xlsx) = fixture();
    sql.extend_from_slice(
        b"INSERT INTO `polling_centers` VALUES ('P02','Unconfigured post');",
    );
    let mut options = reviewed();
    assert_eq!(
        adapt(&sql, &xlsx, &options).unwrap_err().report.problems[0].code,
        Code::BallotCoverage
    );
    options.post_coverage = PostCoverage::WorkbookPostsOnly;
    options.source_digests = Some(SourceDigests {
        sql_sha256: format!("{:x}", Sha256::digest(&sql)),
        workbook_sha256: format!("{:x}", Sha256::digest(&xlsx)),
    });
    let accepted = adapt(&sql, &xlsx, &options).unwrap();
    assert_eq!(accepted.summary.excluded_polling_centers, 1);
    assert_eq!(accepted.summary.generated_rows["Elections"], 1);
}

#[test]
fn precincts_without_workbook_areas_are_counted_only_after_explicit_exclusion()
{
    let (mut sql, xlsx) = fixture();
    sql.extend_from_slice(b"INSERT INTO `allbgy` VALUES ('B02','Missing supplemental area'); INSERT INTO `trans_route` VALUES ('0010020004','DEST02'); INSERT INTO `pop` VALUES ('B02','P01','001','002','004');");
    let mut options = reviewed();
    assert_eq!(
        adapt(&sql, &xlsx, &options).unwrap_err().report.problems[0].code,
        Code::DanglingReference
    );
    options.precinct_coverage = PostCoverage::WorkbookPostsOnly;
    options.source_digests = Some(SourceDigests {
        sql_sha256: format!("{:x}", Sha256::digest(&sql)),
        workbook_sha256: format!("{:x}", Sha256::digest(&xlsx)),
    });
    let adapted = adapt(&sql, &xlsx, &options).unwrap();
    assert_eq!(adapted.summary.excluded_precinct_rows, 1);
    assert_eq!(adapted.summary.generated_rows["Areas"], 1);
}

#[test]
fn unresolved_affiliations_require_review_and_never_gain_invented_party_names()
{
    let (sql, xlsx) = fixture();
    let sql = String::from_utf8(sql)
        .unwrap()
        .replace("'S01','PR01'", "'S01','UNRESOLVED'");
    let mut options = reviewed();
    assert_eq!(
        adapt(sql.as_bytes(), &xlsx, &options)
            .unwrap_err()
            .report
            .problems[0]
            .code,
        Code::DanglingReference
    );
    options.affiliation = AffiliationPolicy::PreserveUnresolvedCode;
    options.source_digests = Some(SourceDigests {
        sql_sha256: format!("{:x}", Sha256::digest(sql.as_bytes())),
        workbook_sha256: format!("{:x}", Sha256::digest(&xlsx)),
    });
    let accepted = adapt(sql.as_bytes(), &xlsx, &options).unwrap();
    assert_eq!(accepted.summary.unresolved_affiliations, 1);
    let candidate = &accepted.workbook.rows("candidates")[0];
    assert_eq!(
        candidate.text("annotations.miru:candidate-affiliation-id"),
        Some("UNRESOLVED")
    );
    assert!(candidate
        .get("annotations.miru:candidate-affiliation-registered-name")
        .is_none());
}

#[test]
fn multiple_centers_cannot_silently_share_one_schedule_alias() {
    let (mut sql, xlsx) = fixture();
    sql.extend_from_slice(
        b"INSERT INTO `polling_centers` VALUES ('P02','Post One');",
    );
    let refused = adapt(&sql, &xlsx, &reviewed()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::NotApproved);
    assert!(refused.report.problems[0]
        .message
        .contains("multiple SQL centers"));
}

fn changed_workbook(
    bytes: &[u8],
    change: impl FnOnce(&mut Vec<Sheet>),
) -> Vec<u8> {
    let mut sheets = read_xlsx(bytes).unwrap().sheets().to_vec();
    change(&mut sheets);
    for sheet in &mut sheets {
        if !sheet.rows.is_empty() {
            let mut headers = Vec::new();
            for row in &sheet.rows {
                for (name, _) in &row.cells {
                    if !headers.contains(name) {
                        headers.push(name.clone());
                    }
                }
            }
            sheet.headers = headers;
        }
    }
    write_xlsx(&Workbook::new(sheets).unwrap()).unwrap()
}
fn bound_options(sql: &[u8], xlsx: &[u8]) -> HistoricalOptions {
    HistoricalOptions {
        source_digests: Some(SourceDigests {
            sql_sha256: format!("{:x}", Sha256::digest(sql)),
            workbook_sha256: format!("{:x}", Sha256::digest(xlsx)),
        }),
        ..reviewed()
    }
}
fn refused_code(
    sql: &[u8],
    xlsx: &[u8],
    options: &HistoricalOptions,
    code: Code,
) -> Problem {
    let rejected = adapt(sql, xlsx, options).unwrap_err();
    assert_eq!(rejected.report.problems[0].code, code);
    assert!(rejected.summary.generated_rows.is_empty());
    rejected.report.problems[0].clone()
}
#[test]
fn strict_json_decisions_roundtrip_all_reviewed_policy_and_association_fields()
{
    let defaults: HistoricalOptions =
        serde_json::from_value(json!({})).unwrap();
    assert_eq!(defaults.ballot, BallotPolicy::RequireReview);
    assert_eq!(defaults.census, CensusPolicy::RequireReviewedMapping);
    let source = json!({"census":"configuration-only","ballot":"seat-plurality-at-large","scope":"configured-seats-only","postCoverage":"workbook-posts-only","precinctCoverage":"workbook-posts-only","affiliation":"preserve-unresolved-code","scheduleOffsetMinutes":480,"sourceDigests":{"sqlSha256":"a","workbookSha256":"b"},"electionMappings":[{"workbookRow":2,"seatRows":[1]}],"areaMappings":[{"workbookRow":2,"precinctRows":[1]}]});
    let options: HistoricalOptions =
        serde_json::from_value(source.clone()).unwrap();
    assert_eq!(serde_json::to_value(options).unwrap(), source);
    for bad in [
        json!({"automaticEligibility":true}),
        json!({"census":"guess"}),
        json!({"sourceDigests":{"sqlSha256":"a","workbookSha256":"b","extra":1}}),
        json!({"electionMappings":[{"workbookRow":2,"seatRows":[1],"guess":true}]}),
        json!({"areaMappings":[{"workbookRow":2,"precinctRows":[1],"guess":true}]}),
    ] {
        assert!(serde_json::from_value::<HistoricalOptions>(bad).is_err());
    }
}
#[test]
fn missing_schema_lookups_and_required_source_values_are_refused_with_field_origins(
) {
    let (source, xlsx) = fixture();
    let source = String::from_utf8(source).unwrap();
    for (from, to, code) in [
        (
            "CREATE TABLE `allprov` (`ID` text);\n",
            "",
            Code::MissingField,
        ),
        ("`CAND_CODE` text", "`renamed` text", Code::MissingField),
        (
            "'0007','Example Candidate'",
            "'0007',NULL",
            Code::MissingField,
        ),
        (
            "'B01','P01','001'",
            "'missing','P01','001'",
            Code::DanglingReference,
        ),
        (
            "('001002','City One')",
            "('other','City One')",
            Code::DanglingReference,
        ),
        (
            "('0010020003','DEST01')",
            "('other','DEST01')",
            Code::DanglingReference,
        ),
        ("('G01')", "('other')", Code::DanglingReference),
        (
            "('C01','Example Seat',1)",
            "('C01','Other Seat',1)",
            Code::DanglingReference,
        ),
        (
            "'Example Seat',1,'G01'",
            "'Example Seat',0,'G01'",
            Code::InvalidValue,
        ),
        (
            "'Example Seat',1,'G01'",
            "'Example Seat','many','G01'",
            Code::InvalidValue,
        ),
        (
            "'Example Seat',1);",
            "'Example Seat','first');",
            Code::InvalidValue,
        ),
    ] {
        assert!(source.contains(from), "fixture replacement {from}");
        let modified = source.replace(from, to);
        let problem =
            refused_code(modified.as_bytes(), &xlsx, &reviewed(), code);
        assert!(!problem.message.contains("missing"));
    }
    let extra = format!("{source} CREATE TABLE unknown_table (id int);");
    refused_code(extra.as_bytes(), &xlsx, &reviewed(), Code::InvalidValue);
    let duplicate=format!("{source} INSERT INTO candidate VALUES ('0007','Other','C01','S01',NULL);");
    refused_code(duplicate.as_bytes(), &xlsx, &reviewed(), Code::DuplicateId);
    let mut unreviewed = reviewed();
    unreviewed.ballot = BallotPolicy::RequireReview;
    refused_code(source.as_bytes(), &xlsx, &unreviewed, Code::NotApproved);
}
#[test]
fn declared_primary_and_unique_keys_are_validated_before_any_mapping() {
    let (source, xlsx) = fixture();
    let source = String::from_utf8(source).unwrap();
    for (definition, tail, code) in [
        ("`ID` text, PRIMARY KEY (`absent`)", "", Code::MissingField),
        ("`ID` text, UNIQUE KEY u (`absent`)", "", Code::MissingField),
        (
            "`ID` text, PRIMARY KEY (`ID`)",
            "INSERT INTO allprov VALUES (NULL);",
            Code::MissingField,
        ),
        (
            "`ID` text, UNIQUE KEY u (`ID`)",
            "INSERT INTO allprov VALUES ('1'),('1');",
            Code::DuplicateId,
        ),
    ] {
        let sql = source.replace(
            "CREATE TABLE `allprov` (`ID` text)",
            &format!("CREATE TABLE `allprov` ({definition})"),
        ) + tail;
        refused_code(sql.as_bytes(), &xlsx, &reviewed(), code);
    }
    let sql = source.replace(
        "CREATE TABLE `allprov` (`ID` text)",
        "CREATE TABLE `allprov` (`ID` text, UNIQUE KEY u (`ID`))",
    ) + "INSERT INTO allprov VALUES (NULL),(NULL),('1');";
    let adapted = adapt(sql.as_bytes(), &xlsx, &reviewed()).unwrap();
    assert_eq!(adapted.summary.source_rows["allprov"], 3);
}
#[test]
fn source_charsets_and_nullable_affiliations_preserve_text_without_invention() {
    let (source, xlsx) = fixture();
    let source = String::from_utf8(source).unwrap();
    let marker = "__BYTES__";
    let sql = source
        .replace("'Example Candidate'", &format!("'{marker}'"))
        .replace(
            "`NOMINATEDBY` text);",
            "`NOMINATEDBY` text) CHARSET=latin1;",
        )
        .replace("'S01','PR01'", "'S01',NULL");
    let start = sql.find(marker).unwrap();
    let mut sql = sql.into_bytes();
    sql.splice(start..start + marker.len(), [0x80, 0xe9]);
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    assert_eq!(
        adapted.workbook.rows("candidates")[0]
            .text("presentation.i18n.en.name"),
        Some("€é")
    );
    assert!(adapted.workbook.rows("candidates")[0]
        .get("annotations.miru:candidate-affiliation-id")
        .is_none());
    let unsupported = source
        .replace("`NOMINATEDBY` text);", "`NOMINATEDBY` text) CHARSET=ucs2;");
    refused_code(
        unsupported.as_bytes(),
        &xlsx,
        &reviewed(),
        Code::InvalidValue,
    );
    let invalid = sql
        .windows(b"CHARSET=latin1".len())
        .position(|p| p == b"CHARSET=latin1")
        .unwrap();
    sql.splice(
        invalid..invalid + b"CHARSET=latin1".len(),
        b"CHARSET=utf8mb4".iter().copied(),
    );
    refused_code(&sql, &xlsx, &reviewed(), Code::InvalidValue);
    let override_sql = source
        .replace(
            "`NAMEONBALLOT` text",
            "`NAMEONBALLOT` text CHARACTER SET utf8mb4",
        )
        .replace(
            "`NOMINATEDBY` text);",
            "`NOMINATEDBY` text) CHARSET=latin1;",
        )
        .replace("Example Candidate", "Résumé");
    assert_eq!(
        adapt(override_sql.as_bytes(), &xlsx, &reviewed())
            .unwrap()
            .workbook
            .rows("candidates")[0]
            .text("presentation.i18n.en.name"),
        Some("Résumé")
    );
}
/// mysqldump converts every value to its connection charset (`SET NAMES`), so
/// a latin1 column arrives as UTF-8 in a default dump. Reading it by the
/// column's declared charset turned `PEÑA` into `PEÃ‘A` without any warning.
#[test]
fn mysqldump_text_is_read_in_the_connection_charset_not_the_column_charset() {
    let (source, xlsx) = fixture();
    let source = String::from_utf8(source).unwrap();
    let name = |sql: &[u8]| {
        adapt(sql, &xlsx, &reviewed())
            .unwrap()
            .workbook
            .rows("candidates")[0]
            .text("presentation.i18n.en.name")
            .map(str::to_owned)
    };
    // Default mysqldump: UTF-8 bytes, latin1 column.
    let utf8_dump = format!(
        "/*!50503 SET NAMES utf8mb4 */;\n{}",
        source
            .replace(
                "`NAMEONBALLOT` text",
                "`NAMEONBALLOT` varchar(50) CHARACTER SET latin1"
            )
            .replace("Example Candidate", "PEÑA, JOSÉ")
    );
    assert_eq!(name(utf8_dump.as_bytes()).as_deref(), Some("PEÑA, JOSÉ"));
    // --default-character-set=latin1: latin1 bytes, utf8mb4 column.
    let latin1_dump = format!(
        "/*!40101 SET NAMES latin1 */;\n{}",
        source
            .replace(
                "`NAMEONBALLOT` text",
                "`NAMEONBALLOT` varchar(50) CHARACTER SET utf8mb4"
            )
            .replace("Example Candidate", "__NAME__")
    );
    let at = latin1_dump.find("__NAME__").unwrap();
    let mut latin1_dump = latin1_dump.into_bytes();
    latin1_dump.splice(at..at + 8, b"PE\xd1A".iter().copied());
    assert_eq!(name(&latin1_dump).as_deref(), Some("PEÑA"));
    // Bytes that are not valid in the connection charset are still refused.
    let mut invalid = format!("SET NAMES utf8mb4;\n{source}").into_bytes();
    let at = invalid
        .windows(b"Example Candidate".len())
        .position(|w| w == b"Example Candidate")
        .unwrap();
    invalid.splice(at..at + 7, [0xff]);
    refused_code(&invalid, &xlsx, &reviewed(), Code::InvalidValue);
}
/// mysqldump writes `?` for every character its connection charset cannot
/// hold, so a `?` in a column wider than that charset may be a lost letter.
fn narrowed_dump(
    source: &[u8],
    names: &str,
    column: &str,
    name: &str,
) -> Vec<u8> {
    format!(
        "/*!40101 SET NAMES {names} */;\n{}",
        String::from_utf8(source.to_vec())
            .unwrap()
            .replace(
                "`NAMEONBALLOT` text",
                &format!("`NAMEONBALLOT` varchar(50) CHARACTER SET {column}")
            )
            .replace("Example Candidate", name)
    )
    .into_bytes()
}
#[test]
fn characters_the_connection_charset_replaced_are_refused_until_reviewed() {
    let (source, xlsx) = fixture();
    let lossy = narrowed_dump(&source, "latin1", "utf8mb4", "PE?A");
    let refused = refused_code(&lossy, &xlsx, &reviewed(), Code::NotApproved);
    assert!(
        refused.path.contains("table candidate row 1"),
        "{}",
        refused.path
    );
    assert!(refused.path.contains("NAMEONBALLOT"), "{}", refused.path);
    assert!(refused.message.contains("latin1"), "{}", refused.message);
    assert!(refused.message.contains("utf8mb4"), "{}", refused.message);

    // Accepting the loss is a reviewed decision bound to these exact files.
    let mut options = reviewed();
    options.connection_charset =
        ConnectionCharsetPolicy::AcceptReplacedCharacters;
    let unbound = refused_code(&lossy, &xlsx, &options, Code::NotApproved);
    assert!(unbound.path.contains("sourceDigests"), "{}", unbound.path);
    let options = HistoricalOptions {
        connection_charset: ConnectionCharsetPolicy::AcceptReplacedCharacters,
        ..bound_options(&lossy, &xlsx)
    };
    let accepted = adapt(&lossy, &xlsx, &options).unwrap();
    assert_eq!(
        accepted.workbook.rows("candidates")[0]
            .text("presentation.i18n.en.name"),
        Some("PE?A")
    );
}
#[test]
fn a_question_mark_is_only_suspect_where_the_connection_charset_was_narrower() {
    let (source, xlsx) = fixture();
    let name = |sql: &[u8]| {
        adapt(sql, &xlsx, &reviewed())
            .unwrap()
            .workbook
            .rows("candidates")[0]
            .text("presentation.i18n.en.name")
            .map(str::to_owned)
    };
    // Narrower connection, but nothing was replaced.
    let clean = narrowed_dump(&source, "latin1", "utf8mb4", "PENA");
    assert_eq!(name(&clean).as_deref(), Some("PENA"));
    // A connection at least as wide as the column loses nothing.
    for (names, column) in [
        ("utf8mb4", "latin1"),
        ("utf8mb4", "utf8mb4"),
        ("latin1", "latin1"),
    ] {
        let dump = narrowed_dump(&source, names, column, "WHO?");
        assert_eq!(
            name(&dump).as_deref(),
            Some("WHO?"),
            "{names} into {column}"
        );
    }
    // utf8mb3 cannot hold what utf8mb4 can.
    let narrower = narrowed_dump(&source, "utf8mb3", "utf8mb4", "WHO?");
    refused_code(&narrower, &xlsx, &reviewed(), Code::NotApproved);
    // Binary columns are never converted: a `?` byte in a picture is data.
    let picture = String::from_utf8(clean)
        .unwrap()
        .replace(
            "`NAMEONBALLOT` varchar",
            "`PHOTO` longblob, `NAMEONBALLOT` varchar",
        )
        .replace("'PENA'", "_binary 'GIF?', 'PENA'");
    assert_eq!(name(picture.as_bytes()).as_deref(), Some("PENA"));
}
#[test]
fn the_connection_charset_decision_keeps_earlier_decisions_unchanged() {
    let earlier = serde_json::to_value(reviewed()).unwrap();
    assert!(earlier.get("connectionCharset").is_none(), "{earlier}");
    let source = json!({"connectionCharset":"accept-replaced-characters"});
    let options: HistoricalOptions =
        serde_json::from_value(source.clone()).unwrap();
    assert_eq!(
        options.connection_charset,
        ConnectionCharsetPolicy::AcceptReplacedCharacters
    );
    assert_eq!(
        serde_json::to_value(options).unwrap()["connectionCharset"],
        source["connectionCharset"]
    );
    assert!(serde_json::from_value::<HistoricalOptions>(
        json!({"connectionCharset":"guess"})
    )
    .is_err());
}
#[test]
fn missing_and_ambiguous_workbook_metadata_is_not_silently_filled_in() {
    let (sql, xlsx) = fixture();
    for (sheet, column) in [
        ("electionevent", "annotations.miru_election_event_id"),
        ("elections", "alias"),
        ("elections", "election_post"),
        ("areas", "name"),
    ] {
        let changed = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            set(&mut target.rows[0], column, json!(""));
        });
        refused_code(&sql, &changed, &reviewed(), Code::MissingField);
    }
    for sheet in ["electionevent", "elections", "areas"] {
        let changed = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            let mut extra = target.rows[0].clone();
            extra.number += 1;
            target.rows.push(extra);
        });
        refused_code(
            &sql,
            &changed,
            &reviewed(),
            if sheet == "electionevent" {
                Code::InvalidValue
            } else {
                Code::DuplicateId
            },
        );
    }
    let unknown =
        changed_workbook(&xlsx, |s| s.push(rows_sheet("Unexpected", vec![])));
    refused_code(&sql, &unknown, &reviewed(), Code::InvalidValue);
    let no_event =
        changed_workbook(&xlsx, |s| s.retain(|s| s.key != "electionevent"));
    refused_code(&sql, &no_event, &reviewed(), Code::InvalidValue);
    let missing_context = changed_workbook(&xlsx, |s| {
        let target = s.iter_mut().find(|s| s.key == "elections").unwrap();
        let mut extra = target.rows[0].clone();
        extra.number = 3;
        set(&mut extra, "alias", json!("unused"));
        set(&mut extra, "election_post", json!("Unused post"));
        target.rows.push(extra)
    });
    refused_code(&sql, &missing_context, &reviewed(), Code::BallotCoverage);
}
#[test]
fn association_rows_must_be_present_unique_complete_and_hash_bound() {
    let (sql, xlsx) = fixture();
    for (rows, code) in [
        (vec![], Code::InvalidValue),
        (vec![0], Code::InvalidValue),
        (vec![2], Code::InvalidValue),
        (vec![1, 1], Code::InvalidValue),
    ] {
        let mut options = bound_options(&sql, &xlsx);
        options.election_mappings = vec![ElectionMapping {
            workbook_row: 2,
            seat_rows: rows,
        }];
        refused_code(&sql, &xlsx, &options, code);
    }
    let mut options = bound_options(&sql, &xlsx);
    options.election_mappings = vec![
        ElectionMapping {
            workbook_row: 2,
            seat_rows: vec![1]
        };
        2
    ];
    refused_code(&sql, &xlsx, &options, Code::DuplicateId);
    let repeated = changed_workbook(&xlsx, |s| {
        let target = s.iter_mut().find(|s| s.key == "elections").unwrap();
        let mut extra = target.rows[0].clone();
        extra.number = 3;
        set(&mut extra, "alias", json!("e2"));
        target.rows.push(extra)
    });
    let mut options = bound_options(&sql, &repeated);
    options.election_mappings = vec![ElectionMapping {
        workbook_row: 2,
        seat_rows: vec![1],
    }];
    refused_code(&sql, &repeated, &options, Code::BallotCoverage);
    for (row, precincts) in [
        (999, vec![1]),
        (2, vec![]),
        (2, vec![0]),
        (2, vec![2]),
        (2, vec![1, 1]),
    ] {
        let mut options = bound_options(&sql, &xlsx);
        options.area_mappings = vec![AreaMapping {
            workbook_row: row,
            precinct_rows: precincts,
        }];
        refused_code(&sql, &xlsx, &options, Code::InvalidValue);
    }
}
#[test]
fn exclusions_and_municipality_area_names_reconcile_without_losing_contexts() {
    let (sql, xlsx) = fixture();
    let source = String::from_utf8(sql).unwrap();
    let changed_sql =
        source.replace("('B01','Area One')", "('B01','Post One')");
    let changed = changed_workbook(&xlsx, |s| {
        set(
            &mut s.iter_mut().find(|s| s.key == "areas").unwrap().rows[0],
            "name",
            json!("City One"),
        )
    });
    let adapted = adapt(changed_sql.as_bytes(), &changed, &reviewed()).unwrap();
    assert_eq!(adapted.summary.precincts[0].workbook_area_rows, [2]);
    assert_eq!(
        adapted.workbook.rows("areas")[0].text("name"),
        Some("City One")
    );
    let extra=format!("{source} INSERT INTO polling_centers VALUES ('P02','Unused post'); INSERT INTO pop VALUES ('B01','P02','001','002','003');");
    let mut options = bound_options(extra.as_bytes(), &xlsx);
    options.post_coverage = PostCoverage::WorkbookPostsOnly;
    let adapted = adapt(extra.as_bytes(), &xlsx, &options).unwrap();
    assert_eq!(adapted.summary.excluded_precinct_rows, 1);
    assert_eq!(adapted.summary.excluded_polling_centers, 1);
    let conflict=format!("{source} INSERT INTO trans_route VALUES ('0010020004','DEST02'); INSERT INTO pop VALUES ('B01','P01','001','002','004');");
    refused_code(
        conflict.as_bytes(),
        &xlsx,
        &reviewed(),
        Code::ConflictingColumns,
    );
}

fn with_ccs(bytes: &[u8], tag: Value, send_logs: Value) -> Vec<u8> {
    changed_workbook(bytes, |sheets| {
        set(
            &mut sheets.iter_mut().find(|s| s.key == "areas").unwrap().rows[0],
            "annotations.miru_ccs_server_tags",
            tag.clone(),
        );
        *sheets.iter_mut().find(|s| s.key == "ccsservers").unwrap() =
            rows_sheet(
                "CcsServers",
                vec![row(
                    "CcsServers",
                    0,
                    vec![
                        ("tag", if tag.is_boolean() { json!(1) } else { tag }),
                        ("name", json!("Synthetic CCS")),
                        ("address", json!("https://ccs.example.invalid")),
                        ("public_key", json!("synthetic-public-key")),
                        ("send_logs", send_logs),
                    ],
                )],
            );
    })
}
#[test]
fn ccs_trustees_annotations_and_logo_are_preserved_as_canonical_metadata() {
    let (sql, xlsx) = fixture();
    for logs in [json!(true), json!("true"), json!("FALSE"), json!(false)] {
        let with_servers = with_ccs(&xlsx, json!(1), logs.clone());
        let changed = changed_workbook(&with_servers, |sheets| {
            let event = &mut sheets
                .iter_mut()
                .find(|s| s.key == "electionevent")
                .unwrap()
                .rows[0];
            set(event, "annotations.miru_election_event_id", json!(123));
            set(
                event,
                "annotations.miru_election_event_name",
                json!("Synthetic name"),
            );
            set(event, "logo_url", json!("/local/logo.svg"));
            let election = &mut sheets
                .iter_mut()
                .find(|s| s.key == "elections")
                .unwrap()
                .rows[0];
            set(
                election,
                "annotations.miru_election_id",
                json!("context-id"),
            );
            set(
                election,
                "annotations.miru_election_name",
                json!("Context name"),
            );
            let area =
                &mut sheets.iter_mut().find(|s| s.key == "areas").unwrap().rows
                    [0];
            set(
                area,
                "annotations.miru_trustee_servers",
                json!(" trustee-a,trustee-b "),
            );
            set(area, "annotations.synthetic_flag", json!(true));
        });
        let adapted = adapt(&sql, &changed, &reviewed()).unwrap();
        let event = &adapted.workbook.rows("electionevent")[0];
        assert_eq!(
            event.text("presentation.logo_url"),
            Some("/local/logo.svg")
        );
        assert_eq!(
            event.text("annotations.miru:election-event-id"),
            Some("123")
        );
        let area = &adapted.workbook.rows("areas")[0];
        let servers: Value = serde_json::from_str(
            area.text("annotations.miru:area-ccs-servers").unwrap(),
        )
        .unwrap();
        assert_eq!(servers[0]["tag"], json!("1"));
        assert_eq!(servers[0]["public_key_pem"], json!("synthetic-public-key"));
        assert_eq!(
            servers[0]["send_logs"],
            json!(logs == json!(true) || logs == json!("true"))
        );
        assert_eq!(
            area.text("annotations.miru:area-trustee-users"),
            Some("[\"trustee-a\",\"trustee-b\"]")
        );
        assert_eq!(area.text("annotations.synthetic_flag"), Some("true"));
    }
}
#[test]
fn invalid_ccs_and_annotation_values_are_actionable_local_errors() {
    let (sql, xlsx) = fixture();
    for (tag, logs) in [
        (json!(true), json!(true)),
        (json!("non-integer"), json!(true)),
        (json!(1), json!(42)),
    ] {
        let changed = with_ccs(&xlsx, tag, logs);
        refused_code(&sql, &changed, &reviewed(), Code::InvalidValue);
    }
    let changed = changed_workbook(&xlsx, |s| {
        set(
            &mut s.iter_mut().find(|s| s.key == "areas").unwrap().rows[0],
            "annotations.miru_ccs_server_tags",
            json!("999"),
        )
    });
    refused_code(&sql, &changed, &reviewed(), Code::DanglingReference);
    let changed = changed_workbook(&xlsx, |s| {
        set(
            &mut s
                .iter_mut()
                .find(|s| s.key == "electionevent")
                .unwrap()
                .rows[0],
            "annotations.miru_election_event_name",
            json!(true),
        )
    });
    refused_code(&sql, &changed, &reviewed(), Code::MissingField);
}
#[test]
fn source_text_helpers_reject_missing_cells_columns_and_duplicate_lookup_keys()
{
    let mut dump = SqlDump::default();
    dump.tables.insert(
        "sample".into(),
        SqlTable {
            columns: vec!["id".into(), "optional".into()],
            rows: vec![
                vec![SqlValue::Bytes(b"key".to_vec()), SqlValue::Null],
                vec![
                    SqlValue::Bytes(b"key".to_vec()),
                    SqlValue::Bytes(b"value".to_vec()),
                ],
            ],
            ..SqlTable::default()
        },
    );
    let data = Data::new(&dump, "sample", &["id"]).unwrap();
    assert_eq!(data.optional(0, "optional").unwrap(), None);
    assert_eq!(data.optional(1, "optional").unwrap(), Some("value".into()));
    assert_eq!(
        data.text(0, "unknown").unwrap_err().code,
        Code::MissingField
    );
    assert_eq!(
        data.optional(0, "unknown").unwrap_err().code,
        Code::MissingField
    );
    assert_eq!(data.text(99, "id").unwrap_err().code, Code::MissingField);
    assert_eq!(data.index("id").unwrap_err().code, Code::DuplicateId);
    let (mut sql, xlsx) = fixture();
    sql.extend_from_slice(b"INSERT INTO allprov VALUES (x'ff');");
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    assert_eq!(adapted.summary.opaque_binary_values, 1);
}
#[test]
fn schedules_require_real_dates_aliases_and_an_explicit_bounded_offset() {
    let (sql, xlsx) = fixture();
    for date in [json!("tomorrow"), json!(123), json!(true)] {
        let changed = changed_workbook(&xlsx, |s| {
            set(
                &mut s
                    .iter_mut()
                    .find(|s| s.key == "scheduledevents")
                    .unwrap()
                    .rows[0],
                "date",
                date,
            )
        });
        refused_code(&sql, &changed, &reviewed(), Code::InvalidValue);
    }
    let alias = changed_workbook(&xlsx, |s| {
        set(
            &mut s
                .iter_mut()
                .find(|s| s.key == "scheduledevents")
                .unwrap()
                .rows[0],
            "election_alias",
            json!("unknown"),
        )
    });
    refused_code(&sql, &alias, &reviewed(), Code::DanglingReference);
    let blank = changed_workbook(&xlsx, |s| {
        s.iter_mut()
            .find(|s| s.key == "scheduledevents")
            .unwrap()
            .rows[0]
            .cells
            .retain(|(column, _)| column != "date");
    });
    refused_code(&sql, &blank, &reviewed(), Code::MissingField);
    let no_sheet =
        changed_workbook(&xlsx, |s| s.retain(|s| s.key != "scheduledevents"));
    refused_code(&sql, &no_sheet, &reviewed(), Code::MissingField);
    let no_column = changed_workbook(&xlsx, |s| {
        let schedule =
            s.iter_mut().find(|s| s.key == "scheduledevents").unwrap();
        for row in &mut schedule.rows {
            row.cells.retain(|(name, _)| name != "date");
        }
    });
    refused_code(&sql, &no_column, &reviewed(), Code::MissingField);
    let naive = changed_workbook(&xlsx, |s| {
        set(
            &mut s
                .iter_mut()
                .find(|s| s.key == "scheduledevents")
                .unwrap()
                .rows[0],
            "date",
            json!("2027-01-01T10:00:00"),
        )
    });
    let mut options = reviewed();
    options.schedule_offset_minutes = Some(841);
    refused_code(&sql, &naive, &options, Code::NotApproved);
    options.schedule_offset_minutes = Some(-840);
    assert_eq!(
        adapt(&sql, &naive, &options)
            .unwrap()
            .workbook
            .rows("scheduledevents")[0]
            .text("scheduled_datetime"),
        Some("2027-01-01T10:00:00-14:00")
    );
    assert_eq!(
        historical_dates(b"not an xlsx", None).unwrap_err().code,
        Code::Unreadable
    );
}

fn rewrite_zip(bytes: &[u8], name: &str, replacement: &[u8]) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut member = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        member.read_to_end(&mut data).unwrap();
        let member_name = member.name().unwrap().into_owned();
        output
            .start_file(&member_name, zip::write::SimpleFileOptions::default())
            .unwrap();
        output
            .write_all(if member_name == name {
                replacement
            } else {
                &data
            })
            .unwrap();
    }
    output.finish().unwrap().into_inner()
}
#[test]
fn actual_excel_date_cells_preserve_the_reviewed_instant() {
    let (_, xlsx) = fixture();
    // Independent XLSX wire cells: dates, empty cells and short rows cannot be
    // generated by the JSON workbook writer used by ordinary adapter fixtures.
    let xml=br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>date</t></is></c></row><row r="2"><c r="A2" t="d"><v>2027-01-01T10:00:00+08:00</v></c></row><row r="3"><c r="A3" t="n" s="1"><v>46388.5</v></c></row><row r="4"><c r="B4" t="inlineStr"><is><t>other field</t></is></c></row></sheetData></worksheet>"#;
    let styles=br#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="14"/></cellXfs></styleSheet>"#;
    let bytes = rewrite_zip(
        &rewrite_zip(&xlsx, "xl/styles.xml", styles),
        "xl/worksheets/sheet5.xml",
        xml,
    );
    let dates = historical_dates(&bytes, Some(480)).unwrap();
    assert_eq!(dates[&2], "2027-01-01T10:00:00+08:00");
    assert!(dates[&3].ends_with("12:00:00+08:00"));
    assert_eq!(dates.len(), 2);
    let broken = rewrite_zip(&xlsx, "xl/worksheets/sheet5.xml", br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="n"><v>not-a-number</v></c></row></sheetData></worksheet>"#);
    assert_eq!(
        historical_dates(&broken, None).unwrap_err().code,
        Code::Unreadable
    );
}
#[test]
fn workbook_zip_limits_and_malformed_containers_are_refused_before_parsing_data(
) {
    use std::io::{Cursor, Write};
    let (sql, _) = fixture();
    refused_code(&sql, b"not a ZIP", &reviewed(), Code::Unreadable);
    refused_code(
        &sql,
        &vec![0; 32 * 1024 * 1024 + 1],
        &reviewed(),
        Code::Unreadable,
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..1025 {
        zip.start_file(
            format!("{i}"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    refused_code(&sql, &bytes, &reviewed(), Code::Unreadable);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("small", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"x").unwrap();
    let small = zip.finish().unwrap().into_inner();
    // ZIP declarations are checked before allocating/decompressing their payload.
    let mut oversized = small.clone();
    for (signature, offset) in [(b"PK\x03\x04", 22), (b"PK\x01\x02", 24)] {
        let at = oversized.windows(4).position(|p| p == signature).unwrap();
        oversized[at + offset..at + offset + 4]
            .copy_from_slice(&(64u32 * 1024 * 1024 + 1).to_le_bytes());
    }
    refused_code(&sql, &oversized, &reviewed(), Code::Unreadable);
    let mut encrypted = small.clone();
    for (signature, offset) in [(b"PK\x03\x04", 6), (b"PK\x01\x02", 8)] {
        let at = encrypted.windows(4).position(|p| p == signature).unwrap();
        encrypted[at + offset] |= 1;
    }
    refused_code(&sql, &encrypted, &reviewed(), Code::Unreadable);
    assert!(adapt(&sql, &small, &reviewed()).is_err());
}

#[test]
fn review_binding_checks_workbook_bytes_even_when_sql_is_unchanged() {
    let (sql, xlsx) = fixture();
    let mut options = bound_options(&sql, &xlsx);
    options.election_mappings = vec![ElectionMapping {
        workbook_row: 2,
        seat_rows: vec![1],
    }];
    let changed = changed_workbook(&xlsx, |sheets| {
        set(
            &mut sheets
                .iter_mut()
                .find(|sheet| sheet.key == "electionevent")
                .unwrap()
                .rows[0],
            "description",
            json!("Updated supplemental context"),
        );
    });
    let problem =
        refused_code(&sql, &changed, &options, Code::IntegrityMismatch);
    assert!(problem.path.contains("sourceDigests"));
}
#[test]
fn explicit_candidate_scope_records_exclusions_without_inventing_affiliations()
{
    let (sql, xlsx) = fixture();
    let sql = String::from_utf8(sql)
        .unwrap()
        .replace("'S01','PR01'", "'S01',''");
    let sql = with_second_seat(sql.into_bytes(), "('S02','Second Seat',1,'G01')")
        + "INSERT INTO candidate VALUES ('0008','Outside example','C02','S02',NULL);";
    let options = first_seat_only(sql.as_bytes(), &xlsx);
    let adapted = adapt(sql.as_bytes(), &xlsx, &options).unwrap();
    assert_eq!(adapted.summary.selected_candidates, 1);
    assert_eq!(adapted.summary.outside_scope_candidates, 1);
    assert_eq!(adapted.summary.unresolved_affiliations, 0);
    assert!(adapted.workbook.rows("candidates")[0]
        .get("annotations.miru:candidate-affiliation-id")
        .is_none());
    let mut strict = options;
    strict.scope = ScopePolicy::RequireCompleteCoverage;
    refused_code(sql.as_bytes(), &xlsx, &strict, Code::NotApproved);
}
#[test]
fn an_empty_source_census_never_requires_invented_voter_credentials() {
    let (sql, xlsx) = fixture();
    let sql = String::from_utf8(sql)
        .unwrap()
        .replace("INSERT INTO `voters` VALUES ('private-voter-id');", "");
    let mut options = reviewed();
    options.census = CensusPolicy::RequireReviewedMapping;
    options.scope = ScopePolicy::RequireCompleteCoverage;
    let adapted = adapt(sql.as_bytes(), &xlsx, &options).unwrap();
    assert_eq!(adapted.summary.excluded_voters, 0);
    assert_eq!(adapted.summary.outside_scope_candidates, 0);
    assert!(adapted.workbook.rows("voters").is_empty());
}
#[test]
fn repeated_precinct_rows_with_identical_metadata_share_one_canonical_area() {
    let (mut sql, xlsx) = fixture();
    sql.extend_from_slice(
        b"INSERT INTO pop VALUES ('B01','P01','001','002','003');",
    );
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    assert_eq!(adapted.summary.source_rows["pop"], 2);
    assert_eq!(adapted.summary.generated_rows["Areas"], 1);
    assert_eq!(adapted.summary.generated_rows["AreaContests"], 1);
    assert_eq!(adapted.summary.generated_rows["Candidates"], 1);
}

#[test]
fn each_required_source_table_reports_its_missing_column_before_conversion() {
    let (source, xlsx) = fixture();
    let source = String::from_utf8(source).unwrap();
    for (table, column) in [
        ("pop", "POLLCENTER_CODE"),
        ("polling_centers", "POLLING_PLACE"),
        ("allbgy", "ID_BARANGAY"),
        ("allmun", "ID_CITY"),
        ("trans_route", "TRANS_DEST_ID"),
        ("seat", "ELIGIBLEAMOUNT"),
        ("contest", "SORT_ORDER"),
        ("candidate", "CAND_CODE"),
        ("party_list", "CODE_PARTY"),
        ("geographical", "GEOCODE"),
    ] {
        let prefix = format!("CREATE TABLE `{table}` ");
        let declaration = source
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap();
        let marker = format!("`{column}`");
        assert!(declaration.contains(&marker));
        let changed = source.replace(
            declaration,
            &declaration.replacen(&marker, "`unavailable_column`", 1),
        );
        let problem = refused_code(
            changed.as_bytes(),
            &xlsx,
            &reviewed(),
            Code::MissingField,
        );
        assert!(problem.path.contains(table), "{table}: {}", problem.path);
        assert!(problem.path.contains(column), "{column}: {}", problem.path);
    }
}
#[test]
fn every_name_lands_in_the_localized_presentation_the_importer_keeps() {
    let (sql, xlsx) = fixture();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let built = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let export = &built.export;
    for (entity, expected) in [
        (&export["election_event"], "Synthetic Event"),
        (&export["elections"][0], "Example Election"),
        (&export["contests"][0], "Example Seat"),
        (&export["candidates"][0], "Example Candidate"),
    ] {
        assert_eq!(
            entity["presentation"]["i18n"]["en"]["name"],
            json!(expected)
        );
        assert!(entity.get("name").is_none(), "{entity}");
    }
}
#[test]
fn a_plain_workbook_name_must_agree_with_its_localized_name() {
    let (sql, xlsx) = fixture();
    for sheet in ["electionevent", "elections"] {
        let localized = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            target.rows[0].cells.retain(|(c, _)| c != "name");
            set(
                &mut target.rows[0],
                "presentation.i18n.en.name",
                json!("Localized"),
            );
        });
        let adapted = adapt(&sql, &localized, &reviewed()).unwrap();
        assert_eq!(
            adapted.workbook.rows(sheet)[0].text("presentation.i18n.en.name"),
            Some("Localized")
        );
        assert!(adapted.workbook.rows(sheet)[0].get("name").is_none());

        let agreeing = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            let plain = target.rows[0].text("name").unwrap().to_string();
            set(
                &mut target.rows[0],
                "presentation.i18n.en.name",
                json!(plain),
            );
        });
        adapt(&sql, &agreeing, &reviewed()).unwrap();

        let conflicting = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            set(
                &mut target.rows[0],
                "presentation.i18n.en.name",
                json!("Another name"),
            );
        });
        refused_code(&sql, &conflicting, &reviewed(), Code::ConflictingColumns);
    }
}
fn built_export(sql: &[u8], xlsx: &[u8]) -> Value {
    let adapted = adapt(sql, xlsx, &reviewed()).unwrap();
    build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap()
    .export
}
fn localized<'a>(entity: &'a Value, language: &str, field: &str) -> &'a Value {
    &entity["presentation"]["i18n"][language][field]
}
#[test]
fn workbook_descriptions_land_in_the_localized_presentation_the_admin_portal_edits(
) {
    let (sql, xlsx) = fixture();
    let export = built_export(&sql, &xlsx);
    for entity in [&export["election_event"], &export["elections"][0]] {
        assert_eq!(localized(entity, "en", "description"), &json!("Test"));
        assert_eq!(entity["description"], json!("Test"), "{entity}");
    }
}
#[test]
fn a_plain_workbook_description_must_agree_with_its_localized_description() {
    let (sql, xlsx) = fixture();
    let description = "presentation.i18n.en.description";
    for sheet in ["electionevent", "elections"] {
        let localized_only = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            target.rows[0].cells.retain(|(c, _)| c != "description");
            set(&mut target.rows[0], description, json!("Localized"));
        });
        let adapted = adapt(&sql, &localized_only, &reviewed()).unwrap();
        assert_eq!(
            adapted.workbook.rows(sheet)[0].text(description),
            Some("Localized")
        );

        let agreeing = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            set(&mut target.rows[0], description, json!("Test"));
        });
        adapt(&sql, &agreeing, &reviewed()).unwrap();

        let conflicting = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            set(&mut target.rows[0], description, json!("Another text"));
        });
        let problem = refused_code(
            &sql,
            &conflicting,
            &reviewed(),
            Code::ConflictingColumns,
        );
        assert!(
            problem.path.ends_with("column 'description'"),
            "{}",
            problem.path
        );
    }
}
#[test]
fn names_go_to_each_rows_default_language_beside_its_existing_translations() {
    let (sql, xlsx) = fixture();
    let xlsx = changed_workbook(&xlsx, |sheets| {
        for sheet in sheets.iter_mut().filter(|s| {
            ["electionevent", "elections"].contains(&s.key.as_str())
        }) {
            let row = &mut sheet.rows[0];
            set(
                row,
                "presentation.language_conf.default_language_code",
                json!("es"),
            );
            set(row, "presentation.i18n.tl.name", json!("Pangalan"));
        }
    });
    let export = built_export(&sql, &xlsx);
    for (entity, name, description) in [
        (&export["election_event"], "Synthetic Event", Some("Test")),
        (&export["elections"][0], "Example Election", Some("Test")),
        (&export["contests"][0], "Example Seat", None),
        (&export["candidates"][0], "Example Candidate", None),
    ] {
        assert_eq!(localized(entity, "es", "name"), &json!(name), "{entity}");
        if let Some(description) = description {
            assert_eq!(
                localized(entity, "es", "description"),
                &json!(description)
            );
            assert_eq!(localized(entity, "tl", "name"), &json!("Pangalan"));
        }
        assert!(localized(entity, "en", "name").is_null(), "{entity}");
        assert!(localized(entity, "en", "description").is_null(), "{entity}");
    }
}
#[test]
fn an_entity_left_without_a_name_in_its_default_language_is_refused_where_it_is(
) {
    let (sql, xlsx) = fixture();
    for sheet in ["electionevent", "elections"] {
        let nameless = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            target.rows[0].cells.retain(|(c, _)| c != "name");
        });
        let problem =
            refused_code(&sql, &nameless, &reviewed(), Code::MissingField);
        assert!(problem.path.ends_with("column 'name'"), "{}", problem.path);

        let blank = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            set(&mut target.rows[0], "name", json!("  "));
        });
        refused_code(&sql, &blank, &reviewed(), Code::MissingField);

        let other_language_only = changed_workbook(&xlsx, |sheets| {
            let target = sheets.iter_mut().find(|s| s.key == sheet).unwrap();
            target.rows[0].cells.retain(|(c, _)| c != "name");
            set(&mut target.rows[0], "presentation.i18n.tl.name", json!("X"));
        });
        let problem = refused_code(
            &sql,
            &other_language_only,
            &reviewed(),
            Code::MissingField,
        );
        assert!(problem.message.contains("en"), "{}", problem.message);
    }
    let source = String::from_utf8(sql).unwrap();
    for (replacements, path) in [
        (
            vec![
                ("('S01','Example Seat',1,'G01')", "('S01',' ',1,'G01')"),
                ("('C01','Example Seat',1)", "('C01',' ',1)"),
            ],
            "seat row 1 column CONTEST",
        ),
        (
            vec![("'Example Candidate','C01'", "'','C01'")],
            "candidate row 1 column NAMEONBALLOT",
        ),
    ] {
        let mut modified = source.clone();
        for (from, to) in replacements {
            assert!(modified.contains(from), "fixture replacement {from}");
            modified = modified.replace(from, to);
        }
        let problem = refused_code(
            modified.as_bytes(),
            &xlsx,
            &reviewed(),
            Code::MissingField,
        );
        assert!(problem.path.ends_with(path), "{path}: {}", problem.path);
    }
}
#[test]
fn names_and_descriptions_survive_the_native_schema_and_a_reopened_archive() {
    let (sql, xlsx) = fixture();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let built = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let native: crate::election_config::ImportElectionEventSchema =
        serde_json::from_value(built.export.clone()).unwrap();
    let reserialized = serde_json::to_value(&native).unwrap();
    for (collection, name) in [
        ("elections", "Example Election"),
        ("contests", "Example Seat"),
        ("candidates", "Example Candidate"),
    ] {
        assert_eq!(
            localized(&reserialized[collection][0], "en", "name"),
            &json!(name)
        );
    }
    assert_eq!(
        localized(&reserialized["election_event"], "en", "name"),
        &json!("Synthetic Event")
    );

    let zip = archive::zip(&archive::layout(&built).importable).unwrap();
    let opened = crate::election_config::open::open(&zip).unwrap();
    let plan = &opened.plan;
    let en = |translated: &crate::election_config::architect::Translated| {
        translated.by_language.get("en").cloned()
    };
    assert_eq!(en(&plan.name).as_deref(), Some("Synthetic Event"));
    assert_eq!(en(&plan.description).as_deref(), Some("Test"));
    let election = &plan.elections[0];
    assert_eq!(en(&election.name).as_deref(), Some("Example Election"));
    assert_eq!(en(&election.description).as_deref(), Some("Test"));
    let contest = &election.contests[0];
    assert_eq!(en(&contest.name).as_deref(), Some("Example Seat"));
    assert_eq!(
        en(&contest.candidates[0].name).as_deref(),
        Some("Example Candidate")
    );
    assert_eq!(
        contest.candidates[0].external_id,
        "center:P01:context:e1:seat:S01:candidate:0007"
    );
}

#[test]
fn embassy_labels_are_formatted_as_the_registration_options_are() {
    // Parenthetical segments drop, a short last word is upper-cased, and the
    // special abbreviations stay upper-case wherever they appear.
    assert_eq!(
        format_embassy("washington (embassy) d.c. usa"),
        "Washington D.C. USA"
    );
    assert_eq!(format_embassy("hong kong sar china"), "Hong Kong SAR China");
    assert_eq!(
        format_embassy("taipei roc (teco) office"),
        "Taipei ROC Office"
    );
    assert_eq!(format_embassy("  ((nested) note)  "), "");
    assert_eq!(format_embassy(""), "");
}

#[test]
fn a_date_of_birth_is_composed_only_from_a_valid_complete_date() {
    assert!(compose_date_of_birth("1981", "2", "29").is_err());
    assert_eq!(
        compose_date_of_birth(" 1984 ", "02", "29"),
        Ok(Some("1984-02-29".to_string()))
    );
    assert_eq!(compose_date_of_birth("", " ", ""), Ok(None));
    assert!(compose_date_of_birth("1984", "", "1").is_err());
    assert!(compose_date_of_birth("19x4", "1", "1").is_err());
}

/// The overseas fixture's SQL with its `voters` statement replaced by `voters`.
fn with_voters(sql: Vec<u8>, voters: &str) -> Vec<u8> {
    let sql = String::from_utf8(sql).unwrap();
    let kept: Vec<&str> = sql
        .lines()
        .filter(|line| !line.starts_with("CREATE TABLE `voters`"))
        .collect();
    (kept.join("\n") + "\n" + voters + "\n").into_bytes()
}

#[test]
fn a_source_without_the_optional_identity_columns_imports_them_blank() {
    // Another client's census carries no maternal name, suffix or date of birth
    // columns at all: the voters import, those attributes left blank.
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let values: Vec<String> = (0..4)
        .map(|i| {
            format!("('w-{i}','First{i}','Last{i}','90','06','0001A','O')")
        })
        .collect();
    let sql = with_voters(
        sql,
        &format!(
            "CREATE TABLE `voters` (`ID` text, `FIRSTNAME` text, `LASTNAME` text, `COUNTRY` text, `EMBASSY` text, `PRECINCT` text, `ABROADSTATUS` text); INSERT INTO `voters` VALUES {};",
            values.join(",")
        ),
    );
    let adapted = adapt(&sql, &xlsx, &preserving()).unwrap();
    assert_eq!(adapted.summary.preserved_voters, 4);
    let voters = adapted.workbook.rows("voters");
    let voter = voters
        .iter()
        .find(|r| r.text("username") == Some("w-0"))
        .unwrap();
    assert!(voter.get("sex").is_none());
    for attribute in ["middleName", "suffix", "dateOfBirth"] {
        assert_eq!(
            voter.get(attribute).and_then(Value::as_str),
            Some(""),
            "{attribute}"
        );
    }
}

#[test]
fn preserving_voters_needs_the_population_precinct_column() {
    // The voter area join reads pop's PRECINCT; a source without it is refused
    // by name rather than joined on a guess.
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let sql = String::from_utf8(sql).unwrap();
    let start = sql.find("CREATE TABLE `pop`").unwrap();
    let end = start + sql[start..].find('\n').unwrap();
    let pop = "CREATE TABLE `pop` (`CLUSTERPOLLCENTER` text, `POLLCENTER_CODE` text, `PROV_CODE` text, `MUN_CODE` text, `BRGY_CODE` text); INSERT INTO `pop` VALUES ('B06','P01','90','06','001');";
    let sql = format!("{}{}{}", &sql[..start], pop, &sql[end..]);
    let refused = adapt(sql.as_bytes(), &xlsx, &preserving()).unwrap_err();
    let problem = &refused.report.problems[0];
    assert!(
        problem.path.contains("pop") && problem.path.contains("PRECINCT"),
        "{problem:?}"
    );
}

#[test]
fn a_report_lists_each_problem_on_its_own_line() {
    let mut report =
        Report::from(Problem::error(Code::MissingField, "a.b", "first"));
    report.push(Problem::error(Code::InvalidValue, "c", "second"));
    let text = report.to_string();
    assert_eq!(text.lines().count(), 2);
    assert!(text.lines().all(|line| line.starts_with("  ")));
    assert!(text.contains("first") && text.contains("second"));
}

#[test]
fn a_voter_whose_area_has_no_embassy_label_is_refused() {
    // Enrollment matches the voter's embassy against the registration options;
    // an area without a label would match against a blank, so it is refused.
    let (sql, xlsx) = overseas_voter_fixture_with("", "", "");
    let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
    let problems = &refused.report.problems;
    assert!(!problems.is_empty());
    assert!(problems
        .iter()
        .all(|p| p.code == Code::MissingField
            && p.path.ends_with("column EMBASSY")));
    // Only the 20 voters of the unlabelled area, each by its own row.
    assert_eq!(problems.len(), 20);
}

/// The legacy SQL rewritten in the documented post-qualification names.
fn post_qualification(sql: &[u8]) -> String {
    let mut sql = String::from_utf8(sql.to_vec()).unwrap();
    for (legacy, post) in [
        ("candidate", "candidates"),
        ("contest", "contests"),
        ("seat", "seats"),
        ("party_list", "political_party"),
        ("canvass_center", "canvass_centers"),
        ("trans_route", "trans_routes"),
        ("geographical", "jurisdictions"),
        ("ELIGIBLEAMOUNT", "NUM_SEAT"),
    ] {
        sql = sql.replace(&format!("`{legacy}`"), &format!("`{post}`"));
    }
    sql + "CREATE TABLE `trans_servers` (`ID` int, `CODE_SERVER` text); INSERT INTO `trans_servers` VALUES (1,'S1');\n"
}

#[test]
fn a_post_qualification_dump_converts_as_its_legacy_equivalent() {
    let (sql, xlsx) = fixture();
    let post = post_qualification(&sql);
    let legacy = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let renamed = adapt(post.as_bytes(), &xlsx, &reviewed()).unwrap();
    assert_eq!(legacy.summary.source_schema, SourceSchema::Legacy);
    assert_eq!(
        renamed.summary.source_schema,
        SourceSchema::PostQualification
    );
    // The same rows; only the provenance differs, recording the source's own names.
    let cells = |workbook: &Workbook| -> Vec<Vec<(String, Value)>> {
        workbook
            .sheets()
            .iter()
            .flat_map(|sheet| sheet.rows.iter())
            .map(|row| row.without(&["annotations.import:provenance"]))
            .collect()
    };
    assert_eq!(cells(&renamed.workbook), cells(&legacy.workbook));
    let provenance: Value = serde_json::from_str(
        renamed.workbook.rows("electionevent")[0]
            .text("annotations.import:provenance")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(provenance["sourceSchema"], json!("post-qualification"));
    assert_eq!(provenance["sourceRows"]["seats"], json!(1));
}

#[test]
fn a_dump_mixing_both_schemas_is_refused() {
    let (sql, xlsx) = fixture();
    let mixed = post_qualification(&sql).replace("`contests`", "`contest`");
    let refused = adapt(mixed.as_bytes(), &xlsx, &reviewed()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::InvalidValue);
    assert_eq!(refused.report.problems[0].path, "SQL schema");
}

#[test]
fn post_qualification_problems_name_the_source_tables_and_columns() {
    let (sql, xlsx) = fixture();
    let post = post_qualification(&sql).replace(
        "('S01','Example Seat',1,'G01')",
        "('S01','Example Seat',NULL,'G01')",
    );
    let refused = adapt(post.as_bytes(), &xlsx, &reviewed()).unwrap_err();
    let path = &refused.report.problems[0].path;
    assert!(
        path.starts_with("SQL table seats ")
            && path.ends_with("column NUM_SEAT"),
        "{path}"
    );

    let report = schema::source_names(
        Report::from(Problem::error(
            Code::InvalidValue,
            "SQL table pop row 2 column MACHINE_TYPE",
            "x",
        )),
        SourceSchema::PostQualification,
    );
    assert_eq!(
        report.problems[0].path,
        "SQL table pop row 2 column VOTING_MODE"
    );
}

/// The overseas source in the post-qualification schema: voters carry their mail
/// country and embassy, and no precinct or abroad status. Each cluster has its own
/// polling center, whose post is the area's embassy; `UNITED STATES` is named after
/// its own post, so its area takes the municipality's name.
fn post_qualification_overseas() -> Vec<u8> {
    let (sql, _) = overseas_voter_fixture("", "");
    let mut sql = post_qualification(&sql)
        .replace(
            "('P01','Post One');",
            "('P01','Post One'),('B06','BANGKOK PE'),('B02','DHAKA PE'),('B91','WASHINGTON D.C.');",
        )
        .replace("('B91','UNITED STATES')", "('B91','WASHINGTON D.C.')");
    let start = sql.find("CREATE TABLE `voters`").unwrap();
    let end = start + sql[start..].find(";\n").unwrap() + 2;
    let voters: Vec<String> = (0..80usize)
        .map(|i| {
            let (country, embassy) =
                [("90", "06"), ("90", "06"), ("90", "02"), ("91", "01")][i / 20];
            format!("('v-{i:04}','Last{i}','First{i}','Mid{i}','','F','1990','1','2',NULL,'000','x@example.org','{country}','{embassy}',NULL)")
        })
        .collect();
    sql.replace_range(start..end, &format!("CREATE TABLE `voters` (`ID` text, `LASTNAME` text, `FIRSTNAME` text, `MATERNALNAME` text, `SUFFIX` text, `SEX` text, `DOBYEAR` text, `DOBMONTH` text, `DOBDAY` text, `VOTING_HIST1` text, `MOBILE` text, `EMAIL` text, `MAILCOUNTRY` text, `MAILEMBASSY` text, `GEOLOGY` text); INSERT INTO `voters` VALUES {};\n", voters.join(",")));
    sql.into_bytes()
}

fn defaulted() -> HistoricalOptions {
    HistoricalOptions {
        voter_area_join: Some(VoterAreaJoin::MailCountryEmbassy),
        schedule_offset_minutes: Some(480),
        ..preserving()
    }
}

fn postqual_mail_voters(sql: Vec<u8>, rows: &str) -> Vec<u8> {
    with_voters(
        sql,
        &format!(
            "CREATE TABLE `voters` (`ID` text, `FIRSTNAME` text, `LASTNAME` text, `MAILCOUNTRY` text, `MAILEMBASSY` text); INSERT INTO `voters` VALUES {rows};"
        ),
    )
}

fn postqual_ambiguous_mail_location(voters: &str) -> Vec<u8> {
    let sql = String::from_utf8(post_qualification_overseas())
        .unwrap()
        // Register the disagreeing area first, followed by two agreeing rows.
        // The last row must not clear the recorded ambiguity.
        .replace(
            "('B06','P01','90','06','001','0001A')",
            "('B07','P01','90','06','004','0003A'),('B06','P01','90','06','001','0001A')",
        )
        + "INSERT INTO `allbgy` VALUES ('B07','EXAMPLE AREA');"
        + "INSERT INTO `trans_routes` VALUES ('90060004','DESTD');";
    postqual_mail_voters(sql.into_bytes(), voters)
}

#[test]
fn post_qualification_unused_mail_ambiguity_does_not_block_a_unique_voter() {
    let sql = postqual_ambiguous_mail_location(
        "('safe','Example','Voter','90','02')",
    );
    let xlsx = defaults_workbook();
    let adapted = adapt(&sql, &xlsx, &defaulted()).unwrap();
    assert_eq!(
        adapted.summary.source_schema,
        SourceSchema::PostQualification
    );
    assert_eq!(adapted.summary.preserved_voters, 1);
    assert_eq!(adapted.workbook.rows("areas").len(), 4);
    let voters = adapted.workbook.rows("voters");
    assert_eq!(voters.len(), 1);
    assert_eq!(voters[0].text("area.external_id"), Some("barangay:B02"));
}

#[test]
fn post_qualification_reports_ambiguous_and_unmatched_mail_voters_together() {
    let sql = postqual_ambiguous_mail_location(
        "('ambiguous','Example','Voter','90','06'),('missing','Example','Voter','99','99'),('safe','Example','Voter','90','02')",
    );
    let refused = adapt(&sql, &defaults_workbook(), &defaulted()).unwrap_err();
    let problems: Vec<_> = refused
        .report
        .problems
        .iter()
        .map(|problem| (problem.code, problem.path.as_str()))
        .collect();
    assert_eq!(
        problems,
        [
            (
                Code::DuplicateId,
                "SQL table voters row 1 column MAILEMBASSY"
            ),
            (
                Code::DanglingReference,
                "SQL table voters row 2 column MAILEMBASSY"
            ),
        ],
    );
    assert!(refused.summary.generated_rows.is_empty());
    assert_eq!(refused.summary.preserved_voters, 0);
}

#[test]
fn post_qualification_mail_conflict_between_in_scope_and_excluded_rows_is_refused(
) {
    let (sql, xlsx) = post_qualification_route_source();
    let sql = sql
        + "INSERT INTO `polling_centers` VALUES ('P02','Excluded Post');"
        + "INSERT INTO `pop` VALUES ('001002003','P02','001','002','003','17','0017','0017B','0010020030017B');";
    let sql = postqual_mail_voters(
        sql.into_bytes(),
        "('ambiguous','Example','Voter','001','002')",
    );
    let options = HistoricalOptions {
        post_coverage: PostCoverage::WorkbookPostsOnly,
        source_digests: bound_options(&sql, &xlsx).source_digests,
        ..defaulted()
    };
    let refused = adapt(&sql, &xlsx, &options).unwrap_err();
    assert_eq!(refused.summary.excluded_precinct_rows, 1);
    assert!(refused.summary.generated_rows.is_empty());
    assert_eq!(refused.report.problems.len(), 1);
    assert_eq!(refused.report.problems[0].code, Code::DuplicateId);
    assert_eq!(
        refused.report.problems[0].path,
        "SQL table voters row 1 column MAILEMBASSY"
    );
}

#[test]
fn post_qualification_precinct_tuple_join_retains_strict_source_checks() {
    let (sql, xlsx) =
        overseas_voter_fixture(",('B02','P01','90','06','001','0001A')", "");
    let sql = post_qualification(&sql);
    let problem =
        refused_code(sql.as_bytes(), &xlsx, &preserving(), Code::DuplicateId);
    assert!(problem.path.ends_with("pop row 5 column PRECINCT"));
}

fn reviewed_mail_office_codes(sql: &[u8], xlsx: &[u8]) -> HistoricalOptions {
    HistoricalOptions {
        voter_area_join: Some(VoterAreaJoin::PostQualificationMailOfficeCodes),
        source_digests: bound_options(sql, xlsx).source_digests,
        ..defaulted()
    }
}

fn add_synthetic_mail_office(
    sql: String,
    (province, municipality, barangay): (&str, &str, &str),
    center: &str,
    proven: bool,
) -> String {
    let city = format!("{province}{municipality}");
    let id = format!("{city}{barangay}");
    let barangay_city = if proven { city.as_str() } else { "OTHER" };
    sql + &format!(
        "INSERT INTO `allmun` VALUES ('{city}','Synthetic City');
         INSERT INTO `allbgy` VALUES ('{id}','Area {id}','{barangay_city}');
         INSERT INTO `trans_routes` VALUES ('{city}0{barangay}','SYNTHETIC','OVCS');
         INSERT INTO `pop` VALUES ('{id}','{center}','{province}','{municipality}','{barangay}',NULL,NULL,NULL,NULL);"
    )
}

#[test]
fn reviewed_postqual_mail_office_codes_preserve_ordinary_and_verified_office_joins(
) {
    let (sql, _) = post_qualification_route_source();
    let sql = add_synthetic_mail_office(sql, ("AA", "BB", "CC"), "P01", true);
    let sql = postqual_mail_voters(
        sql.into_bytes(),
        "('ordinary','Example','Voter','001','002'),('office','Example','Voter','BB','CC')",
    );
    let xlsx = defaults_workbook();
    let problem =
        refused_code(&sql, &xlsx, &defaulted(), Code::DanglingReference);
    assert!(problem.path.ends_with("voters row 2 column MAILEMBASSY"));

    let result =
        adapt(&sql, &xlsx, &reviewed_mail_office_codes(&sql, &xlsx)).unwrap();
    let voters = result.workbook.rows("voters");
    assert_eq!(voters.len(), 2);
    assert_eq!(
        voters[0].text("area.external_id"),
        Some("barangay:001002003")
    );
    assert_eq!(voters[1].text("area.external_id"), Some("barangay:AABBCC"));
    assert_eq!(voters[1].text("source_country"), Some("BB"));
    assert_eq!(voters[1].text("source_embassy"), Some("CC"));
    let provenance: Value = serde_json::from_str(
        result.workbook.rows("electionevent")[0]
            .text("annotations.import:provenance")
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        provenance["decisions"]["voterAreaJoin"],
        "post-qualification-mail-office-codes"
    );
}

#[test]
fn reviewed_postqual_mail_office_codes_require_exact_source_binding_and_schema()
{
    let (sql, xlsx) = post_qualification_route_source();
    let sql = postqual_mail_voters(
        sql.into_bytes(),
        "('v','Example','Voter','002','003')",
    );
    let exact = reviewed_mail_office_codes(&sql, &xlsx);
    let no_hashes = HistoricalOptions {
        source_digests: None,
        ..exact.clone()
    };
    let problem = refused_code(&sql, &xlsx, &no_hashes, Code::NotApproved);
    assert_eq!(problem.path, "historical decisions sourceDigests");
    let configuration_only = HistoricalOptions {
        census: CensusPolicy::ConfigurationOnly,
        ..exact.clone()
    };
    let problem =
        refused_code(&sql, &xlsx, &configuration_only, Code::InvalidValue);
    assert_eq!(problem.path, "historical decisions voterAreaJoin");
    for (different_sql, different_xlsx) in [
        ([sql.as_slice(), b"\n"].concat(), xlsx.clone()),
        (sql.clone(), [xlsx.as_slice(), b"\n"].concat()),
    ] {
        let problem = refused_code(
            &different_sql,
            &different_xlsx,
            &exact,
            Code::IntegrityMismatch,
        );
        assert_eq!(problem.path, "historical decisions sourceDigests");
    }
    let (legacy_sql, legacy_xlsx) = fixture();
    let wrong_schema = reviewed_mail_office_codes(&legacy_sql, &legacy_xlsx);
    let problem = refused_code(
        &legacy_sql,
        &legacy_xlsx,
        &wrong_schema,
        Code::InvalidValue,
    );
    assert_eq!(problem.path, "historical decisions voterAreaJoin");
}

#[test]
fn reviewed_postqual_mail_office_codes_refuse_unproven_and_nonunique_areas() {
    let (sql, _) = post_qualification_route_source();
    let xlsx = defaults_workbook();
    let ambiguous_direct = add_synthetic_mail_office(
        add_synthetic_mail_office(
            sql.clone(),
            ("002", "003", "004"),
            "P01",
            true,
        ),
        ("002", "003", "005"),
        "P01",
        true,
    )
    .replacen(
        "INSERT INTO `allmun` VALUES ('002003','Synthetic City');",
        "",
        1,
    );
    for (input, code) in [
        (
            sql.replace("(NULL,'P01'", "('001002003','P01'")
                .replace("'Area One','001002'", "'Area One','CONFLICT'"),
            Code::DanglingReference,
        ),
        (
            add_synthetic_mail_office(
                sql.clone(),
                ("009", "002", "003"),
                "P01",
                true,
            ),
            Code::DuplicateId,
        ),
        (
            add_synthetic_mail_office(
                sql.clone(),
                ("009", "002", "003"),
                "P01",
                false,
            ),
            Code::DuplicateId,
        ),
        (
            add_synthetic_mail_office(sql, ("002", "003", "004"), "P01", true),
            Code::ConflictingColumns,
        ),
        (ambiguous_direct, Code::DuplicateId),
    ] {
        let input = postqual_mail_voters(
            input.into_bytes(),
            "('v','Example','Voter','002','003')",
        );
        let options = reviewed_mail_office_codes(&input, &xlsx);
        let problem = refused_code(&input, &xlsx, &options, code);
        assert!(problem.path.ends_with("voters row 1 column MAILEMBASSY"));
    }
}

#[test]
fn reviewed_postqual_mail_office_codes_never_replace_an_excluded_ordinary_key()
{
    let (sql, xlsx) = post_qualification_route_source();
    let sql = add_synthetic_mail_office(
        sql + "INSERT INTO `polling_centers` VALUES ('P02','Excluded Post');",
        ("002", "003", "004"),
        "P02",
        true,
    );
    let sql = postqual_mail_voters(
        sql.into_bytes(),
        "('v','Example','Voter','002','003')",
    );
    let options = HistoricalOptions {
        post_coverage: PostCoverage::WorkbookPostsOnly,
        ..reviewed_mail_office_codes(&sql, &xlsx)
    };
    let problem = refused_code(&sql, &xlsx, &options, Code::ConflictingColumns);
    assert!(problem.path.ends_with("voters row 1 column MAILEMBASSY"));
}

/// A defaults workbook: without an `Elections` sheet, the elections and areas
/// come from the SQL. A schedule without an alias is every election's, and an
/// area row without a name is every area's.
fn defaults_workbook() -> Vec<u8> {
    defaults_workbook_with(|_| {})
}
fn defaults_workbook_with(change: impl FnOnce(&mut Vec<Sheet>)) -> Vec<u8> {
    let schedule = |i, alias: &str, event: &str, date: &str| {
        row(
            "ScheduledEvents",
            i,
            vec![
                ("election_alias", json!(alias)),
                ("type", json!(event)),
                ("date", json!(date)),
            ],
        )
    };
    let mut sheets = vec![
        rows_sheet(
            "ElectionEvent",
            vec![row(
                "ElectionEvent",
                0,
                vec![
                    ("name", json!("Synthetic Event")),
                    ("annotations.miru_election_event_id", json!("evt-001")),
                ],
            )],
        ),
        rows_sheet(
            "ScheduledEvents",
            vec![
                schedule(0, "", "START_VOTING_PERIOD", "2027-01-01T10:00:00"),
                schedule(
                    1,
                    "Post One",
                    "END_VOTING_PERIOD",
                    "2027-01-02T10:00:00+08:00",
                ),
            ],
        ),
        rows_sheet(
            "CcsServers",
            vec![row(
                "CcsServers",
                0,
                vec![
                    ("name", json!("Central")),
                    ("tag", json!("9701")),
                    ("address", json!("https://ccs.example.org")),
                    ("public_key", json!("key")),
                    ("send_logs", json!(false)),
                ],
            )],
        ),
        rows_sheet(
            "Areas",
            vec![row(
                "Areas",
                0,
                vec![
                    ("name", json!("")),
                    ("annotations.miru_ccs_server_tags", json!("9701")),
                ],
            )],
        ),
    ];
    change(&mut sheets);
    // Columns a change added are written too.
    let sheets = sheets
        .into_iter()
        .map(|sheet| rows_sheet(&sheet.name, sheet.rows))
        .collect();
    write_xlsx(&Workbook::new(sheets).unwrap()).unwrap()
}
fn sheet_mut<'a>(sheets: &'a mut [Sheet], key: &str) -> &'a mut Sheet {
    sheets.iter_mut().find(|s| s.key == key).unwrap()
}

#[test]
fn a_defaults_workbook_derives_elections_and_areas_and_the_mail_location_joins_voters(
) {
    let sql = post_qualification_overseas();
    let adapted = adapt(&sql, &defaults_workbook(), &defaulted()).unwrap();
    assert!(adapted.summary.defaults_workbook);
    assert_eq!(adapted.summary.preserved_voters, 80);

    let templates = TemplateSet::builtin().unwrap();
    let built = build(
        &adapted.workbook,
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let event = &built.export["election_event"];
    assert_eq!(
        event["presentation"]["i18n"]["en"]["name"],
        json!("Synthetic Event")
    );
    let elections = built.export["elections"].as_array().unwrap();
    assert_eq!(elections.len(), 1, "one election per post with voters");
    // A schedule without an alias is every election's; a local time takes the
    // reviewed offset.
    let dates: Vec<&str> = adapted
        .workbook
        .rows("scheduledevents")
        .iter()
        .map(|row| row.text("scheduled_datetime").unwrap())
        .collect();
    assert_eq!(
        dates,
        ["2027-01-01T10:00:00+08:00", "2027-01-02T10:00:00+08:00"]
    );

    let v = &built.voters;
    let col = |name: &str| v.column(name).unwrap();
    let (area, embassy) = (col("area_name"), col("embassy"));
    for (prefix, expected_area, expected_embassy) in [
        ("90/06", "KINGDOM OF THAILAND", "Bangkok PE"),
        ("90/02", "PEOPLES REPUBLIC OF BANGLADESH", "Dhaka PE"),
        ("91/01", "City C", "Washington D.C."),
    ] {
        let (c, e) = prefix.split_once('/').unwrap();
        let matching: Vec<_> = v
            .rows
            .iter()
            .filter(|r| {
                r[col("source_country")] == c && r[col("source_embassy")] == e
            })
            .collect();
        assert!(!matching.is_empty(), "{prefix}");
        assert!(
            matching
                .iter()
                .all(|r| r[area] == expected_area
                    && r[embassy] == expected_embassy),
            "{prefix} must map to {expected_area} / {expected_embassy}"
        );
    }
    let (date_of_birth, sex) = (col("dateOfBirth"), col("sex"));
    assert!(v
        .rows
        .iter()
        .all(|row| row[date_of_birth] == "1990-01-02" && row[sex] == "F"));
    assert!(v.rows.iter().all(|r| r[col("email")].is_empty()));
    assert!(v.column("mobile").is_none());
    // The schema has no precinct or abroad status, so neither column is emitted
    // only to be dropped blank.
    assert!(v.column("source_precinct").is_none());
    assert!(v.column("source_abroad_status").is_none());
    // (The fixture's suffixes are blank, so that column is still dropped.)
    let blank = |built: &crate::election_config::build::Bundle| {
        built.warnings.warnings().any(|problem| {
            problem.message.contains("blank for every voter")
                && problem.message.contains("source_precinct")
        })
    };
    let unreachable = |built: &crate::election_config::build::Bundle| {
        built.warnings.warnings().any(|problem| {
            problem.message.contains("cannot be sent a one-time code")
        })
    };
    assert!(!blank(&built));
    // Every voter lacks a contact; that is only worth saying when enrollment
    // does not collect it.
    assert!(unreachable(&built));
    let enrolling = build(
        &adapted.workbook,
        &templates,
        &BuildOptions {
            census_contacts_at_enrollment: true,
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .unwrap();
    assert!(!unreachable(&enrolling));
}

#[test]
fn a_defaults_workbook_needs_an_event_name_and_identity() {
    let sql = post_qualification_overseas();
    let xlsx = defaults_workbook_with(|sheets| {
        sheet_mut(sheets, "electionevent").rows[0]
            .cells
            .retain(|(c, _)| c != "annotations.miru_election_event_id");
    });
    let refused = adapt(&sql, &xlsx, &defaulted()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::MissingField);
    assert!(
        refused.report.problems[0]
            .path
            .contains("miru_election_event_id"),
        "{}",
        refused.report.problems[0].path
    );
}

#[test]
fn decisions_no_longer_take_a_supplement() {
    let mut json = serde_json::to_value(defaulted()).unwrap();
    assert_eq!(json["voterAreaJoin"], json!("mail-country-embassy"));
    let back: HistoricalOptions = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&back).unwrap(), json);
    json["supplement"] =
        json!({"event": {"name": "x", "electionEventId": "1"}});
    assert!(serde_json::from_value::<HistoricalOptions>(json).is_err());
}

#[test]
fn a_defaults_workbook_carries_event_metadata_and_area_defaults_and_overrides()
{
    let sql = post_qualification_overseas();
    let xlsx = defaults_workbook_with(|sheets| {
        let event = &mut sheet_mut(sheets, "electionevent").rows[0];
        set(event, "description", json!("Synthetic description"));
        set(event, "logo_url", json!("https://example.org/logo.png"));
        set(event, "presentation.css", json!("body {}"));
        let areas = &mut sheet_mut(sheets, "areas").rows;
        set(
            &mut areas[0],
            "annotations.miru_trustee_servers",
            json!("trustee1,trustee2"),
        );
        areas.push(row(
            "Areas",
            1,
            vec![
                ("name", json!("PEOPLES REPUBLIC OF BANGLADESH")),
                (
                    "annotations.miru_trustee_servers",
                    json!("trustee1,trustee3"),
                ),
                ("annotations.miru_station_id", json!("70080001")),
            ],
        ));
    });
    let adapted = adapt(&sql, &xlsx, &defaulted()).unwrap();
    let event = &adapted.workbook.rows("electionevent")[0];
    assert_eq!(event.text("description"), Some("Synthetic description"));
    assert_eq!(
        event.text("presentation.logo_url"),
        Some("https://example.org/logo.png")
    );
    assert_eq!(event.text("presentation.css"), Some("body {}"));
    let areas = adapted.workbook.rows("areas");
    assert_eq!(areas.len(), 3);
    for area in areas {
        let bangladesh =
            area.text("name") == Some("PEOPLES REPUBLIC OF BANGLADESH");
        assert_eq!(
            area.text("annotations.miru_ccs_server_tags"),
            Some("9701"),
            "every area takes the defaults row"
        );
        assert_eq!(
            area.text("annotations.miru_trustee_servers"),
            Some(if bangladesh {
                "trustee1,trustee3"
            } else {
                "trustee1,trustee2"
            })
        );
        assert_eq!(
            area.text("annotations.miru_station_id"),
            bangladesh.then_some("70080001")
        );
    }
}

#[test]
fn defaults_workbook_area_rows_must_name_a_derived_area_once() {
    let sql = post_qualification_overseas();
    let unknown = defaults_workbook_with(|sheets| {
        sheet_mut(sheets, "areas").rows.push(row(
            "Areas",
            1,
            vec![("name", json!("Atlantis")), ("description", json!("x"))],
        ));
    });
    let refused = adapt(&sql, &unknown, &defaulted()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::DanglingReference);
    assert!(refused.report.problems[0].path.contains("Areas"));

    let twice = defaults_workbook_with(|sheets| {
        let areas = &mut sheet_mut(sheets, "areas").rows;
        let mut again = areas[0].clone();
        again.number = 3;
        areas.push(again);
    });
    let refused = adapt(&sql, &twice, &defaulted()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::DuplicateId);
}

#[test]
fn an_area_override_naming_two_derived_areas_is_refused() {
    // A second cluster whose barangay has the same name as B02's.
    let sql = String::from_utf8(post_qualification_overseas())
        .unwrap()
        .replace(
            "('B02','PEOPLES REPUBLIC OF BANGLADESH'),",
            "('B02','PEOPLES REPUBLIC OF BANGLADESH'),('B08','PEOPLES REPUBLIC OF BANGLADESH'),",
        )
        .replace(
            "('B02','P01','90','02','001','0001A'),",
            "('B02','P01','90','02','001','0001A'),('B08','B02','90','08','001','0001A'),",
        );
    let xlsx = defaults_workbook_with(|sheets| {
        sheet_mut(sheets, "areas").rows.push(row(
            "Areas",
            1,
            vec![
                ("name", json!("PEOPLES REPUBLIC OF BANGLADESH")),
                ("annotations.miru_trustee_servers", json!("trustee3")),
            ],
        ));
    });
    let refused = adapt(sql.as_bytes(), &xlsx, &defaulted()).unwrap_err();
    let problem = &refused.report.problems[0];
    assert_eq!(problem.code, Code::ConflictingColumns);
    assert!(
        problem.message.contains("more than one area"),
        "{problem:?}"
    );
}

#[test]
fn a_description_override_does_not_split_a_cluster_without_its_own_center() {
    // B07 has no polling center of its own; both its precinct rows use P01.
    let sql = String::from_utf8(post_qualification_overseas())
        .unwrap()
        .replace(
            "('B02','PEOPLES REPUBLIC OF BANGLADESH'),",
            "('B02','PEOPLES REPUBLIC OF BANGLADESH'),('B07','Cluster Seven'),",
        )
        .replace("('9002','City B'),", "('9002','City B'),('9007','City D'),")
        .replace("('90020001','DESTB'),", "('90020001','DESTB'),('90070001','DESTD'),")
        .replace(
            "('B02','P01','90','02','001','0001A'),",
            "('B02','P01','90','02','001','0001A'),('B07','P01','90','07','001','0001A'),('B07','P01','90','07','001','0002A'),",
        );
    let xlsx = defaults_workbook_with(|sheets| {
        set(
            &mut sheet_mut(sheets, "areas").rows[0],
            "description",
            json!("Overseas area"),
        );
    });
    let adapted = adapt(sql.as_bytes(), &xlsx, &defaulted()).unwrap();
    let areas = adapted.workbook.rows("areas");
    let seven: Vec<_> = areas
        .iter()
        .filter(|area| area.text("name") == Some("Cluster Seven"))
        .collect();
    assert_eq!(seven.len(), 1);
    assert_eq!(seven[0].text("description"), Some("Overseas area"));
}

#[test]
fn a_defaults_workbook_refuses_a_source_it_cannot_derive_elections_and_areas_from(
) {
    let sql = String::from_utf8(post_qualification_overseas()).unwrap();
    let xlsx = defaults_workbook();
    for (from, to, expected) in [
        ("`pop`", "`pop_missing`", Code::MissingField),
        ("`polling_centers`", "`centers_missing`", Code::MissingField),
        ("`allbgy`", "`allbgy_missing`", Code::MissingField),
        ("`allmun`", "`allmun_missing`", Code::MissingField),
        (
            "('B06','P01','90','06'",
            "('B06','P99','90','06'",
            Code::DanglingReference,
        ),
        (
            "('B06','KINGDOM OF THAILAND')",
            "('B07','KINGDOM OF THAILAND')",
            Code::DanglingReference,
        ),
        (
            "('9101','City C')",
            "('9102','City C')",
            Code::DanglingReference,
        ),
    ] {
        assert!(sql.contains(from), "{from}");
        let changed = sql.replace(from, to);
        let refused =
            adapt(changed.as_bytes(), &xlsx, &defaulted()).unwrap_err();
        assert_eq!(refused.report.problems[0].code, expected, "{from}");
    }
}

#[test]
fn post_qualification_renames_reach_keys_charsets_and_bare_table_paths() {
    let dump = crate::election_config::sql_dump::read_mysql_dump(
        b"CREATE TABLE `seats` (`DISTRICTCODE` text, `NUM_SEAT` int CHARACTER SET latin1, PRIMARY KEY (`NUM_SEAT`), UNIQUE KEY u (`NUM_SEAT`));\n",
    )
    .unwrap();
    let (dump, schema) = schema::normalize(dump).unwrap();
    assert_eq!(schema, SourceSchema::PostQualification);
    let seat = &dump.tables["seat"];
    assert_eq!(seat.columns, ["DISTRICTCODE", "ELIGIBLEAMOUNT"]);
    assert_eq!(seat.primary_key, ["ELIGIBLEAMOUNT"]);
    assert!(seat
        .unique_keys
        .iter()
        .all(|key| key == &["ELIGIBLEAMOUNT"]));
    assert!(seat.column_charsets.contains_key("ELIGIBLEAMOUNT"));

    let report = schema::source_names(
        Report::from(Problem::error(Code::MissingField, "SQL table seat", "x")),
        SourceSchema::PostQualification,
    );
    assert_eq!(report.problems[0].path, "SQL table seats");
}

#[test]
fn a_defaults_workbook_refuses_associations_and_unreadable_dates() {
    let sql = post_qualification_overseas();
    let mut options = defaulted();
    options.election_mappings = vec![ElectionMapping {
        workbook_row: 2,
        seat_rows: vec![1],
    }];
    let refused = adapt(&sql, &defaults_workbook(), &options).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::InvalidValue);
    assert!(refused.report.problems[0].path.ends_with("areaMappings"));

    let xlsx = defaults_workbook_with(|sheets| {
        set(
            &mut sheet_mut(sheets, "scheduledevents").rows[0],
            "date",
            json!("next tuesday"),
        );
    });
    let refused = adapt(&sql, &xlsx, &defaulted()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::InvalidValue);
    assert!(refused.report.problems[0].path.contains("ScheduledEvents"));
}

#[test]
fn a_defaults_workbook_refuses_ambiguous_cluster_posts_in_either_row_order() {
    let sql = String::from_utf8(post_qualification_overseas()).unwrap();
    let original = "('B06','P01','90','06','001','0001A'),('B06','P01','90','06','001','0002A')";
    let first = "('B06','P01','90','06','001','0001A')";
    let second = "('B06','P02','90','06','001','0002A')";
    assert!(sql.contains(original));
    let sql = sql.replace(",('B06','BANGKOK PE')", "").replace(
        "('P01','Post One')",
        "('P01','Post One'),('P02','Post Two')",
    );
    for rows in [format!("{first},{second}"), format!("{second},{first}")] {
        let source = sql.replace(original, &rows);
        let refused =
            adapt(source.as_bytes(), &defaults_workbook(), &defaulted())
                .unwrap_err();
        let problem = &refused.report.problems[0];
        assert_eq!(problem.code, Code::ConflictingColumns);
        assert_eq!(problem.path, "SQL table pop row 2 column POLLCENTER_CODE");
    }
}

#[test]
fn a_clusters_own_center_keeps_its_embassy_across_multiple_posts() {
    let sql = String::from_utf8(post_qualification_overseas()).unwrap();
    let original = "('B06','P01','90','06','001','0001A'),('B06','P01','90','06','001','0002A')";
    let first = "('B06','P01','90','06','001','0001A')";
    let second = "('B06','P02','90','06','001','0002A')";
    assert!(sql.contains(original));
    let sql = sql.replace(
        "('P01','Post One')",
        "('P01','Post One'),('P02','Post Two')",
    );
    for rows in [format!("{first},{second}"), format!("{second},{first}")] {
        let source = sql.replace(original, &rows);
        let adapted =
            adapt(source.as_bytes(), &defaults_workbook(), &defaulted())
                .unwrap();
        assert_eq!(adapted.summary.generated_rows["Elections"], 2);
        let area = adapted
            .workbook
            .rows("areas")
            .iter()
            .find(|row| row.text("external_id") == Some("barangay:B06"))
            .unwrap();
        assert_eq!(area.text("description"), Some("BANGKOK PE"));
        let voters: Vec<_> = adapted
            .workbook
            .rows("voters")
            .iter()
            .filter(|row| row.text("area.external_id") == Some("barangay:B06"))
            .collect();
        assert_eq!(voters.len(), 40);
        assert!(voters
            .iter()
            .all(|row| row.text("embassy") == Some("Bangkok PE")));
    }
}

#[test]
fn post_qualification_column_alias_collisions_are_refused() {
    for (table, source, legacy) in [
        ("seats", "NUM_SEAT", "ELIGIBLEAMOUNT"),
        ("seats", "PROC_CCS_CODE", "CCS_CODE"),
        ("pop", "VOTING_MODE", "MACHINE_TYPE"),
        ("trans_routes", "TYPE", "MACHINE_TYPE"),
    ] {
        for columns in [
            format!("`{source}` text, `{legacy}` text"),
            format!("`{legacy}` text, `{source}` text"),
        ] {
            for values in ["('1','2')", "('1','1')"] {
                let sql = format!(
                    "CREATE TABLE contests (ID text); CREATE TABLE `{table}` ({columns}); INSERT INTO `{table}` VALUES {values};"
                );
                let dump = crate::election_config::sql_dump::read_mysql_dump(
                    sql.as_bytes(),
                )
                .unwrap();
                let problem = schema::normalize(dump).unwrap_err();
                assert_eq!(problem.code, Code::ConflictingColumns);
                assert_eq!(
                    problem.path,
                    format!("SQL table {table} column {source}")
                );
            }
        }
    }
}

/// An `ElectionDefaults` sheet with these `(polling_place, column, value)` rows.
fn election_defaults(rows: &[(&str, &[(&str, &str)])]) -> Vec<u8> {
    let rows: Vec<Row> = rows
        .iter()
        .enumerate()
        .map(|(i, (place, cells))| {
            let mut cells: Vec<(&str, Value)> =
                cells.iter().map(|(c, v)| (*c, json!(v))).collect();
            cells.insert(0, ("polling_place", json!(place)));
            row("ElectionDefaults", i, cells)
        })
        .collect();
    defaults_workbook_with(|sheets| {
        sheets.push(rows_sheet("ElectionDefaults", rows))
    })
}

#[test]
fn election_defaults_name_elections_by_polling_place_pattern() {
    let sql = post_qualification_overseas();
    let xlsx = election_defaults(&[
        ("", &[("annotations.miru_election_name", "Vote")]),
        (
            "Post *",
            &[
                ("name", "General Election"),
                ("presentation.i18n.en.alias", "{place} – General Election"),
            ],
        ),
        // Matches nothing in this dump, which is not an error.
        ("*-T", &[("name", "Test Voting")]),
    ]);
    let adapted = adapt(&sql, &xlsx, &defaulted()).unwrap();
    let elections = adapted.workbook.rows("elections");
    assert_eq!(elections.len(), 1);
    let election = &elections[0];
    assert_eq!(
        election.text("presentation.i18n.en.name"),
        Some("General Election")
    );
    assert_eq!(
        election.text("presentation.i18n.en.alias"),
        Some("One – General Election")
    );
    assert_eq!(
        election.text("annotations.miru:election-name"),
        Some("Vote")
    );
    // The identity schedules use stays the polling place.
    assert_eq!(election.text("alias"), Some("Post One"));
    assert_eq!(
        election.text("external_id"),
        Some("center:P01:context:Post One")
    );
}

#[test]
fn a_whole_polling_place_beats_a_pattern_and_reads_as_its_embassy() {
    let sql = post_qualification_overseas();
    let xlsx = election_defaults(&[
        ("Post *", &[("name", "Pattern")]),
        ("Post One", &[("name", "Exact {place}")]),
    ]);
    let adapted = adapt(&sql, &xlsx, &defaulted()).unwrap();
    assert_eq!(
        adapted.workbook.rows("elections")[0].text("presentation.i18n.en.name"),
        Some("Exact Post ONE")
    );
}

#[test]
fn election_defaults_refuse_what_they_cannot_say() {
    let sql = post_qualification_overseas();
    for (rows, expected) in [
        (
            vec![("Post*", [("name", "A")]), ("* One", [("name", "B")])],
            "matches two patterns equally",
        ),
        (
            vec![("Post *", [("name", "A")]), ("Post *", [("name", "B")])],
            "one row at most",
        ),
        (vec![("*a*", [("name", "A")])], "one * at most"),
        (vec![("Post *", [("alias", "A")])], "set its name instead"),
    ] {
        let rows: Vec<(&str, &[(&str, &str)])> = rows
            .iter()
            .map(|(place, cells)| (*place, cells.as_slice()))
            .collect();
        let refused =
            adapt(&sql, &election_defaults(&rows), &defaulted()).unwrap_err();
        assert!(
            refused.report.problems[0].message.contains(expected),
            "{expected}: {:?}",
            refused.report.problems
        );
    }
}

#[test]
fn a_supplemental_parameters_sheet_reaches_the_realm() {
    let sql = post_qualification_overseas();
    let xlsx = defaults_workbook_with(|sheets| {
        sheets.push(rows_sheet(
            "Parameters",
            vec![row(
                "Parameters",
                0,
                vec![
                    ("type", json!("settings")),
                    ("key", json!("keycloak_event_realm.displayName")),
                    ("value", json!("Election Office")),
                ],
            )],
        ))
    });
    let adapted = adapt(&sql, &xlsx, &defaulted()).unwrap();
    let built = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    // After the name derived from the event, so it wins.
    assert_eq!(
        built.realm_patch.patch["displayName"],
        json!("Election Office")
    );
}

fn built_with(
    change: impl FnOnce(&mut Vec<Sheet>),
) -> crate::election_config::Bundle {
    let adapted = adapt(
        &post_qualification_overseas(),
        &defaults_workbook_with(change),
        &defaulted(),
    )
    .unwrap();
    build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap()
}

#[test]
fn a_contests_sheet_gives_contests_what_the_dump_lacks() {
    let built = built_with(|sheets| {
        sheets.push(rows_sheet(
            "Contests",
            vec![row(
                "Contests",
                0,
                vec![
                    ("description", json!("Vote for no more than {max_votes}")),
                    (
                        "presentation.i18n.en.description",
                        json!("Vote for no more than {max_votes}"),
                    ),
                ],
            )],
        ))
    });
    let contests = built.export["contests"].as_array().unwrap();
    assert!(!contests.is_empty());
    for contest in contests {
        let expected =
            format!("Vote for no more than {}", contest["max_votes"]);
        assert_eq!(contest["description"], json!(expected));
        assert_eq!(
            contest["presentation"]["i18n"]["en"]["description"],
            json!(expected)
        );
    }
}

#[test]
fn a_contests_row_cannot_change_what_the_source_decides() {
    let sql = post_qualification_overseas();
    let xlsx = defaults_workbook_with(|sheets| {
        sheets.push(rows_sheet(
            "Contests",
            vec![row("Contests", 0, vec![("max_votes", json!(3))])],
        ))
    });
    let refused = adapt(&sql, &xlsx, &defaulted()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::ConflictingColumns);
}

#[test]
fn templates_and_reports_pass_through_with_reports_named_by_alias() {
    let built = built_with(|sheets| {
        sheets.push(rows_sheet(
            "Templates",
            vec![row(
                "Templates",
                0,
                vec![
                    ("alias", json!("results")),
                    ("template.document", json!("<p>{{title}}</p>")),
                ],
            )],
        ));
        sheets.push(rows_sheet(
            "Reports",
            vec![row(
                "Reports",
                0,
                vec![
                    ("report_type", json!("ELECTORAL_RESULTS")),
                    ("election_alias", json!("Post One")),
                    ("template.alias", json!("results")),
                ],
            )],
        ));
    });
    assert_eq!(built.templates.len(), 1);
    let reports = built.reports.as_ref().unwrap();
    assert_eq!(reports.rows.len(), 1);
    let column = reports
        .columns
        .iter()
        .position(|c| c == "election_id")
        .unwrap();
    let election = built.export["elections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["alias"] == json!("Post One"))
        .unwrap();
    assert_eq!(reports.rows[0][column], election["id"].as_str().unwrap());
}

/// A workbook with a MessageTemplates tab (meta#15596) converts, and its
/// templates reach the build as they would from any workbook (meta#15610).
#[test]
fn message_templates_pass_through_the_conversion() {
    let message = |number: usize, channel: &str, body: &str| {
        let mut cells = vec![
            ("alias", json!("historical_otp")),
            ("name", json!("One-time code")),
            ("type", json!("OTP")),
            ("channel", json!(channel)),
            ("language", json!("en")),
            ("body", json!(body)),
        ];
        if channel == "email" {
            cells.push(("subject", json!("Your OTP")));
        }
        row("MessageTemplates", number, cells)
    };
    let change = |sheets: &mut Vec<Sheet>| {
        sheets.push(rows_sheet(
            "MessageTemplates",
            vec![
                message(0, "email", "Your OTP is {{code}}"),
                message(1, "sms", "OTP {{code}}"),
            ],
        ))
    };
    let adapted = adapt(
        &post_qualification_overseas(),
        &defaults_workbook_with(change),
        &defaulted(),
    )
    .unwrap();
    assert_eq!(
        adapted
            .workbook
            .rows(crate::election_config::sheet::SHEET_MESSAGE_TEMPLATES)
            .len(),
        2
    );
    let built = built_with(change);
    assert!(
        built.templates.iter().any(|t| t.alias == "historical_otp"),
        "the MessageTemplates tab reaches the build"
    );
}

#[test]
fn a_realm_in_the_workbook_is_the_one_its_settings_apply_to() {
    let source_event = "6ca52ac1-42f1-4f84-ba87-83f475b4e0d4";
    let realm = json!({
        "id": "keycloak-own-id",
        "realm": format!("tenant-t-event-{source_event}"),
        "displayName": "Source Event",
        "clients": [{"clientId": "voting-portal", "rootUrl": format!("https://vote.example.org/{source_event}")}]
    });
    let built = built_with(|sheets| {
        sheets.push(rows_sheet(
            "Parameters",
            vec![
                row(
                    "Parameters",
                    0,
                    vec![
                        ("type", json!("settings")),
                        ("key", json!("keycloak_event_realm")),
                        ("value", realm),
                    ],
                ),
                row(
                    "Parameters",
                    1,
                    vec![
                        ("type", json!("settings")),
                        (
                            "key",
                            json!("keycloak_event_realm.registrationAllowed"),
                        ),
                        ("value", json!(true)),
                    ],
                ),
            ],
        ))
    });
    let emitted = &built.export["keycloak_event_realm"];
    let event_id = built.export["election_event"]["id"].as_str().unwrap();
    assert_eq!(emitted["displayName"], json!("Synthetic Event"));
    assert_eq!(emitted["registrationAllowed"], json!(true));
    assert_eq!(
        emitted["realm"].as_str().unwrap(),
        format!(
            "tenant-{}-event-{event_id}",
            built.export["tenant_id"].as_str().unwrap()
        )
    );
    assert_eq!(
        emitted["clients"][0]["rootUrl"],
        json!(format!("https://vote.example.org/{event_id}"))
    );
    assert!(!built
        .warnings
        .problems
        .iter()
        .any(|w| w.message.contains("no base export")));
}

/// What a ballot shows and how it counts, without the identifiers and the
/// numbering a plan assigns afresh.
///
/// Contests and candidates are compared in their ballot order, which the plan
/// keeps while renumbering `sort_order` from zero; a null and the default it
/// stands for (one column, no cap per type) count as the same.
fn ballot_of(export: &Value) -> Value {
    fn strip(value: &Value) -> Value {
        match value {
            Value::Object(map) => Value::Object(
                map.iter()
                    .filter(|(key, _)| {
                        !(key.as_str() == "id"
                            || key.ends_with("_id")
                            || key.ends_with("_at")
                            || key.as_str() == "sort_order")
                    })
                    .map(|(key, value)| {
                        let value = match (key.as_str(), value) {
                            ("columns", Value::Null) => json!(1),
                            ("max_selections_per_type", Value::Null) => {
                                json!(0)
                            }
                            _ => strip(value),
                        };
                        (key.clone(), value)
                    })
                    .collect(),
            ),
            Value::Array(items) => {
                Value::Array(items.iter().map(strip).collect())
            }
            other => other.clone(),
        }
    }
    let ordered = |key: &str| {
        let mut items = export[key].as_array().cloned().unwrap_or_default();
        items.sort_by_key(|item| {
            item["presentation"]["sort_order"]
                .as_i64()
                .unwrap_or(i64::MAX)
        });
        Value::Array(items.iter().map(strip).collect())
    };
    json!({"contests": ordered("contests"), "candidates": ordered("candidates")})
}

#[test]
fn a_converted_event_opened_in_the_wizard_builds_the_same_ballot() {
    use crate::election_config::architect::{compile_plan, Compile, Trustee};
    use crate::election_config::plan_from_workbook::plan_from_workbook;

    let (sql, xlsx) = fixture();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let templates = TemplateSet::builtin().unwrap();
    let options = BuildOptions::default();
    let direct =
        build(&adapted.workbook, &templates, &options, &Sources::default())
            .unwrap();

    let mut read = plan_from_workbook(&adapted.workbook).unwrap();
    // The wizard asks for trustees before it compiles; the workbook may carry
    // them, and this one does not.
    read.plan.trustees = ["trustee-a", "trustee-b"]
        .map(|name| Trustee {
            name: name.into(),
            email: format!("{name}@example.test"),
        })
        .to_vec();
    let compiled = compile_plan(Compile {
        plan: &read.plan,
        templates: &templates,
        options: &options,
        profile: None,
        sources: Some(&read.sources),
    })
    .unwrap();

    assert_eq!(
        ballot_of(&compiled.bundle.export),
        ballot_of(&direct.export)
    );
    // Ballot behaviour the template supplies, not the plan's own defaults.
    assert_eq!(
        compiled.bundle.export["contests"][0]["tally_configuration"]
            ["tie_breaking_policy"],
        direct.export["contests"][0]["tally_configuration"]
            ["tie_breaking_policy"]
    );
    assert_eq!(
        compiled.bundle.export["election_event"]["annotations"],
        direct.export["election_event"]["annotations"]
    );
}

#[test]
fn wizard_edits_of_a_converted_event_win_over_its_source_cells() {
    use crate::election_config::architect::{compile_plan, Compile, Trustee};
    use crate::election_config::plan_from_workbook::plan_from_workbook;

    let (sql, xlsx) = fixture();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    // An export's event texts as one object per language, because its portal
    // keys are dotted.
    let mut sheets = adapted.workbook.sheets().to_vec();
    let event = sheets
        .iter_mut()
        .find(|s| s.key == "electionevent")
        .unwrap();
    let row = &mut event.rows[0];
    row.cells
        .retain(|(column, _)| !column.starts_with("presentation.i18n."));
    row.cells.push((
        "presentation.i18n.en".into(),
        json!({
            "name": "Source name",
            "description": null,
            "votingPortal:breadcrumbSteps.electionList": "Ballot List",
        }),
    ));
    row.cells
        .retain(|(column, _)| column != "presentation.ceremonies_policy");
    row.cells.push((
        "presentation.ceremonies_policy".into(),
        json!("automated-ceremonies"),
    ));
    let workbook = Workbook::new(sheets).unwrap();

    let mut read = plan_from_workbook(&workbook).unwrap();
    assert_eq!(read.plan.name.get("en"), Some("Source name"));
    assert_eq!(
        read.plan.ceremony_policy,
        crate::types::ceremonies::CeremoniesPolicy::AUTOMATED_CEREMONIES
    );
    read.plan.name =
        crate::election_config::architect::Translated::new("Edited name");
    read.plan.ceremony_policy =
        crate::types::ceremonies::CeremoniesPolicy::MANUAL_CEREMONIES;
    read.plan.trustees = ["trustee-a", "trustee-b"]
        .map(|name| Trustee {
            name: name.into(),
            email: format!("{name}@example.test"),
        })
        .to_vec();
    let templates = TemplateSet::builtin().unwrap();
    let compiled = compile_plan(Compile {
        plan: &read.plan,
        templates: &templates,
        options: &BuildOptions::default(),
        profile: None,
        sources: Some(&read.sources),
    })
    .unwrap();

    let english =
        &compiled.bundle.export["election_event"]["presentation"]["i18n"]["en"];
    assert_eq!(english["name"], "Edited name");
    assert_eq!(
        english["votingPortal:breadcrumbSteps.electionList"],
        "Ballot List"
    );
    assert_eq!(
        compiled.bundle.export["election_event"]["presentation"]
            ["ceremonies_policy"],
        "manual-ceremonies"
    );
}
/// The historical SQL+XLSX conversion's importable zip passes the OVCS v11
/// importer's gate, which a `v10.0.0` label made it fail before any field was
/// read. Deserializing and validating alone, as the test above does, cannot
/// see that.
#[test]
fn the_historical_conversion_passes_the_v11_importer_gate() {
    use crate::election_config::import_gate;
    let (sql, xlsx) = fixture();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &adapted.workbook,
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(bundle.export["version"], json!("v11.0.0"));
    let layout = archive::layout(&bundle);
    import_gate::assert_v11_admits_cleanly_and_v10_warns(
        &import_gate::event_member(&layout.importable),
    );
}

/// A historical source's supplemental workbook may state the event's signing
/// configuration in the same `SigningRules`/`SigningChecks` sheets any
/// workbook uses. They are carried to the build as they are, and an empty
/// rules sheet stays an explicit "no rules". Before, such a sheet was refused
/// as unrecognized, so the conversion could not carry a policy at all.
#[test]
fn a_supplemental_workbooks_signing_sheets_reach_the_bundle() {
    use crate::election_config::signing_sheet::PlannedSigning;
    use crate::election_config::xlsx::read_xlsx;
    let (sql, xlsx) = fixture();
    let signing = PlannedSigning {
        rules: Some(vec![serde_json::from_value(json!({
            "action": "open-voting", "requirement": "required", "signatures": 2,
            "requester_signing": "not-allowed", "expires_minutes": 30
        }))
        .unwrap()]),
        checks: Some(
            serde_json::from_value(json!({
                "revocation_check": "check", "crl_unavailable": "refuse",
                "registration": "security-officer-only", "post_binding": "one-post"
            }))
            .unwrap(),
        ),
        ..Default::default()
    };
    let with = |signing: &PlannedSigning| {
        let mut sheets = read_xlsx(&xlsx).unwrap().sheets().to_vec();
        sheets.extend(signing.sheets());
        write_xlsx(&Workbook::new(sheets).unwrap()).unwrap()
    };
    let templates = TemplateSet::builtin().unwrap();
    let convert = |workbook: &[u8]| {
        let adapted = adapt(&sql, workbook, &reviewed()).unwrap();
        build(
            &adapted.workbook,
            &templates,
            &BuildOptions::default(),
            &Sources::default(),
        )
        .unwrap()
        .export
    };
    let export = convert(&with(&signing));
    assert_eq!(
        PlannedSigning::from_export(&export).unwrap(),
        signing,
        "the conversion carries the policy as stated"
    );
    let layout = archive::layout(
        &build(
            &adapt(&sql, &with(&signing), &reviewed()).unwrap().workbook,
            &templates,
            &BuildOptions::default(),
            &Sources::default(),
        )
        .unwrap(),
    );
    crate::election_config::import_gate::assert_v11_admits_cleanly_and_v10_warns(
        &crate::election_config::import_gate::event_member(&layout.importable),
    );

    let empty = PlannedSigning {
        rules: Some(vec![]),
        ..Default::default()
    };
    let export = convert(&with(&empty));
    assert_eq!(export["signing_rules"], json!([]));
    assert!(export.get("signing_checks").is_none_or(|v| v.is_null()));

    let export = convert(&xlsx);
    assert!(PlannedSigning::from_export(&export).unwrap().is_empty());
}

#[test]
fn messaging_configuration_survives_historical_direct_and_wizard_routes() {
    use crate::election_config::{
        architect, plan_from_workbook::plan_from_workbook,
    };
    let (sql, xlsx) = fixture();
    let config = json!({"version": 1, "channels": [
        {"channel": "SMS", "account_id": "sms-account", "purposes": ["OTP", "NOTICE"], "templates": [], "out_of_window": "DISABLED"},
        {"channel": "EMAIL", "account_id": "email-account", "purposes": ["OTP", "NOTICE"], "templates": [], "out_of_window": "DISABLED"}
    ], "election_channels": {}});
    let xlsx = changed_workbook(&xlsx, |sheets| {
        sheets.push(rows_sheet(
            "Parameters",
            vec![row(
                "Parameters",
                0,
                vec![
                    ("key", json!("messaging_config")),
                    ("value", config.clone()),
                ],
            )],
        ));
    });
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let templates = TemplateSet::builtin().unwrap();
    let sources = Sources::default();
    let run = |book: &Workbook| {
        build(book, &templates, &BuildOptions::default(), &sources).unwrap()
    };
    let direct = run(&adapted.workbook);
    assert_eq!(direct.export["messaging_config"], config);
    let read = plan_from_workbook(&adapted.workbook).unwrap();
    let saved =
        architect::read_plan_value(serde_json::to_value(&read.plan).unwrap())
            .unwrap();
    let workbook = architect::to_workbook(&saved.plan, &sources).unwrap();
    let wizard = run(&workbook);
    assert_eq!(wizard.export["messaging_config"], config);
    for bundle in [direct, wizard] {
        let native: crate::election_config::ImportElectionEventSchema =
            serde_json::from_value(bundle.export).unwrap();
        assert_eq!(native.messaging_config, Some(config.clone()));
    }
}

fn voter_overlay(rows: Vec<Row>) -> Vec<u8> {
    let (_, xlsx) = overseas_voter_fixture("", "");
    let workbook = crate::election_config::xlsx::read_xlsx(&xlsx).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    sheets.push(rows_sheet("Voters", rows));
    write_xlsx(&Workbook::new(sheets).unwrap()).unwrap()
}

#[test]
fn historical_voter_overlay_preserves_accounts_through_direct_wizard_and_saved_delivery(
) {
    use crate::election_config::architect::{compile_plan, Compile, Trustee};
    use crate::election_config::plan_from_workbook::plan_from_workbook;

    let (sql, _) = overseas_voter_fixture("", "");
    let xlsx = voter_overlay(vec![
        row(
            "Voters",
            0,
            vec![
                ("username", json!("v-0000")),
                ("email", json!("synthetic@example.test")),
                ("email_verified", json!(false)),
                ("enabled", json!(false)),
                (
                    "authorized-election-ids",
                    json!(["center:P01:context:e1", "center:P01:context:e1"]),
                ),
            ],
        ),
        row(
            "Voters",
            1,
            vec![
                ("username", json!("v-0001")),
                ("email_verified", json!(true)),
            ],
        ),
    ]);
    let adapted = adapt(&sql, &xlsx, &preserving()).unwrap();
    let templates = TemplateSet::builtin().unwrap();
    let options = BuildOptions::default();
    let direct =
        build(&adapted.workbook, &templates, &options, &Sources::default())
            .unwrap();
    let mut read = plan_from_workbook(&adapted.workbook).unwrap();
    read.plan.trustees = ["trustee-a", "trustee-b"]
        .map(|name| Trustee {
            name: name.into(),
            email: format!("{name}@example.test"),
        })
        .to_vec();
    let compiled = compile_plan(Compile {
        plan: &read.plan,
        templates: &templates,
        options: &options,
        profile: None,
        sources: Some(&read.sources),
    })
    .unwrap();
    let delivery = archive::delivery(&compiled.layout).unwrap();
    let opened = crate::election_config::open::open(&delivery.bytes).unwrap();
    let rebuilt = compile_plan(Compile {
        plan: &opened.plan,
        templates: &templates,
        options: &options,
        profile: None,
        sources: Some(&opened.sources),
    })
    .unwrap();
    for bundle in [&direct, &compiled.bundle, &rebuilt.bundle] {
        let voters = &bundle.voters;
        assert_eq!(voters.rows.len(), 80);
        let value = |username: &str, field: &str| {
            let row = voters
                .rows
                .iter()
                .find(|r| r[voters.column("username").unwrap()] == username)
                .unwrap();
            row[voters.column(field).unwrap()].clone()
        };
        assert_eq!(value("v-0000", "email"), "synthetic@example.test");
        assert_eq!(value("v-0000", "enabled"), "false");
        assert_eq!(value("v-0000", "email_verified"), "false");
        // An official voter is never assigned an election: the area, one
        // Post, decides (meta#15602).
        assert_eq!(value("v-0000", "authorized-election-ids"), "");
        assert_eq!(value("v-0000", "first_name"), "First0");
        assert_eq!(value("v-0000", "area_name"), "KINGDOM OF THAILAND");
        assert_eq!(value("v-0001", "email"), "");
        assert_eq!(value("v-0001", "email_verified"), "true");
        assert_eq!(value("v-0002", "enabled"), "true");
        assert_eq!(value("v-0002", "email_verified"), "false");
        assert_eq!(value("v-0002", "authorized-election-ids"), "");
    }
}

#[test]
fn historical_voter_overlay_rejects_duplicate_and_unknown_usernames() {
    let (sql, _) = overseas_voter_fixture("", "");
    for (names, code) in [
        (vec!["v-0000", "v-0000"], Code::DuplicateId),
        (vec!["unknown"], Code::DanglingReference),
    ] {
        let rows = names
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                row(
                    "Voters",
                    i,
                    vec![
                        ("username", json!(name)),
                        ("email", json!("synthetic@example.test")),
                    ],
                )
            })
            .collect();
        let refused =
            adapt(&sql, &voter_overlay(rows), &preserving()).unwrap_err();
        assert_eq!(refused.report.problems[0].code, code);
        assert_eq!(
            refused.report.problems[0]
                .at
                .as_ref()
                .unwrap()
                .column
                .as_deref(),
            Some("username")
        );
    }
}

#[test]
fn historical_voter_overlay_protects_source_identity_area_and_unrequested_attributes(
) {
    let (sql, _) = overseas_voter_fixture("", "");
    for field in [
        "id",
        "first_name",
        "last_name",
        "middleName",
        "dateOfBirth",
        "country",
        "embassy",
        "area.external_id",
        "area_name",
        "source_country",
        "password",
        "passport",
    ] {
        let xlsx = voter_overlay(vec![row(
            "Voters",
            0,
            vec![("username", json!("v-0000")), (field, json!("replacement"))],
        )]);
        let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
        assert_eq!(
            refused.report.problems[0].code,
            Code::ConflictingColumns,
            "{field}"
        );
        assert_eq!(
            refused.report.problems[0]
                .at
                .as_ref()
                .unwrap()
                .column
                .as_deref(),
            Some(field)
        );
    }
}

#[test]
fn historical_voter_overlay_requires_preserving_census_and_valid_flags() {
    let (sql, _) = overseas_voter_fixture("", "");
    let xlsx = voter_overlay(vec![row(
        "Voters",
        0,
        vec![("username", json!("v-0000")), ("enabled", json!(false))],
    )]);
    let refused = adapt(&sql, &xlsx, &reviewed()).unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::NotApproved);
    for field in ["enabled", "email_verified"] {
        let xlsx = voter_overlay(vec![row(
            "Voters",
            0,
            vec![("username", json!("v-0000")), (field, json!("typo"))],
        )]);
        let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
        assert_eq!(refused.report.problems[0].code, Code::InvalidValue);
        assert_eq!(
            refused.report.problems[0]
                .at
                .as_ref()
                .unwrap()
                .column
                .as_deref(),
            Some(field)
        );
    }
}

#[test]
fn historical_voter_overlay_refuses_unknown_elections_at_build() {
    let (sql, _) = overseas_voter_fixture("", "");
    let xlsx = voter_overlay(vec![row(
        "Voters",
        0,
        vec![
            ("username", json!("v-0000")),
            ("authorized-election-ids", json!(["unknown-election"])),
        ],
    )]);
    let adapted = adapt(&sql, &xlsx, &preserving()).unwrap();
    let report = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap_err();
    assert!(report
        .problems
        .iter()
        .any(|problem| problem.code == Code::DanglingReference
            && problem.path.contains("authorized-election-ids")));
}

#[test]
fn empty_or_blank_historical_voter_overlays_leave_the_census_unchanged() {
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let original = adapt(&sql, &xlsx, &preserving()).unwrap();
    let templates = TemplateSet::builtin().unwrap();
    let options = BuildOptions::default();
    let baseline = build(
        &original.workbook,
        &templates,
        &options,
        &Sources::default(),
    )
    .unwrap();
    for rows in [
        vec![],
        vec![row(
            "Voters",
            0,
            vec![
                ("username", json!("v-0000")),
                ("email", json!("")),
                ("email_verified", json!("")),
                ("enabled", json!("")),
                ("authorized-election-ids", json!("")),
            ],
        )],
    ] {
        let adapted = adapt(&sql, &voter_overlay(rows), &preserving()).unwrap();
        let built =
            build(&adapted.workbook, &templates, &options, &Sources::default())
                .unwrap();
        assert_eq!(built.voters, baseline.voters);
    }
}

#[test]
fn historical_voter_overlay_accepts_documented_flag_spellings() {
    let (sql, _) = overseas_voter_fixture("", "");
    let cases = [
        (json!(true), "true"),
        (json!(false), "false"),
        (json!(" YES "), "true"),
        (json!("no"), "false"),
        (json!("x"), "true"),
        (json!("1"), "true"),
        (json!("0"), "false"),
        (json!(1), "true"),
        (json!(0), "false"),
    ];
    let rows = cases
        .iter()
        .enumerate()
        .map(|(i, (flag, _))| {
            row(
                "Voters",
                i,
                vec![
                    ("username", json!(format!("v-{i:04}"))),
                    ("enabled", flag.clone()),
                    ("email_verified", flag.clone()),
                ],
            )
        })
        .collect();
    let adapted = adapt(&sql, &voter_overlay(rows), &preserving()).unwrap();
    let built = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let username = built.voters.column("username").unwrap();
    for (i, (_, expected)) in cases.iter().enumerate() {
        let row = built
            .voters
            .rows
            .iter()
            .find(|row| row[username] == format!("v-{i:04}"))
            .unwrap();
        for field in ["enabled", "email_verified"] {
            assert_eq!(
                row[built.voters.column(field).unwrap()],
                *expected,
                "case {i}, {field}"
            );
        }
    }
}

#[test]
fn historical_voter_overlay_rejects_mistyped_accounts_and_missing_join_keys() {
    let (sql, _) = overseas_voter_fixture("", "");
    // Each refusal differs from a valid source username and account value by
    // one field, so it proves the account boundary rather than a broken fixture.
    for (field, value, code) in [
        ("enabled", json!(2), Code::InvalidValue),
        ("enabled", json!(0.5), Code::InvalidValue),
        ("email_verified", json!([]), Code::InvalidValue),
        (
            "email_verified",
            json!({"enabled": true}),
            Code::InvalidValue,
        ),
        ("email", json!(true), Code::InvalidValue),
        ("email", json!(42), Code::InvalidValue),
        ("username", json!(""), Code::MissingField),
    ] {
        let mut cells = vec![
            ("username", json!("v-0000")),
            ("email", json!("synthetic@example.test")),
        ];
        cells.retain(|(column, _)| *column != field);
        cells.push((field, value));
        let xlsx = voter_overlay(vec![row("Voters", 0, cells)]);
        let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
        let problem = &refused.report.problems[0];
        assert_eq!(problem.code, code, "{field}");
        assert_eq!(problem.at.as_ref().unwrap().column.as_deref(), Some(field));
    }
}

#[test]
fn voter_restriction_review_rejects_null_and_malformed_historical_members() {
    let (sql, _) = overseas_voter_fixture("", "");
    for value in [
        json!(null),
        json!("null"),
        json!(["center:P01:context:e1", null]),
        json!([true]),
        json!([{}]),
        json!([[]]),
        json!("||"),
    ] {
        let xlsx = voter_overlay(vec![row(
            "Voters",
            0,
            vec![
                ("username", json!("v-0000")),
                ("authorized-election-ids", value.clone()),
            ],
        )]);
        let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
        let problem = &refused.report.problems[0];
        assert_eq!(problem.code, Code::InvalidValue, "{value}");
        assert_eq!(
            problem.at.as_ref().unwrap().column.as_deref(),
            Some("authorized-election-ids")
        );
    }
}

#[test]
fn candidate_supplements_preserve_localization_and_zero_order() {
    let mut candidates = BTreeMap::from([(
        "candidate-1".to_string(),
        row(
            "Candidates",
            0,
            vec![
                ("external_id", json!("candidate-1")),
                ("annotations.miru:candidate-id", json!("0007")),
                ("presentation.sort_order", json!(1)),
            ],
        ),
    )]);
    let supplement = row(
        "Candidates",
        0,
        vec![
            ("source_candidate_id", json!("0007")),
            ("presentation.sort_order", json!(0)),
            ("presentation.i18n.tl.name", json!("Pangalan")),
        ],
    );
    apply_test_candidate_rows(&[supplement], &mut candidates).unwrap();
    let candidate = &candidates["candidate-1"];
    assert_eq!(candidate.get("presentation.sort_order"), Some(&json!(0)));
    assert_eq!(
        candidate.get("presentation.i18n.tl.name"),
        Some(&json!("Pangalan"))
    );
    assert_eq!(candidate.text("external_id"), Some("candidate-1"));
}

#[test]
fn candidate_supplements_reject_unknown_duplicate_and_source_overrides() {
    let make = || {
        BTreeMap::from([(
            "candidate-1".to_string(),
            row(
                "Candidates",
                0,
                vec![("annotations.miru:candidate-id", json!("0007"))],
            ),
        )])
    };
    let row_for = |id: &str| {
        row(
            "Candidates",
            0,
            vec![
                ("source_candidate_id", json!(id)),
                ("presentation.sort_order", json!(0)),
            ],
        )
    };
    assert!(
        apply_test_candidate_rows(&[row_for("missing")], &mut make()).is_err()
    );
    assert!(apply_test_candidate_rows(
        &[row_for("0007"), row_for("0007")],
        &mut make()
    )
    .is_err());
    let mut forbidden = row_for("0007");
    set(&mut forbidden, "external_id", json!("replacement"));
    assert!(apply_test_candidate_rows(&[forbidden], &mut make()).is_err());
}

#[test]
fn candidate_supplements_survive_historical_conversion_and_build() {
    use crate::election_config::{
        architect, plan_from_workbook::plan_from_workbook,
        workbook_photo::test_png_url,
    };

    let (sql, bytes) = fixture();
    let workbook = read_xlsx(&bytes).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    sheets.push(rows_sheet(
        "Candidates",
        vec![row(
            "Candidates",
            0,
            vec![
                ("source_candidate_id", json!("0007")),
                ("presentation.sort_order", json!(0)),
                ("presentation.i18n.tl.name", json!("Pangalan")),
                ("labels", json!({"group": "example"})),
                ("image_data_url", json!(test_png_url(4, 3))),
            ],
        )],
    ));
    let xlsx = write_xlsx(&Workbook::new(sheets).unwrap()).unwrap();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let templates = TemplateSet::builtin().unwrap();
    let bundle = build(
        &adapted.workbook,
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let candidate = &bundle.export["candidates"][0];
    let read = plan_from_workbook(&adapted.workbook)
        .expect("the same workbook can open in the wizard");
    let opened = &read.plan.elections[0].contests[0].candidates[0];
    assert!(!opened.columns.contains_key("image_data_url"));

    // openFromHistorical returns plan JSON that compilePlan reads back.
    let mut plan =
        architect::read_plan_value(serde_json::to_value(&read.plan).unwrap())
            .unwrap()
            .plan;
    let photo = plan.elections[0].contests[0].candidates[0]
        .image
        .as_ref()
        .expect("the wizard retained the pixels");
    assert_eq!(bundle.images.len(), 1);
    let file = &bundle.images[0];
    assert_eq!(file.bytes, photo.bytes);
    assert_eq!(file.file_name, photo.file_name);
    assert!(file.file_name.starts_with("candidate-photo-"));
    assert!(file.file_name.ends_with(".png"));
    // The rc.29 importer uses the image member's basename as both a temp
    // prefix and suffix and inserts 12 random bytes between them.
    let entry = file.entry_name();
    let basename = entry.strip_prefix("images/").unwrap();
    assert_eq!(basename.len(), 98);
    assert!(2 * basename.len() + 12 <= 255);
    assert_eq!(
        candidate["image_document_id"].as_str(),
        Some(file.document_id.as_str())
    );
    assert_eq!(
        candidate["presentation"]["urls"],
        json!([
            {"is_image": true, "url": file.public_path(&bundle.tenant_id)}
        ])
    );
    assert!(candidate.get("image_data_url").is_none());
    assert_eq!(candidate["presentation"]["sort_order"], json!(0));
    assert_eq!(
        candidate["presentation"]["i18n"]["tl"]["name"],
        json!("Pangalan")
    );
    assert_eq!(candidate["annotations"]["miru:candidate-id"], json!("0007"));

    // The wizard supplies the trustees missing from the historical fixture.
    plan.trustees = ["trustee-a", "trustee-b"]
        .map(|name| architect::Trustee {
            name: name.into(),
            email: format!("{name}@example.test"),
        })
        .to_vec();
    plan.trustee_threshold = 2;
    let tenant_id = "00000000-0000-4000-8000-000000000042";
    let options = BuildOptions {
        tenant_id: Some(tenant_id.into()),
        ..BuildOptions::default()
    };
    let compile = |plan: &architect::Blueprint| {
        architect::compile_plan(architect::Compile {
            plan,
            templates: &templates,
            options: &options,
            profile: None,
            sources: Some(&read.sources),
        })
    };
    let compiled = compile(&plan).expect("the wizard can compile the photo");
    assert_eq!(compiled.bundle.tenant_id, tenant_id);
    assert_eq!(compiled.bundle.images, bundle.images);
    assert!(compiled.layout.importable.iter().any(|entry| {
        entry.name == file.entry_name() && entry.bytes == file.bytes
    }));
    let compiled_candidate = &compiled.bundle.export["candidates"][0];
    assert!(compiled_candidate.get("image_data_url").is_none());
    assert_eq!(compiled_candidate["labels"]["group"], "example");
    assert_eq!(
        compiled_candidate["image_document_id"],
        candidate["image_document_id"]
    );
    let url = format!(
        "tenant-{tenant_id}/document-{}/{}",
        file.document_id, file.file_name
    );
    assert_eq!(
        compiled_candidate["presentation"]["urls"],
        json!([{"is_image": true, "url": url}])
    );

    plan.elections[0].contests[0].candidates[0]
        .columns
        .insert("image_data_url".into(), json!(test_png_url(1, 1)));
    let conflict = compile(&plan).expect_err("two photo sources must conflict");
    assert!(conflict.errors().any(|problem| {
        problem.id.as_deref() == Some("candidate.inline-photo")
            && problem.message.contains("not both")
    }));

    let duplicate = build(
        &adapted.workbook,
        &templates,
        &BuildOptions {
            images: vec![file.clone()],
            ..BuildOptions::default()
        },
        &Sources::default(),
    )
    .err()
    .expect("a separately attached photo cannot override the inline photo");
    assert!(duplicate.errors().any(|problem| {
        problem.id.as_deref() == Some("candidate.inline-photo")
            && problem.message.contains("only one photo")
    }));

    let mut sheets = adapted.workbook.sheets().to_vec();
    let row = &mut sheets
        .iter_mut()
        .find(|sheet| sheet.key == "candidates")
        .unwrap()
        .rows[0];
    set(
        row,
        "image_data_url",
        json!("https://invalid.example/photo.png"),
    );
    let invalid = Workbook::new(sheets).unwrap();
    let direct = build(
        &invalid,
        &templates,
        &BuildOptions::default(),
        &Sources::default(),
    )
    .err()
    .expect("direct build refuses an invalid photo without a partial archive");
    let wizard = plan_from_workbook(&invalid)
        .err()
        .expect("wizard refuses the same invalid photo");
    for report in [direct, wizard] {
        let photo = report
            .errors()
            .find(|problem| {
                problem.id.as_deref() == Some("candidate.inline-photo")
            })
            .expect("the problem points to the candidate photo");
        assert_eq!(
            photo.at.as_ref().unwrap().column.as_deref(),
            Some("image_data_url")
        );
    }
}

#[test]
fn historical_voter_overlay_preserves_reviewed_document_attributes() {
    let (sql, _) = overseas_voter_fixture("", "");
    let xlsx = voter_overlay(vec![row(
        "Voters",
        0,
        vec![
            ("username", json!("v-0000")),
            ("sequent.read-only.id-card-type", json!("sample-document")),
            ("sequent.read-only.id-card-number", json!("TEST-ONLY-0001")),
            ("sequent.read-only.id-card-number-validated", json!("true")),
        ],
    )]);
    let adapted = adapt(&sql, &xlsx, &preserving()).unwrap();
    let built = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let username = built.voters.column("username").unwrap();
    let voter = built
        .voters
        .rows
        .iter()
        .find(|r| r[username] == "v-0000")
        .unwrap();
    for (key, expected) in [
        ("sequent.read-only.id-card-type", "sample-document"),
        ("sequent.read-only.id-card-number", "TEST-ONLY-0001"),
        ("sequent.read-only.id-card-number-validated", "true"),
    ] {
        assert_eq!(voter[built.voters.column(key).unwrap()], expected);
    }
}

#[test]
fn historical_document_attributes_reject_nontext_and_keep_source_owned_fields()
{
    let (sql, _) = overseas_voter_fixture("", "");
    for field in [
        "sequent.read-only.id-card-type",
        "sequent.read-only.id-card-number",
        "sequent.read-only.id-card-number-validated",
    ] {
        for value in [json!(123), json!([]), json!({"value": "test"})] {
            let xlsx = voter_overlay(vec![row(
                "Voters",
                0,
                vec![("username", json!("v-0000")), (field, value)],
            )]);
            assert!(adapt(&sql, &xlsx, &preserving()).is_err());
        }
    }
    for field in [
        "first_name",
        "last_name",
        "area_name",
        "source_date_of_birth",
    ] {
        let xlsx = voter_overlay(vec![row(
            "Voters",
            0,
            vec![
                ("username", json!("v-0000")),
                (field, json!("must-not-override")),
            ],
        )]);
        assert!(adapt(&sql, &xlsx, &preserving()).is_err());
    }
}

/// A historical event predates `ballot_identity`, and the platform read an
/// event that names none as voter-id: the conversion keeps that mode instead
/// of letting the build treat it as a new, pseudonymous configuration.
#[test]
fn a_historical_conversion_keeps_the_prior_voter_id_mode() {
    let (sql, xlsx) = fixture();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    assert_eq!(
        adapted.workbook.rows("electionevent")[0]
            .text("presentation.ballot_identity"),
        Some("voter-id")
    );
    let built = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let presentation = &built.export["election_event"]["presentation"];
    assert_eq!(presentation["ballot_identity"], json!("voter-id"));
    assert_eq!(presentation["receipts"]["policy"], Value::Null);
}

#[test]
fn workbook_tenant_settings_reach_the_revision_without_entering_the_event() {
    use crate::election_config::{
        architect, manifest, open, plan_from_workbook,
    };
    let (sql, xlsx) = fixture();
    let document = json!({
        "format": "sequent.tenant-package/1",
        "tenantConfiguration": {"settings": {"fixture": true}},
        "tenantSettings": {"displayName": "Example Commission", "localizationTexts": {"en": {"password":"Password"}}}
    });
    let xlsx = workbook_tenant_parameter(&xlsx, document);
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let templates = TemplateSet::builtin().unwrap();
    let options = BuildOptions::default();
    let sources = Sources::default();
    let direct =
        build(&adapted.workbook, &templates, &options, &sources).unwrap();
    assert!(!direct.export.to_string().contains("tenant_package"));
    let direct_layout = archive::layout(&direct);
    assert!(direct_layout
        .importable
        .iter()
        .all(|part| !part.name.starts_with("tenant_platform-")));
    let mut read =
        plan_from_workbook::plan_from_workbook(&adapted.workbook).unwrap();
    // A signed revision normally requires two named trustees. These are
    // synthetic plan labels, without any private/public key material.
    read.plan.trustees = ["A", "B"]
        .into_iter()
        .map(|name| architect::Trustee {
            name: name.to_string(),
            email: format!("{name}@example.invalid"),
        })
        .collect();
    let draft = archive::save_file(&read.plan, &read.sources).unwrap();
    let opened = open::open_named(&draft.bytes, Some("draft.zip")).unwrap();
    let compiled = architect::compile_plan(architect::Compile {
        plan: &opened.plan,
        templates: &templates,
        options: &options,
        profile: None,
        sources: Some(&opened.sources),
    })
    .unwrap();
    let revision = manifest::revision_content_with_algorithm(
        &compiled,
        &[],
        crate::election_config::design::DesignDigestAlgorithm::V2,
    )
    .unwrap();
    let enclosed = revision
        .members
        .iter()
        .find(|part| part.name == archive::ADMIN_PORTAL_MEMBER)
        .unwrap();
    let members =
        manifest::read_zip(&enclosed.bytes, "signed tenant settings").unwrap();
    for (prefix, expected) in [
        ("tenant_platform-", json!({"settings": {"fixture": true}})),
        (
            "keycloak_admin-",
            json!({"displayName": "Example Commission", "localizationTexts": {"en": {"password":"Password"}}}),
        ),
    ] {
        let direct = direct_layout
            .auxiliary
            .iter()
            .find(|part| part.name.starts_with(prefix))
            .unwrap();
        let signed_input = members
            .iter()
            .find(|part| part.name.starts_with(prefix))
            .unwrap();
        assert_eq!(signed_input.bytes, direct.bytes);
        assert_eq!(
            serde_json::from_slice::<Value>(&signed_input.bytes).unwrap(),
            expected
        );
    }
}

#[test]
fn scoped_parameters_from_historical_xlsx_reach_only_the_selected_event() {
    use crate::election_config::{
        architect::{compile_plan, Compile, Trustee},
        companion::CompanionEventsPolicy,
        manifest::{read_zip, revision_content, sha256_hex},
        open::open_named,
        parameter_scope,
        plan_from_workbook::plan_from_workbook,
        schedule_scope::{ScheduleTarget, COLUMN},
    };

    let (sql, _) = overseas_voter_fixture("", "");
    let (base, _, _) = ert_overlay(&sql, json!("twin"));
    let fixture = |selector, scoped| {
        let mut sheets = read_xlsx(&base).unwrap().sheets().to_vec();
        let parameter = |index, key: &str, value| {
            row(
                "Parameters",
                index,
                vec![
                    ("type", json!("event")),
                    ("key", json!(key)),
                    ("value", value),
                ],
            )
        };
        let help =
            "keycloak_event_realm.localizationTexts.en.scanovateTipConnection";
        let mut shared = parameter(
            1,
            "keycloak_event_realm.localizationTexts.en.scanovateUploadProblemText",
            json!("Shared instructions"),
        );
        set(&mut shared, "value+", json!(" continue here."));
        let mut rows = vec![
            parameter(
                0,
                "keycloak_event_realm",
                json!({"realm": "test-realm"}),
            ),
            shared,
        ];
        if scoped {
            for (index, (target, message)) in [
                ("live", "Official help"),
                ("FTL", "Final test help"),
                ("ert", "Rehearsal help"),
            ]
            .into_iter()
            .enumerate()
            {
                let mut setting = parameter(index + 2, help, json!(message));
                set(&mut setting, COLUMN, json!(target));
                rows.push(setting);
            }
        }
        let mut sheet = rows_sheet("Parameters", rows);
        // Match the release layout: value in C, value+ through U and the
        // selector in V. Give the unused repeated headers distinct writer
        // keys by padding; XLSX import trims them back to "value+".
        sheet.headers.truncate(3);
        sheet
            .headers
            .extend((1..18).map(|n| format!("value+{}", " ".repeat(n))));
        sheet.headers.push("value+".into());
        if selector {
            sheet.headers.push(COLUMN.into());
        }
        sheets.push(sheet);
        write_xlsx(&Workbook::new(sheets).unwrap()).unwrap()
    };
    let templates = TemplateSet::builtin().unwrap();
    let compile = |selector, scoped| {
        let xlsx = fixture(selector, scoped);
        let workbook = adapt(&sql, &xlsx, &with_twins()).unwrap().workbook;
        let parameters = workbook.sheet("parameters").unwrap();
        assert_eq!(
            parameters.rows[1].text("value"),
            Some("Shared instructions continue here.")
        );
        assert_eq!(
            parameters.headers.get(21).map(String::as_str),
            selector.then_some(COLUMN)
        );
        let mut plan = plan_from_workbook(&workbook).unwrap();
        plan.plan.companion_events =
            CompanionEventsPolicy::FinalTestAndRehearsal;
        plan.plan.trustees = ["a", "b"]
            .map(|name| Trustee {
                name: name.into(),
                email: format!("{name}@example.test"),
            })
            .to_vec();
        plan.plan.trustee_threshold = 2;
        let draft = archive::save_file(&plan.plan, &plan.sources).unwrap();
        let draft = open_named(&draft.bytes, Some("draft.zip")).unwrap();
        compile_plan(Compile {
            plan: &draft.plan,
            templates: &templates,
            options: &BuildOptions::default(),
            profile: None,
            sources: Some(&draft.sources),
        })
        .unwrap_or_else(|report| panic!("{report}"))
    };

    let old = compile(false, false);
    let blank = compile(true, false);
    let without_workbook_hash = |event: &Value| {
        let mut event = event.clone();
        let annotation =
            &mut event["election_event"]["annotations"]["import:provenance"];
        let mut provenance: Value =
            serde_json::from_str(annotation.as_str().unwrap()).unwrap();
        assert!(provenance
            .as_object_mut()
            .unwrap()
            .remove("workbookSha256")
            .is_some());
        *annotation = json!(provenance.to_string());
        event
    };
    // The provenance correctly records a different XLSX hash; every shared
    // event setting is nevertheless identical with and without the column.
    assert_eq!(
        without_workbook_hash(&old.bundle.export),
        without_workbook_hash(&blank.bundle.export),
    );
    let event_file = |name: &str| name.starts_with("export_election_event-");
    let other_members =
        |compiled: &crate::election_config::architect::Compiled| {
            compiled
                .layout
                .importable
                .iter()
                .filter(|part| !event_file(&part.name))
                .map(|part| (part.name.clone(), sha256_hex(&part.bytes)))
                .collect::<BTreeMap<_, _>>()
        };
    assert_eq!(other_members(&old), other_members(&blank));
    assert!(!blank
        .layout
        .importable
        .iter()
        .any(|part| part.name == parameter_scope::MEMBER));

    let scoped = compile(true, true);
    let revision = revision_content(&scoped, &[])
        .unwrap()
        .with_companion_events(
            CompanionEventsPolicy::FinalTestAndRehearsal,
            "scoped-workbook-demo",
        );
    let inner = revision
        .members
        .iter()
        .find(|part| part.name == archive::IMPORTABLE_MEMBER)
        .unwrap();
    let members = read_zip(&inner.bytes, archive::IMPORTABLE_MEMBER).unwrap();
    let files = || {
        members
            .iter()
            .map(|part| (part.name.as_str(), part.bytes.as_slice()))
    };
    assert!(parameter_scope::from_archive(files(), None).is_err());
    let rows = parameter_scope::from_archive(
        files(),
        Some(&revision.content.companion_events),
    )
    .unwrap();

    let realm_help = |document: &Value| {
        document["keycloak_event_realm"]["localizationTexts"]["en"].clone()
    };
    let event = members.iter().find(|file| event_file(&file.name)).unwrap();
    let document: Value = serde_json::from_slice(&event.bytes).unwrap();
    assert_eq!(
        without_workbook_hash(&document),
        without_workbook_hash(&blank.bundle.export),
    );
    assert!(realm_help(&document)
        .get("scanovateTipConnection")
        .is_none());
    for (target, expected) in [
        (ScheduleTarget::Live, "Official help"),
        (ScheduleTarget::Ftl, "Final test help"),
        (ScheduleTarget::Ert, "Rehearsal help"),
    ] {
        let mut result = document.clone();
        parameter_scope::apply(&mut result, &rows, target).unwrap();
        let help = realm_help(&result);
        assert_eq!(help["scanovateTipConnection"], expected);
        assert_eq!(
            help["scanovateUploadProblemText"],
            "Shared instructions continue here."
        );
        assert_eq!(result["election_event"], document["election_event"]);
    }

    // The approvers sign the digest of the individual nested member, so
    // replacing its otherwise valid text changes the content they approved.
    let entry = revision
        .content
        .files
        .iter()
        .find(|file| file.path == archive::IMPORTABLE_MEMBER)
        .unwrap()
        .members
        .iter()
        .find(|file| file.path == parameter_scope::MEMBER)
        .unwrap();
    let scoped_member = members
        .iter()
        .find(|file| file.name == parameter_scope::MEMBER)
        .unwrap();
    assert_eq!(entry.sha256, sha256_hex(&scoped_member.bytes));
    let tampered = std::str::from_utf8(&scoped_member.bytes).unwrap().replacen(
        "Official help",
        "Changed after signing",
        1,
    );
    assert_ne!(entry.sha256, sha256_hex(tampered.as_bytes()));
}

#[test]
fn workbook_tenant_settings_cannot_provision_accounts_roles_or_secrets() {
    let (sql, xlsx) = fixture();
    for (field, value) in [
        ("roleMappings", json!([])),
        ("adminAccounts", json!([])),
        ("trustees", json!([])),
        ("messagingAccounts", json!([])),
        (
            "tenantConfiguration",
            json!({"settings":{"gapi_key":"never-log-fixture-value"}}),
        ),
        (
            "tenantConfiguration",
            json!({"settings":{"configuration_signing":{"policy":"fixture"}}}),
        ),
        (
            "tenantConfiguration",
            json!({"settings":{"provider":{"api-key":"never-log-fixture-value"}}}),
        ),
    ] {
        let mut doc = json!({"format": "sequent.tenant-package/1"});
        doc[field] = value;
        let xlsx = workbook_tenant_parameter(&xlsx, doc);
        let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
        let report = build(
            &adapted.workbook,
            &TemplateSet::builtin().unwrap(),
            &BuildOptions::default(),
            &Sources::default(),
        )
        .unwrap_err();
        assert!(
            report.problems.iter().any(|p| p
                .at
                .as_ref()
                .is_some_and(|at| at.sheet == "Parameters")),
            "{field}"
        );
        assert!(!format!("{report:?}").contains("never-log-fixture-value"));
    }
}

fn workbook_tenant_parameter(xlsx: &[u8], document: Value) -> Vec<u8> {
    changed_workbook(xlsx, |sheets| {
        sheets.push(rows_sheet(
            "Parameters",
            vec![row(
                "Parameters",
                0,
                vec![("key", json!("tenant_package")), ("value", document)],
            )],
        ));
    })
}

#[test]
fn sql_picture_reaches_architect_and_native_bundle() {
    use crate::election_config::{
        plan_from_workbook::plan_from_workbook, workbook_photo::test_png_url,
    };
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (sql, xlsx) = fixture();
    let url = test_png_url(5, 4);
    let raw = STANDARD.decode(url.split_once(',').unwrap().1).unwrap();
    let sql = with_sql_picture(&sql, &format!("X'{}'", hex::encode(raw)));
    let sql = post_qualification(sql.as_bytes());
    let adapted = adapt(sql.as_bytes(), &xlsx, &reviewed()).unwrap();
    let plan = plan_from_workbook(&adapted.workbook).unwrap().plan;
    let candidate = &plan.elections[0].contests[0].candidates[0];
    let image = candidate
        .image
        .as_ref()
        .expect("SQL PICTURE must reach the Architect plan");
    assert!(image.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(!candidate.columns.contains_key("PICTURE"));
    assert!(!candidate.columns.contains_key("image_data_url"));
    let bundle = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    assert_eq!(bundle.images.len(), 1);
    assert_eq!(bundle.images[0].bytes, image.bytes);
}

fn with_sql_picture(sql: &[u8], literal: &str) -> String {
    String::from_utf8(sql.to_vec())
        .unwrap()
        .replace(
            "`NOMINATEDBY` text);",
            "`NOMINATEDBY` text, `PICTURE` longblob);",
        )
        .replace("'S01','PR01');", &format!("'S01','PR01',{literal});"))
}

#[test]
fn mixed_mysql_hex_picture_formats_survive_xlsx_and_the_ballot_preview() {
    use crate::election_config::{
        plan_from_workbook::plan_from_workbook,
        preview::{preview_publication, PreviewOptions},
    };
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (sql, xlsx) = fixture();
    let jpeg = include_bytes!("workbook_photo/fixtures/blocks.jpeg");
    let avif = include_bytes!("workbook_photo/fixtures/blocks.avif");
    let webp = include_bytes!("workbook_photo/fixtures/blocks.webp");
    let mut sql = with_sql_picture(&sql, &format!("0x{}", hex::encode(jpeg)));
    for (code, title, photo) in [
        ("0008", "Synthetic AVIF", Some(avif.as_slice())),
        ("0009", "Synthetic WebP", Some(webp.as_slice())),
        ("0010", "Synthetic no photo", None),
    ] {
        let literal = photo.map_or_else(
            || "NULL".to_string(),
            |p| format!("0x{}", hex::encode(p)),
        );
        sql.push_str(&format!(
            "INSERT INTO `candidate` VALUES ('{code}','{title}','C01','S01','PR01',{literal});\n"
        ));
    }
    let sql = post_qualification(sql.as_bytes());
    let adapted = adapt(sql.as_bytes(), &xlsx, &reviewed()).unwrap();
    let original = plan_from_workbook(&adapted.workbook).unwrap().plan;
    let reopened = read_xlsx(&write_xlsx(&adapted.workbook).unwrap()).unwrap();
    let roundtrip = plan_from_workbook(&reopened).unwrap().plan;
    let candidates = &roundtrip.elections[0].contests[0].candidates;
    assert_eq!(candidates.len(), 4);
    let normalized: Vec<_> =
        candidates.iter().filter_map(|c| c.image.as_ref()).collect();
    assert_eq!(normalized.len(), 3);
    assert!(candidates[3].image.is_none());
    for (before, after) in original.elections[0].contests[0]
        .candidates
        .iter()
        .zip(candidates)
    {
        assert_eq!(before.image, after.image);
    }
    let bundle = build(
        &reopened,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let preview =
        preview_publication(&bundle, &PreviewOptions::default()).unwrap();
    let ballot = serde_json::to_string(&preview.ballot_styles).unwrap();
    for image in normalized {
        assert!(image.file_name.ends_with(".png"));
        assert!(image.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(bundle.images.iter().any(|doc| doc.bytes == image.bytes));
        assert!(ballot.contains(&format!(
            "data:image/png;base64,{}",
            STANDARD.encode(&image.bytes)
        )));
    }
    assert_eq!(bundle.images.len(), 3);
}

#[test]
fn excel_photo_remains_the_fallback_for_empty_sql_with_unchanged_formats() {
    use crate::election_config::plan_from_workbook::plan_from_workbook;
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (sql, xlsx) = fixture();
    let sql = with_sql_picture(&sql, "NULL");
    let jpeg = include_bytes!("workbook_photo/fixtures/blocks.jpeg");
    let webp = include_bytes!("workbook_photo/fixtures/blocks.webp");
    let workbook_with_photo = |mime, raw: &[u8]| {
        changed_workbook(&xlsx, |sheets| {
            sheets.push(rows_sheet(
                "Candidates",
                vec![row(
                    "Candidates",
                    0,
                    vec![
                        ("source_candidate_id", json!("0007")),
                        (
                            "image_data_url",
                            json!(format!(
                                "data:{mime};base64,{}",
                                STANDARD.encode(raw)
                            )),
                        ),
                    ],
                )],
            ));
        })
    };
    let workbook = workbook_with_photo("image/jpeg", jpeg);
    let adapted = adapt(sql.as_bytes(), &workbook, &reviewed()).unwrap();
    let plan = plan_from_workbook(&adapted.workbook).unwrap().plan;
    assert!(plan.elections[0].contests[0].candidates[0]
        .image
        .as_ref()
        .unwrap()
        .bytes
        .starts_with(b"\x89PNG\r\n\x1a\n"));
    let workbook = workbook_with_photo("image/webp", webp);
    let refused = adapt(sql.as_bytes(), &workbook, &reviewed()).unwrap_err();
    assert!(refused
        .report
        .errors()
        .any(|p| p.id.as_deref() == Some("candidate.inline-photo")));
}

#[test]
fn sql_photo_absence_invalid_bytes_and_competing_excel_source_are_explicit() {
    use crate::election_config::{
        plan_from_workbook::plan_from_workbook, workbook_photo::test_png_url,
    };
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (sql, xlsx) = fixture();
    for blank in ["NULL", "X''", "_binary ''"] {
        let s = with_sql_picture(&sql, blank);
        let adapted = adapt(s.as_bytes(), &xlsx, &reviewed()).unwrap();
        assert!(plan_from_workbook(&adapted.workbook)
            .unwrap()
            .plan
            .elections[0]
            .contests[0]
            .candidates[0]
            .image
            .is_none());
    }
    for invalid in [
        "X'474946383961'",
        "'https://invalid.example/photo'",
        "X'ffd8ffe0ffd9'",
    ] {
        let s = with_sql_picture(&sql, invalid);
        let refused = adapt(s.as_bytes(), &xlsx, &reviewed()).unwrap_err();
        assert!(refused
            .report
            .errors()
            .any(|p| p.path == "SQL table candidate row 1 column PICTURE"
                && p.id.as_deref() == Some("candidate.sql-photo")));
    }
    let url = test_png_url(4, 3);
    let raw = STANDARD.decode(url.split_once(',').unwrap().1).unwrap();
    let s = with_sql_picture(&sql, &format!("0x{}", hex::encode(raw)));
    let adapted = adapt(s.as_bytes(), &xlsx, &reviewed()).unwrap();
    let exported = write_xlsx(&adapted.workbook).unwrap();
    let reopened = plan_from_workbook(&read_xlsx(&exported).unwrap()).unwrap();
    assert_eq!(
        reopened.plan.elections[0].contests[0].candidates[0].image,
        plan_from_workbook(&adapted.workbook)
            .unwrap()
            .plan
            .elections[0]
            .contests[0]
            .candidates[0]
            .image
    );
    let sheet = changed_workbook(&xlsx, |s| {
        s.push(rows_sheet(
            "Candidates",
            vec![row(
                "Candidates",
                0,
                vec![
                    ("source_candidate_id", json!("0007")),
                    ("image_data_url", json!(url)),
                ],
            )],
        ))
    });
    let dual = adapt(s.as_bytes(), &sheet, &reviewed()).unwrap_err();
    assert!(dual.report.errors().any(|p| p.id.as_deref()
        == Some("candidate.photo-source-conflict")
        && p.at
            .as_ref()
            .is_some_and(|o| o.column.as_deref() == Some("image_data_url"))));
}

#[test]
fn large_escaped_sql_photo_roundtrips_through_real_xlsx_continuations() {
    use crate::election_config::plan_from_workbook::plan_from_workbook;
    // Incompressible deterministic synthetic pixels, no photographs of people.
    let mut seed = 7u32;
    let rgb: Vec<u8> = (0..160 * 160 * 3)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect();
    let mut raw = Vec::new();
    let mut encoder = png::Encoder::new(&mut raw, 160, 160);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&rgb).unwrap();
    writer.finish().unwrap();
    assert!(raw.len() > 32_767);
    let (sql, xlsx) = fixture();
    let template = with_sql_picture(&sql, "BLOB_GOES_HERE");
    let (prefix, suffix) = template.split_once("BLOB_GOES_HERE").unwrap();
    let mut escaped = [prefix.as_bytes(), b"_binary '"].concat();
    for byte in raw.iter().copied() {
        match byte {
            0 => escaped.extend(b"\\0"),
            0x1a => escaped.extend(b"\\Z"),
            b'\'' | b'\\' => escaped.extend([b'\\', byte]),
            _ => escaped.push(byte),
        }
    }
    escaped.push(b'\'');
    escaped.extend(suffix.bytes());
    let adapted = adapt(&escaped, &xlsx, &reviewed()).unwrap();
    let read = plan_from_workbook(&adapted.workbook).unwrap();
    let typed = read.plan.elections[0].contests[0].candidates[0]
        .image
        .as_ref()
        .unwrap();
    let reexport = read_xlsx(&write_xlsx(&adapted.workbook).unwrap()).unwrap();
    // The reader rejoins the physical cells and clears continuation headers.
    // A single physical cell this large would have been rejected above.
    assert!(
        reexport.rows("candidates")[0]
            .text("image_data_url")
            .unwrap()
            .len()
            > 32_767
    );
    let reopened = plan_from_workbook(&reexport).unwrap();
    assert_eq!(
        reopened.plan.elections[0].contests[0].candidates[0]
            .image
            .as_ref(),
        Some(typed)
    );
}

#[test]
fn duplicate_source_code_precedes_photo_selection_and_blank_supplement_preserves_sql(
) {
    use crate::election_config::workbook_photo::test_png_url;
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (sql, xlsx) = fixture();
    let raw = STANDARD
        .decode(test_png_url(1, 1).split_once(',').unwrap().1)
        .unwrap();
    let s = with_sql_picture(&sql, &format!("0x{}", hex::encode(raw)));
    let shadow=format!("{s}\nINSERT INTO candidate VALUES ('0007','Other','C01','S01','PR01',NULL);");
    let refused = adapt(shadow.as_bytes(), &xlsx, &reviewed()).unwrap_err();
    assert!(refused
        .report
        .errors()
        .any(|p| p.code == Code::DuplicateId && p.path.contains("CAND_CODE")));
    let mut made = BTreeMap::from([(
        "context".to_string(),
        row(
            "Candidates",
            0,
            vec![
                ("annotations.miru:candidate-id", json!("0007")),
                ("image_data_url", json!("sql-photo")),
            ],
        ),
    )]);
    let blank = row(
        "Candidates",
        0,
        vec![
            ("source_candidate_id", json!("0007")),
            ("image_data_url", json!("   ")),
        ],
    );
    apply_test_candidate_rows(&[blank], &mut made).unwrap();
    assert_eq!(made["context"].text("image_data_url"), Some("sql-photo"));
}

fn encrypted_sql_source() -> (Vec<u8>, Vec<u8>) {
    let (sql, xlsx) = fixture();
    // Synthetic Rijndael-CBC vectors produced with py3rijndael 0.3.3.
    let sql = String::from_utf8(sql).unwrap().replace(
        "INSERT INTO `candidate` VALUES ('0007','Example Candidate','C01','S01','PR01');",
        "INSERT INTO `candidate` VALUES \
         ('yIZJxF8TcWZgNwLxl+Gm1R/WRhrd9AiBnrpBbACn258=',\
          'BelNms03X0PSDt8OtLyDs983PMxHVEE8LyYuAHcfHhA=','C01','S01',\
          'skAcQQVTesiPZgQ8wm1iSSPrwkaRqSdGY0UksDO/bOQ='),\
         ('tpAes8bEWnlMNCQr5Fxd9LGdKsC4Y7z0WhGi7sQ4G08=',\
          '6o5qde3j/kXlhrB+tuOZXdWbgFGXNXiZjkksHcGIzQY/r3RM7GkuQOm4ZUFSo4Rz4x5FheKmID7gtPAqevfD/Q==',\
          'C01','S01',NULL);",
    ).replace("`NAMEONBALLOT` text", "`NAMEONBALLOT` text CHARACTER SET utf8mb4");
    let xlsx = changed_workbook(&xlsx, |sheets| {
        sheets.push(encrypted_sql_hint(
            "candidate",
            &["CAND_CODE", "NAMEONBALLOT", "NOMINATEDBY"],
        ));
        sheets.push(rows_sheet(
            "Candidates",
            vec![row(
                "Candidates",
                2,
                vec![
                    ("source_candidate_id", json!("0008")),
                    ("description", json!("Description from the workbook")),
                ],
            )],
        ));
    });
    (format!("SET NAMES latin1;\n{sql}").into_bytes(), xlsx)
}

fn encrypted_sql_hint(table: &str, columns: &[&str]) -> Sheet {
    let mut sheet = rows_sheet(
        "EncryptedSqlColumns",
        columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                row(
                    "EncryptedSqlColumns",
                    index + 2,
                    vec![
                        ("SqlTable", json!(table)),
                        ("SqlColumn", json!(column)),
                    ],
                )
            })
            .collect(),
    );
    sheet.headers = vec!["SqlTable".into(), "SqlColumn".into()];
    sheet
}

#[test]
fn encrypted_sql_workbook_requires_credentials_before_conversion() {
    let (sql, xlsx) = encrypted_sql_source();
    let refused = adapt(&sql, &xlsx, &reviewed()).unwrap_err();
    assert_eq!(
        refused.report.problems[0].id.as_deref(),
        Some("historical.sql-column-credentials-required")
    );
}

fn test_sql_column_credentials() -> SqlColumnCredentials {
    SqlColumnCredentials {
        password: "0123456789abcdef0123456789abcdef".into(),
        iv: "fedcba9876543210fedcba9876543210".into(),
    }
}

#[test]
fn encrypted_sql_columns_are_applied_before_mapping_and_workbook_defaults() {
    let (sql, xlsx) = encrypted_sql_source();
    let adapted = adapt_with_sql_column_credentials(
        &sql,
        &xlsx,
        &bound_options(&sql, &xlsx),
        Some(&test_sql_column_credentials()),
    )
    .unwrap();
    let candidates = adapted.workbook.rows("candidates");
    assert_eq!(candidates.len(), 2);
    assert_eq!(
        candidates[0].text("presentation.i18n.en.name"),
        Some("Élodie ?")
    );
    assert_eq!(
        candidates[1].text("presentation.i18n.en.name"),
        Some("Second synthetic candidate with a name spanning blocks")
    );
    assert_eq!(
        candidates[0].text("annotations.miru:candidate-affiliation-id"),
        Some("PR01")
    );
    assert!(candidates[1]
        .get("annotations.miru:candidate-affiliation-id")
        .is_none());
    assert_eq!(
        candidates[1].text("description"),
        Some("Description from the workbook")
    );
    assert_eq!(adapted.summary.selected_candidates, 2);
    assert!(adapted.workbook.sheet("encryptedsqlcolumns").is_none());
    assert_eq!(
        adapted.workbook.rows("elections")[0].text("presentation.i18n.en.name"),
        Some("Example Election")
    );
}

#[test]
fn encrypted_sql_empty_hint_preserves_the_ordinary_import() {
    let (sql, xlsx) = fixture();
    let ordinary = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let xlsx = changed_workbook(&xlsx, |sheets| {
        sheets.push(encrypted_sql_hint("candidate", &[]))
    });
    let with_empty = adapt(&sql, &xlsx, &reviewed()).unwrap();
    assert_ne!(
        with_empty.summary.workbook_sha256,
        ordinary.summary.workbook_sha256
    );
    assert_eq!(
        with_empty.workbook.sheet_names(),
        ordinary.workbook.sheet_names()
    );
    for (with_hint, original) in with_empty
        .workbook
        .sheets()
        .iter()
        .zip(ordinary.workbook.sheets())
    {
        assert_eq!(with_hint.rows.len(), original.rows.len());
        for (with_hint, original) in with_hint.rows.iter().zip(&original.rows) {
            assert_eq!(
                with_hint.without(&["annotations.import:provenance"]),
                original.without(&["annotations.import:provenance"])
            );
        }
    }
}

#[test]
fn encrypted_sql_hint_errors_precede_the_credential_prompt() {
    let (sql, ordinary) = fixture();
    for (column_names, message) in [
        (vec!["UNKNOWN"], "no column"),
        (vec!["NAMEONBALLOT", "NAMEONBALLOT"], "more than once"),
    ] {
        let xlsx = changed_workbook(&ordinary, |sheets| {
            sheets.push(encrypted_sql_hint("candidate", &column_names))
        });
        let refused = adapt(&sql, &xlsx, &reviewed()).unwrap_err();
        let issue = &refused.report.problems[0];
        assert_eq!(issue.code, Code::InvalidValue);
        assert!(issue.message.contains(message));
        assert!(issue.path.contains("EncryptedSqlColumns"));
    }
    let xlsx = changed_workbook(&ordinary, |sheets| {
        let mut hint = encrypted_sql_hint("candidate", &[]);
        hint.headers[1] = "WrongHeader".into();
        sheets.push(hint);
    });
    assert!(
        adapt(&sql, &xlsx, &reviewed()).unwrap_err().report.problems[0]
            .message
            .contains("must have SqlTable and SqlColumn")
    );
}

#[test]
fn encrypted_sql_refuses_invalid_cells_without_exposing_the_value() {
    let (sql, xlsx) = encrypted_sql_source();
    let sql = String::from_utf8(sql).unwrap();
    let credentials = test_sql_column_credentials();
    for (ciphertext, charset, message) in [
        ("secret-!", "utf8mb4", "valid Base64"),
        ("YQ==", "utf8mb4", "whole 32-byte blocks"),
        (
            "vWuyYY89qvprqYX4WluyylGKA7xioYAl4thtUdKKT84=",
            "utf8mb4",
            "valid UTF-8",
        ),
        (
            "YCmRwY4DkxLMthUJsDdRcyhYv/MYKZdc52XFciNetMA=",
            "utf8mb3",
            "declared column charset",
        ),
    ] {
        let source = sql
            .replace("BelNms03X0PSDt8OtLyDs983PMxHVEE8LyYuAHcfHhA=", ciphertext)
            .replace("utf8mb4", charset);
        let refused = adapt_with_sql_column_credentials(
            source.as_bytes(),
            &xlsx,
            &reviewed(),
            Some(&credentials),
        )
        .unwrap_err();
        let issue = &refused.report.problems[0];
        assert_eq!(issue.path, "SQL table candidate row 1 column NAMEONBALLOT");
        assert!(issue.message.contains(message), "{issue:?}");
        assert!(!format!("{issue:?}").contains(ciphertext));
    }
    let wrong = SqlColumnCredentials {
        password: "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx".into(),
        ..credentials
    };
    let refused = adapt_with_sql_column_credentials(
        sql.as_bytes(),
        &xlsx,
        &reviewed(),
        Some(&wrong),
    )
    .unwrap_err();
    assert!(refused.report.problems[0].message.contains("valid UTF-8"));
}

#[test]
fn encrypted_sql_columns_validate_declared_keys_after_decryption() {
    let (sql, xlsx) = encrypted_sql_source();
    let sql = String::from_utf8(sql).unwrap()
        .replace("`NOMINATEDBY` text); INSERT INTO `candidate`", "`NOMINATEDBY` text, UNIQUE KEY (`CAND_CODE`)); INSERT INTO `candidate`")
        .replace("tpAes8bEWnlMNCQr5Fxd9LGdKsC4Y7z0WhGi7sQ4G08=", "yIZJxF8TcWZgNwLxl+Gm1R/WRhrd9AiBnrpBbACn258=");
    let refused = adapt_with_sql_column_credentials(
        sql.as_bytes(),
        &xlsx,
        &reviewed(),
        Some(&test_sql_column_credentials()),
    )
    .unwrap_err();
    assert_eq!(refused.report.problems[0].code, Code::DuplicateId);
    assert!(refused.report.problems[0]
        .message
        .contains("declared source key"));
}

fn encrypted_voter_birth_dates(
    first_sex_literal: &str,
    second_sex_literal: &str,
    additional_encrypted_columns: &[&str],
) -> (Vec<u8>, Vec<u8>) {
    let (sql, xlsx) = overseas_voter_fixture("", "");
    // py3rijndael 0.3.3 ciphertext for 1984/03/09 and 2000/02/29.
    let voters = format!(
        "CREATE TABLE `voters` (
            `ID` text, `FIRSTNAME` text, `LASTNAME` text,
            `COUNTRY` text, `EMBASSY` text, `PRECINCT` text, `ABROADSTATUS` text,
            `DOBYEAR` varchar(44) DEFAULT NULL, `DOBMONTH` varchar(44) DEFAULT NULL,
            `DOBDAY` varchar(44) DEFAULT NULL, `SEX` varchar(44) DEFAULT NULL
        ); INSERT INTO `voters` VALUES
            ('v-1','First','Example','90','06','0001A','O',
             'ttmETKTg2a6QeofXOgu5RO0Su5lihm6kDxmptojwQz8=',
             'NgsuWxN3ghDYyyX9Um7GXii5K/kOCmrLn8o9l3rn42o=',
             'VLJeiv/j0Emplhpezjo4iyXPGMba31+mV6OdwfVlFYk=',{first_sex_literal}),
            ('v-2','Second','Example','90','06','0001A','O',
             'dCliNlp28pXgSkoN1Ls+G6/qzUyZEjuJWWIXIogcAPc=',
             'Jb+g3l4a941FtIYZL/7bsSlSPfQHzSRIlM5AN+i3Yt4=',
             'HHV7KxbNqXg8tMKwUMV3Ayn/mudROIZ7YW0Ofr7DPBk=',{second_sex_literal}),
            ('v-3','Third','Example','90','06','0001A','O',NULL,NULL,NULL,NULL);"
    );
    let mut columns = vec!["DOBYEAR", "DOBMONTH", "DOBDAY"];
    columns.extend_from_slice(additional_encrypted_columns);
    let xlsx = changed_workbook(&xlsx, |sheets| {
        sheets.push(encrypted_sql_hint("voters", &columns));
    });
    (with_voters(sql, &voters), xlsx)
}

#[test]
fn encrypted_sql_birth_date_parts_and_sex_reach_the_census() {
    for (first_sex, second_sex, additional_columns) in [
        ("'M'", "'F'", [].as_slice()),
        (
            "'Lcir02R+lTQRQvWxTYtjoLxl8E7iULC+ePy3ek98ubY='",
            "'H33wBo+roA/vGs28BMf8hwyPDS1/2LuOpylS1+hRIr4='",
            ["SEX"].as_slice(),
        ),
    ] {
        let (sql, xlsx) = encrypted_voter_birth_dates(
            first_sex,
            second_sex,
            additional_columns,
        );
        let adapted = adapt_with_sql_column_credentials(
            &sql,
            &xlsx,
            &preserving(),
            Some(&test_sql_column_credentials()),
        )
        .unwrap();
        let built = build(
            &adapted.workbook,
            &TemplateSet::builtin().unwrap(),
            &BuildOptions::default(),
            &Sources::default(),
        )
        .unwrap();
        let census = built.voters;
        let date = census.column("dateOfBirth").unwrap();
        let sex = census.column("sex").expect("sex in the exported census");
        let source_month = census.column("source_dob_month").unwrap();
        assert_eq!(census.rows.len(), 3);
        assert_eq!(
            (&*census.rows[0][date], &*census.rows[0][sex]),
            ("1984-03-09", "M")
        );
        assert_eq!(
            (&*census.rows[1][date], &*census.rows[1][sex]),
            ("2000-02-29", "F")
        );
        assert_eq!(census.rows[0][source_month], "03");
        assert_eq!((&*census.rows[2][date], &*census.rows[2][sex]), ("", ""));
    }
}

#[test]
fn encrypted_sql_voter_rejects_an_invalid_sex_code_at_its_source() {
    let (sql, xlsx) =
        encrypted_voter_birth_dates("'invalid-synthetic-sex'", "'F'", &[]);
    let error = adapt_with_sql_column_credentials(
        &sql,
        &xlsx,
        &preserving(),
        Some(&test_sql_column_credentials()),
    )
    .unwrap_err();
    let issue = &error.report.problems[0];
    assert_eq!(issue.code, Code::InvalidValue);
    assert_eq!(issue.path, "SQL table voters row 1 column SEX");
    assert!(!format!("{issue:?}").contains("invalid-synthetic-sex"));
}

/// Two posts share a jurisdiction and a raw SQL place name. One post serves an
/// island with no census rows; an unused center must not appear in the profile.
fn postqual_location_fixture() -> (Vec<u8>, Vec<u8>, Value) {
    let (legacy, original) = fixture();
    let sql = post_qualification(&legacy)
        .replace("('B01','Area One')", "('B01','COASTAL MISSION'),('B02','ISLAND'),('B03','COASTAL MISSION')")
        .replace("('001002','City One')", "('001002','Mainland'),('001003','Islands'),('001004','Mainland')")
        .replace("('P01','Post One')", "('P01','NORTH PE'),('P02','SOUTH PCG'),('P03','UNUSED PE')")
        .replace("('B01','P01','001','002','003')", "('B01','P01','001','002','003'),('B02','P01','001','003','004'),('B03','P02','001','004','005')")
        .replace("('0010020003','DEST01')", "('0010020003','DEST01'),('0010030004','DEST01'),('0010040005','DEST01')");
    let sql = postqual_mail_voters(sql.into_bytes(), "('synthetic-a','A','Voter','001','002'),('synthetic-b','B','Voter','001','004')");
    let profile = json!({"attributes":[
        {"name":"country","validations":{"options":{"options":["Obsolete/Post"],"ignore.empty.value":true},"length":{"max":120}},"permissions":{"edit":["admin"]}},
        {"name":"embassy","annotations":{"filterSelectAttribute":"country"},"validations":{"options":{"options":["Old PE"]}}},
        {"name":"other","validations":{"options":{"options":["retain me"]}}}
    ],"groups":[{"name":"untouched"}]});
    let realm = json!({"sslRequired":"external","components":{"org.keycloak.userprofile.UserProfileProvider":[
        {"providerId":"declarative-user-profile","config":{"kc.user.profile.config":[profile.to_string()],"otherConfig":["keep"]}}
    ]}});
    let xlsx = changed_workbook(&original, |sheets| {
        let elections = &mut sheet_mut(sheets, "elections").rows;
        set(&mut elections[0], "election_post", json!("NORTH PE"));
        let mut second = elections[0].clone();
        set(&mut second, "election_post", json!("SOUTH PCG"));
        set(&mut second, "alias", json!("e2"));
        elections.push(second);
        sheet_mut(sheets, "areas").rows = [
            ("COASTAL MISSION", "MAINLAND - NORTH PE", "NORTH PE"),
            ("ISLAND", "ISLAND - NORTH PE", "NORTH PE"),
            ("COASTAL MISSION", "MAINLAND - SOUTH PCG", "SOUTH PCG"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (source, name, post))| {
            row(
                "Areas",
                i,
                vec![
                    ("source_name", json!(source)),
                    ("name", json!(name)),
                    ("description", json!(post)),
                ],
            )
        })
        .collect();
    });
    (sql, xlsx, realm)
}

fn selected_postqual(sql: &[u8], xlsx: &[u8]) -> HistoricalOptions {
    HistoricalOptions {
        source_digests: bound_options(sql, xlsx).source_digests,
        post_coverage: PostCoverage::WorkbookPostsOnly,
        ..defaulted()
    }
}

#[test]
fn postqual_selected_locations_survive_workbook_wizard_and_explicit_or_base_realm(
) {
    use crate::election_config::architect::{compile_plan, Compile, Trustee};
    use crate::election_config::plan_from_workbook::plan_from_workbook;
    let (sql, base_xlsx, realm) = postqual_location_fixture();
    let templ = TemplateSet::builtin().unwrap();
    for explicit in [false, true] {
        let xlsx = changed_workbook(&base_xlsx, |sheets| {
            if explicit {
                sheets.push(rows_sheet(
                    "Parameters",
                    vec![row(
                        "Parameters",
                        0,
                        vec![
                            ("key", json!("keycloak_event_realm")),
                            ("value", realm.clone()),
                        ],
                    )],
                ));
            }
        });
        let adapted =
            adapt(&sql, &xlsx, &selected_postqual(&sql, &xlsx)).unwrap();
        assert_eq!(adapted.summary.excluded_polling_centers, 1);
        assert_eq!(adapted.workbook.rows("elections").len(), 2);
        assert_eq!(adapted.workbook.rows("areas").len(), 3);
        assert!(adapted
            .workbook
            .rows("areas")
            .iter()
            .all(|a| a.get("source_name").is_none()));
        let options = BuildOptions {
            base_export: (!explicit)
                .then(|| json!({"keycloak_event_realm":realm})),
            ..Default::default()
        };
        let direct =
            build(&adapted.workbook, &templ, &options, &Sources::default())
                .unwrap();
        let mut wizard = plan_from_workbook(&adapted.workbook).unwrap();
        wizard.plan.trustees = ["synthetic-1", "synthetic-2"]
            .map(|name| Trustee {
                name: name.into(),
                email: format!("{name}@example.test"),
            })
            .to_vec();
        let compiled = compile_plan(Compile {
            plan: &wizard.plan,
            templates: &templ,
            options: &options,
            profile: None,
            sources: Some(&wizard.sources),
        })
        .unwrap();
        for bundle in [&direct, &compiled.bundle] {
            let realm = &bundle.export["keycloak_event_realm"];
            assert_eq!(realm["sslRequired"], "external");
            let cfg = &realm["components"]
                ["org.keycloak.userprofile.UserProfileProvider"][0]["config"];
            assert_eq!(cfg["otherConfig"], json!(["keep"]));
            let profile: Value = serde_json::from_str(
                cfg["kc.user.profile.config"][0].as_str().unwrap(),
            )
            .unwrap();
            let attrs = &profile["attributes"];
            assert_eq!(
                attrs[0]["validations"]["options"]["options"],
                json!([
                    "Island/North PE",
                    "Mainland/North PE",
                    "Mainland/South PCG"
                ])
            );
            assert_eq!(
                attrs[1]["validations"]["options"]["options"],
                json!(["North PE", "South PCG"])
            );
            assert_eq!(
                attrs[0]["validations"]["options"]["ignore.empty.value"],
                true
            );
            assert_eq!(attrs[0]["validations"]["length"]["max"], 120);
            assert_eq!(attrs[0]["permissions"]["edit"], json!(["admin"]));
            assert_eq!(
                attrs[1]["annotations"]["filterSelectAttribute"],
                "country"
            );
            assert_eq!(
                attrs[2]["validations"]["options"]["options"],
                json!(["retain me"])
            );
            assert_eq!(profile["groups"], json!([{"name":"untouched"}]));
            let col = |k| bundle.voters.column(k).unwrap();
            assert_eq!(bundle.voters.rows.len(), 2);
            for v in &bundle.voters.rows {
                for (i, key) in [(0, "country"), (1, "embassy")] {
                    assert!(attrs[i]["validations"]["options"]["options"]
                        .as_array()
                        .unwrap()
                        .contains(&json!(v[col(key)])));
                }
            }
        }
    }
}

#[test]
fn postqual_source_name_requires_an_exact_unique_source_and_post_pair() {
    let (sql, base, _) = postqual_location_fixture();
    let dup = changed_workbook(&base, |s| {
        let rows = &mut sheet_mut(s, "areas").rows;
        let mut copy = rows[0].clone();
        set(&mut copy, "name", json!("Other"));
        rows.push(copy);
    });
    refused_code(
        &sql,
        &dup,
        &selected_postqual(&sql, &dup),
        Code::DuplicateId,
    );
    let wrong = changed_workbook(&base, |s| {
        set(
            &mut sheet_mut(s, "areas").rows[0],
            "description",
            json!("UNUSED PE"),
        )
    });
    assert!(adapt(&sql, &wrong, &selected_postqual(&sql, &wrong)).is_err());
}

#[test]
fn postqual_locations_keep_hyphenated_jurisdictions_and_reject_disagreeing_posts(
) {
    assert_eq!(
        location("EAST-ISLAND - POST PCG", "POST PCG").0,
        "East-Island/Post PCG"
    );
    assert_eq!(
        location("EAST-ISLAND", "POST PCG").0,
        "East-Island/Post PCG"
    );
    assert_eq!(
        location("EAST-ISLAND-POST PCG", "POST PCG").0,
        "East-Island/Post PCG"
    );
    let (sql, base, _) = postqual_location_fixture();
    let wrong = changed_workbook(&base, |s| {
        set(
            &mut sheet_mut(s, "areas").rows[0],
            "name",
            json!("MAINLAND - SOUTH PCG"),
        )
    });
    refused_code(
        &sql,
        &wrong,
        &selected_postqual(&sql, &wrong),
        Code::ConflictingColumns,
    );
}

#[test]
fn historical_location_options_reject_malformed_validators_without_replacing_the_rest(
) {
    let (sql, base, mut realm) = postqual_location_fixture();
    let slot = &mut realm["components"]
        ["org.keycloak.userprofile.UserProfileProvider"][0]["config"]
        ["kc.user.profile.config"][0];
    let mut profile: Value =
        serde_json::from_str(slot.as_str().unwrap()).unwrap();
    profile["attributes"][0]["validations"]["options"] =
        json!("not an options validator");
    *slot = json!(profile.to_string());
    let adapted = adapt(&sql, &base, &selected_postqual(&sql, &base)).unwrap();
    let options = BuildOptions {
        base_export: Some(json!({"keycloak_event_realm":realm})),
        ..Default::default()
    };
    let errors = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &options,
        &Sources::default(),
    )
    .err()
    .expect("malformed restrictions must not become a usable package");
    assert!(errors.problems.iter().any(|p| p.code == Code::InvalidValue
        && p.message.contains("options validator")));
}

/// Meta #15465: an election's `ALLOW_INIT_REPORT` in the supplemental
/// workbook survives the Architect's historical door — converted, opened as a
/// plan (`openFromHistorical`) and compiled (`compilePlan`) — rather than only
/// the direct build.
#[test]
fn an_init_report_action_survives_the_historical_plan_route() {
    use crate::election_config::{
        architect, plan_from_workbook::plan_from_workbook,
    };

    let (sql, bytes) = fixture();
    let workbook = read_xlsx(&bytes).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    let schedule = sheets
        .iter_mut()
        .find(|s| s.key == "scheduledevents")
        .unwrap();
    // The demo workbook's shape: an action, and no voting window at all.
    schedule.rows = vec![row(
        "ScheduledEvents",
        0,
        vec![
            ("election_alias", json!("e1")),
            ("type", json!("ALLOW_INIT_REPORT")),
            ("date", json!("2026-11-29T12:00:00+08:00")),
        ],
    )];
    let xlsx = write_xlsx(&Workbook::new(sheets).unwrap()).unwrap();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    let read = plan_from_workbook(&adapted.workbook)
        .expect("the converted workbook opens in the wizard");
    let mut plan =
        architect::read_plan_value(serde_json::to_value(&read.plan).unwrap())
            .unwrap()
            .plan;
    plan.trustees = ["trustee-a", "trustee-b"]
        .map(|name| architect::Trustee {
            name: name.into(),
            email: format!("{name}@example.test"),
        })
        .to_vec();
    plan.trustee_threshold = 2;
    let templates = TemplateSet::builtin().unwrap();
    let compiled = architect::compile_plan(architect::Compile {
        plan: &plan,
        templates: &templates,
        options: &BuildOptions::default(),
        profile: None,
        sources: Some(&read.sources),
    })
    .unwrap_or_else(|report| panic!("the plan compiles:\n{report}"));
    let rows = &compiled.bundle.scheduled_events.rows;
    assert_eq!(rows.len(), 1);
    let election_id = compiled.bundle.export["elections"][0]["id"].clone();
    assert_eq!(
        rows[0][8],
        crate::election_config::JsonField::string("ALLOW_INIT_REPORT")
    );
    assert_eq!(
        rows[0][9],
        crate::election_config::JsonField::Value(json!({
            "cron": null,
            "scheduled_date": "2026-11-29T12:00:00+08:00",
        }))
    );
    assert_eq!(
        rows[0][10],
        crate::election_config::JsonField::Value(
            json!({"election_id": election_id})
        )
    );
}

/// The fixture's supplemental workbook with these ScheduledEvents rows,
/// converted and opened as a plan the way the Architect's historical door does.
fn opened_with_schedule(
    rows: Vec<Row>,
) -> Result<crate::election_config::plan_from_workbook::ReadPlan, Report> {
    let (sql, bytes) = fixture();
    let workbook = read_xlsx(&bytes).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    sheets
        .iter_mut()
        .find(|s| s.key == "scheduledevents")
        .unwrap()
        .rows = rows;
    let xlsx = write_xlsx(&Workbook::new(sheets).unwrap()).unwrap();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();
    crate::election_config::plan_from_workbook::plan_from_workbook(
        &adapted.workbook,
    )
}

/// An election's enrollment opening in the supplemental workbook survives the
/// historical door: converted, opened as a plan and compiled. The close is a
/// row naming no election, which is the whole event's (Meta #15588): Step
/// closes enrollment for every election at once.
#[test]
fn an_enrollment_opening_survives_the_historical_plan_route() {
    use crate::election_config::architect;

    let opening = row(
        "ScheduledEvents",
        0,
        vec![
            ("election_alias", json!("e1")),
            ("type", json!("START_ENROLLMENT_PERIOD")),
            ("date", json!("2026-11-29T12:00:00+08:00")),
        ],
    );
    let closing = row(
        "ScheduledEvents",
        1,
        vec![
            ("type", json!("END_ENROLLMENT_PERIOD")),
            ("date", json!("2026-12-20T17:00:00+08:00")),
        ],
    );
    let read = opened_with_schedule(vec![opening, closing])
        .expect("the converted workbook opens in the wizard");
    let mut plan =
        architect::read_plan_value(serde_json::to_value(&read.plan).unwrap())
            .unwrap()
            .plan;
    plan.trustees = ["trustee-a", "trustee-b"]
        .map(|name| architect::Trustee {
            name: name.into(),
            email: format!("{name}@example.test"),
        })
        .to_vec();
    plan.trustee_threshold = 2;
    let templates = TemplateSet::builtin().unwrap();
    let compiled = architect::compile_plan(architect::Compile {
        plan: &plan,
        templates: &templates,
        options: &BuildOptions::default(),
        profile: None,
        sources: Some(&read.sources),
    })
    .unwrap_or_else(|report| panic!("the plan compiles:\n{report}"));
    let rows = &compiled.bundle.scheduled_events.rows;
    assert_eq!(rows.len(), 2);
    let election_id = compiled.bundle.export["elections"][0]["id"].clone();
    let of_kind = |kind: &str| {
        rows.iter()
            .find(|row| {
                row[8] == crate::election_config::JsonField::string(kind)
            })
            .unwrap_or_else(|| panic!("{kind} is scheduled"))
    };
    let opens = of_kind("START_ENROLLMENT_PERIOD");
    assert_eq!(
        opens[9],
        crate::election_config::JsonField::Value(json!({
            "cron": null,
            "scheduled_date": "2026-11-29T12:00:00+08:00",
        }))
    );
    assert_eq!(
        opens[10],
        crate::election_config::JsonField::Value(
            json!({"election_id": election_id})
        )
    );
    let closes = of_kind("END_ENROLLMENT_PERIOD");
    assert_eq!(
        closes[9],
        crate::election_config::JsonField::Value(json!({
            "cron": null,
            "scheduled_date": "2026-12-20T17:00:00+08:00",
        }))
    );
    assert_ne!(
        closes[10],
        crate::election_config::JsonField::Value(
            json!({"election_id": election_id})
        ),
        "the close is the event's, not one election's"
    );
}

/// An enrollment that opens and never closes is allowed (meta#15588): no
/// warning when the converted workbook opens, no error when it is validated.
#[test]
fn an_enrollment_opening_without_a_close_is_allowed_on_the_historical_route() {
    let opening = row(
        "ScheduledEvents",
        0,
        vec![
            ("election_alias", json!("e1")),
            ("type", json!("START_ENROLLMENT_PERIOD")),
            ("date", json!("2026-11-29T12:00:00+08:00")),
        ],
    );
    let read = opened_with_schedule(vec![opening])
        .expect("the converted workbook opens in the wizard");
    assert!(
        !read
            .report
            .problems
            .iter()
            .any(|problem| problem.message.contains("ENROLLMENT")),
        "{}",
        read.report
    );
    let checked = crate::election_config::architect::validate_plan(
        &read.plan,
        &read.sources,
    );
    assert!(
        !checked
            .errors()
            .any(|problem| problem.message.contains("ENROLLMENT")),
        "{checked}"
    );
}

/// A supplemental-workbook row with an alias is that election's, and the
/// platform closes enrollment for the whole event, so an election's
/// END_ENROLLMENT_PERIOD is refused when the converted workbook is opened
/// rather than imported as a close for every election.
#[test]
fn an_elections_enrollment_close_is_refused_on_the_historical_plan_route() {
    let close = row(
        "ScheduledEvents",
        0,
        vec![
            ("election_alias", json!("e1")),
            ("type", json!("END_ENROLLMENT_PERIOD")),
            ("date", json!("2027-01-15T17:00:00+08:00")),
        ],
    );
    let refused = opened_with_schedule(vec![close])
        .expect_err("an election's enrollment close is refused");
    assert!(
        refused.errors().any(|p| p.message.contains("event-wide")
            && p.message.contains("END_ENROLLMENT_PERIOD")),
        "{refused}"
    );
}

fn ert_areas() -> BTreeMap<String, Row> {
    [
        ("area-th", "KINGDOM OF THAILAND"),
        ("area-bd", "PEOPLES REPUBLIC OF BANGLADESH"),
    ]
    .into_iter()
    .enumerate()
    .map(|(n, (id, name))| {
        (
            id.to_string(),
            row(
                "Areas",
                n,
                vec![("external_id", json!(id)), ("name", json!(name))],
            ),
        )
    })
    .collect()
}

fn official_voters() -> Vec<Row> {
    vec![row(
        "Voters",
        0,
        vec![
            ("username", json!("v-0000")),
            ("area.external_id", json!("area-th")),
        ],
    )]
}

fn ert_row(n: usize, extra: Vec<(&str, Value)>) -> Row {
    let mut cells = vec![
        ("username", json!(format!("ert-th-{n:03}"))),
        ("ert", json!(true)),
        ("area_name", json!("KINGDOM OF THAILAND")),
        ("authorized-election-ids", json!(["e1-test"])),
        ("email", json!(format!("ert-th-{n:03}@example.test"))),
    ];
    for (column, value) in extra {
        cells.retain(|(name, _)| *name != column);
        cells.push((column, value));
    }
    row("Voters", n, cells)
}

#[test]
fn flagged_voters_rows_become_the_ert_census_and_never_the_official_one() {
    let sheet = rows_sheet(
        "Voters",
        vec![
            ert_row(0, vec![]),
            ert_row(1, vec![("ert", json!("TRUE")), ("enabled", json!(true))]),
            // An official supplement beside them, as before.
            row(
                "Voters",
                2,
                vec![
                    ("username", json!("v-0000")),
                    ("ert", json!(false)),
                    ("email_verified", json!(true)),
                ],
            ),
        ],
    );
    let ert =
        ert_voter_rows(Some(&sheet), &official_voters(), &ert_areas()).unwrap();
    assert_eq!(ert.len(), 2);
    assert_eq!(ert[0].get("username"), Some(&json!("ert-th-000")));
    assert_eq!(ert[0].get("area.external_id"), Some(&json!("area-th")));
    assert_eq!(
        ert[0].get("authorized-election-ids"),
        Some(&json!(["e1-test"]))
    );
    assert_eq!(ert[0].get("email"), Some(&json!("ert-th-000@example.test")));
    assert_eq!(ert[1].get("enabled"), Some(&json!(true)));
    for voter in &ert {
        assert!(voter.get("ert").is_none() && voter.get("area_name").is_none());
    }

    // The official census gets only its own supplement: no ERT account, and
    // no "no source census row" refusal for the ERT usernames.
    let mut official = official_voters();
    apply_voter_rows(
        Some(&sheet),
        &mut official,
        CensusPolicy::PreserveSourceVoters,
    )
    .unwrap();
    assert_eq!(official.len(), 1);
    assert_eq!(official[0].get("email_verified"), Some(&json!(true)));
    assert!(official[0].get("ert").is_none());
}

#[test]
fn an_unmarked_row_without_a_census_account_is_still_refused() {
    for flag in [
        None,
        Some(json!(false)),
        Some(json!("FALSE")),
        Some(json!("")),
    ] {
        let mut cells = vec![
            ("username", json!("ert-th-000")),
            ("email", json!("x@example.test")),
        ];
        if let Some(flag) = flag.clone() {
            cells.push(("ert", flag));
        }
        let sheet = rows_sheet("Voters", vec![row("Voters", 0, cells)]);
        let mut official = official_voters();
        let refused = apply_voter_rows(
            Some(&sheet),
            &mut official,
            CensusPolicy::PreserveSourceVoters,
        )
        .unwrap_err();
        assert_eq!(refused.code, Code::DanglingReference, "{flag:?}");
        assert!(ert_voter_rows(Some(&sheet), &official, &ert_areas())
            .unwrap()
            .is_empty());
    }
    // An official row may not state an area: it comes from SQL.
    let sheet = rows_sheet(
        "Voters",
        vec![row(
            "Voters",
            0,
            vec![
                ("username", json!("v-0000")),
                ("area_name", json!("KINGDOM OF THAILAND")),
            ],
        )],
    );
    let refused = apply_voter_rows(
        Some(&sheet),
        &mut official_voters(),
        CensusPolicy::PreserveSourceVoters,
    )
    .unwrap_err();
    assert_eq!(refused.code, Code::ConflictingColumns);
}

#[test]
fn a_flagged_row_is_refused_rather_than_guessed() {
    let refusals: Vec<(Row, Option<&str>)> = vec![
        // Only TRUE, FALSE or blank flag a row.
        (ert_row(0, vec![("ert", json!("yes"))]), Some("ert")),
        (ert_row(0, vec![("ert", json!(1))]), Some("ert")),
        // Its area is a configured one, stated by name, exactly once.
        (
            ert_row(0, vec![("area_name", json!(""))]),
            Some("area_name"),
        ),
        (
            ert_row(0, vec![("area_name", json!("ATLANTIS"))]),
            Some("area_name"),
        ),
        // A stated eligibility must still be valid.
        (
            ert_row(0, vec![("authorized-election-ids", json!(7))]),
            Some("authorized-election-ids"),
        ),
        // It is nobody: no official username, no real address, no identity.
        (
            ert_row(0, vec![("username", json!("v-0000"))]),
            Some("username"),
        ),
        (
            ert_row(0, vec![("email", json!("someone@gmail.com"))]),
            Some("email"),
        ),
        (
            ert_row(
                0,
                vec![("sequent.read-only.id-card-number", json!("P123"))],
            ),
            Some("sequent.read-only.id-card-number"),
        ),
    ];
    for (bad, column) in refusals {
        let sheet = rows_sheet("Voters", vec![bad.clone()]);
        let refused =
            ert_voter_rows(Some(&sheet), &official_voters(), &ert_areas())
                .expect_err(&format!("{:?}", bad.cells));
        assert_eq!(
            refused.at.as_ref().and_then(|at| at.column.as_deref()),
            column,
            "{:?}",
            bad.cells
        );
    }
    // The same synthetic voter twice.
    let sheet =
        rows_sheet("Voters", vec![ert_row(0, vec![]), ert_row(0, vec![])]);
    let refused =
        ert_voter_rows(Some(&sheet), &official_voters(), &ert_areas())
            .unwrap_err();
    assert_eq!(refused.code, Code::DuplicateId);
    // An area name two configured areas share.
    let mut areas = ert_areas();
    areas.insert(
        "area-th-2".into(),
        row(
            "Areas",
            2,
            vec![
                ("external_id", json!("area-th-2")),
                ("name", json!("KINGDOM OF THAILAND")),
            ],
        ),
    );
    let sheet = rows_sheet("Voters", vec![ert_row(0, vec![])]);
    let refused =
        ert_voter_rows(Some(&sheet), &official_voters(), &areas).unwrap_err();
    assert!(
        refused.message.contains("more than one"),
        "{}",
        refused.message
    );
}

/// The ERT test areas, each with its configured Post as its description.
fn ert_areas_with_posts() -> BTreeMap<String, Row> {
    let mut areas = ert_areas();
    for (id, post) in [("area-th", "BANGKOK PE"), ("area-bd", "DHAKA PE")] {
        set(areas.get_mut(id).unwrap(), "description", json!(post));
    }
    areas
}

/// A generated, fictional identity: no real person's name or birthday.
fn fictional_identity(n: usize) -> Vec<(&'static str, Value)> {
    vec![
        ("first_name", json!(format!("Testfirst{n}"))),
        ("middleName", json!(format!("Testmiddle{n}"))),
        ("last_name", json!(format!("Testlast{n}"))),
        ("dateOfBirth", json!(format!("2000-01-{:02}", n + 1))),
    ]
}

#[test]
fn a_flagged_row_may_carry_a_generated_identity_with_its_posts_embassy() {
    let mut rows = vec![ert_row(0, fictional_identity(0))];
    // Blank identity values are accepted and carry nothing.
    rows.push(ert_row(
        1,
        vec![
            ("first_name", json!("")),
            ("middleName", Value::Null),
            ("last_name", json!("  ")),
            ("dateOfBirth", json!("")),
        ],
    ));
    // An identity-less row, as before.
    rows.push(ert_row(2, vec![]));
    let sheet = rows_sheet("Voters", rows);
    let areas = ert_areas_with_posts();
    let ert = ert_voter_rows(Some(&sheet), &official_voters(), &areas).unwrap();
    assert_eq!(ert.len(), 3);
    for (column, value) in fictional_identity(0) {
        assert_eq!(ert[0].get(column), Some(&value), "{column}");
    }
    // The embassy is the configured Post's, formatted as the official
    // census's is, never the area name's.
    let post = format_embassy("BANGKOK PE");
    assert_eq!(ert[0].get("embassy"), Some(&json!(post)));
    assert_ne!(post, format_embassy("KINGDOM OF THAILAND"));
    // Rows without an identity are exactly the rows they were before.
    let plain =
        rows_sheet("Voters", vec![ert_row(1, vec![]), ert_row(2, vec![])]);
    let before =
        ert_voter_rows(Some(&plain), &official_voters(), &areas).unwrap();
    assert_eq!(ert[1].cells, before[0].cells);
    assert_eq!(ert[2].cells, before[1].cells);
    for voter in &ert[1..] {
        for column in ERT_IDENTITY_COLUMNS.iter().chain(&["embassy"]) {
            assert!(voter.get(column).is_none(), "{column}");
        }
    }
}

#[test]
fn a_flagged_rows_identity_is_refused_rather_than_guessed() {
    let refusals: Vec<(Row, &str)> = vec![
        // dateOfBirth is a real date written strictly YYYY-MM-DD.
        (
            ert_row(0, vec![("dateOfBirth", json!("2000-1-01"))]),
            "dateOfBirth",
        ),
        (
            ert_row(0, vec![("dateOfBirth", json!("2000-02-30"))]),
            "dateOfBirth",
        ),
        (
            ert_row(0, vec![("dateOfBirth", json!("01/02/2000"))]),
            "dateOfBirth",
        ),
        (
            ert_row(0, vec![("dateOfBirth", json!("20000102"))]),
            "dateOfBirth",
        ),
        (
            ert_row(
                0,
                vec![("dateOfBirth", json!("2000-01-02T00:00:00+00:00"))],
            ),
            "dateOfBirth",
        ),
        (
            ert_row(0, vec![("dateOfBirth", json!("+2000-01-02"))]),
            "dateOfBirth",
        ),
        (
            ert_row(0, vec![("dateOfBirth", json!(36527))]),
            "dateOfBirth",
        ),
        // Names are text.
        (ert_row(0, vec![("first_name", json!(7))]), "first_name"),
        (ert_row(0, vec![("last_name", json!(true))]), "last_name"),
        (
            ert_row(0, vec![("middleName", json!("Test\u{7}"))]),
            "middleName",
        ),
        // The embassy and the ID card are never stated by the row.
        (
            ert_row(0, vec![("embassy", json!("Bangkok PE"))]),
            "embassy",
        ),
        (
            ert_row(
                0,
                [
                    fictional_identity(0),
                    vec![("sequent.read-only.id-card-number", json!("P123"))],
                ]
                .concat(),
            ),
            "sequent.read-only.id-card-number",
        ),
    ];
    for (bad, column) in refusals {
        let sheet = rows_sheet("Voters", vec![bad.clone()]);
        let refused = ert_voter_rows(
            Some(&sheet),
            &official_voters(),
            &ert_areas_with_posts(),
        )
        .expect_err(&format!("{:?}", bad.cells));
        assert_eq!(
            refused.at.as_ref().and_then(|at| at.column.as_deref()),
            Some(column),
            "{:?}",
            bad.cells
        );
    }
    // An identity needs the area's configured Post; it is never invented
    // from the area name.
    let sheet = rows_sheet("Voters", vec![ert_row(0, fictional_identity(0))]);
    let refused =
        ert_voter_rows(Some(&sheet), &official_voters(), &ert_areas())
            .unwrap_err();
    assert!(
        refused.message.contains("configured Post"),
        "{}",
        refused.message
    );
    // Without an identity, an area with no Post is accepted as before.
    let sheet = rows_sheet("Voters", vec![ert_row(0, vec![])]);
    ert_voter_rows(Some(&sheet), &official_voters(), &ert_areas()).unwrap();
}

#[test]
fn an_official_row_may_not_state_an_identity_but_may_leave_it_blank() {
    for (column, value) in fictional_identity(0) {
        let sheet = rows_sheet(
            "Voters",
            vec![row(
                "Voters",
                0,
                vec![
                    ("username", json!("v-0000")),
                    ("ert", json!(false)),
                    (column, value.clone()),
                ],
            )],
        );
        let refused = apply_voter_rows(
            Some(&sheet),
            &mut official_voters(),
            CensusPolicy::PreserveSourceVoters,
        )
        .unwrap_err();
        assert_eq!(refused.code, Code::ConflictingColumns, "{column}");
        assert_eq!(
            refused.at.as_ref().and_then(|at| at.column.as_deref()),
            Some(column)
        );
        assert!(
            ert_voter_rows(Some(&sheet), &official_voters(), &ert_areas())
                .unwrap()
                .is_empty()
        );
    }
    // The identity headers are accepted; blank cells under them change nothing.
    let sheet = rows_sheet(
        "Voters",
        vec![row(
            "Voters",
            0,
            vec![
                ("username", json!("v-0000")),
                ("email_verified", json!(true)),
                ("first_name", json!("")),
                ("dateOfBirth", Value::Null),
            ],
        )],
    );
    let mut official = official_voters();
    apply_voter_rows(
        Some(&sheet),
        &mut official,
        CensusPolicy::PreserveSourceVoters,
    )
    .unwrap();
    assert_eq!(
        official[0].cells,
        vec![
            ("username".to_string(), json!("v-0000")),
            ("area.external_id".to_string(), json!("area-th")),
            ("email_verified".to_string(), json!(true)),
        ]
    );
    // Any other identity-like header is still refused outright.
    for header in ["embassy", "firstName", "date_of_birth", "suffix"] {
        let sheet = rows_sheet(
            "Voters",
            vec![row(
                "Voters",
                0,
                vec![("username", json!("v-0000")), (header, json!("x"))],
            )],
        );
        let refused = apply_voter_rows(
            Some(&sheet),
            &mut official_voters(),
            CensusPolicy::PreserveSourceVoters,
        )
        .unwrap_err();
        assert_eq!(refused.code, Code::ConflictingColumns, "{header}");
    }
}

/// The Voters sheet of a release-shaped workbook: every identity header
/// present, eight synthetic ERT accounts of `area` eligible for `twin`, only
/// the first two with a (generated) identity.
fn release_shaped_ert_overlay(area: &str, twin: &str) -> Vec<u8> {
    release_shaped_ert_overlay_with(area, twin, fictional_identity)
}

/// [`release_shaped_ert_overlay`], the first two accounts' identities from
/// `identity_of`.
fn release_shaped_ert_overlay_with(
    area: &str,
    twin: &str,
    identity_of: fn(usize) -> Vec<(&'static str, Value)>,
) -> Vec<u8> {
    let headers: Vec<String> = [
        "username",
        "email",
        "email_verified",
        "enabled",
        "authorized-election-ids",
        "ert",
        "area_name",
        "first_name",
        "middleName",
        "last_name",
        "dateOfBirth",
    ]
    .iter()
    .map(|header| header.to_string())
    .collect();
    let rows = (0..8)
        .map(|n| {
            let identity = if n < 2 { identity_of(n) } else { vec![] };
            ert_row(
                n,
                [
                    vec![
                        ("area_name", json!(area)),
                        ("authorized-election-ids", json!([twin])),
                        ("email_verified", json!(true)),
                        ("enabled", json!(true)),
                    ],
                    identity,
                ]
                .concat(),
            )
        })
        .collect();
    let (_, xlsx) = overseas_voter_fixture("", "");
    let workbook = crate::election_config::xlsx::read_xlsx(&xlsx).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    let mut voters = rows_sheet("Voters", rows);
    voters.headers = headers;
    sheets.push(voters);
    write_xlsx(&Workbook::new(sheets).unwrap()).unwrap()
}

fn read_csv(bytes: &[u8]) -> (Vec<String>, Vec<BTreeMap<String, String>>) {
    let mut reader = csv::Reader::from_reader(bytes);
    let headers: Vec<String> = reader
        .headers()
        .unwrap()
        .iter()
        .map(str::to_string)
        .collect();
    let rows = reader
        .records()
        .map(|record| {
            headers
                .iter()
                .cloned()
                .zip(record.unwrap().iter().map(str::to_string))
                .collect()
        })
        .collect();
    (headers, rows)
}

#[test]
fn a_release_shaped_ert_roster_keeps_its_generated_identities_in_the_ert_census_alone(
) {
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let official = adapt(&sql, &xlsx, &preserving()).unwrap().workbook;
    let (_, election, area) = ert_overlay(&sql, json!("twin"));
    let twin = format!("{election}:test");
    let workbook = release_shaped_ert_overlay(&area, &twin);
    // The headers survive the xlsx round trip, identity columns included.
    let read = crate::election_config::xlsx::read_xlsx(&workbook).unwrap();
    let voters_sheet = read.sheet("voters").unwrap();
    for header in ERT_IDENTITY_COLUMNS {
        assert!(voters_sheet.headers.iter().any(|h| h == header), "{header}");
    }
    assert_eq!(voters_sheet.rows.len(), 8);

    let paired = adapt(&sql, &workbook, &comelec_default_decisions())
        .unwrap()
        .workbook;
    // The official roster is the official build's, untouched.
    assert_eq!(
        sheet_rows(&paired, "voters")
            .iter()
            .map(|row| row.cells.clone())
            .collect::<Vec<_>>(),
        sheet_rows(&official, "voters")
            .iter()
            .map(|row| row.cells.clone())
            .collect::<Vec<_>>()
    );
    // The embassy is the area's configured Post, formatted as for the
    // official voters of that area.
    let area_row = sheet_rows(&paired, "areas")
        .iter()
        .find(|row| row.text("name") == Some(area.as_str()))
        .unwrap();
    let area_id = area_row.text("external_id").unwrap().to_string();
    let embassy = format_embassy(area_row.text("description").unwrap());
    assert!(!embassy.is_empty());
    assert_ne!(embassy, format_embassy(&area));
    for voter in sheet_rows(&paired, "voters")
        .iter()
        .filter(|row| row.text("area.external_id") == Some(area_id.as_str()))
    {
        assert_eq!(voter.text("embassy"), Some(embassy.as_str()));
    }

    let bundle = build(
        &paired,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let layout = archive::layout(&bundle);
    let member = |name: &str| {
        layout
            .importable
            .iter()
            .find(|artifact| artifact.name == name)
            .unwrap_or_else(|| panic!("{name} in the event zip"))
            .bytes
            .clone()
    };
    // The actual ERT census member of the event zip.
    let (columns, ert) =
        read_csv(&member(&format!("ert_census-{}.csv", bundle.event_id)));
    assert_eq!(ert.len(), 8);
    for column in ERT_IDENTITY_COLUMNS.iter().chain(&["embassy"]) {
        assert!(columns.iter().any(|c| c == column), "{column}: {columns:?}");
    }
    for (n, voter) in ert.iter().enumerate() {
        assert_eq!(voter["username"], format!("ert-th-{n:03}"));
        assert_eq!(voter["area_name"], area);
        assert_eq!(voter["authorized-election-ids"], twin);
        if n < 2 {
            for (column, value) in fictional_identity(n) {
                assert_eq!(voter[column], value.as_str().unwrap(), "{column}");
            }
            assert_eq!(voter["embassy"], embassy);
        } else {
            // The identity-less accounts stay identity-less.
            for column in ERT_IDENTITY_COLUMNS.iter().chain(&["embassy"]) {
                assert_eq!(voter[*column], "", "{n} {column}");
            }
        }
    }
    // The official census member holds none of them, nor their identities.
    let census = layout
        .importable
        .iter()
        .find(|artifact| {
            crate::election_config::package_contract::is_census_member(
                &artifact.name,
            )
        })
        .unwrap();
    let (_, official_rows) = read_csv(&census.bytes);
    assert_eq!(official_rows.len(), sheet_rows(&official, "voters").len());
    let text = String::from_utf8(census.bytes.clone()).unwrap();
    for needle in [
        "ert-th-",
        "Testfirst",
        "Testmiddle",
        "Testlast",
        "2000-01-01",
    ] {
        assert!(!text.contains(needle), "{needle} in the official census");
    }
}

/// A release-shaped roster where every identity cell is blank builds the
/// same ERT census as one with no identity headers at all.
#[test]
fn blank_identity_headers_leave_the_ert_census_as_it_was() {
    let (sql, _) = overseas_voter_fixture("", "");
    let (plain, election, area) = ert_overlay(&sql, json!("twin"));
    let twin = format!("{election}:test");
    let census = |xlsx: &[u8]| {
        let paired = adapt(&sql, xlsx, &comelec_default_decisions())
            .unwrap()
            .workbook;
        build(
            &paired,
            &TemplateSet::builtin().unwrap(),
            &BuildOptions::default(),
            &Sources::default(),
        )
        .unwrap()
        .ert_voters
        .unwrap()
    };
    // The headers alone, no identity values: one row, as ert_overlay's.
    let (_, xlsx) = overseas_voter_fixture("", "");
    let workbook = crate::election_config::xlsx::read_xlsx(&xlsx).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    let mut voters = rows_sheet(
        "Voters",
        vec![ert_row(
            0,
            vec![
                ("area_name", json!(area)),
                ("authorized-election-ids", json!([twin])),
            ],
        )],
    );
    voters
        .headers
        .extend(ERT_IDENTITY_COLUMNS.iter().map(|header| header.to_string()));
    sheets.push(voters);
    let headed = write_xlsx(&Workbook::new(sheets).unwrap()).unwrap();
    assert_eq!(census(&headed[..]), census(&plain[..]));
}

/// A generated identity with its optional middle name left explicitly blank.
fn fictional_identity_without_middle_name(
    n: usize,
) -> Vec<(&'static str, Value)> {
    let mut identity = fictional_identity(n);
    identity.retain(|(column, _)| *column != "middleName");
    identity.push(("middleName", json!("")));
    identity
}

/// Two furnished identities that both leave the optional middle name blank
/// still give the ERT census its `middleName` column (blank), the column the
/// enrollment lookup reads; the other accounts stay identity-less and the
/// official census is untouched.
#[test]
fn furnished_ert_identities_keep_a_blank_middle_name_column() {
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let official = adapt(&sql, &xlsx, &preserving()).unwrap().workbook;
    let (_, election, area) = ert_overlay(&sql, json!("twin"));
    let twin = format!("{election}:test");
    let workbook = release_shaped_ert_overlay_with(
        &area,
        &twin,
        fictional_identity_without_middle_name,
    );
    let paired = adapt(&sql, &workbook, &comelec_default_decisions())
        .unwrap()
        .workbook;
    assert_eq!(
        sheet_rows(&paired, "voters")
            .iter()
            .map(|row| row.cells.clone())
            .collect::<Vec<_>>(),
        sheet_rows(&official, "voters")
            .iter()
            .map(|row| row.cells.clone())
            .collect::<Vec<_>>()
    );
    let ert = build(
        &paired,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap()
    .ert_voters
    .unwrap();
    let at = |column: &str| {
        let index = ert.columns.iter().position(|c| c == column);
        assert!(index.is_some(), "{column}: {:?}", ert.columns);
        index.unwrap()
    };
    let middle = at("middleName");
    let first = at("first_name");
    let birth = at("dateOfBirth");
    let embassy = at("embassy");
    assert_eq!(ert.rows.len(), 8);
    for (n, row) in ert.rows.iter().enumerate() {
        assert_eq!(row[middle], "", "{n}");
        if n < 2 {
            assert_eq!(row[first], format!("Testfirst{n}"));
            assert_eq!(row[birth], format!("2000-01-{:02}", n + 1));
            assert!(!row[embassy].is_empty(), "{n}");
        } else {
            for index in [first, birth, embassy] {
                assert_eq!(row[index], "", "{n}");
            }
        }
    }
}

fn with_twins() -> HistoricalOptions {
    HistoricalOptions {
        ert_test_elections: true,
        ..preserving()
    }
}

fn sheet_rows<'a>(workbook: &'a Workbook, key: &str) -> &'a [Row] {
    workbook.rows(key)
}

fn ids_of(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|row| row.text("external_id").unwrap().to_string())
        .collect()
}

#[test]
fn the_ert_test_elections_are_chosen_explicitly_and_omitted_otherwise() {
    let encoded = serde_json::to_value(preserving()).unwrap();
    assert!(encoded.get("ertTestElections").is_none());
    let chosen = serde_json::to_value(with_twins()).unwrap();
    assert_eq!(chosen["ertTestElections"], json!(true));
    let read: HistoricalOptions = serde_json::from_value(chosen).unwrap();
    assert!(read.ert_test_elections);
}

#[test]
fn every_resolved_election_gets_one_test_twin_and_the_official_graph_is_unchanged(
) {
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let official = adapt(&sql, &xlsx, &preserving()).unwrap().workbook;
    let (ert, _, _) = ert_overlay(&sql, json!("twin"));
    let paired = adapt(&sql, &ert, &with_twins()).unwrap().workbook;
    assert_eq!(
        adapt(&sql, &ert, &with_twins()).unwrap().workbook.sheets(),
        paired.sheets(),
        "deterministic"
    );

    for key in ["elections", "contests", "candidates"] {
        let originals = sheet_rows(&official, key);
        let all = sheet_rows(&paired, key);
        assert!(!originals.is_empty(), "{key}");
        assert_eq!(all.len(), originals.len() * 2, "{key}");
        // Each original is still there, exactly as the official build has
        // it; its one twin is checked below.
        for (id, original) in ids_of(originals).iter().zip(originals) {
            let kept = all
                .iter()
                .find(|row| row.text("external_id") == Some(id))
                .unwrap();
            assert_eq!(kept.cells, original.cells, "{key} {id}");
        }
    }

    let elections = sheet_rows(&paired, "elections");
    for original in sheet_rows(&official, "elections") {
        let id = original.text("external_id").unwrap();
        let twin = elections
            .iter()
            .find(|row| row.text("external_id") == Some(&format!("{id}:test")))
            .expect("the twin election");
        assert_eq!(twin.get("annotations.test_copy_of"), Some(&json!(id)));
        assert!(original.get("annotations.test_copy_of").is_none());
        assert_eq!(
            twin.text("alias").map(str::to_string),
            original.text("alias").map(|alias| format!("{alias} TEST"))
        );
        for (column, value) in &original.cells {
            if column.starts_with("presentation.i18n.")
                && column.ends_with(".name")
            {
                assert_eq!(
                    twin.get(column),
                    Some(&json!(format!("{} TEST", value.as_str().unwrap())))
                );
            }
        }
    }

    // Each twin contest is its original's, under the twin election.
    let contests = sheet_rows(&paired, "contests");
    for original in sheet_rows(&official, "contests") {
        let id = original.text("external_id").unwrap();
        let election = original.text("election.external_id").unwrap();
        let twin = contests
            .iter()
            .find(|row| row.text("external_id") == Some(&format!("{id}:test")))
            .expect("the twin contest");
        assert_eq!(
            twin.text("election.external_id"),
            Some(format!("{election}:test").as_str())
        );
    }
    // Candidates move with their contest; links reach the same areas.
    let candidates = sheet_rows(&paired, "candidates");
    for original in sheet_rows(&official, "candidates") {
        let contest = original.text("contest.external_id").unwrap();
        let id = original.text("external_id").unwrap();
        let twin_contest = format!("{contest}:test");
        let twin_id = id.replacen(contest, &twin_contest, 1);
        let twin = candidates
            .iter()
            .find(|row| row.text("external_id") == Some(&twin_id))
            .expect("the twin candidate");
        assert_eq!(
            twin.text("contest.external_id"),
            Some(twin_contest.as_str())
        );
    }
    let links = sheet_rows(&paired, "areacontests");
    let official_links = sheet_rows(&official, "areacontests");
    assert_eq!(links.len(), official_links.len() * 2);
    for original in official_links {
        let area = original.text("area.external_id").unwrap();
        let contest = original.text("contest.external_id").unwrap();
        assert!(links.iter().any(|row| {
            row.text("area.external_id") == Some(area)
                && row.text("contest.external_id")
                    == Some(format!("{contest}:test").as_str())
        }));
    }
}

#[test]
fn historical_xlsx_schedules_reach_only_the_intended_package_members() {
    use crate::election_config::{
        architect::{compile_plan, Compile, Trustee},
        archive::layout,
        companion::CompanionEventsPolicy,
        plan_from_workbook::plan_from_workbook,
    };

    let (sql, _) = overseas_voter_fixture("", "");
    let (xlsx, _, _) = ert_overlay(&sql, json!("twin"));
    let scoped = changed_workbook(&xlsx, |sheets| {
        let schedule = sheet_mut(sheets, "scheduledevents");
        let original = schedule.rows[0].clone();
        schedule.rows =
            [(" LIVE ", "10"), ("FTL", "11"), ("ert", "12"), ("", "13")]
                .into_iter()
                .map(|(target, day)| {
                    let mut row = original.clone();
                    set(&mut row, "election_event_type", json!(target));
                    set(
                        &mut row,
                        "date",
                        json!(format!("2027-01-{day}T10:00:00+08:00")),
                    );
                    if target == "ert" || target.is_empty() {
                        row.cells.retain(|(key, _)| key != "election_alias");
                    }
                    if target.is_empty() {
                        set(&mut row, "type", json!("ALLOW_INIT_REPORT"));
                    }
                    row
                })
                .collect();
    });
    let workbook = adapt(&sql, &scoped, &with_twins()).unwrap().workbook;
    let mut read = plan_from_workbook(&workbook).unwrap();
    read.plan.companion_events = CompanionEventsPolicy::FinalTestAndRehearsal;
    read.plan.trustees = ["a", "b"]
        .map(|name| Trustee {
            name: name.into(),
            email: format!("{name}@example.test"),
        })
        .to_vec();
    read.plan.trustee_threshold = 2;
    let compiled = compile_plan(Compile {
        plan: &read.plan,
        templates: &TemplateSet::builtin().unwrap(),
        options: &BuildOptions::default(),
        profile: None,
        sources: Some(&read.sources),
    })
    .unwrap_or_else(|report| panic!("{report}"));
    let files = layout(&compiled.bundle).importable;
    assert!(!files
        .iter()
        .any(|f| f.name.starts_with("export_scheduled_events")));
    // Each Post schedule goes to the Post and its TEST twin, but the ERT
    // row and the legacy shared row are each a single event-wide action.
    for (target, day, count) in
        [("live", "10", 2), ("ftl", "11", 2), ("ert", "12", 1)]
    {
        let name =
            format!("scoped_dates_{target}-{}.csv", compiled.bundle.event_id);
        let csv = std::str::from_utf8(
            &files.iter().find(|f| f.name == name).unwrap().bytes,
        )
        .unwrap();
        assert_eq!(csv.lines().count(), 1 + count + 1, "{target}");
        assert_eq!(
            csv.matches(&format!("2027-01-{day}T")).count(),
            count,
            "{target}"
        );
        assert_eq!(csv.matches("2027-01-13T").count(), 1, "{target}");
    }
}

#[test]
fn defaults_xlsx_preserves_target_when_expanding_posts_and_rejects_typos() {
    let sql = post_qualification_overseas();
    let workbook = |target| {
        defaults_workbook_with(|s| {
            let schedule = &mut sheet_mut(s, "scheduledevents").rows;
            set(&mut schedule[0], "election_event_type", json!(target));
            let mut close = schedule[0].clone();
            set(&mut close, "type", json!("END_ENROLLMENT_PERIOD"));
            schedule.push(close);
        })
    };
    let converted = adapt(&sql, &workbook("ert"), &defaulted()).unwrap();
    let rows = converted.workbook.rows("scheduledevents");
    assert_eq!(rows[0].text("election_event_type"), Some("ert"));
    assert!(rows[0].get("election.external_id").is_some());
    assert!(rows[1].get("election_event_type").is_none());
    assert_eq!(rows[2].text("election_event_type"), Some("ert"));
    assert!(
        rows[2].get("election.external_id").is_none(),
        "closing enrollment is event-wide"
    );
    let refused = adapt(&sql, &workbook("errt"), &defaulted()).unwrap_err();
    let at = refused.report.problems[0].at.as_ref().unwrap();
    assert_eq!(
        (at.row, at.column.as_deref()),
        (Some(2), Some("election_event_type"))
    );
}

#[test]
fn each_election_schedule_is_copied_to_its_twin_with_the_same_type_and_time() {
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let official = adapt(&sql, &xlsx, &preserving()).unwrap().workbook;
    let (ert, _, _) = ert_overlay(&sql, json!("twin"));
    let paired = adapt(&sql, &ert, &with_twins()).unwrap().workbook;
    let official_rows = sheet_rows(&official, "scheduledevents");
    let paired_rows = sheet_rows(&paired, "scheduledevents");
    assert!(!official_rows.is_empty());
    assert_eq!(paired_rows.len(), official_rows.len() * 2);
    let key = |row: &Row| {
        (
            row.text("election.external_id")
                .unwrap_or_default()
                .to_string(),
            row.text("event_type").unwrap_or_default().to_string(),
            row.get("scheduled_datetime").cloned(),
        )
    };
    for original in official_rows {
        let (election, kind, at) = key(original);
        assert!(paired_rows.iter().any(|row| key(row) == key(original)));
        assert_eq!(
            paired_rows
                .iter()
                .filter(|row| key(row)
                    == (format!("{election}:test"), kind.clone(), at.clone()))
                .count(),
            1,
            "{election} {kind}"
        );
    }
}

#[test]
fn an_event_schedule_row_is_kept_once_and_an_election_row_per_twin() {
    let mut elections = BTreeMap::from([(
        "e1".to_string(),
        row(
            "Elections",
            0,
            vec![("external_id", json!("e1")), ("alias", json!("E1"))],
        ),
    )]);
    let mut contests = BTreeMap::new();
    let mut candidates = BTreeMap::new();
    let mut links = BTreeMap::new();
    let mut schedules = vec![
        row(
            "ScheduledEvents",
            0,
            vec![
                ("election.external_id", json!("e1")),
                ("event_type", json!("START_VOTING_PERIOD")),
            ],
        ),
        row(
            "ScheduledEvents",
            1,
            vec![("event_type", json!("EVENT_WIDE"))],
        ),
    ];
    add_test_twins(
        &mut elections,
        &mut contests,
        &mut candidates,
        &mut links,
        &mut schedules,
    )
    .unwrap();
    let targets: Vec<Option<&str>> = schedules
        .iter()
        .map(|row| row.text("election.external_id"))
        .collect();
    assert_eq!(targets, vec![Some("e1"), Some("e1:test"), None]);
    // A presentation document's names are suffixed too, and it stays text.
    let mut election = row(
        "Elections",
        0,
        vec![(
            "presentation",
            json!(
                r#"{"i18n":{"en":{"name":"BANGKOK PCG","alias":"BANGKOK PCG"}},"language_conf":{}}"#
            ),
        )],
    );
    twin_names(&mut election).unwrap();
    let document: Value = serde_json::from_str(
        election.get("presentation").unwrap().as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(document["i18n"]["en"]["name"], json!("BANGKOK PCG TEST"));
    assert_eq!(document["i18n"]["en"]["alias"], json!("BANGKOK PCG TEST"));
    assert_eq!(document["language_conf"], json!({}));
}

#[test]
fn a_twin_id_that_is_already_configured_or_a_declared_twin_is_refused() {
    let mut elections = BTreeMap::from([
        (
            "e1".to_string(),
            row("Elections", 0, vec![("external_id", json!("e1"))]),
        ),
        (
            "e1:test".to_string(),
            row("Elections", 1, vec![("external_id", json!("e1:test"))]),
        ),
    ]);
    let refused = add_test_twins(
        &mut elections,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert_eq!(refused.code, Code::DuplicateId);
    let mut declared = BTreeMap::from([(
        "e1".to_string(),
        row(
            "Elections",
            0,
            vec![
                ("external_id", json!("e1")),
                ("annotations.test_copy_of", json!("x")),
            ],
        ),
    )]);
    let refused = add_test_twins(
        &mut declared,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert_eq!(refused.code, Code::ConflictingColumns);
}

fn labelled(id: &str, label: Option<Value>) -> (String, Row) {
    let mut cells = vec![("external_id", json!(id))];
    if let Some(label) = label {
        cells.push(("permission_label", label));
    }
    (id.to_string(), row("Elections", 0, cells))
}

fn twin_with_labels(
    elections: Vec<(String, Row)>,
) -> Result<BTreeMap<String, Row>, Problem> {
    let mut elections: BTreeMap<String, Row> = elections.into_iter().collect();
    add_test_twins(
        &mut elections,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut Vec::new(),
    )?;
    Ok(elections)
}

/// A TEST election carries its Post's label, the official election's,
/// never a TEST label of its own (meta#15602).
#[test]
fn a_test_twin_carries_its_official_elections_label() {
    let elections = twin_with_labels(vec![
        labelled("e1", Some(json!("BANGKOK"))),
        labelled("e2", Some(json!(" CANBERRA "))),
        labelled("e3", None),
        labelled("e4", Some(json!("  "))),
        labelled("e5", Some(Value::Null)),
    ])
    .unwrap();
    let label = |id: &str| elections[id].get("permission_label").cloned();
    assert_eq!(label("e1:test"), Some(json!("BANGKOK")));
    assert_eq!(label("e2:test"), Some(json!("CANBERRA")));
    // An unlabelled election's twin stays unlabelled.
    assert_eq!(label("e3:test"), None);
    assert_eq!(label("e4:test"), Some(json!("  ")));
    assert_eq!(label("e5:test"), Some(Value::Null));
    // The official elections keep their labels as written.
    assert_eq!(label("e1"), Some(json!("BANGKOK")));
    assert_eq!(label("e2"), Some(json!(" CANBERRA ")));
}

#[test]
fn an_official_label_is_copied_to_its_twin_as_written() {
    // No suffix is special any more: the twin carries the label verbatim.
    let elections =
        twin_with_labels(vec![labelled("e1", Some(json!(" BANGKOK-TEST ")))])
            .unwrap();
    assert_eq!(
        elections["e1:test"].get("permission_label"),
        Some(&json!("BANGKOK-TEST"))
    );
    let elections = vec![labelled("e1", Some(json!(["A"])))];
    let refused = twin_with_labels(elections).unwrap_err();
    assert_eq!(refused.code, Code::InvalidValue);
}

#[test]
fn an_official_label_that_is_not_one_atomic_label_is_refused() {
    // A list would be read back as several labels, so as more authority.
    let lists = ["A|B", "A||B", "A\"B", "A\\B"];
    let controls = ["A\tB", "A\nB", "A\u{7}B"];
    for label in lists.into_iter().chain(controls) {
        let elections = vec![labelled("e1", Some(json!(label)))];
        let refused = twin_with_labels(elections).unwrap_err();
        assert_eq!(refused.code, Code::InvalidValue, "{label:?}");
    }
    assert!(is_atomic_label("BANGKOK PCG"));
    assert!(!is_atomic_label("BANGKOK|TOKYO"));
}

fn admin(number: usize, labels: Option<Value>) -> Row {
    let mut cells = vec![("username", json!(format!("admin-{number}")))];
    if let Some(labels) = labels {
        cells.push(("permission_labels", labels));
    }
    row("AdminUsers", number, cells)
}

/// `xlsx` with every election labelled POST-ONE and two administrators.
fn labelled_with_admins(xlsx: &[u8]) -> Vec<u8> {
    let workbook = crate::election_config::xlsx::read_xlsx(xlsx).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    for sheet in &mut sheets {
        if sheet.key == "elections" {
            // The writer emits only declared columns.
            let label = "permission_label".to_string();
            if !sheet.headers.contains(&label) {
                sheet.headers.push(label);
            }
            for election in &mut sheet.rows {
                set(election, "permission_label", json!("POST-ONE"));
            }
        }
    }
    sheets.push(rows_sheet(
        "AdminUsers",
        vec![
            admin(0, Some(json!(["POST-ONE"]))),
            admin(1, Some(json!(["POST-TWO"]))),
        ],
    ));
    write_xlsx(&Workbook::new(sheets).unwrap()).unwrap()
}

#[test]
fn ert_twins_carry_their_posts_label_and_grant_no_administrator_anything() {
    let (sql, _) = overseas_voter_fixture("", "");
    // Without twins, a workbook without the synthetic ERT voters: only an
    // ERT build may carry them, so the same workbook would be refused.
    let plain = labelled_with_admins(&voter_overlay(vec![]));
    let (ert, _, _) = ert_overlay(&sql, json!("twin"));
    let ert = labelled_with_admins(&ert);

    let official = adapt(&sql, &plain, &preserving()).unwrap().workbook;
    for election in sheet_rows(&official, "elections") {
        assert!(election.get(TEST_TWIN_OF).is_none());
        assert_eq!(election.text("permission_label"), Some("POST-ONE"));
    }
    let paired = adapt(&sql, &ert, &with_twins()).unwrap().workbook;
    let elections = sheet_rows(&paired, "elections");
    assert!(!elections.is_empty());
    for election in elections {
        // Official and TEST alike: the Post's label (meta#15602).
        assert_eq!(election.text("permission_label"), Some("POST-ONE"));
    }
    // No TEST label exists to grant, so the Admin Users sheet is carried as
    // it is, with or without twins.
    for workbook in [&official, &paired] {
        let admins = sheet_rows(workbook, "adminusers");
        assert_eq!(admins.len(), 2);
        assert_eq!(
            admins[0].get("permission_labels"),
            Some(&json!(["POST-ONE"]))
        );
        assert_eq!(
            admins[1].get("permission_labels"),
            Some(&json!(["POST-TWO"]))
        );
    }
}

/// An ERT row of the fixture's first resolved area, eligible for `elections`.
fn ert_overlay(sql: &[u8], elections: Value) -> (Vec<u8>, String, String) {
    let plain = adapt(sql, &voter_overlay(vec![]), &preserving())
        .unwrap()
        .workbook;
    let link = sheet_rows(&plain, "areacontests")
        .iter()
        .find(|link| {
            link.text("contest.external_id")
                .is_some_and(|c| !c.ends_with(":test"))
        })
        .unwrap()
        .clone();
    let area_id = link.text("area.external_id").unwrap().to_string();
    let area = sheet_rows(&plain, "areas")
        .iter()
        .find(|area| area.text("external_id") == Some(&area_id))
        .unwrap()
        .text("name")
        .unwrap()
        .to_string();
    let contest = link.text("contest.external_id").unwrap();
    let election = sheet_rows(&plain, "contests")
        .iter()
        .find(|row| row.text("external_id") == Some(contest))
        .unwrap()
        .text("election.external_id")
        .unwrap()
        .to_string();
    let elections = match elections {
        Value::String(which) if which == "official" => {
            json!([election.clone()])
        }
        Value::String(which) if which == "twin" => {
            json!([format!("{election}:test")])
        }
        other => other,
    };
    let xlsx = voter_overlay(vec![ert_row(
        0,
        vec![
            ("area_name", json!(area)),
            ("authorized-election-ids", elections),
        ],
    )]);
    (xlsx, election, area)
}

/// The elections linked to `area_name`'s area in a converted workbook.
fn elections_of_area(workbook: &Workbook, area_name: &str) -> BTreeSet<String> {
    let area_id = sheet_rows(workbook, "areas")
        .iter()
        .find(|area| area.text("name") == Some(area_name))
        .and_then(|area| area.text("external_id"))
        .unwrap()
        .to_string();
    sheet_rows(workbook, "areacontests")
        .iter()
        .filter(|link| link.text("area.external_id") == Some(&area_id))
        .filter_map(|link| {
            let contest = link.text("contest.external_id")?;
            sheet_rows(workbook, "contests")
                .iter()
                .find(|row| row.text("external_id") == Some(contest))?
                .text("election.external_id")
                .map(str::to_string)
        })
        .collect()
}

/// meta#15703: a synthetic ERT voter may be eligible for the real ERT
/// election, its TEST twin or both, explicitly or (blank cell) by its area.
/// Every election it names must still exist and be in its own area.
#[test]
fn a_synthetic_ert_voter_may_be_eligible_for_the_real_and_test_elections_of_its_area(
) {
    let (sql, _) = overseas_voter_fixture("", "");
    // Without the ERT test elections there is nothing for it to vote in.
    let (xlsx, _, _) = ert_overlay(&sql, json!("twin"));
    let refused = adapt(&sql, &xlsx, &with_twins()).map(|_| ());
    assert!(refused.is_ok());
    let refused = adapt(&sql, &xlsx, &preserving()).unwrap_err();
    assert!(
        refused.report.problems[0]
            .message
            .contains("ertTestElections"),
        "{}",
        refused.report.problems[0].message
    );
    let ert_restriction = |workbook: &Workbook| {
        sheet_rows(workbook, "ertvoters")[0]
            .get("authorized-election-ids")
            .cloned()
    };
    // Explicit real + test, as the release roster writes it (`||`).
    let (_, election, area) = ert_overlay(&sql, json!("official"));
    let twin = format!("{election}:test");
    let (xlsx, _, _) = ert_overlay(&sql, json!(format!("{election}||{twin}")));
    let adapted = adapt(&sql, &xlsx, &with_twins()).unwrap();
    let keys = ert_restriction(&adapted.workbook).unwrap();
    let keys =
        crate::election_config::sheet::voter_election_keys(&keys).unwrap();
    assert_eq!(keys, vec![election.as_str(), twin.as_str()]);
    // Explicit real only.
    let (xlsx, _, _) = ert_overlay(&sql, json!("official"));
    let adapted = adapt(&sql, &xlsx, &with_twins()).unwrap();
    assert_eq!(ert_restriction(&adapted.workbook), Some(json!([election])));
    // Explicit test only, as before.
    let (xlsx, _, _) = ert_overlay(&sql, json!("twin"));
    adapt(&sql, &xlsx, &with_twins()).unwrap();
    // A blank cell is no restriction: the area gives both elections.
    let (xlsx, _, _) = ert_overlay(&sql, json!(""));
    let adapted = adapt(&sql, &xlsx, &with_twins()).unwrap();
    let blank = ert_restriction(&adapted.workbook);
    assert!(
        blank.as_ref().is_none_or(|value| {
            crate::election_config::sheet::voter_election_keys(value)
                .is_ok_and(|keys| keys.is_empty())
        }),
        "{blank:?}"
    );
    let in_area = elections_of_area(&adapted.workbook, &area);
    assert!(
        in_area.contains(&election) && in_area.contains(&twin),
        "{in_area:?}"
    );
    // An unknown election is refused.
    let (xlsx, _, _) = ert_overlay(&sql, json!(["center:none:context:x"]));
    let refused = adapt(&sql, &xlsx, &with_twins()).unwrap_err();
    assert!(
        refused.report.problems[0].message.contains(
            "'center:none:context:x' is not an election of this event"
        ),
        "{}",
        refused.report.problems[0].message
    );
    let (xlsx, _, _) = ert_overlay(&sql, json!(["center:none:context:x:test"]));
    let refused = adapt(&sql, &xlsx, &with_twins()).unwrap_err();
    assert!(refused.report.problems[0]
        .message
        .contains("is not an election of this event"));
    // An election of another area is refused.
    let all: BTreeSet<String> = sheet_rows(&adapted.workbook, "elections")
        .iter()
        .filter_map(|row| row.text("external_id").map(str::to_string))
        .collect();
    // The single-election fixture has none; the check runs when there is one.
    if let Some(elsewhere) = all.difference(&in_area).next().cloned() {
        let (xlsx, _, _) = ert_overlay(&sql, json!([elsewhere.clone()]));
        let refused = adapt(&sql, &xlsx, &with_twins()).unwrap_err();
        assert!(
            refused.report.problems[0].message.contains(&format!(
                "the election '{elsewhere}' has no contest in the voter's area"
            )),
            "{}",
            refused.report.problems[0].message
        );
    }
    // Malformed input is still refused.
    let (xlsx, _, _) = ert_overlay(&sql, json!(format!("{election}|")));
    adapt(&sql, &xlsx, &with_twins()).unwrap_err();
}

/// The decisions the COMELEC delivery profile fixes, as it hands them to the
/// core: ERT is on by default, with nothing for the operator to choose. The
/// voter-area join is this fixture's, since the profile's needs a mail
/// address column the synthetic dump does not have.
fn comelec_default_decisions() -> HistoricalOptions {
    let mut decisions: HistoricalOptions = serde_json::from_value(json!({
        "census": "preserve-source-voters",
        "ballot": "seat-plurality-at-large",
        "scope": "configured-seats-only",
        "voterAreaJoin": "mail-country-embassy",
        "ertTestElections": true,
    }))
    .expect("the COMELEC profile's decisions");
    assert!(decisions.ert_test_elections);
    decisions.voter_area_join = preserving().voter_area_join;
    decisions
}

#[test]
fn the_comelec_default_path_builds_the_ert_roster_apart_from_the_official_one()
{
    let (sql, xlsx) = overseas_voter_fixture("", "");
    let official = adapt(&sql, &xlsx, &preserving()).unwrap().workbook;
    let (ert, _, area) = ert_overlay(&sql, json!("twin"));
    let paired = adapt(&sql, &ert, &comelec_default_decisions())
        .unwrap()
        .workbook;
    // The official roster is the official build's, untouched.
    assert_eq!(
        sheet_rows(&paired, "voters")
            .iter()
            .map(|row| row.cells.clone())
            .collect::<Vec<_>>(),
        sheet_rows(&official, "voters")
            .iter()
            .map(|row| row.cells.clone())
            .collect::<Vec<_>>()
    );
    assert!(sheet_rows(&paired, "voters")
        .iter()
        .all(|voter| voter.text("username") != Some("ert-th-000")));
    // The ERT roster is its own sheet: the synthetic voter alone.
    let roster = sheet_rows(&paired, "ertvoters");
    assert_eq!(roster.len(), 1);
    assert_eq!(roster[0].text("username"), Some("ert-th-000"));
    assert!(sheet_rows(&paired, "areas").iter().any(|row| {
        row.text("name") == Some(area.as_str())
            && row.text("external_id") == roster[0].text("area.external_id")
    }));
    // And the twins exist, one per election.
    assert_eq!(
        sheet_rows(&paired, "elections").len(),
        sheet_rows(&official, "elections").len() * 2
    );

    // Building it writes the ERT census apart from the official one.
    let bundle = build(
        &paired,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap();
    let ert = bundle.ert_voters.as_ref().expect("the ERT census");
    let username = ert.columns.iter().position(|c| c == "username").unwrap();
    assert_eq!(
        ert.rows
            .iter()
            .map(|row| row[username].as_str())
            .collect::<Vec<_>>(),
        vec!["ert-th-000"]
    );
    let official_usernames: Vec<&str> = {
        let at = bundle
            .voters
            .columns
            .iter()
            .position(|c| c == "username")
            .unwrap();
        bundle
            .voters
            .rows
            .iter()
            .map(|row| row[at].as_str())
            .collect()
    };
    assert!(!official_usernames.contains(&"ert-th-000"));
    assert_eq!(
        official_usernames.len(),
        sheet_rows(&official, "voters").len()
    );
    // In the event zip, as its own member the census rule never matches.
    let layout = archive::layout(&bundle);
    let names: Vec<&str> =
        layout.importable.iter().map(|a| a.name.as_str()).collect();
    let ert_member = format!("ert_census-{}.csv", bundle.event_id);
    assert!(names.contains(&ert_member.as_str()), "{names:?}");
    assert!(!crate::election_config::package_contract::is_census_member(
        &ert_member
    ));
    assert_eq!(
        names
            .iter()
            .filter(|name| {
                crate::election_config::package_contract::is_census_member(name)
            })
            .count(),
        1
    );
    // Opened as an Architect plan, the roster is carried, never lost.
    let read =
        crate::election_config::plan_from_workbook::plan_from_workbook(&paired)
            .unwrap();
    assert!(read.plan.platform.iter().any(|sheet| {
        crate::election_config::sheet::normalise_sheet_name(&sheet.name)
            == "ertvoters"
            && sheet.rows.len() == 1
    }));
}

#[test]
fn the_comelec_default_path_refuses_a_missing_ert_roster_instead_of_real_voters(
) {
    let (sql, xlsx) = overseas_voter_fixture("", "");
    for workbook in [xlsx.clone(), voter_overlay(vec![])] {
        let refused =
            adapt(&sql, &workbook, &comelec_default_decisions()).unwrap_err();
        assert_eq!(
            refused.report.problems[0].id.as_deref(),
            Some("ert.roster-missing"),
            "{}",
            refused.report.problems[0].message
        );
    }
    // Only official supplements, no ERT row: still refused, never filled in.
    let supplements = voter_overlay(vec![row(
        "Voters",
        0,
        vec![
            ("username", json!("v-0000")),
            ("email_verified", json!(true)),
        ],
    )]);
    let refused =
        adapt(&sql, &supplements, &comelec_default_decisions()).unwrap_err();
    assert_eq!(
        refused.report.problems[0].id.as_deref(),
        Some("ert.roster-missing")
    );
    // Other profiles, which do not choose ERT, build as before.
    adapt(&sql, &xlsx, &preserving()).unwrap();
}

#[test]
fn a_test_twin_outside_the_voters_area_is_refused() {
    let elections = BTreeMap::from([(
        "e1:test".to_string(),
        row(
            "Elections",
            0,
            vec![
                ("external_id", json!("e1:test")),
                ("annotations.test_copy_of", json!("e1")),
            ],
        ),
    )]);
    let contests = BTreeMap::from([(
        "c1:test".to_string(),
        row(
            "Contests",
            0,
            vec![
                ("external_id", json!("c1:test")),
                ("election.external_id", json!("e1:test")),
            ],
        ),
    )]);
    let links = BTreeMap::from([(
        ("area-bd".to_string(), "c1:test".to_string()),
        row("AreaContests", 0, vec![]),
    )]);
    let voter = row(
        "Voters",
        0,
        vec![
            ("username", json!("ert-th-000")),
            ("area.external_id", json!("area-th")),
            ("authorized-election-ids", json!(["e1:test"])),
        ],
    );
    let refused = check_ert_eligibility(
        &[voter.clone()],
        true,
        &elections,
        &contests,
        &links,
    )
    .unwrap_err();
    assert!(
        refused.message.contains("no contest in the voter's area"),
        "{}",
        refused.message
    );
    let mut here = links.clone();
    here.insert(
        ("area-th".to_string(), "c1:test".to_string()),
        row("AreaContests", 1, vec![]),
    );
    check_ert_eligibility(&[voter], true, &elections, &contests, &here)
        .unwrap();
}

/// Every shape an election's presentation cell can take when it is twinned.
#[test]
fn twin_names_handles_every_presentation_shape() {
    // Not JSON: refused at the cell, never copied unsuffixed.
    let mut election =
        row("Elections", 0, vec![("presentation", json!("{not json"))]);
    let refused = twin_names(&mut election).unwrap_err();
    assert_eq!(refused.code, Code::InvalidValue);

    // Blank text or null: nothing to suffix, left exactly as it was.
    for blank in [json!(""), json!("   "), Value::Null] {
        let mut election = row("Elections", 0, vec![("presentation", blank)]);
        let before = election.cells.clone();
        twin_names(&mut election).unwrap();
        assert_eq!(election.cells, before);
    }

    // A native object: its names are suffixed and it stays an object; a
    // locale that is not an object is left alone.
    let mut election = row(
        "Elections",
        0,
        vec![(
            "presentation",
            json!({
                "i18n": {
                    "en": {"name": "BANGKOK PCG", "alias": "BANGKOK PCG"},
                    "tl": "not an object"
                },
                "language_conf": {}
            }),
        )],
    );
    twin_names(&mut election).unwrap();
    let presentation = election.get("presentation").unwrap();
    assert!(presentation.is_object());
    assert_eq!(
        presentation["i18n"]["en"]["name"],
        json!("BANGKOK PCG TEST")
    );
    assert_eq!(
        presentation["i18n"]["en"]["alias"],
        json!("BANGKOK PCG TEST")
    );
    assert_eq!(presentation["i18n"]["tl"], json!("not an object"));
    assert_eq!(presentation["language_conf"], json!({}));
}

/// meta#15584, meta#15585: a companion workbook keeps the event's presentation
/// as one JSON cell and again, whole, in Parameters (`election_event.presentation`).
/// Opened in the wizard, the languages, CSS, logo, portal wording and sign-in
/// page come through as the plan's own fields, and the package the wizard
/// builds keeps every one of them.
#[test]
fn a_historical_events_presentation_opens_in_the_wizard_and_survives_its_build()
{
    use crate::election_config::{
        architect, plan_from_workbook::plan_from_workbook,
    };

    let presentation = json!({
        "css": ".candidate { border-color: #0f054c; }",
        "logo_url": "data:image/svg+xml;base64,PHN2Zy8+",
        "i18n": {
            "en": {
                "name": "Synthetic Event",
                "votingPortal:breadcrumbSteps.electionList": "Ballot List"
            },
            "tl": {"name": "Sintetikong Halalan"}
        },
        "language_conf": {
            "default_language_code": "tl",
            "enabled_language_codes": ["en", "tl"],
            "language_detection_policy": "browser-detect"
        },
        "show_user_profile": false,
        "skip_election_list": false,
        "show_cast_vote_logs": "show-logs-tab",
        "otp": "disabled",
        "ballot_identity": "pseudonym"
    });
    let login_css = "html.login-pf '{' color: red; '}'";
    let (sql, bytes) = fixture();
    let workbook = read_xlsx(&bytes).unwrap();
    let mut sheets = workbook.sheets().to_vec();
    let event = sheets
        .iter()
        .position(|sheet| sheet.key == "electionevent")
        .unwrap();
    // A column the read sheet did not have, so its header too.
    sheets[event].headers.push("presentation".into());
    sheets[event].rows[0]
        .cells
        .push(("presentation".into(), presentation.clone()));
    let parameter = |number, key: &str, value: Value| {
        row(
            "Parameters",
            number,
            vec![
                ("type", json!("event")),
                ("key", json!(key)),
                ("value", value),
            ],
        )
    };
    sheets.push(rows_sheet(
        "Parameters",
        vec![
            parameter(0, "election_event.presentation", presentation.clone()),
            parameter(
                1,
                "keycloak_event_realm.localizationTexts.en.loginCustomCss",
                json!(login_css),
            ),
        ],
    ));
    // Elections and contests keep their names in every language inside a
    // `presentation` cell too, with the workbook's own `language_conf`.
    let elections = sheets
        .iter()
        .position(|sheet| sheet.key == "elections")
        .unwrap();
    sheets[elections].headers.push("presentation".into());
    sheets[elections].rows[0].cells.push((
        "presentation".into(),
        json!({
            "language_conf": {
                "default_language_code": "en",
                "enabled_language_codes": ["en", "tl"]
            },
            "initialization_report_policy": "required",
            "i18n": {
                "en": {"name": "Example Election", "alias": "e1"},
                "tl": {"name": "Halimbawang Halalan", "alias": "e1"}
            }
        }),
    ));
    sheets.push(rows_sheet(
        "Contests",
        vec![row(
            "Contests",
            0,
            vec![
                ("name", json!("Example Seat")),
                (
                    "presentation",
                    json!({"i18n": {
                        "en": {"name": "Example Seat", "description": "Vote for one"},
                        "tl": {"name": "Halimbawang Puwesto", "description": "Bumoto ng isa"}
                    }}),
                ),
            ],
        )],
    ));
    // Step 4's points of contact come from the Contacts tab.
    sheets.push(rows_sheet(
        "Contacts",
        vec![row(
            "Contacts",
            0,
            vec![
                ("name", json!("Returning Officer")),
                ("role", json!("Election officer")),
                ("email", json!("officer@example.test")),
            ],
        )],
    ));
    let xlsx = write_xlsx(&Workbook::new(sheets).unwrap()).unwrap();
    let adapted = adapt(&sql, &xlsx, &reviewed()).unwrap();

    let read = plan_from_workbook(&adapted.workbook)
        .expect("the converted workbook opens in the wizard");
    assert_eq!(
        read.plan.contacts,
        vec![architect::Contact {
            name: "Returning Officer".into(),
            role: "Election officer".into(),
            email: "officer@example.test".into(),
        }]
    );
    let plan =
        architect::read_plan_value(serde_json::to_value(&read.plan).unwrap())
            .unwrap()
            .plan;
    assert_eq!(plan.languages, vec!["en".to_string(), "tl".to_string()]);
    assert_eq!(plan.default_language.as_deref(), Some("tl"));
    assert_eq!(plan.css, ".candidate { border-color: #0f054c; }");
    assert_eq!(
        plan.logo_url.as_deref(),
        Some("data:image/svg+xml;base64,PHN2Zy8+")
    );
    assert_eq!(plan.name.get("tl"), Some("Sintetikong Halalan"));
    assert_eq!(
        plan.i18n["en"]["votingPortal:breadcrumbSteps.electionList"],
        "Ballot List"
    );
    assert_eq!(plan.show_cast_vote_logs, "show-logs-tab");
    assert_eq!(plan.skip_election_list, Some(false));
    assert_eq!(plan.show_user_profile, Some(false));
    assert_eq!(
        plan.keycloak_messages["en"]["loginCustomCss"],
        "html.login-pf { color: red; }"
    );
    let report = architect::validate_plan(&plan, &read.sources);
    assert!(report
        .problems
        .iter()
        .all(|problem| problem.id.as_deref() != Some("languages.none")));

    // Built from the plan, the package keeps all of it.
    let mut plan = plan;
    plan.trustees = ["trustee-a", "trustee-b"]
        .map(|name| architect::Trustee {
            name: name.into(),
            email: format!("{name}@example.test"),
        })
        .to_vec();
    plan.trustee_threshold = 2;
    let templates = TemplateSet::builtin().unwrap();
    let options = BuildOptions {
        tenant_id: Some("00000000-0000-4000-8000-000000000042".into()),
        ..BuildOptions::default()
    };
    let compiled = architect::compile_plan(architect::Compile {
        plan: &plan,
        templates: &templates,
        options: &options,
        profile: None,
        sources: Some(&read.sources),
    })
    .expect("the wizard builds the converted event");
    let built = &compiled.bundle.export["election_event"]["presentation"];
    assert_eq!(built["css"], presentation["css"]);
    assert_eq!(built["logo_url"], presentation["logo_url"]);
    assert_eq!(built["language_conf"], presentation["language_conf"]);
    assert_eq!(
        built["i18n"]["en"]["votingPortal:breadcrumbSteps.electionList"],
        json!("Ballot List")
    );
    assert_eq!(built["i18n"]["tl"]["name"], json!("Sintetikong Halalan"));
    assert_eq!(built["otp"], json!("disabled"));
    assert_eq!(built["show_cast_vote_logs"], json!("show-logs-tab"));
    // Every election offers the event's languages, with the event's default,
    // and every election and contest is named in both (meta#15584).
    let export = &compiled.bundle.export;
    let elections = export["elections"].as_array().unwrap();
    assert!(!elections.is_empty());
    for election in elections {
        assert_eq!(
            election["presentation"]["language_conf"],
            json!({"default_language_code": "tl", "enabled_language_codes": ["en", "tl"]}),
            "{election}"
        );
        assert_eq!(
            election["presentation"]["i18n"]["tl"]["name"],
            json!("Halimbawang Halalan")
        );
        assert_eq!(
            election["presentation"]["i18n"]["en"]["name"],
            json!("Example Election")
        );
        assert_eq!(
            election["presentation"]["i18n"]["tl"]["alias"],
            json!("e1")
        );
        assert_eq!(
            election["presentation"]["initialization_report_policy"],
            json!("required")
        );
    }
    let contests = export["contests"].as_array().unwrap();
    assert!(!contests.is_empty());
    for contest in contests {
        assert_eq!(
            contest["presentation"]["i18n"]["en"]["name"],
            json!("Example Seat"),
            "{contest}"
        );
        assert_eq!(
            contest["presentation"]["i18n"]["tl"]["name"],
            json!("Halimbawang Puwesto")
        );
        assert_eq!(
            contest["presentation"]["i18n"]["tl"]["description"],
            json!("Bumoto ng isa")
        );
    }

    // The sign-in page's CSS reaches the realm escaped, as the workbook had it.
    assert_eq!(
        compiled.bundle.realm_patch.patch["localizationTexts"]["en"]
            ["loginCustomCss"],
        json!(login_css)
    );
}

/// meta#15602: an official voter is never assigned an election; its area,
/// which holds its Post's official election and the TEST twin, decides. The
/// ERT voter keeps its explicit test elections.
#[test]
fn an_official_voter_of_a_one_post_area_has_no_election_restriction() {
    let (sql, _) = overseas_voter_fixture("", "");
    let (_, election, area) = ert_overlay(&sql, json!("twin"));
    let twin = format!("{election}:test");
    let official = |n| {
        row(
            "Voters",
            n,
            vec![
                ("username", json!("v-0000")),
                ("authorized-election-ids", json!([election.clone()])),
            ],
        )
    };
    let xlsx = voter_overlay(vec![
        official(1),
        ert_row(
            2,
            vec![
                ("area_name", json!(area)),
                ("authorized-election-ids", json!([twin.clone()])),
            ],
        ),
    ]);
    let adapted = adapt(&sql, &xlsx, &with_twins()).unwrap();
    let paired = adapted.workbook;
    let restriction = |rows: &[Row], username: &str| {
        rows.iter()
            .find(|row| row.text("username") == Some(username))
            .unwrap()
            .get("authorized-election-ids")
            .cloned()
    };
    let voters = sheet_rows(&paired, "voters");
    assert_eq!(restriction(voters, "v-0000"), None);
    assert_eq!(restriction(voters, "v-0001"), None);
    assert_eq!(adapted.summary.multi_post_restricted_voters, 0);
    // Both elections of the Post are in the voter's area.
    let area_id = voters
        .iter()
        .find(|row| row.text("username") == Some("v-0000"))
        .unwrap()
        .text("area.external_id")
        .unwrap()
        .to_string();
    let in_area: BTreeSet<String> = sheet_rows(&paired, "areacontests")
        .iter()
        .filter(|link| link.text("area.external_id") == Some(&area_id))
        .filter_map(|link| {
            let contest = link.text("contest.external_id")?;
            sheet_rows(&paired, "contests")
                .iter()
                .find(|row| row.text("external_id") == Some(contest))?
                .text("election.external_id")
                .map(str::to_string)
        })
        .collect();
    assert!(in_area.contains(&election) && in_area.contains(&twin));
    assert_eq!(
        restriction(sheet_rows(&paired, "ertvoters"), "ert-th-002"),
        Some(json!([twin]))
    );
}

#[test]
fn an_official_voter_of_a_multi_post_area_keeps_its_restriction() {
    let mut voters = vec![
        row(
            "Voters",
            1,
            vec![
                ("username", json!("a")),
                ("area.external_id", json!("north")),
                ("authorized-election-ids", json!(["e1"])),
            ],
        ),
        row(
            "Voters",
            2,
            vec![
                ("username", json!("b")),
                ("area.external_id", json!("south")),
                ("authorized-election-ids", json!(["e1"])),
            ],
        ),
    ];
    let election = |id: &str, label: &str| {
        (
            id.to_string(),
            row(
                "Elections",
                0,
                vec![
                    ("external_id", json!(id)),
                    ("permission_label", json!(label)),
                ],
            ),
        )
    };
    let elections: BTreeMap<String, Row> = [
        election("e1", "ROME"),
        election("e1:test", "ROME-TEST"),
        election("e2", "PARIS"),
    ]
    .into_iter()
    .collect();
    let contest = |id: &str, election: &str| {
        (
            id.to_string(),
            row(
                "Contests",
                0,
                vec![
                    ("external_id", json!(id)),
                    ("election.external_id", json!(election)),
                ],
            ),
        )
    };
    let contests: BTreeMap<String, Row> = [
        contest("c1", "e1"),
        contest("c1:test", "e1:test"),
        contest("c2", "e2"),
    ]
    .into_iter()
    .collect();
    let link = |area: &str, contest: &str| {
        (
            (area.to_string(), contest.to_string()),
            row("AreaContests", 0, vec![]),
        )
    };
    // North holds two Posts; south holds ROME and its TEST twin only.
    let links: BTreeMap<(String, String), Row> = [
        link("north", "c1"),
        link("north", "c2"),
        link("south", "c1"),
        link("south", "c1:test"),
    ]
    .into_iter()
    .collect();
    let mut summary = Summary::default();
    area_voter_restrictions(
        &mut voters,
        &elections,
        &contests,
        &links,
        &mut summary,
    );
    assert_eq!(
        voters[0].get("authorized-election-ids"),
        Some(&json!(["e1"]))
    );
    assert_eq!(voters[1].get("authorized-election-ids"), None);
    assert_eq!(summary.multi_post_restricted_voters, 1);
}
/// The fixture workbook with extra tabs, each a `field`/`value` preview sheet.
fn with_extra_tabs(xlsx: &[u8], tabs: &[&str]) -> Vec<u8> {
    let mut sheets = read_workbook(xlsx, &Summary::default())
        .unwrap()
        .sheets()
        .to_vec();
    for tab in tabs {
        sheets.push(rows_sheet(
            tab,
            vec![row(
                tab,
                0,
                vec![
                    ("field", json!("ballot.id")),
                    ("value", json!("synthetic-preview")),
                ],
            )],
        ));
    }
    write_xlsx(&Workbook::new(sheets).unwrap()).unwrap()
}
/// The adapted sheets with the provenance's `workbookSha256` checked against
/// the input `xlsx` and then blanked: the digest honestly records the input
/// bytes, which differ whenever a tab is added, so two conversions can only
/// be compared on everything else.
fn sheets_without_workbook_digest(
    workbook: &Workbook,
    xlsx: &[u8],
) -> Vec<Sheet> {
    let mut sheets = workbook.sheets().to_vec();
    let mut seen = 0;
    for row in sheets.iter_mut().flat_map(|sheet| sheet.rows.iter_mut()) {
        for (name, value) in row.cells.iter_mut() {
            if name != "annotations.import:provenance" {
                continue;
            }
            let mut provenance: Value =
                serde_json::from_str(value.as_str().unwrap()).unwrap();
            assert_eq!(
                provenance["workbookSha256"],
                json!(format!("{:x}", Sha256::digest(xlsx)))
            );
            provenance["workbookSha256"] = Value::Null;
            *value = json!(provenance.to_string());
            seen += 1;
        }
    }
    assert_eq!(seen, 1);
    sheets
}
#[test]
fn template_sample_data_tabs_are_ignored_not_imported() {
    let (sql, xlsx) = fixture();
    let tabs = [
        "SampleData",
        "SampleDataBallot",
        "SampleData-ballot-marked",
        "sampledata-Senate",
    ];
    let plain = with_extra_tabs(&xlsx, &[]);
    let with_tabs = with_extra_tabs(&xlsx, &tabs);
    let baseline = adapt(&sql, &plain, &reviewed()).unwrap();
    let adapted = adapt(&sql, &with_tabs, &reviewed()).unwrap();
    for sheet in adapted.workbook.sheets() {
        assert!(!sheet.key.starts_with("sampledata"), "{}", sheet.name);
    }
    let rendered = serde_json::to_string(adapted.workbook.sheets()).unwrap();
    assert!(!rendered.contains("synthetic-preview"));
    assert_eq!(
        sheets_without_workbook_digest(&adapted.workbook, &with_tabs),
        sheets_without_workbook_digest(&baseline.workbook, &plain)
    );
}
#[test]
fn unknown_or_misspelled_tabs_are_still_refused() {
    let (sql, xlsx) = fixture();
    for tab in [
        "Notes2",
        "SampleDatas",
        "SampleDataBallots",
        "SampleDataVoter",
        "SampleData-",
        "Sample-Data",
        "Samples",
    ] {
        let xlsx = with_extra_tabs(&xlsx, &[tab]);
        let refused = adapt(&sql, &xlsx, &reviewed()).unwrap_err();
        let problem = &refused.report.problems[0];
        assert_eq!(problem.code, Code::InvalidValue, "{tab}");
        assert_eq!(problem.path, format!("sheet {tab}"), "{tab}");
        assert!(
            problem.message.contains("unrecognized supplemental sheet"),
            "{tab}"
        );
    }
}
#[test]
fn template_sample_tab_names_match_the_editor_plain_and_suffixed_forms() {
    for name in [
        "SampleData",
        "sampledata",
        " SampleData ",
        "SampleDataBallot",
        "SAMPLEDATABALLOT",
        " sampledataballot ",
        "SampleData-ballot-marked",
    ] {
        assert!(is_template_sample_tab(name), "{name}");
    }
    for name in [
        "SampleData-",
        "SampleData- ",
        "SampleDatas",
        "Sample Data",
        "SampleDataBallots",
        "SampleDataVoter",
        "SampleData Ballot",
    ] {
        assert!(!is_template_sample_tab(name), "{name}");
    }
}

#[test]
fn a_flagged_row_with_blank_elections_leaves_them_to_its_area() {
    let sheet = rows_sheet(
        "Voters",
        vec![
            ert_row(0, vec![("authorized-election-ids", json!(""))]),
            ert_row(1, vec![("authorized-election-ids", Value::Null)]),
        ],
    );
    let ert =
        ert_voter_rows(Some(&sheet), &official_voters(), &ert_areas()).unwrap();
    assert_eq!(ert.len(), 2);
    for voter in &ert {
        assert!(voter.get("authorized-election-ids").is_none());
        assert_eq!(voter.get("area.external_id"), Some(&json!("area-th")));
    }
}

#[test]
fn a_flagged_row_gets_its_country_derived_like_an_official_voter() {
    let areas = ert_areas_with_posts();
    let sheet = rows_sheet(
        "Voters",
        vec![ert_row(0, vec![]), ert_row(1, fictional_identity(1))],
    );
    let ert = ert_voter_rows(Some(&sheet), &official_voters(), &areas).unwrap();
    let derived = voter_location(&areas["area-th"]).0;
    assert_eq!(derived, "Kingdom Of Thailand/Bangkok PE");
    for voter in &ert {
        assert_eq!(voter.get("country"), Some(&json!(derived)));
    }
    // An area without a configured Post derives no country.
    let plain = rows_sheet("Voters", vec![ert_row(0, vec![])]);
    let bare =
        ert_voter_rows(Some(&plain), &official_voters(), &ert_areas()).unwrap();
    assert!(bare[0].get("country").is_none());
}

#[test]
fn a_flagged_rows_country_column_is_accepted_when_it_matches() {
    let sheet = rows_sheet(
        "Voters",
        vec![ert_row(
            0,
            vec![("country", json!(" Kingdom Of Thailand/Bangkok PE "))],
        )],
    );
    let ert = ert_voter_rows(
        Some(&sheet),
        &official_voters(),
        &ert_areas_with_posts(),
    )
    .unwrap();
    assert_eq!(
        ert[0].get("country"),
        Some(&json!("Kingdom Of Thailand/Bangkok PE"))
    );
}

#[test]
fn a_flagged_rows_country_column_is_refused_when_it_differs() {
    for (stated, areas) in [
        (json!("Thailand"), ert_areas_with_posts()),
        (
            json!("Peoples Republic Of Bangladesh/Dhaka PE"),
            ert_areas_with_posts(),
        ),
        (json!(7), ert_areas_with_posts()),
        // No Post, nothing to derive: a stated country cannot be checked.
        (json!("Kingdom Of Thailand/Bangkok PE"), ert_areas()),
    ] {
        let sheet =
            rows_sheet("Voters", vec![ert_row(0, vec![("country", stated)])]);
        let refused = ert_voter_rows(Some(&sheet), &official_voters(), &areas)
            .unwrap_err();
        assert_eq!(
            refused.at.as_ref().and_then(|at| at.column.as_deref()),
            Some("country")
        );
    }
}

/// A historical source's supplemental workbook may carry the delivery
/// project plan in a `ProjectTasks` tab. Through a real `.xlsx`, the
/// conversion carries it to the build, which writes `projects_tasks.json`
/// loose at the delivery root, on the direct route and through the wizard
/// (open, save as JSON, reopen, rebuild) alike. A header-only tab is an
/// explicit empty list and still a member; no tab is no member. Neither
/// changes the event or its scheduled events.
#[test]
fn a_supplemental_workbooks_project_tasks_reach_the_delivery_root_unchanged() {
    use crate::election_config::project_tasks::{
        self, ProjectTask, ProjectTaskKind,
    };
    use crate::election_config::{
        architect, plan_from_workbook::plan_from_workbook, xlsx::read_xlsx,
    };
    let (sql, xlsx) = fixture();
    let tasks = vec![
        ProjectTask {
            id: "proof-ballots".into(),
            kind: ProjectTaskKind::Task,
            title: "Proof the ballots".into(),
            start: "2027-03-01T09:00:00+01:00".into(),
            end: Some("2027-03-05T17:00:00+01:00".into()),
        },
        ProjectTask {
            id: "sign-off".into(),
            kind: ProjectTaskKind::Milestone,
            title: "Client sign-off".into(),
            start: "2027-03-08T12:00:00Z".into(),
            end: None,
        },
    ];
    // Both through the same `.xlsx` rewrite, so only the tab differs.
    let rewritten = |tasks: Option<&[ProjectTask]>| {
        let mut sheets = read_xlsx(&xlsx).unwrap().sheets().to_vec();
        sheets.extend(tasks.map(project_tasks::sheet));
        write_xlsx(&Workbook::new(sheets).unwrap()).unwrap()
    };
    let with = |tasks: &[ProjectTask]| rewritten(Some(tasks));
    let templates = TemplateSet::builtin().unwrap();
    let sources = Sources::default();
    let run = |book: &Workbook| {
        build(book, &templates, &BuildOptions::default(), &sources).unwrap()
    };
    let member = |bundle: &crate::election_config::Bundle| {
        archive::layout(bundle)
            .auxiliary
            .into_iter()
            .find(|artifact| artifact.name == project_tasks::MEMBER)
            .map(|artifact| artifact.bytes)
    };

    let sha256_hex = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    // The export's provenance honestly records the input workbook's digest,
    // which differs once a tab is added. Check it against the input bytes,
    // then drop only that key so everything else can be compared exactly.
    let export_without_workbook_digest = |export: &Value, input: &[u8]| {
        let mut export = export.clone();
        let annotation =
            &mut export["election_event"]["annotations"]["import:provenance"];
        let mut provenance: Value =
            serde_json::from_str(annotation.as_str().unwrap()).unwrap();
        let digest = provenance
            .as_object_mut()
            .unwrap()
            .remove("workbookSha256")
            .expect("provenance records workbookSha256");
        assert_eq!(digest, json!(sha256_hex(input)));
        *annotation = Value::String(provenance.to_string());
        export
    };

    let plain = rewritten(None);
    let baseline = run(&adapt(&sql, &plain, &reviewed()).unwrap().workbook);
    assert_eq!(member(&baseline), None, "no tab, no member");
    let baseline_export =
        export_without_workbook_digest(&baseline.export, &plain);

    for stated in [tasks.clone(), Vec::new()] {
        let bytes = with(&stated);
        assert_ne!(
            sha256_hex(&bytes),
            sha256_hex(&plain),
            "the tab changes the input workbook bytes"
        );
        let adapted = adapt(&sql, &bytes, &reviewed()).unwrap();
        assert_eq!(
            project_tasks::from_workbook(&adapted.workbook).unwrap(),
            Some(stated.clone()),
            "the conversion carries the tab as written"
        );

        let direct = run(&adapted.workbook);
        let expected = project_tasks::member_bytes(&stated);
        assert_eq!(member(&direct).as_ref(), Some(&expected));
        assert_eq!(
            project_tasks::parse_member(&expected).unwrap().tasks,
            stated
        );
        // Not an election schedule: the event and its scheduled events are
        // exactly what the same source builds without the tab, apart from
        // the provenance's digest of the (different) input workbook bytes.
        assert_eq!(
            export_without_workbook_digest(&direct.export, &bytes),
            baseline_export
        );
        assert_eq!(direct.scheduled_events, baseline.scheduled_events);

        // The wizard route: opened as a plan, saved as JSON, reopened.
        let read = plan_from_workbook(&adapted.workbook).unwrap();
        assert_eq!(read.plan.project_tasks.as_ref(), Some(&stated));
        let json =
            serde_json::to_value(architect::as_written(&read.plan)).unwrap();
        // Project-only plans stay readable by v7; only targeted schedules need v8.
        assert_eq!(json["version"], json!(7));
        assert_eq!(
            json["project_tasks"],
            serde_json::to_value(&stated).unwrap()
        );
        let saved = architect::read_plan_value(json).unwrap();
        assert_eq!(saved.plan.project_tasks.as_ref(), Some(&stated));
        let workbook = architect::to_workbook(&saved.plan, &sources).unwrap();
        assert_eq!(member(&run(&workbook)).as_ref(), Some(&expected));
    }
}

/// A bad `ProjectTasks` row is refused by the conversion's build with its
/// cell, never dropped into an absent or shorter list.
#[test]
fn a_bad_project_task_row_refuses_the_historical_build_at_its_cell() {
    use crate::election_config::project_tasks::{
        self, ProjectTask, ProjectTaskKind,
    };
    use crate::election_config::xlsx::read_xlsx;
    let (sql, xlsx) = fixture();
    let mut sheets = read_xlsx(&xlsx).unwrap().sheets().to_vec();
    sheets.push(project_tasks::sheet(&[ProjectTask {
        id: "Kickoff".into(),
        kind: ProjectTaskKind::Task,
        title: "Kick-off".into(),
        start: "2027-03-01T09:00:00".into(),
        end: Some("2027-03-01T09:00:00Z".into()),
    }]));
    let bytes = write_xlsx(&Workbook::new(sheets).unwrap()).unwrap();
    let adapted = adapt(&sql, &bytes, &reviewed()).unwrap();
    let refused = build(
        &adapted.workbook,
        &TemplateSet::builtin().unwrap(),
        &BuildOptions::default(),
        &Sources::default(),
    )
    .unwrap_err();
    let columns: Vec<_> = refused
        .problems
        .iter()
        .filter(|p| {
            p.id.as_deref()
                .is_some_and(|id| id.starts_with("project-tasks."))
        })
        .filter_map(|p| p.at.as_ref().and_then(|at| at.column.clone()))
        .collect();
    assert!(columns.contains(&"id".to_string()), "{columns:?}");
    assert!(columns.contains(&"start".to_string()), "{columns:?}");
}
