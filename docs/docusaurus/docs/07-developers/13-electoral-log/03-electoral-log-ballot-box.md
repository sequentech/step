---
id: electoral-log-ballot-box
title: Electoral Log Ballot Box
sidebar_label: Ballot box
---

<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Electoral log ballot box

This page describes the ballot box, which stores every election event's cast votes in the electoral log, and records what has been measured. Each cast vote is a record on one of its event's Trellis ballot boards, the append-only Merkle logs of the [design](01-electoral-log-design.md), and no other table holds it ([meta#15967](https://github.com/sequentech/meta/issues/15967)). Hasura's `cast_vote` table is gone, and so are the ballot box's earlier ballot table and sequencer queue. Neither has a migration: this ballot box is for new environments. Section 7 is a plan; the rest is implemented.

## 1. Goals

- **One store for cast votes.** A cast vote is a record on a Trellis board of its event's electoral log, and nothing else holds it: no ballot table, no queue. Hasura has no `cast_vote` table, and the tally reads its ballots from the boards.
- **Throughput.** One election event must accept about 20,000 votes per second during peaks of a few minutes, such as voting opening or closing. Ballots are at most about 5 KB.
- **Isolation.** Each election event has its own electoral-log database.
- **Compatibility with VoteSecure.** When VoteSecure lands, its ballots, receipts and tally inputs must fit without another change of store.
- **The log keeps its other records.** Keycloak events, administrative events, checkpoints and audits stay as they are.

## 2. Decisions

| Question                            | Decision                                                                                                                                                                                                                         |
| ----------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Where the throughput target applies | Per election event, for peaks of minutes. A tenant's other events and other tenants are additional load.                                                                                                                         |
| Ballot size                         | Up to about 5 KB                                                                                                                                                                                                                 |
| When the voter gets the answer      | After the vote's signed cast-vote record and the voter's count are committed, together, to a ballot board of the event's electoral-log database. The vote is in the Merkle log when the voter gets the receipt.                 |
| Where a ballot is stored            | Only in its cast-vote record, whose ballot columns the record's leaf hash covers. A status change is a record of its own; nothing is updated or deleted.                                                                         |
| Datafix events                      | Datafix outcomes are records in the log. A vote starts as pending; the Datafix confirmation or rejection, and inbound "voted through another channel" marks and their reversal, are appended as their own records.               |
| Reads                               | From the primary of the event's database. Read replicas are not planned.                                                                                                                                                         |

## 3. Architecture

```mermaid
flowchart LR
    V[Voter] -->|cast| H[Harvest]
    H -->|signed cast-vote record + voter count, 1 transaction per batch| T[(Event's ballot boards)]
    H -->|receipt| V
    R[Readers: Harvest actions] --> T
    W[Windmill: tally, reports] --> T
```

- **The event's database:** each election event has an electoral-log database of its own ([design](01-electoral-log-design.md), section 5.1). It holds the event's Merkle logs, its ballot boards among them, and the voter counts, so an event's data is dropped, archived or moved with its database.
- **Ballot boards:** each event has 4 (`BALLOT_BOARDS`), named `ballots<event>b<n>` and listed in `ballot_box_board`. A voter's records always go to the same board, chosen from the first 8 bytes of the SHA-256 of the voter's ID. Several boards let votes of one event be appended in parallel, since a board takes one append at a time.
- **Accept path:** Harvest validates the ballot and checks the voting period and channel, builds and signs the vote's cast-vote record with the event's board key, and hands it to the appender of the voter's board in its process (section 4). The appender counts it for the voter and appends it to the board in one transaction, with the other votes waiting for that board. When it commits, Harvest answers with the receipt.
- **Readers and the tally:** every reader of cast votes, the tally included, reads the `cast_vote_records` view over the ballot boards (section 6). The voting portal reads the voter's own votes through a Hasura action served by Harvest.

### 3.1 Each event's ballot box

Windmill creates an event's ballot box, its ballot boards and its partitions of `ballot_box_voter` and `ballot_box_received`, when it creates the event's database and board, for every event it creates or imports.

- **Creating the partitions** takes a `SHARE UPDATE EXCLUSIVE` lock on the partitioned tables of the event's own database. Each partition is created as a table of its own and then attached; `CREATE TABLE … PARTITION OF` would need an `ACCESS EXCLUSIVE` lock.
- **Deleting an election event drops its database,** with its boards and voter counts. `PostgresStore::drop_ballot_box`, which deletes the ballot boards and detaches each partition with `DETACH PARTITION … CONCURRENTLY`, remains for moving events between databases.

### 3.2 Datafix events

The ballots of a Datafix event wait for Datafix to confirm that the voter may vote online:

- **Pending when accepted.** Under the voter's Datafix lock, the event's ballots are accepted with a cast-vote record whose status is `pending`. A pending ballot counts toward the voter's votes and the area rule, as a valid one does.
- **Review.** Harvest queues `process_cast_vote` for each one. Every beat, `review_cast_votes` also lists the ballots still pending after 90 seconds in the database of every event marked as having ballot activity, through the partial index `electoral_log_ballot_pending`, and queues them again. `process_cast_vote` sends Datafix's `SetVoted` and appends a `BallotStatusChanged` record that makes the ballot `valid`, or `rejected` when the voter is disabled or recorded as having voted through another channel. Each change takes the board's row lock, reads the ballot's latest status and appends only if it is the expected one, so concurrent runs change a ballot once.
- **A rejected ballot gives the vote back.** It no longer counts toward the voter's votes; once none of the voter's ballots in an election counts, the voter may vote again, from any area. Disabling a Datafix voter rejects the voter's pending and valid ballots.
- **The tally** refuses an area with pending ballots (section 6.1).

## 4. The accept path

Tables, in every election event's database (`packages/electoral-log/schema.sql`):

| Table                                       | One row per                                                                                                                                                                      | Key                         |
| ------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------- |
| `electoral_log_messages` on a ballot board  | Cast-vote record: the signed statement, and in its ballot columns the content, format, voter signature, voting channel and status; or a later `BallotStatusChanged` record | Board and record ID         |
| `ballot_box_board`                          | Ballot board of an event                                                                                                                                                         | Event and board index       |
| `ballot_box_voter`                          | Voter and election: area, number of votes, last ballot ID                                                                                                                        | Event, election, voter      |
| `ballot_box_received`                       | Received ballot of a pseudonymous event, before its cast                                                                                                                         | Event and ballot hash       |

In pseudonym mode, the private event-database schema keeps the voter mapping and timestamp-free participation separately; `sequent_backend.check_private_ballot` refuses a vote that carries network data or whose pseudonym is not allocated before the vote is queued. Optional forensic attribution also stays there, outside the records. See [Ballot privacy](../../02-election_managers/02-reference/21-ballot-privacy.md).

`PostgresStore::accept_ballot(&ballot, &signer)`:

1. **In the caller's task:** builds and signs the vote's cast-vote record. Its delivery ID is `ballot-box:<event>:<uuid>`, the UUID being the ballot's ID in the ballot box; its `ballot_id` is the ballot's Ballot ID. Signing on the callers' tasks spreads it over their cores.
2. **To the board's appender:** each process has one appender task per board, fed by a channel of up to 20,000 votes. It takes up to 2,000 waiting votes, or what arrives within 5 ms of the first. A voter's second vote, or a Ballot ID already in the batch, waits for the next batch.
3. **One transaction per batch,** in this order:
   - shared advisory locks on the sealed-box keys of the batch's elections and areas, so that a seal waits for the votes being appended and refuses the ones after it;
   - an advisory lock per Ballot ID, and a check that no cast-vote record of the event has it;
   - for pseudonymous events, marks the received ballots as cast;
   - one `INSERT … ON CONFLICT DO UPDATE` over `UNNEST` of the batch counts each vote for its voter, sorted by election and voter so that concurrent batches lock rows in one order. A vote over the election's limit, or from a voter who already voted in another area, changes nothing; the voter's row then says which rule refused it. The rules: `num_allowed_revotes` counts the voter's pending and valid ballots, unset means 1 and 0 means unlimited; while one of them counts, votes in another area are refused;
   - the participation and forensic rows of private events;
   - the batch's records are appended to the board: inserted into `electoral_log_messages` and added to its Merkle log, in the same transaction.
4. **Answers** go back to each caller when the transaction commits: accepted, with its ballot's UUID and record; `insert_failed_exceeds_allowed_revotes`; `check_votes_in_other_areas_failed`; or `insert_failed`. If the transaction fails, every vote of the batch gets the error and none is stored.

- **Sealed boxes:** the appender answers a vote for a sealed box with `BallotBoxSealed` and stores nothing of it. Whatever else writes, statement triggers on `electoral_log_messages` (`ballot_box_seal_guard_*`) refuse inserting, changing or deleting a cast-vote or status record of a sealed box, once per statement, so a batch costs one check ([seal database role](../../05-reference/05-cryptography_security/02-security/03-ballot-box-seal-database-role.md)).
- **What is durable when the voter gets the receipt:** the vote's signed record, its leaf in the board's Merkle log and the voter's count, with synchronous commit. The next checkpoint covers it.
- **Several processes:** each Harvest process has its own appenders. Two processes appending to one board take turns on the board's row lock.
- **Marked first:** before queueing a vote, Harvest marks the event in the base database's catalog as having ballot activity, at most once every 10 seconds per process, for the Datafix review (section 3.2) and the privacy relay (section 5).

## 5. No sequencer for ballots

A vote is on its board when it is accepted, so no task appends cast votes afterwards. Windmill's `sequence_ballot_box` remains only for the evidence that goes to the event's main board in pseudonymous events: it relays the received-ballot evidence and privacy messages in batches, under a 150-second lease per event in `ballot_box_sequencer`. Closing voting no longer waits for ballots to reach the log, and a seal or checkpoint covers every vote accepted before it.

## 6. Reads and the tally

Windmill finds an event's ballot box through the board in its `bulletin_board_reference` (`windmill/src/services/ballot_box_reads.rs`). The queries are in `electoral-log/src/adapters/ballot_box_reads.rs` and `ballot_box_locator.rs`; they read `cast_vote_records`, one row per cast-vote record with its ballot's UUID, election, area, voter, content and latest status.

| Reader                                                                                          | Reads                                                       | From the ballot boards                               |
| ----------------------------------------------------------------------------------------------- | ----------------------------------------------------------- | ---------------------------------------------------- |
| Voting portal: the voter's status, the polling of unresolved votes; IVR's `cast-votes` endpoint | The Hasura action `get_voter_cast_votes`, served by Harvest | The voter's ballots                                  |
| Voting portal: the ballot locator                                                               | The Hasura action `locate_ballot`, served by Harvest        | The voter's ballot with a Ballot ID, and its content |
| Statistics of the admin portal's dashboards: voters by channel, ballots per time bucket         | Harvest's statistics actions                                | Counted on the boards                                |
| Voter list: each voter's votes, the "has voted" filter, the edit form's check                   | `get_users`                                                 | Counted on the boards                                |
| Participation report, ballot receipt                                                            | Windmill's report tasks                                     | Counted and checked on the boards                    |
| Admin portal's list of cast-vote records                                                        | `list_cast_vote_messages`                                   | The records of an election, paged                    |
| Tally                                                                                           | Windmill's tally tasks                                      | Each area's input (section 6.1)                      |

- **What a voter can read:** `get_voter_cast_votes` returns the voter's own votes, in the area and elections of their token. Without arguments it returns all of them without their content; with receipts signed by the ballot box, also without their ballot IDs. With an election and a ballot ID, or the first characters of one, as telephone voters give it, it returns the matching ones with their content, until the event's checks period ends. Any other combination is refused.
- **Statuses:** a ballot's status is its latest `BallotStatusChanged` record's, or its cast-vote record's when it has none. It reads as the cast-vote status the portals know: `valid` as `valid`, `pending` as `in-progress` and `rejected` as `discarded`. Statistics count valid ballots.
- **Indexes,** partial, on `electoral_log_messages`: `electoral_log_ballot_area` (board, election, area, voter, record ID descending) for the tally input, `electoral_log_ballot_id` (board, Ballot ID) for the locator, `electoral_log_ballot_status` for each ballot's latest status, and `electoral_log_ballot_pending` for the Datafix review.
- **No network data:** votes carry no IP address or country, so the console shows none and the dashboards' ballots-by-IP statistic is empty.

### 6.1 Tally input

For each election and area it tallies, the tally reads one row per voter with the content and voting channel of the voter's latest valid ballot, ordered by voter ID, which it then joins with the area's census.

- **One area at a time,** through `electoral_log_ballot_area` on each board.
- **Nothing to wait for:** every accepted vote is on its board, so the tally reads all of them.
- **Pending outcomes:** the tally refuses an area with ballots whose outcome is pending.
- **Deterministic once voting is closed:** with voting closed, the boards no longer change, so reading an area again yields the same rows in the same order.
- **Checkable:** each record's ballot columns are part of its leaf hash, so a verifier that recomputes the leaves, checks them against the board's signed checkpoints and checks each statement's signature and ballot hash detects a ballot changed after it was accepted. The load tool's `tally-reads --verify` does this per record (section 8.2).

## 7. VoteSecure compatibility

The store does not interpret ballot content. The points VoteSecure needs are explicit:

- a ballot format enum on each ballot, so that VoteSecure ballots and today's can coexist;
- a ballot verifier per format, called by Harvest before acceptance;
- unique trackers per event (the ballot ID);
- one ciphertext per contest where the format has several, with its contest ID;
- tally input delivered to a sink per format, from the deterministic extraction of section 6.

## 8. Load tests

Measured on 21 December 2026 with `packages/electoral-log/bench/ballot-box/limit.sh`, which drives `packages/electoral-log/examples/ballot_box_load.rs`. The tool calls `PostgresStore::accept_ballot`, the call Harvest makes for each vote, from many concurrent clients: it signs each record, and the appenders batch, count and append the votes as in production.

- **Host:** 16 vCPU Intel Xeon Platinum 8581C at 2.3 GHz, NVMe-attached disk. PostgreSQL 18.7 ran in Docker pinned to 4 of the CPUs, with synchronous commit, `max_wal_size=8GB` and `wal_compression=lz4`. The load tool ran pinned to 4 others.
- **Data:** one election event with 4 ballot boards, 5 elections, 1,000 areas and 1,000,000 voters. Each vote is for a random voter and election, in the voter's own area, with 2 KB of random content; a voter may cast 3 votes per election. Voter-ID mode: no pseudonyms.
- **Not included:** Harvest's validation and HTTP handling, which scale with Harvest instances; pseudonymous events, whose casts append two records each; several events at once.

### 8.1 The votes/s limit

Each step started a fresh database (6 GB container, `shared_buffers=1536MB`) and ran 60 seconds.

| Clients | Votes/s |    p50 |    p95 |    p99 | Slowest |
| ------: | ------: | -----: | -----: | -----: | ------: |
|      64 |   4,207 |  15 ms |  18 ms |  30 ms |  329 ms |
|     256 |   8,345 |  26 ms |  49 ms |  84 ms |  823 ms |
|     512 |   9,583 |  47 ms |  85 ms | 213 ms |  746 ms |
|   1,024 |  10,737 |  86 ms | 164 ms | 341 ms |  552 ms |
|   2,048 |  11,528 | 166 ms | 320 ms | 404 ms |  642 ms |
|   4,096 |  11,558 | 327 ms | 607 ms | 813 ms | 1.4 s   |

- **The limit is about 11,500 to 12,500 votes/s on 4 database CPUs** with 2 KB ballots. Beyond 2,048 concurrent votes the throughput stays flat and the latency grows: the database's CPUs are busy, most of it inserting the records and their index entries. A vote waits for its batch: the more votes arrive at once, the larger the batches (about 300 votes per board at 2,048 clients) and the fewer transactions per vote.
- **Held for minutes when the indexes fit in memory:** with a 24 GB container and `shared_buffers=8GB`, 4,096 clients cast 2,217,590 votes in 180 seconds, 12,302 votes/s, between 11,400 and 13,700 in every 15-second interval, with a p99 of 680 ms.
- **Not when they don't:** in the 6 GB container, the same load fell from 12,600 votes/s to 5,000 after 1.2 million votes and to about 1,100 after 2 million, waiting on reads of index pages: 2,050,059 votes in 10 minutes, 3,410 votes/s on average, with a p99 of 6.4 s. Each vote inserts into several indexes in random order (by voter, by area, by Ballot ID), about 0.85 KB of index per vote together, and the records take about 5.6 KB per 2 KB ballot. Size the event database's memory to hold its indexes: about 1.5 GB per million votes.
- **Two fixes found by these runs:** the Ballot ID check now looks up each ID on its own (as one scan, the planner chose another index and the check took 37 ms of each batch's transaction, against 2.6 ms now; 2,048 clients went from 9,200 to 11,700 votes/s), and records keep ballots of up to about 5 KB in their row and use time-ordered IDs, which together raised the 6 GB container's 10-minute average from 3,003 to 3,410 votes/s.
- **The seal guard** costs one statement per batch, not per vote.

### 8.2 Tally reads

| Event                                                       | Read                                                          | Ballots/s |
| ----------------------------------------------------------- | ------------------------------------------------------------- | --------: |
| 762,569 votes, 4.6 GB, in memory (24 GB container)          | Tally input of every area, 4 at once                          |   342,650 |
| Same                                                        | Same, verifying each record's signature, Ballot ID and leaf   |    35,681 |
| 1.8 million votes, 10 GB, read from disk (6 GB container)   | Tally input of one election's 1,000 areas, 4 at once          |     3,227 |

- **In memory,** an area's input took 1.6 ms at the median. Verifying every record, as `tally-reads --verify` does, is bound by the reader's CPU: 707,306 ballots in 20 seconds on 4 CPUs.
- **From disk,** each area's ballots are spread over the records of the whole voting period, so reading an area is a random read per ballot: 368 ms per area of about 300 ballots.

### 8.3 Not measured

- Pseudonymous events, several events or tenants at once, and Harvest in the path.
- Events larger than 2.2 million votes, and the 20,000 votes/s target, which needs more than 4 database CPUs at the measured cost per vote.
