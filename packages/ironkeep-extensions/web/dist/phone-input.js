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
var r = "\nAD Europe/Andorra AE Asia/Dubai AF Asia/Kabul AG America/Antigua AI America/Anguilla AL\nEurope/Tirane AM Asia/Yerevan AO Africa/Luanda AR America/Argentina/Buenos_Aires\nAmerica/Argentina/Cordoba America/Argentina/Salta America/Argentina/Jujuy\nAmerica/Argentina/Tucuman America/Argentina/Catamarca America/Argentina/La_Rioja\nAmerica/Argentina/San_Juan America/Argentina/Mendoza America/Argentina/San_Luis\nAmerica/Argentina/Rio_Gallegos America/Argentina/Ushuaia America/Buenos_Aires\nAmerica/Catamarca America/Cordoba America/Jujuy America/Mendoza AS Pacific/Pago_Pago AT\nEurope/Vienna AU Australia/Lord_Howe Antarctica/Macquarie Australia/Hobart\nAustralia/Melbourne Australia/Sydney Australia/Broken_Hill Australia/Brisbane\nAustralia/Lindeman Australia/Adelaide Australia/Darwin Australia/Perth Australia/Eucla AW\nAmerica/Aruba AX Europe/Mariehamn AZ Asia/Baku BA Europe/Sarajevo BB America/Barbados BD\nAsia/Dhaka BE Europe/Brussels BF Africa/Ouagadougou BG Europe/Sofia BH Asia/Bahrain BI\nAfrica/Bujumbura BJ Africa/Porto-Novo BL America/St_Barthelemy BM Atlantic/Bermuda BN\nAsia/Brunei BO America/La_Paz BQ America/Kralendijk BR America/Noronha America/Belem\nAmerica/Fortaleza America/Recife America/Araguaina America/Maceio America/Bahia\nAmerica/Sao_Paulo America/Campo_Grande America/Cuiaba America/Santarem America/Porto_Velho\nAmerica/Boa_Vista America/Manaus America/Eirunepe America/Rio_Branco BS America/Nassau BT\nAsia/Thimphu BW Africa/Gaborone BY Europe/Minsk BZ America/Belize CA America/St_Johns\nAmerica/Halifax America/Glace_Bay America/Moncton America/Goose_Bay America/Blanc-Sablon\nAmerica/Toronto America/Iqaluit America/Atikokan America/Winnipeg America/Resolute\nAmerica/Rankin_Inlet America/Regina America/Swift_Current America/Edmonton\nAmerica/Cambridge_Bay America/Inuvik America/Vancouver America/Creston America/Dawson_Creek\nAmerica/Fort_Nelson America/Whitehorse America/Dawson America/Coral_Harbour CC Indian/Cocos\nCD Africa/Kinshasa Africa/Lubumbashi CF Africa/Bangui CG Africa/Brazzaville CH Europe/Zurich\nCI Africa/Abidjan CK Pacific/Rarotonga CL America/Santiago America/Coyhaique\nAmerica/Punta_Arenas Pacific/Easter CM Africa/Douala CN Asia/Shanghai Asia/Urumqi CO\nAmerica/Bogota CR America/Costa_Rica CU America/Havana CV Atlantic/Cape_Verde CW\nAmerica/Curacao CX Indian/Christmas CY Asia/Nicosia Asia/Famagusta CZ Europe/Prague DE\nEurope/Berlin Europe/Busingen DJ Africa/Djibouti DK Europe/Copenhagen DM America/Dominica DO\nAmerica/Santo_Domingo DZ Africa/Algiers EC America/Guayaquil Pacific/Galapagos EE\nEurope/Tallinn EG Africa/Cairo EH Africa/El_Aaiun ER Africa/Asmara Africa/Asmera ES\nEurope/Madrid Africa/Ceuta Atlantic/Canary ET Africa/Addis_Ababa FI Europe/Helsinki FJ\nPacific/Fiji FK Atlantic/Stanley FM Pacific/Chuuk Pacific/Pohnpei Pacific/Kosrae\nPacific/Truk Pacific/Ponape FO Atlantic/Faroe Atlantic/Faeroe FR Europe/Paris GA\nAfrica/Libreville GB Europe/London GD America/Grenada GE Asia/Tbilisi GF America/Cayenne GG\nEurope/Guernsey GH Africa/Accra GI Europe/Gibraltar GL America/Nuuk America/Danmarkshavn\nAmerica/Scoresbysund America/Thule America/Godthab GM Africa/Banjul GN Africa/Conakry GP\nAmerica/Guadeloupe GQ Africa/Malabo GR Europe/Athens GT America/Guatemala GU Pacific/Guam GW\nAfrica/Bissau GY America/Guyana HK Asia/Hong_Kong HN America/Tegucigalpa HR Europe/Zagreb HT\nAmerica/Port-au-Prince HU Europe/Budapest ID Asia/Jakarta Asia/Pontianak Asia/Makassar\nAsia/Jayapura IE Europe/Dublin IL Asia/Jerusalem IM Europe/Isle_of_Man IN Asia/Kolkata\nAsia/Calcutta IO Indian/Chagos IQ Asia/Baghdad IR Asia/Tehran IS Atlantic/Reykjavik IT\nEurope/Rome JE Europe/Jersey JM America/Jamaica JO Asia/Amman JP Asia/Tokyo KE\nAfrica/Nairobi KG Asia/Bishkek KH Asia/Phnom_Penh KI Pacific/Tarawa Pacific/Kanton\nPacific/Kiritimati Pacific/Enderbury KM Indian/Comoro KN America/St_Kitts KP Asia/Pyongyang\nKR Asia/Seoul KW Asia/Kuwait KY America/Cayman KZ Asia/Almaty Asia/Qyzylorda Asia/Qostanay\nAsia/Aqtobe Asia/Aqtau Asia/Atyrau Asia/Oral LA Asia/Vientiane LB Asia/Beirut LC\nAmerica/St_Lucia LI Europe/Vaduz LK Asia/Colombo LR Africa/Monrovia LS Africa/Maseru LT\nEurope/Vilnius LU Europe/Luxembourg LV Europe/Riga LY Africa/Tripoli MA Africa/Casablanca MC\nEurope/Monaco MD Europe/Chisinau ME Europe/Podgorica MF America/Marigot MG\nIndian/Antananarivo MH Pacific/Majuro Pacific/Kwajalein MK Europe/Skopje ML Africa/Bamako MM\nAsia/Yangon Asia/Rangoon MN Asia/Ulaanbaatar Asia/Hovd MO Asia/Macau MP Pacific/Saipan MQ\nAmerica/Martinique MR Africa/Nouakchott MS America/Montserrat MT Europe/Malta MU\nIndian/Mauritius MV Indian/Maldives MW Africa/Blantyre MX America/Mexico_City America/Cancun\nAmerica/Merida America/Monterrey America/Matamoros America/Chihuahua America/Ciudad_Juarez\nAmerica/Ojinaga America/Mazatlan America/Bahia_Banderas America/Hermosillo America/Tijuana\nMY Asia/Kuala_Lumpur Asia/Kuching MZ Africa/Maputo NA Africa/Windhoek NC Pacific/Noumea NE\nAfrica/Niamey NF Pacific/Norfolk NG Africa/Lagos NI America/Managua NL Europe/Amsterdam NO\nEurope/Oslo NP Asia/Kathmandu Asia/Katmandu NR Pacific/Nauru NU Pacific/Niue NZ\nPacific/Auckland Pacific/Chatham OM Asia/Muscat PA America/Panama PE America/Lima PF\nPacific/Tahiti Pacific/Marquesas Pacific/Gambier PG Pacific/Port_Moresby\nPacific/Bougainville PH Asia/Manila PK Asia/Karachi PL Europe/Warsaw PM America/Miquelon PR\nAmerica/Puerto_Rico PS Asia/Gaza Asia/Hebron PT Europe/Lisbon Atlantic/Madeira\nAtlantic/Azores PW Pacific/Palau PY America/Asuncion QA Asia/Qatar RE Indian/Reunion RO\nEurope/Bucharest RS Europe/Belgrade RU Europe/Kaliningrad Europe/Moscow Europe/Kirov\nEurope/Volgograd Europe/Astrakhan Europe/Saratov Europe/Ulyanovsk Europe/Samara\nAsia/Yekaterinburg Asia/Omsk Asia/Novosibirsk Asia/Barnaul Asia/Tomsk Asia/Novokuznetsk\nAsia/Krasnoyarsk Asia/Irkutsk Asia/Chita Asia/Yakutsk Asia/Khandyga Asia/Vladivostok\nAsia/Ust-Nera Asia/Magadan Asia/Sakhalin Asia/Srednekolymsk Asia/Kamchatka Asia/Anadyr RW\nAfrica/Kigali SA Asia/Riyadh SB Pacific/Guadalcanal SC Indian/Mahe SD Africa/Khartoum SE\nEurope/Stockholm SG Asia/Singapore SH Atlantic/St_Helena SI Europe/Ljubljana SJ\nArctic/Longyearbyen SK Europe/Bratislava SL Africa/Freetown SM Europe/San_Marino SN\nAfrica/Dakar SO Africa/Mogadishu SR America/Paramaribo SS Africa/Juba ST Africa/Sao_Tome SV\nAmerica/El_Salvador SX America/Lower_Princes SY Asia/Damascus SZ Africa/Mbabane TC\nAmerica/Grand_Turk TD Africa/Ndjamena TG Africa/Lome TH Asia/Bangkok TJ Asia/Dushanbe TK\nPacific/Fakaofo TL Asia/Dili TM Asia/Ashgabat TN Africa/Tunis TO Pacific/Tongatapu TR\nEurope/Istanbul TT America/Port_of_Spain TV Pacific/Funafuti TW Asia/Taipei TZ\nAfrica/Dar_es_Salaam UA Europe/Simferopol Europe/Kyiv Europe/Kiev UG Africa/Kampala US\nAmerica/New_York America/Detroit America/Kentucky/Louisville America/Kentucky/Monticello\nAmerica/Indiana/Indianapolis America/Indiana/Vincennes America/Indiana/Winamac\nAmerica/Indiana/Marengo America/Indiana/Petersburg America/Indiana/Vevay America/Chicago\nAmerica/Indiana/Tell_City America/Indiana/Knox America/Menominee America/North_Dakota/Center\nAmerica/North_Dakota/New_Salem America/North_Dakota/Beulah America/Denver America/Boise\nAmerica/Phoenix America/Los_Angeles America/Anchorage America/Juneau America/Sitka\nAmerica/Metlakatla America/Yakutat America/Nome America/Adak Pacific/Honolulu\nAmerica/Indianapolis America/Louisville UY America/Montevideo UZ Asia/Samarkand\nAsia/Tashkent VA Europe/Vatican VC America/St_Vincent VE America/Caracas VG America/Tortola\nVI America/St_Thomas VN Asia/Ho_Chi_Minh Asia/Saigon VU Pacific/Efate WF Pacific/Wallis WS\nPacific/Apia YE Asia/Aden YT Indian/Mayotte ZA Africa/Johannesburg ZM Africa/Lusaka ZW\nAfrica/Harare\n", i = "AF93/0/9 AL355/0/9 DZ213/0/9 AD376//6 AO244//9 AR54/0/11 AM374/0/8 AW297//7 AC247//5\nAU61/0/9 AT43/0/9 AZ994/0/9 BH973//8 BD880/0/10 BY375/80/9 BE32/0/9 BZ501//7 BJ229//8\nBT975//8 BO591//8 BA387/0/8 BW267//8 BR55//11 IO246//7 BN673//7 BG359/0/8 BF226//8 BI257//8\nKH855/0/8 CM237//9 CV238//7 CF236//8 TD235//8 CL56//9 CN86/0/11 CO57//10 KM269//7 CG242//9\nCD243/0/9 CK682//5 CR506//8 CI225//10 HR385/0/9 CU53/0/8 CW599//8 CY357//8 CZ420//9 DK45//8\nDJ253//8 EC593/0/9 EG20/0/10 SV503//8 GQ240//9 ER291/0/7 EE372//8 SZ268//8 ET251/0/9\nFK500//5 FO298//6 FJ679//7 FI358/0/9 FR33/0/9 GF594/0/9 PF689//8 GA241//8 GM220//7 GE995/0/9\nDE49/0/11 GH233/0/9 GI350//8 GR30//10 GL299//6 GP590/0/9 GT502//8 GN224//9 GW245//9 GY592//7\nHT509//8 HN504//8 HK852//8 HU36/06/9 IS354//7 IN91/0/10 ID62/0/9 IR98/0/10 IQ964/0/10\nIE353/0/9 IL972/0/9 IT39//10 JP81/0/10 JO962/0/9 KE254/0/9 KI686//8 XK383/0/8 KW965//8\nKG996/0/9 LA856/0/10 LV371//8 LB961/0/8 LS266//8 LR231/0/9 LY218/0/9 LI423//9 LT370/0/8\nLU352//9 MO853//8 MG261/0/9 MW265/0/9 MY60/0/9 MV960//7 ML223//8 MT356//8 MH692//7 MQ596/0/9\nMR222//8 MU230//8 MX52//10 FM691//7 MD373/0/8 MC377/0/9 MN976//8 ME382/0/8 MA212/0/9\nMZ258//9 MM95/0/8 NA264/0/9 NR674//7 NP977/0/10 NL31/0/9 NC687//6 NZ64/0/9 NI505//8 NE227//8\nNG234/0/10 NU683//7 NF672//6 KP850/0/10 MK389/0/8 NO47//8 OM968//8 PK92/0/10 PW680//7\nPS970/0/9 PA507//8 PG675//8 PY595/0/9 PE51/0/9 PH63/0/10 PL48//9 PT351//9 QA974//8 RE262/0/9\nRO40/0/9 RU7/8/10 RW250/0/9 WS685//7 SM378//8 ST239//7 SA966/0/9 SN221//9 RS381/0/9 SC248//7\nSL232/0/8 SG65//8 SK421/0/9 SI386/0/8 SB677//7 SO252//8 ZA27/0/9 KR82/0/10 SS211/0/9 ES34//9\nLK94/0/9 SH290//5 PM508/0/6 SD249/0/9 SR597//7 SE46/0/9 CH41/0/9 SY963/0/9 TW886/0/9\nTJ992//9 TZ255/0/9 TH66/0/9 TL670//8 TG228//8 TK690//4 TO676//7 TN216//8 TR90/0/10 TM993/8/8\nTV688//6 UG256/0/9 UA380/0/9 AE971/0/9 GB44/0/10 US1//10 UY598/0/8 UZ998//9 VU678//7\nVE58/0/10 VN84/0/9 WF681//6 YE967/0/9 ZM260/0/9 ZW263/0/9 CA1//10 BQ599//7 CC61/0/9\nGG44/0/10 KZ7/8/10 YT262/0/9 BL590/0/9 SJ47//8 VA39//10 EH212/0/9 AX358/0/9 CX61/0/9 DO1//10\nIM44/0/10 MF590/0/9 JE44/0/10 PR1//10 JM1//10 AS1//10 AI1//10 AG1//10 BS1//10 BB1//10\nBM1//10 VG1//10 KY1//10 DM1//10 GD1//10 GU1//10 MS1//10 MP1//10 KN1//10 LC1//10 VC1//10\nSX1//10 TT1//10 TC1//10 VI1//10".split(/\s+/).map((e) => {
	let [, t = "", n = "", r = "", i] = /^(..)(\d+)\/(\d*)\/(\d+)$/.exec(e) ?? [];
	return {
		id: t,
		code: n,
		trunk: r,
		digits: Number(i)
	};
}), a = (e) => i.find((t) => t.id === e?.toUpperCase());
function o(e) {
	let t;
	for (let n of r.trim().split(/\s+/)) if (n.length === 2) t = n;
	else if (n === e) return a(t);
}
function s(e, t) {
	let n = e.replace(/\D/g, ""), r = /^\D*\+/.test(e) ? n : n.startsWith("00") ? n.slice(2) : "";
	if (r !== "") {
		let e = i.filter(({ code: e }) => r.startsWith(e)), n = Math.max(...e.map(({ code: e }) => e.length)), a = e.filter(({ code: e }) => e.length === n), o = a.find(({ id: e }) => e === t?.id) ?? a[0], s = r.slice(o?.code.length ?? 0);
		return {
			country: o,
			national: o === void 0 ? s : c(s, o)
		};
	}
	if (t === void 0) return {
		country: void 0,
		national: n
	};
	let { code: a } = t;
	return {
		country: t,
		national: c(n.startsWith(a) && n.length >= a.length + t.digits ? n.slice(a.length) : n, t)
	};
}
function c(e, { trunk: t, digits: n }) {
	return t === "" || !e.startsWith(t) ? e : t === "0" || e.length > n ? e.slice(t.length) : e;
}
function l({ country: e, national: t }) {
	return t === "" ? "" : `+${e?.code ?? ""}${t}`;
}
// src/phone-input.ts
var u = "country_code", d = class extends e {
	sheet = m;
	covered({ name: e, countryName: t = u }) {
		return [e, t];
	}
	show(e) {
		let { name: t, countryName: r = u, required: i = !1 } = e, c = Intl.DateTimeFormat().resolvedOptions().timeZone, d = a(e.country) ?? o(c), m = e.value ? s(e.value, d) : {
			country: d,
			national: ""
		}, h = n("select", {
			class: "sequent-control",
			autocomplete: "tel-country-code",
			"aria-label": e.countryLabel
		}, n("option", { value: "" }, "+"), ...f(this.lang || document.documentElement.lang)), g = [e.help && "sequent-phone-help", e.error && "sequent-phone-error"], _ = n("input", {
			class: "sequent-control",
			id: "sequent-phone",
			type: "tel",
			autocomplete: "tel",
			required: i,
			value: m.national,
			"aria-invalid": !!e.error && "true",
			"aria-describedby": g.filter(Boolean).join(" ") || void 0
		}), v = n("input", {
			type: "hidden",
			name: t
		}), y = n("input", {
			type: "hidden",
			name: r
		}), b = e.pattern === void 0 ? void 0 : p(e.pattern), x = () => {
			h.value = m.country?.id ?? "", v.value = l(m), y.value = m.country?.id.toLowerCase() ?? "";
			let t = v.value !== "" && b?.test(v.value) === !1;
			_.setCustomValidity(t ? e.invalid ?? e.label : "");
		};
		_.addEventListener("input", () => {
			m = s(_.value, a(h.value)), x();
		}), _.addEventListener("change", () => {
			m.country !== void 0 && (_.value = m.national);
		}), h.addEventListener("change", () => {
			let e = a(h.value);
			m = s(m.national, e), _.value = m.national, x(), _.focus();
		});
		let S = () => {
			_.reportValidity() && this.answer({
				[t]: v.value,
				[r]: y.value
			});
		};
		e.submit !== void 0 && _.addEventListener("keydown", (e) => {
			e.key === "Enter" && (e.preventDefault(), _.dispatchEvent(new Event("change")), S());
		}), x(), this.append(n("div", { class: "sequent-stack" }, n("div", {}, n("label", {
			class: "sequent-label",
			for: "sequent-phone"
		}, e.label), n("div", {
			class: "sequent-phone",
			dir: "ltr"
		}, h, _, v, y), !!e.help && n("p", {
			class: "sequent-help",
			id: "sequent-phone-help"
		}, e.help), !!e.error && n("p", {
			class: "sequent-error",
			id: "sequent-phone-error",
			role: "alert"
		}, e.error)), e.submit !== void 0 && n("button", {
			type: "button",
			class: "sequent-button primary",
			onclick: S
		}, e.submit)));
	}
};
function f(e) {
	let t;
	try {
		t = new Intl.DisplayNames([e || navigator.language], { type: "region" });
	} catch {}
	return i.map(({ id: e, code: n }) => ({
		id: e,
		code: n,
		name: t?.of(e) ?? e
	})).sort((e, n) => e.name.localeCompare(n.name, t?.resolvedOptions().locale)).map(({ id: e, code: t, name: r }) => n("option", { value: e }, `${r} (+${t})`));
}
function p(e) {
	try {
		return RegExp(`^(?:${e})$`, "v");
	} catch {}
}
var m = function(e) {
	let t = new CSSStyleSheet();
	return t.replaceSync(`@layer sequent {${e}}`), t;
}(".sequent-stack{gap:var(--ik-space-4,1rem);flex-direction:column;display:flex}.sequent-hidden{clip-path:inset(50%);white-space:nowrap;width:1px;height:1px;position:absolute;overflow:hidden}.sequent-icon{fill:none;stroke:currentColor;stroke-width:1.8px;stroke-linecap:round;stroke-linejoin:round;width:1.5em;height:1.5em}.sequent-label{margin-bottom:calc(var(--ik-space-1,.25rem) * 1.5);font-weight:var(--ik-weight-medium,500);display:block}.sequent-error{margin:calc(var(--ik-space-1,.25rem) * 1.5) 0 0;color:var(--ik-danger-text,#a3122e);font-size:var(--ik-text-small,.875rem)}.sequent-control{box-sizing:border-box;min-width:0;min-height:var(--ik-control,2.75rem);padding:0 var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);background:var(--ik-surface,Field);color:var(--ik-text,FieldText);font:inherit;font-size:max(16px, var(--ik-text-base,1rem))}.sequent-control:focus-visible,.sequent-button:focus-visible{outline:2px solid var(--ik-focus,Highlight);outline-offset:2px}.sequent-control[aria-invalid=true]{border-color:var(--ik-danger-text,#a3122e)}.sequent-button{width:100%;min-height:var(--ik-control,2.75rem);padding:var(--ik-space-1,.25rem) var(--ik-control-pad,.875rem);border:1px solid var(--ik-line-control,#8a8580);border-radius:var(--ik-radius,6px);color:inherit;font:inherit;font-weight:var(--ik-weight-medium,500);cursor:pointer;background:0 0}.sequent-button:hover{background:var(--ik-hover,#0000000d)}.sequent-button.primary{background:var(--ik-accent,#0d796a);color:var(--ik-on-accent,#fff);border-color:#0000}.sequent-button.primary:hover{background:var(--ik-accent-hover,#0b6a5d)}.sequent-button.quiet{border-color:#0000}.sequent-button:disabled{color:var(--ik-text-muted,GrayText);cursor:not-allowed}@media (forced-colors:active){.sequent-button.primary{color:highlighttext;forced-color-adjust:none;background:highlight;border-color:highlight}}.sequent-phone{gap:var(--ik-space-2,.5rem);flex-wrap:wrap;display:flex}.sequent-phone select{flex:9rem}.sequent-phone input{flex:2 11rem}.sequent-help{margin:calc(var(--ik-space-1,.25rem) * 1.5) 0 0;color:var(--ik-text-muted,GrayText);font-size:var(--ik-text-small,.875rem)}");
{
	let e = "sequent-phone-input", t = d;
	customElements.get(e) === void 0 && customElements.define(e, t);
}
export { d as PhoneInput };
