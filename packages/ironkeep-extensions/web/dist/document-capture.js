/*! SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
*  SPDX-License-Identifier: AGPL-3.0-only
*  Built from packages/ironkeep-extensions/web: see the README there. */
// ../../keycloak-ui/src/login/scanovate/types.ts
var e = /* @__PURE__ */ function(e) {
	return e.Document = "DOCUMENT", e.Face = "FACE", e.Holding = "HOLDING", e.Checking = "CHECKING", e;
}({}), t = /* @__PURE__ */ function(e) {
	return e.Camera = "CAMERA", e.CameraDismissed = "CAMERA_DISMISSED", e.Expired = "EXPIRED", e.InvalidToken = "INVALID_TOKEN", e.Closed = "CLOSED", e.Upload = "UPLOAD", e.FaceNotConfirmed = "FACE_NOT_CONFIRMED", e.Generic = "GENERIC", e;
}({}), n = /* @__PURE__ */ function(e) {
	return e[e.CouldNotInitAnalytics = 1e3] = "CouldNotInitAnalytics", e[e.CouldNotCreateSession = 1001] = "CouldNotCreateSession", e[e.MaxActiveSessionsReached = 1002] = "MaxActiveSessionsReached", e[e.CameraPermissionBlocked = 1003] = "CameraPermissionBlocked", e[e.CameraNotFound = 1004] = "CameraNotFound", e[e.CouldNotOpenCamera = 1005] = "CouldNotOpenCamera", e[e.SessionExpired = 1006] = "SessionExpired", e[e.ServerError = 1007] = "ServerError", e[e.SlowNetwork = 1008] = "SlowNetwork", e[e.UserPressedClose = 1009] = "UserPressedClose", e[e.UserLeftPage = 1010] = "UserLeftPage", e[e.NoNetwork = 1011] = "NoNetwork", e[e.ClientError = 1012] = "ClientError", e[e.CameraPermissionDismissed = 1013] = "CameraPermissionDismissed", e[e.InvalidToken = 1014] = "InvalidToken", e[e.UserClosedPage = 1015] = "UserClosedPage", e[e.CouldNotStartMediaRecorder = 1016] = "CouldNotStartMediaRecorder", e;
}({}), r = /* @__PURE__ */ function(e) {
	return e.Done = "DONE", e.Error = "ERROR", e;
}({}), i = /* @__PURE__ */ function(e) {
	return e.Rear = "rear", e.Front = "front", e;
}({}), a = /* @__PURE__ */ function(e) {
	return e.Document = "sequent.scanovate.documentCamera", e.Holding = "sequent.scanovate.holdingCamera", e;
}({});
function o(e, t = i.Rear, n = a.Document) {
	try {
		let r = e?.getItem(n);
		return r === i.Front || r === i.Rear ? r : t;
	} catch {
		return t;
	}
}
function s(e, t, n = a.Document) {
	try {
		e?.setItem(n, t);
	} catch {}
}
function c() {
	try {
		return window.localStorage;
	} catch {}
}
async function l(e) {
	try {
		return (await e?.enumerateDevices() ?? []).filter((e) => e.kind === "videoinput").length;
	} catch {
		return 0;
	}
}
async function u(e) {
	return Math.max(0, ...await Promise.all(e.map(l)));
}
function d(e, t) {
	try {
		return new URL(e, t).origin === new URL(t).origin;
	} catch {
		return !1;
	}
}
var f = {
	width: { ideal: 1920 },
	height: { ideal: 1080 }
};
function p(e, t) {
	let n = e?.video;
	if (t !== i.Front || typeof n != "object" || !("facingMode" in n)) return e;
	let { deviceId: r, ...a } = n;
	return {
		...e,
		video: {
			...a,
			...f,
			facingMode: { ideal: "user" }
		}
	};
}
function m(e) {
	switch (e) {
		case "user": return i.Front;
		case "environment": return i.Rear;
		default: return null;
	}
}
function h(e) {
	try {
		return e.getCapabilities?.() ?? {};
	} catch {
		return {};
	}
}
function g(e) {
	var t;
	if (e === void 0) return null;
	let n = m(e.getSettings?.().facingMode);
	for (let t of h(e).facingMode ?? []) n ??= m(t);
	return n ?? ((t = e.label) === void 0 ? null : /\bfront\b/i.test(t) ? i.Front : /\b(back|rear)\b/i.test(t) ? i.Rear : null);
}
function _(e, t = !1) {
	if (g(e) !== i.Front || !t && !/ultra[\s-]?wide/i.test(e.label)) return null;
	let n = h(e).zoom;
	if (n?.max === void 0) return null;
	let r = Math.min(Math.max(2, n.min ?? 1), n.max);
	return r > (e.getSettings?.()?.zoom ?? n.min ?? 1) ? r : null;
}
async function v(e, t = !1) {
	let n = _(e, t);
	if (n === null || e.applyConstraints === void 0) return !1;
	try {
		let t = e.getConstraints?.() ?? {};
		return await e.applyConstraints({
			...t,
			advanced: [...t.advanced ?? [], { zoom: n }]
		}), !0;
	} catch {
		return !1;
	}
}
var y = (e) => typeof e == "number" && Number.isFinite(e) ? String(Math.round(e * 100) / 100) : null, b = (e) => {
	let { min: t, max: n } = e ?? {}, r = y(t), i = y(n);
	return r === null && i === null ? null : `${r ?? ""}-${i ?? ""}`;
};
function x(e) {
	let t = function(e) {
		try {
			return e.getSettings?.() ?? {};
		} catch {
			return {};
		}
	}(e), n = h(e), r = y(t.width), i = y(t.height), a = Array.isArray(n.focusMode) ? n.focusMode.filter((e) => typeof e == "string").join(",") : "";
	return [
		r !== null || i !== null ? `${r ?? "?"}x${i ?? "?"}` : null,
		y(t.zoom) === null ? null : `zoom=${y(t.zoom)}`,
		b(n.zoom) === null ? null : `zooms=${b(n.zoom)}`,
		a === "" ? null : `focus=${a}`,
		b(n.focusDistance) === null ? null : `focusDistance=${b(n.focusDistance)}`
	].filter((e) => e !== null).join(" ").replace(/[^\w .,=:-]/g, "?").slice(0, 160);
}
function S(e, t) {
	let n = g(e);
	return {
		facing: n === i.Front ? "front" : n === i.Rear ? "back" : "unknown",
		label: (e.label ?? "").slice(0, 100),
		zoomed: t,
		detail: x(e)
	};
}
var C = "__sequentDocumentCamera", w = "__sequentDocumentCameraReport";
function T(e, t, n) {
	let r;
	try {
		r = e?.navigator.mediaDevices;
	} catch {
		return !1;
	}
	if (r === void 0 || typeof r.getUserMedia != "function") return !1;
	if (r[C] === void 0) {
		let e = r, t = r.getUserMedia.bind(r);
		r.getUserMedia = async (n) => {
			let r = e[C] ?? i.Rear, a = await t(p(n, r)), o = a.getVideoTracks()[0], s = !1;
			if (r === i.Front && o !== void 0 && (s = await v(o, !0)), o !== void 0) try {
				e[w]?.(S(o, s));
			} catch {}
			return a;
		};
	}
	return r[C] = t, r[w] = n, !0;
}
function E(e) {
	let t = e.srcObject;
	return typeof t?.getVideoTracks == "function" ? t.getVideoTracks()[0] : void 0;
}
var D = 4;
function O(e, t = 0) {
	let n = Array.from(e.querySelectorAll("video"));
	if (t >= D) return n;
	for (let r of e.querySelectorAll("*")) r.shadowRoot !== null && n.push(...O(r.shadowRoot, t + 1));
	return n;
}
function ee(e) {
	try {
		let t = e?.contentDocument;
		if (t == null) return null;
		for (let e of O(t)) {
			let t = E(e);
			if (t !== void 0) return {
				label: (t.label ?? "").slice(0, 100),
				detail: x(t)
			};
		}
		return null;
	} catch {
		return null;
	}
}
var k = "data-sequent-mirror-box", A = "data-sequent-mirror-video", j = "data-sequent-mirror-back", M = "data-sequent-mirrored", te = "data-sequent-unmirrored", N = "--sequent-mirror-shift", P = "data-sequent-fill-box", F = "data-sequent-fill-part", ne = "data-sequent-fill-video", re = "data-sequent-filled", I = "--sequent-fill-scale", L = "--sequent-fill-x", R = "--sequent-fill-y", z = [
	"--sequent-shade-top",
	"--sequent-shade-clear",
	"--sequent-shade-under",
	"--sequent-shade-bottom"
], B = {
	top: 120,
	bottom: 16,
	side: 4
}, ie = 8, ae = 1.001, oe = .95, se = 8, ce = 600;
function le(e, t, n = B) {
	let { top: r, bottom: i } = n, a = e.top + e.height / 2;
	for (let n of t) n.width <= 0 || n.height <= 0 || n.bottom <= e.top || n.top >= e.bottom || (n.top + n.height / 2 < a ? r = Math.max(r, n.bottom - e.top + ie) : i = Math.max(i, e.bottom - n.top + ie));
	return {
		top: r,
		bottom: i,
		side: n.side
	};
}
var ue = "sequent-camera-view", de = "rgba(0, 0, 0, 0.45)", et = `linear-gradient(${de} var(${z[0]}, 0px), #000 var(${z[1]}, 0px), #000 var(${z[2]}, 100%), ${de} var(${z[3]}, 100%))`, tt = [
	`[${P}] { scale: var(${I}, 1) !important; translate: var(${L}, 0px) var(${R}, 0px) !important; background-color: #000 !important; }`,
	`[${k}] { scale: calc(-1 * var(${I}, 1)) var(${I}, 1) !important; }`,
	`[${A}] { transform: none !important; translate: var(${N}, 0px) 0 !important; }`,
	`[${j}] { scale: -1 1 !important; translate: var(${N}, 0px) 0 !important; }`,
	`[${M}] { transform: scaleX(-1) !important; }`,
	`[${te}] { transform: none !important; }`,
	`[${ne}] { -webkit-mask-image: ${et} !important; mask-image: ${et} !important; }`,
	`[${F}] { outline: 2px solid rgba(0, 0, 0, 0.55) !important; outline-offset: 0 !important; }`,
	`html[${re}], html[${re}] body { overflow: hidden !important; background-color: #000 !important; }`
].join("\n");
function V(e, t, n) {
	e.hasAttribute(t) !== n && e.toggleAttribute(t, n);
}
function H(e) {
	return typeof e?.offsetLeft == "number";
}
function nt(e) {
	let t = 0, n = e;
	for (; H(n);) {
		t += n.offsetLeft;
		let e = n.offsetParent;
		H(e) && (t += e.clientLeft), n = e;
	}
	return t;
}
function rt(e) {
	let t = e.ownerDocument.defaultView;
	if (!H(e) || t === null) return null;
	let n = Number.parseFloat(t.getComputedStyle(e).transformOrigin);
	return nt(e) + (Number.isFinite(n) ? n : e.offsetWidth / 2);
}
function it(e, t, n) {
	if (!H(e)) return;
	let r = n ? rt(e) : nt(e) + e.offsetWidth / 2, i = `${t === null || r === null ? 0 : Math.round((t - r) * 200) / 100}px`;
	e.style.getPropertyValue(N) !== i && e.style.setProperty(N, i);
}
function at(e) {
	e.removeAttribute(k);
	for (let t of e.children) t.removeAttribute(A), t.removeAttribute(j), H(t) && t.style.removeProperty(N);
}
function ot(e) {
	let t, n;
	try {
		t = e?.navigator.mediaDevices, n = e?.document;
	} catch {
		return;
	}
	if (n === void 0) return;
	let r = t?.[C] === i.Front, a = /* @__PURE__ */ new Map();
	for (let e of n.querySelectorAll("video")) {
		let t = r && g(E(e)) === i.Front, o = e.parentElement, s = t && o !== null && o !== n.body && o !== n.documentElement;
		V(e, M, t && !s), s && a.set(o, [...a.get(o) ?? [], e]);
	}
	for (let e of n.querySelectorAll(`[${k}]`)) a.has(e) || at(e);
	for (let [e, t] of a) {
		V(e, k, !0);
		let n = rt(e);
		for (let r of e.children) {
			let e = t.includes(r);
			V(r, A, e), V(r, j, !e), it(r, n, !e);
		}
	}
	(a.size > 0 || n.querySelector(`[${M}]`) !== null) && st(n);
}
function st(e) {
	if (e.getElementById(ue) !== null || e.head === null) return;
	let t = e.createElement("style");
	t.id = ue, t.textContent = tt, e.head.append(t);
}
function ct(e) {
	let t;
	try {
		t = e?.document;
	} catch {
		return;
	}
	if (t === void 0) return;
	let n = !1;
	for (let e of t.querySelectorAll("video")) {
		let t = g(E(e)) === i.Rear;
		V(e, te, t), n ||= t;
	}
	n && st(t);
}
function lt(e, t) {
	let n = Number.parseFloat(e.style.getPropertyValue(t));
	return Number.isFinite(n) ? n : 0;
}
function ut(e, t, n) {
	e.style.getPropertyValue(t) !== n && e.style.setProperty(t, n);
}
function U(e, t, n) {
	return t > n ? (t + n) / 2 : Math.min(Math.max(e, t), n);
}
var dt = (e) => `${Math.round(e * 100) / 100}px`;
function en(e, t) {
	if (e.localName === "video" || e.localName === "canvas") return null;
	let n = e.getBoundingClientRect();
	return n.width <= se || n.height <= se || n.width >= t.width * oe && n.height >= t.height * oe ? null : n;
}
function tn(e, t) {
	return e[t + 3] > 200 && e[t] > 200 && e[t + 1] > 200 && e[t + 2] > 200;
}
function nn(e) {
	let [t, n] = [-1, -1];
	for (let r = 0; r < e.length / 4; r++) tn(e, r * 4) && (t < 0 && (t = r), n = r);
	return t < 0 || n <= t ? null : [t, n + 1];
}
function rn(e) {
	let t = e.querySelector(":scope > canvas.overlay-canvas"), n, r;
	if (t === null || t.width < 2 || t.height < 2) return null;
	try {
		let e = t.getContext("2d", { willReadFrequently: !0 });
		if (e === null) return null;
		let i = Math.floor(t.height / 2), a = Math.floor(t.width / 2);
		n = nn(e.getImageData(0, i, t.width, 1).data), r = nn(e.getImageData(a, 0, 1, t.height).data);
	} catch {
		return null;
	}
	if (n === null || r === null) return null;
	let i = t.getBoundingClientRect(), a = i.left + n[0] / t.width * i.width, o = i.left + n[1] / t.width * i.width, s = i.top + r[0] / t.height * i.height, c = i.top + r[1] / t.height * i.height;
	return new DOMRect(Math.min(a, o), s, Math.abs(o - a), c - s);
}
function an(e, t, n, r) {
	let i = e.hasAttribute(P), a = i && lt(e, I) || 1, o = e.getBoundingClientRect(), s = o.width / a, c = o.height / a;
	if (!(s > 0 && c > 0 && t > 0 && n > 0)) return !1;
	let l = o.left + o.width / 2, u = o.top + o.height / 2, d = l - (i ? lt(e, L) : 0), f = u - (i ? lt(e, R) : 0), [p, m, h, g] = [
		1e400,
		-1e400,
		1e400,
		-1e400
	], _ = rn(e);
	for (let t of e.children) V(t, F, (_ === null ? en(t, o) : null) !== null);
	let v = _ === null ? [...e.children].map((e) => en(e, o)) : [_];
	for (let e of v) e !== null && (p = Math.min(p, (e.left - l) / a), m = Math.max(m, (e.right - l) / a), h = Math.min(h, (e.top - u) / a), g = Math.max(g, (e.bottom - u) / a));
	let y = m > p && g > h, b = !y || d + p >= r.side && d + m <= t - r.side && f + h >= r.top && f + g <= n - r.bottom;
	if (Math.max(t / s, n / c) < ae && b) return !1;
	let x = Math.min(Math.max((t + 2) / s, (n + 2) / c), y ? (t - 2 * r.side) / (m - p) : 1e400, y ? (n - r.top - r.bottom) / (g - h) : 1e400);
	if (!(x > 0)) return !1;
	let S = y ? U(t / 2, r.side - x * p, t - r.side - x * m) : t / 2, C = y ? U(n / 2, r.top - x * h, n - r.bottom - x * g) : n / 2, w = x * s / 2, T = x * c / 2, E = 2 * w >= t ? U(S, t - w, w) : S, D = 2 * T >= n ? U(C, n - T, T) : n >= ce ? U(C, T, n - T) : C;
	ut(e, I, `${Math.round(x * 1e4) / 1e4}`), ut(e, L, dt(E - d)), ut(e, R, dt(D - f)), V(e, P, !0);
	let O = D - x * c / 2;
	for (let t of e.children) {
		let e = t.localName === "video" && H(t);
		if (V(t, ne, e), !e) continue;
		let i = (t.getBoundingClientRect().top - o.top) / a, s = (e) => (e - O) / x - i;
		[
			0,
			r.top,
			n - r.bottom,
			n
		].forEach((e, n) => ut(t, z[n], dt(s(e))));
	}
	return !0;
}
function on(e) {
	e.removeAttribute(P);
	for (let t of e.children) if (t.removeAttribute(F), t.removeAttribute(ne), H(t)) for (let e of z) t.style.removeProperty(e);
	if (H(e)) for (let t of [
		I,
		L,
		R
	]) e.style.removeProperty(t);
}
function sn(e, t = B) {
	let n;
	try {
		n = e?.document;
	} catch {
		return;
	}
	let r = n?.documentElement;
	if (n === void 0 || r == null) return;
	let i = /* @__PURE__ */ new Set();
	for (let e of n.querySelectorAll("video")) {
		let a = e.parentElement;
		a !== null && a !== n.body && a !== r && H(a) && E(e) !== void 0 && an(a, r.clientWidth, r.clientHeight, t) && i.add(a);
	}
	for (let e of n.querySelectorAll(`[${P}]`)) i.has(e) || on(e);
	V(r, re, i.size > 0), i.size > 0 && st(n);
}
var cn = (e) => {
	let t = window.setInterval(e, 16);
	return () => window.clearInterval(t);
};
function ln(e, t, n = cn, r, i = () => B) {
	let a = () => {
		T(e.contentWindow, t, r), ot(e.contentWindow), sn(e.contentWindow, i());
	};
	return a(), n(a);
}
function un(e, t = cn, n = () => B) {
	let r = () => {
		ct(e.contentWindow), sn(e.contentWindow, n());
	};
	return r(), t(r);
}
// ../../keycloak-ui/src/login/scanovate/capture.ts
function dn(e) {
	if (typeof e != "object" || !e || !("type" in e)) return null;
	switch (e.type) {
		case "done": return { kind: r.Done };
		case "error": return {
			kind: r.Error,
			code: "error_code" in e ? er(e.error_code) : null
		};
		default: return null;
	}
}
function er(e) {
	let t = typeof e == "string" && e.trim() !== "" ? Number(e) : e;
	return typeof t == "number" && Number.isInteger(t) ? t : null;
}
var tr = {
	[n.CameraPermissionBlocked]: t.Camera,
	[n.CameraNotFound]: t.Camera,
	[n.CouldNotOpenCamera]: t.Camera,
	[n.CameraPermissionDismissed]: t.CameraDismissed,
	[n.SessionExpired]: t.Expired,
	[n.InvalidToken]: t.InvalidToken,
	[n.UserPressedClose]: t.Closed
};
function nr(e) {
	return (e === null ? void 0 : tr[e]) ?? t.Generic;
}
var W = /* @__PURE__ */ function(e) {
	return e.Direct = "DIRECT", e.Guided = "GUIDED", e;
}({});
function rr(e, n) {
	return e === t.CameraDismissed && n !== W.Guided ? t.Camera : e;
}
function ir(t = !1, n = W.Direct) {
	return {
		stage: e.Document,
		problem: null,
		attempt: 0,
		holding: t,
		faceCheck: n,
		faceRetries: 0
	};
}
function ar(t) {
	switch (t.stage) {
		case e.Document: return e.Face;
		case e.Face: return t.holding ? e.Holding : e.Checking;
		case e.Holding:
		case e.Checking: return e.Checking;
	}
}
function or(n, r) {
	switch (r.type) {
		case "done": return n.problem !== null || n.stage === e.Checking ? n : {
			...n,
			stage: ar(n)
		};
		case "error": return n.problem !== null || n.stage === e.Checking ? n : {
			...n,
			problem: nr(r.code)
		};
		case "problem": return n.problem !== null || n.stage === e.Checking ? n : {
			...n,
			problem: r.problem
		};
		case "tryAgain": return n.problem === null ? n : {
			...n,
			problem: null,
			attempt: n.attempt + 1,
			faceRetries: n.problem === t.FaceNotConfirmed ? n.faceRetries + 1 : n.faceRetries
		};
		case "faceFailed": return n.problem !== null || n.stage !== e.Face ? n : n.faceCheck === W.Guided && n.faceRetries < 1 ? {
			...n,
			problem: t.FaceNotConfirmed
		} : {
			...n,
			stage: e.Checking
		};
	}
}
function sr(e, t, n, r) {
	if (t == null || e.source !== t) return !1;
	if (e.origin === n) return !0;
	try {
		return e.origin === new URL(r, n).origin;
	} catch {
		return !1;
	}
}
async function cr(e, t, n, { tries: r = 8, intervalMs: i = 500, wait: a = lr } = {}) {
	for (let o = 0; o < r; o++) {
		o > 0 && await a(i);
		try {
			let r = await e(t, {
				headers: { "X-Capture-Token": n },
				cache: "no-store",
				credentials: "same-origin"
			});
			if (!r.ok) return null;
			let i = await r.json(), a = typeof i == "object" && i && "result" in i ? i.result : null;
			if (a === "passed") return !0;
			if (a === "failed") return !1;
			if (a !== "pending") return null;
		} catch {
			return null;
		}
	}
	return null;
}
function lr(e) {
	return new Promise((t) => setTimeout(t, e));
}
// ../../keycloak-ui/src/login/scanovate/device.ts
function G(e = navigator) {
	return /\biPad\b/.test(e.userAgent) || e.platform === "MacIntel" && e.maxTouchPoints > 1;
}
function ur(e = navigator) {
	return G(e) ? W.Guided : W.Direct;
}
function dr(e) {
	let t = e.userAgent;
	return G(e) ? "ipad" : /\b(iPhone|iPod)\b/.test(t) ? "iphone" : /\bAndroid\b/.test(t) ? "android" : /\bCrOS\b/.test(t) ? "chromeos" : /\bWindows\b/.test(t) ? "windows" : /Macintosh|Mac OS X/.test(t) ? "mac" : /Linux|X11/.test(t) ? "linux" : "other";
}
function ei(e) {
	return /SamsungBrowser\//.test(e) ? "samsung" : /\bEdg(?:e|A|iOS)?\//.test(e) ? "edge" : /Firefox\/|FxiOS\//.test(e) ? "firefox" : /OPR\/|OPiOS\//.test(e) ? "opera" : /; wv\)/.test(e) ? "webview" : /Chrome\/|CriOS\//.test(e) ? "chrome" : /Safari\//.test(e) ? "safari" : "other";
}
function ti(e = navigator) {
	return `${dr(e)}-${ei(e.userAgent)}`;
}
var ni = /\bX11; (?:Linux|CrOS) x86_64\b/, ri = /^Linux (?:arm|aarch64)/i;
function ii(e = navigator) {
	try {
		if (G(e) || e.userAgentData?.mobile === !0) return !1;
		let t = e.userAgent;
		return !ni.test(t) || /\bAndroid\b/.test(t) || !(e.maxTouchPoints > 1) ? !1 : /\bCrOS\b/.test(t) ? e.userAgentData?.platform === "Android" : ri.test(e.platform) || e.userAgentData?.platform === "Android";
	} catch {
		return !1;
	}
}
var K = /* @__PURE__ */ function(e) {
	return e.No = "no", e.Found = "found", e.Continued = "continued", e;
}({});
function ai(e) {
	return ii(e) ? K.Found : K.No;
}
function oi(e = navigator) {
	try {
		let t = e.userAgent;
		return /\biPad\b/.test(t) && /\bCriOS\//.test(t);
	} catch {
		return !1;
	}
}
var q = /* @__PURE__ */ function(e) {
	return e.No = "no", e.Found = "found", e.Continued = "continued", e;
}({});
function si(e) {
	return oi(e) ? q.Found : q.No;
}
var ci = [
	"portrait-primary",
	"portrait-secondary",
	"landscape-primary",
	"landscape-secondary"
];
function li(e = window) {
	try {
		let t = e.screen?.orientation?.type;
		return typeof t == "string" && ci.includes(t) ? t : e.matchMedia === void 0 ? "unknown" : e.matchMedia("(orientation: portrait)").matches ? "portrait" : "landscape";
	} catch {
		return "unknown";
	}
}
function ui(e, t = window.location.href) {
	let n = e.clientBaseUrl, r;
	if (n === void 0 || n === "") return null;
	try {
		r = new URL(n, t);
	} catch {
		return null;
	}
	let i = /^(.*\/tenant\/[^/]+\/event\/[^/]+)(?:\/(?:login|enroll))?\/?$/.exec(r.pathname);
	return i === null || r.protocol !== "https:" && r.protocol !== "http:" ? null : new URL(`${i[1]}/enroll`, r.origin).href;
}
// ../../keycloak-ui/src/login/scanovate/form.ts
var di = /* @__PURE__ */ function(e) {
	return e.Capture = "capture", e.Retry = "retry", e;
}({}), ea = "action", ta = "camera_requested", na = "camera_facing", ra = "camera_label", ia = "camera_zoom", aa = "camera_detail", oa = "device_ua", sa = "device_touch", ca = "device_ipad", la = "device_orientation", ua = "device_desktop_site", da = "device_ipad_browser", eo = "face_camera_label", to = "face_camera_detail", no = /* @__PURE__ */ function(e) {
	return e.Allowed = "ALLOWED", e.Fixed = "FIXED", e;
}({}), ro = {
	preferred: i.Front,
	switching: no.Allowed
}, io = 1e4, ao = 1280, oo = 720, J = /* @__PURE__ */ function(e) {
	return e.Preferred = "PREFERRED", e.Facing = "FACING", e.Device = "DEVICE", e;
}({});
function so() {
	let e = typeof navigator > "u" ? void 0 : navigator.permissions;
	return e === void 0 ? null : e;
}
var co = {
	[i.Front]: "user",
	[i.Rear]: "environment"
};
function lo(e, t = null) {
	let n = [];
	for (let r of e) {
		if (r.kind !== "videoinput" || r.deviceId === "" || n.some((e) => e.deviceId === r.deviceId)) continue;
		let e = null, i = r.getCapabilities?.call(r);
		for (let t of i?.facingMode ?? []) e ??= m(t);
		e === null && t !== null && t.deviceId === r.deviceId && (e = t.facing), n.push({
			deviceId: r.deviceId,
			facing: e
		});
	}
	return n;
}
function uo(e, t) {
	return e.switching === no.Allowed && t.length > 1;
}
function es(e, t) {
	let n = t.findIndex((t) => t.deviceId === e.deviceId), r = (n < 0 ? t : [...t.slice(n + 1), ...t.slice(0, n)]).filter((t) => t.deviceId !== e.deviceId), a = [];
	if (e.facing !== null) {
		let t = e.facing === i.Front ? i.Rear : i.Front;
		r.some((t) => t.facing !== e.facing) && a.push({
			kind: J.Facing,
			facing: t
		}), r = [...r.filter((t) => t.facing !== e.facing), ...r.filter((t) => t.facing === e.facing)];
	}
	for (let e of r) a.push({
		kind: J.Device,
		deviceId: e.deviceId,
		facing: e.facing
	});
	return a;
}
function ts(e, t) {
	return [...t.filter((t) => t.facing !== e), ...t.filter((t) => t.facing === e)].map((e) => ({
		kind: J.Device,
		deviceId: e.deviceId,
		facing: e.facing
	}));
}
function ns(e) {
	return e instanceof DOMException && e.name === "TimeoutError";
}
function rs(e) {
	let t = {
		width: { ideal: ao },
		height: { ideal: oo }
	};
	switch (e.kind) {
		case J.Preferred: return {
			facingMode: { ideal: co[e.facing] },
			...t
		};
		case J.Facing: return {
			facingMode: { exact: co[e.facing] },
			...t
		};
		case J.Device: return {
			deviceId: { exact: e.deviceId },
			...t
		};
	}
}
function Y(e) {
	for (let t of e.getTracks()) t.stop();
}
function is(e, t) {
	let n = e.getVideoTracks()[0];
	return {
		deviceId: (n?.getSettings() ?? {}).deviceId ?? (t.kind === J.Device ? t.deviceId : ""),
		facing: g(n) ?? (t.kind === J.Facing ? t.facing : null)
	};
}
var X = /* @__PURE__ */ function(e) {
	return e.Switched = "SWITCHED", e.Kept = "KEPT", e.Lost = "LOST", e;
}({}), as = class {
	devices;
	policy;
	openTimeoutMs;
	permissions;
	stream = null;
	current = null;
	generation = 0;
	closed = !1;
	constructor(e, t, n = io, r = so()) {
		this.devices = e, this.policy = t, this.openTimeoutMs = n, this.permissions = r;
	}
	get camera() {
		return this.current;
	}
	async start() {
		let e = await this.open([{
			kind: J.Preferred,
			facing: this.policy.preferred
		}], !1);
		if (e !== null || this.closed) return e;
		let t = ts(this.policy.preferred, await this.cameras());
		return t.length === 0 || this.closed ? null : this.open(t, !0);
	}
	reopen() {
		return this.open([{
			kind: J.Preferred,
			facing: this.policy.preferred
		}], !0);
	}
	async cameras() {
		try {
			return lo(await this.devices.enumerateDevices(), this.current);
		} catch {
			return [];
		}
	}
	async switch(e) {
		let t = this.current;
		if (this.closed || t === null || !uo(this.policy, e)) return {
			outcome: X.Kept,
			opened: null
		};
		let n = es(t, e);
		if (n.length === 0) return {
			outcome: X.Kept,
			opened: null
		};
		let r = await this.open(n, !0);
		if (r !== null) return {
			outcome: X.Switched,
			opened: r
		};
		if (this.closed) return {
			outcome: X.Kept,
			opened: null
		};
		let i = await this.open([t.deviceId === "" ? {
			kind: J.Preferred,
			facing: t.facing ?? this.policy.preferred
		} : {
			kind: J.Device,
			deviceId: t.deviceId
		}], !0);
		return i === null ? {
			outcome: X.Lost,
			opened: null
		} : {
			outcome: X.Kept,
			opened: i
		};
	}
	close() {
		this.closed = !0, this.generation++, this.release();
	}
	release() {
		this.stream !== null && Y(this.stream), this.stream = null, this.current = null;
	}
	whenAllowed(e) {
		let t = !0, n = null, r = () => {
			t && n?.state === "granted" && e();
		}, i;
		try {
			i = this.permissions?.query({ name: "camera" });
		} catch {
			i = void 0;
		}
		return i?.then((e) => {
			n = e, t && (e.addEventListener?.("change", r), r());
		}, () => void 0), () => {
			t = !1, n?.removeEventListener?.("change", r);
		};
	}
	async request(e, t) {
		let n = this.devices.getUserMedia(e), r, i = () => {}, a = new Promise((e, n) => {
			let a = () => {
				r === void 0 && (r = setTimeout(() => n(new DOMException("The camera took too long", "TimeoutError")), this.openTimeoutMs));
			};
			t ? a() : i = this.whenAllowed(a);
		});
		try {
			return await Promise.race([n, a]);
		} catch (e) {
			throw n.then(Y, () => void 0), e;
		} finally {
			clearTimeout(r), i();
		}
	}
	async open(e, t) {
		let n = ++this.generation, r = /* @__PURE__ */ new Set();
		for (let i of e) {
			if (this.closed || n !== this.generation) return null;
			if (i.kind === J.Device && i.facing != null && r.delete(i.facing)) continue;
			this.release();
			let e;
			try {
				e = await this.request({
					video: rs(i),
					audio: !1
				}, t);
			} catch (e) {
				ns(e) && i.kind === J.Facing && r.add(i.facing);
				continue;
			}
			if (this.closed || n !== this.generation) return Y(e), null;
			let a = e.getVideoTracks()[0];
			return a !== void 0 && await v(a), this.closed || n !== this.generation ? (Y(e), null) : (this.stream = e, this.current = is(e, i), {
				stream: e,
				camera: this.current
			});
		}
		return null;
	}
}, Z = /* @__PURE__ */ function(e) {
	return e.PassportPage = "passportPage", e.Card = "card", e;
}({}), os = /* @__PURE__ */ new Set([
	"driversLicense",
	"philSysID",
	"iBP"
]), ss = {
	[Z.PassportPage]: {
		width: 125,
		height: 88,
		radius: 4,
		photo: {
			x: 6,
			y: 14,
			width: 32,
			height: 42
		},
		lines: [
			{
				x1: 46,
				x2: 110,
				y: 22
			},
			{
				x1: 46,
				x2: 98,
				y: 32
			},
			{
				x1: 46,
				x2: 104,
				y: 42
			},
			{
				x1: 6,
				x2: 119,
				y: 70
			},
			{
				x1: 6,
				x2: 119,
				y: 79
			}
		]
	},
	[Z.Card]: {
		width: 85.6,
		height: 53.98,
		radius: 3.18,
		photo: {
			x: 5,
			y: 11,
			width: 22,
			height: 28
		},
		lines: [
			{
				x1: 32,
				x2: 79,
				y: 17
			},
			{
				x1: 32,
				x2: 70,
				y: 25
			},
			{
				x1: 32,
				x2: 75,
				y: 33
			}
		]
	}
}, cs = 150, ls = 200;
function us(e) {
	let t = ss[e], n = 120 - t.height / 2;
	return {
		width: 175 + t.width,
		height: ls,
		face: {
			cx: cs / 2,
			cy: ls / 2,
			rx: cs / 2,
			ry: ls / 2
		},
		document: {
			x: 175,
			y: n,
			width: t.width,
			height: t.height,
			radius: t.radius
		},
		photo: {
			...t.photo,
			x: 175 + t.photo.x,
			y: n + t.photo.y
		},
		lines: t.lines.map((e) => ({
			x1: 175 + e.x1,
			x2: 175 + e.x2,
			y: n + e.y
		}))
	};
}
var ds = {
	previous: null,
	stillMs: 0,
	stillAt: null,
	movingSince: null
};
function ec(e) {
	let t = new Uint8Array(e.length / 4);
	for (let n = 0; n < t.length; n++) {
		let r = n * 4;
		t[n] = Math.round(.299 * e[r] + .587 * e[r + 1] + .114 * e[r + 2]);
	}
	return t;
}
function tc(e, t, n) {
	let r = Math.floor(t / n), i = Math.floor(e.length / t / n), a = new Float32Array(r * i);
	for (let o = 0; o < i * n; o++) for (let i = 0; i < r * n; i++) a[Math.floor(o / n) * r + Math.floor(i / n)] += e[o * t + i];
	return a.map((e) => e / (n * n));
}
function nc() {
	let e = document.createElement("canvas");
	e.width = 128, e.height = 96;
	let t = e.getContext("2d", { willReadFrequently: !0 });
	return t === null ? null : (t.imageSmoothingQuality = "high", (e) => (t.drawImage(e, 0, 0, 128, 96), tc(ec(t.getImageData(0, 0, 128, 96).data), 128, 4)));
}
function rc(e, t) {
	if (e.length === 0) return 0;
	let n = 0;
	for (let r = 0; r < e.length; r++) n += t[r] - e[r];
	n /= e.length;
	let r = 0;
	for (let i = 0; i < e.length; i++) r += Math.abs(t[i] - e[i] - n);
	return r / e.length;
}
function ic(e, t, n, r) {
	let i = e.previous, a = i !== null && i.length === t.length, o = !a || rc(i, t) >= 5, s;
	if (o) {
		let r = e.movingSince ?? n;
		s = {
			previous: t,
			stillMs: a && e.stillMs >= 500 && n - r < 500 ? e.stillMs : 0,
			stillAt: null,
			movingSince: r
		};
	} else s = {
		previous: t,
		stillMs: e.stillMs + (e.stillAt === null ? 0 : n - e.stillAt),
		stillAt: n,
		movingSince: null
	};
	let c = Math.min(s.stillMs / r, 1);
	return {
		state: s,
		progress: c,
		captured: c >= 1
	};
}
// src/element.ts
var ac = 1e3, oc = class extends HTMLElement {
	#e;
	#t;
	#n = {
		values: "",
		at: -1e400
	};
	get data() {
		return this.#e;
	}
	set data(e) {
		this.#e = e, this.isConnected && this.#r();
	}
	connectedCallback() {
		let e = Object.getOwnPropertyDescriptor(this, "data");
		e !== void 0 && (delete this.data, this.#e = e.value), this.#r();
	}
	disconnectedCallback() {
		this.#t?.abort(), this.replaceChildren();
	}
	#r() {
		if (this.#t?.abort(), this.#t = new AbortController(), this.replaceChildren(), this.#e === void 0 || this.#e === null) return;
		let e = this.getRootNode();
		e.adoptedStyleSheets.includes(this.sheet) || e.adoptedStyleSheets.push(this.sheet), this.show(this.#e, this.#t.signal);
	}
	get covers() {
		return this.#e ? this.covered(this.#e) : [];
	}
	covered(e) {
		return [];
	}
	answer(e) {
		let t = JSON.stringify(e), n = performance.now();
		t === this.#n.values && n - this.#n.at < ac || (this.#n = {
			values: t,
			at: n
		}, this.dispatchEvent(new CustomEvent("answer", {
			detail: e,
			bubbles: !0,
			composed: !0
		})));
	}
};
function sc(e) {
	return (t, ...n) => cc(e?.[t] ?? t, ...n);
}
function cc(e, ...t) {
	return e.replace(/\{(\d+)\}/g, (e, n) => t[Number(n)] ?? e);
}
function lc(e, t, n) {
	for (let [n, r] of Object.entries(t)) typeof r == "function" ? e.addEventListener(n.replace(/^on/, ""), r) : r === !0 ? e.setAttribute(n, "") : r !== void 0 && r !== !1 && e.setAttribute(n, String(r));
	return e.append(...n.filter((e) => e != null && e !== !1)), e;
}
function Q(e, t = {}, ...n) {
	return lc(document.createElement(e), t, n);
}
function $(e, t = {}, ...n) {
	return lc(document.createElementNS("http://www.w3.org/2000/svg", e), t, n);
}
var uc = {
	switchCamera: [
		"M9.5 5.5h5l1.5 2h2.5A2.5 2.5 0 0 1 21 10v7.5a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5V10a2.5 2.5 0 0 1 2.5-2.5H8z",
		"M9 12.5a3 3 0 0 1 5.2-1.6M15 14.5a3 3 0 0 1-5.2 1.6",
		"M14.5 9.5v1.6h-1.6M9.5 17.5v-1.6h1.6"
	],
	close: ["M5 5l14 14M19 5L5 19"],
	accessibility: ["M12 3a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z", "M4 8.5c5 1.3 11 1.3 16 0M12 9.5v5m0 0-3.5 6m3.5-6 3.5 6"]
};
function dc(e) {
	return $("svg", {
		class: "sequent-icon",
		viewBox: "0 0 24 24",
		"aria-hidden": "true"
	}, ...uc[e].map((e) => $("path", { d: e })));
}
// src/capture/data.ts
var el = "X-Capture-Token", tl = [300, 1e3];
function nl(e) {
	try {
		let t = e?.contentWindow;
		return t != null && (t.dispatchEvent(new Event("resize")), !0);
	} catch {
		return !1;
	}
}
function rl(e, t = window) {
	let n = /* @__PURE__ */ new Set(), r = (r) => {
		let i = t.setTimeout(() => {
			n.delete(i), nl(e);
		}, r);
		n.add(i);
	}, i = () => tl.forEach(r), a = () => r(100), o = null, s = () => {
		o?.removeEventListener("resize", a, !0), o = null;
	}, c = () => {
		s(), o = function(e) {
			try {
				return e.contentDocument;
			} catch {
				return null;
			}
		}(e), o?.addEventListener("resize", a, !0);
	};
	return c(), e.addEventListener("load", c), t.addEventListener("resize", i), t.addEventListener("orientationchange", i), () => {
		e.removeEventListener("load", c), t.removeEventListener("resize", i), t.removeEventListener("orientationchange", i), s(), n.forEach((e) => t.clearTimeout(e)), n.clear();
	};
}
// src/capture/service.ts
var il = 1e3;
function al(e) {
	let t = (e) => d(e, location.href);
	return t(e.ocr.url) && t(e.liveness.url);
}
function ol(e) {
	return o(c(), e.documentCamera === i.Front ? i.Front : i.Rear);
}
function sl(e) {
	try {
		return e.contentDocument;
	} catch {
		return null;
	}
}
function cl(t, n, a, o, l, f) {
	let p = Q("iframe", { allow: "camera *; microphone *" }), m = Q("div", { class: "sequent-capture-frame" }, p), h = Q("h1", { id: "sequent-capture-title" }), g = Q("p"), _ = Q("div", { class: "sequent-capture-window" }, m, Q("div", { class: "sequent-hidden" }, h, g));
	p.addEventListener("load", () => p.contentWindow?.focus());
	let v, y = "", b = null, x = new AbortController(), S = new AbortController();
	f.addEventListener("abort", () => {
		x.abort(), S.abort();
	}), window.addEventListener("message", (e) => {
		if (!sr(e, p.contentWindow, location.origin, y)) return;
		let t = dn(e.data);
		if (t === null) return;
		let n = sl(p);
		(n === null || n !== b) && (t.kind === r.Done && (b = n), l(t.kind === r.Done ? { type: "done" } : {
			type: "error",
			code: t.code
		}));
	}, { signal: f });
	let C = () => {
		p.hasAttribute("src") ? (b = sl(p), p.contentWindow?.location.replace(new URL(y, location.href).href)) : p.src = y;
	}, w = () => {
		S.abort(), S = new AbortController();
		let e = () => {
			let e = _.querySelectorAll("[data-over]"), t = Array.from(e, (e) => e.getBoundingClientRect());
			return le(p.getBoundingClientRect(), t);
		}, t = a.facing === i.Front ? ln(p, a.facing, void 0, (e) => a.document = e, e) : un(p, void 0, e);
		S.signal.addEventListener("abort", t);
	}, T = (e) => {
		e();
		let t = setInterval(e, il);
		x.signal.addEventListener("abort", () => clearInterval(t));
	}, E = () => {
		let e = () => n(a.facing === i.Rear ? "scanovateUseFrontCamera" : "scanovateUseRearCamera"), t = ul(e(), () => {
			a.facing = a.facing === i.Rear ? i.Front : i.Rear, s(c(), a.facing), ll(t, e()), C(), w();
		}), r = x.signal;
		T(() => {
			t.isConnected || u([navigator.mediaDevices, function(e) {
				try {
					return e?.contentWindow?.navigator.mediaDevices;
				} catch {}
			}(p)]).then((e) => {
				e > 1 && !r.aborted && _.append(t);
			});
		}), r.addEventListener("abort", () => t.remove());
	}, D = (...e) => {
		let t = Q("div", {
			class: "sequent-capture-note",
			"data-over": !0
		}, ...e);
		return _.append(t), x.signal.addEventListener("abort", () => t.remove()), t;
	}, O = () => {
		if (h.textContent = n("scanovateDocumentStepTitle"), g.textContent = n("scanovateDocumentStepLead", t.documentName), function(t, n, r) {
			return t === e.Document && d(n, r);
		}(e.Document, y, location.href)) {
			w();
			let e = rl(p);
			x.signal.addEventListener("abort", e), E();
		}
		let { message: r, attemptsLeft: i, maxAttempts: a, brand: o } = t;
		if (o !== void 0) {
			let e = Q("div", {
				class: "sequent-capture-brand",
				"data-over": !0
			}, o.logo === void 0 ? o.name : Q("img", {
				src: o.logo,
				alt: o.name
			}));
			_.append(e), x.signal.addEventListener("abort", () => e.remove());
		}
		if (r !== void 0 || i < a) {
			let e = r?.level === "error" ? "alert" : "status";
			D(r === void 0 ? null : Q("p", { role: e }, r.text), i < a ? function(e, t) {
				return Q("p", {}, t === 1 ? e("scanovateAttemptsLeftOne") : e("scanovateAttemptsLeft", String(t)));
			}(n, i) : null);
		}
	}, k = () => {
		if (h.textContent = n("scanovateFaceStepTitle"), g.textContent = n("scanovateFaceStepLead", t.documentName), T(() => a.face = ee(p) ?? a.face), !function(t, n, r) {
			return t === e.Face && n && !0;
		}(e.Face, o.onIPad, !1)) return;
		let r = Q("button", {
			type: "button",
			class: "sequent-capture-link",
			onclick: () => i.remove()
		}, n("scanovateIPadTipClose")), i = D(Q("p", {}, n("scanovateIPadTip")), o.browser === q.Continued ? Q("p", {}, n("scanovateIPadChromeTip")) : null, r);
		i.setAttribute("role", "note");
	};
	return {
		element: _,
		show(r) {
			if (r === v) return;
			x.abort(), S.abort(), x = new AbortController(), v = r;
			let i = r === e.Document;
			_.dataset.stage = i ? "document" : "face", y = i ? t.ocr.url : t.liveness.url, p.title = n(i ? "scanovateDocumentFrameTitle" : "scanovateFaceFrameTitle"), C(), i ? O() : k();
		}
	};
}
function ll(e, t) {
	e.setAttribute("aria-label", t), e.title = t;
}
function ul(e, t) {
	let n = Q("button", {
		type: "button",
		class: "sequent-capture-switch",
		"data-over": !0,
		onclick: t
	}, dc("switchCamera"));
	return ll(n, e), n;
}
// src/capture/holding.ts
var dl = 100, eu = "image/jpeg", tu = .92, nu = 2560;
function ru(e, n, r, l, u) {
	let d = (e) => {
		u.aborted || l({
			type: "problem",
			problem: e
		});
	}, f = Q("video", {
		"aria-label": r("scanovateHoldingCameraLabel"),
		autoplay: !0,
		playsinline: !0
	});
	f.muted = !0;
	let p = Q("div", { class: "sequent-capture-view" }, f), m = cu(e.documentType), h = Q("p", { "aria-live": "polite" }), g = Q("p", {
		role: "alert",
		hidden: !0
	}, r("scanovateHoldingSwitchFailed")), _ = Q("progress", {
		max: 100,
		value: 0,
		"aria-label": r("scanovateHoldingProgress")
	}), v = Q("div", { class: "sequent-capture-status" }, g, h, _), y = Q("button", {
		type: "button",
		class: "sequent-capture-close",
		"aria-label": r("scanovateHoldingClose"),
		onclick: () => d(t.Closed)
	}, dc("close")), b = Q("div", { class: "sequent-capture-window" }, p, Q("div", { class: "sequent-capture-heading" }, Q("h1", { id: "sequent-capture-title" }, r("scanovateHoldingStepTitle")), Q("p", {}, r("scanovateHoldingStepLead", e.documentName))), y, v), x, S = null, C = [], w, T = !1, E = (e) => {
		_.value = Math.round(e * 100);
		let t = e > 0 ? r("scanovateHoldingCountdown", String(function(e, t) {
			return Math.max(0, Math.ceil((1 - e) * t - 1e-9));
		}(e, n.seconds))) : r("scanovateHoldingKeepStill");
		h.textContent !== t && (h.textContent = t);
	}, D = () => {
		clearInterval(w), m.remove(), E(0);
	}, O = () => {
		D();
		let e = nc();
		if (e === null) return d(t.Camera);
		p.after(m);
		let r = ds;
		w = setInterval(() => {
			if (f.readyState < HTMLMediaElement.HAVE_CURRENT_DATA || !iu(f)) return;
			let t = performance.now(), i = ic(r, e(f), t, n.seconds * 1e3);
			r = i.state, E(i.progress), i.captured && ee();
		}, dl);
	}, ee = () => {
		let e = au(f, f.videoWidth, f.videoHeight);
		if (e === null) return d(t.Camera);
		D(), te(e);
	}, k = () => {
		x?.cameras().then((e) => {
			C = e, !T && uo(ro, C) && !u.aborted ? y.after(M) : M.remove();
		});
	}, A = (e) => {
		if (x === void 0 || u.aborted) return;
		let n = x;
		S = e.camera, p.classList.toggle("mirrored", function(e) {
			return e?.facing !== i.Rear;
		}(S)), f.hidden = T, f.srcObject = e.stream, f.play().catch(() => void 0), k(), e.stream.getVideoTracks()[0]?.addEventListener("ended", () => {
			n.camera === e.camera && n.reopen().then((e) => {
				e === null ? d(t.Camera) : A(e);
			});
		});
	};
	f.addEventListener("loadeddata", () => {
		iu(f) && !T && O();
	});
	let j = async () => {
		if (x === void 0) return;
		M.disabled = !0, M.setAttribute("aria-busy", "true"), g.hidden = !0, D(), f.hidden = !0, h.textContent = r("scanovateHoldingSwitching");
		let { outcome: e, opened: n } = await x.switch(C);
		if (u.aborted) return;
		if (M.disabled = !1, M.removeAttribute("aria-busy"), e === X.Lost) return d(t.Camera);
		if (n === null) return f.hidden = !1, O();
		g.hidden = e === X.Switched;
		let { facing: i } = n.camera;
		e === X.Switched && i !== null && s(c(), i, a.Holding), A(n);
	}, M = ul(r("scanovateHoldingSwitchCamera"), () => void j()), te = (e) => {
		T = !0, M.remove(), v.remove(), f.hidden = !0, e.setAttribute("role", "img"), e.setAttribute("aria-label", r("scanovateHoldingPhotoLabel")), p.after(e);
		let i = Q("progress", {
			max: 100,
			value: 0,
			hidden: !0,
			"aria-label": r("scanovateHoldingUse")
		}), a = Q("button", {
			type: "button",
			class: "sequent-button primary"
		}, r("scanovateHoldingUse")), o = Q("button", {
			type: "button",
			class: "sequent-button"
		}, r("scanovateHoldingRetake")), s = Q("div", { class: "sequent-capture-actions" }, i, a, o);
		b.append(s), a.focus(), o.addEventListener("click", () => {
			if (T = !1, e.remove(), s.remove(), g.hidden = !0, b.append(v), x === void 0) return N();
			f.hidden = !1, k(), O();
		}), a.addEventListener("click", async () => {
			for (let e of [
				a,
				o,
				y
			]) e.disabled = !0;
			i.hidden = !1;
			let r = await new Promise((t) => e.toBlob(t, eu, tu));
			if (r === null) return d(t.Camera);
			let s = await su(n, r, u, (e) => {
				i.value = Math.round(e * 100);
			});
			u.aborted || (s === null ? l({ type: "done" }) : d(s));
		});
	}, N = () => {
		let e = Q("input", {
			type: "file",
			accept: "image/*",
			capture: "user"
		});
		e.addEventListener("change", async () => {
			let [t] = e.files ?? [], n = t && await ou(t);
			u.aborted || t === void 0 || (n ? te(n) : h.textContent = r("scanovateProblemText"));
		});
		let t = Q("label", { class: "sequent-capture-file" }, r("scanovateHoldingFile"), e);
		h.textContent = "", v.replaceChildren(h, t), f.hidden = !0;
	};
	u.addEventListener("abort", () => {
		clearInterval(w), x?.close(), f.srcObject = null;
	}), E(0);
	let P = navigator.mediaDevices, F = () => {
		if (n.file !== !0) return d(t.Camera);
		x?.close(), x = void 0, N();
	};
	return P?.getUserMedia === void 0 ? (queueMicrotask(F), b) : (x = new as(P, function(e) {
		return {
			...ro,
			preferred: e
		};
	}(o(c(), ro.preferred, a.Holding))), P.addEventListener?.("devicechange", k, { signal: u }), x.start().then((e) => {
		u.aborted || (e === null ? F() : A(e));
	}), b);
}
function iu(e) {
	let t = e.srcObject;
	return t instanceof MediaStream && t.getVideoTracks().some((e) => e.readyState === "live");
}
function au(e, t, n) {
	let r = Q("canvas", {
		width: t,
		height: n
	}), i = r.getContext("2d");
	return i === null || t === 0 || n === 0 ? null : (i.drawImage(e, 0, 0, t, n), r);
}
async function ou(e) {
	try {
		let t = await createImageBitmap(e), n = Math.min(nu / Math.max(t.width, t.height), 1), r = au(t, Math.round(t.width * n), Math.round(t.height * n));
		return t.close(), r;
	} catch {
		return null;
	}
}
function su({ url: e, token: n }, r, i, a) {
	return new Promise((o) => {
		let s = new XMLHttpRequest();
		s.open("PUT", e), s.setRequestHeader(el, n), s.setRequestHeader("Content-Type", eu), s.upload.addEventListener("progress", ({ loaded: e, total: t, lengthComputable: n }) => {
			n && a(e / t);
		}), s.addEventListener("load", () => {
			s.status === 401 ? o(t.InvalidToken) : o(s.status >= 200 && s.status < 300 ? null : t.Upload);
		});
		for (let e of [
			"error",
			"timeout",
			"abort"
		]) s.addEventListener(e, () => o(t.Upload));
		i.addEventListener("abort", () => s.abort()), s.send(r);
	});
}
function cu(e) {
	let t = e !== void 0 && os.has(e) ? Z.Card : Z.PassportPage, { width: n, height: r, face: i, document: a, photo: o, lines: s } = us(t), c = [
		`M ${o.x + o.width * .14} ${o.y + o.height}`,
		`A ${o.width * .36} ${o.height * .36} 0 0 1`,
		`${o.x + o.width * .86} ${o.y + o.height}`
	].join(" "), { radius: l, ...u } = a;
	return $("svg", {
		class: "sequent-capture-guide",
		"aria-hidden": "true",
		viewBox: `0 0 ${n} ${r}`,
		"data-shape": t
	}, $("ellipse", i), $("rect", {
		...u,
		rx: l
	}), $("g", { class: "detail" }, $("rect", {
		...o,
		rx: 1
	}), $("circle", {
		cx: o.x + o.width / 2,
		cy: o.y + o.height * .42,
		r: o.width * .22
	}), $("path", { d: c }), ...s.map(({ x1: e, x2: t, y: n }) => $("line", {
		x1: e,
		x2: t,
		y1: n,
		y2: n
	}))));
}
// src/document-capture.ts
var lu = {
	[t.Camera]: "scanovateCameraProblem",
	[t.CameraDismissed]: "scanovateCameraDismissed",
	[t.FaceNotConfirmed]: "scanovateFaceRetry",
	[t.Expired]: "scanovateSessionExpired",
	[t.InvalidToken]: "scanovateStartAgain",
	[t.Closed]: "scanovateClosed",
	[t.Upload]: "scanovateUploadProblem",
	[t.Generic]: "scanovateProblem"
}, uu = {
	name: "scanovateDesktopSite",
	steps: [
		"scanovateDesktopSiteMenu",
		"scanovateDesktopSiteSettings",
		"scanovateDesktopSitePortrait"
	]
}, du = {
	name: "scanovateIPadChrome",
	steps: ["scanovateIPadChromeMenu", "scanovateIPadChromeCheck"]
}, ed = class extends oc {
	sheet = nd;
	covered() {
		return [ea];
	}
	show(e, t) {
		new td(this, e, t, (e) => this.answer(e)).draw();
	}
}, td = class {
	host;
	data;
	signal;
	answer;
	state;
	desktopSite = ai();
	iPadBrowser = si();
	confirming = !1;
	seen;
	say;
	onIPad = G();
	drawn = "";
	step = new AbortController();
	service;
	constructor(e, t, n, r) {
		this.host = e, this.data = t, this.signal = n, this.answer = r, this.say = sc(t.texts), this.state = ir(t.holding !== void 0, ur()), this.seen = {
			facing: ol(t),
			document: null,
			face: null
		}, n.addEventListener("abort", () => this.step.abort());
	}
	dispatch = (t) => {
		let n = this.data.holding?.livenessResult;
		t.type === "done" && this.state.stage === e.Face && n ? (this.confirming = !0, this.draw(), cr((e, t) => fetch(e, {
			...t,
			credentials: "omit"
		}), n.url, n.token).then((e) => {
			this.confirming = !1, this.change({ type: e === !1 ? "faceFailed" : "done" });
		})) : this.change(t);
	};
	change(e) {
		this.signal.aborted || (this.state = or(this.state, e), this.draw());
	}
	draw() {
		let { stage: t, problem: n, attempt: r } = this.state;
		if (this.desktopSite === K.Found) return this.replace("desktop-site", () => this.settings(uu, () => this.desktopSite = K.Continued));
		if (this.iPadBrowser === q.Found) return this.replace("ipad-browser", () => this.settings(du, () => this.iPadBrowser = q.Continued));
		if (t === e.Checking || this.confirming) {
			this.replace("checking", () => this.checking()), t === e.Checking && this.finish();
			return;
		}
		if (n !== null) return this.replace(`problem ${r}`, () => this.problem(n));
		let { holding: i } = this.data;
		if (t === e.Holding && i !== void 0) return this.replace(`holding ${r}`, (e) => this.window(ru(this.data, i, this.say, this.dispatch, e)));
		if (t !== e.Document && t !== e.Face) return;
		let a = al(this.data) ? "service" : t;
		this.replace(`${a} ${r}`, (e) => {
			let t = {
				onIPad: this.onIPad,
				browser: this.iPadBrowser
			};
			return this.service = cl(this.data, this.say, this.seen, t, this.dispatch, e), this.window(this.service.element);
		}), this.service?.show(t);
	}
	replace(e, t) {
		if (e === this.drawn) return;
		this.drawn = e, this.step.abort(), this.step = new AbortController();
		let n = t(this.step.signal);
		this.host.replaceChildren(n), n instanceof HTMLDialogElement ? n.showModal() : n.querySelector("h2")?.focus();
	}
	window(e) {
		let t = Q("dialog", {
			class: "sequent-capture",
			"aria-labelledby": "sequent-capture-title"
		}, e);
		return t.addEventListener("cancel", (e) => e.preventDefault()), t;
	}
	card(e, ...t) {
		return Q("div", { class: "sequent-stack" }, Q("h2", {
			class: "sequent-capture-title",
			tabindex: -1
		}, this.say(`${e}Title`)), ...t);
	}
	button(e, t, n = "") {
		return Q("button", {
			type: "button",
			class: `sequent-button ${n}`.trim(),
			onclick: t
		}, this.say(e));
	}
	settings({ name: e, steps: t }, n) {
		return this.card(e, Q("p", {}, this.say(`${e}Text`)), Q("ol", { class: "sequent-capture-steps" }, ...t.map((e) => Q("li", {}, this.say(e)))), this.button("scanovateDesktopSiteCheck", () => this.restart(), "primary"), this.button("scanovateDesktopSiteContinue", () => {
			n(), this.draw();
		}, "quiet"));
	}
	problem(n) {
		let r = rr(n, this.state.faceCheck), i = r !== t.InvalidToken && r !== t.CameraDismissed, a = r !== t.FaceNotConfirmed, o = this.state.stage === e.Face && this.onIPad;
		return this.card(lu[r], Q("p", { role: "alert" }, this.say(`${lu[r]}Text`)), o && this.elsewhere(), i && this.button("scanovateTryAgain", () => this.change({ type: "tryAgain" }), "primary"), a && this.button("scanovateStartOver", () => this.restart(), i ? void 0 : "primary"));
	}
	elsewhere() {
		let { clientBaseUrl: e, enrollmentCode: t } = this.data, n = ui({ clientBaseUrl: e });
		if (n !== null) return Q("details", { class: "sequent-capture-elsewhere" }, Q("summary", {}, this.say("scanovateIPadOtherDevice")), Q("p", {}, this.say("scanovateIPadLead")), t !== void 0 && Q("img", {
			src: t,
			alt: this.say("scanovateIPadQrLabel"),
			width: 176,
			height: 176
		}), Q("p", { class: "sequent-capture-address" }, n));
	}
	checking() {
		return this.card("scanovateChecking", Q("p", { role: "status" }, this.say("scanovateCheckingLead")), Q("ol", { class: "sequent-capture-checks" }, ...[
			["scanovateCheckingScanned", "done"],
			["scanovateCheckingVerifying", "current"],
			["scanovateCheckingReading", "next"]
		].map(([e, t]) => Q("li", {
			class: t,
			"aria-current": t === "current" && "step"
		}, this.say(e)))));
	}
	restart() {
		this.answer({
			[ea]: di.Retry,
			...this.device()
		});
	}
	finish() {
		let { facing: e, document: t } = this.seen;
		this.answer({
			[ea]: di.Capture,
			[ta]: e === i.Front ? "front" : "back",
			[na]: t?.facing ?? "unknown",
			[ra]: t?.label ?? "",
			[ia]: String(t?.zoomed ?? !1),
			[aa]: t?.detail ?? "",
			...this.device()
		});
	}
	device() {
		return {
			[oa]: ti(),
			[sa]: String(navigator.maxTouchPoints ?? 0),
			[ca]: String(this.onIPad),
			[la]: li(),
			[ua]: this.desktopSite,
			[da]: this.iPadBrowser,
			[eo]: this.seen.face?.label ?? "",
			[to]: this.seen.face?.detail ?? ""
		};
	}
}, nd = function(e) {
	let t = new CSSStyleSheet();
	return t.replaceSync(`@layer sequent {${e}}`), t;
}(".sequent-stack{gap:var(--ik-space-4,1rem);flex-direction:column;display:flex}.sequent-hidden{clip-path:inset(50%);white-space:nowrap;width:1px;height:1px;position:absolute;overflow:hidden}.sequent-icon{fill:none;stroke:currentColor;stroke-width:1.8px;stroke-linecap:round;stroke-linejoin:round;width:1.5em;height:1.5em}.sequent-label{margin-bottom:calc(var(--ik-space-1,.25rem) * 1.5);font-weight:var(--ik-weight-medium,500);display:block}.sequent-error{margin:calc(var(--ik-space-1,.25rem) * 1.5) 0 0;color:var(--ik-danger-text,#a3122e);font-size:var(--ik-text-small,.875rem)}.sequent-control{box-sizing:border-box;min-width:0;min-height:var(--ik-control,2.75rem);padding:0 var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);background:var(--ik-surface,Field);color:var(--ik-text,FieldText);font:inherit;font-size:max(16px, var(--ik-text-base,1rem))}.sequent-control:focus-visible,.sequent-button:focus-visible{outline:2px solid var(--ik-focus,Highlight);outline-offset:2px}.sequent-control[aria-invalid=true]{border-color:var(--ik-danger-text,#a3122e)}.sequent-button{width:100%;min-height:var(--ik-control,2.75rem);padding:var(--ik-space-1,.25rem) var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);color:inherit;font:inherit;font-weight:var(--ik-weight-medium,500);cursor:pointer;background:0 0}.sequent-button:hover{background:var(--ik-hover,#0000000d)}.sequent-button.primary{background:var(--ik-accent,#0d796a);color:var(--ik-on-accent,#fff);border-color:#0000}.sequent-button.primary:hover{background:var(--ik-accent-hover,#0b6a5d)}.sequent-button.quiet{border-color:#0000}.sequent-button:disabled{color:var(--ik-text-muted,GrayText);cursor:not-allowed}@media (forced-colors:active){.sequent-button.primary{color:highlighttext;forced-color-adjust:none;background:highlight;border-color:highlight}}.sequent-capture-title{font-size:var(--ik-text-large,1.25rem);outline:none;margin:0}.sequent-capture-steps,.sequent-capture-checks{gap:var(--ik-space-2,.5rem);flex-direction:column;margin:0;padding-inline-start:1.25em;display:flex}.sequent-capture-checks{padding:0;list-style:none}.sequent-capture-checks li{align-items:center;gap:.75em;display:flex}.sequent-capture-checks li:before{content:\"\";box-sizing:border-box;border:3px solid var(--ik-line,#d5d0c8);border-radius:50%;flex:none;width:1.375em;height:1.375em}.sequent-capture-checks .done:before{border-color:var(--ik-accent,#0d796a);background:var(--ik-accent,#0d796a)}.sequent-capture-checks .current{font-weight:var(--ik-weight-medium,500)}.sequent-capture-checks .current:before{border-top-color:var(--ik-accent,#0d796a);animation:.9s linear infinite sequent-turn}.sequent-capture-checks .next{color:var(--ik-text-muted,GrayText)}@keyframes sequent-turn{to{transform:rotate(360deg)}}.sequent-capture-elsewhere summary{cursor:pointer}.sequent-capture-elsewhere img{background:#fff;padding:.75rem}.sequent-capture-address{overflow-wrap:anywhere;-webkit-user-select:all;user-select:all}.sequent-capture{--edge:16px;box-sizing:border-box;color:#fff;background:#000;border:0;width:100%;max-width:none;height:100%;max-height:none;margin:0;padding:0;overflow:hidden}.sequent-capture-window{flex-direction:column;display:flex;position:absolute;inset:0}.sequent-capture-window[data-stage=face]{background:#173449}.sequent-capture-frame{flex:auto;min-height:0}.sequent-capture-frame iframe{border:0;width:100%;height:100%;display:block}.sequent-capture-note{box-sizing:border-box;max-width:min(560px, calc(100% - 2 * var(--edge)));margin:12px var(--edge) max(12px, env(safe-area-inset-bottom));color:#173449;text-align:center;background:#fffffff0;border-radius:10px;flex-direction:column;flex:none;align-self:center;gap:4px;padding:10px 14px;font-size:.875rem;display:flex}.sequent-capture-note p{margin:0}.sequent-capture-window[data-stage=face] .sequent-capture-note{position:absolute;bottom:0}@media (max-height:500px){.sequent-capture-note{position:absolute;bottom:0}}.sequent-capture-note,.sequent-capture-brand,.sequent-capture-heading{pointer-events:none}.sequent-capture-link{min-height:2.25rem;color:inherit;font:inherit;cursor:pointer;pointer-events:auto;background:0 0;border:0;align-self:center;padding:0 1rem;text-decoration:underline}.sequent-capture-brand{top:max(8px, env(safe-area-inset-top));left:max(var(--edge), env(safe-area-inset-left));background:#173449e0;border-radius:10px;max-width:calc(100% - 9rem);padding:12px;font-size:.8125rem;position:absolute}.sequent-capture-brand img{height:20px;display:block}.sequent-capture-switch,.sequent-capture-close{top:max(8px, env(safe-area-inset-top));color:#fff;cursor:pointer;background:#173449e0;border:0;border-radius:50%;place-items:center;width:48px;height:48px;padding:0;display:grid;position:absolute}.sequent-capture-switch{right:calc(max(var(--edge), env(safe-area-inset-right)) + 56px)}.sequent-capture-close{right:max(var(--edge), env(safe-area-inset-right))}.sequent-capture-switch:disabled,.sequent-capture-close:disabled{opacity:.5}.sequent-capture-switch:focus-visible,.sequent-capture-close:focus-visible,.sequent-capture-file:focus-within{outline-offset:2px;outline:3px solid #43e3a1}.sequent-capture-view,.sequent-capture-window>canvas{width:100%;height:100%;position:absolute;inset:0}.sequent-capture-window>canvas{object-fit:contain}.sequent-capture-view.mirrored{transform:scaleX(-1)}.sequent-capture-view video{object-fit:cover;width:100%;height:100%;display:block}.sequent-capture-window [hidden]{display:none}.sequent-capture-guide{fill:none;stroke:#fffc;stroke-width:2px;filter:drop-shadow(0 0 1.5px #0000008c);pointer-events:none;width:86%;height:46%;position:absolute;top:32%;left:7%;overflow:visible}.sequent-capture-guide *{vector-effect:non-scaling-stroke}.sequent-capture-guide .detail{stroke:#ffffff8c;stroke-width:1.5px}.sequent-capture-heading{top:calc(max(8px, env(safe-area-inset-top)) + 56px);right:var(--edge);left:var(--edge);box-sizing:border-box;text-align:center;background:#173449b8;border-radius:12px;width:-moz-fit-content;width:fit-content;max-width:640px;margin:0 auto;padding:10px 16px 12px;position:absolute}.sequent-capture-heading h1{margin:0;font-size:1.25rem;line-height:1.25}.sequent-capture-heading p{margin:4px 0 0;font-size:.9375rem;line-height:1.4}@media (max-height:500px){.sequent-capture-heading{top:8px;right:9rem}.sequent-capture-guide{height:40%;top:36%}}.sequent-capture-status,.sequent-capture-actions{right:var(--edge);bottom:max(24px, env(safe-area-inset-bottom));left:var(--edge);box-sizing:border-box;text-align:center;background:#0d796af2;border-radius:6px;width:-moz-fit-content;width:fit-content;margin:0 auto;position:absolute;overflow:hidden}.sequent-capture-status p{margin:0;padding:10px 16px;font-size:1.125rem;line-height:1.3}.sequent-capture-status p:empty{display:none}.sequent-capture-window progress{appearance:none;background:#ffffff40;border:0;width:100%;height:6px;display:block}.sequent-capture-window progress::-webkit-progress-bar{background:0 0}.sequent-capture-window progress::-webkit-progress-value{background:#43e3a1}.sequent-capture-window progress::-moz-progress-bar{background:#43e3a1}.sequent-capture-file{cursor:pointer;padding:14px 20px;font-weight:600;display:block}.sequent-capture-file input{opacity:0;position:absolute}.sequent-capture-actions{width:420px;max-width:calc(100% - 2 * var(--edge));color:#173449;background:#fff;border-radius:14px;flex-direction:column;gap:10px;padding:16px;display:flex}.sequent-capture-actions progress{background:#d5e5e1}.sequent-capture-actions progress::-webkit-progress-value{background:#0d796a}.sequent-capture-actions progress::-moz-progress-bar{background:#0d796a}.sequent-capture-actions .sequent-button.primary{color:#fff;background:#0d796a}.sequent-capture-actions .sequent-button:focus-visible{outline-color:#173449}@media (prefers-reduced-motion:reduce){.sequent-capture-checks .current:before{animation:none}}");
{
	let e = "sequent-document-capture", t = ed;
	customElements.get(e) === void 0 && customElements.define(e, t);
}
export { ed as DocumentCapture };
