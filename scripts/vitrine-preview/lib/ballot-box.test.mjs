// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The ballot box against a fake sidecar:  node --test scripts/vitrine-preview/lib/
// The box is a ballots/v3 one (Tracking ID v3): BLS12-381 and ML-DSA-44 come
// from a Step checkout's packages/node_modules (STEP_NODE_MODULES), as in
// test/v3.test.mjs; VITRINE_PREVIEW_SKIP_BLS=1 skips these tests without them.
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { readFileSync } from "node:fs";
import nodeTest from "node:test";
import { createBallotBox } from "./ballot-box.mjs";
import { createBallotBox as createSigner, hashableBallotBytes, signCastStatement } from "./receipts.mjs";
import { decodeEntry, noteSigner } from "./vitrine.mjs";
import { createVrf, loadBls } from "./vrf.mjs";
import { ALG_COSIGNATURE, keyFromSeed } from "./mldsa.mjs";

let bls;
let missing;
try {
  bls = await loadBls();
  keyFromSeed(Buffer.alloc(32));
} catch (e) {
  missing = e.message;
}
const SKIP = Boolean(missing) && process.env.VITRINE_PREVIEW_SKIP_BLS === "1";
const test = (name, ...rest) => {
  const body = rest.pop();
  const options = { ...(rest[0] ?? {}) };
  if (SKIP && !options.skip) options.skip = `no BLS12-381 or ML-DSA-44: ${missing}`;
  return nodeTest(name, options, async () => {
    if (missing) assert.fail(missing);
    return body();
  });
};

const ORIGIN = "example.org/ballots";
const logSeed = Buffer.alloc(32, 0x0b);
const logPk = missing ? Buffer.alloc(0) : keyFromSeed(logSeed).publicKey;
const logKeyId = crypto.createHash("sha256").update(Buffer.concat([Buffer.from(`${ORIGIN}\n`), Buffer.of(ALG_COSIGNATURE), logPk])).digest().subarray(0, 4);
const logKey = missing ? undefined : noteSigner(`PRIVATE+KEY+${ORIGIN}+${logKeyId.toString("hex")}+${Buffer.concat([Buffer.of(ALG_COSIGNATURE), logSeed]).toString("base64")}`);
const VRF_SECRET = Buffer.alloc(32, 0x05);
/** The Tracking ID the box answered, grouped as the portal shows it. */
const trackingOf = (received) => received.tracking.tracking_id.match(/.{1,4}/g).join("-");

const VOTER = "voter-1";
const EVENT = "event-1";
const ELECTION = "election-1";
const signer = createSigner(Buffer.alloc(32, 7));
const stage = (entry) => decodeEntry(entry).fields[2].toString("ascii");
const sha256Hex = (text) => crypto.createHash("sha256").update(text).digest("hex");

const PKCS8 = Buffer.from("302e020100300506032b657004220420", "hex");
const voterSeed = Buffer.alloc(32, 9);
const voterKey = crypto.createPrivateKey({ key: Buffer.concat([PKCS8, voterSeed]), format: "der", type: "pkcs8" });
const voterPk = crypto.createPublicKey(voterKey).export({ format: "der", type: "spki" }).subarray(12).toString("base64");

const field = (part) => {
  const bytes = Buffer.isBuffer(part) ? part : Buffer.from(part, "utf8");
  const length = Buffer.alloc(8);
  length.writeBigUInt64LE(BigInt(bytes.length));
  return Buffer.concat([length, bytes]);
};

/** A ballot signed by the voter's key, the way the voting portal signs it. */
function signedBallot(issueDate = "2026-10-31") {
  const hashable = { version: 3, issue_date: issueDate, contests: ["Y29udGVzdA"], config: "style", ballot_style_hash: "abc" };
  const hash = sha256Hex(JSON.stringify(hashable));
  const message = Buffer.concat([field(hash), field(ELECTION), field(hashableBallotBytes(hashable))]);
  const signature = crypto.sign(null, message, voterKey).toString("base64");
  const ballot = { ...hashable, voter_signing_pk: voterPk, voter_ballot_signature: signature };
  return { hash, ballot, args: { election_id: ELECTION, ballot_id: hash, content: JSON.stringify(ballot) } };
}

const STYLE = { id: "style", ballot_box_key: { key_id: "k" } };

