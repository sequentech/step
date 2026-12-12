// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// Tracking ID v3 as the ballot box computes it (v43 plan, section 3; written
// from the spec): the commitment c to the ballot's public part and to a head
// of the ballots log the device verified (head0), the VRF proof over c (a
// BLS12-381 min-pk signature under the key the policy's `vrf` line seals), its
// output r, and the ID `SHA-256("vitrine/ballot-id/v3" || c || r)`. Also how
// the box reads head0 from a checkpoint note.
//
// The stand-in has no dependencies of its own: BLS12-381 comes from
// @noble/curves in a Step checkout's packages/node_modules (installed there as
// a dependency of the vendored @vitrine/verify), loaded by absolute file URL.

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const VRF_DST = "VITRINE-V01-CS01-with-BLS12381G2_XMD:SHA-256_SSWU_RO_";
export const VRF_SCHEME = "bls12-381";
export const COMMIT_V3_LABEL = "vitrine/ballot-commit/v3";
export const VRF_OUTPUT_LABEL = "vitrine/vrf-output/v1";
export const BALLOT_ID_V3_LABEL = "vitrine/ballot-id/v3";
export const SUITE = 1;
export const VRF_KEY_BYTES = 48;
export const VRF_PROOF_BYTES = 96;
/** head0 the device sends is used when at most this old (seconds). */
export const HEAD0_MAX_AGE = 600;
const SHORT_12_FROM = 1n << 20n;

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");

const sha256 = (...parts) => {
  const h = crypto.createHash("sha256");
  for (const p of parts) h.update(p);
  return h.digest();
};

const u8 = (n) => Buffer.of(n);
const u16be = (n) => {
  const b = Buffer.alloc(2);
  b.writeUInt16BE(n);
  return b;
};
const u64be = (n) => {
  const b = Buffer.alloc(8);
  b.writeBigUInt64BE(BigInt(n));
  return b;
};
const opaque8 = (b) => {
  if (b.length < 1 || b.length > 255) throw new RangeError("opaque8 takes 1 to 255 bytes");
  return Buffer.concat([u8(b.length), b]);
};
const opaque16 = (b) => {
  if (b.length > 0xffff) throw new RangeError("opaque16 takes at most 65535 bytes");
  return Buffer.concat([u16be(b.length), b]);
};

// -- Loading BLS12-381 ----------------------------------------------------------------

/** Where @noble/curves is looked for: `STEP_NODE_MODULES`, then the
 * packages/node_modules of the given Step checkouts, then of this one. */
export function nobleCandidates(stepPackages = []) {
  const dirs = [process.env.STEP_NODE_MODULES, ...stepPackages.map((p) => path.join(p, "node_modules")), path.join(REPO_ROOT, "packages", "node_modules")];
  return [...new Set(dirs.filter(Boolean).map((d) => path.resolve(d)))];
}

/** noble's `bls12_381`, from the first candidate directory that has it. */
export async function loadBls(stepPackages = []) {
  const tried = nobleCandidates(stepPackages);
  for (const dir of tried) {
    const file = path.join(dir, "@noble", "curves", "bls12-381.js");
    if (!fs.existsSync(file)) continue;
    const mod = await import(pathToFileURL(file).href);
    if (mod.bls12_381?.longSignatures) return mod.bls12_381;
  }
  throw new Error(
    `@noble/curves (with bls12_381.longSignatures) isn't installed in any of: ${tried.join(", ")}. ` +
      "Run `yarn install --frozen-lockfile` in the Step checkout's packages/ (it comes with the vendored @vitrine/verify), " +
      "or point STEP_NODE_MODULES at a node_modules that has it.",
  );
}

// -- The formula ------------------------------------------------------------------------

/** The bytes c hashes. `digest` is the 32 bytes of the ballot hash (suite 1),
 * `voterKey` the voter's key as DER (may be empty). */
export function commitV3Input({ eventId, electionId, suite = SUITE, digest, voterKey, headSize, headRoot }) {
  if (suite !== SUITE) throw new RangeError("unknown suite");
  if (digest.length !== 32) throw new RangeError("suite 1 digest is 32 bytes");
  if (headRoot.length !== 32) throw new RangeError("head root is 32 bytes");
  return Buffer.concat([
    Buffer.from(COMMIT_V3_LABEL, "ascii"),
    opaque8(Buffer.from(eventId, "utf8")),
    opaque8(Buffer.from(electionId, "utf8")),
    u8(suite),
    opaque8(Buffer.from(digest)),
    opaque16(Buffer.from(voterKey ?? [])),
    u64be(headSize),
    Buffer.from(headRoot),
  ]);
}

