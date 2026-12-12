// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The dishonest ballot box's answers fail the checks the device runs: the
// proof no longer verifies over c, or the ID is not H(c, r).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { corruptTracking, createDishonestBox } from "../lib/dishonest-box.mjs";
import { createVrf, loadBls, trackingIdV3, vrfOutput } from "../lib/vrf.mjs";
import { formatTrackingId } from "../lib/receipts.mjs";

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
const answer = { commit: V.commit_hex, vrf_proof: V.proof_hex, tracking_id: V.tracking_id.replaceAll("-", "") };

test("off leaves the answer as it is", () => {
  assert.equal(corruptTracking(answer, null, () => assert.fail("no proof")), answer);
  assert.equal(corruptTracking(null, "proof", () => assert.fail("no proof")), null);
});

test("'proof' answers a well-formed proof that doesn't verify over c", needsBls, () => {
  if (missing) assert.fail(missing);
  const vrf = createVrf(bls, hex(V.vrf.secret_key_hex));
  const bad = corruptTracking(answer, "proof", vrf.prove);
  assert.notEqual(bad.vrf_proof, answer.vrf_proof);
  assert.equal(bad.vrf_proof.length, 192);
  assert.equal(vrf.verify(hex(V.commit_hex), hex(bad.vrf_proof)), false);
  assert.equal(bad.tracking_id, answer.tracking_id);
});

test("'id' answers an ID that c and r don't give, with another short ID", () => {
  const bad = corruptTracking(answer, "id", () => assert.fail("no proof"));
  assert.equal(bad.vrf_proof, answer.vrf_proof);
  const honest = formatTrackingId(trackingIdV3(hex(V.commit_hex), vrfOutput(hex(V.proof_hex)))).replaceAll("-", "");
  assert.equal(honest, answer.tracking_id);
  assert.equal(bad.tracking_id.length, 52);
  assert.notEqual(bad.tracking_id.slice(0, 8), honest.slice(0, 8));
});

test("the switch takes proof, id or null", async () => {
  const box = createDishonestBox({ log: () => {} });
  const sent = [];
  const send = (res, code, body) => sent.push([code, body]);
  const post = (body) => box.handle({ method: "POST" }, {}, null, async () => JSON.stringify(body), send);
  await post({ mode: "id" });
  assert.equal(box.mode(), "id");
  await post({ mode: "nonsense" });
  assert.equal(sent.at(-1)[0], 400);
  assert.equal(box.mode(), "id");
  await post({ mode: null });
  assert.equal(box.mode(), null);
});
