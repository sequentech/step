// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The ballot box of the preview's stand-in, as Step's Harvest and Windmill run it
// for an event whose receipts are signed by the ballot box: it receives a
// voter-signed ballot at review, casts it on the voter's signed request or
// marks it audited, and writes each stage to the live ballots log (`received`,
// then `cast` or `audited`). The log is `vitrine/election/ballots/v3`
// (Vitrine format v2) and the Tracking ID is v3: the box binds the ballot's public part to a head of the
// log the device verified (head0), proves it with its VRF key and answers the
// `tracking` the device checks before it shows the code; the `received` entry
// carries c, head0 and the proof, and the answer carries head0's note reduced
// to the log's own line (`head_note`), which the device keeps. It answers the portal with the ballot box's signed statements and the
// log's receipt, promise or refusal for the entry. Nothing here is Step.

import crypto from "node:crypto";
import { GraphQLError } from "./graphql.mjs";
import {
  formatTrackingId,
  normalizeBallotId,
  normalizeTrackingId,
  signedTime,
  trackingIdStartsWith,
  publicKeyBytes,
  publicKeyDer,
  verifyBallotSignature,
  verifyCastSignature,
} from "./receipts.mjs";
import { electionEntry, judge, unavailable } from "./vitrine.mjs";
import { corruptTracking } from "./dishonest-box.mjs";
import { SUITE, commitV3, head0AcceptedAt, head0FromNote, shortLength, trackingIdV3, vrfOutput } from "./vrf.mjs";

const SUBMIT_TIMEOUT_MS = 600;
const SUBMIT_BUDGET_MS = 800;
const SEQUENCED_TIMEOUT_MS = 4000;
const SEQUENCED_BUDGET_MS = 6000;
export const MAX_LISTED_MATCHES = 10;
/** How many ballots one voter may have received and not cast in the election
 * in a rolling window (v43: `max_received_ballots`, default 20). Retries of a
 * received ballot don't count. */
export const MAX_RECEIVED_BALLOTS = 20;
/** The window of that limit, in seconds (`max_received_window_seconds`, default 24 h). */
export const MAX_RECEIVED_WINDOW_SECONDS = 86_400;

/** Every refusal of a ballot's state is the same 400 to the portal, as in Harvest. */
const refuse = (why) => new GraphQLError(why, "PokValidationFailed");

/** The ballot box of one election. `rows` is the table the cast votes are kept
 * in. `vrf` is the box's VRF key (the policy's `vrf` line seals it);
 * `ballotStyle()` is the published ballot style an audited ballot's public part
 * carries. */
