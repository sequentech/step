// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Tracking ID v3 (v43 plan, section 3) in the stand-in's ballot box:
//   node --test scripts/vitrine-preview/test/
// BLS12-381 comes from @noble/curves in a Step checkout's packages/node_modules
// (STEP_NODE_MODULES points elsewhere). Without it these tests FAIL, saying
// where it was looked for; VITRINE_PREVIEW_SKIP_BLS=1 skips them instead.
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { readFileSync } from "node:fs";
import test from "node:test";
import { createBallotBox } from "../lib/ballot-box.mjs";
import { createBallotBox as createSigner, formatTrackingId, hashableBallotBytes, shortTrackingId, signCastStatement } from "../lib/receipts.mjs";
import { ELECTION_TAG_V2, decodeEntry, electionEntry, leafHash } from "../lib/vitrine.mjs";
import { quietStart, vrfKeyOf } from "../lib/stack.mjs";
import { commitV3, commitV3Input, createVrf, vrfKeyPath, head0FromNote, headCosignatureMessage, loadBls, shortLength, trackingIdV3, vrfOutput } from "../lib/vrf.mjs";

const V = JSON.parse(readFileSync(new URL("./vectors-v43.json", import.meta.url), "utf8"));
const hex = (s) => Buffer.from(s, "hex");

let bls;
let missing;
try {
  bls = await loadBls();
} catch (e) {
  missing = e.message;
}
const needsBls = missing && process.env.VITRINE_PREVIEW_SKIP_BLS === "1" ? { skip: `no BLS12-381: ${missing}` } : {};

test("BLS12-381 (@noble/curves) is installed", () => {
  if (missing && !needsBls.skip) assert.fail(`no BLS12-381: ${missing} (VITRINE_PREVIEW_SKIP_BLS=1 skips the tests that need it)`);
});

// -- The vectors ------------------------------------------------------------------------

const inputs = {
  eventId: V.inputs.event_id,
  electionId: V.inputs.election_id,
  suite: V.inputs.suite,
  digest: hex(V.inputs.public_digest_hex),
  voterKey: Buffer.from(V.inputs.voter_key_der_b64, "base64"),
  headSize: BigInt(V.inputs.head_size),
  headRoot: hex(V.inputs.head_root_hex),
};

test("c, r and the ID reproduce the v43 vectors", () => {
  assert.equal(commitV3Input(inputs).toString("hex"), V.commit_input_hex);
  const c = commitV3(inputs);
  assert.equal(c.toString("hex"), V.commit_hex);
  const proof = hex(V.proof_hex);
  assert.equal(vrfOutput(proof).toString("hex"), V.r_hex);
  const id = trackingIdV3(c, vrfOutput(proof));
  assert.equal(id.toString("hex"), V.id_hex);
  assert.equal(formatTrackingId(id), V.tracking_id);
  assert.equal(shortTrackingId(formatTrackingId(id)), V.short_8);
  assert.equal(shortLength(1234n), 8);
  assert.equal(shortLength(1n << 20n), 12);
  assert.equal(formatTrackingId(id).slice(0, 14), V.short_12);
});

test("the VRF proof reproduces the vectors with the DST", needsBls, () => {
  const vrf = createVrf(bls, hex(V.vrf.secret_key_hex));
  assert.equal(vrf.publicKey.toString("hex"), V.vrf.public_key_hex);
  assert.equal(`vrf ballots bls12-381 ${vrf.publicKey.toString("base64")}`, V.policy_line);
  const c = hex(V.commit_hex);
  assert.equal(vrf.prove(c).toString("hex"), V.proof_hex);
  assert.equal(vrf.verify(c, hex(V.proof_hex)), true);
  assert.equal(vrf.verify(hex(V.r_hex), hex(V.proof_hex)), false);
  const other = createVrf(bls, crypto.createHash("sha256").update("other").digest());
  assert.equal(other.verify(c, hex(V.proof_hex)), V.wrong_key_verifies);
});