export const commitV3 = (input) => sha256(commitV3Input(input));

export function vrfOutput(proof) {
  if (proof.length !== VRF_PROOF_BYTES) throw new RangeError("a VRF proof is 96 bytes");
  return sha256(Buffer.from(VRF_OUTPUT_LABEL, "ascii"), proof);
}

export function trackingIdV3(c, r) {
  if (c.length !== 32 || r.length !== 32) throw new RangeError("c and r are 32 bytes");
  return sha256(Buffer.from(BALLOT_ID_V3_LABEL, "ascii"), c, r);
}

/** Characters of the short Tracking ID: 8, or 12 from 2^20 entries. */
export const shortLength = (headSize) => (BigInt(headSize) >= SHORT_12_FROM ? 12 : 8);

/** A VRF secret key file: one line of 64 lowercase hex digits (big-endian scalar). */
export function parseVrfSecretKey(text) {
  const s = String(text).trim();
  if (!/^[0-9a-f]{64}$/.test(s)) throw new Error("a VRF secret key is 64 lowercase hex digits");
  return Buffer.from(s, "hex");
}

/** The ballot box's VRF: proves and verifies over c with noble's BLS12-381. */
export function createVrf(bls, secretKey) {
  const sigs = bls.longSignatures;
  const publicKey = Buffer.from(sigs.getPublicKey(secretKey).toBytes(true));
  const prove = (c) => Buffer.from(sigs.sign(sigs.hash(c, VRF_DST), secretKey).toBytes(true));
  const verify = (key, c, proof) => {
    try {
      if (key.length !== VRF_KEY_BYTES || proof.length !== VRF_PROOF_BYTES) return false;
      const pk = bls.G1.Point.fromBytes(key);
      const sig = sigs.Signature.fromBytes(proof);
      if (pk.is0() || sig.is0()) return false;
      return sigs.verify(sig, sigs.hash(c, VRF_DST), pk);
    } catch {
      return false;
    }
  };
  return { publicKey, prove, verify: (c, proof) => verify(publicKey, c, proof), verifyWith: verify };
}

/** The VRF key file: `VITRINE_VRF_KEY_FILE` with `VITRINE_DEV_PREVIEW=1`,
 * else `file`. As Step's ballot box, the override without the flag is an
 * error (there every VRF key read fails), not a silent fallback. */
export function vrfKeyPath(file, env = process.env) {
  const override = env.VITRINE_VRF_KEY_FILE;
  if (!override) return file;
  if (env.VITRINE_DEV_PREVIEW !== "1") throw new Error("VITRINE_VRF_KEY_FILE is honoured only with VITRINE_DEV_PREVIEW=1 (as in Step's ballot box); set both");
  return override;
}

/** Reads the ballot box's VRF key (see `vrfKeyPath`) and checks it is the one
 * the policy seals for the log. */
export function readVrf(bls, file, policyKey) {
  const where = vrfKeyPath(file);
  if (!fs.existsSync(where)) throw new Error(`no VRF secret key at ${where} (vitrine-log keygen-vrf writes it; VITRINE_VRF_KEY_FILE overrides the path)`);
  const vrf = createVrf(bls, parseVrfSecretKey(fs.readFileSync(where, "utf8")));
  if (policyKey && !vrf.publicKey.equals(policyKey)) throw new Error(`the VRF key at ${where} isn't the one the policy's vrf line seals`);
  return { ...vrf, file: where };
}

// -- head0 --------------------------------------------------------------------------------

/** The message head0's log-time cosignature signs. */
export const headCosignatureMessage = (origin, size, root, time) =>
  Buffer.from(`cosignature/v1\ntime ${BigInt(time)}\n${origin}\n${BigInt(size)}\n${Buffer.from(root).toString("base64")}\n`, "utf8");

