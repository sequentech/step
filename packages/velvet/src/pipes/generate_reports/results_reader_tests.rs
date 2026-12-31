// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The chunked results reader lists the same reports, in the same order, as
//! reading every report at once.

use super::synthetic_tally_tests::{
    maps_preserve_order, synthetic_event, synthetic_tally, Shape, SyntheticTally,
};
use super::*;
use crate::pipes::do_tally::ExtendedMetricsContest;
use crate::pipes::generate_reports::ElectionResults;
use sequent_core::ballot::ElectionPresentation;
use sequent_core::types::hasura::core::TallySessionConfiguration;
use serde_json::json;
use std::io::Write;
use std::panic::AssertUnwindSafe;
use std::sync::mpsc;
use std::time::Duration;

/// The reports without the chunks: every report of an election read, then
/// computed and sorted at once.
fn reference_read_reports(pipe: &GenerateReports) -> Result<Vec<ElectionReportDataComputed>> {
    let mut election_reports: Vec<ElectionReportDataComputed> = vec![];

    let config = pipe.get_config()?;
    let multi_contest_encrypt = config
        .tally_session_configuration
        .clone()
        .map(|c| {
            c.contest_encryption_policy
                .map(|c| c == ContestEncryptionPolicy::MULTIPLE_CONTESTS)
                .unwrap_or(false)
        })
        .unwrap_or(false);

    for election_input in &pipe.pipe_inputs.election_list {
        let mut reports = vec![];
        let areas_map: HashMap<String, TreeNodeArea> = election_input
            .areas
            .iter()
            .map(|area| (area.id.clone(), area.clone()))
            .collect();
        for contest_input in &election_input.contest_list {
            let contest_result = pipe.read_contest_result(
                &election_input.id,
                Some(&contest_input.id),
                None,
                false,
                None,
            )?;
            let winners = pipe.read_winners(
                &election_input.id,
                Some(&contest_input.id),
                None,
                false,
                None,
            )?;
            reports.push(ReportData {
                election_name: election_input.name.clone(),
                election_alias: election_input.alias.clone(),
                election_id: election_input.id.to_string(),
                election_event_id: contest_input.contest.election_event_id.clone(),
                tenant_id: contest_input.contest.tenant_id.clone(),
                election_description: election_input.description.clone(),
                election_dates: election_input.dates.clone(),
                election_annotations: election_input.annotations.clone(),
                election_event_annotations: election_input.election_event_annotations.clone(),
                contest: Some(contest_input.contest.clone()),
                contest_result: Some(contest_result),
                area: None,
                winners,
                channel_type: None,
                election_results: None,
            });

            for area in &contest_input.area_list {
                let contest_result = pipe.read_contest_result(
                    &election_input.id,
                    Some(&contest_input.id),
                    Some(&area.id),
                    false,
                    None,
                )?;
                let winners = pipe.read_winners(
                    &election_input.id,
                    Some(&contest_input.id),
                    Some(&area.id),
                    false,
                    None,
                )?;
                reports.push(ReportData {
                    election_name: election_input.name.clone(),
                    election_alias: election_input.alias.clone(),
                    election_id: election_input.id.to_string(),
                    election_event_id: contest_input.contest.election_event_id.clone(),
                    tenant_id: contest_input.contest.tenant_id.clone(),
                    election_description: election_input.description.clone(),
                    election_dates: election_input.dates.clone(),
                    election_annotations: election_input.annotations.clone(),
                    election_event_annotations: election_input.election_event_annotations.clone(),
                    contest: Some(contest_input.contest.clone()),
                    contest_result: Some(contest_result),
                    area: Some(BasicArea {
                        id: area.id.to_string(),
                        name: area.area.name.clone(),
                    }),
                    winners,
                    channel_type: None,
                    election_results: None,
                });
            }
        }

        let is_blank_ballots_enabled = multi_contest_encrypt
            && election_input
                .presentation
                .clone()
                .and_then(|p| p.blank_ballots_policy)
                == Some(BlankBallotsPolicy::ENABLED);

        let blank_ballots = if is_blank_ballots_enabled {
            reports
                .iter()
                .find(|r| r.area.is_none() && !is_acclaimed_report(r))
                .or_else(|| reports.iter().find(|r| r.area.is_none()))
                .and_then(|r| r.contest_result.as_ref())
                .and_then(|cr| cr.extended_metrics.as_ref())
                .map(|m| m.total_blank_ballots)
        } else {
            None
        };

        let computed_reports = pipe.compute_reports(reports, &areas_map, false)?;

        election_reports.push(ElectionReportDataComputed {
            election_id: election_input.id.clone().to_string(),
            area: None,
            census: election_input.census,
            total_votes: election_input.total_votes,
            blank_ballots,
            reports: computed_reports,
        });
    }
    Ok(election_reports)
}