test("the received and cast ballots/v2 entries reproduce the vectors", () => {
  const common = { eventId: V.inputs.event_id, electionId: V.inputs.election_id, ballotId: V.id_hex, version: 2 };
  const tail = {
    suite: 1,
    commit: hex(V.commit_hex),
    headSize: BigInt(V.inputs.head_size),
    headRoot: hex(V.inputs.head_root_hex),
    headTime: BigInt(V.inputs.head_time),
    headSig: hex(V.head_sig_hex),
    vrfProof: hex(V.proof_hex),
    headLogSig: hex(V.head_log_sig_hex),
  };
  const received = electionEntry({ ...common, stage: "received", acceptedAt: 1793001705, tail });
  assert.equal(received.toString("hex"), V.received_entry_hex);
  assert.equal(leafHash(received).toString("hex"), V.received_leaf_hex);
  const cast = electionEntry({ ...common, stage: "cast", acceptedAt: 1793001710 });
  assert.equal(cast.toString("hex"), V.cast_entry_hex);
  assert.equal(leafHash(cast).toString("hex"), V.cast_leaf_hex);
  assert.equal(decodeEntry(received).tag, ELECTION_TAG_V2);
  assert.throws(() => electionEntry({ ...common, stage: "received", acceptedAt: 1 }));
  assert.throws(() => electionEntry({ ...common, stage: "audited", acceptedAt: 1, tail }));
});

test("head0's log signature and log-time cosignature match the vectors", () => {
  const logKey = crypto.createPublicKey({ key: Buffer.concat([hex("302a300506032b6570032100"), hex(V.inputs.log_vkey_raw_hex)]), format: "der", type: "spki" });
  assert.equal(crypto.verify(null, Buffer.from(V.head_body), logKey, hex(V.head_log_sig_hex)), true);
  const msg = headCosignatureMessage(V.inputs.origin, 1234n, hex(V.inputs.head_root_hex), 1793001700n);
  assert.equal(msg.toString("utf8"), V.head_cosignature_message);
  const key = crypto.createPublicKey({ key: Buffer.concat([hex("302a300506032b6570032100"), hex(V.inputs.log_time_vkey_raw_hex)]), format: "der", type: "spki" });
  assert.equal(crypto.verify(null, msg, key, hex(V.head_sig_hex)), true);
});

// -- A log that signs checkpoints ----------------------------------------------------------

const ORIGIN = "example.org/ballots";

function noteKey(type) {
  const { privateKey, publicKey } = crypto.generateKeyPairSync("ed25519");
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(12);
  const id = crypto.createHash("sha256").update(Buffer.concat([Buffer.from(`${ORIGIN}\n`), Buffer.of(type), raw])).digest().subarray(0, 4);
  return { privateKey, id, raw, vkey: `${ORIGIN}+${id.toString("hex")}+${Buffer.concat([Buffer.of(type), raw]).toString("base64")}` };
}
const logKey = noteKey(0x01);
const logTimeKey = noteKey(0x04);
const LOG = { origin: ORIGIN, vkey: logKey.vkey, logTime: logTimeKey.vkey };

/** A checkpoint note of the log, signed by its key and dated by its log-time key. */
function checkpoint(size, root, time, { timeKey = logTimeKey, signer = logKey } = {}) {
  const text = `${ORIGIN}\n${size}\n${root.toString("base64")}\n`;
  const sig = crypto.sign(null, Buffer.from(text), signer.privateKey);
  const ts = Buffer.alloc(8);
  ts.writeBigUInt64BE(BigInt(time));
  const cosig = crypto.sign(null, headCosignatureMessage(ORIGIN, size, root, time), timeKey.privateKey);
  return `${text}\n— ${ORIGIN} ${Buffer.concat([signer.id, sig]).toString("base64")}\n— ${ORIGIN} ${Buffer.concat([timeKey.id, ts, cosig]).toString("base64")}\n`;
}