/** A note verifier key `name+hexid+base64(type || key)`. */
function parseVkey(vkey) {
  // The base64 may itself hold `+`: only the first two are separators.
  const [name, id, ...rest] = String(vkey).split("+");
  const raw = Buffer.from(rest.join("+"), "base64");
  return { name, id: Buffer.from(id ?? "", "hex"), type: raw[0], key: raw.subarray(1) };
}

const SPKI_ED25519_PREFIX = Buffer.from("302a300506032b6570032100", "hex");
function ed25519Verify(raw, message, signature) {
  try {
    const key = crypto.createPublicKey({ key: Buffer.concat([SPKI_ED25519_PREFIX, raw]), format: "der", type: "spki" });
    return crypto.verify(null, message, key, signature);
  } catch {
    return false;
  }
}

/** head0 from a checkpoint note of the log `{origin, vkey, logTime}`: the log's
 * signature and its dated log-time cosignature must verify. Returns
 * `{size, root, time, sig, logSig}` (bigints and Buffers: `sig` the 64-byte
 * log-time cosignature, `logSig` the log's own 64-byte signature of the
 * checkpoint body), or undefined. */
export function head0FromNote(note, log) {
  try {
    const text = String(note);
    const split = text.indexOf("\n\n");
    if (split < 0) return undefined;
    const body = text.slice(0, split + 1);
    const lines = body.split("\n");
    const [origin, sizeText, rootText] = lines;
    if (origin !== log.origin || !/^(0|[1-9][0-9]*)$/.test(sizeText ?? "")) return undefined;
    const root = Buffer.from(rootText ?? "", "base64");
    if (root.length !== 32 || root.toString("base64") !== rootText) return undefined;
    const size = BigInt(sizeText);
    const signer = parseVkey(log.vkey);
    const timer = parseVkey(log.logTime);
    let logSig;
    let head;
    for (const line of text.slice(split + 2).split("\n")) {
      if (!line.startsWith("— ")) continue;
      const [name, b64] = line.slice(2).split(" ");
      const sig = Buffer.from(b64 ?? "", "base64");
      if (signer.type === 0x01 && name === signer.name && sig.length === 68 && sig.subarray(0, 4).equals(signer.id)) {
        if (!logSig && ed25519Verify(signer.key, Buffer.from(body, "utf8"), sig.subarray(4))) logSig = Buffer.from(sig.subarray(4));
      } else if (timer.type === 0x04 && name === timer.name && sig.length === 76 && sig.subarray(0, 4).equals(timer.id)) {
        const time = sig.readBigUInt64BE(4);
        const cosig = sig.subarray(12);
        // The cosignature covers the checkpoint's three lines (no extension lines here).
        if (time > 0n && ed25519Verify(timer.key, headCosignatureMessage(origin, size, root, time), cosig)) head = { size, root, time, sig: Buffer.from(cosig) };
      }
    }
    return logSig && head ? { ...head, logSig } : undefined;
  } catch {
    return undefined;
  }
}

/** How far ahead of the ballot box's clock the log's may be (seconds). */
export const HEAD0_SKEW = 60;

/** As Step's `head_accepted_at`: when the box accepts a ballot committed to
 * `head` at `now` (seconds): `now`, or head0's time when the log's clock is
 * ahead by at most HEAD0_SKEW; undefined when head0 is not fresh. Fresh: at
 * most HEAD0_MAX_AGE old, or the frozen head of a quiet period that started at
 * `quietStart` (at or before head time + HEAD0_MAX_AGE, and not after the
 * ballot is accepted). Returns a bigint. */
export function head0AcceptedAt(head, now, quietStart) {
  if (head === undefined) return undefined;
  const at = BigInt(now);
  if (head.time > at + BigInt(HEAD0_SKEW)) return undefined;
  const accepted = at > head.time ? at : head.time;
  const fresh = accepted - head.time <= BigInt(HEAD0_MAX_AGE);
  const frozen = quietStart !== undefined && quietStart !== null && BigInt(quietStart) <= head.time + BigInt(HEAD0_MAX_AGE) && accepted >= BigInt(quietStart);
  return fresh || frozen ? accepted : undefined;
}

/** Whether head0 sent at `now` (seconds) is fresh enough to use (no quiet period). */
export const head0Fresh = (head, now) => head0AcceptedAt(head, now) !== undefined;
