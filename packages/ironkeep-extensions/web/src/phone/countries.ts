// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Every country with its calling code, what people dial before a number inside of the country, and
 * how many digits a mobile number has after that: `DE49/0/11`. Of several countries with one code
 * the main one comes first.
 *
 * Taken from the numbering plans in libphonenumber as intl-tel-input 23.3.2 brings them (Apache 2.0
 * and MIT).
 */
export const COUNTRIES = `
AF93/0/9 AL355/0/9 DZ213/0/9 AD376//6 AO244//9 AR54/0/11 AM374/0/8 AW297//7 AC247//5
AU61/0/9 AT43/0/9 AZ994/0/9 BH973//8 BD880/0/10 BY375/80/9 BE32/0/9 BZ501//7 BJ229//8
BT975//8 BO591//8 BA387/0/8 BW267//8 BR55//11 IO246//7 BN673//7 BG359/0/8 BF226//8 BI257//8
KH855/0/8 CM237//9 CV238//7 CF236//8 TD235//8 CL56//9 CN86/0/11 CO57//10 KM269//7 CG242//9
CD243/0/9 CK682//5 CR506//8 CI225//10 HR385/0/9 CU53/0/8 CW599//8 CY357//8 CZ420//9 DK45//8
DJ253//8 EC593/0/9 EG20/0/10 SV503//8 GQ240//9 ER291/0/7 EE372//8 SZ268//8 ET251/0/9
FK500//5 FO298//6 FJ679//7 FI358/0/9 FR33/0/9 GF594/0/9 PF689//8 GA241//8 GM220//7 GE995/0/9
DE49/0/11 GH233/0/9 GI350//8 GR30//10 GL299//6 GP590/0/9 GT502//8 GN224//9 GW245//9 GY592//7
HT509//8 HN504//8 HK852//8 HU36/06/9 IS354//7 IN91/0/10 ID62/0/9 IR98/0/10 IQ964/0/10
IE353/0/9 IL972/0/9 IT39//10 JP81/0/10 JO962/0/9 KE254/0/9 KI686//8 XK383/0/8 KW965//8
KG996/0/9 LA856/0/10 LV371//8 LB961/0/8 LS266//8 LR231/0/9 LY218/0/9 LI423//9 LT370/0/8
LU352//9 MO853//8 MG261/0/9 MW265/0/9 MY60/0/9 MV960//7 ML223//8 MT356//8 MH692//7 MQ596/0/9
MR222//8 MU230//8 MX52//10 FM691//7 MD373/0/8 MC377/0/9 MN976//8 ME382/0/8 MA212/0/9
MZ258//9 MM95/0/8 NA264/0/9 NR674//7 NP977/0/10 NL31/0/9 NC687//6 NZ64/0/9 NI505//8 NE227//8
NG234/0/10 NU683//7 NF672//6 KP850/0/10 MK389/0/8 NO47//8 OM968//8 PK92/0/10 PW680//7
PS970/0/9 PA507//8 PG675//8 PY595/0/9 PE51/0/9 PH63/0/10 PL48//9 PT351//9 QA974//8 RE262/0/9
RO40/0/9 RU7/8/10 RW250/0/9 WS685//7 SM378//8 ST239//7 SA966/0/9 SN221//9 RS381/0/9 SC248//7
SL232/0/8 SG65//8 SK421/0/9 SI386/0/8 SB677//7 SO252//8 ZA27/0/9 KR82/0/10 SS211/0/9 ES34//9
LK94/0/9 SH290//5 PM508/0/6 SD249/0/9 SR597//7 SE46/0/9 CH41/0/9 SY963/0/9 TW886/0/9
TJ992//9 TZ255/0/9 TH66/0/9 TL670//8 TG228//8 TK690//4 TO676//7 TN216//8 TR90/0/10 TM993/8/8
TV688//6 UG256/0/9 UA380/0/9 AE971/0/9 GB44/0/10 US1//10 UY598/0/8 UZ998//9 VU678//7
VE58/0/10 VN84/0/9 WF681//6 YE967/0/9 ZM260/0/9 ZW263/0/9 CA1//10 BQ599//7 CC61/0/9
GG44/0/10 KZ7/8/10 YT262/0/9 BL590/0/9 SJ47//8 VA39//10 EH212/0/9 AX358/0/9 CX61/0/9 DO1//10
IM44/0/10 MF590/0/9 JE44/0/10 PR1//10 JM1//10 AS1//10 AI1//10 AG1//10 BS1//10 BB1//10
BM1//10 VG1//10 KY1//10 DM1//10 GD1//10 GU1//10 MS1//10 MP1//10 KN1//10 LC1//10 VC1//10
SX1//10 TT1//10 TC1//10 VI1//10
`