test("head0 is read from a checkpoint the log signed and dated", () => {
  const root = crypto.randomBytes(32);
  const head = head0FromNote(checkpoint(7, root, 1793001700), LOG);
  assert.equal(head.size, 7n);
  assert.ok(head.root.equals(root));
  assert.equal(head.time, 1793001700n);
  assert.equal(head.sig.length, 64);
  assert.equal(head.logSig.length, 64);
  assert.equal(head0FromNote(checkpoint(7, root, 1793001700, { signer: noteKey(0x01) }), LOG), undefined);
  assert.equal(head0FromNote(checkpoint(7, root, 1793001700, { timeKey: noteKey(0x04) }), LOG), undefined);
  assert.equal(head0FromNote(checkpoint(7, root, 1793001700).replace("\n7\n", "\n8\n"), LOG), undefined);
  assert.equal(head0FromNote("not a note", LOG), undefined);
});

// -- The ballot box ----------------------------------------------------------------------

const VOTER = "voter-1";
const EVENT = "6f1d2c3b-4a59-4e87-9d10-2b3c4d5e6f70";
const ELECTION = "0a1b2c3d-4e5f-4061-8273-8495a6b7c8d9";
const signer = createSigner(Buffer.alloc(32, 7));
const PKCS8 = Buffer.from("302e020100300506032b657004220420", "hex");
const voterSeed = Buffer.alloc(32, 9);
const voterKey = crypto.createPrivateKey({ key: Buffer.concat([PKCS8, voterSeed]), format: "der", type: "pkcs8" });
const voterSpki = crypto.createPublicKey(voterKey).export({ format: "der", type: "spki" });
const voterPk = voterSpki.subarray(12).toString("base64");

const field = (part) => {
  const bytes = Buffer.isBuffer(part) ? part : Buffer.from(part, "utf8");
  const length = Buffer.alloc(8);
  length.writeBigUInt64LE(BigInt(bytes.length));
  return Buffer.concat([length, bytes]);
};

function signedBallot(issueDate) {
  const hashable = { version: 3, issue_date: issueDate, contests: ["Y29udGVzdA"], config: "style", ballot_style_hash: "abc" };
  const hash = crypto.createHash("sha256").update(JSON.stringify(hashable)).digest("hex");
  const message = Buffer.concat([field(hash), field(ELECTION), field(hashableBallotBytes(hashable))]);
  const signature = crypto.sign(null, message, voterKey).toString("base64");
  const ballot = { ...hashable, voter_signing_pk: voterPk, voter_ballot_signature: signature };
  return { hash, ballot, args: { election_id: ELECTION, ballot_id: hash, content: JSON.stringify(ballot) } };
}

const NOW = 1793001800;

function setup({ latest, quietStart, maxReceived, receivedWindow, clock = { now: NOW * 1000 } } = {}) {
  const vrf = createVrf(bls, hex(V.vrf.secret_key_hex));
  const added = [];
  const logRoot = crypto.randomBytes(32);
  const box = createBallotBox({
    live: { eventId: EVENT, quietStart, ballots: { origin: ORIGIN, vkey: logKey.vkey, logTime: logTimeKey.vkey, url: "http://log/" } },
    sidecar: {
      add: async (_log, entry) => {
        added.push(entry);
        return { status: 202, body: "queued" };
      },
      publicGet: async (_log, route) => {
        assert.equal(route, "checkpoint");
        const note = latest === undefined ? checkpoint(40, logRoot, NOW - 5) : latest;
        return note ? { status: 200, body: note } : { status: 503, body: "" };
      },
    },
    electionId: ELECTION,
    ids: { tenantId: "tenant-1", areaId: "area-1", voterId: VOTER },
    box: signer,
    rows: [],
    log: () => undefined,
    vrf,
    ballotStyle: () => ({ id: "style" }),
    now: () => clock.now,
    ...(maxReceived ? { maxReceived } : {}),
    ...(receivedWindow ? { receivedWindow } : {}),
  });
  return { box, added, vrf, logRoot };
}