function setup(electionId = ELECTION, options = {}) {
  const added = [];
  const sidecar = {
    add: async (_log, entry) => {
      added.push(entry);
      return { status: 202, body: "queued" };
    },
    publicGet: async () => ({ status: 200, body: logKey.cosign(40, Buffer.alloc(32, 1), Math.floor(Date.now() / 1000) - 5) }),
  };
  const rows = [];
  const box = createBallotBox({
    live: { eventId: EVENT, ballots: { origin: ORIGIN, vkey: logKey.cosignerVkey, url: "http://log/" } },
    sidecar,
    vrf: createVrf(bls, VRF_SECRET),
    electionId,
    ids: { tenantId: "tenant-1", areaId: "area-1", voterId: VOTER },
    box: signer,
    rows,
    log: () => undefined,
    ballotStyle: () => STYLE,
    ...options,
  });
  return { added, rows, box };
}

test("a ballot is received once, then cast on the voter's signed request", async () => {
  const { added, rows, box } = setup();
  const { args, hash } = signedBallot();
  const received = await box.receive(args, VOTER);
  assert.equal(received.vitrine.kind, "queued");
  assert.equal(received.key_id, signer.keyId);
  assert.equal(signer.verifyReceived(received), received.ballot_id);
  assert.deepEqual(await box.receive(args, VOTER), received);
  assert.deepEqual(added.map(stage), ["received"]);
  const tracking = trackingOf(received);
  assert.equal(decodeEntry(added[0]).fields.length, 11);

  assert.deepEqual(box.castVotes(VOTER, {}), []);
  assert.equal(box.locate(VOTER, tracking).status, "not-found");

  const key = received.ballot_id;
  const castSignature = signCastStatement(voterSeed, ELECTION, key);
  const wrong = signCastStatement(voterSeed, ELECTION, "AAAA-AAAA");
  await assert.rejects(box.cast({ election_id: ELECTION, ballot_id: key, cast_signature: wrong }, VOTER), (e) => e.code === "PokValidationFailed");
  await assert.rejects(box.cast({ election_id: ELECTION, ballot_id: "AAAA-AAAA", cast_signature: castSignature }, VOTER), (e) => e.code === "PokValidationFailed");

  const cast = await box.cast({ election_id: ELECTION, ballot_id: key.toLowerCase(), cast_signature: castSignature }, VOTER);
  assert.equal(cast.vitrine.kind, "queued");
  assert.deepEqual(added.map(stage), ["received", "cast"]);
  assert.equal(
    signer.verifyCastReceipt({ election_event_id: EVENT, election_id: ELECTION, ballot_id: key, received_at: received.received_at, cast_at: cast.cast_at, key_id: cast.key_id, cast_signature: castSignature, cast_receipt_signature: cast.cast_receipt_signature }),
    true,
  );
  const again = await box.cast({ election_id: ELECTION, ballot_id: key, cast_signature: castSignature }, VOTER);
  assert.deepEqual({ ...again, vitrine: null }, { ...cast, vitrine: null });
  assert.equal(again.vitrine, null);
  assert.equal(added.length, 2);
  assert.equal(rows.length, 1);

  const other = signCastStatement(Buffer.alloc(32, 3), ELECTION, key);
  await assert.rejects(box.cast({ election_id: ELECTION, ballot_id: key, cast_signature: other }, VOTER), (e) => e.code === "PokValidationFailed");
  await assert.rejects(box.audit({ election_id: ELECTION, ballot_id: key }, VOTER), (e) => e.code === "Conflict");

  assert.equal(box.castVotes(VOTER, { ballot_id_prefix: tracking.slice(0, 9).toLowerCase().replace("-", "") }).length, 1);
  assert.equal(box.locate(VOTER, tracking.slice(0, 9)).status, "found");
  assert.equal(box.locate(VOTER, tracking.slice(0, 9)).ballot_id, tracking);
  assert.equal(box.locate(VOTER, hash).ballot_id, tracking);
  assert.equal(box.locate(VOTER, tracking.slice(0, 4)).status, "not-found");
  assert.equal(box.castVotes("someone-else", {}).length, 0);
  const own = box.ownBallots(VOTER, {}).payload.ballots;
  assert.deepEqual(own.map((b) => [b.tracking_id, b.stage]), [[tracking, "cast"]]);
  assert.deepEqual(box.ownBallots("someone-else", {}).payload.ballots, []);
});

