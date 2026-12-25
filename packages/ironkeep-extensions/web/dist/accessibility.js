/*! SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
*  SPDX-License-Identifier: AGPL-3.0-only
*  Built from packages/ironkeep-extensions/web: see the README there. */
// src/accessibility/settings.ts
var e = {
	textSize: {
		attribute: "data-a11y-text-size",
		values: [
			"default",
			"large",
			"larger"
		]
	},
	contrast: {
		attribute: "data-a11y-contrast",
		values: ["default", "high"]
	},
	textSpacing: {
		attribute: "data-a11y-text-spacing",
		values: ["default", "wide"]
	},
	motion: {
		attribute: "data-a11y-motion",
		values: ["default", "reduced"]
	}
}, t = Object.keys(e), n = "USER_ACCESSIBILITY";
function r(t) {
	let r = t.split(";").map((e) => e.trim()).findLast((e) => e.startsWith(`${n}=`)), i;
	try {
		i = JSON.parse(decodeURIComponent(r?.slice(19) ?? ""));
	} catch {
		return {};
	}
	if (typeof i != "object" || !i) return {};
	let a = Object.entries(i).filter(([t, n]) => Object.hasOwn(e, t) && e[t].values.includes(n));
	return Object.fromEntries(a);
}
var i = () => r(document.cookie);
function a(e) {
	let t = Object.keys(e).length === 0 ? "" : JSON.stringify(e), r = `Path=/; SameSite=Lax${location.protocol === "https:" ? "; Secure" : ""}`, i = o(location.hostname, (e) => {
		let t = `${n}_PROBE`;
		document.cookie = `${t}=1; Domain=${e}; ${r}`;
		let i = document.cookie.includes(`${t}=`);
		return document.cookie = `${t}=; Max-Age=0; Domain=${e}; ${r}`, i;
	}), a = i === void 0 ? "" : `Domain=${i}; `;
	document.cookie = `${n}=${encodeURIComponent(t)}; ${a}${r}`;
}
function o(e, t) {
	if (/^[\d.]+$|:/.test(e)) return;
	let n = e.split(".");
	for (let e = n.length - 2; e >= 0; e--) {
		let r = n.slice(e).join(".");
		if (t(r)) return r;
	}
}
function s(e) {
	let t = (e) => matchMedia(e).matches;
	return {
		textSize: "default",
		contrast: t("(prefers-contrast: more)") ? "high" : "default",
		textSpacing: "default",
		motion: t("(prefers-reduced-motion: reduce)") ? "reduced" : "default",
		...e
	};
}
function c(n, r = document.documentElement) {
	for (let i of t) {
		let { attribute: t } = e[i];
		n[i] === "default" ? r.removeAttribute(t) : r.setAttribute(t, n[i]);
	}
}
// src/element.ts
var l = 1e3, u = class extends HTMLElement {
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
		t === this.#n.values && n - this.#n.at < l || (this.#n = {
			values: t,
			at: n
		}, this.dispatchEvent(new CustomEvent("answer", {
			detail: e,
			bubbles: !0,
			composed: !0
		})));
	}
};
function d(e, t, n) {
	for (let [n, r] of Object.entries(t)) typeof r == "function" ? e.addEventListener(n.replace(/^on/, ""), r) : r === !0 ? e.setAttribute(n, "") : r !== void 0 && r !== !1 && e.setAttribute(n, String(r));
	return e.append(...n.filter((e) => e != null && e !== !1)), e;
}
function f(e, t = {}, ...n) {
	return d(document.createElement(e), t, n);
}
function p(e, t = {}, ...n) {
	return d(document.createElementNS("http://www.w3.org/2000/svg", e), t, n);
}
var m = {
	switchCamera: [
		"M9.5 5.5h5l1.5 2h2.5A2.5 2.5 0 0 1 21 10v7.5a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5V10a2.5 2.5 0 0 1 2.5-2.5H8z",
		"M9 12.5a3 3 0 0 1 5.2-1.6M15 14.5a3 3 0 0 1-5.2 1.6",
		"M14.5 9.5v1.6h-1.6M9.5 17.5v-1.6h1.6"
	],
	close: ["M5 5l14 14M19 5L5 19"],
	accessibility: ["M12 3a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z", "M4 8.5c5 1.3 11 1.3 16 0M12 9.5v5m0 0-3.5 6m3.5-6 3.5 6"]
};
function h(e) {
	return p("svg", {
		class: "sequent-icon",
		viewBox: "0 0 24 24",
		"aria-hidden": "true"
	}, ...m[e].map((e) => p("path", { d: e })));
}
// src/accessibility.ts
var g = class extends u {
	sheet = _;
	show({ texts: n }, r) {
		let o = i(), l = /* @__PURE__ */ new Map(), u = f("p", {
			class: "sequent-hidden",
			role: "status"
		}), d = () => {
			let e = s(o);
			c(e);
			for (let n of t) {
				let t = l.get(`${n} ${e[n]}`);
				t !== void 0 && (t.checked = !0);
			}
		}, p = (e, t) => {
			o = {
				...o,
				[e]: t
			}, a(o), d(), u.textContent = n.applied.replace("{{setting}}", () => n[e].label).replace("{{value}}", () => n[e][t] ?? t);
		}, m = () => {
			o = {}, a(o), d(), u.textContent = n.resetDone;
		}, g = t.map((t) => f("fieldset", { class: "sequent-accessibility-setting" }, f("legend", {}, n[t].label), ...e[t].values.map((e) => {
			let r = f("input", {
				type: "radio",
				name: `sequent-${t}`,
				value: e,
				onchange: () => p(t, e)
			});
			return l.set(`${t} ${e}`, r), f("label", {}, r, n[t][e] ?? e);
		}))), _ = f("dialog", {
			class: "sequent-accessibility",
			"aria-labelledby": "sequent-accessibility-title"
		}, f("form", {
			method: "dialog",
			class: "sequent-stack"
		}, f("h2", { id: "sequent-accessibility-title" }, n.title), f("p", {}, n.description), ...g, u, f("button", {
			type: "button",
			class: "sequent-button",
			onclick: m
		}, n.reset), f("button", { class: "sequent-button primary" }, n.close)));
		this.append(f("button", {
			type: "button",
			class: "sequent-button quiet sequent-accessibility-button",
			"aria-haspopup": "dialog",
			onclick: () => {
				u.textContent = "", _.showModal();
			}
		}, h("accessibility"), n.button), _);
		for (let e of ["(prefers-contrast: more)", "(prefers-reduced-motion: reduce)"]) matchMedia(e).addEventListener("change", d, { signal: r });
		d();
	}
}, _ = function(e) {
	let t = new CSSStyleSheet();
	return t.replaceSync(`@layer sequent {${e}}`), t;
}(".sequent-stack{gap:var(--ik-space-4,1rem);flex-direction:column;display:flex}.sequent-hidden{clip-path:inset(50%);white-space:nowrap;width:1px;height:1px;position:absolute;overflow:hidden}.sequent-icon{fill:none;stroke:currentColor;stroke-width:1.8px;stroke-linecap:round;stroke-linejoin:round;width:1.5em;height:1.5em}.sequent-label{margin-bottom:calc(var(--ik-space-1,.25rem) * 1.5);font-weight:var(--ik-weight-medium,500);display:block}.sequent-error{margin:calc(var(--ik-space-1,.25rem) * 1.5) 0 0;color:var(--ik-danger-text,#a3122e);font-size:var(--ik-text-small,.875rem)}.sequent-control{box-sizing:border-box;min-width:0;min-height:var(--ik-control,2.75rem);padding:0 var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);background:var(--ik-surface,Field);color:var(--ik-text,FieldText);font:inherit;font-size:max(16px, var(--ik-text-base,1rem))}.sequent-control:focus-visible,.sequent-button:focus-visible{outline:2px solid var(--ik-focus,Highlight);outline-offset:2px}.sequent-control[aria-invalid=true]{border-color:var(--ik-danger-text,#a3122e)}.sequent-button{width:100%;min-height:var(--ik-control,2.75rem);padding:var(--ik-space-1,.25rem) var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);color:inherit;font:inherit;font-weight:var(--ik-weight-medium,500);cursor:pointer;background:0 0}.sequent-button:hover{background:var(--ik-hover,#0000000d)}.sequent-button.primary{background:var(--ik-accent,#0d796a);color:var(--ik-on-accent,#fff);border-color:#0000}.sequent-button.primary:hover{background:var(--ik-accent-hover,#0b6a5d)}.sequent-button.quiet{border-color:#0000}.sequent-button:disabled{color:var(--ik-text-muted,GrayText);cursor:not-allowed}@media (forced-colors:active){.sequent-button.primary{color:highlighttext;forced-color-adjust:none;background:highlight;border-color:highlight}}sequent-accessibility{display:block}.sequent-accessibility-button{align-items:center;gap:var(--ik-space-1,.25rem);border:0;min-height:0;padding:0;display:flex}.sequent-accessibility-button .sequent-icon{width:1.25em;height:1.25em}.sequent-accessibility{box-sizing:border-box;width:min(26rem,100% - 2rem);max-height:calc(100% - 2rem);padding:var(--ik-space-6,1.5rem);border:1px solid var(--ik-line,#d5d0c8);border-radius:var(--ik-radius-large,10px);background:var(--ik-surface,Canvas);color:var(--ik-text,CanvasText);margin:auto}.sequent-accessibility::backdrop{background:#0006}.sequent-accessibility h2,.sequent-accessibility p{margin:0}.sequent-accessibility h2{font-size:var(--ik-text-large,1.25rem)}.sequent-accessibility-setting{border:0;flex-wrap:wrap;gap:0 1.25rem;min-width:0;margin:0;padding:0;display:flex}.sequent-accessibility-setting legend{font-weight:var(--ik-weight-medium,500);padding:0}.sequent-accessibility-setting label{cursor:pointer;align-items:center;gap:.5rem;min-height:2.75rem;display:flex}.sequent-accessibility-setting input{width:1.25rem;height:1.25rem;accent-color:var(--ik-accent,#0d796a);margin:0}html[data-a11y-text-size=large]{font-size:125%!important}html[data-a11y-text-size=larger]{font-size:150%!important}html[data-a11y-text-size] body *{overflow-wrap:anywhere!important}html[data-a11y-text-spacing=wide] body :not(svg,svg *){letter-spacing:.12em!important;word-spacing:.16em!important;line-height:1.5!important}html[data-a11y-text-spacing=wide] body p{margin-bottom:2em!important}html[data-a11y-motion=reduced] *,html[data-a11y-motion=reduced] :before,html[data-a11y-motion=reduced] :after{scroll-behavior:auto!important;transition-duration:.001ms!important;animation-duration:.001ms!important;animation-iteration-count:1!important}html[data-a11y-contrast=high] .ik-root{--lightningcss-light:initial!important;--lightningcss-dark: !important;color-scheme:light!important;--ik-canvas:#fff!important;--ik-sunken:#fff!important;--ik-surface:#fff!important;--ik-raised:#fff!important;--ik-text:#000!important;--ik-text-muted:#000!important;--ik-text-faint:#000!important;--ik-line:#000!important;--ik-line-control:#000!important;--ik-accent:#000!important;--ik-accent-hover:#333!important;--ik-accent-pressed:#333!important;--ik-accent-text:#000!important;--ik-on-accent:#fff!important;--ik-focus:#000!important;--ik-danger-text:#000!important;--ik-warning-text:#000!important;--ik-success-text:#000!important;--ik-info-text:#000!important}html[data-a11y-contrast=high] body a{text-decoration:underline!important}html[data-a11y-contrast=high] body :focus-visible{outline-offset:2px!important;outline:3px solid #000!important;box-shadow:0 0 0 6px #fff!important}");
(function(e, t) {
	customElements.get(e) === void 0 && customElements.define(e, t);
})("sequent-accessibility", g), document.adoptedStyleSheets.push(_), c(s(i()));
export { g as Accessibility };