fn shape() -> Shape {
    Shape {
        contests: 7,
        areas: 9,
        areas_per_contest: 4,
        extras: true,
    }
}

/// A second election, whose reports are read after those of the first.
fn second_shape() -> Shape {
    Shape {
        contests: 2,
        areas: 9,
        areas_per_contest: 3,
        extras: false,
    }
}

/// Area names out of id order, with ties and different case, so the reports
/// are sorted by name and the sort's stability shows.
const AREA_NAMES: [&str; 9] = [
    "delta", "Alpha", "alpha", "charlie", "Bravo", "alpha", "echo", "bravo", "Zulu",
];

/// Contest names out of list order, for the alphabetical contest order.
const CONTEST_NAMES: [&str; 7] = [
    "Gamma", "alpha", "Beta", "delta", "Alpha", "epsilon", "beta",
];

/// A synthetic tally of two elections. The reports of the first are sorted by
/// contest and area name, with its first contest acclaimed and blank ballots
/// enabled, so the blank ballots count comes from the second contest's
/// result.
fn shuffled_tally(contests_order: ContestsOrder) -> SyntheticTally {
    let tally_session_configuration = TallySessionConfiguration {
        contest_encryption_policy: Some(ContestEncryptionPolicy::MULTIPLE_CONTESTS),
        ..Default::default()
    };
    let mut tally = synthetic_event(
        &[shape(), second_shape()],
        json!({ "tally_session_configuration": tally_session_configuration }),
    );
    let root = tally.pipe.pipe_inputs.cli.output_dir.clone();
    let election = &mut tally.pipe.pipe_inputs.election_list[0];
    election.presentation = Some(ElectionPresentation {
        contests_order: Some(contests_order),
        blank_ballots_policy: Some(BlankBallotsPolicy::ENABLED),
        ..Default::default()
    });
    for (index, contest) in election.contest_list.iter_mut().enumerate() {
        contest.contest.name = Some(CONTEST_NAMES[index].to_string());
        contest.contest.is_acclaimed = Some(index == 0);
        for area in &mut contest.area_list {
            let area_index = (area.id.as_u128() & u64::MAX as u128) as usize;
            area.area.name = AREA_NAMES[area_index].to_string();
        }

        // Each contest's own result counts a different number of blank
        // ballots.
        let path = PipeInputs::build_path(
            &root.join(PipeNameOutputDir::DoTally.as_ref()),
            &election.id,
            Some(&contest.id),
            None,
        )
        .join(OUTPUT_CONTEST_RESULT_FILE);
        let mut result: ContestResult = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        result.extended_metrics = Some(ExtendedMetricsContest {
            total_blank_ballots: 100 + index as u64,
            ..Default::default()
        });
        fs::write(&path, serde_json::to_vec(&result).unwrap()).unwrap();
    }
    tally
}

fn chunked_reports(
    pipe: &GenerateReports,
    chunk_reports: usize,
) -> Vec<ElectionReportDataComputed> {
    pipe.election_results()
        .unwrap()
        .into_iter()
        .map(|election| {
            election
                .with_chunk_reports(chunk_reports)
                .read_all()
                .unwrap()
        })
        .collect()
}