test("a received entry the log refuses (422, e.g. a pinned head it never signed) stores nothing", async () => {
  let refuse = true;
  const added = [];
  const sidecar = {
    add: async (_log, entry) => {
      added.push(entry);
      return refuse ? { status: 422, body: "the pinned head of size 40 isn't a checkpoint this log signed\n" } : { status: 202, body: "queued" };
    },
    publicGet: async () => ({ status: 200, body: logKey.cosign(40, Buffer.alloc(32, 1), Math.floor(Date.now() / 1000) - 5) }),
  };
  const { box } = setup(ELECTION, { sidecar });
  const { args } = signedBallot();
  await assert.rejects(box.receive(args, VOTER), (e) => e.code === "tracking-unavailable");
  // Nothing was kept: the same ballot is sent again, and received this time.
  refuse = false;
  const received = await box.receive(args, VOTER);
  assert.equal(received.vitrine.kind, "queued");
  assert.deepEqual(added.map(stage), ["received", "received"]);
});

test("a ballot the voter did not sign is refused", async () => {
  const { box } = setup();
  const { args, ballot } = signedBallot();
  const refused = (e) => e.code === "PokValidationFailed";
  await assert.rejects(box.receive({ ...args, content: JSON.stringify({ ...ballot, issue_date: "2026-11-01" }) }, VOTER), refused);
  await assert.rejects(box.receive({ ...args, content: JSON.stringify({ ...ballot, voter_ballot_signature: undefined }) }, VOTER), refused);
  await assert.rejects(box.receive({ ...args, content: "not json" }, VOTER), refused);
  await assert.rejects(box.receive({ ...args, ballot_id: "xyz" }, VOTER), (e) => e.code === "BallotIdMismatch");
  await assert.rejects(box.receive({ ...args, election_id: "other" }, VOTER), (e) => e.code === "validation-failed");
});

test("an audited ballot cannot be cast", async () => {
  const { added, box } = setup();
  const { args } = signedBallot("2026-11-02");
  const { ballot_id: key } = await box.receive(args, VOTER);
  const audit = await box.audit({ election_id: ELECTION, ballot_id: key.toLowerCase() }, VOTER);
  assert.equal(audit.status, "audited");
  assert.equal(audit.vitrine.kind, "queued");
  assert.deepEqual(added.map(stage), ["received", "audited"]);
  assert.equal((await box.audit({ election_id: ELECTION, ballot_id: key }, VOTER)).vitrine, null);
  assert.equal(added.length, 2);
  const castSignature = signCastStatement(voterSeed, ELECTION, key);
  await assert.rejects(box.cast({ election_id: ELECTION, ballot_id: key, cast_signature: castSignature }, VOTER), (e) => e.code === "PokValidationFailed");
  await assert.rejects(box.audit({ election_id: ELECTION, ballot_id: "AAAA-AAAA" }, VOTER), (e) => e.code === "NotFound");
  assert.deepEqual(box.castVotes(VOTER, {}), []);
});

test("the direct path writes received, then cast", async () => {
  const { added, rows, box } = setup();
  const { args, hash } = signedBallot("2026-11-03");
  const row = await box.insert(args, VOTER);
  assert.deepEqual(added.map(stage), ["received", "cast"]);
  assert.equal(rows.length, 1);
  assert.equal(row.ballot_id, hash);
  assert.equal(await box.insert(args, VOTER), row);
  assert.equal(added.length, 2);
});

// A cast made by Step's voting portal (Vitrine's test vectors for Step), if the Vitrine checkout is there.
const VECTORS = `${process.env.VITRINE_DIR ?? `${process.env.HOME}/vitrine`}/packages/extension/test/vectors/step/casts.json`;
test("a ballot made by Step's portal is received", { skip: !(() => { try { readFileSync(VECTORS); return true; } catch { return false; } })() }, async () => {
  const vector = JSON.parse(readFileSync(VECTORS, "utf8")).cases.find((c) => c.name === "single-2-contests-signed");
  const { variables } = JSON.parse(vector.request.body);
  const { box } = setup(variables.electionId);
  const received = await box.receive({ election_id: variables.electionId, ballot_id: variables.ballotId, content: variables.content }, VOTER);
  assert.equal(signer.verifyReceived(received), received.ballot_id);
  assert.equal(received.ballot_hash, variables.ballotId);
});