export function createBallotBox({ live, sidecar, electionId, ids, box, rows, log, tamper, vrf, dishonestBox, ballotStyle = () => null, maxReceived = MAX_RECEIVED_BALLOTS, receivedWindow = MAX_RECEIVED_WINDOW_SECONDS, now = () => Date.now() }) {
  const byReceiptKey = new Map();
  const byBallot = new Map();
  const inFlight = new Map();
  const receiving = new Map();
  if (!vrf) throw new Error("a ballots/v3 ballot box needs its VRF key");

  /** Writes one stage of a ballot, named by its Tracking ID digest, to the ballots log. */
  async function submit(stage, digest, acceptedAt, { sequenced = false, tail } = {}) {
    const entry = electionEntry({ eventId: live.eventId, electionId, stage, ballotId: digest, acceptedAt, tail });
    let vitrine;
    try {
      const answer = await sidecar.add(
        live.ballots,
        entry,
        sequenced ? SEQUENCED_TIMEOUT_MS : SUBMIT_TIMEOUT_MS,
        sequenced ? SEQUENCED_BUDGET_MS : SUBMIT_BUDGET_MS,
      );
      vitrine = judge(answer.status, answer.body, entry);
    } catch (e) {
      log(`ballot box: the ballots log didn't answer the ${stage} entry (${e.message})`);
      vitrine = unavailable(entry, "log-unavailable");
    }
    log(`ballot box: ${stage} ${digest.slice(0, 12)}... at ${acceptedAt}; the log answered ${vitrine.kind}${vitrine.reason ? ` (${vitrine.reason})` : ""}`);
    return { entry, vitrine };
  }

  const nowMs = () => now();

  const once = (key, work) => {
    if (inFlight.has(key)) return inFlight.get(key);
    const running = work().finally(() => inFlight.delete(key));
    inFlight.set(key, running);
    return running;
  };

  function checkElection(requested) {
    if (requested !== electionId) throw new GraphQLError(`election ${requested} is not open for voting here`, "validation-failed");
  }

  // -- Receive --------------------------------------------------------------------

  /** The `tracking` the device is answered: the stored one, unless the
   * preview's dishonest ballot box is on (lib/dishonest-box.mjs). */
  const answeredTracking = (record) => corruptTracking(record.trackingAnswer ?? null, dishonestBox?.mode?.(), (m) => vrf.prove(m));
  const receivedAnswer = (record) => ({ ...record.received, vitrine: record.receivedVitrine, tracking: answeredTracking(record) });

  const ballotsLog = () => ({ origin: live.ballots.origin, vkey: live.ballots.vkey });

  /** The ballots log's latest checkpoint as head0 (in a quiet period the log
   * serves the frozen one), or undefined. */
  async function latestHead() {
    try {
      const r = await sidecar.publicGet(live.ballots, "checkpoint");
      return r.status === 200 ? head0FromNote(r.body, ballotsLog()) : undefined;
    } catch (e) {
      log(`ballot box: no checkpoint of the ballots log (${e.message})`);
      return undefined;
    }
  }

  /** Tracking ID v3 of a ballot: head0 is the device's checkpoint when it is
   * the log's, signed and fresh (as Step: at most 600 s old, up to 60 s ahead,
   * or the frozen head of a started quiet period), else the log's latest when
   * that is fresh; then c, the VRF proof over c and the ID, and when the ballot
   * is accepted (`acceptedAt`, seconds: head0's time when the log's clock is
   * ahead). Undefined with no usable head. */
  async function track(hash, voterPk, sent) {
    const at = Math.floor(now() / 1000);
    const quietStart = live.quietStart;
    let head = typeof sent === "string" ? head0FromNote(sent, ballotsLog()) : undefined;
    let accepted = head0AcceptedAt(head, at, quietStart);
    if (accepted === undefined) {
      head = await latestHead();
      accepted = head0AcceptedAt(head, at, quietStart);
      if (head && accepted === undefined) log(`ballot box: the ballots log's latest checkpoint (time ${head.time}) is not fresh at ${at}`);
    }
    if (!head || accepted === undefined) return undefined;
    const commit = commitV3({
      eventId: live.eventId,
      electionId,
      suite: SUITE,
      digest: Buffer.from(hash, "hex"),
      voterKey: publicKeyDer(publicKeyBytes(voterPk)),
      headSize: head.size,
      headRoot: head.root,
    });
    const proof = vrf.prove(commit);
    const id = trackingIdV3(commit, vrfOutput(proof));
    return {
      id,
      acceptedAt: Number(accepted),
      tail: { suite: SUITE, commit, headSize: head.size, headRoot: head.root, headTime: head.time, vrfProof: proof },
      answer: {
        suite: SUITE,
        tracking_id: formatTrackingId(id).replaceAll("-", ""),
        commit: commit.toString("hex"),
        head_size: head.size.toString(),
        head_root: head.root.toString("hex"),
        head_time: head.time.toString(),
        head_note: head.note,
        vrf_proof: proof.toString("hex"),
        short_len: shortLength(head.size),
      },
    };
  }

  // As Step: only ballots not cast count (received or audited), and only
  // those received in the rolling window, so revoting is never blocked and a
  // voter who audited many can send again later. Sends still in progress count.
  const receivedBy = (voter) => {
    const since = nowMs() - receivedWindow * 1000;
    const held = [...byBallot.values()].filter((r) => r.voter === voter && r.state !== "cast" && r.receivedAtMs > since).length;
    return held + (receiving.get(voter) ?? 0);
  };

  /** Verifies and stores a voter-signed ballot, signs the Received statement and
   * writes the `received` entry. Receiving the same ballot again returns the
   * same record, and does not write the entry again. */
  function receiveRecord({ election_id: requested, ballot_id: hash, content, head0 }, voter, options) {
    checkElection(requested);
    let ballot;
    try {
      ballot = JSON.parse(content);
    } catch {
      throw refuse("the ballot isn't JSON");
    }
    const voterPk = ballot?.voter_signing_pk;
    const voterSignature = ballot?.voter_ballot_signature;
    if (typeof voterPk !== "string" || typeof voterSignature !== "string") throw refuse("the ballot isn't signed by the voter");
    if (!/^[0-9a-f]{64}$/.test(hash)) throw new GraphQLError("the ballot_id isn't a ballot hash", "BallotIdMismatch");
    if (!verifyBallotSignature({ ballotHash: hash, electionId, ballot })) throw refuse("the voter's signature doesn't verify");

    return once(`${voter}:${hash}`, async () => {
      const held = byBallot.get(`${voter}:${hash}`);
      if (held) return held;
      // A vote cast with no receipt (insert) is not limited, as in Step.
      if (!options?.sequenced && receivedBy(voter) >= maxReceived) {
        log(`ballot box: ${voter} has ${maxReceived} ballots not cast in ${receivedWindow} s; refused`);
        throw new GraphQLError("too-many-received: too many ballots prepared without casting; try again later", "too-many-received");
      }
      receiving.set(voter, (receiving.get(voter) ?? 0) + 1);
      try {
        return await receiveNew({ hash, content, head0, voter, voterPk, voterSignature }, options);
      } finally {
        receiving.set(voter, receiving.get(voter) - 1);
      }
    });
  }

  async function receiveNew({ hash, content, head0, voter, voterPk, voterSignature }, options) {
    let at = new Date(nowMs());
    // As Step: the Tracking ID first; a head0 ahead of the box's clock moves
    // the receipt time to head0's, so head_time <= accepted_at holds.
    const v3 = await track(hash, voterPk, head0);
    if (!v3) {
      // With no usable head there is no Tracking ID v3, so nothing is
      // stored and the device may send the same ballot again.
      log("ballot box: no fresh head0 and no fresh checkpoint of the ballots log; tracking-unavailable, nothing stored");
      throw new GraphQLError("No Tracking ID for this ballot yet; try again", "tracking-unavailable");
    }
    if (v3.acceptedAt * 1000 > at.getTime()) at = new Date(v3.acceptedAt * 1000);
    const received = box.signReceived({
      tenant_id: ids.tenantId,
      election_event_id: live.eventId,
      election_id: electionId,
      ballot_hash: hash,
      voter_signing_pk: voterPk,
      voter_ballot_signature: voterSignature,
      received_at: signedTime(at),
    });
    const acceptedAt = Math.floor(at.getTime() / 1000);
    const digest = v3.id.toString("hex");
    const { vitrine } = await submit("received", digest, acceptedAt, { ...options, tail: v3.tail });
    if (vitrine.kind === "unavailable" && vitrine.reason === "rejected") {
      // As Step, which rolls back a refused received stage: the log refused
      // the entry (422; since Vitrine a1befe3 also a head the log never
      // signed at that size, with another root, or dated before it signed
      // it), so nothing is stored and the device may send the ballot again.
      log("ballot box: the ballots log refused the received entry; tracking-unavailable, nothing stored");
      throw new GraphQLError("No Tracking ID for this ballot yet; try again", "tracking-unavailable");
    }
    let record = { tracking: formatTrackingId(v3.id), digest, trackingAnswer: v3.answer, receivedVitrine: vitrine };
    record = { voter, hash, content, voterPk, received, state: "received", receivedAtMs: at.getTime(), ...record };
    byReceiptKey.set(received.ballot_id, record);
    byBallot.set(`${voter}:${hash}`, record);
    return record;
  }

  /** `receive_ballot`: the portal's call at review. */
  async function receive(args, voter) {
    return receivedAnswer(await receiveRecord(args, voter));
  }

  // -- Cast -----------------------------------------------------------------------

  const castAnswer = (record, vitrine) => ({
    ballot_id: record.received.ballot_id,
    election_event_id: live.eventId,
    election_id: electionId,
    received_at: record.received.received_at,
    cast_signature: record.cast.cast_signature,
    cast_vote_id: record.cast.id,
    cast_at: record.cast.cast_at,
    key_id: record.cast.key_id,
    cast_receipt_signature: record.cast.cast_receipt_signature,
    vitrine,
  });

  function castRow(record, content = record.content) {
    return {
      id: record.cast.id,
      ballot_id: record.hash,
      election_id: electionId,
      election_event_id: live.eventId,
      tenant_id: ids.tenantId,
      area_id: ids.areaId,
      created_at: record.cast.cast_at,
      last_updated_at: record.cast.cast_at,
      labels: null,
      annotations: null,
      content,
      cast_ballot_signature: null,
      voter_id_string: record.voter,
      status: "valid",
      vitrine: record.cast.vitrine,
      // As Step's insert_cast_vote: the Tracking ID v3 the device checks
      // before it shows the code of a vote cast with no receipt.
      tracking: record.trackingAnswer ?? null,
    };
  }

  /** The `cast` stage of a received ballot: the entry, and the signed Cast receipt
   * when the voter signed the request to cast (the direct path has none). */
  async function castStage(record, castSignature) {
    const now = new Date();
    const castAt = signedTime(now);
    const acceptedAt = Math.floor(now.getTime() / 1000);
    const receipt =
      castSignature &&
      box.signCastReceipt({
        election_event_id: live.eventId,
        election_id: electionId,
        ballot_id: record.received.ballot_id,
        received_at: record.received.received_at,
        cast_at: castAt,
        cast_signature: castSignature,
      });
    const { entry, vitrine } = await submit("cast", record.digest, acceptedAt);
    record.state = "cast";
    record.cast = { id: crypto.randomUUID(), cast_signature: castSignature, cast_at: castAt, key_id: receipt?.key_id, cast_receipt_signature: receipt?.cast_receipt_signature, vitrine };
    record.castRow = castRow(record);
    tamper?.remember?.({ ballotId: record.digest, entry, acceptedAt });
    return vitrine;
  }

  /** `cast_ballot`: verifies the voter's signed request to cast the received ballot,
   * writes the `cast` entry and signs the Cast receipt. The same request again
   * answers with the same receipt, and no log answer, as Harvest does. */
  async function cast({ election_id: requested, ballot_id: receiptKey, cast_signature: castSignature }, voter) {
    checkElection(requested);
    const key = normalizeBallotId(receiptKey);
    const record = key && byReceiptKey.get(key);
    if (!record || record.voter !== voter) throw refuse("the ballot box has not received this ballot");
    return once(`cast:${key}`, async () => {
      if (record.state === "audited") throw refuse("an audited ballot cannot be cast");
      if (record.state === "cast") {
        if (record.cast.cast_signature !== castSignature) throw refuse("the ballot was already cast");
        return castAnswer(record, null);
      }
      if (!verifyCastSignature(record.voterPk, electionId, key, castSignature)) throw refuse("the voter's cast signature doesn't verify");
      const vitrine = await castStage(record, castSignature);
      rows.push(record.castRow);
      return castAnswer(record, vitrine);
    });
  }

  // -- Audit ----------------------------------------------------------------------

  /** `audit_ballot`: marks a received ballot audited and writes the `audited`
   * entry. Nothing is published: the voter opens the ballot on a second device
   * from the audit screen's code (v43), and the public locator serves only the
   * ballot's public part. */
  async function audit({ election_id: requested, ballot_id: receiptKey }, voter) {
    checkElection(requested);
    const key = normalizeBallotId(receiptKey);
    if (!key) throw new GraphQLError("Invalid Ballot ID", "BadRequest");
    const record = byReceiptKey.get(key);
    if (!record || record.voter !== voter) throw new GraphQLError("Ballot not found", "NotFound");
    return once(`audit:${key}`, async () => {
      if (record.state === "cast") throw new GraphQLError("A cast ballot cannot be audited", "Conflict");
      if (record.state === "audited") return { ballot_id: key, status: "audited", vitrine: null };
      const at = nowMs();
      const { vitrine } = await submit("audited", record.digest, Math.floor(at / 1000));
      record.state = "audited";
      record.auditedAt = new Date(at).toISOString();
      return { ballot_id: key, status: "audited", vitrine };
    });
  }

  // -- The direct path --------------------------------------------------------------

  /** `insert_cast_vote`: the direct cast of a ballot that was never received at
   * review. The ballot box receives it, waits for the log to sequence the
   * `received` entry (the profile's received-first rule), then casts it. */
  async function insert(args, voter) {
    const record = await receiveRecord(args, voter, { sequenced: true });
    return once(`insert:${record.received.ballot_id}`, async () => {
      if (record.state === "cast") return record.castRow;
      if (record.state === "audited") throw refuse("an audited ballot cannot be cast");
      await castStage(record, null);
      rows.push(record.castRow);
      return record.castRow;
    });
  }

  // -- Lookups ------------------------------------------------------------------------

  const matcher = (typed) => {
    const tracking = typed && normalizeTrackingId(typed);
    if (tracking) return (record) => trackingIdStartsWith(record.tracking, tracking);
    const hex = typeof typed === "string" ? typed.trim().toLowerCase() : "";
    return /^[0-9a-f]+$/.test(hex) ? (record) => record.hash === hex : undefined;
  };

  const castRecords = (voter) => [...byBallot.values()].filter((r) => r.voter === voter && r.state === "cast");

  /** Every voter's audited ballots: anyone may read their public part. */
  const auditedRecords = () => [...byBallot.values()].filter((r) => r.state === "audited");

  /** `get_voter_cast_votes`: the voter's cast ballots, those a typed ID names if it is given. */
  function castVotes(voter, { ballot_id: id, ballot_id_prefix: prefix }) {
    const typed = id ?? prefix;
    const matches = typed ? matcher(typed) : () => true;
    return matches ? castRecords(voter).filter(matches).map((r) => r.castRow) : [];
  }

  /** `ballot_box_own`: the voter's own ballots at every stage, newest first, as
   * the ballot box knows them by the voter it received them from (Harvest's
   * voter ID or pseudonym). The ballot list checks the cast one. */
  function ownBallots(voter, { election_id: requested } = {}) {
    const ballots = [...byBallot.values()]
      .filter((r) => r.voter === voter && (!requested || requested === electionId))
      .map((r) => ({
        tracking_id: r.tracking,
        pseudonym: voter,
        stage: r.state,
        last_step_at: r.state === "cast" ? r.castRow.created_at : r.received.received_at,
        voting_channel: r.state === "cast" ? "ONLINE" : "",
        election_id: electionId,
      }))
      .sort((a, b) => Date.parse(b.last_step_at) - Date.parse(a.last_step_at));
    return { payload: { ballots } };
  }

  /** An audited ballot's public part (v43 plan, section 3.8): what a device
   * needs to open it with the seed it kept. Its hashable ballot is the signed
   * one without the voter's key and signature; never the signature, a
   * plaintext or randomness (the box never has them). */
  function publicPart(record) {
    const signed = JSON.parse(record.content);
    delete signed.voter_signing_pk;
    delete signed.voter_ballot_signature;
    return {
      version: 1,
      suite: SUITE,
      ballot_hash: record.hash,
      hashable_ballot: JSON.stringify(signed),
      ballot_style: ballotStyle(),
      voter_signing_pk: publicKeyDer(publicKeyBytes(record.voterPk)).toString("base64"),
      tracking: record.trackingAnswer ?? null,
    };
  }

  /** `locate_ballot` with a voter's token: the voter's cast ballots and anyone's
   * audited ones; found, not found, or ambiguous (listing the Tracking IDs when few). */
  function locate(voter, typed) {
    const matches = matcher(typed);
    return located(matches ? [...castRecords(voter), ...auditedRecords()].filter(matches) : []);
  }

  /** `locate_ballot` with no token (the public locator a hub's ballot verifier
   * asks): audited ballots only, as their public part. Never a cast ballot. */
  function locatePublic(typed) {
    const matches = matcher(typed);
    return located(matches ? auditedRecords().filter(matches) : []);
  }

  function located(found) {
    const none = { status: "not-found", ballot_id: null, content: null, public_part: null, cast_at: null, checks_available_until: null, matches: [] };
    if (found.length === 0) return none;
    if (found.length === 1) {
      const [only] = found;
      if (only.state === "audited") return { ...none, status: "found", ballot_id: only.tracking, public_part: publicPart(only), cast_at: only.auditedAt };
      return { ...none, status: "found", ballot_id: only.tracking, content: only.content, cast_at: only.castRow.created_at };
    }
    return { ...none, status: "ambiguous", matches: found.length <= MAX_LISTED_MATCHES ? found.map((r) => r.tracking) : [] };
  }

  return {
    receive,
    cast,
    audit,
    insert,
    castVotes,
    ownBallots,
    locate,
    locatePublic,
    stats: () => ({
      trackingId: "v3",
      maxReceived,
      received: byReceiptKey.size,
      cast: rows.length,
      audited: [...byReceiptKey.values()].filter((r) => r.state === "audited").length,
    }),
  };
}
