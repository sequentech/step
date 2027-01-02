<!--
SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
SPDX-License-Identifier: AGPL-3.0-only
-->

# Load tests against a deployed event

Measures how many voters per second an existing, published election event can log in and accept votes from. Each simulated voter does what a real one does: SAML login, voter status, ballot download, vote with a freshly encrypted ballot.

`run.sh` runs the same steps with the same settings every time, so that two runs can be compared. Use it for every run instead of typing the commands by hand.

To load-test a synthetic event that the tool creates itself, with password login, use [`step-cli load`](../../docs/docusaurus/docs/07-developers/05-voting-portal/voter-status-performance.md) instead.

> **This repository is public.** Client names, URLs, credentials and results never go in it. Settings live in `environments/<name>.env` and data in `data/`, both git-ignored. Post results in the ticket.

## Before the first run

The steps run on up to three machines. One machine can play all roles; otherwise copy this folder and your settings file to each.

| Machine | Needs | Runs |
| --- | --- | --- |
| Load | This repo, Python 3.8+, the devcontainer (it encrypts the ballots) | `smoke` `prepare` `seed` `vote` `report` `compare`, optional `warm` |
| Cluster | `kubectl` logged in to the cluster | `check` `record` |
| AWS | `aws` CLI logged in | `rds` |

1. **Settings:** `cp environments/example.env environments/<name>.env`, `chmod 600` it, and fill it in.
2. **step-cli:** build it once in the devcontainer:

   ```bash
   cd /workspaces/step && devenv shell bash -- -c 'cd packages && CARGO_TARGET_DIR=/workspaces/step/packages/step-cli/rust-local-target cargo build --release -p step-cli'
   ```

3. **Event:** a copy of the real event that is only used for load tests, published, with voting open. Its realm needs [IdP-initiated SAML login](../../docs/docusaurus/docs/07-developers/10-tutorials/03-setup_idp_initiated_sso.md) and an attribute lookup mapper with the table of areas.
4. **SAML key:** the tool signs in voters itself, so the realm must trust your key. Create one, and put the certificate without its `BEGIN`/`END` lines in the identity provider's *Validating X509 certificates*:

   ```bash
   openssl req -x509 -newkey rsa:2048 -nodes -days 90 -subj /CN=loadtest-idp -keyout idp.key -out idp.crt
   grep -v -- ----- idp.crt | tr -d '\n'
   ```

   **Never do this in the realm of a real election:** whoever holds the key can log in as any voter.

The `cryptography` Python package is optional. It makes signing the logins about 10 times faster, before each step's clock starts.

## The standard run

Give each run a new name that says what is being tested, such as `20260131-db-2xlarge`. The name also defines the voters, so a new name always means voters who haven't voted.

```bash
export LOADTEST_ENV=environments/<name>.env
```

| # | Machine | Command | What it does | Go on when |
| --- | --- | --- | --- | --- |
| 1 | Load | `./run.sh smoke <run>` | 30 voters log in and vote | It says the smoke test passed |
| 2 | Load | `./run.sh prepare <run>` | One login per area to read its ballot, then encrypts the ballots of every step | `ballot set ready` |
| 3 | Load | `./run.sh seed <run>` | Logs in the 40% returning voters, 100 at a time | It ends without failures |
| 4 | Cluster | `./run.sh check` | Checks pods, images, memory kills, log queue, disks | `ready`, or you understand every `WARN` |
| 5 | Cluster | `./run.sh record <run>` | Records the cluster. Leave it running | It prints its first line of numbers |
| 6 | Load | `./run.sh vote <run>` | The voting steps, 400 to 1,600 voters in flight | All steps are done |
| 7 | Cluster | Ctrl-C in `record` | Exports the Prometheus data | **The electoral log queue is back to 0** (`./run.sh check`) |
| 8 | AWS | `./run.sh rds <run> <from> <to>` | Exports the database metrics. Wait 15 minutes after the last step | It lists every metric |
| 9 | Load | `./run.sh report <run>` | Writes `report.md` and `summary.json` | |
| 10 | Load | `./run.sh compare <old run> <run>` | Shows what changed | |

