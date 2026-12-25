/*! SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
*  SPDX-License-Identifier: AGPL-3.0-only
*  Built from packages/ironkeep-extensions/web: see the README there. */
function e(e, t) {
	if (/^[\d.]+$|:/.test(e)) return;
	let n = e.split(".");
	for (let e = n.length - 2; e >= 0; e--) {
		let r = n.slice(e).join(".");
		if (t(r)) return r;
	}
}
// src/element.ts
var t = class extends HTMLElement {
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
}, n = "kc_locale";
function r(e) {
	let t = /^[a-z]{2,8}/.exec(e.toLowerCase())?.[0];
	return t === "ca" ? "cat" : t;
}
function i(t, n) {
	let r = `Path=/; SameSite=Lax${location.protocol === "https:" ? "; Secure" : ""}`, i = `${t}_PROBE`, a = e(location.hostname, (e) => {
		document.cookie = `${i}=1; Domain=${e}; ${r}`;
		let t = document.cookie.includes(`${i}=`);
		return document.cookie = `${i}=; Max-Age=0; Domain=${e}; ${r}`, t;
	});
	document.cookie = `${t}=${n}; ${a === void 0 ? "" : `Domain=${a}; `}${r}`;
}
var a = class extends t {
	sheet = o;
	show({ cookie: e, language: t }, a) {
		let o = (t) => {
			let n = t ? r(t) : void 0;
			n !== void 0 && i(e, n);
		};
		o(t), document.addEventListener("click", ({ target: e }) => {
			let t = e instanceof Element ? e.closest("a") : null;
			o(t && new URL(t.href, location.href).searchParams.get(n));
		}, {
			capture: !0,
			signal: a
		});
	}
}, o = function(e) {
	let t = new CSSStyleSheet();
	return t.replaceSync(`@layer sequent {${e}}`), t;
}(".ik-login-widget:has(> sequent-language) { display: none; }");
{
	let e = "sequent-language", t = a;
	customElements.get(e) === void 0 && customElements.define(e, t);
}
export { a as Language, r as ofPortal };
