<!-- SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io> -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Optional 10.1 native browser validation

This is a run plan, not a new GitHub Actions job. The existing required Robot
checks, PC-08 comparison trigger and local native CLI are unchanged. No
deployment, public preview, or new outbound integration is needed.

## Evidence to get first

1. Use the existing optional PC-08 comparison in `.github/workflows/robot-election.yml`
   to verify the real release Voting Portal, issuer, audit verifier, cast
   receipt, tally, and Explorer screenshot at the same build SHA. Until the
   workflow is on the default branch, the existing trusted same-repository
   PR opt-in marker can admit the comparison on a normal push; activating
   it is a separate, explicit action. Do not add the marker or trigger a
   workflow as part of this plan.
2. Verify that the matching Robot row passed at the same SHA. Compare the
   exact case ID and per-stage observations, not just aggregate pass
   totals. A fresh success on one revision is not proof for another.
3. If PC-08 passes, run the short native smoke below. If it fails, record
   its first failed or not-started stage without diagnosing later assertions
   from that run. Check startup and build inputs before expanding breadth.

## Run and reuse boundaries

- Build the release binary artifacts once per commit using the existing
  workflow's trusted build job. Use those exact binaries and images for
  Robot and native validation; keep the browser and Playwright versions
  pinned by `packages/Dockerfile.pc08`. Do not reuse output from another
  SHA, a fork, or a different release branch.
- Reuse one **private disposable Compose stack per chunk** if implementing
  a chunk runner later. Bootstrap once; each existing Rust case still
  provisions its own fresh synthetic event, one voter and unique scratch
  directory, imports the authored fixture through release code, and gets
  a new browser context. Never share voter identities, event or realm state,
  challenge files, screenshots, or output directories across cases. A fresh
  case is required even where Robot groups cases in one event.
- Today the CLI can run a pack or one case at a time. Run selected single
  cases separately until a bounded chunk runner exists; each command
  bootstraps and tears down its own private stack. Do not supply a custom
  overlay, retain the test stack, publish ports, or set local-only guards
  in CI to bypass them. A hosted multi-case runner must have its own
  explicit opt-in, same-repository/same-SHA/image-build guards, and reviewed
  teardown. It must not alter the default workflow or make PC-08 required.
- Retain short verified manifests on success and failure, exact input
  revision, and the existing allowlisted PC-08 capture only. Do not retain
  credentials or sessions, traces, raw logs, signed ballot receipts,
  challenge files, trustee material or test database dumps. Keep all
  retained evidence inside authorized private Actions/Codespaces access.
  The Explorer can read the same local manifests; this plan does not create
  a hosted URL.

## Smoke gate and chunk list

For the first expansion, run **PC-01, PC-02, PC-07** (no confirmation,
regular confirmation, and unfilled positions), **P1b, P11b, S1a, S2**
(transition to a distinct contest page, two eligible/open elections,
phone collapse and localized slate), and **branding-default-css**
(the existing product's default visual styling). PC-08 is the prerequisite
comparison, not part of the new CLI. Then run the remaining chunks listed
below, without rerunning smoke IDs unnecessarily.

| Chunk | Exact native case IDs when running the complete chunk |
| --- | --- |
| PC-08 optional reference | `PC-08` |
| Cast A | `PC-01 PC-02 PC-03 PC-04` |
| Cast B | `PC-05 PC-06 PC-07` |
| Branding A | `branding-event-logo branding-platform-logo branding-blank-logo branding-page-title branding-event-icon` |
| Branding B | `branding-platform-icon branding-blank-icon branding-event-css branding-default-css` |
| Layout A: pages, order, invalid placement | `P1a P1b P2a P2b P11a P11b P20a P20b P20c` |
| Layout B: start, back, list controls | `P3a P3b P4a P4b P5a P5b P6a P6b P6c P7a P7b` |
| Layout C: names, translations, appearance | `P9a P9b P9c P10a P10b P12a P12b P13a P13b P14a P14b` |
| Layout D: sorting, language, selection | `P15a P15b P16a P16b P17a P17b P19a P19b` |
| Layout E: shuffle, names, mobile slate | `P21a P21b P22a P22b S1a S1b S2` |

Initial planning budgets only: allocate **5–12 minutes** for stack startup
on a warm image cache, **1–3 minutes per case** for import, ceremony,
publish and browser challenge, and more for cast/tally (budget **up to 5
minutes per case** initially). These are sizing estimates, not measured
release runtimes. For the first hosted chunks, start with at most four cast
or six layout/branding cases per stack and **30 minutes** after bootstrap;
split larger table rows at case boundaries rather than raising the whole
suite timeout. Capture setup time and per-stage timings from the first
successful release run and rebalance after those measurements; do not
blindly retry a failure or a timeout. For present single-case commands,
budget startup separately each time.

## Decision after the run

Maintain a private comparison per exact case ID with statuses **matching**,
**different**, **not run**, or **blocked before browser**; missing manifests
must not count as passes. A native run checks only the scope implemented for
that case. Keep Robot authoritative for P18a/b (per-type challenge
validation), K1a/b (kiosk channel), the altered-opening negative assertion
shared by all PC rows, the extra PC-08 screenshots, and grouped event
dispatch. A clean native comparison is evidence to review coverage changes
later, not approval to remove any existing Robot case or required gate.
