// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { sealPackageTransfer } from "../../../admin-portal/src/services/SignedDeliveryWorkerClient.ts";

const recipient = JSON.parse(readFileSync(0, "utf8"));
const password = "é" + "\0".repeat(1022);
const transfer = await sealPackageTransfer(
  recipient,
  recipient.kid,
  password,
  "ab".repeat(32),
);
assert.ok(transfer.length <= 7000);
const parts = transfer.split(".");
assert.equal(parts.length, 5);
const [encodedHeader, encryptedKey, iv, ciphertext, tag] = parts;
assert.equal(encryptedKey, "");
assert.ok(ciphertext.length > 0);
assert.equal(Buffer.from(iv, "base64url").length, 12);
assert.equal(Buffer.from(tag, "base64url").length, 16);
const { epk, ...header } = JSON.parse(
  Buffer.from(encodedHeader, "base64url").toString("utf8"),
);
assert.deepEqual(header, {
  typ: "sequent-configuration-package-unlock+jwe",
  alg: "ECDH-ES",
  enc: "A256GCM",
  kid: recipient.kid,
});
assert.deepEqual(Object.keys(epk).sort(), ["crv", "kty", "x", "y"]);
assert.equal(epk.kty, "EC");
assert.equal(epk.crv, "P-256");
assert.match(epk.x, /^[A-Za-z0-9_-]{43}$/);
assert.match(epk.y, /^[A-Za-z0-9_-]{43}$/);
process.stdout.write(transfer);