#[test]
fn chunked_reports_are_the_reports_read_at_once() {
    for contests_order in [
        ContestsOrder::Alphabetical,
        ContestsOrder::Custom,
        ContestsOrder::Random,
    ] {
        let tally = shuffled_tally(contests_order.clone());
        let expected = serde_json::to_value(reference_read_reports(&tally.pipe).unwrap()).unwrap();
        assert_eq!(expected[0]["blank_ballots"], json!(101));
        assert_eq!(expected[1]["blank_ballots"], json!(null));
        let reports = expected[0]["reports"].as_array().unwrap();
        assert_eq!(
            reports.len(),
            (shape().contests * (1 + shape().areas_per_contest)) as usize
        );

        for chunk_reports in [1, 2, 3, 5, 512] {
            let chunked =
                serde_json::to_value(chunked_reports(&tally.pipe, chunk_reports)).unwrap();
            assert_eq!(
                chunked, expected,
                "{contests_order:?} in chunks of {chunk_reports}"
            );
        }
        assert_eq!(
            serde_json::to_value(tally.pipe.read_reports().unwrap()).unwrap(),
            expected
        );
        for (election, expected) in tally.pipe.election_results().unwrap().iter().zip(
            expected
                .as_array()
                .unwrap()
                .iter()
                .map(|election| &election["reports"][0]),
        ) {
            let first = election.first_report().unwrap();
            assert_eq!(&serde_json::to_value(first).unwrap(), expected);
        }
    }
}

#[test]
fn chunks_hold_at_most_the_chunk_size() {
    let tally = shuffled_tally(ContestsOrder::Alphabetical);
    let elections = tally.pipe.election_results().unwrap();
    let election: ElectionResults<'_> = elections.into_iter().next().unwrap().with_chunk_reports(4);
    let sizes: Vec<usize> = election
        .chunks()
        .map(|chunk| chunk.unwrap().len())
        .collect();
    assert_eq!(sizes.iter().sum::<usize>(), election.report_count());
    assert!(sizes.iter().all(|size| (1..=4).contains(size)), "{sizes:?}");
    assert_eq!(sizes.len(), election.report_count().div_ceil(4));
}

#[test]
fn without_blank_ballots_policy_no_result_is_read_up_front() {
    let tally = synthetic_tally(shape(), json!({}));
    // No result file exists: listing the elections must not read any.
    fs::remove_dir_all(
        tally
            .pipe
            .pipe_inputs
            .cli
            .output_dir
            .join(PipeNameOutputDir::DoTally.as_ref()),
    )
    .unwrap();
    let elections = tally.pipe.election_results().unwrap();
    assert_eq!(elections.len(), 1);
    assert_eq!(elections[0].summary().blank_ballots, None);
    assert!(elections[0].chunks().next().unwrap().is_err());
}

/// Every table of a SQLite database: its schema, then its rows in rowid
/// order without the columns that differ on every run (random ids and
/// creation times).
fn database_contents(connection: &rusqlite::Connection) -> Vec<String> {
    let mut contents = vec![];
    let tables: Vec<(String, String)> = connection
        .prepare("SELECT name, sql FROM sqlite_master WHERE type = 'table' ORDER BY rowid")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(|row| row.unwrap())
        .collect();
    for (table, sql) in tables {
        contents.push(sql);
        let mut statement = connection
            .prepare(&format!("SELECT * FROM {table} ORDER BY rowid"))
            .unwrap();
        let columns: Vec<String> = statement
            .column_names()
            .iter()
            .map(|name| name.to_string())
            .collect();
        let rows = statement
            .query_map([], |row| {
                Ok(columns
                    .iter()
                    .enumerate()
                    .filter(|(_, name)| {
                        !["id", "created_at", "last_updated_at"].contains(&name.as_str())
                    })
                    .map(|(index, name)| {
                        let value: rusqlite::types::Value = row.get(index).unwrap();
                        format!("{name}={value:?}")
                    })
                    .collect::<Vec<_>>()
                    .join(" "))
            })
            .unwrap()
            .map(|row| format!("{table}: {}", row.unwrap()))
            .collect::<Vec<_>>();
        contents.extend(rows);
    }
    contents
}