/**
 * Countries, each before its time zones. From the time zone database (public domain), and the older
 * names that browsers still use.
 */
export const ZONES = `
AD Europe/Andorra AE Asia/Dubai AF Asia/Kabul AG America/Antigua AI America/Anguilla AL
Europe/Tirane AM Asia/Yerevan AO Africa/Luanda AR America/Argentina/Buenos_Aires
America/Argentina/Cordoba America/Argentina/Salta America/Argentina/Jujuy
America/Argentina/Tucuman America/Argentina/Catamarca America/Argentina/La_Rioja
America/Argentina/San_Juan America/Argentina/Mendoza America/Argentina/San_Luis
America/Argentina/Rio_Gallegos America/Argentina/Ushuaia America/Buenos_Aires
America/Catamarca America/Cordoba America/Jujuy America/Mendoza AS Pacific/Pago_Pago AT
Europe/Vienna AU Australia/Lord_Howe Antarctica/Macquarie Australia/Hobart
Australia/Melbourne Australia/Sydney Australia/Broken_Hill Australia/Brisbane
Australia/Lindeman Australia/Adelaide Australia/Darwin Australia/Perth Australia/Eucla AW
America/Aruba AX Europe/Mariehamn AZ Asia/Baku BA Europe/Sarajevo BB America/Barbados BD
Asia/Dhaka BE Europe/Brussels BF Africa/Ouagadougou BG Europe/Sofia BH Asia/Bahrain BI
Africa/Bujumbura BJ Africa/Porto-Novo BL America/St_Barthelemy BM Atlantic/Bermuda BN
Asia/Brunei BO America/La_Paz BQ America/Kralendijk BR America/Noronha America/Belem
America/Fortaleza America/Recife America/Araguaina America/Maceio America/Bahia
America/Sao_Paulo America/Campo_Grande America/Cuiaba America/Santarem America/Porto_Velho
America/Boa_Vista America/Manaus America/Eirunepe America/Rio_Branco BS America/Nassau BT
Asia/Thimphu BW Africa/Gaborone BY Europe/Minsk BZ America/Belize CA America/St_Johns
America/Halifax America/Glace_Bay America/Moncton America/Goose_Bay America/Blanc-Sablon
America/Toronto America/Iqaluit America/Atikokan America/Winnipeg America/Resolute
America/Rankin_Inlet America/Regina America/Swift_Current America/Edmonton
America/Cambridge_Bay America/Inuvik America/Vancouver America/Creston America/Dawson_Creek
America/Fort_Nelson America/Whitehorse America/Dawson America/Coral_Harbour CC Indian/Cocos
CD Africa/Kinshasa Africa/Lubumbashi CF Africa/Bangui CG Africa/Brazzaville CH Europe/Zurich
CI Africa/Abidjan CK Pacific/Rarotonga CL America/Santiago America/Coyhaique
America/Punta_Arenas Pacific/Easter CM Africa/Douala CN Asia/Shanghai Asia/Urumqi CO
America/Bogota CR America/Costa_Rica CU America/Havana CV Atlantic/Cape_Verde CW
America/Curacao CX Indian/Christmas CY Asia/Nicosia Asia/Famagusta CZ Europe/Prague DE
Europe/Berlin Europe/Busingen DJ Africa/Djibouti DK Europe/Copenhagen DM America/Dominica DO
America/Santo_Domingo DZ Africa/Algiers EC America/Guayaquil Pacific/Galapagos EE
Europe/Tallinn EG Africa/Cairo EH Africa/El_Aaiun ER Africa/Asmara Africa/Asmera ES
Europe/Madrid Africa/Ceuta Atlantic/Canary ET Africa/Addis_Ababa FI Europe/Helsinki FJ
Pacific/Fiji FK Atlantic/Stanley FM Pacific/Chuuk Pacific/Pohnpei Pacific/Kosrae
Pacific/Truk Pacific/Ponape FO Atlantic/Faroe Atlantic/Faeroe FR Europe/Paris GA
Africa/Libreville GB Europe/London GD America/Grenada GE Asia/Tbilisi GF America/Cayenne GG
Europe/Guernsey GH Africa/Accra GI Europe/Gibraltar GL America/Nuuk America/Danmarkshavn
America/Scoresbysund America/Thule America/Godthab GM Africa/Banjul GN Africa/Conakry GP
America/Guadeloupe GQ Africa/Malabo GR Europe/Athens GT America/Guatemala GU Pacific/Guam GW
Africa/Bissau GY America/Guyana HK Asia/Hong_Kong HN America/Tegucigalpa HR Europe/Zagreb HT
America/Port-au-Prince HU Europe/Budapest ID Asia/Jakarta Asia/Pontianak Asia/Makassar
Asia/Jayapura IE Europe/Dublin IL Asia/Jerusalem IM Europe/Isle_of_Man IN Asia/Kolkata
Asia/Calcutta IO Indian/Chagos IQ Asia/Baghdad IR Asia/Tehran IS Atlantic/Reykjavik IT
Europe/Rome JE Europe/Jersey JM America/Jamaica JO Asia/Amman JP Asia/Tokyo KE
Africa/Nairobi KG Asia/Bishkek KH Asia/Phnom_Penh KI Pacific/Tarawa Pacific/Kanton
Pacific/Kiritimati Pacific/Enderbury KM Indian/Comoro KN America/St_Kitts KP Asia/Pyongyang
KR Asia/Seoul KW Asia/Kuwait KY America/Cayman KZ Asia/Almaty Asia/Qyzylorda Asia/Qostanay
Asia/Aqtobe Asia/Aqtau Asia/Atyrau Asia/Oral LA Asia/Vientiane LB Asia/Beirut LC
America/St_Lucia LI Europe/Vaduz LK Asia/Colombo LR Africa/Monrovia LS Africa/Maseru LT
Europe/Vilnius LU Europe/Luxembourg LV Europe/Riga LY Africa/Tripoli MA Africa/Casablanca MC
Europe/Monaco MD Europe/Chisinau ME Europe/Podgorica MF America/Marigot MG
Indian/Antananarivo MH Pacific/Majuro Pacific/Kwajalein MK Europe/Skopje ML Africa/Bamako MM
Asia/Yangon Asia/Rangoon MN Asia/Ulaanbaatar Asia/Hovd MO Asia/Macau MP Pacific/Saipan MQ
America/Martinique MR Africa/Nouakchott MS America/Montserrat MT Europe/Malta MU
Indian/Mauritius MV Indian/Maldives MW Africa/Blantyre MX America/Mexico_City America/Cancun
America/Merida America/Monterrey America/Matamoros America/Chihuahua America/Ciudad_Juarez
America/Ojinaga America/Mazatlan America/Bahia_Banderas America/Hermosillo America/Tijuana
MY Asia/Kuala_Lumpur Asia/Kuching MZ Africa/Maputo NA Africa/Windhoek NC Pacific/Noumea NE
Africa/Niamey NF Pacific/Norfolk NG Africa/Lagos NI America/Managua NL Europe/Amsterdam NO
Europe/Oslo NP Asia/Kathmandu Asia/Katmandu NR Pacific/Nauru NU Pacific/Niue NZ
Pacific/Auckland Pacific/Chatham OM Asia/Muscat PA America/Panama PE America/Lima PF
Pacific/Tahiti Pacific/Marquesas Pacific/Gambier PG Pacific/Port_Moresby
Pacific/Bougainville PH Asia/Manila PK Asia/Karachi PL Europe/Warsaw PM America/Miquelon PR
America/Puerto_Rico PS Asia/Gaza Asia/Hebron PT Europe/Lisbon Atlantic/Madeira
Atlantic/Azores PW Pacific/Palau PY America/Asuncion QA Asia/Qatar RE Indian/Reunion RO
Europe/Bucharest RS Europe/Belgrade RU Europe/Kaliningrad Europe/Moscow Europe/Kirov
Europe/Volgograd Europe/Astrakhan Europe/Saratov Europe/Ulyanovsk Europe/Samara
Asia/Yekaterinburg Asia/Omsk Asia/Novosibirsk Asia/Barnaul Asia/Tomsk Asia/Novokuznetsk
Asia/Krasnoyarsk Asia/Irkutsk Asia/Chita Asia/Yakutsk Asia/Khandyga Asia/Vladivostok
Asia/Ust-Nera Asia/Magadan Asia/Sakhalin Asia/Srednekolymsk Asia/Kamchatka Asia/Anadyr RW
Africa/Kigali SA Asia/Riyadh SB Pacific/Guadalcanal SC Indian/Mahe SD Africa/Khartoum SE
Europe/Stockholm SG Asia/Singapore SH Atlantic/St_Helena SI Europe/Ljubljana SJ
Arctic/Longyearbyen SK Europe/Bratislava SL Africa/Freetown SM Europe/San_Marino SN
Africa/Dakar SO Africa/Mogadishu SR America/Paramaribo SS Africa/Juba ST Africa/Sao_Tome SV
America/El_Salvador SX America/Lower_Princes SY Asia/Damascus SZ Africa/Mbabane TC
America/Grand_Turk TD Africa/Ndjamena TG Africa/Lome TH Asia/Bangkok TJ Asia/Dushanbe TK
Pacific/Fakaofo TL Asia/Dili TM Asia/Ashgabat TN Africa/Tunis TO Pacific/Tongatapu TR
Europe/Istanbul TT America/Port_of_Spain TV Pacific/Funafuti TW Asia/Taipei TZ
Africa/Dar_es_Salaam UA Europe/Simferopol Europe/Kyiv Europe/Kiev UG Africa/Kampala US
America/New_York America/Detroit America/Kentucky/Louisville America/Kentucky/Monticello
America/Indiana/Indianapolis America/Indiana/Vincennes America/Indiana/Winamac
America/Indiana/Marengo America/Indiana/Petersburg America/Indiana/Vevay America/Chicago
America/Indiana/Tell_City America/Indiana/Knox America/Menominee America/North_Dakota/Center
America/North_Dakota/New_Salem America/North_Dakota/Beulah America/Denver America/Boise
America/Phoenix America/Los_Angeles America/Anchorage America/Juneau America/Sitka
America/Metlakatla America/Yakutat America/Nome America/Adak Pacific/Honolulu
America/Indianapolis America/Louisville UY America/Montevideo UZ Asia/Samarkand
Asia/Tashkent VA Europe/Vatican VC America/St_Vincent VE America/Caracas VG America/Tortola
VI America/St_Thomas VN Asia/Ho_Chi_Minh Asia/Saigon VU Pacific/Efate WF Pacific/Wallis WS
Pacific/Apia YE Asia/Aden YT Indian/Mayotte ZA Africa/Johannesburg ZM Africa/Lusaka ZW
Africa/Harare
`