- **Vote within a few minutes of step 3.** The pods scale back down after that. The first voting step usually still runs while pods are being added, so its number reads low; the report says so.
- **For another run on the same event,** do step 2 with `--from <old run>`. It copies the areas' ballots and needs only one login per election. It refuses if the event was published again in between.
- **If step 6 stops early,** find the cause first. `./run.sh vote <run> 3` then continues from the third step.
- **Before step 9,** copy the files that steps 7 and 8 wrote on other machines into `data/<event>/k8s-metrics/` on the load machine. The report finds the right ones by their time.
- **To finish,** post `report.md` in the ticket and attach `summary.json`. `report.py compare` accepts that file too, so the run stays comparable after its data is deleted.

`run.sh` prints each command before running it, and asks you to type the target's host name before it sends anything to a deployed environment.

### Optional: warm-up

`./run.sh warm <run>`, just before `vote`, repeats status queries for 4 minutes so that Hasura and harvest scale up first. It casts no votes, and needs the run's smoke test. It is not part of the standard run: the first voting step then reads higher, so compare it only with runs that were also warmed up.

## Rules that keep runs comparable

- **Change one thing between two runs.** `compare` lists what differs, but it can't tell you which of two changes helped.
- **Leave the constants at the top of `run.sh` alone.** They define the ramp and the returning voters. If one has to change, commit it separately and measure a new baseline.
- **Keep `LOADTEST_STEPS` and `LOADTEST_BATCH_SIZE` the same** between runs you want to compare.
- **Set `LOADTEST_BATCH_SIZE` to at least the number of areas.** With fewer, the last areas get no votes, the database keeps the rest in memory, and the result looks better than it is.
- **Never run two load tests at once,** and avoid the times of the backups that `check` lists.
- **Don't publish the event between `prepare` and `vote`.** The ballots would no longer match.

## Reading the results

**Votes/s at full load** is the number to compare. It counts only the time after the ramp with at least 97% of the voters in flight. The plain average includes the start and the end of a step and is always lower.

| You see | It means |
| --- | --- |
| Votes/s stops rising with more voters in flight, and times grow | You are at the limit. The next rows help to find which one |
| Database CPU near 100% | The database is the limit |
| Pods at their maximum | The autoscaler has nothing left to add |
| Slow logins, but Keycloak itself is fast | Look between the two, at the gateway proxies (`gateway_proxy_cpu_cores` in the Prometheus export) |
| `was still scaling up` | Don't use that step's number |
| `the client machine was … busy` | The load machine may be the limit. Use a bigger one |

**CPU % per vote/s** estimates the database's ceiling: 100 divided by it is about the most votes per second that this database can take. Trust it only from steps with a high load.

CloudWatch values show up to a minute late, so the database number of a step shorter than about two minutes can read too low.

`./run.sh report <run> --timeline` adds one line per 30 seconds. Use it when a step's rate isn't steady.

## Disk space for the electoral log

Every log entry takes about 35 to 50 KiB in immudb, and the space isn't freed after the run. A vote writes one entry. **A login writes 5 to 8 more if `custom-event-listener` is on in the realm** (*Realm settings → Events*).

Before a run, compare the free space that `check` shows with `votes × 50 KiB`, plus `logins × 8 × 50 KiB` with the listener on. A full disk stops the log of every event on the server.

The log is written far more slowly than votes arrive, so the queue keeps growing during a run and takes a while to empty afterwards. That's expected.

## What the test doesn't cover

- Each voter casts one vote, in the first election (by id) of their area.
- There is no browser, so nothing is measured about page rendering or encryption on the voter's device.
- All load comes from one machine, so the network path is the same for every voter.
- Failed voters are counted and never retried.

## Files

| File | Purpose |
| --- | --- |
| `run.sh` | The standard run |
| `loadtest.py` | The load client. It also does password logins and other batch selections: see `--help` |
| `k8smon.py` | Cluster check, recorder and CSV export |
| `rds.py` | Database metrics from CloudWatch |
| `report.py` | Report and comparison |
| `data/<event>/ballots/<run>/` | Ballots, `metrics/`, `ledger.jsonl` (what each batch was used for), `report.md`, `summary.json` |
| `data/<event>/k8s-metrics/` | Recordings of the cluster and the database |

`data/` holds ballots and voter identifiers. Set `LOAD_TEST_EVENTS` to keep it elsewhere, inside the repository folder so that the devcontainer can read it. A set for 74,000 areas and 4 steps takes about 5 GB.

After changing one of the tools, run the tests. They use a fake server and take a few seconds:

```bash
python3 -m unittest discover -s scripts/load-test/tests
```
