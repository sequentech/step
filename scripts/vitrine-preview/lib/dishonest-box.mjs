// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// A ballot box that lies about the Tracking ID v3 (v43), to show that the
// voter's device refuses the answer: with the switch on, `receive_ballot`
// answers a `tracking` object whose VRF proof is the box's
// signature of another message ("proof") or whose Tracking ID is not the one c
// and r give ("id"). The log is written as an honest box writes it; only the
// answer the device checks is changed. Previews only.
import crypto from "node:crypto";

export const DISHONEST_BOX_MODES = ["proof", "id"];

/** The Crockford alphabet the 52-character Tracking ID uses. */
const CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/** The answer with its proof or ID changed as `mode` says; `prove(message)`
 * signs with the box's VRF key, so the wrong proof is a well-formed one. */
export function corruptTracking(answer, mode, prove) {
  if (!answer || !mode) return answer;
  if (mode === "proof") {
    const other = crypto.createHash("sha256").update("dishonest-box/other-message").update(Buffer.from(answer.commit, "hex")).digest();
    return { ...answer, vrf_proof: Buffer.from(prove(other)).toString("hex") };
  }
  if (mode === "id") {
    // Change the first character, which every short ID shows.
    const id = answer.tracking_id;
    const first = CROCKFORD[(CROCKFORD.indexOf(id[0]) + 1) % CROCKFORD.length];
    return { ...answer, tracking_id: `${first}${id.slice(1)}` };
  }
  return answer;
}

export function createDishonestBox({ log }) {
  let mode = null;
  const status = () => ({ mode, what: mode === "proof" ? "the ballot box answers a VRF proof of another message" : mode === "id" ? "the ballot box answers a Tracking ID that c and r don't give" : "off" });
  return {
    mode: () => mode,
    status,
    async handle(req, res, url, readBody, send) {
      if (req.method === "POST") {
        const body = JSON.parse((await readBody(req)) || "{}");
        const wanted = body.mode ?? (body.on === true ? "proof" : null);
        if (wanted !== null && !DISHONEST_BOX_MODES.includes(wanted)) return send(res, 400, { error: `mode is one of ${DISHONEST_BOX_MODES.join(", ")} or null` });
        mode = wanted;
        log(`dishonest ballot box ${mode ?? "off"}`);
      }
      return send(res, 200, status());
    },
  };
}