#[tokio::test(flavor = "multi_thread")]
async fn chunked_results_tables_are_the_tables_written_at_once() {
    use crate::pipes::generate_db::{save_results, save_results_in_chunks};

    let tally = shuffled_tally(ContestsOrder::Alphabetical);
    let (tenant_id, election_event_id, results_event_id) = ("tenant", "event", "results-event");

    let mut expected = rusqlite::Connection::open_in_memory().unwrap();
    let transaction = expected.transaction().unwrap();
    save_results(
        &transaction,
        &reference_read_reports(&tally.pipe).unwrap(),
        tenant_id,
        election_event_id,
        results_event_id,
    )
    .await
    .unwrap();
    transaction.commit().unwrap();
    let expected = database_contents(&expected);
    assert!(
        expected
            .iter()
            .filter(|row| row.starts_with("results_area_contest_candidate:"))
            .count()
            > 0
    );

    for chunk_reports in [1, 3, 512] {
        let elections: Vec<ElectionResults<'_>> = tally
            .pipe
            .election_results()
            .unwrap()
            .into_iter()
            .map(|election| election.with_chunk_reports(chunk_reports))
            .collect();
        let mut chunked = rusqlite::Connection::open_in_memory().unwrap();
        let transaction = chunked.transaction().unwrap();
        save_results_in_chunks(
            &transaction,
            &elections,
            tenant_id,
            election_event_id,
            results_event_id,
        )
        .await
        .unwrap();
        transaction.commit().unwrap();
        assert_eq!(
            database_contents(&chunked),
            expected,
            "in chunks of {chunk_reports}"
        );
    }
}

/// The results tables hold what they held before the results were read in
/// chunks: the digest of the tables written then, for each order of map keys.
#[tokio::test(flavor = "multi_thread")]
async fn results_tables_are_identical_to_the_reference() {
    use crate::pipes::generate_db::save_results_in_chunks;

    for (contests_order, sorted_keys, preserved_keys) in [
        (
            ContestsOrder::Alphabetical,
            "rIogbYKVfTtYoUNKFMWyyCzjyHpQIhIpcK3RnaH3kuBm5Jq++MKGuVmtunsmh4HWgBsBxIPCYKRYULhnRDFhoA",
            "GzTLJ1+uhJvr0FJAi/g2GaSprbO/GTfzGbKqha6Af8+jsrWLRydQi3KzyhNKNJA7ut8Bwvl7y0EdsWeEJC1wKQ",
        ),
        (
            ContestsOrder::Custom,
            "aK7bO2rprbffzDd72l8+DarDu3XUHyrL6y6pu2gMcegRQSGm/8oow/u1aFMdOXqdKK1dnyqhw47XfNbEScHrSQ",
            "oL8Cuuur2uYdAxQEvWnRzXz1zMdivycdMRLpzsJdXjrTmDj1DyQ4toZVehTN+K5k6jRiTVtS4BNwJFdMCpIvOg",
        ),
    ] {
        let tally = shuffled_tally(contests_order.clone());
        let elections = tally.pipe.election_results().unwrap();
        let mut database = rusqlite::Connection::open_in_memory().unwrap();
        let transaction = database.transaction().unwrap();
        save_results_in_chunks(&transaction, &elections, "tenant", "event", "results-event")
            .await
            .unwrap();
        transaction.commit().unwrap();

        let contents = database_contents(&database);
        let digest = hash_b64(contents.join("\n").as_bytes()).unwrap();
        let expected = if maps_preserve_order() {
            preserved_keys
        } else {
            sorted_keys
        };
        assert_eq!(
            (contents.len(), digest.as_str()),
            (265, expected),
            "{contests_order:?}: {contents:#?}"
        );
    }
}

