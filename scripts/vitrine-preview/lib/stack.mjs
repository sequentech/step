// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// The live Vitrine stack, read at start-up from its deploy/.state: the sealed
// policy, the logs' internal names, tokens and acknowledgements, the
// authority key the stack signs the events log's statements with, and the
// demo booth's voting-opened milestone. Nothing here is hardcoded: a
// re-provisioned stack is read again by restarting the harness.

import fs from "node:fs";
import path from "node:path";
import { noteSigner, noteText, policyId } from "./vitrine.mjs";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

const read = (file) => fs.readFileSync(file, "utf8");

export const BALLOTS_V1 = "vitrine/election/ballots/v1";
/** v43: Tracking ID v3; the policy seals the ballot box's VRF key (`vrf <log> bls12-381 <base64>`). */
export const BALLOTS_V2 = "vitrine/election/ballots/v2";
const BALLOTS_PROFILES = [BALLOTS_V1, BALLOTS_V2];

/** The 48-byte VRF key the policy's `vrf` line gives a log, if any. */
export function vrfKeyOf(lines, log) {
  const line = (lines.get("vrf") ?? []).find(([name]) => name === log);
  if (!line) return undefined;
  const [, scheme, b64] = line;
  const key = Buffer.from(b64 ?? "", "base64");
  if (scheme !== "bls12-381" || key.length !== 48 || key.toString("base64") !== b64) throw new Error(`the policy's vrf line for ${log} isn't a bls12-381 key`);
  return key;
}

/** Where the dev stack keeps the ballots log's VRF secret key. */
export const vrfKeyFile = (stateDir) => path.join(stateDir, "log", "ballots.vrf.key");

/** The `key = "value"` pairs of a flat TOML file, by section; `[[array]]`
 * sections give one object each. Enough for the stack's own files. */
export function readToml(text) {
  const out = {};
  let target = out;
  for (const raw of text.split("\n")) {
    const line = raw.replace(/\s+#.*$/, "").trim();
    if (line === "" || line.startsWith("#")) continue;
    const array = line.match(/^\[\[([^\]]+)\]\]$/);
    const table = line.match(/^\[([^\]]+)\]$/);
    if (array) {
      out[array[1]] ??= [];
      target = {};
      out[array[1]].push(target);
    } else if (table) {
      target = out[table[1]] ??= {};
    } else {
      const kv = line.match(/^([A-Za-z0-9_]+)\s*=\s*(.*)$/);
      if (!kv) continue;
      let value = kv[2];
      try {
        value = JSON.parse(value);
      } catch {
        // A bare value: keep its text.
      }
      target[kv[1]] = value;
    }
  }
  return out;
}

/** When the policy's quiet period starts (POSIX seconds), as Step's
 * `PolicyFacts::quiet_start` reads it: `opens` under `strict on`, else
 * `closes - quiet`; undefined with `quiet 0` or no `quiet` line. */
export function quietStart(lines) {
  const first = (key) => (lines.get(key) ?? [])[0]?.[0];
  const opens = Number(first("opens"));
  const closes = Number(first("closes"));
  if (first("strict") === "on") return Number.isFinite(opens) ? opens : undefined;
  const quiet = Number(first("quiet") ?? 0);
  return quiet > 0 && Number.isFinite(closes) ? closes - quiet : undefined;
}

/** A policy's lines, by keyword. */
export function policyLines(policy) {
  const lines = new Map();
  for (const line of noteText(policy).split("\n").slice(1)) {
    if (line === "") continue;
    const [key, ...rest] = line.split(" ");
    if (!lines.has(key)) lines.set(key, []);
    lines.get(key).push(rest);
  }
  return lines;
}