/** What the device checks before it shows the code: its own c over head0, the proof, the ID. */
function deviceCheck(vrf, hash, t) {
  const c = commitV3({ eventId: EVENT, electionId: ELECTION, suite: 1, digest: hex(hash), voterKey: voterSpki, headSize: BigInt(t.head_size), headRoot: hex(t.head_root) });
  assert.equal(t.commit, c.toString("hex"));
  assert.equal(vrf.verify(c, hex(t.vrf_proof)), true);
  const id = trackingIdV3(c, vrfOutput(hex(t.vrf_proof)));
  assert.equal(t.tracking_id, formatTrackingId(id).replaceAll("-", ""));
  assert.equal(t.tracking_id.length, 52);
  const pk = crypto.createPublicKey({ key: Buffer.concat([hex("302a300506032b6570032100"), logTimeKey.raw]), format: "der", type: "spki" });
  assert.equal(crypto.verify(null, headCosignatureMessage(ORIGIN, BigInt(t.head_size), hex(t.head_root), BigInt(t.head_time)), pk, Buffer.from(t.head_sig, "base64")), true);
  const lk = crypto.createPublicKey({ key: Buffer.concat([hex("302a300506032b6570032100"), logKey.raw]), format: "der", type: "spki" });
  assert.equal(crypto.verify(null, Buffer.from(`${ORIGIN}\n${t.head_size}\n${hex(t.head_root).toString("base64")}\n`), lk, Buffer.from(t.head_log_sig, "base64")), true);
  return id;
}

test("receive answers a tracking the device can check, over the head0 it sent", needsBls, async () => {
  const { box, added, vrf } = setup();
  const sentRoot = crypto.randomBytes(32);
  const { args, hash } = signedBallot("2026-12-01");
  const received = await box.receive({ ...args, head0: checkpoint(33, sentRoot, NOW - 60) }, VOTER);
  const t = received.tracking;
  assert.deepEqual(Object.keys(t).sort(), ["commit", "head_log_sig", "head_root", "head_sig", "head_size", "head_time", "short_len", "suite", "tracking_id", "vrf_proof"]);
  assert.equal(t.suite, 1);
  assert.equal(t.head_size, "33");
  assert.equal(t.head_root, sentRoot.toString("hex"));
  assert.equal(t.head_time, String(NOW - 60));
  assert.equal(t.short_len, 8);
  const id = deviceCheck(vrf, hash, t);

  // The received entry: ballots/v2, the ID, and c, head0 and the proof in its tail.
  assert.equal(added.length, 1);
  const { tag, fields } = decodeEntry(added[0]);
  assert.equal(tag, ELECTION_TAG_V2);
  assert.equal(fields.length, 13);
  assert.equal(fields[2].toString(), "received");
  assert.ok(fields[3].equals(id));
  assert.equal(fields[5].readBigUInt64BE(), 1n);
  assert.equal(fields[6].toString("hex"), t.commit);
  assert.equal(fields[7].readBigUInt64BE(), 33n);
  assert.ok(fields[8].equals(sentRoot));
  assert.equal(fields[9].readBigUInt64BE(), BigInt(NOW - 60));
  assert.equal(fields[10].toString("base64"), t.head_sig);
  assert.equal(fields[11].toString("hex"), t.vrf_proof);
  assert.equal(fields[12].toString("base64"), t.head_log_sig);

  // A retry, whatever head0 it sends, is the same answer and writes nothing.
  const again = await box.receive({ ...args, head0: checkpoint(39, crypto.randomBytes(32), NOW - 1) }, VOTER);
  assert.deepEqual(again, received);
  assert.equal(added.length, 1);

  // Cast: the same ID, the tail empty.
  const key = received.ballot_id;
  await box.cast({ election_id: ELECTION, ballot_id: key, cast_signature: signCastStatement(voterSeed, ELECTION, key) }, VOTER);
  const cast = decodeEntry(added[1]);
  assert.equal(cast.fields[2].toString(), "cast");
  assert.ok(cast.fields[3].equals(id));
  assert.deepEqual(cast.fields.slice(5).map((f) => f.length), [0, 0, 0, 0, 0, 0, 0, 0]);
  const own = box.ownBallots(VOTER, {}).payload.ballots;
  assert.deepEqual(own.map((b) => b.tracking_id), [formatTrackingId(id)]);
  assert.equal(box.locate(VOTER, formatTrackingId(id).slice(0, 9)).status, "found");
});