/// Chunks written before a report that can't be read are not kept.
#[test]
fn a_report_that_cannot_be_read_leaves_no_partial_results() {
    use crate::pipes::generate_db::{
        populate_results_tables, PipeConfigGenerateDatabase, DATABASE_FILENAME,
    };

    let tally = synthetic_tally(shape(), json!({}));
    let elections: Vec<ElectionResults<'_>> = tally
        .pipe
        .election_results()
        .unwrap()
        .into_iter()
        .map(|election| election.with_chunk_reports(3))
        .collect();
    let last_contest = elections[0].contests().last().unwrap();
    fs::remove_dir_all(PipeInputs::build_path(
        &tally
            .pipe
            .pipe_inputs
            .cli
            .output_dir
            .join(PipeNameOutputDir::DoTally.as_ref()),
        &elections[0].election().id,
        Some(&last_contest.id),
        None,
    ))
    .unwrap();
    let readable = elections[0]
        .chunks()
        .take_while(|chunk| chunk.is_ok())
        .count();
    assert!(readable > 1, "{readable} chunks can be read");

    let output = tempfile::tempdir().unwrap();
    let config = PipeConfigGenerateDatabase {
        tenant_id: "tenant".to_string(),
        election_event_id: "event".to_string(),
        database_filename: DATABASE_FILENAME.to_string(),
        ..Default::default()
    };
    assert!(populate_results_tables(
        &output.path().join("input"),
        output.path(),
        &elections,
        &config
    )
    .is_err());

    let database = rusqlite::Connection::open(output.path().join(DATABASE_FILENAME)).unwrap();
    assert_eq!(database_contents(&database), Vec::<String>::new());
}

/// How long the test below waits for what the pool's threads do.
const POOL_TIMEOUT: Duration = Duration::from_secs(20);

/// A file whose contents are held back: a thread that reads it waits for them.
struct HeldFile {
    path: PathBuf,
    contents: Vec<u8>,
}

impl HeldFile {
    fn new(path: PathBuf) -> Self {
        let contents = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let mkfifo = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(mkfifo.unwrap().success());
        HeldFile { path, contents }
    }

    /// Waits until a thread reads the file. The contents go to it when the
    /// returned function is called.
    fn wait_for_reader(self) -> impl FnOnce() {
        let (reader, readers) = mpsc::channel();
        std::thread::spawn(move || {
            // Opening the pipe waits for its reader.
            let pipe = fs::OpenOptions::new().write(true).open(&self.path);
            let _ = reader.send((pipe.unwrap(), self.contents));
        });
        let (mut pipe, contents) = readers.recv_timeout(POOL_TIMEOUT).expect("a reader");
        move || pipe.write_all(&contents).unwrap()
    }
}

