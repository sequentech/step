// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// ML-DSA-44 (FIPS 204) for the stand-in, as Vitrine format v2 uses it (and
// Step's electoral-log, src/vitrine/{mldsa,note,head}.rs): note keys of
// Vitrine's type T (signature context "vitrine/note/v1") and C2SP `0x06`
// checkpoint cosignatures (empty context, a `subtree/v1` message).
//
// The stand-in has no dependencies of its own: ML-DSA comes from
// @noble/post-quantum (MIT) in a Step checkout's packages/node_modules
// (installed there as a dependency of the vendored @vitrine/verify), found
// the way lib/vrf.mjs finds @noble/curves.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");

/** As lib/vrf.mjs `nobleCandidates` (not imported: vrf.mjs imports this module). */
const nobleCandidates = (stepPackages = []) =>
  [process.env.STEP_NODE_MODULES, ...stepPackages.map((p) => path.join(p, "node_modules")), path.join(REPO_ROOT, "packages", "node_modules")]
    .filter(Boolean)
    .map((d) => path.resolve(d));

export const PK_BYTES = 1312;
export const SIG_BYTES = 2420;
export const SEED_BYTES = 32;
export const ALG_COSIGNATURE = 0x06;
/** Vitrine's note type T: 0xff then the name. */
export const NOTE_TYPE = Buffer.concat([Buffer.of(0xff), Buffer.from("vitrine/ml-dsa-44-note/v1", "ascii")]);
export const NOTE_CTX = Buffer.from("vitrine/note/v1", "ascii");
export const COSIG_CTX = Buffer.alloc(0);
const SUBTREE_LABEL = Buffer.from("subtree/v1\n\0", "binary");

let noble;
const tried = [];

async function tryLoad(dirs) {
  for (const dir of dirs) {
    if (noble) return noble;
    tried.push(dir);
    const file = path.join(dir, "@noble", "post-quantum", "ml-dsa.js");
    if (!fs.existsSync(file)) continue;
    const mod = await import(pathToFileURL(file).href);
    if (mod.ml_dsa44) noble = mod.ml_dsa44;
  }
  return noble;
}

// At import: STEP_NODE_MODULES, this checkout's packages/node_modules and the
// default `--step` checkout's; `loadMlDsa` adds the `--step` one.
await tryLoad([...nobleCandidates(), path.join(os.homedir(), "step-vitrine", "packages", "node_modules")]);

/** Loads ML-DSA-44 from the given Step packages directories if not loaded yet. */
export async function loadMlDsa(stepPackages = []) {
  if (await tryLoad(nobleCandidates(stepPackages))) return noble;
  throw new Error(missing());
}

const missing = () =>
  `@noble/post-quantum (ML-DSA-44) isn't installed in any of: ${[...new Set(tried)].join(", ")}. ` +
  "Run `yarn install --frozen-lockfile` in the Step checkout's packages/ (it comes with the vendored @vitrine/verify), " +
  "or point STEP_NODE_MODULES at a node_modules that has it.";

export function mldsa() {
  if (!noble) throw new Error(missing());
  return noble;
}

/** An ML-DSA-44 key pair from its 32-byte seed. Signing is deterministic:
 * the stand-in is a preview, and its vectors compare bytes. */
export function keyFromSeed(seed) {
  if (seed.length !== SEED_BYTES) throw new Error("an ML-DSA-44 seed has 32 bytes");
  const { publicKey, secretKey } = mldsa().keygen(Uint8Array.from(seed));
  return {
    publicKey: Buffer.from(publicKey),
    sign: (message, context) => Buffer.from(mldsa().sign(Uint8Array.from(message), secretKey, { context: Uint8Array.from(context), extraEntropy: false })),
  };
}

export function verify(publicKey, message, context, signature) {
  try {
    if (publicKey.length !== PK_BYTES || signature.length !== SIG_BYTES) return false;
    return mldsa().verify(Uint8Array.from(signature), Uint8Array.from(message), Uint8Array.from(publicKey), { context: Uint8Array.from(context) });
  } catch {
    return false;
  }
}

/** The message a C2SP checkpoint cosignature of `cosigner` signs. */
export function cosignatureMessage(cosigner, time, origin, size, root) {
  const name = (s) => {
    const b = Buffer.from(s, "utf8");
    if (b.length < 1 || b.length > 255) throw new RangeError("names have 1 to 255 bytes");
    return Buffer.concat([Buffer.of(b.length), b]);
  };
  const u64 = (n) => {
    const b = Buffer.alloc(8);
    b.writeBigUInt64BE(BigInt(n));
    return b;
  };
  if (root.length !== 32) throw new RangeError("a root has 32 bytes");
  return Buffer.concat([SUBTREE_LABEL, name(cosigner), u64(time), name(origin), u64(0), u64(size), Buffer.from(root)]);
}
