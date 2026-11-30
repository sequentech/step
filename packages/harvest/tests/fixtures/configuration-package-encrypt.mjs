// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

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
if (transfer.length > 7000 || transfer.includes(password))
  throw new Error("invalid test transfer");
process.stdout.write(transfer);