/// While a tally's thread waits for its reports to be read, the pool gives it
/// other jobs. One can be the same step of another tally, which starts and
/// stops a runtime of its own.
#[test]
fn a_thread_waiting_for_its_reports_can_write_the_results_of_another_tally() {
    use crate::pipes::generate_db::{
        populate_results_tables, PipeConfigGenerateDatabase, DATABASE_FILENAME,
    };

    // The election has two reports, one for each thread.
    let new_tally = || {
        let shape = Shape {
            contests: 1,
            areas: 1,
            areas_per_contest: 1,
            extras: false,
        };
        synthetic_tally(shape, json!({}))
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    let start = |tally: SyntheticTally| {
        let (sender, written) = mpsc::channel();
        pool.spawn(move || {
            // The whole of it, with the folder its files are in.
            let tally = tally;
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                let output = tempfile::tempdir().unwrap();
                let config = PipeConfigGenerateDatabase {
                    tenant_id: "tenant".to_string(),
                    election_event_id: "event".to_string(),
                    database_filename: DATABASE_FILENAME.to_string(),
                    ..Default::default()
                };
                let elections = tally.pipe.election_results().unwrap();
                populate_results_tables(
                    &output.path().join("input"),
                    output.path(),
                    &elections,
                    &config,
                )
                .unwrap();
            }));
            let _ = sender.send(result.is_ok());
        });
        written
    };

    let first = new_tally();
    let election = &first.pipe.pipe_inputs.election_list[0];
    let contest = &election.contest_list[0];
    let result_file = |area: Option<&Uuid>| {
        let output = &first.pipe.pipe_inputs.cli.output_dir;
        PipeInputs::build_path(
            &output.join(PipeNameOutputDir::DoTally.as_ref()),
            &election.id,
            Some(&contest.id),
            area,
        )
        .join(OUTPUT_CONTEST_RESULT_FILE)
    };
    let contest_result = HeldFile::new(result_file(None));
    let area_result = HeldFile::new(result_file(Some(&contest.area_list[0].id)));

    let first_written = start(first);
    let send_contest_result = contest_result.wait_for_reader();
    let send_area_result = area_result.wait_for_reader();
    let second_written = start(new_tally());
    // The first tally's thread now has only the other thread to wait for.
    send_contest_result();
    assert_eq!(second_written.recv_timeout(POOL_TIMEOUT), Ok(true));
    send_area_result();
    assert_eq!(first_written.recv_timeout(POOL_TIMEOUT), Ok(true));
}

/// Counts the allocations of the threads that opt in, so that a test can
/// measure its own peak memory, or how much it allocates, while other tests
/// run.
pub(super) mod allocations {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
    use std::sync::Mutex;

    struct CountingAllocator;

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    thread_local! {
        static COUNTED: Cell<bool> = const { Cell::new(false) };
    }
    static CURRENT: AtomicIsize = AtomicIsize::new(0);
    static PEAK: AtomicIsize = AtomicIsize::new(0);
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    static MEASURING: Mutex<()> = Mutex::new(());

    fn counted() -> bool {
        COUNTED.try_with(Cell::get).unwrap_or(false)
    }

    fn add(bytes: isize) {
        if counted() {
            let current = CURRENT.fetch_add(bytes, Ordering::SeqCst) + bytes;
            PEAK.fetch_max(current, Ordering::SeqCst);
        }
    }

    fn add_allocation(bytes: usize) {
        if counted() {
            COUNT.fetch_add(1, Ordering::SeqCst);
        }
        add(bytes as isize);
    }

    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let pointer = unsafe { System.alloc(layout) };
            if !pointer.is_null() {
                add_allocation(layout.size());
            }
            pointer
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let pointer = unsafe { System.alloc_zeroed(layout) };
            if !pointer.is_null() {
                add_allocation(layout.size());
            }
            pointer
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            unsafe { System.dealloc(pointer, layout) };
            add(-(layout.size() as isize));
        }

        unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let new_pointer = unsafe { System.realloc(pointer, layout, new_size) };
            if !new_pointer.is_null() {
                add(new_size as isize - layout.size() as isize);
            }
            new_pointer
        }
    }

    /// Runs `run` in a rayon pool whose threads count what they allocate,
    /// and returns the most bytes they held at once and how many allocations
    /// they made.
    fn measure(threads: usize, run: impl FnOnce() + Send) -> (usize, usize) {
        let _measuring = MEASURING.lock().unwrap_or_else(|error| error.into_inner());
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .start_handler(|_| COUNTED.with(|counted| counted.set(true)))
            .build()
            .unwrap();
        CURRENT.store(0, Ordering::SeqCst);
        PEAK.store(0, Ordering::SeqCst);
        COUNT.store(0, Ordering::SeqCst);
        pool.install(run);
        let peak = PEAK.load(Ordering::SeqCst);
        let count = COUNT.load(Ordering::SeqCst);
        drop(pool);
        (peak.max(0) as usize, count)
    }

    /// The most bytes `run` holds at once.
    pub fn peak_bytes(threads: usize, run: impl FnOnce() + Send) -> usize {
        measure(threads, run).0
    }

    /// How many allocations `run` makes.
    pub fn count(threads: usize, run: impl FnOnce() + Send) -> usize {
        measure(threads, run).1
    }
}