test("a stale, future, foreign or missing head0 is replaced by the log's latest checkpoint", needsBls, async () => {
  const { box, vrf, logRoot } = setup();
  const sent = [
    checkpoint(33, crypto.randomBytes(32), NOW - 601),
    checkpoint(33, crypto.randomBytes(32), NOW + 61),
    checkpoint(33, crypto.randomBytes(32), NOW - 1, { signer: noteKey(0x01) }),
    "garbage",
    undefined,
  ];
  for (const [i, head0] of sent.entries()) {
    const { args, hash } = signedBallot(`2026-12-1${i}`);
    const { tracking } = await box.receive({ ...args, head0 }, VOTER);
    assert.equal(tracking.head_size, "40");
    assert.equal(tracking.head_root, logRoot.toString("hex"));
    deviceCheck(vrf, hash, tracking);
  }
});

test("as Step, head0 up to 60 s ahead is used and the receipt is dated at head0's time", needsBls, async () => {
  const { box, added, vrf } = setup();
  const root = crypto.randomBytes(32);
  const { args, hash } = signedBallot("2026-12-30");
  const received = await box.receive({ ...args, head0: checkpoint(35, root, NOW + 60) }, VOTER);
  assert.equal(received.tracking.head_size, "35");
  assert.equal(received.tracking.head_time, String(NOW + 60));
  deviceCheck(vrf, hash, received.tracking);
  assert.equal(Date.parse(received.received_at) / 1000, NOW + 60);
  const { fields } = decodeEntry(added[0]);
  assert.equal(fields[4].readBigUInt64BE(), BigInt(NOW + 60));
});

test("as Step, in a started quiet period the frozen head is fresh however old", needsBls, async () => {
  const quietStart = NOW - 3000;
  const frozen = checkpoint(30, crypto.randomBytes(32), quietStart - 100);
  const { box, vrf } = setup({ quietStart, latest: frozen });
  const { args, hash } = signedBallot("2026-12-31");
  const { tracking } = await box.receive({ ...args, head0: frozen }, VOTER);
  assert.equal(tracking.head_size, "30");
  deviceCheck(vrf, hash, tracking);
  // A head older than the quiet period's start by more than 600 s is not frozen.
  const stale = checkpoint(30, crypto.randomBytes(32), quietStart - 601);
  const { box: other } = setup({ quietStart, latest: stale });
  await assert.rejects(other.receive({ ...signedBallot("2027-01-01").args, head0: stale }, VOTER), (e) => e.code === "tracking-unavailable");
  // Before the quiet period starts an old head is stale, and so is the log's latest.
  const { box: early } = setup({ quietStart: NOW + 100, latest: frozen });
  await assert.rejects(early.receive({ ...signedBallot("2027-01-02").args, head0: frozen }, VOTER), (e) => e.code === "tracking-unavailable");
});

test("the received limit is a rolling window of ballots not cast", needsBls, async () => {
  const clock = { now: NOW * 1000 };
  const { box } = setup({ maxReceived: 2, receivedWindow: 3600, clock });
  await box.receive(signedBallot("2027-02-01").args, VOTER);
  await box.receive(signedBallot("2027-02-02").args, VOTER);
  await assert.rejects(box.receive(signedBallot("2027-02-03").args, VOTER), (e) => e.code === "too-many-received" && e.message.includes("try again later"));
  // A vote cast with no receipt is never limited.
  await box.insert(signedBallot("2027-02-04").args, VOTER);
  // An hour later the two are out of the window: the voter may prepare again.
  clock.now += 3601 * 1000;
  const head0 = checkpoint(41, crypto.randomBytes(32), NOW + 3600);
  await box.receive({ ...signedBallot("2027-02-03").args, head0 }, VOTER);
  await box.receive({ ...signedBallot("2027-02-05").args, head0 }, VOTER);
  await assert.rejects(box.receive({ ...signedBallot("2027-02-06").args, head0 }, VOTER), (e) => e.code === "too-many-received");
});

