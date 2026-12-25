/*! SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
*  SPDX-License-Identifier: AGPL-3.0-only
*  Built from packages/ironkeep-extensions/web: see the README there. */
var e = class extends HTMLElement {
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
		t === this.#n.values && n - this.#n.at < 1e3 || (this.#n = {
			values: t,
			at: n
		}, this.dispatchEvent(new CustomEvent("answer", {
			detail: e,
			bubbles: !0,
			composed: !0
		})));
	}
};
function t(e, ...t) {
	return e.replace(/\{(\d+)\}/g, (e, n) => t[Number(n)] ?? e);
}
function n(e, t, n) {
	for (let [n, r] of Object.entries(t)) typeof r == "function" ? e.addEventListener(n.replace(/^on/, ""), r) : r === !0 ? e.setAttribute(n, "") : r !== void 0 && r !== !1 && e.setAttribute(n, String(r));
	return e.append(...n.filter((e) => e != null && e !== !1)), e;
}
function r(e, t = {}, ...r) {
	return n(document.createElement(e), t, r);
}
// src/otp-input.ts
var i = 6, a = "code", o = "resend";
function s(e, t, n = !1) {
	return (n ? e.replace(/[^\p{L}\p{N}]/gu, "").toUpperCase() : e.replace(/\D/g, "")).slice(0, t);
}
function c(e, t) {
	return Math.max(Math.ceil((e - t) / 1e3), 0);
}
var l = class extends e {
	sheet = u;
	covered({ code: e, resend: t, others: n = [] }) {
		return [
			...e === void 0 ? [] : [e.name ?? a],
			...t === void 0 ? [] : [t.name ?? o],
			...n.map(({ name: e }) => e)
		];
	}
	show({ code: e, resend: t, others: n = [] }, i) {
		let a = r("div", { class: "sequent-stack" });
		e !== void 0 && a.append(...this.#e(e, i)), t !== void 0 && a.append(...this.#t(t, i));
		for (let { name: e, value: t, label: i } of n) a.append(r("button", {
			type: "button",
			class: "sequent-button quiet",
			onclick: () => this.answer({ [e]: t })
		}, i));
		this.append(a), e !== void 0 && this.querySelector("input")?.focus();
	}
	#e(e, t) {
		let { name: n = a, length: o = i, alphanumeric: c = !1 } = e, l = Array.from({ length: o }, () => r("span", { class: "sequent-otp-box" })), u = e.error !== void 0 && e.error !== "", d = r("input", {
			class: "sequent-otp-field",
			id: "sequent-otp",
			type: "text",
			inputmode: c ? "text" : "numeric",
			autocomplete: "one-time-code",
			autocapitalize: c ? "characters" : "off",
			autocorrect: "off",
			spellcheck: "false",
			required: !0,
			pattern: c ? `[\\p{L}\\p{N}]{${o}}` : `\\d{${o}}`,
			"aria-invalid": u && "true",
			"aria-describedby": u && "sequent-otp-error"
		}), f = () => {
			let e = document.activeElement === d || d.matches(":focus"), t = Math.min(d.selectionStart ?? 0, o - 1);
			l.forEach((n, r) => {
				n.textContent = d.value[r] ?? "", n.toggleAttribute("data-current", e && r === t);
			});
		}, p = (e) => {
			if (e instanceof InputEvent && e.isComposing) return;
			let t = (e) => s(e, o, c), n = t(d.value);
			if (n !== d.value) {
				let e = t(d.value.slice(0, d.selectionStart ?? void 0)).length;
				d.value = n, d.setSelectionRange(e, e);
			}
			f(), n.length === o && d.selectionStart === o && h.focus();
		};
		for (let e of ["input", "compositionend"]) d.addEventListener(e, p);
		for (let e of ["focus", "blur"]) d.addEventListener(e, f);
		document.addEventListener("selectionchange", f, { signal: t }), d.addEventListener("click", (e) => {
			let t = Math.floor(e.offsetX / d.clientWidth * o), n = Math.min(Math.max(t, 0), d.value.length);
			d.setSelectionRange(n, Math.min(n + 1, d.value.length)), f();
		});
		let m = () => {
			d.reportValidity() && this.answer({ [n]: d.value });
		};
		d.addEventListener("keydown", (e) => {
			e.key === "Enter" && (e.preventDefault(), m());
		});
		let h = r("button", {
			type: "button",
			class: "sequent-button primary",
			onclick: m
		}, e.submit), g = r("div", {
			class: "sequent-otp",
			dir: "ltr"
		}, r("div", {
			class: "sequent-otp-boxes",
			"aria-hidden": "true"
		}, ...l), d);
		return [r("div", {}, r("label", {
			class: "sequent-label",
			for: "sequent-otp"
		}, e.label), g, u && r("p", {
			class: "sequent-error",
			id: "sequent-otp-error",
			role: "alert"
		}, e.error)), h];
	}
	#t(e, n) {
		let { name: i = o, label: a, wait: s, seconds: l } = e, u = r("button", {
			type: "button",
			class: "sequent-button sequent-otp-resend"
		}), d = r("span", {
			class: "sequent-hidden",
			role: "status"
		}), f = 0, p, m = () => {
			clearTimeout(p);
			let e = c(f, Date.now()), n = u.disabled && e === 0;
			u.disabled = e > 0, u.textContent = e > 0 ? t(s, String(e)) : a, n && (d.textContent = a), e > 0 && (p = setTimeout(m, (f - Date.now()) % 1e3 || 1e3));
		}, h = (e) => {
			f = Date.now() + (Number.isFinite(e) ? Math.min(Math.max(e, 0), l) : 0) * 1e3, d.textContent = "", m();
		};
		return u.addEventListener("click", () => {
			this.answer({ [i]: "true" }), h(l);
		}), document.addEventListener("visibilitychange", () => {
			document.hidden || m();
		}, { signal: n }), n.addEventListener("abort", () => clearTimeout(p)), h(e.left), [u, d];
	}
}, u = function(e) {
	let t = new CSSStyleSheet();
	return t.replaceSync(`@layer sequent {${e}}`), t;
}(".sequent-stack{gap:var(--ik-space-4,1rem);flex-direction:column;display:flex}.sequent-hidden{clip-path:inset(50%);white-space:nowrap;width:1px;height:1px;position:absolute;overflow:hidden}.sequent-icon{fill:none;stroke:currentColor;stroke-width:1.8px;stroke-linecap:round;stroke-linejoin:round;width:1.5em;height:1.5em}.sequent-label{margin-bottom:calc(var(--ik-space-1,.25rem) * 1.5);font-weight:var(--ik-weight-medium,500);display:block}.sequent-error{margin:calc(var(--ik-space-1,.25rem) * 1.5) 0 0;color:var(--ik-danger-text,#a3122e);font-size:var(--ik-text-small,.875rem)}.sequent-control{box-sizing:border-box;min-width:0;min-height:var(--ik-control,2.75rem);padding:0 var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);background:var(--ik-surface,Field);color:var(--ik-text,FieldText);font:inherit;font-size:max(16px, var(--ik-text-base,1rem))}.sequent-control:focus-visible,.sequent-button:focus-visible{outline:2px solid var(--ik-focus,Highlight);outline-offset:2px}.sequent-control[aria-invalid=true]{border-color:var(--ik-danger-text,#a3122e)}.sequent-button{width:100%;min-height:var(--ik-control,2.75rem);padding:var(--ik-space-1,.25rem) var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);color:inherit;font:inherit;font-weight:var(--ik-weight-medium,500);cursor:pointer;background:0 0}.sequent-button:hover{background:var(--ik-hover,#0000000d)}.sequent-button.primary{background:var(--ik-accent,#0d796a);color:var(--ik-on-accent,#fff);border-color:#0000}.sequent-button.primary:hover{background:var(--ik-accent-hover,#0b6a5d)}.sequent-button.quiet{border-color:#0000}.sequent-button:disabled{color:var(--ik-text-muted,GrayText);cursor:not-allowed}@media (forced-colors:active){.sequent-button.primary{color:highlighttext;forced-color-adjust:none;background:highlight;border-color:highlight}}.sequent-otp{max-width:24rem;position:relative}.sequent-otp-boxes{gap:clamp(2px, 2%, var(--ik-space-2,.5rem));display:flex}.sequent-otp-box{box-sizing:border-box;min-width:0;height:calc(var(--ik-control,2.75rem) * 1.2);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);background:var(--ik-surface,Field);color:var(--ik-text,FieldText);font-family:var(--ik-font-mono,monospace);font-size:calc(var(--ik-rem,1rem) * 1.375);flex:1 1 0;place-items:center;display:grid}.sequent-otp-box[data-current]{outline:2px solid var(--ik-focus,Highlight);outline-offset:1px}.sequent-otp:has([aria-invalid=true]) .sequent-otp-box{border-color:var(--ik-danger-text,#a3122e)}.sequent-otp-field{box-sizing:border-box;opacity:0;border:0;width:100%;height:100%;margin:0;padding:0;font-size:16px;position:absolute;inset:0}.sequent-otp-resend{font-variant-numeric:tabular-nums}");
{
	let e = "sequent-otp-input", t = l;
	customElements.get(e) === void 0 && customElements.define(e, t);
}
export { l as OtpInput, s as cleanCode, c as secondsUntil };