test("an audit publishes nothing, and the public locator serves an audited ballot's public part only", async () => {
  const { box } = setup();
  const { args, hash, ballot } = signedBallot("2026-11-04");
  const received = await box.receive(args, VOTER);
  const tracking = trackingOf(received);
  assert.equal(box.locatePublic(tracking).status, "not-found");
  // The portal's v41 second call with the opened ballot: the input is ignored, nothing is published.
  const answer = await box.audit({ election_id: ELECTION, ballot_id: received.ballot_id, auditable_ballot: JSON.stringify({ ...ballot, plaintext: "x" }) }, VOTER);
  assert.deepEqual(Object.keys(answer).sort(), ["ballot_id", "status", "vitrine"]);
  assert.equal(answer.status, "audited");

  for (const found of [box.locatePublic(tracking), box.locatePublic(hash), box.locate("someone-else", tracking.slice(0, 9)), box.locate(VOTER, tracking)]) {
    assert.equal(found.status, "found");
    assert.equal(found.ballot_id, tracking);
    assert.equal(found.content, null);
    const part = found.public_part;
    assert.deepEqual(Object.keys(part).sort(), ["ballot_hash", "ballot_style", "hashable_ballot", "suite", "tracking", "version", "voter_signing_pk"]);
    assert.equal(part.version, 1);
    assert.equal(part.suite, 1);
    assert.equal(part.ballot_hash, hash);
    assert.deepEqual(part.ballot_style, STYLE);
    assert.equal(part.voter_signing_pk, Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), Buffer.from(voterPk, "base64")]).toString("base64"));
    const { voter_signing_pk: _pk, voter_ballot_signature: _sig, ...hashable } = ballot;
    assert.equal(part.hashable_ballot, JSON.stringify(hashable));
    const text = JSON.stringify(part);
    assert.ok(!text.includes(ballot.voter_ballot_signature));
    assert.ok(!text.includes("plaintext"));
  }
  assert.deepEqual(box.castVotes(VOTER, {}), []);
});

test("the public locator never finds a cast ballot", async () => {
  const { box } = setup();
  const castBallot = signedBallot("2026-11-05");
  const castReceived = await box.receive(castBallot.args, VOTER);
  const castKey = castReceived.ballot_id;
  await box.cast({ election_id: ELECTION, ballot_id: castKey, cast_signature: signCastStatement(voterSeed, ELECTION, castKey) }, VOTER);
  const castTracking = trackingOf(castReceived);
  assert.equal(box.locate(VOTER, castTracking).status, "found");
  assert.equal(box.locate(VOTER, castTracking).public_part, null);
  assert.equal(box.locatePublic(castTracking).status, "not-found");
  assert.equal(box.locatePublic(castBallot.hash).status, "not-found");
});

test("one voter may have at most max_received_ballots received; a retry doesn't count", async () => {
  const { added, box } = setup(ELECTION, { maxReceived: 2 });
  const first = signedBallot("2026-12-01");
  await box.receive(first.args, VOTER);
  await box.receive(signedBallot("2026-12-02").args, VOTER);
  await assert.rejects(box.receive(signedBallot("2026-12-03").args, VOTER), (e) => e.code === "too-many-received");
  // The same ballot again is the same answer, not a new one.
  assert.equal((await box.receive(first.args, VOTER)).ballot_hash, first.hash);
  assert.equal(added.length, 2);
  // Others are not limited by this voter's ballots.
  await box.receive(signedBallot("2026-12-03").args, "voter-2");
  // Concurrent sends of different ballots can't pass the limit together.
  const { box: other } = setup(ELECTION, { maxReceived: 1 });
  const results = await Promise.allSettled([other.receive(signedBallot("2026-12-04").args, VOTER), other.receive(signedBallot("2026-12-05").args, VOTER)]);
  assert.deepEqual(results.map((r) => r.status).sort(), ["fulfilled", "rejected"]);
});

test("cast ballots don't count toward max_received_ballots, so revoting is never blocked", async () => {
  const { box } = setup(ELECTION, { maxReceived: 1 });
  await box.insert(signedBallot("2026-12-06").args, VOTER);
  await box.insert(signedBallot("2026-12-07").args, VOTER);
  await box.receive(signedBallot("2026-12-08").args, VOTER);
  await assert.rejects(box.receive(signedBallot("2026-12-09").args, VOTER), (e) => e.code === "too-many-received");
});