test("with no head at all the ballot is refused tracking-unavailable and nothing is stored", needsBls, async () => {
  const { box, added } = setup({ latest: null });
  const { args } = signedBallot("2026-12-20");
  for (let i = 0; i < 2; i++) await assert.rejects(box.receive(args, VOTER), (e) => e.code === "tracking-unavailable");
  await assert.rejects(box.insert(args, VOTER), (e) => e.code === "tracking-unavailable");
  assert.equal(added.length, 0);
  assert.equal(box.stats().received, 0);
});

test("insert_cast_vote answers the Tracking ID v3 the device checks", needsBls, async () => {
  const { box, vrf } = setup();
  const { args, hash } = signedBallot("2026-12-22");
  const row = await box.insert(args, VOTER);
  assert.equal(row.tracking.head_size, "40");
  deviceCheck(vrf, hash, row.tracking);
  assert.deepEqual((await box.receive(args, VOTER)).tracking, row.tracking);
});

test("an audited v3 ballot is found by its v3 ID, as its public part with its tracking", needsBls, async () => {
  const { box, added } = setup();
  const { args, hash } = signedBallot("2026-12-21");
  const received = await box.receive(args, VOTER);
  const audit = await box.audit({ election_id: ELECTION, ballot_id: received.ballot_id }, VOTER);
  assert.equal(audit.status, "audited");
  assert.equal(audit.publication, undefined);
  const audited = decodeEntry(added[1]);
  assert.equal(audited.fields[2].toString(), "audited");
  assert.deepEqual(audited.fields.slice(5).map((f) => f.length), [0, 0, 0, 0, 0, 0, 0, 0]);
  const full = formatTrackingId(audited.fields[3]);
  assert.equal(full.replaceAll("-", ""), received.tracking.tracking_id);
  const found = box.locatePublic(full.slice(0, 9));
  assert.equal(found.status, "found");
  assert.equal(found.ballot_id, full);
  assert.equal(found.content, null);
  assert.deepEqual(found.public_part.tracking, received.tracking);
  assert.equal(found.public_part.ballot_hash, hash);
  assert.equal(found.public_part.voter_signing_pk, voterSpki.toString("base64"));
});

test("the policy's vrf line gives the ballots log's 48-byte key", () => {
  const lines = new Map([["vrf", [V.policy_line.split(" ").slice(1)]]]);
  assert.equal(vrfKeyOf(lines, "ballots").toString("hex"), V.vrf.public_key_hex);
  assert.equal(vrfKeyOf(lines, "events"), undefined);
  assert.throws(() => vrfKeyOf(new Map([["vrf", [["ballots", "ecvrf", V.vrf.public_key_b64]]]]), "ballots"));
  assert.throws(() => vrfKeyOf(new Map([["vrf", [["ballots", "bls12-381", "AAAA"]]]]), "ballots"));
});

test("VITRINE_VRF_KEY_FILE is honoured only with VITRINE_DEV_PREVIEW=1, as in Step's ballot box", () => {
  assert.equal(vrfKeyPath("/state/ballots.vrf.key", {}), "/state/ballots.vrf.key");
  assert.equal(vrfKeyPath("/state/ballots.vrf.key", { VITRINE_VRF_KEY_FILE: "/k", VITRINE_DEV_PREVIEW: "1" }), "/k");
  assert.throws(() => vrfKeyPath("/state/ballots.vrf.key", { VITRINE_VRF_KEY_FILE: "/k" }), /VITRINE_DEV_PREVIEW=1/);
});

test("the quiet period starts at opens under strict on, else at closes - quiet, as Step reads the policy", () => {
  const lines = (pairs) => new Map(pairs.map(([k, v]) => [k, [[v]]]));
  assert.equal(quietStart(lines([["opens", "100"], ["closes", "5000"], ["quiet", "3600"]])), 1400);
  assert.equal(quietStart(lines([["opens", "100"], ["closes", "5000"], ["quiet", "3600"], ["strict", "on"]])), 100);
  assert.equal(quietStart(lines([["opens", "100"], ["closes", "5000"], ["quiet", "0"]])), undefined);
  assert.equal(quietStart(lines([["opens", "100"], ["closes", "5000"]])), undefined);
});