/// An area's report covers that area alone, so it takes the same work
/// however many other areas its contest has, both for the results tables and
/// for the report files. An election has such a report for each of its
/// area-contests.
#[test]
fn an_area_report_takes_the_same_work_in_a_contest_with_many_areas() {
    const THREADS: usize = 2;
    let allocations_per_report = |areas: u128| {
        let shape = Shape {
            contests: 1,
            areas,
            areas_per_contest: areas,
            extras: false,
        };
        let tally = synthetic_tally(shape, json!({}));
        let pipe = &tally.pipe;
        let elections = pipe.election_results().unwrap();
        let read = allocations::count(THREADS, || {
            for chunk in elections[0].chunks() {
                chunk.unwrap();
            }
        });

        let renderer = pipe.report_renderer().unwrap();
        let election = &pipe.pipe_inputs.election_list[0];
        let contest = &election.contest_list[0];
        let nodes = area_nodes(&election.areas);
        let reports: Vec<ReportData> = contest
            .area_list
            .iter()
            .map(|area| pipe.read_report(election, contest, Some(area)).unwrap())
            .collect();
        let computed = allocations::count(THREADS, || {
            for report in &reports {
                pipe.compute_election_reports(
                    std::slice::from_ref(report),
                    &nodes,
                    false,
                    &renderer.elections,
                )
                .unwrap();
            }
        });
        (read / elections[0].report_count(), computed / reports.len())
    };

    let (read_with_few, computed_with_few) = allocations_per_report(20);
    let (read_with_many, computed_with_many) = allocations_per_report(2000);
    println!(
        "allocations per area report in a contest of 20 and of 2000 areas: \
         {read_with_few} and {read_with_many} to read it, \
         {computed_with_few} and {computed_with_many} to compute it"
    );
    // Listing the contest's areas would add 2000 allocations to each report.
    assert!(read_with_many < read_with_few + 100);
    assert!(computed_with_many < computed_with_few + 100);
}

/// Reading the results a chunk at a time holds about one chunk of reports,
/// however many there are; reading them at once holds them all.
#[test]
fn chunked_reports_peak_memory_does_not_grow_with_the_reports() {
    const THREADS: usize = 2;
    const CHUNK_REPORTS: usize = 16;
    let measure = |contests: u128| {
        let tally = synthetic_tally(
            Shape {
                contests,
                areas: 40,
                areas_per_contest: 40,
                extras: false,
            },
            serde_json::json!({}),
        );
        let pipe = &tally.pipe;
        let at_once = allocations::peak_bytes(THREADS, || {
            let reports = pipe.read_reports().unwrap();
            assert_eq!(
                reports
                    .iter()
                    .map(|election| election.reports.len())
                    .sum::<usize>(),
                contests as usize * 41
            );
        });
        let in_chunks = allocations::peak_bytes(THREADS, || {
            let mut count = 0;
            for election in pipe.election_results().unwrap() {
                let election = election.with_chunk_reports(CHUNK_REPORTS);
                for chunk in election.chunks() {
                    count += chunk.unwrap().len();
                }
            }
            assert_eq!(count, contests as usize * 41);
        });
        (at_once, in_chunks)
    };

    let (small_at_once, small_in_chunks) = measure(4);
    let (large_at_once, large_in_chunks) = measure(16);
    println!(
        "peak bytes, 164 reports: {small_at_once} at once, {small_in_chunks} in chunks; \
         656 reports: {large_at_once} at once, {large_in_chunks} in chunks"
    );
    assert!(
        large_at_once > 2 * small_at_once,
        "reading at once holds every report: {small_at_once} -> {large_at_once}"
    );
    assert!(
        large_in_chunks < small_in_chunks * 3 / 2,
        "reading in chunks holds one chunk: {small_in_chunks} -> {large_in_chunks}"
    );
    assert!(large_in_chunks * 4 < large_at_once);
}
