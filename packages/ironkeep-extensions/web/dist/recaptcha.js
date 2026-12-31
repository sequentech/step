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
function t(e, t, n) {
	for (let [n, r] of Object.entries(t)) typeof r == "function" ? e.addEventListener(n.replace(/^on/, ""), r) : r === !0 ? e.setAttribute(n, "") : r !== void 0 && r !== !1 && e.setAttribute(n, String(r));
	return e.append(...n.filter((e) => e != null && e !== !1)), e;
}
function n(e, n = {}, ...r) {
	return t(document.createElement(e), n, r);
}
// src/recaptcha.ts
var r = "g-recaptcha-response", i = 15e3, a = () => window.grecaptcha, o;
function s(e) {
	return o ??= new Promise((t, r) => {
		let i = n("script", {
			src: e,
			async: !0
		});
		i.addEventListener("load", () => t()), i.addEventListener("error", () => {
			i.remove(), o = void 0, r(/* @__PURE__ */ Error("The script of reCAPTCHA did not come"));
		}), document.head.append(i);
	});
}
async function c({ script: e, siteKey: t, action: n }) {
	await s(e);
	let r = a();
	if (r === void 0) throw Error("The script of reCAPTCHA did not run");
	await new Promise((e) => r.ready(e));
	let i = await r.execute(t, { action: n });
	if (typeof i != "string" || i === "") throw Error("reCAPTCHA said nothing");
	return i;
}
function l(e, t) {
	return new Promise((n, r) => {
		let i = setTimeout(() => r(/* @__PURE__ */ Error("reCAPTCHA takes too long")), e);
		t.then(n, r).finally(() => clearTimeout(i));
	});
}
var u = class extends e {
	sheet = d;
	#e = n("p", {
		class: "sequent-error",
		role: "alert"
	});
	show({ script: e }) {
		this.#e.textContent = "", this.append(this.#e), s(e).catch(() => void 0);
	}
	async prepare() {
		let { data: e } = this;
		if (e === void 0) return {};
		this.#e.textContent = "";
		try {
			return { [r]: await l(e.timeoutMs ?? i, c(e)) };
		} catch (t) {
			throw this.#e.textContent = e.failed, t;
		}
	}
}, d = function(e) {
	let t = new CSSStyleSheet();
	return t.replaceSync(`@layer sequent {${e}}`), t;
}(".sequent-stack{gap:var(--ik-space-4,1rem);flex-direction:column;display:flex}.sequent-hidden{clip-path:inset(50%);white-space:nowrap;width:1px;height:1px;position:absolute;overflow:hidden}.sequent-icon{fill:none;stroke:currentColor;stroke-width:1.8px;stroke-linecap:round;stroke-linejoin:round;width:1.5em;height:1.5em}.sequent-label{margin-bottom:calc(var(--ik-space-1,.25rem) * 1.5);font-weight:var(--ik-weight-medium,500);display:block}.sequent-error{margin:calc(var(--ik-space-1,.25rem) * 1.5) 0 0;color:var(--ik-danger-text,#a3122e);font-size:var(--ik-text-small,.875rem)}.sequent-control{box-sizing:border-box;min-width:0;min-height:var(--ik-control,2.75rem);padding:0 var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);background:var(--ik-surface,Field);color:var(--ik-text,FieldText);font:inherit;font-size:max(16px, var(--ik-text-base,1rem))}.sequent-control:focus-visible,.sequent-button:focus-visible{outline:2px solid var(--ik-focus,Highlight);outline-offset:2px}.sequent-control[aria-invalid=true]{border-color:var(--ik-danger-text,#a3122e)}.sequent-button{width:100%;min-height:var(--ik-control,2.75rem);padding:var(--ik-space-1,.25rem) var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);color:inherit;font:inherit;font-weight:var(--ik-weight-medium,500);cursor:pointer;background:0 0}.sequent-button:hover{background:var(--ik-hover,#0000000d)}.sequent-button.primary{background:var(--ik-accent,#0d796a);color:var(--ik-on-accent,#fff);border-color:#0000}.sequent-button.primary:hover{background:var(--ik-accent-hover,#0b6a5d)}.sequent-button.quiet{border-color:#0000}.sequent-button:disabled{color:var(--ik-text-muted,GrayText);cursor:not-allowed}@media (forced-colors:active){.sequent-button.primary{color:highlighttext;forced-color-adjust:none;background:highlight;border-color:highlight}}");
{
	let e = "sequent-recaptcha", t = u;
	customElements.get(e) === void 0 && customElements.define(e, t);
}
export { u as RecaptchaCheck };