export function readStack(vitrineDir) {
  const state = path.join(vitrineDir, "deploy", ".state");
  const stateFile = (p) => path.join(state, p.replace(/^\/state\//, ""));
  const stack = JSON.parse(read(path.join(state, "public", "stack.json")));
  const policy = read(path.join(state, "public", "policy"));
  const id = policyId(policy);
  if (stack.policy_id && stack.policy_id !== id) {
    throw new Error(`stack.json names policy ${stack.policy_id}, the policy file is ${id}`);
  }
  const lines = policyLines(policy);
  const one = (key) => lines.get(key)?.[0]?.[0];
  const params = new Map();
  for (const [log, key, ...values] of lines.get("param") ?? []) params.set(`${log} ${key}`, values);

  const logConfig = readToml(read(path.join(state, "log", "config.toml")));
  const internalUrl = new URL(logConfig.server.internal_url);
  const logs = {};
  for (const [name, vkey, url] of lines.get("log") ?? []) {
    const origin = vkey.split("+")[0];
    const sidecar = logConfig.logs.find((l) => l.origin === origin);
    if (!sidecar) throw new Error(`the log server has no log with origin ${origin}`);
    const short = path.basename(sidecar.token_file, ".token");
    const ackFile = path.join(state, "log", `${short}.policy-ack.json`);
    const enrolmentFile = path.join(state, "log", `${short}.enrolment`);
    const ack = fs.existsSync(ackFile) ? JSON.parse(read(ackFile)) : undefined;
    logs[name] = {
      name,
      origin,
      vkey,
      url,
      sidecar: sidecar.name,
      token: read(stateFile(sidecar.token_file)).trim(),
      ack: ack && ack.policy_id === id ? ack.ack : undefined,
      enrolment: fs.existsSync(enrolmentFile) ? read(enrolmentFile) : undefined,
      profile: (lines.get("profile") ?? []).find(([log]) => log === name)?.[1],
      logTime: (lines.get("log-time") ?? []).find(([log]) => log === name)?.[1],
      vrf: vrfKeyOf(lines, name),
    };
  }
  const ballots = Object.values(logs).find((l) => BALLOTS_PROFILES.includes(l.profile));
  const events = Object.values(logs).find((l) => l.profile === "vitrine/election/events/v1");
  if (!ballots || !events) throw new Error("the policy has no election ballots and events logs");

  const boothDir = path.join(state, "booth");
  const booth = readToml(read(path.join(boothDir, "config.toml")));
  // The booth writes its setup when it first starts; provision-events runs before that.
  const setupFile = path.join(boothDir, booth.setup.state_file);
  const setup = fs.existsSync(setupFile) ? JSON.parse(read(setupFile)) : { election: booth.election };
  const signer = noteSigner(read(path.join(boothDir, booth.setup.authority_key)));
  const authorities = (lines.get("authority") ?? []).map(([, vkey]) => vkey);
  if (!authorities.includes(signer.vkey)) {
    throw new Error(`the booth's authority key ${signer.vkey} isn't one of the policy's authorities`);
  }

  const eventId = params.get(`${ballots.name} event-id`)?.[0];
  const electionIds = params.get(`${ballots.name} election-ids`) ?? [];
  if (!eventId || electionIds.length === 0) throw new Error("the ballots log has no event-id or election-ids");

  if (ballots.profile === BALLOTS_V2 && !ballots.vrf) throw new Error("the ballots log is ballots/v2 but the policy has no vrf line for it");
  if (ballots.profile === BALLOTS_V2 && !ballots.logTime) throw new Error("the ballots log is ballots/v2 but the policy has no log-time line for it");

  return {
    stateDir: state,
    stack,
    policy,
    policyId: id,
    lines,
    visibility: one("visibility"),
    opens: Number(one("opens")),
    closes: Number(one("closes")),
    quietStart: quietStart(lines),
    logs,
    ballots,
    events,
    internal: { host: internalUrl.hostname, port: Number(internalUrl.port || 80) },
    adminToken: read(stateFile(logConfig.server.admin_token_file)).trim(),
    signer,
    eventId,
    electionIds,
    demoBooth: { election: setup.election, event: setup.event, opened: setup.opened, config: setup.config },
    explorer: stack.apps?.explorer,
  };
}

/** The election Step's portal votes in: `preferred` if given, else the
 * first of the ballots log's elections that is a UUID (Step's own IDs), else
 * the first one the demo booth doesn't use. */
export function pickElection(live, preferred) {
  if (preferred) {
    if (!live.electionIds.includes(preferred)) {
      throw new Error(`${preferred} isn't one of the ballots log's election-ids: ${live.electionIds.join(" ")}`);
    }
    return preferred;
  }
  const others = live.electionIds.filter((e) => e !== live.demoBooth.election);
  const pick = others.find((e) => UUID.test(e)) ?? others[0];
  if (!pick) throw new Error("the ballots log names no election besides the demo booth's");
  return pick;
}
