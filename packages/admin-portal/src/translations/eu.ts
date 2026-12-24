// SPDX-FileCopyrightText: 2025 Enric Badia <enric@xtremis.com>
//
// SPDX-License-Identifier: AGPL-3.0-only
import englishTranslation, {TranslationType} from "./en"

const basqueTranslation: TranslationType = {
    translations: {
        architectApprovalPolicy: englishTranslation.translations.architectApprovalPolicy,
        configurationSigning: {
            title: "Paketeen sinaduraren konfiantza",
            description:
                "Maizter honek zein konfigurazio-pakete inportatzen dituen: paketeak sinatuta egon behar duen, bere sinadura-gakoak eta onesleen ziurtagiriek zein errotara kateatu behar duten, eta pertsona desberdinen zenbat onespen behar dituen. Hemen ziurtagiriak soilik onartzen dira, inoiz ez gakoak.",
            current: "Orain:",
            policy: "Sinadurak",
            requiredApprovals: "Beharrezko onespenak",
            requiredApprovalsHelp:
                "Pakete batek behar dituen pertsona desberdinen onespen baliodunak (0tik 16ra).",
            packageRoots: "Paketeen sinadura-erroak (PEM)",
            packageRootsHelp:
                "Paketeak sinatzen dituen gakoa jaulkitzen duten ziurtagiri-agintaritzak.",
            staffRoots: "Onesleen erroak (PEM)",
            staffRootsHelp: "Onesleen ziurtagiriak jaulkitzen dituzten ziurtagiri-agintaritzak.",
            certificates_one: "Ziurtagiri {{count}}.",
            certificates_other: "{{count}} ziurtagiri.",
            loadFile: "Kargatu PEM fitxategi bat",
            save: "Egiaztatu eta gorde",
            saved: "Gordeta. Hemendik aurrera inportazioak honen arabera egiaztatzen dira.",
            refused: "Ez da gorde: konpondu beheko arazoak.",
            invalidApprovals: "Onespenak 0 eta {{max}} arteko zenbaki osoa izan behar du.",
            noAnswer: "Plataformak ez du erantzun; ez dago jakiterik ezer gorde den.",
            states: {
                "not-configured":
                    "Konfiguratu gabe: sinatu gabeko fitxategiak inportatzen dira, sinatutako paketeak baztertzen dira",
                "optional":
                    "Aukerakoa: sinatutako paketeak egiaztatzen dira, sinatu gabekoak inportatzen dira",
                "required":
                    "Derrigorrezkoa: {{approvals}} onespeneko pakete sinatuak soilik inportatzen dira",
                "unreadable": "Irakurtezina: inportazio orok huts egiten du berriro gorde arte",
            },
            policies: {
                optional: "Aukerakoa",
                required: "Derrigorrezkoa",
            },
            columns: {
                setting: "Ezarpena",
                subject: "Gaia",
                validUntil: "Baliozkoa noiz arte",
                fingerprint: "SHA-256 hatz-marka",
                signerId: "Sinatzailearen IDa",
                name: "Izena",
                roles: "Rolak",
                keys: "Gako-pinak (SPKI SHA-256)",
            },
            minimumFormat: "Pakete-formatu zaharrena",
            formats: {
                v1: "1. formatua (sinatzaile inskribaturik gabe)",
                v2: "2. formatua (sinatzaile inskribatuak soilik)",
            },
            separation: "Azken sinatzailea",
            separations: {separate: "Onesleengandik bereizia", allowed: "Onetsi ere egin dezake"},
            loadPolicy: "Kargatu sinadura-politikaren fitxategia",
            policyDigest: "Politikaren SHA-256:",
            policyErrors: {
                "not-json": "Fitxategia ez da JSON.",
                "not-a-policy": "Fitxategia ez da sinadura-politika bat.",
                "other-tenant": "Fitxategia beste maizter batena da.",
                "no-minimum": "Politikak pakete-formatu minimoa adierazi behar du.",
                "unknown-field":
                    "Fitxategiak sinadura-politikak definitzen ez duen eremu bat du (gaizki idatzita?).",
                "no-tenant": "Fitxategiak bere tenanta adierazi behar du (tenant_id).",
            },
        },
        configurationPackage: {
            ...englishTranslation.translations.configurationPackage,
            importChoice: {
                title: "Inportatu pakete honetatik",
                help: "Aurrebistak eta aplikazioak benetan inportatzen dutena. Markatu gabeko zati bat ez da aurreikusten ez aldatzen maizter honetan, paketeak ekarri arren, eta emaitzak saltatutzat jakinarazten du. Hauek aldatzeak uneko aurrebista baztertzen du.",
                section: "Inportatu: {{section}}",
                trusteesHelp:
                    "Lehenespenez desaktibatuta. Desaktibatuta dagoen bitartean, ez da agintaririk edo agintari-gakorik erregistratzen edo aldatzen, eta paketeak agintari bati esleitzen dizkion administratzaileek aurrebista blokeatzen dute.",
                needsEvent: "Hauteskunde-gertaera behar du: hautatu lehenik haren inportazioa.",
                census: "Inportatu hauteskunde-gertaeraren errolda",
                censusHelp:
                    "Hauteskunde-gertaerarekin dator: sinatutako gertaera osorik inportatzen da, beraz bere errolda ezin da bereiz inportatu edo kanpoan utzi.",
                summary: "{{available}} ataletatik {{selected}} inportatzen",
                summarySkipped: "Saltatuak: {{sections}}",
                summaryAll: "Paketeak dakartzan atal guztiak inportatzen",
            },
            hub: {
                ...englishTranslation.translations.configurationPackage.hub,
                badge: {
                    ...englishTranslation.translations.configurationPackage.hub.badge,
                    skipped: "Saltatua",
                },
            },
            reset: {
                title: "Arrisku-eremua",
                explain:
                    "Berrezartzeak maizter hau bere lehen konfigurazio-paketearen aurreko egoerara itzultzen du: bere hauteskunde-gertaerak, hautesleak, inportatutako ezarpenak, langileen kontuak eta erabiltzen dituzten fitxategiak ezabatzen dira, paketea eta bere sinatzaile-zerrenda berriro inportatu ahal izateko. Maizterraren erregistroa eta berrezarpen honen arrastoa gordetzen dira.",
                unfinished:
                    "Maizter honen berrezarpen batek ez zuen amaitu. Maizterrak ez du aldaketarik onartzen amaitu arte: exekutatu berriro amaitzeko.",
                noBaseline:
                    "Ez zen maizter honen inportazio aurreko egoera erregistratu: lehen konfigurazio-paketea berrezarpenak egon aurretik inportatu zen, edo ordurako hauteskunde-gertaera bat zuen. Berrezarpenak sortu berri den maizter baten egoerara itzultzen du.",
                open: "Berrezarri maizterra…",
                finish: "Amaitu berrezarpena…",
                dialogTitle: "Berrezarri maizterra",
                loading: "Berrezarpen batek zer ezabatuko lukeen egiaztatzen…",
                running:
                    "Maizterra berrezartzen. Minutu batzuk iraun ditzake; mantendu leiho hau irekita emaitza ikusteko.",
                succeeded:
                    "Maizterra berrezarri da. Konfigurazio-paketea eta bere sinatzaile-zerrenda berriro inporta ditzakezu.",
                failed: "Berrezarpenak ez du amaitu. Maizterra blokeatuta geratzen da berrezarpen batek amaitu arte: exekutatu berriro.",
                failedUnchanged:
                    "Berrezarpena ezer aldatu aurretik baztertu da: maizterra ez dago blokeatuta.",
                previewFailed: "Ezin izan da irakurri berrezarpen batek zer ezabatuko lukeen.",
                retry: "Saiatu berriro",
                unknown:
                    "Ezin da berrezarpenaren aurrerapena irakurri, beraz ez dakigu amaitu den. Egiaztatu berriro, edo itxi eta ireki berriro orri hau.",
                checkAgain: "Egiaztatu berriro",
                willDelete:
                    "Honek {{events}} hauteskunde-gertaera eta {{rows}} erregistro ezabatzen ditu, beren hautesle, boto-txartel, erregistro, fitxategi eta sarbide-domeinuekin. Ezin da desegin.",
                keeps: "Gordetzen dira: maizterra bera, bere erregistroa, bere sinadura-konfigurazioa eta lehen konfigurazio-paketearen aurretik zituen langileen kontuak eta ezarpenak.",
                keepsNewTenant:
                    "Gordetzen dira: maizterra bera, bere erregistroa, bere sinadura-konfigurazioa eta lehen konfigurazio-paketearen aurretik sortutako langileen kontuak. Bere ezarpenak, irudia eta saio-hasierako taldeak eta testuak maizter berri batenetara itzultzen dira.",
                gold: "Berrezartzeko Gold bidez egiaztatu behar duzu: berretsi zure bigarren faktorearekin (autentifikazio-aplikazioaren kodea edo sarbide-gakoa). Itzultzean, berrezartzea hasiko da oraindik baimenduta badago.",
                goldIncomplete:
                    "Gold egiaztapena ez da osatu, beraz ez da ezer berrezarri. Egiaztatu berriro Gold bidez berrezartzeko.",
                confirmWithGold: "Egiaztatu Gold bidez eta berrezarri",
                erasePhrase:
                    "Boto-txartelak eman edo hautestontziak zigilatu dira. Horiek ere ezabatzeko, idatzi {{phrase}}",
                otherTenants:
                    "Hau administrazio-maizterra da. Beste maizterrak dauden bezala gordetzen dira eta funtzionatzen jarraitzen dute. Horietako batzuk berrezartze honekin ezabatzeko, dauzkaten guztiarekin, markatu itzazu:",
                deleteTenant:
                    "Ezabatu {{slug}}: {{events}} hauteskunde-gertaera, {{rows}} gordetako erregistro",
                tenantRefusals: "Ezin da orain ezabatu: {{reasons}}",
                deletesTenants:
                    "Berrezartzeak {{count}} maizter ere ezabatzen ditu, dauzkaten guztiarekin. Ezin da desegin.",
                deleteTenantLabel: "Idatzi {{slug}} maizter hau ezabatzeko",
                confirmLabel: "Idatzi {{phrase}} berresteko",
                votingOpenIn: "Irekita: {{elections}}",
                ballotsIn:
                    "{{event}}, {{election}}: {{cast}} boto-txartel emanda, {{sealed}} hautestontzi zigilatuta",
                ballotsInDeletedEvents:
                    "Ezabatutako hauteskunde-gertaerak: {{cast}} boto-txartel emanda",
                confirm: "Berrezarri maizterra",
                cancel: "Utzi",
                close: "Itxi",
                noTask: "Zerbitzariak ez du berrezarpen-zeregina itzuli.",
                refusal: {
                    disabled: "Berrezarpenak desaktibatuta daude hedapen honetan.",
                    other_tenant: "{{tenant}} maizterra: {{reason}}",
                    operator_provisioned:
                        "Hedapenaren operadoreak konfiguratu du ({{tables}}), beraz ezin da ezabatu.",
                    nothing_to_reset: "Oraindik ez da ezer inportatu maizter honetan.",
                    task_running: "Itxaron martxan dagoen zereginak amaitu arte: {{name}}.",
                    voting_open: "Bozketa irekita dago {{event}} gertaeran. Itxi lehenik.",
                    locked_down: "{{event}} blokeatuta dago.",
                    ballots:
                        "Boto-txartelak eman ({{cast}}) edo hautestontziak zigilatu ({{sealed}}) dira. Hedapen honek ez du horiek ezabatzea onartzen.",
                    ballots_overridable:
                        "Boto-txartelak eman ({{cast}}) edo hautestontziak zigilatu ({{sealed}}) dira. Idatzi beheko esaldia horiek ere ezabatzeko.",
                    ballots_unknown:
                        "Orain ezin dira bere boto-txartelak zenbatu, eta ez dakigu ezabatzeak zer ezabatuko lukeen. Saiatu berriro geroago.",
                    caller_access: {
                        groups_deleted:
                            "Zure kontuak berrezarpenak ezabatzen dituen taldeetatik du sarbidea ({{groups}}). Eskatu gordetzen diren taldeetatik sarbidea duen administratzaile bati maizterra berrezartzeko.",
                        roles_lost:
                            "Zure kontuak orain bere taldeek ematen dizkioten rolak galduko lituzke ({{roles}}). Eskatu rol horiek gordetzen dituen administratzaile bati maizterra berrezartzeko.",
                        emails_held:
                            "Erabiltzaile batzuek lehen inportazioaren aurretik beste erabiltzaile batzuenak ziren helbide elektronikoak dituzte ({{emails}}), eta berrezarpenak ezin ditu askatu. Aldatu erabiltzaile horien helbideak, eta berrezarri berriro.",
                    },
                },
            },
        },
        ballotPrivacy: englishTranslation.translations.ballotPrivacy,
        readiness: {
            close: "Itxi",
            action: "Prestasuna egiaztatu",
            title: "Hauteskundeen prestasuna",
            description:
                "Alderatu ekitaldi ofizial hau amaitutako entsegu batekin. Egiaztapena gainditzean, sinatutako froga ekitaldi ofizialaren erregistroan gordetzen da.",
            testedEvent: "Probatutako ekitaldia",
            archived: "Artxibatuta",
            noEvents: "Ez dago beste ekitaldirik erabilgarri",
            retry: "Saiatu berriro",
            eventsError: "Ezin izan dira hauteskunde-ekitaldiak kargatu.",
            run: "Exekutatu egiaztapena",
            running: "Prestasuna egiaztatzen…",
            error: "Ezin izan da egiaztapena osatu. Begiratu erregistroa berriro saiatu aurretik; erantzuna galdu egin daiteke froga gorde ondoren.",
            refused: "Zerbitzariak egiaztapena baztertu du ezer erregistratu aurretik.",
            labels: {
                preflight:
                    "Ez dituzu baimen-etiketa hauek: {{labels}}. Egiaztapena baztertu egingo litzateke, beraz oraindik ezin da exekutatu.",
                list: "Iritsi ezin dituzun hauteskundeak",
                election: "{{election}} ({{event}}): {{label}} etiketa",
                fix: "Eskatu erabiltzaile-kudeatzaile bati {{labels}} administratzaile honi ematea (Erabiltzaileak, Baimen-etiketak), eta hasi saioa berriro.",
                refused:
                    "Ez dituzu baimen-etiketa hauek: {{labels}}. Egiaztapena baztertu da ezer erregistratu aurretik.",
                refusedUnnamed:
                    "Ez dituzu bi gertaeretako hauteskunde guztien baimen-etiketak. Egiaztapena baztertu da ezer erregistratu aurretik.",
            },
            downloadError: "Ezin izan da txostena deskargatu. Saiatu berriro.",
            success:
                "Prestasuna egiaztatuta. Sinatutako froga ekitaldi ofizialaren erregistroan gorde da.",
            failed: "Prestasun-egiaztapenak huts egin du. Konpondu huts egindako egiaztapenak eta errepikatu. Ez da prestasun-sarrerarik gorde.",
            download: "Deskargatu JSON txostena",
            snapshot:
                "Txosten hau une bateko egoera da. Errepikatu aldaketa garrantzitsuen ondoren; ez du ekitaldia izozten, eta ez du baimen operatiboa ordezkatzen.",
            results: "Egiaztapenen emaitzak",
            condition: "Zerbitzariak egiaztatutako baldintza",
            noDetail: "Zerbitzariak ez du egiaztapen honi buruzko xehetasun gehiagorik eman.",
            reasons: "Zergatik huts egin duen",
            noArea: "eremurik gabe edo eremu ezezagun batean",
            peer: {
                ambiguous:
                    "Hainbat gertaerak dute {{externalId}} kanpoko IDa; beraz, ez da bat ere aurrez hautatu. Aukeratu gertaera zuzena bere IDaren bidez.",
                refused:
                    "{{event}} ezin da konparazio honetako {{slot}} gertaera izan: {{reason}}. Aukeratu beste gertaera edo konparazio bat.",
                signed: "bere pakete sinatuak {{role}} gisa inportatu zuen",
                externalId: "bere {{externalId}} kanpoko IDak {{role}} gisa markatzen du",
                pending:
                    "Bi gertaerak sinatutako paketeek nola inportatu zituzten irakurtzen. Ezagutzen denean exekutatu ahal izango da konparazioa.",
                unresolved:
                    "Ezin izan da irakurri gertaera hauek sinatutako paketeek nola inportatu zituzten; beraz, konparazioa ezin da exekutatu. Saiatu berriro edo aukeratu beste gertaera bat.",
                roles: {
                    finalTest: "azken proba bat",
                    ert: "ERT entsegu bat",
                },
            },
            rehearsal: {
                label: "Konparazioa",
                readOnly:
                    "Irakurtzeko soilik den entsegu-konparazioa. Ez da ezer idazten gertaeretan eta ez da prestutasunik erregistratzen.",
                modes: {
                    production: "Ekoizpen-prestutasuna (sinatua)",
                    rehearsal_ert_stl: "Entsegua: ERT eta STL (irakurtzeko soilik)",
                    rehearsal_official_ert: "Entsegua: ofiziala eta ERT (irakurtzeko soilik)",
                    rehearsal_official_stl: "Entsegua: ofiziala eta STL (irakurtzeko soilik)",
                },
                roles: {
                    official: "Gertaera ofiziala",
                    tested: "Probako gertaera",
                    ert: "ERT gertaera",
                    stl: "STL gertaera",
                },
                verdicts: {
                    consistent: "Entsegu-konparazioa koherentea da. Ez da prestutasun-egiaztapena.",
                    inconsistent:
                        "Entsegu-konparazioa ez da koherentea. Konpondu aurkikuntzak eta exekutatu berriro.",
                    not_verified:
                        "Egiaztatu gabe. Eskuragarri dagoen ebidentziak ezin du konparazio hau frogatu.",
                },
                chips: {
                    consistent: "Koherentea",
                    inconsistent: "Ez koherentea",
                    not_verified: "Egiaztatu gabe",
                },
                checks: {
                    configuration: "Onartutako konfigurazio sinatu bera, bereiz inportatua",
                    own_census: "Gertaera bakoitzaren errolda ziurtatua",
                    census_subset: "STL errolda errolda ofizialaren azpimultzoa da",
                    lifecycle: "Bizi-zikloa: ofiziala ukitu gabe, entseguak itxita",
                    seal: "Entsegu bakoitzaren argitalpena eta zigiluak",
                },
                findings: {
                    revision_not_distinct:
                        "Bi gertaerek {{revision}} pakete-berrikuspena dute; bakoitzak bereiz inportatutako berrikuspena behar du.",
                    subset_area_exceeds:
                        "STL erroldak {{stl}} hautesle ditu {{area}} eremuan, errolda ofizial ziurtatuaren {{official}} baino gehiago.",
                    subset_not_verified:
                        "Azpimultzoa egiaztatu gabe: inportazio ziurtatuek fitxategi-hashak eta eremuko zenbaketak soilik erregistratzen dituzte. Ez dago hautesle-identitate egonkorrik, kidetza-erregistro ziurtaturik edo STL hautesleen hautaketa onarturik STL hautesle bakoitza hautesle ofiziala dela frogatzeko.",
                },
            },
            eventRoles: {
                official: "ofiziala",
                tested: "probakoa",
                both: "biak",
                ert: "ERT",
                stl: "STL",
            },
            scope: {
                event: "Gertaera ({{event}})",
                election: "{{election}} hauteskundea",
            },
            certification: {
                declared_sha256_missing: "ez da SHA-256rik adierazi",
                declared_sha256_mismatch: "adierazitako SHA-256a ez dator bat fitxategiarenarekin",
                no_counts: "ez du hautesleik eremuka",
                blank_area: "hautesle batzuek ez dute eremurik",
                invalid_sha256: "bere SHA-256a ez da baliozkoa",
            },
            findings: {
                same_event: "Gertaera ofiziala eta probakoa gertaera bera dira.",
                configuration_missing:
                    "Gertaera ({{event}}) ez da konfigurazio-pakete sinatu batetik inportatu.",
                configuration_incomplete:
                    "Gertaera ofizialaren konfigurazio sinatuak ez du baliozko baliorik «{{field}}» eremurako.",
                external_id_mismatch:
                    "Gertaerak konfigurazio desberdinetatik datoz: {{official}} (ofiziala) eta {{tested}} (probakoa).",
                content_mismatch:
                    "Eduki sinatua desberdina da: SHA-256 {{official}} (ofiziala) eta {{tested}} (probakoa).",
                approvers_mismatch:
                    "Onartzaile egiaztatuak desberdinak dira: {{only_official}} gertaera ofizialean bakarrik eta {{only_tested}} probakoan bakarrik.",
                areas_mismatch: "{{area}} gertaeraren ({{event}}) eduki sinatuan bakarrik dago.",
                voter_import_missing:
                    "Gertaerak ({{event}}) ez du hautesleen inportazio ziurtaturik.",
                voter_import_in_progress:
                    "Hautesleen inportazio bat abian dago oraindik gertaeran ({{event}}).",
                voter_file_not_certified:
                    "Gertaeraren ({{event}}) hautesleen azken inportazioa ez dago ziurtatuta: {{reason}}.",
                voter_receipt_not_signed:
                    "Gertaeraren ({{event}}) erregistroak ez du {{import_id}} hautesle-inportazioari dagokion sarrera sinaturik.",
                registry_count_changed:
                    "Gertaerak ({{event}}) {{current}} hautesle ditu orain {{area}} eremuan, baina inportazio ziurtatuak {{imported}} ditu.",
                voter_area_not_configured:
                    "Gertaeraren ({{event}}) hautesle ziurtatuen artean {{area}} dago, eta hori ez dago bere eduki sinatuan.",
                voter_file_mismatch:
                    "Hautesleen fitxategi ziurtatuak desberdinak dira: SHA-256 {{official}} (ofiziala) eta {{tested}} (probakoa).",
                voter_count_mismatch:
                    "Fitxategi ziurtatuak desberdinak dira {{area}} eremuan: {{official}} hautesle (ofiziala) eta {{tested}} (probakoa).",
                ballots_present: "Gertaera ofizialak {{count}} boto-paper gordeta ditu.",
                received_ballots_present:
                    "Gertaera ofizialak {{count}} boto-paper jaso ditu berrikusteko.",
                tally_sessions_present: "Gertaera ofizialak {{count}} zenbaketa-saio ditu.",
                status_missing: "{{scope}}: ez du bozketa-egoerarik.",
                voting_started: "{{scope}}: {{channel}} kanala {{status}} egoeran dago.",
                voting_dates_recorded:
                    "{{scope}}: {{channel}} kanalak bozketa-datak erregistratuta ditu.",
                lifecycle_unverifiable:
                    "{{scope}}: ez du botorik ez bozketa-egoerarik, edo bere bizi-zikloak sor ezin dezakeen egoera bat du: ezin da egiaztatu bozketarik izan duen.",
                no_elections: "Gertaerak ({{event}}) ez du hauteskunderik.",
                publication_missing: "Gertaerak ({{event}}) ez du argitalpen aktiborik.",
                publication_mismatch:
                    "Gertaeraren ({{event}}) argitaratutako {{design_count}} boto-paper diseinuak ez dira zehazki argitaratzen dituzten hauteskundeen diseinu sinatuak.",
                publication_empty:
                    "Ezin izan dira gertaeraren ({{event}}) argitaratutako boto-paper diseinuak konfigurazio sinatu batekin egiaztatu.",
                channels_open: "{{scope}}: bozketa ireki zen eta oraindik ez da guztiz itxi.",
                seal_at_close_off: "Probako gertaerak ez ditu hautestontziak zigilatzen ixtean.",
                no_expected_boxes: "{{scope}}: ez dago zigilatzeko hautestontzirik.",
                no_election_voted:
                    "Gertaerako ({{event}}) hauteskunde batek ere ez du bozketa ireki.",
                boxes_unsealed:
                    "Probako gertaeraren {{election}} hauteskundeak zigilatu gabeko {{unsealed}} hautestontzi ditu.",
            },
        },
        plugins: {
            title: "Pluginak",
            description:
                "Pluginak bertsio honetan daude. Bat aktibatzean, bere menu-elementua eta baimenak gehitzen dira maizter honetarako; desaktibatzean ezkutatu egiten da, eta bere datuak eta baimenak gordetzen dira.",
            enabled: "Aktibatuta",
            disabled: "Desaktibatuta",
            compatible: "Bateragarria",
            incompatible: "Gordetako datuek bertsio berriagoa behar dute",
            api: "Pluginen APIa {{major}}",
            permissions: "Baimenak",
            adminGroup: "admin taldeari ematen zaizkio aktibatzean",
            enable: "Aktibatu",
            disable: "Desaktibatu",
            confirmEnableTitle: "{{name}} aktibatu?",
            confirmDisableTitle: "{{name}} desaktibatu?",
            confirmEnable:
                "{{name}} bere baimenak dituzten erabiltzaileen menuan agertzen da. Bere baimenak maizter honetan sortzen dira eta admin taldeari ematen zaizkio.",
            confirmDisable:
                "{{name}} ezkutatu egiten da eta bere eskaerak ukatu egiten dira. Bere datuak, historia eta baimenak gordetzen dira, eta maizterrean ez da beste ezer aldatzen.",
            confirm: "Berretsi",
            noPermission: "Pluginak aldatzeko tenant-write baimena behar da.",
            retry: "Saiatu berriro",
            loading: "Pluginak kargatzen…",
            signIn: "Hasi saioa hautatutako maizterrean bere pluginak erabiltzeko.",
            unavailable: "Plugin hau ez dago bertsio honetan.",
            incompatibleRoute:
                "Plugin honen gordetako datuek bertsio berriagoa behar dute. Bere datuak ez dira aldatu.",
            disabledRoute:
                "{{name}} ez dago aktibatuta maizter honetarako. Maizterraren administratzaile batek Ezarpenak → Pluginak atalean aktiba dezake.",
            forbidden: "Ez duzu {{name}} erabiltzeko baimenik.",
        },
        projects: {
            title: "Proiektuak",
            subtitle:
                "Planifikatu maizterraren lana denbora-lerro batean. Proiektuek ez dituzte inoiz hauteskunde-egutegiak aldatzen.",
            cancel: "Utzi",
            retry: "Saiatu berriro",
            loading: "Kargatzen…",
            list: {
                create: "Proiektu berria",
                import: "Inportatu",
                emptyTitle: "Oraindik ez dago proiekturik",
                emptyHelp:
                    "Sortu proiektu bat, edo inportatu beste proiektu batetik esportatutako CSV fitxategi bat.",
                emptyViewer: "Ez da proiekturik sortu maizter honetan.",
                active_one: "Aktiboak ({{count}})",
                active_other: "Aktiboak ({{count}})",
                archived_one: "Artxibatuak ({{count}})",
                archived_other: "Artxibatuak ({{count}})",
                name: "Izena",
                dates: "Datak",
                tasks: "Zereginak",
                timezone: "Ordu-zona",
                updated: "Azken aldaketa",
                updatedBy: "{{at}} · {{actor}}",
                archivedChip: "Artxibatua",
                noneInTab: "Ez dago proiekturik hemen.",
            },
            create: {
                title: "Proiektu berria",
                name: "Proiektuaren izena",
                timezone: "Ordu-zona",
                timezoneHelp:
                    "Proiektuko data guztiak IANA ordu-zona honetan sartzen eta erakusten dira.",
                submit: "Sortu proiektua",
            },
            import: {
                title: "Inportatu proiektu bat",
                help: "Inportatzeak beti proiektu berri bat sortzen du. Erabili UTF-8 CSV fitxategi bat {{columns}} zutabeekin, proiektu batetik esportatzen den bezala, data bakoitzean UTC desplazamendu batekin. Ez da ezer gordetzen proiektua sortu arte.",
                choose: "Aukeratu CSV fitxategia",
                noFile: "Ez da fitxategirik aukeratu",
                fileLimit: "Fitxategiak gehienez 1 MiB izan behar du.",
                invalidFile: "Fitxategia ez da baliozko UTF-8 testua.",
                valid_one: "{{count}} zeregin inportatzeko prest dago.",
                valid_other: "{{count}} zeregin inportatzeko prest daude.",
                invalid_one:
                    "{{total}} errenkadatatik {{count}}ek erroreak ditu. Zuzendu fitxategia eta aukeratu berriro.",
                invalid_other:
                    "{{total}} errenkadatatik {{count}}k erroreak dituzte. Zuzendu fitxategia eta aukeratu berriro.",
                previewTable: "Inportazioaren aurrebista",
                line: "Lerroa",
                result: "Egiaztapena",
                rowValid: "Prest",
                commit: "Sortu proiektua",
            },
            package: {
                open: "Konfigurazio-paketetik",
                title: "Konfigurazio-pakete baten egutegia planifikatu",
                help: "Aukeratu sinatutako konfigurazio-paketea (.zip). Zerbitzariak sinadura egiaztatzen du eta handik hartzen ditu egutegia, berrikuspena eta laburpena. Geroagoko berrikuspen bat inportatzeak proiektu bera eguneratzen du: inportatutako datak aldatzen dira, eta egoera, oharrak eta pertsonek gehitutako zereginak mantentzen dira. Ez da ezer gordetzen inportatu arte.",
                nameHelp: "Paketeak oraindik proiekturik ez duenean bakarrik erabiltzen da.",
                timezoneHelp:
                    "Egutegiak ordu-eremu bat baino gehiago adierazten dituenean bakarrik behar da.",
                choose: "Aukeratu paketea",
                encrypted: "Pakete zifratua da (.ezip). Aukeratu sinatutako ZIPa.",
                uploadFailed: "Ezin izan da paketea igo.",
                useApplied: "Erabili Ezarpenetan aplikatutako paketea",
                applied: "Ezarpenetan aplikatua: {{date}} (SHA-256 {{sha}}…)",
                noneApplied:
                    "Oraindik ez da konfigurazio-paketerik aplikatu Ezarpenetan. Aplikatu han lehenik; pakete enkriptatuak han desblokeatzen dira.",
                preview: "Aurrebista",
                stale: "Balioak aldatu dira. Egin aurrebista berriro inportatu aurretik.",
                create: "«{{name}}» proiektua sortzen du {{revision}}. berrikuspenetik.",
                update: "«{{name}}» proiektua eguneratzen du {{from}}. berrikuspenetik {{revision}}. berrikuspenera.",
                noChanges:
                    "Proiektua dagoeneko bat dator pakete honekin; inportatzeak ez du ezer aldatzen.",
                counts: "{{create}} berri, {{update}} eguneratuta, {{unchanged}} aldaketarik gabe, {{delete}} kenduta.",
                kept_one: "Pertsonek gehitutako {{count}} zeregin mantentzen da.",
                kept_other: "Pertsonek gehitutako {{count}} zeregin mantentzen dira.",
                source: "{{key}} paketea · {{sha}}…",
                invalid: "Ezin da egutegia inportatu:",
                line: "{{line}}. lerroa: {{message}}",
                table: "Egutegiaren aldaketak",
                when: "Noiz",
                change: "Aldaketa",
                commit: "Inportatu egutegia",
                changes: {
                    create: "Berria",
                    update: "Eguneratua",
                    unchanged: "Aldaketarik gabe",
                    delete: "Kendua",
                },
            },
            detail: {
                timezone: "Data eta ordu guztiak {{timezone}} zonan daude.",
                export: "Esportatu",
                archive: "Artxibatu",
                restore: "Leheneratu",
                addTask: "Gehitu zeregina",
                viewOnly:
                    "Irakurtzeko soilik. Zereginak aldatzeko projects-write baimena behar da.",
                archivedNotice:
                    "Proiektu hau artxibatuta dago. Leheneratu bere zereginak aldatzeko.",
            },
            notices: {
                saved: "«{{title}}» gorde da.",
                moved: "«{{title}}» gorde da: {{start}} – {{end}}.",
                deleted: "«{{title}}» ezabatu da.",
                archived: "Proiektua artxibatu da.",
                restored: "Proiektua leheneratu da.",
                minSpan:
                    "Zeregin batek ezin du minutu bat baino gutxiago iraun. Amaiera hasieraren ondoren geratzen da.",
                moveConflict:
                    "«{{title}}» ez da mugitu: {{actor}}(e)k aldatu du bitartean. Denbora-lerroak haren bertsioa erakusten du orain.",
            },
            panel: {
                details: "Zereginaren xehetasunak",
                edit: "Editatu zeregina",
                add: "Gehitu zeregina",
                close: "Itxi zereginaren xehetasunak",
                hint: "Hautatu zeregin bat denbora-lerroan bere xehetasunak bere errenkadaren azpian ikusteko.",
                noTasks: "Proiektu honek ez du zereginik oraindik.",
            },
            conflict: {
                body: "Beste norbaitek aldatu du zeregin hau ({{actor}}, {{at}}). Zure aldaketak hemen daude oraindik. Berrikusi bere bertsioa berriro gorde aurretik.",
                load: "Kargatu bere bertsioa",
            },
            unsaved: {
                body: "Gorde gabeko aldaketak dituzu. Gorde itzazu, edo baztertu {{action}}.",
                keep: "Jarraitu editatzen",
                discard: "Baztertu aldaketak",
                actions: {
                    open: "«{{title}}» irekitzeko",
                    add: "zeregin berri bat gehitzeko",
                    leave: "proiektuetara itzultzeko",
                    close: "zeregina ixteko",
                    state: "proiektua aldatzeko",
                },
            },
            deleteDialog: {
                title: "Zeregina ezabatu?",
                body: "«{{title}}» proiektutik kentzen da. Bere aldaketen historia gordetzen da.",
                confirm: "Ezabatu",
            },
            history: {
                task: "Aldaketen historia",
                project: "Proiektuaren historia",
                empty: "Oraindik ez da aldaketarik erregistratu.",
                more: "Erakutsi aldaketa zaharragoak",
                by: "{{actor}} · {{at}}",
                actions: {
                    create: "Sortua {{subject}}",
                    update: "Aldatua {{subject}}",
                    delete: "Ezabatua {{subject}}",
                    import_one: "{{count}} zeregin inportatu da",
                    import_other: "{{count}} zeregin inportatu dira",
                    export: "CSV gisa esportatua",
                    other: "{{action}}",
                },
            },
            editor: {
                title: "Izenburua",
                type: "Mota",
                status: "Egoera",
                start: "Hasiera",
                end: "Amaiera",
                at: "Data eta ordua",
                notes: "Oharrak",
                order: "Ordena",
                orderHelp:
                    "Zereginak ordenaren arabera zerrendatzen dira, gero hasieraren arabera.",
                timezoneNote: "Orduak {{timezone}} zonan daude.",
                offset: "UTC{{offset}}",
                localTime: {
                    invalid: "Sartu 1900 eta 2200 arteko data eta ordu bat.",
                    skipped:
                        "Ordu hau ez da existitzen {{timezone}} zonan: erlojuek saltatu egiten dute. Aukeratu beste ordu bat.",
                    repeated:
                        "Ordu hau bi aldiz gertatzen da {{timezone}} zonan. Aukeratu zein den.",
                },
                chooseInstant: "Zein aldi",
                instantChoice: "UTC{{offset}} orduan",
                saving: "Gordetzen…",
                toFix_one: "{{count}} eremu zuzendu behar da",
                toFix_other: "{{count}} eremu zuzendu behar dira",
                save: "Gorde",
                delete: "Ezabatu",
                scheduleNote:
                    "Zeregin hau pakete baten programaziotik dator. Programazioaren hurrengo inportazioak bere izenburua, mota eta datak berrezartzen ditu.",
            },
            validation: {
                title: "Sartu gehienez 200 karaktereko izenburu bat.",
                offset: "Sartu baliozko datak.",
                range: "Amaierak hasieraren ondoren izan behar du.",
                milestone: "Mugarri batek ez du amaierarik.",
                notes: "Oharrek gehienez 16.000 karaktere izan behar dituzte.",
                order: "Ordenak 0 eta 1.000.000 arteko zenbaki osoa izan behar du.",
            },
            status: {
                not_started: "Hasi gabe",
                in_progress: "Abian",
                done: "Eginda",
            },
            type: {
                task: "Zeregina",
                milestone: "Mugarria",
            },
            units: {
                days_one: "{{count}} egun",
                days_other: "{{count}} egun",
                hours_one: "{{count}} h",
                hours_other: "{{count}} h",
                minutes_one: "{{count}} min",
                minutes_other: "{{count}} min",
            },
            timeline: {
                title: "Denbora-lerroa",
                tasks_one: "{{count}} zeregin",
                tasks_other: "{{count}} zeregin",
                empty: "Oraindik ez dago zereginik.",
                editHelp:
                    "Seinalatu edo fokatu zeregin bat laburpen bat ikusteko; hautatu bere errenkadaren azpian editatzeko, edo sakatu F2 izena aldatzeko. Arrastatu barra bat edo erabili ← → 24 ordu mugitzeko; arrastatu bere hasierako edo amaierako ertza, edo gehitu Maius geziei, mutur bat aldatzeko.",
                viewHelp:
                    "Seinalatu edo fokatu zeregin bat laburpen bat ikusteko. Hautatu bere xehetasunak behean ikusteko.",
                touchEditHelp:
                    "Ukitu zeregin bat bere errenkadaren azpian editatzeko. Arrastatu barra bat egun osoak mugitzeko, edo hautatutako barra baten ertza hasiera edo amaiera aldatzeko.",
                touchViewHelp: "Ukitu zeregin bat bere xehetasunak behean ikusteko.",
                taskLabel: "{{title}}, {{start}} - {{end}}, {{status}}",
                milestoneLabel: "{{title}}, mugarria {{at}}, {{status}}",
                previewEdit: "Egin klik edo sakatu Sartu editatzeko, F2 izena aldatzeko",
                previewView: "Egin klik edo sakatu Sartu xehetasunak ikusteko",
                resizeStart: "Arrastatu hasiera aldatzeko",
                resizeEnd: "Arrastatu amaiera aldatzeko",
                renameLabel: "Aldatu «{{title}}» izena. Sartu: gorde; Ihes: utzi.",
                addTask: "Zeregin berria",
                addMilestone: "Mugarri berria",
                untitled: "Izenbururik gabe",
                unsaved: "gorde gabe",
                unsavedLabel: "{{label}}; gorde gabeko aldaketak, izenburua «{{title}}»",
                fromSchedule: "Programaziotik",
                dragReadout: "Askatu gordetzeko. Ihes: utzi.",
            },
        },
        philippinePassport: "Filipinetako Pasaportea",
        seamanBook: "Marinoaren Liburua",
        philSysID: "PhilSys IDa",
        iBP: "Filipinetako Abokatu Bategindua (IBP)",
        driversLicense: "Gidabaimena",
        loading: "Kargatzen...",
        loadingDataProvider: "Datu hornitzailea kargatzen...",
        loadingTenantLook: "Kargatzen...",
        tallySheetImport: {
            title: "Eskrutinio-akten inportazioak",
            subtitle:
                "Inportatu ES&S edo CSV eskrutinio-akten fitxategiak, aurreikusi sortutako hautetsontziak eta onartu eskrutinio-aktak sortu aurretik.",
            createTitle: "Inportatu eskrutinio-aktak",
            detailTitle: "Eskrutinio-aktaren inportazioa",
            empty: "Oraindik ez dago eskrutinio-akten inportaziorik.",
            emptyBody:
                "Hasi hauteskunde ekitaldi honetarako ES&S Enhanced XML edo CSV kanoniko fitxategi bat inportatuz.",
            sourceFormat: {
                ESS_ENHANCED_XML: "ES&S Enhanced XML",
                CANONICAL_CSV: "CSV kanonikoa",
            },
            channel: {
                PAPER: "Papera",
                POSTAL: "Postaz",
                IN_PERSON: "Aurrez aurre",
            },
            table: {
                created: "Sortua",
                createdBy: "Sortzailea",
                file: "Fitxategia",
                format: "Formatua",
                channel: "Kanala",
                status: "Egoera",
                labels: "Etiketak",
                annotations: "Oharrak",
                actions: "Ekintzak",
            },
            summary: {
                imported: "Inportatuak",
                changed: "Aldatuak",
                new: "Berriak",
                unchanged: "Aldaketarik gabe",
                conflicted: "Gatazkan",
                errors: "Erroreak",
            },
            status: {
                PENDING_REVIEW: "Berrikuspenaren zain",
                APPROVED: "Onartua",
                DISAPPROVED: "Ez onartua",
                FAILED_VALIDATION: "Balidazioak huts egin du",
                CONFLICTED: "Gatazkan",
                NEW: "Berria",
                CHANGED: "Aldatua",
                UNCHANGED: "Aldaketarik gabe",
            },
            fields: {
                format: "Formatua",
                channel: "Kanala",
                supportedFormats: "Onartutako formatuak: XML, CSV",
                generatedTallySheet: "Sortutako eskrutinio-akta",
                sourceCandidates: "Jatorrizko hautagaien IDak",
                none: "Bat ere ez",
            },
            actions: {
                create: "Inportatu eskrutinio-aktak",
                review: "Berrikusi",
                source: "Iturria",
                cancel: "Ezeztatu",
                preview: "Aurreikusi",
                save: "Gorde inportazioa",
                approve: "Onartu",
                disapprove: "Ez onartu",
                close: "Itxi",
                openExisting: "Ireki dagoena",
            },
            notifications: {
                selectFile: "Hautatu inportatzeko fitxategi bat aurreikusi aurretik",
                duplicateSource:
                    "Jatorrizko fitxategiaren hash hau lehendik dagoen eskrutinio-akten inportazio batean agertzen da.",
                uploadUrlError: "Ezin izan da igotzeko URLa sortu",
                uploadError: "Ezin izan da inportazio-fitxategia igo",
                previewEmpty: "Aurreikuspenaren erantzuna hutsik zegoen",
                previewError: "Ezin izan da inportazioa aurreikusi",
                importEmpty: "Inportazioaren erantzuna hutsik zegoen",
                created: "Eskrutinio-aktaren inportazioa sortu da",
                createError: "Ezin izan da inportazioa sortu",
                reviewEmpty: "Berrikuspenaren erantzuna hutsik zegoen",
                conflicted: "Inportazioak zaharkitutako oinarri-gatazkak ditu",
                approved: "Inportazioa onartu da",
                disapproved: "Inportazioa ez da onartu",
                reviewError: "Ezin izan da inportazioa berrikusi",
                sourceUrlError: "Ezin izan da jatorrizko deskarga-URLa sortu",
                sourceDownloadError: "Ezin izan da jatorrizko fitxategia deskargatu",
            },
            pagination: {
                range: "{{rangeStart}}-{{rangeEnd}} / {{total}}",
                previous: "Aurrekoa",
                next: "Hurrengoa",
            },
        },
        reconciliation: {
            menuButton: "Kanpo bozk. sink.",
            categories: {
                VOTED_INTERNET: "Internet bidez bozkatu du",
                VOTED_OTHER_CHANNEL: "Beste kanal batetik bozkatu du",
                DISABLED_DELETE_CALL: "Bozkatzailea desgaituta",
                DELETION_REVERTED: "Ezabaketa desegina",
                PROFILE_UPDATE: "Profila eguneratuta",
                VOTER_ADDED: "Bozkatzailea gehituta",
                REENABLED: "Bozkatzailea berriz gaituta",
                VOTED_UNMARKED: "Bozkatzaileari boto-marka kendu zaio",
                ROW_FAILURE: "Errenkada-errorea",
            },
            table: {
                voterId: "Bozkatzailearen IDa",
                field: "Eremua",
                category: "Kategoria",
                currentValue: "Uneko balioa",
                newValue: "Balio berria",
                reason: "Arrazoia",
                rowLabel: "Errenkada",
                noDifferences: "Ez da desberdintasunik aurkitu - sistemak sinkronizatuta daude.",
            },
            wizard: {
                title: "Kanpoko bat-egite sinkronizazioa",
                subtitle: "Sinkronizatu bozkatzaileen zerrenda kanpoko sistemarekin",
                drop: {
                    description:
                        "Jaregin kanpoko sistemak sortutako bat-egite fitxategia - bi diffak (kanpoko aldea eta Sequent aldea) automatikoki kalkulatzen dira eta taula bereizietan erakusten dira.",
                    fileFormatLabel: "CSV fitxategia",
                    uploading: "{{fileName}} igotzen eta bi diffak kalkulatzen...",
                },
                review: {
                    fileSummary: "{{fileName}} - {{sequence}} sekuentzia, {{generatedAt}} sortua",
                    rowFailuresWarning:
                        "{{count}} errenkada ezin izan dira modu seguruan bateratu eta bi diffetatik kanpo geratzen dira - ikusi xehetasunak behean.",
                    noDifferences:
                        "Ez dago desberdintasunik - bi sistemak jada sinkronizatuta daude.",
                    diffOnlyDifferences:
                        "Dagoeneko aplikatutako sekuentzia baten konbergentzia-egiaztapena da hau. Aldeak jarraipenerako erakusten dira, baina txanda hau ezin da berriro aplikatu.",
                    externalDiffTitle: "Kanpoko diff-a",
                    sequentDiffTitle: "Sequent diff-a",
                    downloadExternalPatch: "Deskargatu kanpoko adabakia",
                    externalDiffCaption:
                        "Deskargatu adabakia eta eman ezazu kanpoko sistemari tresna honetatik kanpo. Adabakia aplikatu eta hurrengo bat-egite fitxategia sortu ondoren, sakatu 'Atzera' eta jaregin fitxategi hori - 'Aplikatu' gaitzen da taula hau hutsik dagoenean.",
                    noExternalDifferences: "Ez dago desberdintasunik kanpoko aldean.",
                    sequentDiffCaption:
                        "Aplikatu aldaketak zuzenean Sequent-i 'Aplikatu' sakatuz - hauetarako ez da adabaki-fitxategirik sortzen.",
                    noSequentDifferences: "Ez dago desberdintasunik Sequent aldean.",
                },
                applying: {
                    inProgress: "Sequent aldeko aldaketak aplikatzen...",
                    rowFailures:
                        "{{count}} errenkada bat-egite honetatik kanpo geratu dira eta eskuzko jarraipena behar dute - ikusi xehetasunak behean.",
                    rowFailuresTruncated:
                        "{{count}} errenkada-hutsegiteetatik lehen {{shown}} erakusten dira. Ebatzi kausa komuna eta saiatu berriro gainerakoak ikusteko.",
                    success: "Sequent aldeko aldaketa guztiak ondo aplikatu dira.",
                },
                actions: {
                    cancel: "Ezeztatu",
                    back: "Atzera",
                    apply: "Aplikatu",
                    next: "Hurrengoa",
                    startOver: "Hasi berriro",
                    close: "Itxi",
                },
                confirm: {
                    title: "Berretsi bat-egite aldaketak",
                    categoriesNote:
                        "Laranjaz nabarmendutako kategoriek ({{categories}}) boto-egoerari eragiten diote edo bozkatzaileak desgaitzen dituzte.",
                    applyChanges: "Aplikatu aldaketak",
                    continue: "Jarraitu",
                },
                summary: {
                    votedOtherChannel:
                        "{{count}} bozkatzaile beste kanal batetik bozkatu izana adierazten du",
                    disabled: "{{count}} bozkatzaile desgaitzen ditu",
                    reenabled: "{{count}} bozkatzaile berriz gaitzen ditu",
                    votedUnmarked: "{{count}} bozkatzaileari boto-marka kentzen dio",
                    profileUpdated: "{{count}} profil eguneratzen ditu",
                    voterAdded: "{{count}} bozkatzaile gehitzen ditu",
                    prefix: "Honek {{parts}} dituzten aldaketak aplikatuko ditu.",
                    empty: "Ez dago Sequent aldeko aldaketarik aplikatzeko.",
                },
                notifications: {
                    envelopeLoadError: "Ezin izan da bat-egite diff-a kargatu - saiatu berriro.",
                    generateFailed:
                        "Ezin izan da bat-egite diff-a kalkulatu - ikusi zereginen widget-a xehetasunetarako.",
                    applyFailed:
                        "Ezin izan dira Sequent aldeko aldaketak aplikatu - ikusi zereginen widget-a xehetasunetarako.",
                    uploadUrlError: "Ezin izan da igotzeko URLa lortu",
                    generateTaskError: "Ezin izan da bat-egite diff zeregina abiarazi",
                    uploadError: "Ezin izan da bat-egite fitxategia igo",
                    applyTaskError: "Ezin izan da aplikatzeko zeregina abiarazi",
                    applyError: "Ezin izan dira bat-egite aldaketak aplikatu",
                },
            },
        },
        tenantLogs: {
            explanation: {
                action: "Ekintza: {{action}}",
                outcome: {
                    succeeded: "Onartuta (HTTP {{status}})",
                    denied: "Ukatuta (HTTP {{status}})",
                    failed: "Huts eginda (HTTP {{status}})",
                },
                by: "Eskatzailea: {{username}} ({{userId}})",
                detail: "{{name}}: {{value}}",
                board: "Egunkaria: {{board}}",
                publicKey: "Egunkariaren gako publikoa: {{key}}",
            },
        },
        logsScreen: {
            configurationPackage: englishTranslation.translations.logsScreen.configurationPackage,
            readiness: {
                passed: "Gainditua",
                failed: "Huts eginda",
                checkResult: "{{outcome}}: {{description}}",
                checkResultWithMessage:
                    "{{outcome}}: {{description}} Erregistratutako baldintza: «{{message}}»",
                description: {
                    VotersImported: "Hautesle-fitxategia inportatu da.",
                    ReadinessVerified:
                        "Gertaera ofizialaren prestasuna probatutako gertaerarekin egiaztatu da.",
                },
                checks: {
                    configuration:
                        "Bi gertaerek onartutako eduki, egiaztatutako onartzaile eta eremu berberak dituzte.",
                    certified_voters:
                        "Bi gertaerek ziurtatutako hautesle-fitxategi eta eremukako uneko kopuru berberak dituzte.",
                    official_zero:
                        "Gertaera ofizialak ez du inoiz bozketa ireki eta ez du botorik edo zenbaketa-saiorik.",
                    publication: "Argitalpen ofiziala sinatutako konfigurazioarekin bat dator.",
                    tested_finished:
                        "Bozketa ireki zuen probatutako hauteskunde bakoitza itxita dago eta haren hautestontziak zigilatuta daude; erabili gabeko hauteskundeek ez dute horrelakorik behar.",
                },
                fields: {
                    report: "Prestasun-txostena",
                    passed: "Gainditua",
                    checked_at: "Egiaztapen-data",
                    evidence: "Frogak",
                    official: "Gertaera ofiziala",
                    tested: "Probatutako gertaera",
                    official_event_id: "Gertaera ofizialaren IDa",
                    tested_event_id: "Probatutako gertaeraren IDa",
                    event_id: "Gertaeraren IDa",
                    election_id: "Hauteskundearen IDa",
                    configuration: "Konfigurazioa",
                    external_id: "Kanpoko IDa",
                    revision: "Berrikuspena",
                    content_sha256: "Edukiaren SHA-256",
                    manifest_sha256: "Manifestuaren SHA-256",
                    approvers: "Egiaztatutako onartzaileak",
                    areas: "Eremuak",
                    voters: "Hautesleen inportazioa",
                    import_id: "Inportazioaren IDa",
                    document_id: "Dokumentuaren IDa",
                    file_name: "Fitxategiaren izena",
                    sha256: "Fitxategiaren SHA-256",
                    declared_sha256: "Adierazitako SHA-256",
                    counts_by_area: "Hautesleak eremuka",
                    imported_at: "Inportazio-data",
                    voter_log_delivered: "Sinatutako inportazioa erregistratuta",
                    current_voter_counts: "Uneko hautesleak eremuka",
                    voter_import_in_progress: "Hautesleen inportazioa aktibo",
                    status: "Egoera",
                    elections: "Hauteskundeak",
                    ballot_count: "Gordetako botoak",
                    received_ballot_count: "Berrikuspenean jasotako botoak",
                    tally_session_count: "Zenbaketa-saioak",
                    publication: "Argitalpena",
                    publication_id: "Argitalpenaren IDa",
                    publication_ids: "Argitalpenen IDak",
                    matches_manifest: "Sinatutako manifestuarekin bat dator",
                    design_count: "Argitaratutako diseinuak",
                    seal_at_close: "Zigilatu ixtean",
                    expected_boxes: "Espero diren hautestontziak",
                    sealed_boxes: "Zigilatutako hautestontziak",
                    all_channels_closed: "Boto-kanal guztiak itxita",
                    locked_down: "Blokeatuta",
                    log_entry_id: "Erregistro-sarreraren IDa",
                },
            },
            noPermissions: "Ez duzu egunkariak atzitzeko baimenik.",
            title: "Egunkariak",
            subtitle:
                "Hauteskunde gertaera honetan egindako guztia. Saio-hasierak eta gertaeratik kanpoko aldaketak Ezarpenak > Egunkariak atalean daude.",
            empty: "Ez da sarrerarik aurkitu.",
            tenant: {
                subtitle:
                    "Erakunde honen saio-hasierak, langileen kontuak eta rolak, ezarpenak eta hauteskunde gertaerak. Hauteskunde gertaera bakoitzak bere egunkaria du bere Egunkariak fitxan.",
                noPermissions: "Ez duzu egunkari hau ikusteko baimenik.",
            },
            entry: {
                title: "Egunkariko sarrera {{id}}",
                statementKind: "Adierazpen mota",
                eventType: "Gertaera mota",
                logType: "Egunkari mota",
                when: "Noiz",
                utc: "{{time}} UTC",
                who: "Nork",
                userId: "Erabiltzaile IDa {{id}}",
                role: "Rola {{role}}",
                unknownAccount: "Kontu ezezaguna (idatzitako izena ez da erregistratzen)",
                madeIn: "Non egina",
                changed: "Aldatua",
                objectId: "IDa {{id}}",
                actionLabel: "Ekintza",
                details: "Xehetasunak",
                origin: {
                    "hasura": "Administrazio ataria (Hasura bidez)",
                    "harvest": "Administrazio ataria (Harvest bidez)",
                    "windmill": "Administrazio ataria (Windmill ataza bat)",
                    "keycloak-console":
                        "Keycloaken administrazio kontsola, administrazio ataritik kanpo",
                    "service-account":
                        "Step-en zerbitzu kontua, administrazio atarian egindako aldaketa batengatik",
                },
                action: {
                    create: "Sortua",
                    update: "Eguneratua",
                    delete: "Ezabatua",
                    import: "Inportatua",
                    export: "Esportatua",
                    archive: "Artxibatua",
                    unarchive: "Artxibotik aterea",
                    enable: "Gaitua",
                    disable: "Desgaitua",
                    reset_password: "Pasahitza berrezarria",
                    grant: "Emana",
                    revoke: "Kendua",
                },
                objectType: {
                    tenant: "Maizterraren ezarpenak",
                    tenant_log: "Maizterraren egunkaria",
                    staff_account: "Langile kontua",
                    role: "Rola",
                    template: "Txantiloia",
                    trustee: "Fideikomisarioa",
                    election_type: "Hauteskunde mota",
                    election_event: "Hauteskunde gertaera",
                    election: "Hauteskundea",
                    contest: "Lehia",
                    candidate: "Hautagaia",
                    area: "Eremua",
                },
                values: {
                    title: "Balio zaharrak eta berriak",
                    field: "Eremua",
                    old: "Balio zaharra",
                    new: "Balio berria",
                    none: "(bat ere ez)",
                    secret: "Aldatua. Balio sekretuak ez dira inoiz erregistratzen.",
                    yes: "Bai",
                    no: "Ez",
                    sha: "SHA-256 {{hash}}",
                },
                field: {
                    tenant: {
                        slug: "Izen laburra",
                        isActive: "Aktibo",
                        logsTimezone: "Maizterraren egunkariaren ordu-eremua (Hizkuntzak)",
                        languages: "Hizkuntzak",
                        enabledLanguages: "Gaitutako hizkuntzak (Hizkuntzak)",
                        defaultLanguage: "Hizkuntza lehenetsia (Hizkuntzak)",
                        languageDetection: "Hizkuntza detekzioa (Hizkuntzak)",
                        translations: "Itzulpenak (Lokalizazioa)",
                        sms: "SMS",
                        mail: "Posta elektronikoa",
                        gapiKey: "Google API gakoa (Integrazioak)",
                        gapiEmail: "Google API helbide elektronikoa (Integrazioak)",
                        helpLinks: "Laguntza estekak (Itxura)",
                        displayName: "Erakundearen izena (Itxura)",
                        votingCountries: "Bozkatzeko blokeatutako herrialdeak (Herrialdeak)",
                        enrollCountries: "Izena emateko blokeatutako herrialdeak (Herrialdeak)",
                        logoUrl: "Logotipoa (Itxura)",
                        css: "CSS pertsonalizatua (Itxura)",
                        votingChannels: "Bozketa kanalak",
                        onlineVoting: "Lineako bozketa (Bozketa kanalak)",
                        kioskVoting: "Kiosko bidezko bozketa (Bozketa kanalak)",
                        telephoneVoting: "Telefono bidezko bozketa (Bozketa kanalak)",
                        earlyVoting: "Aurretiazko bozketa (Bozketa kanalak)",
                        paperVoting: "Paperezko bozketa (Bozketa kanalak)",
                    },
                },
                signIn: {
                    title: "Saio-hasiera eta kontuaren segurtasuna",
                    event: "Keycloak gertaera",
                    error: "Errorea",
                    authentication: "Autentifikazioa",
                    credential: "Kredentziala",
                    failures: "Jarraian izandako hutsegiteak",
                    client: "Bezeroa",
                    ipAddress: "IP helbidea",
                },
                keycloak: {
                    title: "Aldaketa Keycloaken",
                    account: "Kontua",
                    operation: "Eragiketa",
                    appliesTo: "Zeri aplikatzen zaion",
                    resource: "Baliabidea",
                    newValue: "Balio berria",
                    error: "Errorea",
                },
                importedFile: {
                    title: "Inportatutako fitxategia",
                    declared: "Adierazitako egiaztapen-batura",
                    sha256: "Fitxategiaren SHA-256",
                    declaredSha256: "Adierazitako SHA-256",
                    document: "Dokumentua",
                    checksum: {
                        undeclared: "Ez da adierazi",
                        matches: "Fitxategiarekin bat dator",
                        mismatch: "Ez dator bat fitxategiarekin",
                    },
                    counts: {
                        count: "Errenkadak",
                        elections: "Hauteskundeak",
                        contests: "Lehiak",
                        candidates: "Hautagaiak",
                        areas: "Eremuak",
                        area_contests: "Eremuak lehiako",
                        sections: "Konfigurazio-atalak",
                    },
                },
                deletedEvent: {
                    title: "Ezabatutako hauteskunde gertaeraren egunkaria",
                    lastEntry: "Azken sarrera",
                    stateHash: "Egoeraren hasha",
                    logDatabase: "Egunkariaren datu-basea",
                    status: "Egoera",
                    retired: "Deskargatuta eta gordeta, atxikipen politikaren arabera ezabatu arte",
                    task: "Ataza",
                    systemKey: "Egunkariaren sistema-gakoa",
                },
                exported: {
                    title: "Esportazioa",
                    entries: "Sarrerak",
                    sha256: "Fitxategiaren SHA-256",
                    document: "Dokumentua",
                    scope: {
                        TENANT_LOG: "Maizterraren egunkari osoa",
                        ACCOUNT: "Kontu bat",
                        ACCOUNT_WITH_EVENTS:
                            "Kontu bat, hauteskunde gertaera bakoitzeko bere sarrerekin",
                        ALL: "Hauteskunde gertaera osoa",
                        ELECTION: "Hauteskunde bat",
                        AREA: "Eremu bat",
                    },
                },
                writer: {
                    title: "Egunkariaren idazlea",
                    release: "Bertsioa",
                    lastEntry: "Argitaratutako azken sarrera",
                },
                signatures: {
                    title: "Egunkaria eta sinadurak",
                    log: "Egunkaria",
                    tenantLog: "Maizterraren egunkaria",
                    eventLog: "Hauteskunde gertaeraren egunkaria",
                    signedBy: "Sinatzailea",
                    adminKey: "{{name}} erabiltzailearen administrazio gakoa",
                    systemOnly: "Egunkariaren sistema gakoa soilik",
                    systemSignature: "Sistemaren sinadura",
                    approverKeyFingerprint:
                        "Onarpena eman duenaren gako publikoaren SHA-256 hatz-marka",
                    approverKeyFingerprintDetail:
                        "Onarpen honek erregistratu zuen bezala. Ez da ziurtagiriaren hatz-marka, sinadura, gaur erabiltzen den gako bat edo erregistroaren sistema-sinadura.",
                    publicKey: "Argitaratutako administrazio gakoa",
                },
            },
            actions: {
                csv: "CSV formatuan esportatu",
                pdf: "PDF formatuan esportatu",
                audit: "Ikuskatu",
            },
            auditDialog: {
                title: "Hauteskunde-erregistroa ikuskatu",
                confirm: "Ikuskatu",
                description:
                    "Ikuskaritzak erregistroko sarrera bakoitza bere Merkle erregistroarekin egiaztatzen du eta argitaratutako kontrol-puntuak egiaztatzen ditu. Emaitza zeregin gisa gordetzen da.",
            },
            exportdialog: {
                description:
                    "Mesedez, berretsi ekintza hau exekutatu nahi duzula, denbora pixka bat hartu dezake.",
                title: "Esportatu erregistroak",
                from: "Noiztik",
                to: "Noiz arte",
                timeZone: "Ordu-eremua",
                format: "Formatua",
                csv: "CSV",
                pdf: "PDF",
                sql: "SQL",
                scope: {
                    label: "Irismena",
                    tenant: {
                        TENANT_LOG: "Maizterraren egunkari osoa",
                        ACCOUNT: "Kontu bat",
                    },
                    event: {
                        ALL: "Hauteskunde gertaera osoa",
                        ELECTION: "Hauteskunde bat",
                        AREA: "Eremu bat",
                        ACCOUNT: "Kontu bat",
                    },
                },
                username: "Erabiltzaile izena",
                election: "Hauteskundea",
                area: "Eremua",
                filters: {
                    all: "Guztiak",
                    countries: "Herrialdeak",
                    accountKind: "Kontu mota",
                    tallyAuthorization: "Zenbaketa eta itxiera baimenak soilik (SBEI sinadurak)",
                    kind: {
                        SBEI: "SBEI",
                        OFOV: "OFOV",
                        VOTER: "Hautesleak",
                    },
                },
                withElectionEvents: "Sartu kontu honen sarrerak hauteskunde gertaera guztietan",
                rowsNameLog: "Hauteskunde gertaeretako errenkadek beren egunkaria adierazten dute.",
                recorded: "Esportazioa bera egunkari honetan erregistratzen da.",
                zoneNote:
                    "Errenkada bakoitzak bere ordua UTC-n (ISO 8601) eta {{abbr}}-n gordetzen du, ordu-eremuaren izenarekin. Data-tarteak bi muturrak barne hartzen ditu, {{abbr}}-n.",
                zoneNotePdf:
                    "PDFak ordu bakoitza {{abbr}}-n erakusten du. Data-tarteak bi muturrak barne hartzen ditu, {{abbr}}-n.",
                rowZones: "Errenkada bakoitzaren hauteskundearen ordu-eremua",
                zoneNoteRows:
                    "Errenkada bakoitzak bere ordua UTC-n (ISO 8601) eta bere hauteskundearen ordu-eremuan gordetzen du, ordu-eremuaren izenarekin. Data-tarteak bi muturrak barne hartzen ditu, {{abbr}}-n.",
                zoneNoteRowsPdf:
                    "PDFak ordu bakoitza bere hauteskundearen ordu-eremuan erakusten du. Data-tarteak bi muturrak barne hartzen ditu, {{abbr}}-n.",
            },
            filter: {
                createdFrom: "Sortua noiztik",
                reference: "Erreferentzia-kodea",
                createdTo: "noiz arte",
                statementTimestampFrom: "Adierazpenaren denbora-zigilua noiztik",
                statementTimestampTo: "Adierazpenaren denbora-zigilua noiz arte",
                timeZone: "Ordu-eremua",
            },
            statementKind: {
                Unknown: "Sarrera ezezaguna",
                CastVote: "Botoa emanda",
                CastVoteError: "Errorea botoa ematean",
                ElectionPublish: "Hauteskundea argitaratuta",
                ElectionVotingPeriodOpen: "Bozketa irekita (hauteskundea)",
                ElectionVotingPeriodClose: "Bozketa itxita (hauteskundea)",
                ElectionVotingPeriodPause: "Bozketa etenda (hauteskundea)",
                ElectionEventVotingPeriodOpen: "Bozketa irekita (gertaera)",
                ElectionEventVotingPeriodClose: "Bozketa itxita (gertaera)",
                ElectionEventVotingPeriodPause: "Bozketa etenda (gertaera)",
                KeyGeneration: "Gakoak sortuta",
                KeyInsertionStart: "Gakoen txertatzea hasita",
                KeyInsertionCeremony: "Gakoak txertatzeko zeremonia",
                TallyOpen: "Zenbaketa hasita",
                TallyClose: "Zenbaketa amaituta",
                TallyResumedWithResolution: "Zenbaketa berrabiarazita ebazpen baten ondoren",
                TallyPausedPendingResolution: "Zenbaketa etenda ebazpenaren zain",
                TallyTieResolved: "Berdinketa ebatzita",
                TallyTieResolutionUpdated: "Berdinketaren ebazpena eguneratuta",
                SendTemplate: "Txantiloia bidalita",
                SendCommunications: "Mezuak bidalita",
                KeycloakUserEvent: "Erabiltzaile-kontuaren gertaera",
                VoterPublicKey: "Hauteslearen gako publikoa",
                AdminPublicKey: "Administratzailearen gako publikoa",
                CertificateAuthEvent: "Saio-hasiera ziurtagiriarekin",
                PhoneBlacklistUpdated: "Blokeatutako telefonoen zerrenda eguneratuta",
                ResultsPublicationAction: "Emaitzen argitalpena",
                ExternalApiRequest: "Kanpoko APIrako eskaera",
                ExternalReconciliation: "Kanpoko bateratzea",
                BallotPublicationFailure: "Errorea txartela argitaratzean",
                ElectoralLogCheckpoint: "Egunkariaren kontrol-puntua",
                ElectoralLogContinuation: "Egunkariaren jarraipena",
                MonitoringConfigChanged: "Monitorizazio-ezarpenak aldatuta",
                SigningRequestCreated: "Sinadura-eskaera sortuta",
                SigningCertificateOpenFailed: "Ezin izan da sinadura-ziurtagiria ireki",
                SigningRequestSigned: "Sinadura-eskaera sinatuta",
                SigningSignatureRefused: "Sinadura ukatuta",
                SigningCertificateRegistered: "Sinadura-ziurtagiria erregistratuta",
                SigningHandover: "Sinadura eskualdatuta",
                SigningRequestCancelled: "Sinadura-eskaera bertan behera utzita",
                SigningRequestExpired: "Sinadura-eskaera iraungita",
                SigningRequestCompleted: "Onespen-atalasea lortuta",
                SigningActionExecuted: "Onetsitako ekintza amaituta edo huts eginda",
                SigningRuleChanged: "Sinadura-araua aldatuta",
                SigningPermissionChanged: "Sinadura-baimena aldatuta",
                SigningIssuerChanged: "Sinadura-jaulkitzailea aldatuta",
                SigningChecksChanged: "Sinadura-egiaztapenak aldatuta",
                SigningCertificateRevoked: "Sinadura-ziurtagiria baliogabetuta",
                SigningRequestsExported: "Sinadura-eskaerak esportatuta",
                LifecycleWindowChanged: "Bozketa-egutegiaren leihoa aldatuta",
                ScheduleRecomputeApplied: "Egutegia berriro kalkulatuta",
                ScheduleImported: "Egutegia inportatuta",
                ScheduledOutcomeChanged: "Programatutako emaitza aldatuta",
                ElectionInitialized: "Hauteskundea hasieratuta",
                LockdownChanged: "Blokeoa aldatuta",
                ConfigurationPackageImported: "Konfigurazio-paketea inportatuta",
                ReportGenerated: "Txostena sortuta",
                ApprovalMatrixUpdated: "Onespen-matrizea eguneratuta",
                BallotBoxSealed: "Hautestontzia zigilatuta",
                BallotBoxSealFailed: "Errorea hautestontzia zigilatzean",
                TallyBallotBoxVerified: "Hautestontzia egiaztatuta zenbaketarako",
                TallyBallotBoxRejected: "Hautestontzia baztertuta zenbaketarako",
                TenantLogOpened: "Maizterraren egunkaria irekita",
                TenantAdminAction: "Maizterraren administrazio-ekintza",
                AdminChange: "Administrazio-aldaketa",
                KeycloakAdminEvent: "Identitateen administrazio-gertaera",
                LogsExported: "Egunkariak esportatuta",
                LogWriterStarted: "Egunkari-idazlea abiarazita",
                LogWriterStopped: "Egunkari-idazlea geldituta",
                TransmissionFileDownloaded: "Transmisio-fitxategia deskargatuta",
                VotersImported: "Hautesleak inportatuta",
                ReadinessVerified: "Prestutasuna egiaztatuta",
                BallotReceived: "Txartela jasota",
                BallotAudited: "Txartela auditatuta",
                PseudonymResolved: "Ezizena ebatzita",
                ForensicRead: "Irakurketa forentsea",
                CastVoteSealKeyPublished: "Emandako botoak zifratzeko gakoa argitaratu da",
                BallotDatabaseSealed: "Boto-datu-basea zigilatuta",
            },
            signingActivity: {
                row: {
                    created: "Sinadura-eskaera sortu da: {{action}}",
                    approved: "Onarpena sinatu da: {{action}}",
                    quorum: "Beharrezko onarpenak bildu dira: {{action}}",
                    completed: "Ekintza osatu da: {{action}}",
                    failed: "Ekintzak huts egin du: {{action}}",
                    cancelled: "Sinadura-eskaera bertan behera utzi da: {{action}}",
                    expired: "Sinadura-eskaera iraungi da: {{action}}",
                    rejected: "Sinadura baztertu da",
                    progress: "({{approved}} / {{required}})",
                    reference: "erreferentzia: {{reference}}",
                },
            },
            scheduledOutcome: {
                outcome: {
                    "waiting-for-initialization": "Hasieratzearen zain",
                    "runs": "exekutatzen da",
                    "runs-unsigned": "sinadurarik gabe exekutatzen da",
                    "refused": "baztertzen da",
                },
                check: {
                    "initialization": "Beharrezko hasieratzea osatu gabe dago",
                    "voting-close": "Bozketa ezin da itxiera-epearen ondoren ireki",
                    "needs-signatures": "sinadurak behar dira",
                    "covered": "sinatutako konfigurazioan",
                    "unsigned-close": "sinadurarik gabeko itxiera",
                    "stricter-copy": "uneko eta argitaratutako ezarpenak",
                    "defaults": "ez da ezer argitaratu oraindik",
                },
                changed: "Orain {{after}} (lehen: {{before}}).",
                result: "Emaitza: {{outcome}}.",
                deciding: "Egiaztapen erabakigarria: {{check}}. {{value}}",
                authorizedBy: "{{code}} konfigurazioak baimendua.",
                nextStep: "Hurrengo urratsa: {{step}}",
                reason: {
                    "ballot-box-seal-policy":
                        "Itxita mantendu da: Zigilatu ixtean aukerarekin, itxi den bozketa itxita geratzen da.",
                    "never-opened-kept-open":
                        "Ez dago ezer programazioz ixteko: Postua ez da inoiz ireki, beraz dagoen bezala geratzen da.",
                },
            },
            column: {
                id: "IDa",
                statement_kind: "Adierazpen mota",
                created: "Sortua",
                statement_timestamp: "Adierazpen denbora-marka",
                message: "Mezua",
                user_id: "Erabiltzaile IDa",
                username: "Erabiltzaile izena",
                sender_pk: "Bidaltzaile Pk",
                log_type: "Egunkari Mota",
                event_type: "Gertaera Mota",
                description: "Deskribapena",
                version: "Bertsioa",
            },
            main: {
                title: "Datu-base Nagusiaren Egunkariak",
            },
            iam: {
                title: "IAM Datu-basearen Egunkariak",
            },
            ballotBoxSeal: {
                sealHash: "Zigiluaren hash-a: {{hash}}",
                counted: "Hautestontziko {{inBox}} botoetatik {{counted}} zenbatu dira.",
                notCounted_one:
                    "Beste botoa bozkatzailearen geroagoko boto batek ordezkatu zuen, baztertu egin zen, edo boto-eskubiderik ez duen bozkatzaile batek eman zuen.",
                notCounted_other:
                    "Beste {{count}} botoak bozkatzailearen geroagoko boto batek ordezkatu zituen, baztertu egin ziren, edo boto-eskubiderik ez duen bozkatzaile batek eman zituen.",
                closeRequest: "«Bozketa itxi» eskaerak itxi du: {{request}}.",
                noCloseRequest:
                    "«Bozketa itxi» eskaerarik gabe itxi da (Gelditu Bozketa edo programatutako itxiera).",
                failedReason: "Zergatia: {{reason}}",
                failedLocked:
                    "Hautestontzia blokeatuta geratzen da eta ez dago zigilatuta: gorabehera bat da.",
                verifiedCounted: "Zigilutik {{counted}} boto zenbatu dira.",
                tallySession: "Zenbaketa-saioa: {{session}}.",
                differs: "Zer da desberdina: {{differs}}",
            },
        },
        tasksScreen: {
            noPermissions: "Ez duzu egunkariak atzitzeko baimenik.",
            title: "Ataza Exekuzioa",
            subtitle: "Exekutatutako atazei buruzko informazioa",
            taskInformation: "Ataza Informazioa",
            status: "egoera: {{status}}",
            ok: "Ados",
            column: {
                id: "Indizea",
                name: "Ataza izena",
                type: "Mota",
                execution_status: "Egoera",
                progress: "Aurrerapena",
                start_at: "Hasiera ordua",
                end_at: "Amaiera ordua",
                executed_by_user: "Exekutatzailea",
                annotations: "Oharrak",
                labels: "Etiketak",
                logs: "Egunkariak",
            },
            tasksExecution: {
                APPLY_RECONCILIATION_PATCH: "Aplikatu adiskidetze-adabakia",
                CREATE_BALLOT_RECEIPT: "Sortu boto-paperaren ziurtagiria",
                GENERATE_BALLOT_PUBLICATION: "Sortu boto-paperen argitalpena",
                GENERATE_RECONCILIATION_PATCHES: "Sortu adiskidetze-adabakiak",
                GENERATE_TEMPLATE: "Sortu txantiloia",
                IMPORT_APPLICATION: "Inportatu Aplikazioak",
                DELETE_TENANT: "Ezabatu maizterra",
                RESET_TENANT: "Berrezarri maizterra",
                RUN_SIGNED_ACTION: "Exekutatu ekintza sinatua",
                PUBLISH_BALLOT: "Boto-papera argitaratu",
                VOTER_INFORMATION_LETTER: "Bozkatzailearen informazio-gutuna",
                EXPORT_MONITORING_DATA: "Esportatu Monitorizazio Datuak",
                AUDIT_ELECTORAL_LOG: "Hauteskunde-erregistroa ikuskatu",
                EXPORT_ELECTION_EVENT: "Esportatu Hauteskunde Gertaera",
                CREATE_ELECTION_EVENT: "Sortu Hauteskunde Gertaera",
                IMPORT_ELECTION_EVENT: "Inportatu Hauteskunde Gertaera",
                IMPORT_USERS: "Inportatu Erabiltzaileak",
                EDIT_USER: "Editatu Bozkatzailea",
                IMPORT_CANDIDATES: "Inportatu Hautagaiak",
                EXPORT_VOTERS: "Esportatu Bozkatzaileak",
                CREATE_TRANSMISSION_PACKAGE: "Sortu Transmisio Paketea",
                EXPORT_BALLOT_PUBLICATION: "Esportatu Bozketa Argitalpena",
                EXPORT_ACTIVITY_LOGS_REPORT: "Esportatu Jarduera Egunkarien Txostena",
                EXPORT_TENANT_LOGS: "Esportatu Maizterraren Egunkaria",
                GENERATE_REPORT: "Sortu Txostena",
                GENERATE_TRANSMISSION_REPORT: "Sortu Transmisio Txostena",
                EXPORT_TRUSTEES: "Esportatu Fideikomisarioak",
                EXPORT_APPLICATION: "Esportatu Aplikazioak",
                EXPORT_TENANT_CONFIG: "Esportatu Maizter Konfigurazioa",
                IMPORT_TENANT_CONFIG: "Inportatu Maizter Konfigurazioa",
                APPLY_CONFIGURATION_PACKAGE: "Aplikatu Konfigurazio Paketea",
                RENDER_DOCUMENT_PDF: "Errendatu Dokumentu PDFa",
                CREATE_TENANT: "Maizterra Sortu",
                EXPORT_TEMPLATES: "Txantiloiak Esportatu",
                IMPORT_TEMPLATES: "Txantiloiak Inportatu",
                DELETE_ELECTION_EVENT: "Ezabatu Hauteskunde Gertaera",
                DELETE_VOTERS: "Ezabatu bozkatzaileak",
                PREPARE_PUBLICATION_PREVIEW: "Argitalpenaren aurrebista prestatu",
                EXPORT_TALLY_RESULTS_XLSX: "Esportatu zenbaketa-emaitzak XLSX formatuan",
                EXPORT_CERTIFICATE_AUTHORITIES: "Ziurtagiri-agintaritzak esportatu",
                PUBLISH_RESULTS_WEBSITE: "Argitaratu emaitzen webgunea",
            },
            documentAccess: {
                title: "Dokumenturako sarbidea",
                sensitivityNotice:
                    "Informazio sentikorra. Partekatu pasahitz hau aurreikusitako hartzailearekin soilik.",
                passwordLabel: "PDF zifratua irekitzeko pasahitza",
                showPassword: "Erakutsi pasahitza",
                copyPassword: "Kopiatu pasahitza",
                passwordCopied: "Pasahitza kopiatu da",
                passwordError: "Ezin izan da PDFaren pasahitza eskuratu",
                copyError: "Ezin izan da pasahitza kopiatu",
                guidance:
                    "Pasahitza Erakutsi pasahitza aukeratu ondoren bakarrik kargatzen da. Kargatu ondoren, kopiatzeko aukera duen irakurtzeko soilik den eremu bat agertuko da hemen.",
            },
            progress: {
                unreported: "Ataza honek ez du aurrerapenik jakinarazten",
                ofTotal: "{{done}} / {{total}}",
                ofTotalWithUnit: "{{done}} / {{total}} {{unit}}",
                soFar: "{{done}} orain arte",
                soFarWithUnit: "{{done}} {{unit}} orain arte",
                stale_one: "duela minutu {{count}}etik berririk ez",
                stale_other: "duela {{count}} minututik berririk ez",
                updatedSeconds_one: "Duela segundo {{count}} eguneratua",
                updatedSeconds_other: "Duela {{count}} segundo eguneratua",
                updatedMinutes_one: "Duela minutu {{count}} eguneratua",
                updatedMinutes_other: "Duela {{count}} minutu eguneratua",
                units: {
                    areas: "eremu",
                    files: "fitxategi",
                    voters: "bozkatzaile",
                },
                ballotPublication: {
                    building: "Boto-paperak sortzen",
                    uploading: "Boto-paperen fitxategiak igotzen",
                },
                importVoters: {
                    creating: "Bozkatzaileak sortzen",
                },
            },
            widget: {
                taskTitle: "Ataza: {{title}}",
                viewTask: "Ikusi Ataza",
                showLogs: "Erakutsi egunkariak",
                hideLogs: "Ezkutatu egunkariak",
                downloadDocument: "Deskargatu Fitxategia",
                downloadHashManifest: "Hash manifestua",
            },
            exportTasksExecution: {
                success: "Esportazioa arrakastaz amaitu da",
                error: "Errorea Ataza Exekuzioa esportatzerakoan",
            },
        },
        areas: {
            common: {
                title: "Eremuak",
                subTitle: "Eremu konfigurazioa.",
                deleteError: "Errorea eremua ezabatzerakoan",
            },
            createAreaSuccess: "Eremua sortua",
            updateAreaSuccess: "Eremua aldatua",
            createAreaError: "Ezin izan da Eremua sortu",
            sequent_backend_area_contest: "Galderak",
            empty: {
                header: "Ez dago Eremurik oraindik.",
                action: "Sortu Eremua",
            },
            formImputs: {
                allowEarlyVoting: "Onartu Goiztiarra Bozketa",
            },
        },
        integrationsScreen: {
            common: {
                gapiKey: "Google Calendar Zerbitzu Kontu Giltza",
                gapiEmail: "Google Calendar Autentifikazio Helbide Elektronikoa",
                gapiKeyHelper:
                    "Gordetako giltza ez da erakusten. Itsatsi giltza berri bat ordezkatzeko.",
                gapiKeySaved: "Google Calendar Zerbitzu Kontu Giltza gorde da",
            },
            errors: {
                invalidGapiKey: "Google Calendar Zerbitzu Kontu Giltza formatu baliogabea",
                saveGapiKey: "Ezin izan da Google Calendar Zerbitzu Kontu Giltza gorde",
            },
        },
        lookAndFeelScreen: {
            common: {
                helpLinks: "Laguntza Estekak",
                logoUrl: "Logo URLa",
                css: "CSS Pertsonalizatua",
                displayName: "Bistaratzeko izena",
                displayNameHelp:
                    "Erakundearen izena hura aipatzen duten mezuetan. Hutsik: maizterraren izen laburra.",
            },
            errors: {
                invalidHelpLinks: "Laguntza Esteken formatu baliogabea",
            },
        },
        electionTypeScreen: {
            noPermissions: "Ez duzu ezarpenak atzitzeko baimenik.",
            common: {
                title: "Hauteskunde Mota",
                subtitle: "Hauteskunde mota konfigurazioa",
                onlineVoting: "Lineko Bozketa",
                kioskVoting: "Kiosko Bozketa",
                telephoneVoting: "Telefono Bozketa",
                settingTitle: "Ezarpenak",
                settingSubtitle: "Konfigurazio Orokorra",
                createNew: "Sortu Hauteskunde Mota",
                emptyHeader: "Ez dago Hauteskunde Motarik oraindik.",
                emptyBody: "Bat sortu nahi duzu?",
            },
            create: {
                title: "Sortu Hauteskunde Mota",
            },
            edit: {
                title: "Editatu Hauteskunde Mota",
            },
            tabs: {
                votingChannels: "BOZKETA KANALAK",
                electionTypes: "HAUTESKUNDE MOTAK",
                languages: "HIZKUNTZAK",
                localization: "LOKALIZAZIOA",
                integrations: "Integrazioak",
                lookAndFeel: "Itxura eta Sentimendua",
                schedules: "PROGRAMATUTAKO GERTAERAK",
                trustees: "FIDEIKOMISARIOAK",
                BackupRestore: "Babeskopia / Leheneratu",
                logs: "Egunkariak",
            },
        },
        trusteesSettingsScreen: {
            common: {
                emptyHeader: "Ez dago Fideikomisariorik oraindik.",
                createNew: "Sortu Fideikomisarioa",
                title: "Fideikomisarioa",
                subtitle: "Fideikomisario konfigurazioa",
                emptyBody: "Bat sortu nahi duzu?",
            },
            create: {
                title: "Sortu Fideikomisarioa",
            },
            edit: {
                title: "Editatu Fideikomisarioa",
            },
        },
        scheduleScreen: {
            noPermissions: "Ez duzu ezarpenak atzitzeko baimenik.",
            createScheduleSuccess: "Ordutegia sortua",
            createScheduleError: "Errorea ordutegia sortzerakoan",
            deleteScheduleSuccess: "Ordutegia ezabatua",
            deleteScheduleError: "Errorea ordutegia ezabatzerakoan",
            common: {
                title: "Programatua",
                subtitle: "Ordutegi konfigurazioa",
                createNew: "Sortu Ordutegia",
                emptyHeader: "Ez dago Ordutegiarik oraindik.",
                emptyBody: "Bat sortu nahi duzu?",
            },
            create: {
                title: "Sortu Ordutegia",
                selectSchedule:
                    "Hautatu ordutegi bat aurrez definitutako zerrendatik edo idatzi pertsonalizatu bat",
            },
            edit: {
                title: "Editatu Ordutegia",
            },
            eventTypes: {
                SYSTEM_LOCKDOWN_FOR_INTERNET_VOTING_SETTINGS:
                    "Sistema blokeoa Internet bozketa ezarpenen amaitzeko",
                START_PRE_REGISTRATION_OVCS: "OVCS aurre-erregistroaren hasiera eta amaiera",
                END_PRE_REGISTRATION_OVCS: "OVCS aurre-erregistroaren amaiera",
                START_TEST_VOTING_PERIOD: "Proba bozketa aldiaren hasiera",
                END_TEST_VOTING_PERIOD: "Proba bozketa aldiaren amaiera",
                START_INTERNET_VOTING_PERIOD: "Internet bozketa aldiaren hasiera",
                END_INTERNET_VOTING_PERIOD: "Internet bozketa aldiaren amaiera",
                LAB_TEST: "Laboratorio proba",
                FIELD_TEST: "Eremu proba",
                MOCK_ELECTIONS: "Hauteskunde faltsuak",
                FTS: "FTS",
            },
        },
        dashboard: {
            voteByDay: "Eguneko botoak",
            votesOverTime: "Botoak denboran zehar",
            timeResolution: "Denbora-bereizmena",
            timeRange: "Denbora-tartea",
            minute: "Minutua",
            hour: "Ordua",
            day: "Eguna",
            votersByChannels: "Kanaleko bozkatzaileak",
            voterLoginURL: "Bozkatzaile Sarrera URLa",
            voterEnrollURL: "Bozkatzaile Matrikula URLa",
            voterEnrollKioskURL: "Bozkatzaile Matrikula Kiosko URLa",
            showQrCode: "Erakutsi QR kodea: {{link}}",
            closeQrCode: "Itxi",
            copyUrl: "Kopiatu URLa: {{link}}",
            urlCopied: "URLa kopiatu da: {{link}}",
            urlCopyError: "Ezin izan da URLa kopiatu: {{link}}",
            ballotBoxes: {
                show: "Erakutsi hautestontziak",
                loadError:
                    "Ezin izan dira hautestontzien zigiluak irakurri. Kargatu berriro orria, edo egiaztatu zerbitzariarekiko konexioa.",
                title: "Hautestontziak",
                sealing:
                    "Bozketa itxi da ({{closed}}). Hautestontziak grazia-aldia amaitzean zigilatuko dira ({{deadline}}).",
                sealed: "Bozketa itxi da ({{closed}}). Hautestontziak zigilatuta daude: ezin da botorik gehitu, aldatu edo ezabatu.",
                failed: "Bozketa itxi da ({{closed}}). Hautestontzi bat ezin izan da zigilatu: blokeatuta geratzen da, eta gorabehera egunkarietan dago.",
                closedBySignatures:
                    "Itxi dutenak: {{names}}, beren sinadurekin, {{code}} sinadura-kodearekin.",
                closedByUser: "Itxi duena: {{username}}.",
                closedBySchedule: "Programatutako bozketa-itxierak itxi du.",
                column: {
                    area: "Eremua",
                    status: "Egoera",
                    inTheBox: "Hautestontzian",
                    counted: "Zenbatuak",
                    sealedAt: "Zigilatua",
                    sealHash: "Zigiluaren hash-a",
                    record: "Zigiluaren erregistroa",
                },
                status: {
                    open: "Irekita",
                    sealing: "Zigilatzea: {{time}}",
                    publishing: "Zigilatuta, argitaratzen",
                    sealed: "Zigilatuta",
                    failed: "Zigilatu gabe: gorabehera",
                    due: "Zigilatzen orain",
                    overdue: "Zigilatzea berandu",
                },
                help: {
                    publishing:
                        "Hautestontzia blokeatuta dago eta bere zigilua iragarki-taulan dago. Zigiluaren erregistroa argitaratzen ari da.",
                    counted:
                        "Zenbatzen diren botoak: boto-eskubidea duen bozkatzaile bakoitzaren azken boto baliozkoa. Hautestontziko gainerakoak bozkatzailearen geroagoko boto batek ordezkatu zituen, baztertu egin ziren, edo boto-eskubiderik ez duen bozkatzaile batek eman zituen.",
                },
                copyHash: "Kopiatu zigiluaren hash-a",
                copied: "Zigiluaren hash-a kopiatu da",
                copyError: "Ezin izan da zigiluaren hash-a kopiatu",
                notYet: "Oraindik ez",
                openRecord: "Ireki zigiluaren erregistroa (eremua: {{area}})",
                downloadRecord: "Deskargatu zigiluaren erregistroa (eremua: {{area}})",
                recordRestricted:
                    "Mugatua: eskatu dokumentuak deskarga ditzakeen administratzaile bati.",
                recordError: "Ezin izan da zigiluaren erregistroa deskargatu. Saiatu berriro.",
                recordMissing:
                    "Zigiluaren erregistroaren dokumentua falta da: jakinarazi gorabehera gisa.",
                beforeClose: "Eremu bakoitzeko hautestontzia bozketa ixtean zigilatzen da.",
                notStarted:
                    "Bozketa ez da oraindik ireki. Eremu bakoitzeko hautestontzia bozketa ixtean zigilatzen da.",
                openOn: "Bozketa irekita dago kanal hauetan: {{channels}}. Eremu bakoitzeko hautestontzia bozketa ixtean zigilatzen da.",
                paused: "Bozketa pausatuta dago. Eremu bakoitzeko hautestontzia bozketa ixtean zigilatzen da.",
                holding_one:
                    "{{channels}} gaituta dago eta ez da itxi: gelditu ezazu hautestontziak zigilatzeko.",
                holding_other:
                    "{{channels}} gaituta daude eta ez dira itxi: gelditu itzazu hautestontziak zigilatzeko.",
                sealingNow: "Bozketa itxi da ({{closed}}). Hautestontziak zigilatzen ari dira.",
                sealingPastGrace:
                    "Bozketa itxi da ({{closed}}). Grazia-aldia amaitu da ({{deadline}}); hautestontziak zigilatzen ari dira.",
                why: {
                    due: "Zigilatzen ari da: minutu bat arte iraun dezake.",
                    channelOpen:
                        "{{channel}} gaituta dago oraindik eta ez da itxi: gelditu ezazu hautestontzia zigilatzeko.",
                    channelNotEnabled:
                        "{{channel}} ez dago itxita, ezta gaituta ere hauteskunde honetan: gelditu ezazu hautestontzia zigilatzeko.",
                    channelHasBallots:
                        "{{channel}} kanalak botoak ditu hautestontzi honetan eta ez da itxi: gelditu ezazu hautestontzia zigilatzeko.",
                    datafixVotes_one:
                        "{{count}} boto Datafix-en bideratzen ari da: hautestontzia ebazten denean zigilatuko da.",
                    datafixVotes_other:
                        "{{count}} boto Datafix-en bideratzen ari dira: hautestontzia ebazten direnean zigilatuko da.",
                    sequencer_one:
                        "{{count}} boto ez dago oraindik iragarki-taulan: hautestontzia sekuentziatzaileak gehitzen duenean zigilatuko da.",
                    sequencer_other:
                        "{{count}} boto ez daude oraindik iragarki-taulan: hautestontzia sekuentziatzaileak gehitzen dituenean zigilatuko da.",
                    stale: "Azken saiakera: {{time}}. Baliteke zigilatzailea martxan ez egotea. Egiaztatu Beat eta zigilatze-langilea.",
                    notTried:
                        "Oraindik ez da saiatu: baliteke zigilatzailea martxan ez egotea. Egiaztatu Beat eta zigilatze-langilea.",
                    errorCategory: {
                        board: "Azken saiakerak ezin izan du iragarki-taulara iritsi; minuturo saiatzen da berriro.",
                        census: "Azken saiakerak ezin izan du bozkatzaile-zerrenda irakurri; minuturo saiatzen da berriro.",
                        keystore:
                            "Azken saiakerak ezin izan du sinadura-gakoa lortu; minuturo saiatzen da berriro.",
                        storage:
                            "Azken saiakerak ezin izan du zigiluaren erregistroa fitxategi-biltegira igo; minuturo saiatzen da berriro.",
                        settings:
                            "Azken saiakerak ezin izan ditu hauteskundearen ezarpenak irakurri; minuturo saiatzen da berriro.",
                        other: "Azken saiakerak huts egin du; minuturo saiatzen da berriro. Zerbitzuaren egunkarian daude xehetasunak.",
                        ballots:
                            "Azken saiakerak oraindik irakurri ezin den edo oraindik bideratzen ari den boto bat aurkitu du; minuturo saiatzen da berriro.",
                        database:
                            "Azken saiakera ezin izan da datu-basean osatu; minuturo saiatzen da berriro.",
                    },
                },
                failure: {
                    ballotIdMismatch: "Boto bat ez dator bat bere Boto IDarekin.",
                    missingContent: "Boto batek ez du edukirik edo Boto IDrik.",
                    unreadable: "Ezin da boto bat irakurri.",
                    inProgress: "Boto bat oraindik bideratzen ari da.",
                    alreadyOnBoard: "Hautestontzi honen zigilu bat badago jada iragarki-taulan.",
                    noBoard: "Hauteskunde-gertaerak ez du iragarki-taularik.",
                    unknownChannel: "Boto batek boto-kanal ezezagun bat du.",
                    unrecorded: "Boto batek ez du boto-emate erregistrorik iragarki-taulan.",
                },
                incident: {
                    title_one: "{{count}} hautestontzi ezin izan da zigilatu",
                    title_other: "{{count}} hautestontzi ezin izan dira zigilatu",
                    body: "Gorabehera bat da: hautestontzi horietako bakoitza blokeatuta geratzen da eta ezin da zenbatu. Jarraitu zigilatze hutsetarako prozedura.",
                    line: "{{election}}, {{area}}: {{reason}}",
                },
            },
            ipAddress: {
                emptyState: "Ez dago botorik oraindik.",
                title: "IP Helbideak",
                ip: "IP",
                country: "Herrialdea",
                VoteCount: "Boto Kopurua",
                ElectionName: "Hauteskunde Izena",
                VotersId: "Bozkatzaileen IDa",
            },
        },
        electionEventScreen: {
            dataUnavailable: "Datuak ez daude erabilgarri hauteskunde-ekitaldi honetarako.",
            noAccessibleTabs:
                "Ez duzu sarbiderik hauteskunde-ekitaldi honetako fitxa erabilgarrietara.",

            common: {
                subtitle: "Hauteskunde gertaera konfigurazioa.",
                showMore: "Erakutsi Gehiago",
                showLess: "Erakutsi Gutxiago",
                adminPortal: "Admin Portala",
                allowPublishAfterLockdown:
                    "Hauteskunde gertaera argitalpena blokearen ondoren soilik baimendu",
                reset: "Berrezarri iragazki pertsonalizatua",
            },
            edit: {
                general: "Orokorra",
                dates: "Datak",
                customUrls: "URL Aurrizki Pertsonalizatuak",
                votingPeriod: "Bozketa Aldia",
                language: "Hizkuntza",
                allowed: "Baimendutako Bozketa Kanalak",
                materials: "Laguntza Materialak",
                ballotReceipts: "Boto-txartelen ordezkagiriak",
                ballotDesign: "Bozketa Diseinua",
                templates: "Txantiloiak",
                reorder: "Berrantolatu hauteskundeak",
                advancedConfigurations: "Konfigurazio Aurreratuak",
                importCandidates: "Inportatu Hautagaiak",
                custom_filters: "Iragazki pertsonalizatuak",
                voter_authentication: "Bozkatzaile Autentifikazioa",
                realm_attributes: "Keycloak-en realm atributuak",
                realm_attributes_load_error: "Errorea Keycloak-en realm atributuak kargatzean",
                realm_attributes_update_error: "Errorea Keycloak-en realm atributuak eguneratzean",
                realm_attributes_not_loaded:
                    "Keycloak-en realm atributuak ez dira kargatu; aldaketak ez dira gorde",
                password_policy: "Pasahitz-politika",
                password_policy_load_error: "Errorea Keycloak-en pasahitz-politika kargatzean",
                password_policy_update_error: "Errorea Keycloak-en pasahitz-politika eguneratzean",
                password_policy_not_loaded:
                    "Keycloak-en pasahitz-politika ez da kargatu; aldaketak ez dira gorde",
            },
            customUrls: {
                login: "Sarrera",
                enrollment: "Matrikula",
            },
            localization: {
                emptyHeader: "Ez da hizkuntzarik ezarri gertaeraarako",
                selectLanguage: "Hautatu Hizkuntza",
                notify: {
                    success: "Lokalizazioa arrakastaz eguneratua",
                    error: "Lokalizazio eguneraketa huts egin du",
                    duplicateKey: "Giltza eta atari-esparru hori dituen ordezkapen bat badago.",
                    invalidDateTimeFormat:
                        "Data/orduaren formatu baliogabea. Erabili yyyy, MM, dd, HH, mm, ss tokenak (adib. dd/MM/yyyy HH:mm).",
                    invalidTimeZoneText: "Testu honek {{placeholders}} gorde behar ditu.",
                },
                common: {
                    title: "Lokalizazioa",
                    subTitle: "Lokalizazio konfigurazioa",
                },
                labels: {
                    key: "Giltza",
                    scope: "Atariaren esparrua",
                    value: "Balioa",
                },
                scopes: {
                    legacy: "Legatua ({{portal}})",
                    global: "Globala",
                    votingPortal: "Bozketa-ataria",
                    ballotVerifier: "Boto-paperen egiaztatzailea",
                    resultsPortal: "Emaitzen ataria",
                    adminPortal: "Administrazio-ataria",
                    templates: "Txostenak eta mezuak",
                },
            },
            field: {
                passwordPolicy: {
                    minimumLength: "Gutxieneko luzera",
                    maximumLength: "Gehieneko luzera",
                    includeUppercase: "Sartu letra larriak",
                    includeLowercase: "Sartu letra xeheak",
                    includeDigits: "Sartu digituak",
                    includeSpecialCharacters: "Sartu karaktere bereziak",
                    help: {
                        minimumLength: "Pasahitzak izan behar duen gutxieneko karaktere kopurua.",
                        maximumLength: "Pasahitzak izan dezakeen gehieneko karaktere kopurua.",
                        includeUppercase: "Pasahitzak gutxienez letra larri bat izan behar du.",
                        includeLowercase: "Pasahitzak gutxienez letra xehe bat izan behar du.",
                        includeDigits: "Pasahitzak gutxienez digitu bat izan behar du.",
                        includeSpecialCharacters:
                            "Pasahitzak gutxienez karaktere berezi bat izan behar du.",
                    },
                    notConfigured:
                        "Ez dago pasahitz-politikarik konfiguratuta. Gordetzean, beheko balio lehenetsiak aplikatuko dira.",
                    errors: {
                        lengthRange:
                            "Pasahitzaren luzera-balioek 1 eta 256 arteko zenbaki osoak izan behar dute.",
                        minimumExceedsMaximum:
                            "Gutxieneko luzerak ezin du gehieneko luzera gainditu.",
                        characterClassRequired:
                            "Hautatu gutxienez karaktere-klase bat pasahitzerako.",
                    },
                },
                name: "Izena",
                alias: "Ezizena",
                externalId: "Kanpoko IDa",
                description: "Deskribapena",
                startDateTime: "Hasiera Data eta Ordua",
                endDateTime: "Amaiera Data eta Ordua",
                language: "Hizkuntza",
                votingChannels: "Bozketa Kanalak",
                materialActivated: "Laguntza Materialak Aktibatuta",
                supportMaterialsPolicy: {
                    label: "Laguntza Materialen Politika",
                    helperText:
                        "Bozkatzeko Derrigorrezkoa aukeratzen bada, bozkatzaileek boto bat eman ahal izan aurretik Laguntza Material bakoitza ireki eta irakurri dutela berretsi beharko dute.",
                    options: {
                        off: "Desaktibatuta",
                        optional: "Aukerakoa",
                        mandatory_for_voting: "Bozkatzeko Derrigorrezkoa",
                    },
                },
                materialTitle: "Izenburua",
                materialSubTitle: "Azpititulua",
                logoUrl: "Logo URLa",
                userVerification:
                    "Bozkatzaileak eskuz egiaztatzeko erabiliko den txantiloi pertsonalizatu bat sar dezakezu",
                redirectFinishUrl: "Berbideratu Amaiera URLa",
                kioskRedirectFinishUrl: "Kioskoaren amaierako berbideratze URLa",
                css: "CSS Pertsonalizatua",
                skipElectionList: "Saltatu Hauteskunde Zerrenda Pantaila",
                showUserProfile: "Erakutsi Erabiltzaile Profila",
                ballotReceipts: {
                    checksPeriod: {
                        policyLabel: "Emandako botoak egiaztatzeko epea",
                        helper: "Zenbat denboraz bilatu dezaketen hautesleek emandako botoa eta inprimatu haren agiria Bozketa Atarian.",
                        options: {
                            "unlimited": "Mugarik gabe",
                            "until-date": "Data batera arte",
                        },
                    },
                    checksAvailableUntil: "Egiaztapenak noiz arte ({{timezone}})",
                    checksAvailableUntilRequired:
                        "Sartu botoak noiz arte egiazta daitezkeen adierazten duen data eta ordua.",
                },
                voterAccessibilitySettingsPolicy: {
                    policyLabel: "Boto-emailearen irisgarritasun-ezarpenak",
                    options: {
                        disabled: "Ezkutatu irisgarritasun-ezarpenak",
                        enabled: "Eskaini testuaren tamaina, kontrastea, tartea eta mugimendua",
                    },
                },
                audioInstructionsPolicy: {
                    policyLabel: "Audio-argibideak",
                    options: {
                        "disabled": "Audio-argibiderik ez",
                        "recorded": "Igotako grabazioak soilik",
                        "recorded-or-synthesized":
                            "Igotako grabazioak, edo nabigatzailearen ahotsa halakorik ez dagoenean",
                    },
                },
                screenCapturePolicy: {
                    policyLabel: "Pantaila-kapturaren aurkako neurriak",
                    options: {
                        "disabled": "Bat ere ez",
                        "warn": "Oharra, gogorarazpenak eta ur-marka",
                        "warn-and-mask":
                            "Oharra, gogorarazpenak eta ur-marka; txartela ezkutatu egiten da leihoa erabiltzen ez denean, eta ez da inprimatzen",
                    },
                },
                showCastVoteLogs: {
                    policyLabel: "Erakutsi Logs Bozketa Taba",
                    options: {
                        "show-logs-tab": "Erakutsi Logs Bozketa Taba",
                        "hide-logs-tab": "Ez Erakutsi Logs Bozketa Taba",
                    },
                },
                lockdownState: {
                    title: "Setup locked since {{date}}",
                    titleUnknown: "Setup locked",
                    lockedList:
                        "Locked: generating new ballot publications, signing rules, lifecycle policies, monitoring settings, schedule changes other than voting, deleting the event.",
                    hiddenList:
                        "Hidden during lockdown: areas, texts, messaging and the Publish tab.",
                    stillWorks:
                        "Still works: voting (online and kiosk), voters and approvals, opening/closing/extending voting, keys, tally, reports.",
                    endsAt: "Ends {{date}}.",
                    noEnd: "No end scheduled.",
                    endAction: "End lockdown…",
                    endDialogTitle: "End lockdown",
                    endNowOption: "Now",
                    endAtOption: "At a date and time",
                    endConfirm:
                        "Setup becomes editable again. This is logged. No approval is required.",
                    endContinue: "Choose date and time…",
                    now: {
                        start: "Blokeatu orain",
                        end: "Amaitu blokeoa orain",
                        startConfirm:
                            "Hauteskunde-gertaera hau orain blokeatu? Bere konfigurazioa (txartelak, eremuak, lehiaketak, hautagaiak, konfigurazioa eta sinadura-arauak) segundotan izozten da. Onarpenak, hautesleak, bozketa-datak, gakoak eta zenbaketa erabilgarri jarraitzen dute.",
                        endConfirm:
                            "Hauteskunde-gertaera honen blokeoa orain amaitu? Bere konfigurazioa segundotan editagarria izango da berriro.",
                        startOk: "Blokeatu",
                        endOk: "Amaitu blokeoa",
                        startScheduled: "Blokeoa orain programatuta; segundotan aplikatzen da.",
                        endScheduled:
                            "Blokeoaren amaiera orain programatuta; segundotan aplikatzen da.",
                    },
                    scheduleEnd: "Programatu blokeoaren amaiera",
                    replaceEnd: "Ordeztu programatutako amaiera",
                    cancelEnd: "Utzi bertan behera programatutako amaiera",
                    ambiguousEnd: "Zain dagoen blokeo-amaiera baliogabea edo anbiguoa da.",
                    cancelInvalidEnds: "Utzi bertan behera zain dauden blokeo-amaiera guztiak",
                    since: "Blokeatuta {{date}} unetik.",
                    scheduledEnd: "Blokeoaren amaiera {{date}} unerako programatuta dago.",
                    endScheduled: "Blokeoaren amaiera programatuta dago.",
                    noScheduledEnd: "Ez dago blokeoaren amaierarik programatuta.",
                    banner: "Hauteskunde-ekitaldi hau blokeatuta dago.",
                    policyLabel: "Blokeo Egoera",
                    helperText:
                        "Programatu blokeo-aldiaren hasiera edo amaiera egoera hau aldatzeko.",
                    options: {
                        "locked-down": "Blokeatuta",
                        "not-locked-down": "Blokeatu gabe",
                    },
                },
                ballotBoxSealPolicy: {
                    policyLabel: "Hautestontzien Zigilu Politika",
                    helperText:
                        "Bozketa ixtean, eremu bakoitzeko hautestontzia zigilatzen da: bere botoen hash sinatu bat iragarki-taulara bidaltzen da, ezin da botorik gehitu, aldatu edo ezabatu, eta bozketa ezin da berriro hasi.",
                    locked: "Ezin da aldatu bozketa ireki ondoren.",
                    options: {
                        "seal-at-close": "Zigilatu ixtean",
                        "do-not-seal": "Ez zigilatu",
                    },
                    checking: "Bozketa ireki den egiaztatzen…",
                    lockedUnknown:
                        "Blokeatuta: ezin izan dira hauteskundeak irakurri, beraz ez dakigu bozketa ireki den.",
                    lockedOpened: "Blokeatuta: bozketa ireki da hauteskunde hauetan: {{names}}.",
                    lockedEvent: "Blokeatuta: bozketa ireki da hauteskunde-gertaera honetan.",
                    refused: "Hautestontzien Zigilu Politika ezin da aldatu bozketa ireki ondoren.",
                    settingLocked: "Zigilatu ixtean aukerarekin, zigilua ezarpen honen mende dago.",
                    settingRefused:
                        "Ezarpen hau ezin da aldatu bozketa ireki ondoren: Zigilatu ixtean aukerarekin, zigilua haren mende dago.",
                    boardRefused:
                        "Hauteskunde-gertaeraren iragarki-taula ezin da aldatu bozketa ireki ondoren: Zigilatu ixtean aukerarekin, zigiluak bertan argitaratzen dira.",
                },
                ballotBoxSealRecordPolicy: {
                    policyLabel: "Hautestontziaren zigiluaren erregistroa",
                    options: {
                        restricted: "Mugatua",
                        public: "Publikoa",
                    },
                    help: {
                        restricted:
                            "Administratzaileek soilik deskarga dezakete; partekatu behatzaileekin.",
                        public: "Gertaeraren identifikatzaileak dituen edonork deskarga dezake, saioa hasi gabe; boto bakoitza nola zenbatu den erakusten du.",
                    },
                },
                decodedBallots: {
                    policyLabel: "Deskodetutako boto-paperak emaitzen datu-basean sartu",
                    options: {"included": "Sartu", "not-included": "Ez sartu"},
                },
                fileIntegrityPolicy: {
                    policyLabel: "Hautesleen fitxategiaren osotasuna",
                    helperText:
                        "Eskatu modu independentean ziurtatutako SHA-256 hautesleak inportatu aurretik.",
                    options: {
                        OPTIONAL: "Aukerako SHA-256",
                        REQUIRED_SHA256: "Nahitaezko SHA-256",
                    },
                },
                contestEncryptionPolicy: {
                    options: {
                        "single-contest": "Galdera Bakarra",
                        "multiple-contests": "Galdera Anitzak",
                    },
                    policyLabel: "Galdera zifratze politika",
                },
                votingPortalDateTimeFormat: {
                    policyLabel: "Bozketa-atariko data eta orduaren formatua",
                    helperText:
                        'Gertaera osoari aplikatzen zaio. Hizkuntza bakoitzeko gainjartzeko, gehitu "votingPortalDateTimeFormat" gakoa Lokalizazioa fitxan, yyyy, MM, dd, HH, mm, ss tokenak erabiliz (adib. dd/MM/yyyy HH:mm). Ikus dokumentazioa xehetasunetarako.',
                    options: {
                        "legacy-gb-24h": "GB zaharra 24 h (dd/MM/yyyy HH:mm, 24h)",
                        "iso-local": "ISO lokala (yyyy-MM-dd HH:mm)",
                        "us-12h": "AEB 12 h (MM/dd/yyyy h:mm AM/PM)",
                        "locale-medium": "Locale Medium (data ertaina, ordu laburra)",
                        "date-only": "Date Only (ordurik gabe)",
                        "custom": "Formatu pertsonalizatua",
                    },
                    customFormat: {
                        label: "Data eta ordu formatu pertsonalizatua",
                        helperText:
                            "Erabili yyyy, MM, dd, HH, mm, ss tokenak (adib. dd/MM/yyyy HH:mm). Beste edozein karaktere literalki erakusten da.",
                        invalid:
                            "Formatu baliogabea. Erabili yyyy, MM, dd, HH, mm, ss tokenetako bat gutxienez.",
                    },
                },
                countDownPolicyOptions: {
                    NO_COUNTDOWN: "Ez dago Kontaketa Atzera",
                    COUNTDOWN: "Kontaketa Atzera",
                    COUNTDOWN_WITH_ALERT: "Kontaketa Atzera alerta batekin",
                    sectionTitle: "Bozketa Portala",
                    policyLabel: "Bozketa Portal Kontaketa Atzera politika",
                    coundownSecondsLabel:
                        "iraungitze aurretik kontaketa atzera erakusteko denbora segundotan",
                    alertSecondsLabel:
                        "iraungitze aurretik Saioa Itxi alerta erakusteko denbora segundotan",
                },
                voterSigningPolicy: {
                    "policyLabel": "Bozkatzaile Sinadura Politika",
                    "no-signature": "Sinadurarik ez",
                    "with-signature": "Sinadura batekin",
                    "with-credential": "Sinadura eta hautesle-kredentzialarekin",
                },
                receiptsPolicy: {
                    "policyLabel": "Hautetsontziak sinatutako ordezkagiriak",
                    "disabled": "Desgaituta",
                    "signed-by-ballot-box": "Hautetsontziak sinatuta",
                    "helperText":
                        "Aktibatuta dagoenean, hautetsontziak boto-txartel bakoitza berrikuspen-pantailan gorde eta sinatzen du, eta bozkatzaileak boto-txartelaren IDa hautetsontziak jaso ondoren bakarrik ikusten du. Bozkatzaileek beren boto-txartelak sinatzen dituzte. Aldatu ondoren, argitaratu berriro boto-txartelak.",
                    "lockedHelperText": "Ezin da aldatu bozketa hasi ondoren.",
                },
                VoterCertificatePolicy: {
                    policyLabel: "Bozkatzailearen ziurtagiri digitalaren politika",
                    enabled: "Gaituta",
                    disabled: "Desgaituta",
                },
                enrollment: {
                    policyLabel: "Matrikula",
                    options: {
                        enabled: "Gaituta",
                        disabled: "Desgaituta",
                    },
                },
                otp: {
                    policyLabel: "OTP",
                    options: {
                        enabled: "Gaituta",
                        disabled: "Desgaituta",
                    },
                },
                ceremoniesPolicy: {
                    policyLabel: "Giltza/Zenbaketa zeremonien politika",
                    options: {
                        "automated-ceremonies": "Zeremonia automatikoak baimendu",
                        "manual-ceremonies": "Eskuzko zeremoniak",
                    },
                },
                automaticRecountPolicy: {
                    policyLabel: "Inportazioa onartu ondorengo zenbaketa automatikoa",
                    options: {
                        enabled: "Gaituta",
                        disabled: "Desgaituta",
                    },
                },
                weightedVotingPolicy: {
                    policyLabel: "Bozketa Ponderatuaren Politika",
                    options: {
                        "areas-weighted-voting": "Eremuen araberako Bozketa Ponderatua",
                        "voters-weighted-voting": "Bozkatzaileen araberako Bozketa Ponderatua",
                        "disabled-weighted-voting": "Bozketa Ponderatua Desgaituta",
                    },
                    noDelegated:
                        "Bozkatzaileen araberako Bozketa Ponderatua ezin da Boto Delegatuarekin konbinatu",
                    noDecodedBallots:
                        "Bozkatzaileen araberako Bozketa Ponderatua ezin da emaitzetan deszifratutako botoak sartzearekin konbinatu",
                },
                delegatedVotingPolicy: {
                    policyLabel: "Botoa Eskualdatzeko Politika",
                    options: {
                        enabled: "Gaituta",
                        disabled: "Desgaituta",
                    },
                },
                batchAnonymityPolicy: {
                    policyLabel: "Loteen Anonimotasun Politika",
                    helperText:
                        "Baztertu aukerak zenbaketa geldiarazten du eremu bateko boto-paperen loteak bost bozkatzaile baino gutxiago dituenean, edo beste zenbaketa batek eremu eta lehiaketa bererako argitaratutako lotearen desberdina denean.",
                    options: {
                        warn: "Ohartarazi",
                        refuse: "Baztertu",
                    },
                },
                languageDetectionPolicy: {
                    policyLabel: "Hizkuntza detekzio politika",
                    options: {
                        "browser-detect": "Arakatzailetik detektatu",
                        "force-default": "Lehenetsia behartu",
                    },
                },
            },
            error: {
                endDate: "Amaiera data hasiera data baino beranduagokoa izan behar da",
                startDate: "Hasiera data etorkizunean egon behar da",
                noResult: "Ez dago Hauteskunde Gertaerarik oraindik",
                endDateInvalid: "Amaiera data etorkizunean egon behar da",
            },
            voters: {
                title: "Bozkatzaileak",
            },
            createElectionEventSuccess: "Hauteskunde Gertaera sortua",
            createElectionEventError: "Errorea hauteskunde gertaera sortzerakoan",
            ivr: {
                tabs: {
                    config: "Konfigurazioa",
                    blacklist: "Blokeatze-zerrenda",
                    prompts: "Ahots-mezuak",
                    emulator: "Emuladorea",
                },
                common: {
                    saveSuccess: "Behar bezala gorde da",
                    saveError: "Ezin izan da gorde",
                    deleteSuccess: "Behar bezala ezabatu da",
                    deleteError: "Ezin izan da ezabatu",
                },
                config: {
                    configuredPhone: "Konfiguratutako telefono-zenbakia",
                    infoMsg:
                        "Konfiguratu IVRaren fluxua eta haren propietateak behean. Xehetasun gehiagorako, jarri harremanetan Sequent-ekin.",
                },
                prompts: {
                    emptyMsg: "Oraindik ez da promptik sortu",
                    infoMsg:
                        "Konfiguratu IVRak erabiltzen dituen promptak. Iragarpen-promptak nahitaezkoak dira, eta sistema-promptak nahi diren hizkuntzetarako gainidatz daitezke. SSML onartzen da, hizkuntzak nahasteko ere bai.",
                    editorTitle: "Prompta",
                    editorSubtitle: "Promptaren konfigurazioa",
                },
                blacklist: {
                    columns: {
                        phone: "Telefono-zenbakia",
                        reason: "Arrazoia",
                        createdAt: "Sortze-data",
                        createdBy: "Nork sortua",
                        createdBefore: "Noiz baino lehen sortua",
                        createdAfter: "Noiz baino ondoren sortua",
                    },
                    emptyMsg: "Ez dago sarrerarik blokeatze-zerrendan",
                    infoMsg:
                        "Konfiguratu IVRaren blokeo-zerrenda. Zenbaki hauetatik datozen deiak automatikoki deskonektatuko ditu sistemak.",

                    noFilterMatch: "Ez dago emandako iragazkiekin bat datorren sarrerarik",
                    phoneRequired: "Telefono-zenbakia nahitaezkoa da",
                },
                emulator: {
                    infoMsg:
                        "Hautatu eremu bat eta nahi dituzun hauteskundeak IVR saioa probatzeko.",
                    apiStatus: {
                        unavailable: "Emuladore-sistema ez dago erabilgarri zure ingurunean",
                        loading: "Emuladore-sistema kargatzen",
                        error: "Errorea emuladore-sistema kargatzean",
                    },
                    hints: {
                        title: "Aholkuak",
                        publishRequired:
                            "Hauteskundeetan, galderetan edo hautagaietan egindako edozein aldaketa lehenik argitaratu behar da erabilgarri egon dadin. Dagokion eremurako azkenik argitaratutako boto-paper estiloak soilik erabiliko dira emuladorean.",
                        eventChangesImmediate:
                            "Hauteskunde-ekitaldian egindako aldaketak, hala nola IVR konfigurazioa edo mezuen gainidazketak, berehala egongo dira erabilgarri emuladorearen saioa berrabiaraztean.",
                        credentials: 'Baliozko bozkatzaile-IDa eta PINa "123" eta "123" dira.',
                    },
                    sendDtmf: "Bidali DTMF sarrera",
                    keypadInput: "Teklatuaren sarrera",
                    sendTimeout: "Bidali denbora-muga",
                    disconnected: "Deskonektatuta",
                    startSession: "Hasi saio berria",
                    endSession: "Amaitu saioa",
                    noStylesFound:
                        "Ez da aurkitu zure hautapenekin bat datorren argitaratutako boto-paper estilorik",
                    inputPlaceholder: "Sakatu {{keys}} (denbora-muga={{timeout}} s)",
                    inputPlaceholderOr: "edo",
                    inputPlaceholderAnyKeys:
                        "Idatzi gehienez {{maxDigits}} digitu (edozein digitu, denbora-muga={{timeout}} s)",
                    blacklistCaller: "Blokeatu deitzailea",
                    elections: "Hauteskundeak",
                    area: "Eremua",
                },
            },
            stats: {
                elegibleVoters: "Bozkatzaile Eskudunak",
                voters: "Egiazko Bozkatzaileak",
                elections: "Hauteskundeak",
                contests: "Galderak",
                areas: "Eremuak",
                sentEmails: "Bidali diren emailak",
                sentSMS: "Bidali diren SMSak",
                calendar: {
                    title: "Egutegia",
                    scheduled: "Programatua",
                },
            },
            keys: {
                createNew: "Sortu Giltzen Zeremonia",
                emptyHeader: "Ez dago Giltzen Zeremoniarik oraindik.",
                statusLabel: "Egoera",
                waitingKeys: "Giltzen Sorkuntza itxoiten..",
                started: "Hasita:",
                actions: {
                    participate: "Parte hartu giltzen zeremonian",
                    view: "Ikusi giltzen zeremonia",
                },
                breadCrumbs: {
                    configure: "Konfiguratu",
                    ceremony: "Zeremonia",
                    created: "Amaituta",
                    start: "Hasi",
                    status: "Egoera",
                    download: "Deskargatu",
                    check: "Egiaztatu",
                    success: "Amaituta",
                },
                notify: {
                    participateNow:
                        "Giltzen zeremonoia batean parte hartzeko gonbidatu zaituzte. Mesedez <1>sakatu zeremoniaren Giltza Ekintzaren</1> parte hartzeko.",
                },
            },
            tabs: {
                dashboard: "Panela",
                monitoring: "Monitorizazioa",
                data: "Datuak",
                ivr: "IVR",
                localization: "Lokalizazioa",
                voters: "Bozkatzaileak",
                areas: "Eremuak",
                keys: "Giltzak",
                tally: "Zenbaketa",
                tallySheetImports: "Akten inportazioa",
                publish: "Argitaratu",
                logs: "Egunkariak",
                tasks: "Atazak",
                events: "Programatutako Gertaerak",
                notifications: "Jakinarazpenak",
                reports: "Txostenak",
                approvals: "Onespenak",
                cas: "Ziurtagiriak",
            },
            tally: {
                emptyHeader: "Ez dago Zenbaketarik oraindik.",
                title: "Hauteskunde Gertaera Zenbaketa",
                elections: "Hauteskundeak",
                electionNumber: "Hauteskunde Kopurua",
                trustees: "Fideikomisarioak",
                permissionLabels: "Baimen Etiketak",
                status: "Egoera",
                tallyType: {
                    label: "Zenbaketa Mota",
                    ELECTORAL_RESULTS: "Hauteskunde Emaitzak",
                    INITIALIZATION_REPORT: "Hasierako Emaitzak",
                },
                create: {
                    title: "Sortu Zenbaketa",
                    subtitle: "Sortu Zenbaketa berri bat Hauteskunde Gertaera honetarako",
                    createTallyButton: "Hasi Zenbaketa Zeremonia",
                    createInitializationReportButton: "Sortu Hasierako Txostena",
                    error: {
                        create: "Errorea Zenbaketa sortzerakoan",
                    },
                    success: "Zenbaketa sortua",
                },
                logs: {
                    noLogs: "Ez daude egunkaririk eskuragarri",
                },
                notify: {
                    noKeysTally:
                        "Zenbaketa Zeremonia ezin da hasi Giltzen Zeremonia arrakastaz osatu arte.",
                    noPublication:
                        "Zenbaketa Zeremonia ezin da hasi Argitaratu fitxan argitalpen bat sortu arte.",
                    participateNow:
                        "Zenbaketa zeremonoia batean parte hartzeko gonbidatu zaituzte. Mesedez <1>sakatu zeremoniaren Giltza Ekintzaren</1> parte hartzeko.",
                    startDisabled:
                        "Ezin duzu zeremoniarekin jarraitu hauteskunderik hautatu ez delako edo hauteskundeak argitaratu ez direlako.",
                    ceremonyDisabled:
                        "Ezin duzu zeremoniarekin jarraitu zenbaketa saioa konektatu ez delako edo zeremonoia hastea baimenduta ez dagoelako.",
                },
            },
            importAreas: {
                title: "Inportatu Eremuak",
                subtitle: "Inportatu eremuen datuak",
                areaParagraph:
                    "Inportatu eremuak Komaz Banandutako Balioen (CSV) formatuko kalkulu-orri fitxategi bat erabiliz.",
                importSuccess: "Eremuak Arrakastaz Inportatuak",
                importError: "Errorea Eremuak inportatzerakoan",
                upsert: "Eguneratu Eremuak",
            },
            import: {
                eetitle: "Inportatu Hauteskunde Gertaera",
                eesubtitle: "Inportatu hauteskunde gertaera datuak",
                title: "Inportatu Bozkatzaileak",
                subtitle: "Inportatu bozkatzaileen datuak",
                voters: "Bozkatzaileak",
                votersParagraph:
                    "Inportatu bozkatzaileak Komaz Banandutako Balioen (CSV) formatuko kalkulu-orri fitxategia erabiliz. Deskargatu inportazio CSV fitxategiaren adibidea hemen.",
                electionEventParagraph: "Inportatu Hauteskunde Gertaerak JSON fitxategia erabiliz.",
                elections: "Hauteskundeak",
                areas: "Eremuak",
                sha: "Osotasun Egiaztapena (SHA-256)",
                cancel: "Ezeztatu",
                import: "Inportatu",
                fileUploadSuccess:
                    "Fitxategia zerbitzarira igo da - baina ez da inportatu oraindik",
                fileUploadError: "Errorea fitxategia igotzean",
                importVotersSuccess: "Bozkatzaileen Inportazioa Arrakastaz Programatua",
                importVotersError: "Errorea Bozkatzaileak inportatzerakoan",
                importElectionEventSuccess: "Hauteskunde gertaera arrakastaz inportatua",
                importElectionEventError: "Errorea hauteskunde gertaera inportatzerakoan",
                shaRequiredHelp:
                    "Sartu ziurtatutako 64 karaktereko SHA-256 hamaseitarra. Inportatzeko beharrezkoa da.",
                shaDialog: {
                    ok: "Bai, Inportatu Osotasun Egiaztapenik gabe",
                    cancel: "Itzuli",
                    title: "Inportatu Osotasun Egiaztapenik gabe?",
                    description:
                        "Ez duzu Osotasun Egiaztapena (SHA-256) eremua bete. Mesedez, berretsi fitxategi egokia inportatzen ari zarela eta inportatu nahi duzula.",
                },
                passwordDialog: {
                    title: "Deszifratze Pasahitza",
                    description: "Sartu pasahitza fitxategia deszifratzeko",
                    label: "Pasahitza",
                    copyPassword: "Kopiatu Pasahitza",
                    ok: "Ados",
                },
            },
            export: {
                title: "Esportatu Hauteskunde Gertaera",
                subtitle:
                    "Esportazioa eragiketa luzea izan daiteke. Ziur zaude erregistroak esportatu nahi dituzula?",
                encryptWithPassword: "Zifratu Pasahitzarekin",
                passwordForcedNote:
                    "Artxiboa pasahitzarekin babestuko da nolanahi ere: txostenak, eskaerak eta iragarki-taulako datuak beti zifratzen dira. Markatu laukia bozkatzaileen eremu sekretu deszifratuak ere sartzeko.",
                integrationSecrets: "Integrazio sekretuak (zerbitzu kredentzialak)",
                integrationSecretsNote:
                    "Deszifratu ondoren, artxiboak Scanovate-ren liveness sekretua testu argian izango du. Gorde artxiboa eta haren pasahitza ezkutuan, eta inportatu soilik Liveness Plus zerbitzu hori erabili behar den lekuan.",
                includeVoters: "Sartu Bozkatzaileak",
                activityLogs: "Jarduera Egunkariak",
                bulletinBoard: "Iragarki Taula",
                publications: "Argitalpenak",
                s3Files: "S3 Fitxategiak",
                scheduledEvents: "Programatutako Gertaerak",
                exportSuccess: "Hauteskunde Gertaera arrakastaz esportatua",
                exportError: "Errorea Hauteskunde Gertaera esportatzerakoan",
                passwordTitle: "Pasahitza",
                passwordDescription: "Fitxategia deszifratzeko pasahitza:",
                copiedSuccess: "Pasahitza arbelera kopiatu da",
                copiedError: "Errorea pasahitza kopiatzerakoan",
                reports: "Txostenak",
                applications: "Aplikazioak",
                tally: "Zenbaketa",
                certificates: "Ziurtagiriak",
            },
            taskNotification:
                "{{action}} hasi da. Bere egoera Ataza Exekuzio taulan ikus dezakezu.",
        },
        electionScreen: {
            common: {
                title: "Hauteskundea",
                subtitle: "Hauteskunde konfigurazioa.",
                fileLoaded: "Fitxategia kargatua",
                noPermission: "Ez duzu hauteskunde hau atzitzeko baimenik.",
            },
            edit: {
                general: "Orokorra",
                dates: "Datak",
                votingPeriod: "Bozketa Aldia",
                language: "Hizkuntza",
                allowed: "Baimendutako Bozketa Kanalak",
                default: "Lehenetsia",
                defaultLang: "Lehenetsitako hizkuntza",
                receipts: "Jaso-agiriak",
                image: "Irudia",
                advanced: "Konfigurazio Aurreratua",
                numAllowedVotes: "Baimendutako boto kopurua",
                reorder: "Berrantolatu galderak",
                castVoteConfirm: "Boto Berrespena Modal",
                gracePeriodPolicy: "Grazia Aldia",
                allowTallyPolicy: "Baimendu Zenbaketa",
                permissionLabel: "Baimen Etiketa",
                custom_filters: "Iragazki pertsonalizatuak",
            },
            field: {
                name: "Izena",
                language: "Hizkuntza",
                votingChannels: "Bozketa Kanalak",
                startDateTime: "Hasiera Data eta Ordua",
                endDateTime: "Amaiera Data eta Ordua",
                startDateTimeWithTimezone: "Hasiera Data eta Ordua ({{timezone}})",
                endDateTimeWithTimezone: "Amaiera Data eta Ordua ({{timezone}})",
                scheduledOpening: "Programatutako Irekiera",
                scheduledClosing: "Programatutako Itxiera",
                alias: "Ezizena",
                description: "Deskribapena",
                securityConfirmationHtml: "Segurtasun-berrespena HTML",
                ivrPrompt: "IVR mezua",
                externalId: "Kanpoko IDa",
            },
            securityConfirmationPolicy: {
                label: "Segurtasun-berrespeneko kontrol-laukiaren politika",
                none: "Bat ere ez",
                mandatory: "Derrigorrezkoa",
            },
            error: {
                fileError: "Errorea fitxategia igotzean",
                fileLoaded: "Fitxategia kargatua",
                endDate: "Amaiera data hasiera data baino beranduagokoa izan behar da",
                startDate: "Hasiera data etorkizunean egon behar da",
                endDateInvalid: "Amaiera data etorkizunean egon behar da",
            },
            createElectionEventSuccess: "Hauteskunde Gertaera sortua",
            createElectionEventError: "Errorea hauteskunde gertaera sortzerakoan",
            tabs: {
                dashboard: "Panela",
                monitoring: "Monitorizazioa",
                data: "Datuak",
                voters: "Bozkatzaileak",
                publish: "Argitaratu",
                logs: "Egunkariak",
                approvals: "Onespenak",
                tallySheets: "Kontaketa orriak",
            },
            gracePeriodPolicy: {
                "label": "Grazia Aldi Politika",
                "no-grace-period": "Graziazko aldirik ez",
                "grace-period-without-alert": "Graziazko aldia alertarik gabe",
                "gracePeriodSecs": "Graziazko aldia segundotan",
            },
            allowTallyPolicy: {
                "allowed": "Baimenduta",
                "disallowed": "Baimendu gabe",
                "requires-voting-period-end": "Bozketa Aldi Amaiera Behar du",
            },
            initializeReportPolicy: {
                "label": "Hasierako Txosten Politika",
                "not-required": "Ez da Beharrezkoa",
                "required": "Beharrezkoa",
            },
            castVoteGoldLevelPolicy: {
                label: "Urre maila Autentifikazio Politika",
                options: {
                    "gold-level": "Urre maila Autentifikazioa",
                    "no-gold-level": "Ez da Urre maila Autentifikaziorik",
                },
            },
            slates: {
                title: "Hautagai-zerrendak",
                configuration: "Hautagai-zerrenden konfigurazioa (JSON)",
                helper: "Izendun hautagai-zerrendak eta bakoitzak lehia bakoitzean aurkezten dituen hautagaiak. Utzi hutsik hautagai-zerrendarik gabeko hauteskunde baterako.",
                loading:
                    "Hauteskundearen lehiak eta hautagaiak kargatzen ari dira oraindik. Saiatu berriro une batean.",
                mobileCandidateLists: {
                    label: "Hautagaien zerrendak mugikorrean",
                    helper: "Nola agertzen den hasieran hautagai-zerrenda bakoitzaren hautagaien zerrenda mugikorrean. Hautesleak beti ireki edo itxi dezake.",
                    options: {
                        collapsed: "Tolestuta",
                        expanded: "Zabalduta",
                    },
                },
            },
            startScreenTitlePolicy: {
                label: "Hasierako pantailaren titulu politika",
                options: {
                    "election": "Hauteskundearen titulua",
                    "election-event": "Hauteskunde-ekitaldiaren titulua",
                },
            },
            consolidatedReportPolicy: {
                label: "Txosten bateratuaren politika",
                options: {
                    "generate": "Sortu",
                    "do-not-generate": "Ez sortu",
                },
            },
            declineToVotePolicy: {
                label: "Bozkatzeari uko egiteko politika",
                options: {
                    enabled: "Gaituta",
                    disabled: "Desgaituta",
                },
            },
            blankBallotsPolicy: {
                label: "Boto-txartel zurien politika",
                options: {
                    enabled: "Gaituta",
                    disabled: "Desgaituta",
                },
            },
            votingScreenBackPolicy: {
                label: "Bozketa-pantailako atzera botoiaren politika",
                options: {
                    "election-selection-screen": "Joan hauteskundeak hautatzeko pantailara",
                    "start-screen": "Joan hauteskundearen hasierako pantailara",
                },
            },
        },
        tenantScreen: {
            common: {
                title: "Maizterrak",
            },
            new: {
                subtitle: "Sortu maizter berria",
            },
            createSuccess: "Maizterra sortua",
            createError: "Errorea maizterra sortzerakoan",
        },
        usersAndRolesScreen: {
            noPermissions: "Ez duzu erabiltzaileak edo rolak atzitzeko baimenik.",
            common: {
                title: "Erabiltzaileak eta Rolak",
                subtitle: "Konfigurazio orokorra",
                mobileNumber: "Mugikorra",
            },
            editPassword: {
                passwordPolicyViolation:
                    "Pasahitzak ez du betetzen hauteskunde-gertaera honetako Pasahitz-politika. Berrikusi politika Hauteskunde-gertaeraren datuak atalean eta idatzi baliozko pasahitz bat.",
                passwordPolicyRules: {
                    minimumLength: "Pasahitzaren gutxieneko luzera {{count}} da.",
                    maximumLength: "Pasahitzaren gehieneko luzera {{count}} da.",
                    uppercase: "Beharrezko letra larriak: {{count}}.",
                    lowercase: "Beharrezko letra xeheak: {{count}}.",
                    digits: "Beharrezko digituak: {{count}}.",
                    specialCharacters: "Beharrezko karaktere bereziak: {{count}}.",
                },
                label: "Aldatu pasahitza",
                temporatyLabel: "Behin-behinekoa",
                temporatyInfo:
                    "Gaituta badago, erabiltzaileak pasahitza aldatu beharko du hurrengo sarreran",
            },
            users: {
                title: "Erabiltzaileak",
                subtitle: "Ikusi eta editatu erabiltzaile datuak",
                review: {
                    title: "Aldaketak berrikusi",
                    subtitle: "Berretsi eguneratze hauek bidali aurretik.",
                    confirm: "Aldaketak berretsi",
                    noChanges: "Ez dago berrikusteko aldaketarik",
                    field: "Eremua",
                    currentValue: "Uneko balioa",
                    newValue: "Balio berria",
                },
                edit: {
                    title: "Erabiltzaile Datuak",
                    subtitle: "Ikusi eta editatu erabiltzailea",
                },
                create: {
                    title: "Erabiltzailea",
                    subtitle: "Sortu erabiltzailea",
                },
                fields: {
                    "has_voted": "Bozkatu du",
                    "support_materials_viewed": "Laguntza Materialak Ikusita",
                    "vote-weight": "Botoaren pisua",
                    "voted-channel": "Boto-kanala",
                    "disable-comment": "Desgaitzeko iruzkina",
                    "username": "Erabiltzaile izena",
                    "first_name": "Izena",
                    "last_name": "Abizena",
                    "email": "Emaila",
                    "enabled": "Gaituta",
                    "emailVerified": "Emaila Egiaztatua",
                    "groups": "Taldeak",
                    "attributes": "Atributuak",
                    "area": "Eremua",
                    "password": "Pasahitza",
                    "repeatPassword": "Errepikatu Pasahitza",
                    "savePassword": "Gorde Pasahitza",
                    "passwordMismatch": "Pasahitzek bat egin behar dute",
                    "passwordLengthValidate": "Pasahitzak gutxienez 8 karaktere izan behar ditu",
                    "passwordUppercaseValidate": "Pasahitzak gutxienez maiuskula bat izan behar du",
                    "passwordLowercaseValidate": "Pasahitzak gutxienez minuskula bat izan behar du",
                    "passwordDigitValidate": "Pasahitzak gutxienez zenbaki bat izan behar du",
                    "passwordSpecialCharValidate":
                        "Pasahitzak gutxienez karaktere berezi bat izan behar du",
                    "trustee": "Fideikomisario gisa jardun",
                    "permissionLabel": "Baimen Etiketa",
                    "authorized-election-ids": "Hauteskundeak",
                },
                delete: {
                    body: "Ziur zaude erabiltzaile hau ezabatu nahi duzula?",
                    bulkBody: "Ziur zaude hautatutako erabiltzaileak ezabatu nahi dituzula?",
                    bulkBodySelected:
                        "Hautatutako {{count}} erabiltzaileak ezabatu? Ezin da desegin.",
                    bulkBodyChoose:
                        "{{count}} erabiltzaile daude hautatuta. Horren ordez, uneko iragazkiekin bat datozen erabiltzaile guztiak ezaba ditzakezu, eta gehiago izan daitezke. Ezin da desegin.",
                    okSelected: "Ezabatu hautatutakoak ({{count}})",
                    okAllMatching: "Ezabatu bat datozen guztiak",
                },
                notifications: {
                    exportError: "Errorea erabiltzaileak esportatzerakoan",
                    deleteError: "Errorea erabiltzailea ezabatzerakoan",
                    deleteSuccess: "Erabiltzailea ezabatua",
                    multipleDeleteSuccess: "Erabiltzaileak ezabatuak",
                },
            },
            voters: {
                voterInformationLetter: {
                    label: "Bozkatzailearen informazio-gutuna",
                    generate: "Sortu",
                    confirmation:
                        "Bozkatzaile honentzako informazio-gutuna sortu? Pasahitz berri bat esleituko da eta PDF zifratu batean sartuko da.",
                    generationStarted: "Informazio-gutuna sortzen hasi da",
                    generationError: "Ezin izan da informazio-gutuna sortu",
                    policyNotConfigured:
                        "Pasahitz-politika ez dago konfiguratuta. Konfiguratu Hauteskunde-gertaeraren datuak atalean gutuna sortu aurretik.",
                    policyMinimumLengthMissing:
                        "Pasahitz-politikak gutxieneko luzera izan behar du gutuna sortu aurretik.",
                    policyCharacterClassMissing:
                        "Pasahitz-politikak gutxienez karaktere-klase bat izan behar du gutuna sortu aurretik.",
                },
                title: "Bozkatzaileak",
                subtitle: "Ikusi eta editatu bozkatzaile datuak",
                secretAttribute: {
                    storedPlaceholder: "Gordetako balio zifratua",
                    reveal: "Erakutsi",
                    hide: "Ezkutatu",
                    revealError: "Ezin izan da bozkatzailearen eremu zifratua erakutsi",
                    includeInExport: "Sartu deszifratutako bozkatzailearen eremu sekretuak",
                    exportWarning:
                        "Esportazio sentikorra: deskargatutako CSVak eremu hauek testu arruntean izango ditu.",
                    clear: "Garbitu",
                    add: "Gehitu balioa",
                    remove: "Kendu balioa",
                },
                review: {
                    title: "Aldaketak berrikusi",
                    subtitle: "Berretsi eguneratze hauek bidali aurretik.",
                    confirm: "Aldaketak berretsi",
                    noChanges: "Ez dago berrikusteko aldaketarik",
                    field: "Eremua",
                    currentValue: "Uneko balioa",
                    newValue: "Balio berria",
                },
                logs: {
                    label: "Erabiltzailearen Egunkariak",
                },
                create: {
                    title: "Bozkatzailea",
                    subtitle: "Sortu Bozkatzailea",
                },
                manualVerification: {
                    label: "Identitatea eskuz egiaztatu",
                    verify: "Egiaztapen-dokumentua eskatu",
                    body: "Eskatu hautesle honentzako QR kodea duen PDF pribatua. Sinadurak behar badira, dokumentua onartu ondoren bakarrik emango da. Horrek ez du inskripzio-eskaerarik onartzen.",
                    noEmailOrPhone:
                        "Bozkatzaile hau ezin da eskuz egiaztatu email helbiderik edo telefono zenbakirik ez duelako.",
                    waiting: "Dokumentua sinaduren zain dago.",
                    download: "Egiaztapen-dokumentua deskargatu",
                },
                emptyHeader: "Ez dago bozkatzailerik oraindik.",
                askCreate: "Bat sortu nahi duzu?",
                errors: {
                    editError: "Errorea bozkatzailea editatzerakoan",
                    editErrorReason: "Errorea bozkatzailea editatzerakoan: {{reason}}",
                    editSuccess: "Bozkatzailea editatua",
                    createError: "Errorea bozkatzailea sortzerakoan",
                    createErrorReason: "Errorea bozkatzailea sortzerakoan: {{reason}}",
                    createSuccess: "Bozkatzailea sortua",
                    attribute: {
                        invalidNamed: '"{{field}}" baztertu da: {{constraint}}',
                        fieldsToCorrect: "Eremu batzuk zuzendu behar dira gorde aurretik",
                        hintBetween: "{{min}} eta {{max}} karaktere artean",
                        hintMin: "Gutxienez {{min}} karaktere",
                        hintMax: "Gehienez {{max}} karaktere",
                        andMore: "eta beste {{count}}",
                        invalidLength:
                            '"{{field}}" eremuak {{min}} eta {{max}} karaktere artean izan behar ditu',
                        tooShort: '"{{field}}" eremuak gutxienez {{min}} karaktere izan behar ditu',
                        tooLong: '"{{field}}" eremuak gehienez {{max}} karaktere izan behar ditu',
                        required: '"{{field}}" nahitaezkoa da',
                        invalidEmail: '"{{field}}" baliozko helbide elektronikoa izan behar da',
                        invalidFormat: '"{{field}}" ez dauka espero den formatua',
                        invalid: '"{{field}}" balio baliogabea dauka',
                    },
                    createPasswordError:
                        "Bozkatzailea sortua, baina ezin izan da bere pasahitza ezarri",
                    createPasswordErrorReason:
                        "Bozkatzailea sortua, baina ezin izan da bere pasahitza ezarri: {{reason}}",
                },
                delete: {
                    body: "Ziur zaude bozkatzaile hau ezabatu nahi duzula?",
                    bulkBody: "Ziur zaude hautatutako bozkatzaileak ezabatu nahi dituzula?",
                    bulkBodySelected:
                        "Hautatutako {{count}} bozkatzaileak ezabatu? Ezin da desegin.",
                    bulkBodyChoose:
                        "{{count}} bozkatzaile daude hautatuta. Horren ordez, uneko iragazkiekin bat datozen bozkatzaile guztiak ezaba ditzakezu, eta gehiago izan daitezke. Ezin da desegin.",
                    okSelected: "Ezabatu hautatutakoak ({{count}})",
                    okAllMatching: "Ezabatu bat datozen guztiak",
                },
                notifications: {
                    exportError: "Errorea bozkatzaileak esportatzerakoan",
                    deleteError: "Errorea bozkatzailea ezabatzerakoan",
                    deleteSuccess: "Bozkatzailea ezabatua",
                    multipleDeleteSuccess: "Bozkatzaileak ezabatuak",
                    manualVerificationError: "Errorea identitatea eskuz egiaztatzea eskatzean",
                    manualVerificationSuccess:
                        "Identitatea eskuz egiaztatzeko dokumentua deskargatzen.",
                },
            },
            roles: {
                title: "Rolak",
                edit: {
                    title: "Rol Datuak",
                    subtitle: "Ikusi eta editatu rola",
                },
                create: {
                    title: "Rola",
                    subtitle: "Sortu rola",
                },
                errors: {
                    createError: "Errorea rola sortzerakoan",
                    createSuccess: "Rola sortua",
                },
                fields: {
                    name: "Izena",
                },
                delete: {
                    body: "Ziur zaude rol hau ezabatu nahi duzula?",
                },
                notifications: {
                    deleteError: "Errorea rola ezabatzerakoan",
                    deleteSuccess: "Rola ezabatua",
                    permissionEditError: "Errorea baimena editatzerakoan",
                    permissionEditSuccess: "Baimena editatua",
                },
            },
            permissions: {
                "voter-information-letter": "Bozkatzailearen informazio-gutuna sortu",
                "admin-user": "Admin Erabiltzailea",
                "admin-dashboard-view": "Admin Panela Ikusi",
                "monitoring-view": "Monitorizazio-panelak ikusi",
                "monitoring-configure": "Monitorizazio-panelak konfiguratu",
                "monitoring-helpdesk-write":
                    "Laguntza-gorabeherak erregistratu eta haien egoera aldatu",
                "election-event-signatures-tab": "Hauteskunde Ekitaldiaren Sinadurak Fitxa",
                "signing-rules-read": "Sinadurak: ikusi ekintza babestuak",
                "signing-rules-write": "Sinadurak: editatu ekintza babestuak",
                "signing-certificates-read": "Sinadurak: ikusi ziurtagiriak",
                "signing-issuers-write": "Sinadurak: inportatu eta kendu jaulkitzaile fidagarriak",
                "signing-checks-write": "Sinadurak: editatu ziurtagirien egiaztapenak",
                "signing-certificates-register": "Sinadurak: erregistratu ziurtagiriak",
                "signing-certificates-revoke": "Sinadurak: baliogabetu ziurtagiriak",
                "signing-requests-read": "Sinadurak: ikusi eskaerak",
                "signing-requests-cancel": "Sinadurak: ezeztatu eskaerak",
                "signing-requests-export": "Sinadurak: esportatu eskaerak",
                "sign-initialize-voting": "Sinatu: bozketa hasieratu",
                "sign-open-voting": "Sinatu: bozketa ireki",
                "sign-close-voting": "Sinatu: bozketa itxi",
                "sign-generate-election-returns": "Sinatu: hauteskunde-aktak sortu",
                "sign-generate-reports": "Sinatu: beste hauteskunde-txosten batzuk sortu",
                "sign-generate-vvpat": "Sinatu: VVPAT sortu",
                "sign-transmit-results": "Sinatu: emaitzak transmititu",
                "sign-approve-voter": "Sinatu: inskripzio-eskaera bat onartu",
                "sign-authorize-manual-verification":
                    "Sinatu: identitatea eskuz egiaztatzea baimendu",
                "sign-approve-configuration": "Sinatu: konfigurazio-bertsio bat onartu",
                "sign-change-signing-rules": "Sinatu: ekintza babestuen ezarpenak aldatu",
                "sign-key-ceremony": "Sinatu: giltza-zati bat berretsi",
                "sign-tally-key": "Sinatu: giltza-zati bat eman",
                "application-export": "Aplikazio Esportazioa",
                "application-import": "Aplikazio Inportazioa",
                "tenant-create": "Sortu Maizterra",
                "tenant-read": "Irakurri Maizterra",
                "tenant-write": "Editatu Maizterra",
                "tenant-delete": "Ezabatu Maizterra",
                "tenant-reset":
                    "Berrezarri maizterra bere lehen konfigurazio-paketearen aurreko egoerara",
                "election-event-create": "Sortu Hauteskunde Gertaera",
                "election-event-read": "Irakurri Hauteskunde Gertaera",
                "election-event-write": "Editatu Hauteskunde Gertaera",
                "keycloak-realm-attributes-read": "Irakurri Keycloak-en realm atributuak",
                "keycloak-realm-attributes-write": "Editatu Keycloak-en realm atributuak",
                "election-event-delete": "Ezabatu Hauteskunde Gertaera",
                "voter-create": "Sortu Bozkatzailea",
                "voter-read": "Irakurri Bozkatzailea",
                "voter-write": "Editatu Bozkatzailea",
                "voter-secret-attribute-read": "Erakutsi Bozkatzailearen Eremu Sekretuak",
                "voter-secret-attribute-write": "Editatu Bozkatzailearen Eremu Sekretuak",
                "integration-secret-read": "Esportatu Integrazio Sekretuak",
                "user-create": "Sortu Erabiltzailea",
                "user-read": "Irakurri Erabiltzailea",
                "user-write": "Editatu Erabiltzailea",
                "user-permission-create": "Sortu Erabiltzaile Baimena",
                "user-permission-read": "Irakurri Erabiltzaile Baimena",
                "user-permission-write": "Editatu Erabiltzaile Baimena",
                "role-create": "Sortu Rola",
                "role-read": "Irakurri Rola",
                "role-write": "Editatu Rola",
                "role-assign": "Esleitu Rola",
                "communication-template-create": "Sortu Komunikazio Txantiloia",
                "communication-template-read": "Irakurri Komunikazio Txantiloia",
                "communication-template-write": "Editatu Komunikazio Txantiloia",
                "notification-read": "Irakurri Jakinarazpena",
                "notification-write": "Editatu Jakinarazpena",
                "notification-send": "Bidali Jakinarazpena",
                "area-read": "Irakurri Eremua",
                "area-write": "Editatu Eremua",
                "election-state-write": "Editatu Hauteskunde Egoera",
                "election-type-create": "Sortu Hauteskunde Mota",
                "election-type-read": "Irakurri Hauteskunde Mota",
                "election-type-write": "Editatu Hauteskunde Mota",
                "voting-channel-read": "Irakurri Bozketa Kanala",
                "voting-channel-write": "Editatu Bozketa Kanala",
                "trustee-create": "Sortu Fideikomisarioa",
                "trustee-read": "Irakurri Fideikomisarioa",
                "trustee-write": "Editatu Fideikomisarioa",
                "tally-read": "Irakurri Zenbaketa",
                "tally-start": "Hasi Zenbaketa",
                "tally-write": "Editatu Zenbaketa",
                "tally-results-read": "Irakurri Zenbaketa Emaitzak",
                "publish-read": "Irakurri Argitalpena",
                "publish-write": "Editatu Argitalpena",
                "publish-election-write": "Hauteskunde bat Argitaratu",
                "publish-results-read": "Irakurri Emaitzen Argitalpena",
                "publish-results-write": "Editatu Emaitzen Argitalpena",
                "logs-read": "Irakurri Egunkariak",
                "electoral-log-audit": "Hauteskunde Erregistroa Ikuskatu",
                "electoral-log-console-read": "Hauteskunde Erregistroa Arakatu",
                "electoral-log-console-query": "Hauteskunde Erregistroa Kontsultatu",
                "electoral-log-personal-data-read":
                    "Hauteskunde Erregistroko Datu Pertsonalak Irakurri",
                "task-queues-read": "Ataza-ilarak Irakurri",
                "task-queues-write": "Ataza-ilarak Kudeatu",
                "task-queues-query": "Ataza-ilarak Kontsultatu",
                "tasks-read": "Irakurri Ataza Exekuzioa",
                "keys-read": "Irakurri Giltzak",
                "document-upload": "Igo Dokumentuak",
                "document-download": "Deskargatu Dokumentuak",
                "document-password-read": "Irakurri dokumentuen pasahitzak",
                "tally-sheet-create": "Sortu Zenbaketa Orria",
                "tally-sheet-import-create": "Sortu zenbaketa orrien inportazioa",
                "tally-sheet-import-review": "Berrikusi zenbaketa orrien inportazioa",
                "tally-sheet-import-view": "Ikusi zenbaketa orrien inportazioa",
                "tally-recount-execute": "Exekutatu emaitzen birzenbaketa",
                "trustee-ceremony": "Fideikomisario Zeremonia",
                "tally-sheet-review": "Zenbaketa-orria berrikusi",
                "tally-sheet-view": "Ikusi Zenbaketa Orria",
                "admin-ceremony": "Admin Zeremonia",
                "tally-sheet-delete": "Ezabatu Zenbaketa Orria",
                "document-read": "Irakurri Dokumentuak",
                "document-write": "Editatu Dokumentuak",
                "support-material-read": "Irakurri Laguntza Materialak",
                "support-material-write": "Editatu Laguntza Materialak",
                "miru-create": "Miru Sortu",
                "miru-download": "Miru Deskargatu",
                "miru-send": "Miru Bidali",
                "miru-sign": "Miru Sinatu",
                "contest-write": "Editatu Galdera",
                "contest-read": "Irakurri Galdera",
                "candidate-write": "Editatu Hautagaia",
                "candidate-read": "Irakurri Hautagaia",
                "permission-label-write": "Editatu Baimen Etiketa",
                "scheduled-event-write": "Editatu Programatutako Gertaerak",
                "contest-create": "Sortu Galdera",
                "contest-delete": "Ezabatu Galdera",
                "candidate-create": "Sortu Hautagaia",
                "candidate-delete": "Ezabatu Hautagaia",
                "election-create": "Sortu Hauteskundea",
                "election-read": "Irakurri Hauteskundea",
                "election-write": "Editatu Hauteskundea",
                "election-delete": "Ezabatu Hauteskundea",
                "election-event-archive": "Artxibatu Hauteskunde Gertaera",
                "election-data-tab": "Ikusi Hauteskunde Datuak",
                "election-event-areas-tab": "Ikusi Hauteskunde Gertaera Eremuak",
                "election-event-data-tab": "Ikusi Hauteskunde Gertaera Datuak",
                "election-event-keys-tab": "Ikusi Hauteskunde Gertaera Giltzak",
                "election-event-logs-tab": "Ikusi Hauteskunde Gertaera Egunkariak",
                "election-event-publish-tab": "Ikusi Hauteskunde Gertaera Argitalpena",
                "election-event-reports-tab": "Ikusi Hauteskunde Gertaera Txostenak",
                "election-event-scheduled-tab": "Ikusi Hauteskunde Gertaera Programatua",
                "election-event-tally-tab": "Ikusi Hauteskunde Gertaera Zenbaketa",
                "election-event-tasks-tab": "Ikusi Hauteskunde Gertaera Atazak",
                "election-event-voters-tab": "Ikusi Hauteskunde Gertaera Bozkatzaileak",
                "election-publish-tab": "Ikusi Hauteskunde Argitalpena",
                "election-voters-tab": "Ikusi Hauteskunde Bozkatzaileak",
                "report-write": "Editatu Txostenak",
                "report-read": "Irakurri Txostenak",
                "users-menu": "Ikusi erabiltzaileak eta rolak",
                "settings-menu": "Ikusi ezarpenak",
                "templates-menu": "Ikusi txantiloiak",
                "settings-election-types-tab": "Ikusi hauteskunde moten ezarpenak",
                "settings-voting-channels-tab": "Ikusi bozketa kanalen ezarpenak",
                "settings-templates-tab": "Ikusi txantiloien ezarpenak",
                "settings-languages-tab": "Ikusi hizkuntzen ezarpenak",
                "settings-localization-tab": "Ikusi lokalizazio ezarpenak",
                "settings-look-feel-tab": "Ikusi itxura eta sentimendu ezarpenak",
                "settings-trustees-tab": "Ikusi fideikomisarioen ezarpenak",
                "settings-countries-tab": "Ikusi herrialdeen ezarpenak",
                "voter-import": "Inportatu Bozkatzailea",
                "ee-voters-columns": "Ikusi Hauteskunde Gertaera Bozkatzaileen Zutabeak",
                "voter-manually-verify": "Eskuz Egiaztatu Bozkatzailea",
                "ee-voters-logs": "Ikusi Hauteskunde Gertaera Bozkatzaileen Egunkariak",
                "voter-export": "Esportatu Bozkatzailea",
                "ee-voters-filters": "Ikusi Hauteskunde Gertaera Bozkatzaileen Iragazkiak",
                "voter-delete": "Ezabatu Bozkatzailea",
                "voter-change-password": "Aldatu Bozkatzaile Pasahitza",
                "election-event-localization-selector":
                    "Hauteskunde Gertaera Lokalizazio Hautatzailea",
                "localization-create": "Sortu Lokalizazioa",
                "localization-read": "Irakurri Lokalizazioa",
                "localization-write": "Editatu Lokalizazioa",
                "localization-delete": "Ezabatu Lokalizazioa",
                "area-create": "Sortu Eremua",
                "area-delete": "Ezabatu Eremua",
                "area-export": "Esportatu Eremua",
                "area-import": "Inportatu Eremua",
                "area-upsert": "Eguneratu Eremua",
                "election-event-areas-columns": "Hauteskunde Gertaera Eremuen Zutabeak",
                "election-event-areas-filters": "Hauteskunde Gertaera Eremuen Iragazkiak",
                "election-event-tasks-back-button": "Itzuli Hauteskunde Gertaera Atazetara",
                "election-event-tasks-columns": "Hauteskunde Gertaera Atazen Zutabeak",
                "election-event-tasks-filters": "Hauteskunde Gertaera Atazen Iragazkiak",
                "task-export": "Esportatu Atazak",
                "application-read": "Irakurri Aplikazioa",
                "application-write": "Editatu Aplikazioa",
                "approval-matrix-write": "Editatu Onarpen Matrizea",
                "readiness-check": "Egiaztatu hauteskundeen prestasuna",
                "forensic-read": "Sareko datu forentse isolatuak irakurri",
                "voter-pseudonym-resolve": "Hautesle baten ezizena argitu arrazoi ikuskatu batekin",
                "logs-export": "Esportatu Egunkariak",
                "tenant-logs-read": "Irakurri Maizterraren Egunkaria",
                "tenant-logs-export": "Esportatu Maizterraren Egunkaria",
                "election-event-logs-columns": "Hauteskunde Gertaera Egunkarien Zutabeak",
                "election-events-logs-filters": "Hauteskunde Gertaera Egunkarien Iragazkiak",
                "election-event-scheduled-event-columns":
                    "Hauteskunde Gertaera Programatutako Gertaeren Zutabeak",
                "scheduled-event-create": "Sortu Programatutako Gertaera",
                "scheduled-event-delete": "Ezabatu Programatutako Gertaera",
                "election-event-reports-columns": "Hauteskunde Gertaera Txostenen Zutabeak",
                "report-create": "Sortu Txostena",
                "report-delete": "Ezabatu Txostena",
                "report-generate": "Sortu Txostena",
                "report-preview": "Aurreikusi Txostena",
                "monitor-authenticated-voters": "Monitorizatu Autentifikatutako Bozkatzaileak",
                "monitor-all-approve-disapprove-voters":
                    "Irakurri Monitorizazio Onartu Ezarri Bozkatzaileak",
                "monitor-automatic-approve-disapprove-voters":
                    "Irakurri Monitorizazio Automatiko Onartu Ezarri Bozkatzaileak",
                "monitor-manually-approve-disapprove-voters":
                    "Irakurri Monitorizazio Eskuz Onartu Ezarri Bozkatzaileak",
                "monitor-enrolled-overseas-voters":
                    "Irakurri Monitorizazio Matrikulatutako Atzerriko Bozkatzaileak",
                "monitor-posts-already-closed-voting":
                    "Irakurri Monitorizazio Bozketa Itxi duten Postuak",
                "monitor-posts-already-generated-election-results":
                    "Irakurri Monitorizazio Hauteskunde Emaitzak Sortu dituzten Postuak",
                "monitor-posts-already-opened-voting":
                    "Irakurri Monitorizazio Bozketa Ireki duten Postuak",
                "monitor-posts-already-started-counting-votes":
                    "Irakurri Monitorizazio Botoak Zenbatzen Hasi diren Postuak",
                "monitor-posts-initialized-the-system":
                    "Irakurri Monitorizazio Sistema Hasieratu duten Postuak",
                "monitor-posts-started-voting": "Irakurri Monitorizazio Bozketa Hasi duten Postuak",
                "monitor-posts-transmitted-results":
                    "Irakurri Monitorizazio Emaitzak Transmititu dituzten Postuak",
                "monitor-voters-voted-test-election":
                    "Irakurri Monitorizazio Proba Hauteskunden Bozkatu duten Bozkatzaileak",
                "monitor-voters-who-voted": "Irakurri Monitorizazio Bozkatu duten Bozkatzaileak",
                "election-event-publish-preview": "Aurreikusi Hauteskunde Gertaera Argitalpena",
                "election-event-publish-back-button": "Itzuli Hauteskunde Gertaera Argitalpenara",
                "election-event-publish-columns": "Hauteskunde Gertaera Argitalpenaren Zutabeak",
                "election-event-publish-filters": "Hauteskunde Gertaera Argitalpenaren Iragazkiak",
                "publish-create": "Sortu Argitalpena",
                "publish-regenerate": "Bersortu Argitalpena",
                "publish-export": "Esportatu Argitalpena",
                "publish-start-voting": "Hasi Bozketa",
                "publish-pause-voting": "Gelditu Bozketa",
                "publish-stop-voting": "Gelditu Bozketa",
                "publish-changes": "Argitaratu Aldaketak",
                "election-event-publish-view": "Hauteskunde Gertaera Argitalpen Ikusi",
                "election-event-keys-columns": "Hauteskunde Gertaera Giltzen Zutabeak",
                "create-ceremony": "Sortu Zeremonia",
                "export-ceremony": "Esportatu Zeremonia",
                "election-event-tally-columns": "Hauteskunde Gertaera Zenbaketa Zutabeak",
                "election-event-tally-back-button": "Itzuli Hauteskunde Gertaera Zenbaketara",
                "transmition-ceremony": "Transmisio Zeremonia",
                "admin-ip-address-view": "Ikusi IP Helbidea",
                "election-approvals-tab": "Ikusi Hauteskunde Onespenak",
                "election-event-approvals-tab": "Ikusi Hauteskunde Gertaera Onespenak",
                "election-ip-address-view": "Ikusi Hauteskunde IP Helbidea",
                "election-dashboard-tab": "Ikusi Hauteskunde Panela",
                "trustees-export": "Esportatu Fideikomisarioak",
                "user-import": "Inportatu Erabiltzaileak",
                "voter-voted-edit": "Editatu bozkatu duten bozkatzaileak",
                "voter-email-tlf-edit": "Editatu bozkatzaileen email/telefono eremuak",
                "cloudflare-write": "Editatu Herrialde Blokeo Arauak Cloudflare-n",
                "transmission-report-generate": "Sortu Transmisio Txostena",
                "google-meet-link": "Google Meet Esteka Sortu",
                "service-account": "Zerbitzu-kontua",
                "datafix-account": "Datuak zuzentzeko kontua",
                "gold": "Urrea",
                "silver": "Zilarra",
                "election-event-ivr-tab": "Ikusi hauteskunde-gertaeraren IVRa",
                "election-event-cas-tab": "Ikusi hauteskunde-gertaeraren CASa",
                "ca-read": "Irakurri ziurtagiri-agintaritzak",
                "ca-write": "Editatu ziurtagiri-agintaritzak",
                "generate-preview": "Sortu aurrebista",
                "preview-read": "Irakurri aurrebista",
                "tally-resolution-submit": "Bidali zenbaketa-ebazpena",
                "phone-blacklist-read": "Irakurri telefonoen zerrenda beltza",
                "phone-blacklist-create": "Sortu telefonoen zerrenda beltzeko sarrerak",
                "phone-blacklist-update": "Editatu telefonoen zerrenda beltzeko sarrerak",
                "phone-blacklist-delete": "Ezabatu telefonoen zerrenda beltzeko sarrerak",
                "election-event-voter-list-reconciliation":
                    "Berradiskidetu hauteskunde-gertaeraren bozkatzaile-zerrenda",
                "messaging-account-read": "Mezularitza-kontuak ikusi",
                "messaging-account-write": "Mezularitza-kontuak kudeatu",
                "messaging-config-write": "Hauteskunde-gertaeraren mezularitza konfiguratu",
                "messaging-config-read": "Hauteskunde-gertaeraren mezularitza irakurri",
            },
        },
        generalSettingsScreen: {
            body: "Gaitu hizkuntzak sisteman. Hemen gaitutako hizkuntzak soilik egongo dira eskuragarri hauteskunde gertaeretan.",
        },
        eventsScreen: {
            title: "Programatutako Gertaerak",
            subtitle:
                "Bozketa aldiaren hasiera edo amaiera bezalako gertaeren exekuzio automatikoaren konfigurazioa kudeatzen du.",
            messages: {
                createSuccess: "Programatutako Gertaera arrakastaz sortua",
                createError: "Errorea Programatutako Gertaera sortzerakoan",
                editSuccess: "Programatutako Gertaera arrakastaz editatua",
                editError: "Errorea Programatutako Gertaera editatzerakoan",
                onlineWithEarlyVoting:
                    "Hasierako programazio batek ezin ditu aldi berean lineako botoa eta aurretiazko botoa ireki: aurretiazko botoak lineako botoa baino lehen hasi behar du.",
            },
            eventType: {
                label: "Mota",
                ALLOW_INIT_REPORT: "Baimendu Hasierako Txostena",
                START_VOTING_PERIOD: "Hasi Bozketa Aldia",
                END_VOTING_PERIOD: "Amaitu Bozketa Aldia",
                ALLOW_VOTING_PERIOD_END: "Baimendu Bozketa Aldi Amaiera",
                START_ENROLLMENT_PERIOD: "Hasi Matrikula Aldia",
                END_ENROLLMENT_PERIOD: "Amaitu Matrikula Aldia",
                START_LOCKDOWN_PERIOD: "Hasi Blokeo Aldia",
                END_LOCKDOWN_PERIOD: "Amaitu Blokeo Aldia",
                ALLOW_TALLY: "Baimendu Zenbaketa",
                START_READINESS_TEST: "Hasi hauteskundeetarako prestutasun-proba",
                END_READINESS_TEST: "Amaitu hauteskundeetarako prestutasun-proba",
                START_FINAL_TESTING: "Hasi azken probak eta blokeoa",
                END_FINAL_TESTING: "Amaitu azken probak eta blokeoa",
                START_TEST_VOTING: "Hasi proba-bozketa",
                END_TEST_VOTING: "Amaitu proba-bozketa",
            },
            warning: {
                votingWindowDays:
                    "{{election}} hauteskundearen bozketa-aldiak {{days}} egun lokal hartzen ditu ({{start_local}} - {{end_local}}, {{time_zone}}); arauak {{expected}} eskatzen ditu.",
                finalTestingLeadTime:
                    "{{election}} hauteskundearen azken probak {{final_testing_local}}(e)an hasten dira, bozketa {{voting_start_local}}(e)an ireki baino {{minimum_days}} egun baino gutxiago lehenago ({{time_zone}}).",
                closeBeforeOpen:
                    "{{election}} hauteskundearen bozketa ireki aurretik edo irekitzean bertan ixten da ({{start_local}} - {{end_local}}, {{time_zone}}).",
                shortLastDay:
                    "{{election}} hauteskundearen azken bozketa-egunak {{hours}} ordu ditu, {{minimum_hours}} baino gutxiago: bozketa {{end_local}}(e)an ixten da ({{time_zone}}).",
            },
            election: {
                label: "Hauteskundea",
            },
            empty: {
                header: "Ez dago Programatutako Gertaerarik oraindik.",
                body: "Bat sortu nahi duzu?",
                button: "Sortu Programatutako Gertaera",
            },
            create: {
                title: "Sortu Programatutako Gertaera",
                subtitle: "Sortu Programatutako Gertaera konfigurazio berri bat.",
            },
            edit: {
                title: "Editatu Programatutako Gertaera",
                subtitle: "Editatu Programatutako Gertaera konfigurazioa.",
                delete: "Ziur zaude Programatutako Gertaera hau ezabatu nahi duzula?",
            },
            lockedNote: "Locked: only voting rows can be changed.",
            fields: {
                electionId: "Hauteskundea",
                eventProcessor: "Mota",
                stoppedAt: "Gelditua:",
                status: "Status",
                statusKind: {
                    pending: "Pending",
                    ran: "Ran",
                    refused: "Baztertuta",
                    skipped: "Aldaketarik ez",
                    mixed: "Emaitza mistoak",
                    unknownOutcome: "Saiakera eginda (emaitza ezezaguna)",
                    cancelled: "Cancelled",
                    overdue: "Overdue",
                },
                predictedOutcome: "Predicted outcome",
                scheduledDate: "Programatua:",
            },
        },
        reportsScreen: {
            title: "Txostenak",
            subtitle: "Sortu txostenak hauteskunde gertaeretarako",
            messages: {
                createSuccess: "Txostena arrakastaz sortua",
                createError: "Errorea Txostena sortzerakoan",
                submitError: "Errorea Txostena bidaltzerakoan",
                updateSuccess: "Txostena arrakastaz eguneratua",
                passwordMismatch:
                    "Pasahitza eta pasahitza berretsi ez datoz bat. Mesedez, ziurtatu eremu biek pasahitz bera dutela.",
                incorectPassword: "Pasahitz okerra",
                decryptFileTitle: "Nola deszifratzen den fitxategia",
                decryptInstructions: `1. '-in' :Zifratutako fitxategiaren bidea. \n2. '-out' :Deszifratutako fitxategia gordeko den bidea. \n3. '-pass' :Fitxategia zifratzeko erabilitako pasahitza. \n`,
                encryptSuccess: "Txostenaren enkriptatzea behar bezala konfiguratu da",
                encryptError: "Errorea txostenaren enkriptatzea konfiguratzean",
            },
            reportType: {
                BALLOT_RECEIPT: "Bozketa Jasoagiria",
                ELECTORAL_RESULTS: "Hauteskunde Emaitzak",
                MANUAL_VERIFICATION: "Eskuzko Egiaztapena",
                PARTICIPATION_REPORT: "Parte-hartze Txostena",
                OV_WHO_VOTED: "Bozkatu duten hautesleen zerrenda",
                ENROLLMENT_STATUS: "Izen-ematearen egoeraren zerrenda",
                CONFIGURATION_REPORT: "EMS-OV konfigurazio-txostena",
                TRANSMISSION_REPORT: "Transmisio-txostena",
                STATISTICAL_REPORT: "Txosten Estatistikoa",
                OVCS_EVENTS: "Atzerriko Bozketa Monitorizazioa - OVCS Gertaerak",
                AUDIT_LOGS: "Auditoria Egunkariak",
                ACTIVITY_LOG: "Jarduera Egunkaria",
                STATUS: "Egoera",
                OVCS_INFORMATION: "OVCS Informazioa",
                OVERSEAS_VOTERS: "Atzerriko bozkatzaileen zerrenda",
                OV_USERS_WHO_VOTED: "Bozkatu duten Atzerriko Bozkatzaileen zerrenda",
                OV_WITH_VOTING_STATUS: "Bozketa Egoerarekin Atzerriko Bozkatzaileen zerrenda",
                OVCS_STATISTICS: "Atzerriko Bozketa Monitorizazioa - OVCS Estatistikak",
                PRE_ENROLLED_OV_BUT_DISAPPROVED:
                    "Aurre-matrikulatu baina Ezarri diren ABen zerrenda",
                PRE_ENROLLED_OV_SUBJECT_TO_MANUAL_VALIDATION:
                    "Aurre-matrikulatu baina Eskuzko Baliozkotzearen menpean dauden ABen zerrenda",
            },
            reportEncryptionPolicy: {
                title: "Zifratze Politika",
                UNENCRYPTED: "Zifratu gabe",
                CONFIGURED_PASSWORD: "Konfiguratutako Pasahitza",
            },
            empty: {
                header: "Ez dago Txostenik oraindik.",
                body: "Bat sortu nahi duzu?",
                button: "Sortu Txostena",
            },
            create: {
                title: "Sortu Txostena",
                subtitle: "Sortu Txosten konfigurazio berri bat.",
            },
            edit: {
                title: "Editatu Txostena",
                subtitle: "Editatu Txosten konfigurazioa.",
                delete: "Ziur zaude Txosten hau ezabatu nahi duzula?",
            },
            fields: {
                electionId: "Hauteskundea",
                template: "Txantiloia",
                reportType: "Txosten Mota",
                repeatable: "Errepika daiteke",
                cronExpression: "Cron Adierazpena",
                emailRecipients: "Email Hartzaileak",
                emailRecipientsPlaceholder: "Idatzi emaila eta sakatu Enter",
            },

            delete: {
                body: "Ziur zaude Txosten hau ezabatu nahi duzula?",
            },
            actions: {
                generate: "Sortu",
                delete: "Ezabatu",
                edit: "Editatu",
                preview: "Aurreikusi",
            },
        },
        googleMeet: {
            title: "Google Meet Esteka Sortu",
            generateButton: "Google Meet",
            meetingTitle: "Bileraren Izenburua",
            description: "Deskribapena (Aukerakoa)",
            startDate: "Hasiera Data",
            startTime: "Hasiera Ordua",
            duration: "Iraupena (minutuak)",
            attendeeEmails: "Partaideen Emailak",
            attendeeEmailHelp: "Komaz banandutako emailak bilerako partaideentzat",
            note: "Oharra: Honek zure Google Calendar-en gertaera bat sortuko du Google Meet esteka batekin. Zure Google kontuan saioa hasi beharko duzu.",
            success: "Google Meet Esteka Arrakastaz Sortua!",
            copy: "Arbelera kopiatu",
            copied: "Esteka arbelera kopiatua!",
            instructions:
                "Partekatu esteka hau partaideekin bileran parte hartzeko. Egutegi gertaera zure Google Calendar-era gehitu da.",
            generating: "Sortzen...",
            generate: "Meet Esteka Sortu",
        },
        common: {
            export: "Esportazioa eragiketa luzea izan daiteke. Ziur zaude erregistroak esportatu nahi dituzula?",
            resources: {
                electionEvent: "Hauteskunde Gertaera",
                election: "Hauteskundea",
                contest: "Galdera",
                candidate: "Hautagaia",
                noResult: {
                    askCreate: "Bat sortu nahi duzu?",
                },
            },
            label: {
                add: "Gehitu",
                actions: "Ekintzak",
                create: "Sortu",
                delete: "Ezabatu",
                archive: "Artxibatu",
                unarchive: "Desartxibatu",
                cancel: "Ezeztatu",
                edit: "Editatu",
                yes: "Bai",
                no: "Ez",
                save: "Gorde",
                close: "Itxi",
                back: "Atzera",
                next: "Hurrengoa",
                warning: "Abisua",
                json: "Aurreikusi",
                noResult: "Ez dago emaitzarik",
                import: "Inportatu",
                export: "Esportatu",
                loadingData: "Datuak kargatzen ...",
                exportFormat: "{{format}} formatuan esportatu - '{{item}}' emaitzak",
                allResults: "hauteskunde gertaera",
                globalAreaResults: "eremu guztiak",
                title: "Izenburua",
                subtitle: "Azpititulua",
                kind: "Fitxategi mota",
                filter: "Iragazki Pertsonalizatuak",
                approve: "Onartu",
                continue: "Jarraitu",
                logout: "Saioa Itxi",
                selectTenant: "Hautatu Maizterra",
                processing: "Prozesatzen...",
                tenantName: "Maizter Izena",
            },
            language: {
                es: "Gaztelania",
                en: "Ingelesa",
                fr: "Frantsesa",
                cat: "Valentziera",
                tl: "Tagaloa",
                gl: "Galiziera",
                nl: "Nederlandera",
                eu: "Euskera",
            },
            channel: {
                online: "Linea",
                kiosk: "Kiosko",
                early_voting: "Aurre-botoa",
                telephone: "Telefono bozketa",
                other: "Beste batzuk",
            },
            message: {
                delete: "Ziur zaude elementu hau ezabatu nahi duzula?",
                continueOrLogout: "Maizter honetara konektatuta egon nahi duzu ala saioa itxi?",
            },
        },
        createResource: {
            electionEvent: "Sortu Hauteskunde Gertaera",
            election: "Sortu Hauteskundea",
            contest: "Sortu Galdera",
            candidate: "Sortu Hautagaia",
        },
        importResource: {
            electionEvent: "Inportatu Hauteskunde Gertaera",
            election: "Inportatu Hauteskundea",
            contest: "Inportatu Galdera",
            candidate: "Inportatu Hautagaia",
            ImportHashMismatch: "Hash-ak ez datoz bat. Osotasun egiaztapen hutsegitea.",
        },
        sideMenu: {
            electionEvents: "Hauteskunde Gertaerak",
            search: "Bilatu",
            usersAndRoles: "Erabiltzaileak eta Rolak",
            electoralLogConsole: "Hauteskunde Erregistroa",
            taskQueues: "Ataza-ilarak",
            logs: "Egunkariak",
            settings: "Ezarpenak",
            help: "Laguntza",
            templates: "Txantiloiak",
            active: "Aktiboa",
            archived: "Artxibatua",
            addResource: {
                electionEvent: "Sortu Hauteskunde Gertaera",
                election: "Sortu Hauteskundea",
                contest: "Sortu Galdera",
                candidate: "Sortu Hautagaia",
            },
            menuActions: {
                archive: {
                    electionEvent: "Artxibatu Hauteskunde Gertaera hau",
                },
                unarchive: {
                    electionEvent: "Desartxibatu Hauteskunde Gertaera hau",
                    election: "Desartxibatu hauteskunde hau",
                    contest: "Desartxibatu Galdera hau",
                    candidate: "Desartxibatu Hautagaia hau",
                },
                remove: {
                    electionEvent: "Kendu Hauteskunde Gertaera hau",
                    election: "Kendu Hauteskunde hau",
                    contest: "Kendu Galdera hau",
                    candidate: "Kendu Hautagaia hau",
                },
                messages: {
                    confirm: {
                        archive: "Ziur zaude elementu hau artxibatu nahi duzula?",
                        unarchive: "Ziur zaude elementu hau desartxibatu nahi duzula?",
                        delete: "Ziur zaude elementu hau ezabatu nahi duzula?",
                        sealsUnknown:
                            "Ezin izan dira hautestontzien zigiluak egiaztatu: hautestontzi zigilaturik badu, ezabaketa baztertu egingo da.",
                        archiveNamed: 'Ziur zaude "{{name}}" artxibatu nahi duzula?',
                        unarchiveNamed: 'Ziur zaude "{{name}}" desartxibatu nahi duzula?',
                        deleteNamed: 'Ziur zaude "{{name}}" ezabatu nahi duzula?',
                    },
                    notification: {
                        success: {
                            archive: "Elementua artxibatu da",
                            unarchive: "Elementua desartxibatu da",
                            delete: "Elementua ezabatu da",
                            reloading: "Itxaron. Orria une batez berriro kargatuko da.",
                        },
                        error: {
                            archive: "Errorea elementu hau artxibatzen saiatzean",
                            unarchive: "Errorea elementu hau desartxibatzen saiatzean",
                            delete: "Errorea elementu hau ezabatzen saiatzean",
                            deleteSealedElection:
                                "Hauteskunde honek hautestontzi zigilatuak ditu eta ezin da ezabatu. Artxibatu bere hauteskunde-gertaera horren ordez.",
                            deleteSealedEvent:
                                "Hauteskunde-gertaera honek hautestontzi zigilatuak ditu eta ezin da ezabatu. Artxibatu ezazu horren ordez.",
                            deleteMaybeSealed:
                                "Errorea elementu hau ezabatzen saiatzean. Hautestontzi zigilaturik badu, ezin da ezabatu.",
                        },
                    },
                },
            },
        },
        candidateScreen: {
            common: {
                subtitle: "Hautagaia konfigurazioa.",
            },
            edit: {
                externalId: "Kanpoko IDa",
                general: "Orokorra",
                type: "Mota",
                image: "Irudia",
                isDisabled: "Desgaituta",
                isExplicitInvalid: "Baliogabeko Botoa",
                isExplicitBlank: "Boto Zuria",
                isCategoryList: "Kategoria Zerrenda",
                isWriteIn: "Idatzi",
            },
            field: {
                name: "Izena",
                alias: "Ezizena",
                description: "Deskribapena",
            },
            options: {
                "candidate": "Hautagaia",
                "option": "Aukera",
                "write-in": "Idatzi",
                "open-list": "Zerrenda Irekia",
                "closed-list": "Zerrenda Itxia",
                "semi-open-list": "Zerrenda Erdi Irekia",
                "invalid-vote": "Baliogabeko Botoa",
                "blank-vote": "Boto Zuria",
            },
            invalidVotePosition: {
                label: "Baliogabeko Botoaren Posizioa",
                null: "Ezer ez (Lehenetsia)",
                top: "Goian",
                bottom: "Behean",
            },
            error: {},
            createCandidateSuccess: "Hautagaia sortua",
            createCandidateError: "Errorea hautagaia sortzerakoan",
        },
        contestScreen: {
            common: {
                subtitle: "Galdera konfigurazioa.",
            },
            edit: {
                externalId: "Kanpoko IDa",
                general: "Orokorra",
                type: "Mota",
                image: "Irudia",
                system: "Bozketa Sistema",
                design: "Bozketa Diseinua",
                reorder: "Berrantolatu hautagaiak",
                policies: "Politikak",
            },
            field: {
                name: "Izena",
                alias: "Ezizena",
                description: "Deskribapena",
            },
            options: {
                "non-preferential": "Ez Lehentasuna",
                "plurality-at-large": "Pluralitatea Orokorrean",
                "instant-runoff": "Berehalako Bigarren Itzulia",
                "random": "Ausazkoa",
                "external-procedure": "Kanpoko prozedura",
                "custom": "Pertsonalizatua",
                "alphabetical": "Alfabetikoa",
            },
            tieBreakingPolicy: {
                label: "Berdinketa hausteko politika",
            },
            auditButtonConfig: {
                "label": "Auditoria Botoi Erakutsi Aukerak",
                "show": "Erakutsi",
                "not-show": "Ez Erakutsi",
                "show-in-help": "Erakutsi Laguntza Elkarrizketa-koadroan",
            },
            underVotePolicy: {
                "label": "Azpi Boto Politika",
                "allowed": "Baimenduta",
                "warn-only-in-review": "Abisatu Berrikuspena",
                "warn": "Abisatu",
                "warn-and-alert": "Abisatu eta Alerta",
                "warn-and-confirm-in-review": "Abisatu eta Berretsi Berrikuspenean",
            },
            invalidVotePolicy: {
                "label": "Baliogabeko Boto Politika",
                "allowed": "Baimenduta",
                "warn": "Abisatu",
                "warn-invalid-implicit-and-explicit":
                    "Abisatu Baliogabeko Inplizitu eta Esplizitua",
                "not-allowed": "Ez Baimenduta",
                "allowed-with-exclusive-explicit": "Baimenduta, Esplizitua Esklusiboa",
            },
            candidatesIconCheckboxPolicy: {
                "label": "Hautagaien kontrol-laukiaren ikono forma",
                "square-checkbox": "Kontrol-lauki Karratua",
                "round-checkbox": "Kontrol-lauki Biribila",
            },
            candidatesLayout: {
                "label": "Hautagaien antolaketa",
                "helperText":
                    "Paperezko txartelaren saretak hautagaiak zenbakidun gelaxka gisa erakusten ditu, betetzeko zirkulu batekin, zutabez zutabe, Zutabeak erabiliz (4 hutsik badago). Lehentasunezko bozketek zerrenda erabiltzen dute beti.",
                "list": "Zerrenda",
                "paper-grid": "Paperezko txartelaren sareta",
            },
            checkableListPolicy: {
                "allow-selecting-candidates-and-lists": "Hautagaiak eta Zerrendak",
                "allow-selecting-candidates": "Hautagaiak Soilik",
                "allow-selecting-lists": "Zerrendak Soilik",
                "disabled": "Desgaituta",
            },
            collapsibleListsPolicy: {
                "label": "Zerrenda tolesgarriak",
                "disabled": "Desgaituta",
                "enabled-expanded": "Gaituta (zabalik hasten da)",
                "enabled-collapsed": "Gaituta (tolestuta hasten da)",
            },
            blankVotePolicy: {
                "label": "Boto Zuri Politika",
                "allowed": "Baimenduta",
                "warn-only-in-review": "Abisatu Berrikuspena",
                "warn": "Abisatu",
                "not-allowed": "Ez Baimenduta",
            },
            overVotePolicy: {
                "label": "Gain Boto Politika",
                "allowed": "Baimenduta",
                "allowed-with-msg": "Baimenduta Abisu Mezuarekin",
                "allowed-with-msg-and-alert": "Baimenduta Abisu mezu eta Alertarekin",
                "not-allowed-with-msg-and-alert": "Ez Baimenduta Abisu mezu eta Alertarekin",
                "not-allowed-with-msg-and-disable":
                    "Ez Baimenduta Abisu mezuarekin eta Gehiago hautatzea Desgaitu",
            },
            duplicatedRankPolicy: {
                "label": "Boto baliogabea - Bikoiztutako Rankaren Politika",
                "allowed-warn-and-dialog":
                    "Erakutsi ohartarazpena eta elkarrizketa-koadroa (botatzaileak aurrera egin dezake)",
                "not-allowed-warn-and-dialog":
                    "Erakutsi ohartarazpena eta elkarrizketa-koadroa (botatzaileak ezin du aurrera egin)",
            },
            preferenceGapsPolicy: {
                "label": "Boto baliogabea - Saltatutako Ranken Politika",
                "allowed-warn-and-dialog":
                    "Erakutsi ohartarazpena eta elkarrizketa-koadroa (botatzaileak aurrera egin dezake)",
                "not-allowed-warn-and-dialog":
                    "Erakutsi ohartarazpena eta elkarrizketa-koadroa (botatzaileak ezin du aurrera egin)",
            },
            paginationPolicy: {
                label: "Orri Izena",
            },
            isAcclaimed: {
                label: "Aklamazioz erabakia",
                helperText:
                    "Bozkatzaileek galdera hau ikusten dute baina ezin dute ezer hautatu, ez da ezer erregistratzen eta hautagai guztiak irabazle gisa jasotzen dira zero bozkarekin. Ezarri hau boto-txartelak argitaratu aurretik: ondoren aldatzeak dagoeneko emandako boto-txartelak baliogabetzen ditu.",
            },
            allowWriteins: {
                label: "Eskuzko hautagaitzak baimendu",
            },
            maxVotes: {
                helperText:
                    "Bozkatzaileak aukeratu ahal dituen hautagai kopuru maximoa (ez-hobesentziazko botazioa).",
                helperTextPreferential:
                    "Bozkatzaileek erabil dezaketen posizio altuena (adib. '5' 1-5 posizioak ahalbidetzen ditu). Ordenatu beharreko hautagai kopurua baino gehiago izan behar du (hobesentziazko botazioa).",
            },
            error: {},
            createContestSuccess: "Galdera sortua",
            createContestError: "Errorea galdera sortzerakoan",
        },
        keysGeneration: {
            ...englishTranslation.translations.keysGeneration,
            startStep: {
                ...englishTranslation.translations.keysGeneration.startStep,
                one: "<strong>Deskargatu</strong> zaintza-fitxategia.",
                sealedTwo:
                    "Gorde zure <strong>zaintza-fitxategiaren</strong> bi kopia leku seguru desberdinetan.",
                sealedThree:
                    "<strong>Kargatu</strong> berriro fitxategia eta hasi saioa berriz bigarren faktorearekin; zure zaindariaren zerbitzariak gakoak irekitzen ditu eta sinatutako zaintza-froga sortzen du. Egin eskatzen den onarpen-sinadura, halakorik bada.",
            },
            downloadStep: {
                ...englishTranslation.translations.keysGeneration.downloadStep,
                subtitle:
                    "Gorde zaintza-fitxategi hau zaintza berresteko eta etorkizuneko zenbaketetarako:",
                downloaded: "Zaintza-fitxategia ondo deskargatu da.",
                sealing:
                    "Zure zaintza-fitxategia prestatzen ari dira. Deskarga prest dagoenean hasiko da…",
                sealingTimeout:
                    "Zure zaintza-fitxategia ez dago prest oraindik. Saiatu berriro deskargatzen minutu batzuk barru.",
                title: "Deskargatu zaintza-fitxategia",
                downloadButton: "Deskargatu zaintza-fitxategia",
                confirmdDialog: {
                    ...englishTranslation.translations.keysGeneration.downloadStep.confirmdDialog,
                    sealedDescription:
                        "Gorde zaintza-fitxategiaren bi kopia leku seguru desberdinetan. Hura gabe, zure zaindariak ezin izango du zenbaketa batean parte hartu.",
                    title: "Gorde zaintza-fitxategia",
                },
            },
            checkStep: {
                ...englishTranslation.translations.keysGeneration.checkStep,
                subtitle: "Igo gordetako zaintza-fitxategia edo sinatutako zaintza-froga:",
                sealedSubtitle: "Igo gordetako zaintza-fitxategia:",
                required: "Zaintza berretsi behar da",
                reconfirmButton: "Zaintza berriro berretsi (aukerakoa)",
                reconfirmDescription:
                    "Zure zaintza dagoeneko berretsita dago. Berrespen gehigarri hau aukerakoa da.",
            },
            serverCustody: {
                stepUpRedirect: "Saioa berriro hastera zaramatzagu, bigarren faktorearekin…",
                stepUpRequired:
                    "Hasi saioa berriro bigarren faktorearekin, zure zaintza-fitxategia irekitzeko.",
                signInAgain:
                    "Zure saioak ez du jada zure zaintza-fitxategia irekitzen uzten. Hasi saioa berriro jarraitzeko.",
                signInAgainButton: "Hasi saioa berriro",
                fileRefused:
                    "HSMak uko egin dio fitxategi hau zuretzat irekitzeari. Egiaztatu zure zaindariaren zaintza-fitxategia dela.",
                fileDamaged:
                    "Zaintza-fitxategi hau hondatuta dago edo ez da zure zaindariaren gakoetarako sortu. Kargatu gordetako kopietako bat.",
                keysNotHeld:
                    "Zure zaindariaren zerbitzariak ez ditu urrats honek behar dituen gakoak. Eskatu operadore bati egiaztatzeko.",
                hsmUnavailable:
                    "HSMak ezin izan du orain zure zaintza-fitxategia ireki. Saiatu berriro minutu batzuk barru.",
                wrongFile:
                    "Hau ez da zure zaindariaren zaintza-fitxategia gakoen zeremonia honetarako. Igo {{filename}}.",
                custodyMismatch:
                    "Fitxategi hau ez dator bat zure zaindariak gakoak gordetzeko duen moduarekin. Kargatu gakoen zeremonian deskargatutako zaintza-fitxategia.",
                sealedKeysPending:
                    "Zure zaintza-fitxategia prestatzen ari dira oraindik. Saiatu berriro minutu bat barru.",
                sealedDownloadInstructions:
                    "Zaintza-fitxategi honek zure zaindariaren gakoak ditu, plataformaren HSMak zifratuta. Ez du balio HSM hori gabe eta bigarren faktorearekin hasitako zure saioa gabe. Gorde bi kopia leku seguru desberdinetan; hura gabe zure zaindariak ezin izango du zenbaketa batean parte hartu.",
                sealedUploadInstructions:
                    "Kargatu gordetako zaintza-fitxategia. Saioa berriro hasiko duzu bigarren faktorearekin; ondoren plataformak fitxategia irekiko du eta zure zaintza berretsiko du.",
                sealedTallyInstructions:
                    "Kargatu gakoen zeremonian gordetako zaintza-fitxategia. Saioa berriro hasiko duzu bigarren faktorearekin; ondoren plataformak fitxategia irekiko du zenbaketa honetarako.",
                recoveryInstructions:
                    "Hauteskunde-ekitaldi hau inportatu baduzu edo gordetako fitxategia galdu baduzu, deskargatu hemen egungo zaintza-fitxategia. Gorde eta gero igo behean.",
                fileFormat: "Onartutako formatua: JSON",
                waiting: "Zure zaindariaren zerbitzariak zaintza-froga sortu arte zain…",
                unavailable:
                    "Zaindariaren zerbitzariak ez du erantzun. Egiaztatu martxan dagoela eta kargatu berriro zaintza-fitxategia.",
                failed: "Zaindariaren zerbitzariak ezin izan du froga sortu: {{error}}",
                invalidReply:
                    "Zaindariaren zerbitzariak erantzun osatugabea bidali du. Saiatu berriro.",
                cancelled: "Eskaera bertan behera utzi da. Kargatu berriro fitxategia jarraitzeko.",
                downloadInstructions:
                    "Deskargatu eta gorde zaintza-fitxategi hau. Kargatu fitxategi bera hurrengo urratsean eta etorkizuneko zenbaketetan. Ez da zure gako pribatuen babeskopia.",
                uploadInstructions:
                    "Kargatu deskargatutako zaintza-fitxategia. Zure zaindariaren zerbitzariak froga sortuko du. Lineaz kanpoko edo nabigatzaileko zaindari batek sortutako froga ere karga dezakezu.",
                tallyInstructions:
                    "Kargatu gakoen zeremonian gordetako fitxategia. Zure zaindariaren zerbitzariak froga berria sortuko du zenbaketa honetarako. Lineaz kanpoko eta nabigatzaileko frogak ere onartzen dira.",
            },
            configureStep: {
                create: "Sortu Giltzen Zeremonia",
                name: "Giltzen Zeremonia Izena",
                allElections: "Hauteskunde Guztiak",
                title: "Sortu Hauteskunde Gertaera Giltzen Zeremonia",
                subtitle:
                    "Arduradun bakoitzak bere gakoak tokian sortu eta gordetzen ditu, eta zaintza berresten du. Hautatu arduradunak eta zenbaketarako beharrezko gutxieneko kopurua.",
                threshold: "Atalasea",
                trusteeList: "Fideikomisarioak",
                errorMinTrustees_one:
                    "{{selected}} fideikomisario soilik hautatu duzu, baina gutxienez {{threshold}} hautatu behar dituzu.",
                errorMinTrustees_many:
                    "{{selected}} fideikomisario soilik hautatu dituzu, baina gutxienez {{threshold}} hautatu behar dituzu.",
                errorMinTrustees_other:
                    "{{selected}} fideikomisario soilik hautatu dituzu, baina gutxienez {{threshold}} hautatu behar dituzu.",
                errorThreshold:
                    "{{selected}} atalasea hautatu duzu baina {{min}} eta {{max}} artean egon behar da.",
                errorCreatingCeremony: "Errorea Giltzen Zeremonia sortzerakoan: {{error}}",
                createCeremonySuccess: "Giltzen Zeremonia sortua",
                confirmdDialog: {
                    ok: "Bai, Sortu Giltzen Zeremonia",
                    cancel: "Ezeztatu",
                    title: "Ziur zaude Giltzen Zeremonia sortu nahi duzula?",
                    automaticCeremonyTitle:
                        "Ziur zaude giltza-ekitaldi automatiko bat sortu nahi duzula?",
                    description:
                        "Giltzen Zeremonia sortzear zaude. Ekintza honek Fideikomisarioei jakinaraziko die Hauteskunde Gertaera Giltzen sorkuntzan eta banaketan parte har dezaten.",
                    automaticCeremonyDescription:
                        "Zeremonia automatikoek eskuzko zaintza-berrespenak saltatzen dituzte. Arduradunen exekutatzaileek hauteskunde-gakoak sortu eta egiaztatu behar dituzte.",
                },
                filterTrustees: "Iragazi Fideikomisarioak",
                errorPermisionLabels:
                    "Errorea Giltzen Zeremonia sortzerakoan: Gutxienez baimen-etiketa bat falta da.",
                errorAllElectionsPermissionLabels:
                    "Aukeratu hauteskunde bat: baimen-etiketak dituzten erabiltzaileek ezin dute Giltzen Zeremonia sortu hauteskunde guztietarako.",
                errorTrusteeRunnerNotRegistered:
                    "Ez da Giltzen Zeremoniarik sortu: hautatutako zaindari baten edo gehiagoren HSM exekutatzaileak ez ditu oraindik bere uneko giltzak erregistratu (adibidez, tenant-a berrezarri ondoren). Exekutatzaileak minutu gutxitan erregistratzen dira berriro beren kabuz: itxaron eta sortu berriro Giltzen Zeremonia.",
                errorTenantResetting:
                    "Ez da Giltzen Zeremoniarik sortu: tenant hau berrezartzen ari da. Itxaron berrezarpena amaitu arte eta sortu berriro Giltzen Zeremonia.",
                automaticCeremonyToggle: "Zeremonia automatikoa",
                trusteeSelection:
                    englishTranslation.translations.keysGeneration.configureStep.trusteeSelection,
            },
            // Native custody instructions use the English fallback until translated.
            ceremonyStep: {
                ...englishTranslation.translations.keysGeneration.ceremonyStep,
                custodyConfirmed: "Zaintza berretsita",
                custodyComplete: "Zure zatia amaitu da. Ez duzu beste ekintzarik egin behar.",
                waitingForTrustees:
                    "Gainerako arduradunek zaintzaren berrespena eta beharrezko onarpenak amaitu zain.",
                moreActions: "Ekintza gehiago",
                cancel: "Ezeztatu Giltzen Zeremonia",
                progressHeader: "Giltzen Zeremonia Aurrerapena",
                executionStatus: "Egoera: {{status}}",
                confirmdDialog: {
                    ok: "Bai, Ezeztatu Giltzen Zeremonia Sortu",
                    cancel: "Itzuli Giltzen Zeremoniara",
                    title: "Ziur zaude Giltzen Zeremonia ezeztatu nahi duzula?",
                    description:
                        "Giltzen Zeremonia ezeztatuera zaude. Ekintza hau egin ondoren, Giltzen Zeremonia arrakastatsua izan dadin berri bat sortu beharko duzu.",
                },
                header: {
                    ...englishTranslation.translations.keysGeneration.ceremonyStep.header,
                    trusteeName: "Fideikomisario Izena",
                    fragment: "Giltza Zatia Sortua",
                },
                logsHeader: {
                    title: "Egunkariak",
                    date: "Data",
                    entry: "Sarrera",
                },
                emptyLogs: "Ez dago egunkaririk oraindik.",
            },
        },
        miruExport: {
            create: {
                success: "Transmisio Paketea sortzen...",
                error: "Errorea Transmisio Paketea sortzerakoan ",
            },
            send: {
                success: "Transmisio Paketea bidaltzen...",
                error: "Errorea Transmisio Paketea bidaltzerakoan ",
            },
        },
        tally: {
            errorUploadingSignature: "Errorea izan da sinadura igotzean",
            downloadTransmissionPackage: "Deskargatu Transmisio Paketea",
            publicVerification: {
                sectionTitle: "Egiaztapen kriptografikoa",
                description:
                    "Egiaztatu zure nabigatzailean zenbaketa honen iragarki-taula: zifratutako boto bakoitzaren ezagutza zeroko froga, nahasketa bakoitzaren nahasketa-froga eta fideikomisario bakoitzaren deszifratze-froga. Egiaztapenak plataforma honek tauletaz dituen erregistroetan oinarritzen dira. Ikuskaritza independente baterako, exekutatu trustee verify agindua sinatutako konfigurazio-paketetik hartutako aingurekin.",
                verify: "Egiaztatu iragarki-taula",
                verifyAgain: "Egiaztatu berriro",
                unavailable: "Zenbaketa amaitzean erabilgarri.",
                loading: "Zenbaketaren taulak irakurtzen…",
                progress: "{{total}} sortetatik {{current}}. egiaztatzen…",
                empty: "Zenbaketa honek ez du egiaztatzeko sortarik iragarki-taulan.",
                failed: "Ezin izan da egiaztapena egin: {{message}}",
                verifierUnavailable:
                    "Nabigatzaile honek ezin izan du egiaztatzailea abiarazi: {{message}}",
                summary: {
                    verified: "Sorta guztiak egiaztatuta: {{count}} / {{total}}.",
                    invalid: "Egiaztapena gainditu ez duten sortak: {{count}} / {{total}}.",
                    error: "Egiaztatu ezin izan diren sortak: {{count}} / {{total}}. Errenkada bakoitzak arrazoia ematen du.",
                    incomplete:
                        "Sorta osatugabeak: {{count}} / {{total}}. Beharrezko argitalpenak falta dira, beraz ez daude egiaztatuta.",
                },
                checks: {
                    title: "Sorta bakoitzean egiaztatuta:",
                    ballots: "Zifratutako boto bakoitzaren ezagutza zeroko froga",
                    mixing: "Nahasketa bakoitzaren nahasketa-froga, ordenan, beste fideikomisarioek onartua",
                    decryption:
                        "Fideikomisario bakoitzaren deszifratze-froga, emaitzak berriro kalkulatuta eta bat etorrita",
                },
                columns: {
                    batch: "Sorta",
                    ballots: "Botoak",
                    result: "Emaitza",
                    detail: "Xehetasuna",
                },
                batch: "{{batch}}. sorta",
                status: {
                    verified: "Egiaztatuta",
                    incomplete: "Osatugabea",
                    invalid: "Baliogabea",
                    error: "Egiaztatu gabe",
                },
                detail: {
                    verified: "Sortaren froga eta argitalpen guztiak egiaztatu dira.",
                    incomplete: "Beharrezko argitalpenak falta dira iragarki-taulan.",
                },
                download: "Deskargatu frogak",
                actions: "Egiaztapen-ekintzak",
                inclusion: {
                    title: "Egiaztatu boto-txartel baten inklusioa",
                    close: "Itxi",
                    description:
                        "Idatzi hautesle baten ordainagirian inprimatutako boto-txartelaren IDa, edo boto-txartelaren hash osoa, zenbaketa honek kontatu zituela erregistratu zituen sarreren artean dagoen egiaztatzeko. Erantzunak ez du inoiz hauteslea ez boto-txartelaren aukerak erakusten. Boto-txartel bat Bozketa Atarian aurkitzeak emana izan zela baino ez du erakusten, ez zenbaketa honek kontatu zuela.",
                    ballotId: "Boto-txartelaren IDa",
                    check: "Egiaztatu inklusioa",
                    checking: "Zenbaketaren sarrerak egiaztatzen…",
                    included:
                        "Barne: boto-txartela dagokion zenbaketa honetako lehia-eremu bakoitzak kontatzen du, zenbaketak kontatzeko erregistratu zuen hautetsontziaren zigiluan, bere zenbaketa-taulen sarrera sinatuetan, edo bietan. Zigiluak berak bakarrik zigiluaren manifestu izoztuko kidetasuna erakusten du, ez boto-txartela zaintzaileen tauletara iritsi zela.",
                    absent: "Ez dago barne: boto-txartela dagokion zenbaketa honetako lehia-eremu batek ere ez du kontatzen, zenbaketak kontatzeko erregistratu zuen hautetsontziaren zigiluaren arabera, bere zenbaketa-taulen sarrera sinatu osoen arabera, edo bien arabera. Zigiluak berak bakarrik erakusten du zigiluaren manifestu izoztuak ez duela boto-txartela kontatutzat zerrendatzen, ez zaintzaileen taulak arakatu zirenik ezta boto-txartela haietan ez dagoenik.",
                    malformed:
                        "Hau ez da ez boto-txartel baten IDa ez boto-txartelaren hash osoa. IDak zortzi karaktere ditu, lauko bi taldetan, adibidez FTBE-MHRX; hash osoak 64 digitu hamaseitar ditu zehazki.",
                    unavailable: {
                        unresolved:
                            "Ezin da inklusioa egiaztatu: erreferentzia honek ez du zenbaketa honetako hauteskunde eta eremuetako boto-txartel bakar bat izendatzen, ez sinatutako ordainagiri benetako bakar baten bidez, ez eta, ordainagiriak desgaituta dauden bitartean hash oso baterako, hash horren pean zuzenean emandako boto-txartel bakar gisa ere.",
                        not_cast:
                            "Ezin da inklusioa egiaztatu: ID hau duen boto-txartela jaso zen, baina ez zen inoiz eman.",
                        not_electoral:
                            "Ezin da inklusioa egiaztatu: zenbaketa hau hasieratze-txosten bat da, eta ez du emandako boto-txartelik kontatzen.",
                        sealed: "Ezin da inklusioa egiaztatu: boto-txartel hau hauteskunde-gertaeraren HSM gakoarekin zigilatuta dago, eta zenbaketa honek ez zuen hautetsontziaren zigilurik gorde hura egiaztatzeko.",
                        inconsistent:
                            "Ezin da inklusioa egiaztatu: zenbaketa honen sarreren erregistroak ez datoz bat elkarren artean. Jakinarazi hauteskundeko ikuskatzaileei.",
                        partial:
                            "Ezin da inklusioa berretsi: boto-txartel honen galdera batzuk baino ez daude zenbaketa honen sarreren artean.",
                        no_evidence:
                            "Ezin da inklusioa egiaztatu: zenbaketa honek ez zuen bere sarreren erregistrorik gorde.",
                        incomplete:
                            "Ezin da inklusioa egiaztatu: zenbaketa honen sarreren erregistroa ez dago osorik, eta ezin da ondorioztatu falta dela.",
                        error: "Ezin izan da inklusioa egiaztatu. Saiatu berriro geroago.",
                    },
                },
            },
            resultsPublication: {
                sectionTitle: "Argitaratu emaitzen webgunean",
                policyTitle: "Emaitzen webgunea",
                policyAccess: "Emaitzen webgunerako sarbidea",
                policyVisibility: "Emaitzen webgunearen ikusgaitasuna",
                enabled: "Gaituta",
                disabled: "Desgaituta",
                fullEvent: "Ekitaldi osoa",
                areaBased: "Eremuaren araberakoa",
                publishStarted: "Emaitzen argitalpena hasi da",
                publishError: "Ezin izan da emaitzen argitalpena hasi",
                revoked: "Emaitzen argitalpena baliogabetu da",
                revokeError: "Ezin izan da emaitzen argitalpena baliogabetu",
                waitingForTally: "Emaitzak zenbaketa hau amaitu ondoren argitaratu daitezke.",
                writePermissionRequired:
                    "publish-results-write baimena behar duzu emaitzak argitaratzeko edo baliogabetzeko.",
                readPermissionRequired:
                    "publish-results-read baimena behar duzu argitalpenen historia ikusteko.",
                disabledPolicy:
                    "Emaitzen webgunean argitaratzea desgaituta dago hauteskunde-ekitaldi honetarako. Gaitu ezazu hauteskunde-ekitaldiaren datuetan emaitzak argitaratu aurretik.",
                loadingElectionContext:
                    "Emaitzen argitalpena hauteskundearen testuingurua kargatzen ari da.",
                route: "Ibilbidea",
                eventResults: "Ekitaldiaren emaitzak",
                electionResults: "Hauteskundearen emaitzak",
                election: "Hauteskundea",
                access: "Sarbidea",
                publicAccess: "Sarbide publikoa",
                authenticatedAccess: "Autentifikatutako sarbidea",
                visibility: "Ikusgaitasuna",
                fullPublishedScope: "Argitaratutako esparru osoa",
                personalVisibility: "Ikusgaitasun pertsonala",
                contests: "Galderak",
                noTalliedContests: "Ez dago zenbatutako galderarik erabilgarri.",
                publishSelectedContests: "Argitaratu hautatutako galderak",
                selectedContestCount_one: "{{count}} galdera hautatuta",
                selectedContestCount_many: "{{count}} galdera hautatuta",
                selectedContestCount_other: "{{count}} galdera hautatuta",
                history: "Argitalpenen historia",
                version: "Bertsioa",
                status: "Egoera",
                published: "Argitaratuta",
                revokedAt: "Baliogabetuta",
                actions: "Ekintzak",
                open: "Ireki",
                revoke: "Baliogabetu",
                noPublications: "Oraindik ez dago argitalpenik.",
                confirmTitle: "Emaitzen webgunean argitaratzen hasi?",
                confirmDescription:
                    "Honek argitalpen berri bat sortuko du uneko zenbaketatik. Bozkatzaileek ikusten dituzten emaitzek aktibo jarraituko dute argitaratze-lan hau ondo amaitu arte.",
                close: "Itxi",
            },
            transmissionPackage: {
                title: "'{{name}}' Eremuaren eta '{{eventName}}' Hauteskundearen Transmisio Paketea",
                description:
                    "Transmisio Paketea Helburu Zerbitzarietara esportatzeko edo deskargatzeko aukera ematen du.",
                erFileSha256: "ER fitxategiaren SHA-256:",
                actions: {
                    send: {
                        title: "Bidali",
                        dialog: {
                            title: "Transmisio Paketea bidali nahi duzu?",
                            description:
                                "Mesedez, berretsi `{{name}}` Eremuaren Transmisio Paketea Helburu Zerbitzarietara bidali nahi duzula.",
                            confirm: "Bidali Transmisio Paketea",
                            cancel: "Itxi",
                        },

                        disabled:
                            "Beharrezko sinadurak falta dira, edo transmisio-paketea helmuga guztietara bidali da dagoeneko.",
                    },
                    regenerate: {
                        title: "Bersortu",
                        dialog: {
                            title: "Transmisio Paketea bersortu nahi duzu?",
                            description:
                                "Mesedez, berretsi `{{name}}` Eremuaren Transmisio Paketea bersortu nahi duzula",
                            confirm: "Bersortu Transmisio Paketea",
                            cancel: "Itxi",
                        },
                    },
                    sign: {
                        title: "Bersortu",
                        dialog: {
                            title: "Transmisio Paketea sinatu nahi duzu?",
                            description:
                                "Mesedez, berretsi `{{name}}` Eremuaren Transmisio Paketea bersortu nahi duzula",
                            confirm: "Sinatu Transmisio Paketea",
                            cancel: "Itxi",
                            input: {
                                placeholder: "Sartu zure pasahitza",
                            },
                        },
                    },
                    download: {
                        title: "Deskargatu",
                        emlTitle: "Deskargatu EML {{date}}",
                        transmissionPackageTitle: "Deskargatu Transmisio Paketea {{date}}",
                        transmissionReportTitle: "Deskargatu Transmisio Txostena",
                        csvTitle: "Deskargatu emaitzen CSVa {{date}}",
                        ovcsPublicKeyTitle: "Deskargatu OVCSren gako publikoa",
                        recordError:
                            "Ezin izan da deskarga erregistratu, beraz ez da hasi. Saiatu berriro.",
                        dialog: {
                            title: "Transmisio Paketea deskargatu nahi duzu?",
                            description:
                                "Mesedez, berretsi `{{name}}` Eremuaren Transmisio Paketea deskargatu nahi duzula.",
                            confirm: "Deskargatu Transmisio Paketea",
                            cancel: "Itxi",
                        },
                    },
                },
                destinationServers: {
                    title: "Helburu Zerbitzariak",
                    description:
                        "Beheko taulak Helburu Zerbitzari bakoitzaren bidaltze egoera erakusten du.",
                    status: "Bidalia {{signed}}/{{total}}",
                    manualReceipt: "Eskuzko jasotzea",
                    handOver: "Deskargatu paketea eta eman eskuz",
                    sealedFor: "Bere gakoarentzat zigilatua, SHA-256 {{key}}…",
                    table: {
                        serverName: "Zerbitzari Izena",
                        sendStatus: "Bidaltze Egoera",
                    },
                },
                signatures: {
                    title: "Sinadurak",
                    description:
                        "Kideek transmisio-paketea sina dezakete. Taulak kide bakoitzaren sinadura-egoera erakusten du.",
                    status: "{{signed}}/{{total}}, {{minimum}} behar dira",
                    statusNoMinimum: "{{signed}}/{{total}}",
                    table: {
                        trusteeName: "Kidea",
                        signed: "Sinatua du",
                    },
                },
            },
            sendToTransmissionPackageServers: "Bidali Transmisio Paketea '{{name}}' Eremu",
            uploadTransmissionPackage: "Sinatu Transmisio Paketea",
            uploadTransmissionPackageDesc:
                "Igo zure Sinadura Transmisio Paketea sinatzeko. Aukerako eragiketa da hau.",
            exportElectionArea: "Sortu Transmisio Paketea '{{name}}' Eremu",
            generateReport: "Sortu {{name}}",
            downloadVvpat: "Deskargatu VVPAT",
            templateTitle: "Emaitzen Txantiloia",
            templateSubTitle: "Aukeran gainidatzi emaitzen txantiloia.",
            keysCeremonyTitle: "Giltzen Zeremonia",
            keysCeremonySubTitle: "Hautatu zenbaketa honetarako Giltzen Zeremonia",
            ceremonyTitle: "Zenbaketan Hauteskundeak",
            initializationTitle: "Hasierako Txostenerako Hauteskundeak",
            ceremonySubTitle: "Aukeratu zenbakatu nahi dituzun hauteskundeak",
            tallyTitle: "Hauteskunde Zenbaketa Aurrerapena",
            logsTitle: "Egunkariak",
            resultsTitle: "Emaitzak eta Parte-hartzea",
            generalInfoTitle: "Informazio Orokorra",
            sessionId: "Zenbaketa-saioaren IDa",
            selectedQuorum: "Hautatutako quoruma",
            trusteeTallyTitle: "Fideikomisarioak",
            trusteeTallySubTitle: "Zaintzaren berrespenaren egoera",
            ballotBoxes: {
                unavailable: "Zigiluak ez daude eskuragarri",
                sealed: "{{sealed}}/{{total}} zigilatuta",
                publishing: "Zigilatuta, {{published}}/{{total}} zigilu-erregistro argitaratuta",
                sealing: "Zigilatzea: {{time}}",
                notSealed: "Zigilatu gabe",
                help: "Hauteskunde bat zenbatu daiteke hautestontzi guztiak zigilatuta daudenean eta haien zigiluen erregistroak argitaratuta daudenean.",
                failed: "Zigilatu gabe: gorabehera",
                overdue: "Zigilatzea berandu",
                blocked: "{{name}}: {{reason}}",
                reason: {
                    "not-sealed":
                        "bozketa ez da itxi, beraz bere hautestontziek ez dute zigilurik oraindik",
                    "sealing": "bere hautestontziak grazia-aldia amaitzean zigilatzen dira",
                    "overdue":
                        "bere hautestontziek epea gainditu dute eta oraindik ez daude zigilatuta (ikus bere Panela)",
                    "publishing":
                        "bere hautestontzietako batzuen zigilu-erregistroak oraindik argitaratzen ari dira",
                    "failed":
                        "hautestontzi bat ezin izan da zigilatu, gorabehera bat (ikus bere Panela)",
                    "unavailable": "ezin izan dira bere hautestontzien zigiluak irakurri",
                },
            },
            eligibility: {
                ballotBoxesUnavailable:
                    "Hautatutako hauteskunde baten hautestontzien zigiluak ezin izan dira irakurri, beraz ezin da oraindik zenbatu. Kargatu berriro orria berriro saiatzeko.",
                selectElection: "Hautatu gutxienez hauteskunde bat.",
                publishElection:
                    "Argitaratu hautatutako hauteskunde bakoitza zenbaketa sortu aurretik.",
                tallyDisallowed: "Zenbaketa desgaituta dago hautatutako hauteskunde batean.",
                endVoting:
                    "Amaitu hautatutako hauteskunde bakoitzeko bozketa eta gelditu kanal aktiboak zenbaketa sortu aurretik.",
                sealBallotBoxes:
                    "Hauteskunde bat zenbatu daiteke hautestontzi guztiak zigilatuta daudenean eta haien zigiluen erregistroak argitaratuta daudenean.",
            },
            failure: {
                title: "Zenbaketak huts egin du",
                detail: "Xehetasunak",
                reason: {
                    BOARD_CONFIGURATION_MISMATCH:
                        "Zenbaketa-taula bat ez dator bat gakoen zeremonian erregistratutako konfigurazioarekin.",
                    INVALID_BOARD_CONTENT: "Zenbaketa-taula batek erabili ezin den edukia du.",
                    TRUSTEE_HALTED:
                        "Fideikomisario batek zenbaketa gelditu eta errore baten berri eman du.",
                    SEALED_BALLOTS_REFUSED:
                        "Gordetako boto-paper batzuk ezin dira zenbatu: ez dira irekitzen edo ez datoz bat beren erregistroekin. Ez da boto-paperik zenbatu. Konpondu arrazoia eta, ondoren, hasi zenbaketa berri bat.",
                    unknown: "Ezin izan da zenbaketa osatu.",
                },
            },
            createTallySuccess: "Zenbaketa sortua",
            createTallyError: "Ezin izan da Zenbaketa sortu",
            startTallySuccess: "Zenbaketa hasita",
            startTallyError: "Ezin izan da Zenbaketa hasi",
            startTallyCeremonySuccess: "Zenbaketa Zeremonia hasita",
            startTallyCeremonyError: "Ezin izan da Zenbaketa Zeremonia hasi",
            cancelTallyCeremonySuccess: "Zenbaketa Zeremonia ezeztatua",
            cancelTallyCeremonyError: "Ezin izan da Zenbaketa Zeremonia ezeztatu",
            recountTallyCeremony: "Berriro zenbatu",
            recountTallyCeremonyMessage:
                "Honek emaitza-gertaera berri bat sortuko du osatutako zenbaketa-saiorako.",
            recountTallyCeremonyStarting: "Birzenbaketa hasten...",
            recountTallyCeremonySuccess: "Birzenbaketa hasita",
            recountTallyCeremonyError: "Ezin izan da birzenbaketa hasi",
            recountTallyCeremonyOk: "Berriro zenbatu",
            trusteeTitle: "Fideikomisarioen prozesua",
            trusteeSubTitle: "Igo gordetako zaintza-fitxategia edo sinatutako zaintza-froga:",
            invited: "Zenbaketa zeremonoia batean parte hartzeko gonbidatu zaituzte. Mesedez ",
            click: "sakatu zenbaketa Ekintzan",
            participate: "parte hartzeko.",
            breadcrumbSteps: {
                start: "Hasi",
                finish: "Amaitu",
                tally: "Zenbaketa",
                results: "Emaitzak",
                ceremony: "Zeremonia",
            },
            common: {
                title: "Zenbaketa",
                subTitle: "Zenbaketa konfigurazioa.",
                cancel: "Atzera",
                next: "Hurrengoa",
                date: "Zenbaketa Data",
                global: "Orokorra",
                noTrustees: "Ez dago fideikomisariorik oraindik",
                imported: " arduradunek zaintza berretsi dute",
                needed: " fideikomisario behar",
                start: "Hasi Zenbaketa",
                ceremony: "Hasi Zenbaketa Zeremonia",
                initialization: "Hasi Hasierako Txostena",
                results: "Emaitzak",
                dialog: {
                    ok: "Ados",
                    okTally: "Hasi Zenbaketa",
                    okCancel: "Ezeztatu Zenbaketa",
                    cancel: "Itxi",
                    title: "Ziur zaude zeremonia bat hasi nahi duzula?",
                    tallyTitle: "Ziur zaude zenbaketa hasi nahi duzula?",
                    cancelTitle: "Ziur zaude zenbaketa ezeztatu nahi duzula?",
                    message:
                        "Zenbaketa zeremonia honek zaintza-froga publikoak eskatzen dizkie arduradunei. Mantendu haien exekutatzaileak aktibo protokoloaren tokiko egoerarekin.",
                    cancelMessage:
                        "Zenbaketa zeremonia ezeztatuzera noa. Ekintza hau ezin da desegin.",
                    ceremony:
                        "Beharrezko arduradunek zaintza berretsi dute. Hasi zenbaketa haien exekutatzaileak aktibo daudela?",
                    startAutomatedTallyMessage:
                        "Hautatu 'Start Tally' zenbaketa-prozesua exekutatzeko eta emaitzak bistaratzeko, edo 'Close' ezeztatzeko.",
                },
            },
            table: {
                ballotBoxes: "Hautestontziak",
                elections: "Hauteskundeak",
                selected: "Hautatua",
                status: "Egoera",
                progress: "Aurrerapena",
                method: "Zenbaketa Metodoa",
                elegible: "Bozkatzaile Eskudunak",
                number: "Boto Kopurua",
                total: "Guztira",
                turnout: "%",
                candidates: "Hautagaien Emaitzak",
                options: "Aukerak",
                global: "Parte-hartze Laburpena",
                elegible_census: "Bozkatzaile Eskudunak",
                cast_votes: "Boto Kopurua",
                cast_votes_percent: "Boto Ehunekoa",
                total_votes: "Bozkatzaile Guztiak",
                total_votes_percent: "Parte-hartzea",
                total_votes_counted: "Zenbatutako Boto Guztiak",
                total_auditable_votes: "Auditatu daitezkeen Boto Guztiak",
                total_valid_votes: "Baliozko Boto Guztiak",
                total_valid_votes_percent: "Baliozko Boto Ehunekoa",
                total_invalid_votes: "Baliogabeko Boto Guztiak",
                total_invalid_votes_percent: "Baliogabeko Boto Ehunekoa",
                explicit_invalid_votes: "Esplizituki Baliogabeko Botoak",
                explicit_invalid_votes_percent: "Esplizituki Baliogabeko Boto Ehunekoa",
                implicit_invalid_votes: "Inplizituki Baliogabeko Botoak",
                implicit_invalid_votes_percent: "Inplizituki Baliogabeko Boto Ehunekoa",
                blank_votes: "Boto Zuriak",
                explicit_blank_votes: "Boto Zuri Esplizituak",
                implicit_blank_votes: "Boto Zuri Inplizituak",
                blank_votes_percent: "Boto Zuri Ehunekoa",
                number_of_votes: "Boto Kopurua",
                winning_position: "Irabazle posizioa",
                weight: "Pisua",
                preferential: {
                    candidate: "Hautagaia",
                    winner: "Irabazlea",
                    eliminated: "Baztertua",
                    round: "Txanda",
                },
                total_declined_to_vote: "Bozkatzeari uko egindakoen guztira",
                total_blank_ballots: "Boto-txartel Zuriak Guztira",
                participation_by_channel: "Parte-hartzea kanalaren arabera",
                channel: "Kanala",
                channel_online: "Linean",
                channel_kiosk: "Kioskoa",
                channel_early_voting: "Boto aurreratua",
                channel_telephone: "Telefonoa",
                channel_paper: "Papera",
                channel_postal: "Posta",
                channel_in_person: "Aurrez aurre",
                acclamation_note:
                    "Aklamazioz hautatua. Galdera hau bozketarik gabe erabaki zen, beraz, ez zen bozkarik erregistratu.",
            },
            pendingResolutions: {
                round: "Txanda {{round}}",
                tieResolutionRequired: "Berdinketa ebazpena beharrezkoa",
                tieResolved: "Berdinketa ebatzita",
                globalArea: "Globala",
                pendingResolutionsHeader: "Ebazpen zain",
                pendingResolutionStatus: "Ebazpen zain",
                resolvedStatus: "Ebatzita",
                resolutionTitle: "Ebazpena",
                selectContest: "Hautatu elementu bat ezkerraldean xehetasunak ikusteko",
                selectCandidateToAdvance: "Hautatu aurreratzeko hautagaia",
                undoResolution: "Ebazpena desegin",
                applyResolutions: "Ebazpenak aplikatu eta birkalkulatu",
                submitSuccess: "Ebazpenak bidali dira. Zenbaketa berriro hasten ari da...",
                submitError: "Errorea ebazpenak bidaltzean. Saiatu berriro.",
                filter: "Iragazi",
                save: "Gorde",
                pendingApplyStatus: "Kalkulua zain",
                filterElection: "Hauteskundea",
                filterContest: "Galdera",
                filterArea: "Eremua",
                filterStatusLabel: "Egoera",
                clearFilters: "Iragazkiak garbitu",
                candidateWithVotes: "{{name}} ({{votes}} boto)",
                candidateWithVotesAndPercent: "{{name}} ({{votes}} boto, {{percent}}%)",
                tieInfoTitle: "Zenbaketa etenda berdinketa konpondu gabeagatik (Txanda {{round}})",
                tieInfoBody:
                    "Berdinketako hautagaiak ({{votes}} boto, {{percent}}%): {{candidates}}. Eskuzko desempatea behar da zenbaketa jarraitzeko.",
                tallyResumedTitle: "Zenbaketa berriro hasi da ebazpena aplikatu ondoren",
                tallyResumedBody: "Berdinketa {{date}} egunean {{user}} erabiltzaileak ebatzi zuen",
            },
            chart: {
                votesForCandidates: "Hautagaientzako Botoak",
                blankVotes: "Boto Zuriak",
                invalidVotes: "Boto Baliogabeak",
                totalVoters: "Bozkatzaile Guztiak",
                nonVoters: "Ez-bozkatzaileak",
            },
            exportAllAreas:
                "Eremu guztien emaitzak {{format}} formatuan esportatu '{{item}}'-rentzat",
        },
        publish: {
            initialization: {
                countryInfo:
                    "Sortu txostena hauteskunde-postu osorako edo herrialde baterako. Bozketa blokeatuta egongo da herrialdeen eta ekitaldi osoaren beharrezko hasieratze guztiak osatu arte.",
                countriesError:
                    "Ezin izan dira herrialde hautagarriak kargatu. Itxi eta saiatu berriro.",
                noCountries:
                    "Postu honek ez du boto-paperen estilo aktiboak dituen herrialde hautagarririk. Egiaztatu eremuak eta argitalpena hasieratu aurretik.",
                country: "Herrialdea",
                entirePost: "Postu osoa",
            },
            preview: {
                publicationAreas: "Hautatu Eremua Aurreikusteko",
                action: "Aurreikusi",
                copy: "Kopiatu esteka",
                copy_success: "Arrakasta aurreikuspen esteka kopiatzen",
                copy_error: "Huts egin du aurreikuspen esteka kopiatzen",
                success: "Arrakasta aurreikuspena irekitzen",
            },
            header: {
                change: "Argitaratzeko Aldaketak",
                viewChange: "Ikusi Argitalpena",
                history: "Argitalpen Historia",
            },
            history: {
                status: "Egoera",
                notPublished: "Argitaratu gabe",
                published: "Argitaratua",
                replaced: "Ordezkatua",
                failed: "Huts egin du",
                notGenerated: "Sortu gabe",
                failedReason: "Ezin izan dira boto-paperak sortu.",
                publishThese: "Argitaratu aldaketa hauek",
            },
            review: {
                leaveAndPublish:
                    "Orri honetatik irten zaitezke. Atazak aurrera jarraituko du, eta emaitza geroago argitaratu ahal izango duzu hemendik: {{history}}.",
                leave: "Orri honetatik irten zaitezke. Atazak aurrera jarraituko du.",
                created: "Sortze-data: {{date}}. Ondorengo aldaketak ez daude barne.",
                regenerate: "Sartzeko, hautatu {{action}}.",
                notGenerated:
                    "Argitalpen honen boto-paperak ez dira sortu, beraz ez dago erakusteko aldaketarik.",
            },
            action: {
                chooseColumns: "Aukeratu erakutsiko diren zutabeak",
                generateInitializationReport: "Sortu Hasierako Txostena",
                startVotingPeriod: "Hasi Bozketa",
                startKioskVoting: "Hasi Kiosko Bozketa",
                startOnlineVoting: "Hasi Online Bozketa",
                startEarlyVoting: "Hasi Aurre-botoa",
                startTelephoneVoting: "Hasi Telefono Bozketa",
                stopVotingPeriod: "Gelditu Bozketa",
                stopOnlineVoting: "Gelditu Online Bozketa",
                stopEarlyVoting: "Gelditu Aurre-botoa",
                stopTelephoneVoting: "Gelditu Telefono Bozketa",
                stopKioskVotingPeriod: "Gelditu Kiosko Bozketa",
                pauseVotingPeriod: "Pausatu Bozketa",
                pauseKioskVoting: "Pausatu Kiosko Bozketa",
                pauseOnlineVoting: "Pausatu Online Bozketa",
                pauseEarlyVoting: "Pausatu Aurre-botoa",
                pauseTelephoneVoting: "Pausatu Telefono Bozketa",
                generate: "Bersortu",
                publish: "Argitaratu Aldaketak",
                back: "Atzera",
            },
            label: {
                current: "Oraingoa",
                previous: "Aurreko Argitalpena",
                publication: "Argitalpena",
                diff: "Argitaratzeko Aldaketak",
            },
            empty: {
                header: "Ez dago Argitalpen oraindik.",
                action: "Sortu Argitalpena",
            },
            forbidden: {
                header: "Ezin da Argitaratu Giltzen Zeremonia osatu arte.",
            },
            designReview: {
                check: "Egiaztatu onartutako diseinua",
                checking: "Diseinua egiaztatzen",
                failed: "Ezin izan da diseinua egiaztatu.",
                approvedTitle: "Onartutako diseinua",
                approved:
                    "Txartel guztiak {{revision}}. berrikuspen sinatuan onartutako diseinua dira.",
                notApprovedTitle: "Ez da onartutako diseinua",
                notApproved:
                    "Berrezarri onartutako diseinua, edo onarrarazi eta sinarazi aldaketa konfigurazioaren berrikuspen berri batean:",
                unsigned:
                    "Gertaera hau ez zen konfigurazio sinatu batetik inportatu; beraz, ez dago alderatzeko onartutako diseinurik.",
                notForVotingTitle: "Ez da bozkatzeko",
                keysPending:
                    "Zirriborro hau diseinua berrikusteko baino ez da. Oraindik ez du hauteskunde-gako ofizialik: hautesleek ezin dute jaso, eta ezin da ezer eman, ireki edo zenbatu gakoen zeremoniaren ondoren argitaratu arte.",
                notPublished:
                    "Zirriborro hau ez dago argitaratuta: hautesleek ezin dute jaso argitaratu arte.",
                designPublish: "Argitaratu diseinua (ez da bozkatzeko)",
                designPublishedTitle: "Diseinua argitaratuta — ez da bozkatzeko",
                designPublished:
                    "Onartutako diseinua argitaratutzat erregistratzen da gakoen zeremoniaren aurretik. Hautesleek ezin dute jaso, eta ezin da ezer eman, ireki edo zenbatu gako egiaztatuekin argitaratu arte.",
                designPublishWaiting:
                    "Diseinuaren argitalpenak {{count}} sinadura itxaroten ditu ({{code}} eskaera).",
                designPublishFailed: "Ezin izan da diseinua argitaratu.",
                listColumn: "Diseinua",
            },
            skippedElections: {
                dismiss: "Baztertu",
                title: "Hauteskunde batzuk itxita geratzen dira",
                publicationTitle_one: "Hauteskunde {{count}} ez dago argitalpen honetan",
                publicationTitle_other: "{{count}} hauteskunde ez daude argitalpen honetan",
                ballotBoxSealPolicy:
                    "{{name}} itxita geratzen da: bere bozketa itxi da eta Zigilatu ixtean aukerarekin itxiera behin betikoa da.",
                keysCeremonyMissing:
                    "{{name}}: oraindik ez dago gakoen zeremoniarik. Egin hauteskundearen gakoen zeremonia, eta ondoren sortu berriro gertaeraren argitalpena edo argitaratu hauteskundea bere Argitaratu fitxatik.",
                keysCeremonyUnfinished:
                    "{{name}}: gakoen zeremonia ez da amaitu. Amaitzen denean, sortu berriro gertaeraren argitalpena edo argitaratu hauteskundea bere Argitaratu fitxatik.",
                noPublishedBallots:
                    "{{name}}: ez da ireki, ez baitu argitaratutako boto-txartelik. Boto-txartelak argitaratzen direnean, hasi hauteskundea bere Argitaratu fitxatik.",
                other: "{{name}} zegoen bezala utzi da ({{reason}}).",
            },
            dialog: {
                title: "Berretsi Ekintza",
                info: "Ekintza sentikorr batean klikatu duzu, beraz behar dugu berretsi jarraitzeko",
                initializationInfo:
                    "Hasierako txostena sortzean noa. Ziur zaude jarraitu nahi duzula?",
                startInfo: "Bozketa aldia hasten ari naiz. Ziur zaude jarraitu nahi duzula?",
                stopInfo: "Bozketa aldia gelditzera noa. Ziur zaude jarraitu nahi duzula?",
                stopSeal:
                    "Bozketa gelditzera zoaz hauteskunde honetan: {{name}}. Ondoren bere hautestontziak zigilatuko dira: ezin izango da botorik gehitu, aldatu edo ezabatu, eta bozketa ezin izango da berriro hasi. Ziur zaude jarraitu nahi duzula?",
                stopSealEvent:
                    "Hauteskunde guztietan bozketa gelditzera zoaz. Ondoren haien hautestontziak zigilatuko dira: ezin izango da botorik gehitu, aldatu edo ezabatu, eta bozketa ezin izango da berriro hasi. Ziur zaude jarraitu nahi duzula?",
                startSealNote:
                    "Zigilatu ixtean aukerarekin, itxitako bozketa itxita geratzen da: bozketa itxita duten hauteskundeak ez dira irekiko.",
                channel: {
                    ONLINE: "Online",
                    KIOSK: "Kiosko",
                    EARLY_VOTING: "Aurre-botoa",
                    TELEPHONE: "Telefono",
                },
                kioskStopInfo:
                    "Kiosko bozketa aldia gelditzera noa. Ziur zaude jarraitu nahi duzula?",
                pauseInfo: "Bozketa aldia pausatuzera noa. Ziur zaude jarraitu nahi duzula?",
                publishInfo: "Argitalpen bat sortzera noa. Ziur zaude jarraitu nahi duzula?",
                ok: "Berretsi",
                ko: "Ezeztatu",
                error: "Errorea bozketa argitalpena kargatzerakoan",
                error_publish: "Errorea bozketa argitalpena argitaratzerakoan",
                error_capacity: "Bozketa-estiloa sortzeak huts egin du: {{message}}",
                error_status: "Errorea bozketa argitalpen egoera aldatzerakoan",
                error_preview: "Errorea argitalpena aurreikusterakoan",
                diff: "Aldaketa guztiak errendatzeak orria erantzunik gabe utzi dezake. Ziur zaude jarraitu nahi duzula?",
                confirmation:
                    "Egiteko saiatzen ari zaren ekintza sentikorra da eta berrespena behar du. Mesedez, hasi saioa berriro bigarren faktorearekin {{action}} ekintzarekin jarraitzeko.",
                stopSealNotYet:
                    "Bozketa aldia gelditzera zoaz. {{holding}} Ziur zaude jarraitu nahi duzula?",
                sealHolding_one:
                    "Zigilatu ixtean aukerarekin, bere hautestontziak gaitutako kanal guztiak itxitakoan zigilatzen dira: {{channels}} gaituta dago oraindik eta ez da itxi.",
                sealHolding_other:
                    "Zigilatu ixtean aukerarekin, bere hautestontziak gaitutako kanal guztiak itxitakoan zigilatzen dira: {{channels}} gaituta daude oraindik eta ez dira itxi.",
                sealNotEnabled:
                    "{{channel}} ez dago itxita, ezta gaituta ere hauteskunde honetan: gelditu ezazu hautestontziak zigilatzeko.",
                sealNotEnabledPost:
                    "{{post}}: {{channel}} ez dago itxita, ezta gaituta ere; gelditu ezazu hauteskunde horretan bere hautestontziak zigilatzeko.",
                sealNoChannel:
                    "Hauteskunde honetan ez dago kanalik gaituta eta bat ere ez da ireki; beraz, bere hautestontziak ez dira zigilatzen.",
                stopNeverOpened_one:
                    "{{channels}} ez da inoiz ireki: gelditzen baduzu, ez da irekiko.",
                stopNeverOpened_other:
                    "{{channels}} ez dira inoiz ireki: gelditzen badituzu, ez dira irekiko.",
                stopSealGrace_one:
                    "Bozketa gelditzera zoaz hauteskunde honetan: {{name}}. Bere hautestontziak grazia-aldia amaitzean zigilatuko dira, {{count}} minutu geroago: hortik aurrera ezin izango da botorik gehitu, aldatu edo ezabatu. Bozketa ezin izango da berriro hasi. Ziur zaude jarraitu nahi duzula?",
                stopSealGrace_other:
                    "Bozketa gelditzera zoaz hauteskunde honetan: {{name}}. Bere hautestontziak grazia-aldia amaitzean zigilatuko dira, {{count}} minutu geroago: hortik aurrera ezin izango da botorik gehitu, aldatu edo ezabatu. Bozketa ezin izango da berriro hasi. Ziur zaude jarraitu nahi duzula?",
                stopSealEventGrace_one:
                    "Hauteskunde guztietan bozketa gelditzera zoaz. Haien hautestontziak hauteskunde bakoitzaren grazia-aldia amaitzean zigilatuko dira, gehienez {{count}} minutu geroago: hortik aurrera ezin izango da botorik gehitu, aldatu edo ezabatu. Bozketa ezin izango da berriro hasi. Ziur zaude jarraitu nahi duzula?",
                stopSealEventGrace_other:
                    "Hauteskunde guztietan bozketa gelditzera zoaz. Haien hautestontziak hauteskunde bakoitzaren grazia-aldia amaitzean zigilatuko dira, gehienez {{count}} minutu geroago: hortik aurrera ezin izango da botorik gehitu, aldatu edo ezabatu. Bozketa ezin izango da berriro hasi. Ziur zaude jarraitu nahi duzula?",
                stopSealEventSome:
                    "Hauteskunde guztietan bozketa gelditzera zoaz. {{sealed}} {{holding}} Ziur zaude jarraitu nahi duzula?",
                sealedNowPart:
                    "Ondoren hauteskunde hauen hautestontziak zigilatuko dira: {{names}}. Ezin izango da botorik gehitu, aldatu edo ezabatu, eta bozketa ezin izango da berriro hasi haietan.",
                sealedGracePart_one:
                    "Hauteskunde hauen hautestontziak beren grazia-aldia amaitzean zigilatuko dira, gehienez {{count}} minutu geroago: {{names}}.",
                sealedGracePart_other:
                    "Hauteskunde hauen hautestontziak beren grazia-aldia amaitzean zigilatuko dira, gehienez {{count}} minutu geroago: {{names}}.",
                holdingEventPart_one:
                    "{{names}}: beste kanal bat gaituta dago eta ez da itxi; bere hautestontziak kanal hori itxitakoan zigilatuko dira.",
                holdingEventPart_other:
                    "{{names}}: beste kanal bat gaituta dute eta ez da itxi; haien hautestontziak kanal horiek itxitakoan zigilatuko dira.",
                noChannelEventPart_one:
                    "{{names}}: ez dago kanalik gaituta eta bat ere ez da ireki; bere hautestontziak ez dira zigilatzen.",
                noChannelEventPart_other:
                    "{{names}}: ez dute kanalik gaituta eta bat ere ez da ireki; haien hautestontziak ez dira zigilatzen.",
                startSealNoteList:
                    "Zigilatu ixtean aukerarekin, itxitako bozketa itxita geratzen da: {{items}}.",
                startKeptChannels_one: "{{post}}: {{channels}} itxita geratzen da",
                startKeptChannels_other: "{{post}}: {{channels}} itxita geratzen dira",
                startKeptSealed:
                    "{{post}}: itxita geratzen da, bere hautestontziak zigilatuta daudelako",
                startNotEnabledList:
                    "Zigilatu ixtean aukerarekin, hasierak kanal bat gaitzen duten Postetan bakarrik irekitzen du: {{items}}.",
                startNotEnabledChannels_one:
                    "{{post}}: {{channels}} ez dago han gaituta eta Hasi gabe geratzen da",
                startNotEnabledChannels_other:
                    "{{post}}: {{channels}} ez daude han gaituta eta Hasi gabe geratzen dira",
                stopNeverOpenedPosts_one:
                    "{{names}}: ez da inoiz ireki; gelditzeak itxi egingo du eta bere hautestontzi hutsak zigilatuko ditu.",
                stopNeverOpenedPosts_other:
                    "{{names}}: ez dira inoiz ireki; gelditzeak itxi egingo ditu eta haien hautestontzi hutsak zigilatuko ditu.",
            },
            notifications: {
                generated: "Bozketa sortua",
                published: "Bozketa argitaratua",
                change_status: "Hauteskunde egoera aldatua",
            },
            startNeedsPublication: {
                event: "Bozketa hasteko gertaeraren argitalpen bat behar da: argitaratu lehenik gertaera, edo hasi hauteskunde bakoitza bere Argitaratu fitxatik.",
                election:
                    "Bozketa hasteko hauteskunde honen argitalpen bat behar da: argitaratu lehenik.",
            },
            initializeNeedsKeysCeremony: "Exekutatu lehenik hauteskunde honen gakoen zeremonia.",
            postPaused: {
                column: "Egoera",
                post: "Etenda",
                event: "Gertaeraren mailan etenda",
            },
            sealRefusals: {
                startAgain:
                    "Bozketa ezin da berriro hasi: Zigilatu ixtean aukerarekin, itxi den bozketa itxita geratzen da eta bere hautestontziak zigilatuta daude.",
                startDisabled:
                    "Hasi Bozketa ez dago erabilgarri: hauteskunde honen hautestontziak zigilatuta daude edo zigilatzen ari dira, eta Zigilatu ixtean aukerarekin itxitako bozketa itxita geratzen da.",
                closedIsFinal:
                    "Itxitako bozketa ezin da aldatu: Zigilatu ixtean aukerarekin, itxitako bozketa itxita geratzen da.",
            },
        },
        emailEditor: {
            subject: "Email Gaia",
            tabs: {
                plaintext: "Testu Soilaren Gorputza",
                richtext: "Testu Aberatsaren Gorputza",
            },
        },
        sendCommunication: {
            send: "Bidali",
            title: "Bidali Jakinarazpena",
            subtitle: "Bidali jakinarazpen bat bozkatzaileei.",
            sendButton: "Bidali Jakinarazpena",
            voters: "Entzuleria",
            schedule: "Programatu",
            nowInput: "Orain bidali",
            dateInput: "Jakinarazpenak bidaltzen hasteko data eta ordua",
            chooseDate: "Mesedez aukeratu data bat",
            languages: "Hizkuntzak",
            smsMessage: "SMS Mezua",
            errorSending: "Errorea jakinarazpena bidaltzerakoan: {{error}}",
            successSending: "Jakinarazpena arrakastaz programatu da",
            method: "Txantiloi Metodoa",
            type: "Komunikazio Mota",
            alias: "Txantiloi Ezizena",
            votersSelection: {
                ALL_USERS: "Denak",
                NOT_VOTED: "Oraindik bozkatu ez dutenak",
                VOTED: "Jadanik bozkatu dutenak",
                SELECTED: "Hautatutako {{total}} {{voters}}",
            },
            path: {
                users: "erabiltzaileak",
                voters: "bozkatzaileak",
            },
            methodTitle: "Komunikazio Txantiloia",
            communicationMethod: {
                EMAIL: "Emaila",
                SMS: "SMS",
                WHATSAPP: "WhatsApp",
                VIBER: "Viber",
                MESSENGER: "Facebook Messenger",
            },
            communicationType: {
                CREDENTIALS: "Kredentzialak",
                BALLOT_RECEIPT: "Bozketa Jasoagiria",
            },
            email: {
                subject: "Gaia",
            },
        },
        tallysheet: {
            title: "Bozka-ontziak",
            subtitle: "Bozka-ontzi digitalizatuak kanalean",
            createTallySuccess: "Zenbaketa Orria gordea",
            createTallyError: "Errorea Zenbaketa Orria gordetzerakoan",
            createTallyErrorSameKindExists:
                "Kontaketa-orria dagoeneko existitzen da galdera honetarako kanal eta eremu berarekin",
            allFieldsRequired: "Eremu guztiak beharrezkoak dira",
            header: {
                change: "Argitaratzeko Aldaketak",
                viewChange: "Ikusi Argitalpena",
                history: "Argitalpen Historia",
            },
            action: {
                start: "Hasi Hauteskundea",
                stop: "Gelditu Hauteskundea",
                pause: "Pausatu",
                generate: "Bersortu",
                publish: "Argitaratu Aldaketak",
                back: "Atzera",
            },
            inputError: {
                totalValidDoesNotMatch:
                    "Hautagaien botoek ({{candidateVotesSum}}) {{lowerBound}} eta {{upperBound}} artean egon behar dute galdera honen bozketa-arauen arabera ({{nonBlankValidVotes}} baliozko boto ez-zuri × gehienez {{maxMarks}} marka boto-txartel bakoitzeko)",
                censusTooSmall:
                    "Boto guztien kopurua ({{totalVotes}}) ezin da erroldakoa ({{census}}) baino handiagoa izan",
                totalInvalidDoesNotMatch:
                    "Boto baliogabeen guztizkoak ({{totalInvalid}}) boto baliogabe inplizituen ({{implicitInvalid}}) eta boto baliogabe esplizituen ({{explicitInvalid}}) baturaren berdina izan behar du",
                totalVotesDoesNotMatch:
                    "Boto guztizkoak ({{totalVotes}}) boto baliodun guztizkoen ({{totalValidVotes}}) eta boto baliogabe guztizkoen ({{totalInvalid}}) baturaren berdina izan behar du",
                tallyCountOutOfRange:
                    "Zenbaketa hau ({{count}}) kontaketa batek onar dezakeena baino handiagoa da ({{limit}})",
                candidateVotesOutOfRange:
                    "Hautagaien botoen batura {{count}} da, kontaketa batek onar dezakeena baino handiagoa ({{limit}})",
                totalInvalidOutOfRange:
                    "Boto baliogabe inplizituen eta esplizituen batura {{count}} da, kontaketa batek onar dezakeena baino handiagoa ({{limit}})",
                totalVotesOutOfRange:
                    "Boto baliodun guztizkoen eta boto baliogabe guztizkoen batura {{count}} da, kontaketa batek onar dezakeena baino handiagoa ({{limit}})",
                unknownCountingAlgorithm:
                    "Galdera honen zenbaketa-algoritmoa ({{countingAlgorithm}}) ez da ezaguna, beraz ezin da zehaztu hautagaien botoen baimendutako kopurua. Egiaztatu galderaren konfigurazioa.",
                blankBallotsInconsistent:
                    "Boto-txartel Zuriak balio berdina izan behar du ontzi honetako kontaketa-orri guztietan",
                blankBallotsOutOfBounds:
                    "Boto-txartel Zuriak balioa ontzi honen galderako boto zurien kontaketek ezartzen duten tartetik kanpo dago",
            },
            label: {
                area: "Eremua",
                channel: "Kanala",
                total_votes: "Boto Guztiak",
                total_valid_votes: "Baliozko Boto Guztiak",
                total_invalid: "Baliogabeko Boto Guztiak",
                explicit_invalid: "Esplizituki Baliogabeko Botoak",
                implicit_invalid: "Inplizituki Baliogabeko Botoak",
                total_blank_votes: "Boto Zuriak",
                blank_ballots: "Boto-txartel Zuriak",
                census: "Zentso",
            },
            common: {
                tallyCeremony: {
                    manage: "Kudeatu Zenbaketa Zeremonia",
                    view: "Ikusi Zenbaketa Zeremonia",
                    cancel: "Ezeztatu Zenbaketa Zeremonia",
                    addKey: "Gehitu Zenbaketa Giltza",
                },
                edit: "Editatu",
                confirm: "Berretsi",
                back: "Atzera",
                next: "Hurrengoa",
                cancel: "Atzera",
                data: "Datuak",
                title: "Zenbaketa Orria",
                subtitle: "Zenbaketa Orri konfigurazioa.",
                candidates: "Hautagaiak",
                save: "Gorde",
                approve: "Onartu",
                disapprove: "Ez onartu",
                show: "Erakutsi",
                add: "Gehitu",
                versions: "Bertsioak",
                warningDisapprove: "Ziur zaude Kontaketa Orri hau ez onartzeko?",
                warningApprove: "Ziur zaude Kontaketa Orri hau onartzeko?",
            },
            empty: {
                header: "Ez dago Zenbaketa Orririk Oraindik.",
                action: "Sortu Zenbaketa Orria",
                add: "Gehitu",
            },
            breadcrumbSteps: {
                start: "Hasi",
                edit: "Editatu",
                confirm: "Berretsi",
                view: "Ikusi",
            },
            table: {
                area: "Eremua",
                contest: "Galdera",
                approvedVersion: "Onartutako bertsioa",
                latestVersion: "Azken bertsioa",
                labels: "Etiketak",
                annotations: "Oharrak",
            },
            versionsTable: {
                title: "Hauntzaren bertsioak",
                version: "Bertsioa",
                createdBy: "Sortzailea",
                reviewedBy: "Berrikustatzailea",
                createdAt: "Sortze data",
                reviewedAt: "Berrikuste data",
                sourceImport: "Jatorrizko inportazioa",
                importStatus: "Inportazioaren egoera",
                openImport: "Ireki inportazioa",
                sourceFile: "Jatorrizko fitxategia",
            },
            message: {
                reviewError: "Errorea zenbaketa orria berrikusterakoan",
                reviewSuccess: "Zenbaketa orria berrikusia",
            },
        },
        application: {
            import: {
                title: "Inportatu aplikazioak",
                subtitle: "Inportatu aplikazioen datuak",
                paragraph:
                    "Inportatu aplikazioak Komaz Banandutako Balioen (CSV) formatuko kalkulu-orri fitxategia erabiliz. Deskargatu inportazio CSV fitxategiaren adibidea hemen.",
                messages: {
                    success: "Aplikazioak arrakastaz inportatuak",
                    error: "Errorea aplikazioak inportatzerakoan",
                },
            },
            export: {
                title: "Esportatu aplikazioak",
                subtitle: "Esportatu aplikazioen datuak",
                button: "Esportatu",
                paragraph:
                    "Esportatu aplikazioen datuak Komaz Banandutako Balioen (CSV) formatuko kalkulu-orri fitxategira.",
                messages: {
                    success: "Aplikazioak arrakastaz esportatuak",
                    error: "Errorea aplikazioak esportatzerakoan",
                },
            },
        },
        template: {
            noPermissions: "Ez duzu txantiloiak atzitzeko baimenik.",
            title: "Txantiloiak",
            subtitle: "Txantiloien zerrenda",
            chooseMethods: "Aukeratu Metodoak",
            default: "Erabili lehenetsitako txantiloia",
            empty: {
                title: "Ez dago Txantiloirik Oraindik",
                subtitle: "Bat sortu nahi duzu?",
            },
            action: {
                createOne: "Sortu Txantiloia",
            },
            create: {
                title: "Sortu Txantiloia",
                success: "Txantiloia sortua",
                error: "Errorea Txantiloia sortzerakoan",
            },
            update: {
                success: "Txantiloia eguneratua",
                error: "Errorea Txantiloia eguneratzerakoan",
            },
            edit: {
                title: "Editatu Txantiloia",
            },
            form: {
                smsMessage: "SMS Mezua",
                document: "Dokumentua",
                pdfOptions: "PDF Aukerak",
                reportOptions: "Txosten Aukerak",
                activityLogsReportOptionsHint:
                    'Jarduera-erregistroak: "country"-k herrialde bateko sarrerak soilik gordetzen ditu (bere izena edo eremuaren id-a) eta "account_kind"-ek "SBEI", "OFOV" edo "VOTER" sarrerak soilik. "log_view": "TALLY_AUTHORIZATION"-ek zenbaketa eta bozketa-itxiera bakoitza inprimatzen du, baimendu zuten SBEIren sinadurekin. Utzi kanpoan txostenaren sarrera guztiak gordetzeko.',
                name: "Txantiloi Izena",
                alias: "Txantiloi Ezizena",
                type: "Mota",
                communicationMethod: "Metodoa",
            },
            type: {
                CREDENTIALS: "Kredentzialak",
                INITIALIZATION_REPORT: "Hasierako Txostena",
                ELECTORAL_RESULTS: "Hauteskunde Emaitzak",
                BALLOT_IMAGES: "Bozketa Irudiak",
                VVPAT: "VVPAT (paperezko auditoria-arrastoa)",
                BALLOT_RECEIPT: "Bozketa Jasoagiria",
                ACTIVITY_LOGS: "Jarduera Egunkariak",
                MANUAL_VERIFICATION: "Eskuzko Egiaztapena",
                PARTICIPATION_REPORT: "Parte-hartze Txostena",
                OV_WHO_VOTED: "Bozkatu duten hautesleen zerrenda",
                ENROLLMENT_STATUS: "Izen-ematearen egoeraren zerrenda",
                CONFIGURATION_REPORT: "EMS-OV konfigurazio-txostena",
                TRANSMISSION_REPORT: "Transmisio-txostena",
            },
            method: {
                email: "Emaila",
                sms: "SMS",
                document: "Dokumentua",
                whatsapp: "WhatsApp",
                viber: "Viber",
                messenger: "Facebook Messenger",
            },
            import: {
                title: "Inportatu Txantiloiak",
                subtitle: "Inportatu txantiloien datuak",
                paragraph:
                    "Inportatu txantiloiak Komaz Banandutako Balioen (CSV) formatuko kalkulu-orri fitxategia erabiliz. Deskargatu inportazio CSV fitxategiaren adibidea hemen.",
            },
        },
        materials: {
            audioInstructions: {
                screenLabel: "Audio-argibideak pantaila honetarako",
                languageLabel: "Grabazioaren hizkuntza",
                none: "Ez dira audio-argibideak",
                helperText:
                    "Boto-emaileek fitxategi hau entzuten dute pantaila horretan argibideak eskatzean.",
                screens: {
                    "election-chooser": "Hauteskundeen zerrenda",
                    "start": "Hasiera",
                    "ballot": "Boto-papera",
                    "review": "Berrikuspena",
                    "confirmation": "Baieztapena",
                    "audit": "Ikuskapena",
                    "ballot-locator": "Boto-paperen bilatzailea",
                    "support-materials": "Laguntza-materialak",
                },
            },
            createMaterialSuccess: "Laguntza materiala sortua",
            createMaterialError: "Errorea laguntza materiala sortzerakoan",
            updateMaterialSuccess: "Laguntza materiala eguneratua",
            updateMaterialError: "Errorea laguntza materiala eguneratzerakoan",
            common: {
                title: "Laguntza Materiala",
                subtitle: "Sartu laguntza material datuak.",
            },
            error: {
                title: "Izenburua beharrezkoa da",
                document: "Dokumentua beharrezkoa da",
            },
            fields: {
                isHidden: "Ezkutatuta dago",
                publicUrl: "URL Publikoa",
            },
            empty: {
                header: "Ez dago laguntza materialak",
                action: "Laguntza materiala sortu",
            },
        },
        widget: {
            logs: "Egunkariak",
        },
        settings: {
            countries: {
                title: "Herrialde Blokeoa",
                votingDescription: "Aukeratu behean bozketa blokeatu nahi dituzun herrialdeak.",
                enrollmentDescription:
                    "Aukeratu behean matrikula blokeatu nahi dituzun herrialdeak.",
                error: {
                    errorSaving: "Errorea herrialde zerrenda gordetzerakoan",
                },
            },
            backupRestore: {
                title: "Babeskopia / Leheneratu Maizter konfigurazioa",
                backup: {
                    label: "Babeskopia",
                    subtitle: "Maizter konfigurazioen babeskopia",
                },
                restore: {
                    label: "Leheneratu",
                    subtitle: "Leheneratu Maizter konfigurazioa",
                    title: "Inportatu Maizter Konfigurazioak",
                    paragraph:
                        "Inportatu maizter konfigurazioak, Keycloak konfigurazioak, rol eta baimen datuak zip karpeta erabiliz",
                    tenantConfigOption: "Inportatu Maizter Konfigurazioak",
                    keycloakConfigOption: "Inportatu Keycloak Konfigurazioak",
                    RolesConfigOption: "Inportatu Rol eta Baimen Konfigurazioak",
                },
            },
            previewScreen: {
                label: "Aurreikuspenak",
                noContent: "Ez da aurreikuspenik aurkitu",
                table: {
                    title: "Kanpoko aurrebistak",
                    description:
                        "Kanpoko eskaeren bidez sortutako hautestontzi-estiloen aurrebisten erregistroa",
                    requestedBy: "Eskatzailea",
                    document: "Dokumentua",
                    url: "URLa",
                },
            },
            languages: {
                logsTimezone: "Maizterraren egunkariaren ordu-eremua",
                default: "Lehenetsitako hizkuntza",
            },
        },
        approvalsScreen: {
            column: {
                status: "Egoera",
                id: "Eskaeraren IDa",
                applicantId: "Eskatzailearen IDa",
                verificationType: "Egiaztapena",
                createdAt: "Eskatua",
                verified_by: "Egiaztatzailea",
                voter: "Bozkatzailea",
                what: "Zer gertatu den",
                post: "Postua",
                when: "Noiz",
            },
            status: {
                PENDING: "Berrikusteko",
                ACCEPTED: "Onartua",
                REJECTED: "Baztertua",
            },
            verification: {
                AUTOMATIC: "Automatikoa",
                MANUAL: "Eskuzkoa",
            },
            time: {
                minutes_one: "minutu {{count}}",
                minutes_other: "{{count}} minutu",
                hours_one: "ordu {{count}}",
                hours_other: "{{count}} ordu",
                days_one: "egun {{count}}",
                days_other: "{{count}} egun",
            },
            summary: {
                join: "{{head}} eta {{last}}",
                differs_one: "{{fields}} ez dator bat erregistroarekin",
                differs_other: "{{fields}} ez datoz bat erregistroarekin",
                typedByHand:
                    "Datuak eskuz idatzita daude, ez dira eskaneatutako agiri batetik irakurri",
                needsFaceToFace: "Aurrez aurreko egiaztapena behar du",
                scanVerified: "Eskaneatutako agiria egiaztatuta",
                noVoter: "Ez da bozkatzailerik aurkitu erregistroan",
                allMatch: "Datu guztiak bat datoz erregistroarekin",
                needsReview: "Pertsona batek erabaki zain",
                approvedBy: "Onartzailea: {{name}}",
                approvedAuto: "Automatikoki onartua",
                rejectedBy: "Baztertzailea: {{name}}",
                rejectedAuto: "Automatikoki baztertua",
            },
            list: {
                title: "Onarpenak",
                subtitle:
                    "Arauek beren kabuz erabaki ezin dituzten izen-emateak hemen daude pertsona baten zain.",
                search: "Bilatu",
                review: "Berrikusi izen-ematea",
                openRecord: "Ireki izen-ematea",
                seeRule: "Ikusi erabaki zuen araua",
                middleFromRegistry: "Bigarren izena hautesle-zerrendatik",
                unnamed: "Izenik gabeko eskatzailea",
                waiting: "Zain: {{time}}",
                applied: "Eskaera-data: {{date}}",
                empty: {
                    title: "Ez dago ezer hemen",
                    text: "Egoera hau duten izen-emateak hemen agertuko dira. Saiatu beste bilaketa edo egoera batekin.",
                },
                reference: "Erreferentzia: {{reference}}",
                searchHelp:
                    "Izen bat, helbide elektroniko bat edo identifikazio-zenbaki bat, edo hautesleari emandako laguntza-erreferentzia, adibidez Q5KW-8RFX.",
                referenceError: "Ezin izan da laguntza-erreferentzia bilatu.",
            },
            flow: {
                stepsLabel: "Berrikuspenaren urratsak",
                steps: {
                    identity: "Egiaztatu identitatea",
                    voter: "Bilatu bozkatzailea",
                    decide: "Erabaki",
                },
                continue: "Jarraitu",
                backToList: "Itzuli Onarpenetara",
                identity: {
                    details: "Izen-emateko datuak",
                    confirm:
                        "Bozkatzailearen identifikazio agiria aurrez aurre edo bideo-deiz egiaztatu dut, eta bat dator izen-emate honekin.",
                    checked: "Aurrez aurreko egiaztapena berretsita",
                    notChecked: "Aurrez aurreko egiaztapena oraindik berretsi gabe",
                },
                voter: {
                    none: "Hauetako bat ere ez da bozkatzailea",
                    noneHint:
                        "Orduan izen-ematea baztertu baino ezin da egin, bat datorren bozkatzailerik ez dagoelako.",
                    noneChosen: "Hauetako bat ere ez da bozkatzailea",
                    notChosen: "Oraindik ez da bozkatzailerik aukeratu",
                },
                decide: {
                    approve: "Onartu",
                    reject: "Baztertu",
                    approveText:
                        "Lotu izen-emate hau erregistroko bozkatzaile honekin: {{voter}}. Bozkatzaileari posta elektronikoz edo SMS bidez jakinarazten zaio, eta bozketa irekitzen denean saioa hasi ahal izango du botoa emateko.",
                    rejectText: "Bozkatzaileari arrazoia esaten zaio. Hau ezin da desegin.",
                    chooseVoter: "Onartzeko, aukeratu bat datorren bozkatzailea 2. urratsean.",
                    noVoter:
                        "Ez duzu bat datorren bozkatzailerik aurkitu, beraz izen-emate hau baztertu baino ezin da egin.",
                    enrolled: "Aukeratutako bozkatzaileak dagoeneko izena emanda du.",
                    faceToFace: "Onartzeko, berretsi aurrez aurreko egiaztapena 1. urratsean.",
                },
            },
            review: {
                policyTag: "Gertaera honen politikak pertsona bati bidalia",
                registryNow: "Erregistroa orain",
                alreadyEnrolledBy: "Dagoeneko izena emanda · {{source}}",
                middleNameOcr: "Pasaportetik irakurria ({{tier}} maila)",
                postWithArea: "{{post}} ({{area}} eremua)",
                recorded: {
                    title: "Izena ematean ({{date}})",
                    help: "Onarpen-arauek erabakitzean ikusi zutena. Erregistroa aldatu egin daiteke ordutik.",
                    decided: "Arauek erabaki zuten",
                },
                registryChanged: {
                    title: "Erregistroa aldatu egin zen izen-emate hau erabaki ondoren",
                    NOW_MATCHES:
                        "{{voter}} bozkatzaileak izen-emate honen alderatutako datu guztiak ditu orain.",
                    NO_LONGER_MATCHES:
                        "{{voter}} bozkatzaileak ez ditu jada izen-emate honen alderatutako datu guztiak.",
                    NO_LONGER_MATCHES_unknown:
                        "Erregistroko uneko bilaketak ez du itzuli izen-emate honen alderatutako datu guztiak dituen bozkatzailerik.",
                    ENROLLED_CHANGED:
                        "{{voter}} dagoeneko izena emanda dagoen ala ez aldatu egin da arauek erabaki zutenetik.",
                    nowEnrolled: "Orain dagoeneko izena emanda dago.",
                    editedBy: "Azken edizioa: {{user}}, {{date}}.",
                    someone: "administratzaile bat",
                    openLog: "Erakutsi bozkatzaileen edizioak Erregistroetan",
                    recheck:
                        "Goiko erabakiak orduko erregistroa erabili zuen; orain onartzeak edo baztertzeak gaur egungo erregistroa erabiltzen du.",
                },
                enrolledBy: {
                    attributes_one: "{{attributes}} ezarrita",
                    attributes_other: "{{attributes}} ezarrita",
                    application: "{{date}}(e)ko izen-emate onartua",
                },
                loadError: "Ezin izan da izen-ematea kargatu.",
                applied: "Eskaera-data: {{date}}",
                waiting: "Zain: {{time}}",
                whyTitle: "Zergatik behar den pertsona bat",
                decisionTitle: "Nola erabaki zen",
                rule: "Matrizearen {{version}}. bertsioko {{rule}}. araua",
                ruleLast: "Matrizearen {{version}}. bertsioko azken araua",
                seeRule: "Ikusi araua",
                why: {
                    policyNoVoter:
                        "Arauek baztertu zuten (ez dago bat datorren bozkatzailerik). Gertaera honen politikak horrelako izen-emateak pertsona bati bidaltzen dizkio.",
                    policyRejected:
                        "Arauek baztertu zuten ({{reason}}). Gertaera honen politikak pertsona bati bidaltzen dio.",
                    typedByHand:
                        "Bozkatzaileak bere datuak eskuz idatzi ditu, identifikazio agiri bat eskaneatu beharrean. Horrelako izen-emateak ez dira inoiz automatikoki onartzen: lehenik funtzionario batek berresten du nor den.",
                    differs_one:
                        "Datu bat ez dator bat erregistroarekin: {{details}}. Onarpen-arauek pertsona batek izen-emate hau egiaztatzea eskatzen dute.",
                    differs_other:
                        "{{count}} datu ez datoz bat erregistroarekin: {{details}}. Onarpen-arauek pertsona batek izen-emate hau egiaztatzea eskatzen dute.",
                    differsFields_one:
                        "Datu bat ez dator bat erregistroarekin: {{fields}}. Onarpen-arauek pertsona batek izen-emate hau egiaztatzea eskatzen dute.",
                    differsFields_other:
                        "{{count}} datu ez datoz bat erregistroarekin: {{fields}}. Onarpen-arauek pertsona batek izen-emate hau egiaztatzea eskatzen dute.",
                    difference:
                        "{{field}}: izen-ematean “{{enrollment}}” dago eta erregistroan “{{registry}}”",
                    noVoter:
                        "Erregistroko bozkatzaile batek ere ez zituen datu hauek izen-emate hau erabaki zenean.",
                    severalVoters:
                        "Erregistroko bozkatzaile bat baino gehiago dator bat izen-emate honekin. Pertsona batek aukeratzen du zuzena.",
                    pending:
                        "Onarpen-arauek pertsona batek izen-emate hau egiaztatzea eskatzen dute.",
                    unknown: "Izen-emate hau pertsona batek erabaki zain dago.",
                    approvedAuto:
                        "Onarpen-arauek automatikoki onartu dute izen-emate hau. Eskatzen dituzten egiaztapen guztiak gainditu dira.",
                    approvedBy: "{{name}} erabiltzaileak onartu du izen-emate hau. Data: {{date}}.",
                    rejectedAuto:
                        "Onarpen-arauek automatikoki baztertu dute izen-emate hau: {{reason}}.",
                    rejectedBy:
                        "{{name}} erabiltzaileak baztertu du izen-emate hau. Data: {{date}}. Arrazoia: {{reason}}.",
                },
                registryHelp:
                    "Datu berdinak dituzten bozkatzaileak bilatu ditugu: {{fields}}. Aukeratu izen-emate hau norena den.",
                registrySearching:
                    "Hauek dira zure bilaketarekin bat datozen erregistroko bozkatzaileak. Aukeratu izen-emate hau norena den.",
                registrySearch:
                    "Ez dago zerrendan? Bilatu erregistroan izenaren edo helbide elektronikoaren arabera",
                registryLoading: "Erregistroan bilatzen",
                registryError: "Ezin izan da erregistroan bilatu.",
                registryOutOfReach:
                    "Zure baimen etiketak ez dira izen-emate honen Postura iristen; beraz, ezin dira haren bozkatzaileak erregistroan bilatu.",
                noCandidates:
                    "Erregistroko bozkatzaile bat ere ez dator bat. Saiatu izenaren edo helbide elektronikoaren arabera bilatzen.",
                candidates: "Erregistroko bozkatzaileak",
                alreadyEnrolled: "Dagoeneko izena emanda",
                bestMatch: "Bat-etortze onena",
                detailsMatch: "{{total}} datutik {{count}} bat datoz",
                compareTitle: "Erregistroko {{name}} bozkatzailearekin alderatuta",
                col: {
                    detail: "Datua",
                    enrollment: "Izen-ematean",
                    registry: "Erregistroan",
                    result: "Emaitza",
                },
                same: "Berdina",
                differs: "Desberdina",
                compareNote:
                    "Izenetan ez dira kontuan hartzen maiuskulak, azentuak eta marratxoak.",
                applicationId: "Eskaeraren IDa",
                supportReference: "Laguntza-erreferentzia",
                enrolledVoter: "Izena emandako hautesle",
                openVoter: "Erakutsi hautesle hau Bozkatzaileak fitxan",
                copy: "Kopiatu",
                copied: "Kopiatuta",
                approve: "Onartu izen-ematea",
                approveDialog: {
                    title: "{{name}} onartu?",
                    body: "Honek izen-ematea beheko erregistroko bozkatzailearekin lotzen du. Bozkatzaileari posta elektronikoz edo SMS bidez jakinarazten zaio, eta bozketa irekitzen denean saioa hasi ahal izango du botoa emateko.",
                    checked: "Bozkatzailearen identifikazio agiria aurrez aurre egiaztatu duzu.",
                    irreversible: "Hau ezin da desegin.",
                    confirm: "Onartu",
                },
                reject: "Baztertu izen-ematea",
            },
            idCheck: {
                title: "Agiriaren egiaztapena",
                method: {
                    VERIFIED: "Eskaneatutako agiria egiaztatuta",
                    MANUAL_ENTRY: "Eskuz idatzita",
                    UNKNOWN: "Ez da adierazi",
                },
                verified: "Izen-emate prozesuak bozkatzailearen identifikazio agiria egiaztatu du",
                typedByHand: "Bozkatzaileak bere datuak eskuz idatzi ditu",
                unknown: "Izen-emate prozesuak ez du adierazi identitatea nola egiaztatu den",
                faceToFaceTitle: "Egiaztatu bozkatzailea aurrez aurre onartu aurretik",
                faceToFaceText:
                    "Elkartu bozkatzailearekin aurrez aurre edo bideo-deiz, eta alderatu haren identifikazio agiria orri honetako datuekin.",
            },
            reject: {
                rejectReason: "Baztertzeko arrazoia",
                message: "Bozkatzailearentzako mezua",
                messageRequired: "Idatzi mezu bat bozkatzailearentzat arrazoia Bestelakoa denean.",
                reasons: {
                    "undefined": "-",
                    "insufficient-information": "Datuak falta dira",
                    "no-matching-voter": "Ez dago bat datorren bozkatzailerik",
                    "voter-already-approved": "Dagoeneko onartua",
                    "EMAIL_IN_USE": "Beste hautesle batek erabilitako posta",
                    "PHONE_IN_USE": "Beste hautesle batek erabilitako telefonoa",
                    "PASSPORT_IN_USE": "Beste hautesle batek erabilitako pasaportea",
                    "other": "Bestelakoa",
                },
                hint: {
                    "insufficient-information": "Datuak falta dira edo ezin dira irakurri.",
                    "no-matching-voter": "Pertsona ez dago bozkatzaileen erregistroan.",
                    "voter-already-approved": "Bozkatzaile honek dagoeneko izena emanda du.",
                    "other": "Idatzi zure mezua.",
                },
                preview: {
                    "insufficient-information":
                        "Ezin izan dugu zure izen-ematea egin, zure datu batzuk falta direlako edo ezin direlako irakurri. Eman izena berriro datu osoekin.",
                    "no-matching-voter":
                        "Ez dugu erregistroan zure datuekin bat datorren bozkatzailerik aurkitu. Egiaztatu zure datuak eta eman izena berriro, edo jarri harremanetan zure hauteskunde-bulegoarekin.",
                    "voter-already-approved":
                        "Dagoeneko izena emanda duzu. Bozketa irekitzen denean saioa hasi ahal izango duzu botoa emateko.",
                },
                previewTitle: "Bozkatzaileak hau ikusiko du",
            },
            notifications: {
                approveError: "Ezin izan da izen-ematea onartu",
                approveSuccess: "{{name}}: onartua. Bozkatzaileari jakinarazi zaio.",
                rejectError: "Ezin izan da izen-ematea baztertu",
                rejectSuccess: "{{name}}: baztertua. Bozkatzaileari jakinarazi zaio.",
                VoterApprovedAlready: "Bozkatzaile honek dagoeneko izena emanda du.",
            },
            export: {
                success: "Eskaeren esportazioa ondo amaitu da",
                error: "Errorea eskaerak esportatzean",
            },
            matrix: {
                noVoterPolicy: {
                    title: "Erregistroko bozkatzaile batek ere bat ez datorrenean",
                    REJECT: "Izen-ematea automatikoki baztertzen da.",
                    PENDING_APPROVAL:
                        "Izen-emateak Onarpenetan itxaroten du pertsona batek erabaki arte, arauek baztertu arren.",
                    unknown:
                        "Izen-emate batek ere ez du oraindik gertaera honen politika adierazi. Izen-emate fluxuaren ezarpenek erabakitzen dute.",
                    source: "Azken izen-emateak adierazi bezala, {{date}}.",
                },
                button: "Onarpen matrizea",
                title: "Onarpen matrizea",
                back: "Onarpenak",
                subtitle:
                    "Arauek erabakitzen dute izen-emate bakoitzarekin zer gertatzen den. Betetzen den lehen arauak erabakitzen du.",
                versionChip: "{{version}}. bertsioa",
                savedBy: "{{user}} erabiltzaileak gordea, {{date}}",
                builtIn: "Arau integratuak, bertsio bat gorde arte erabiltzen dira",
                unsaved: "Gorde gabeko aldaketak",
                viewOnly: "Ikusteko soilik",
                readOnlyTitle: "Arauak ikus ditzakezu, baina ezin dituzu aldatu",
                readOnlyText:
                    "Eskatu approval-matrix-write baimena duen administratzaile bati aldaketak egiteko.",
                loadError: "Ezin izan da onarpen matrizea kargatu.",
                compared: "Zer alderatzen dugun",
                comparedHelp:
                    "Izen-emate bakoitza erregistroan aurkitutako bozkatzailearekin alderatzen da. Izenetan ez dira kontuan hartzen maiuskulak, azentuak eta marratxoak.",
                addCompared: "Alderatu beste datu bat",
                rules: "Arauak",
                rulesHelp:
                    "Arauak goitik behera egiaztatzen dira. Betetzen den lehenak erabakitzen du; bat ere betetzen ez bada, azken araua aplikatzen da.",
                when: "Noiz",
                then: "Orduan",
                otherwise: "Bestela",
                noneApply: "Goiko arauetako bat ere ez da aplikatzen",
                andWord: "eta",
                and: " eta ",
                appliesToExample: "Simulazioan erabakitzen du",
                voterIsTold: "Bozkatzaileari hau esaten zaio: “{{reason}}”.",
                sentence: "Baldintza hauek betetzen direnean: {{when}}; {{outcome}}.",
                sentenceOtherwise: "Goiko arauetako bat ere aplikatzen ez bada, {{outcome}}.",
                sentenceEmpty: "Gehitu baldintza bat arau hau noiz aplikatzen den adierazteko.",
                addRule: "Gehitu araua",
                discard: "Baztertu aldaketak",
                actions: {
                    edit: "Editatu {{number}}. araua",
                    editOtherwise: "Editatu azken araua",
                    moveUp: "Igo {{number}}. araua",
                    moveDown: "Jaitsi {{number}}. araua",
                    delete: "Ezabatu {{number}}. araua",
                },
                saveBar: {
                    title: "Gorde gabeko aldaketak dituzu",
                    fix_one: "Zuzendu arau 1 gorde aurretik",
                    fix_other: "Zuzendu {{count}} arau gorde aurretik",
                    more: "+{{count}} gehiago",
                },
                test: "Probatu adibide bat",
                example: {
                    asRecorded: "izena ematean erregistratu bezala",
                    asEdited: "zure adibidean",
                    policyOverride:
                        "Arauek baztertu zuten; gertaera honen politikak bat datorren bozkatzailerik gabeko izen-emateak pertsona bati bidaltzen dizkio.",
                    stateSample: "Izen-emate eredua",
                    sampleText:
                        "Erregistroko bozkatzaile egiaztatua, oraindik izena eman gabea, alderatutako datu guztiak berdinak dituena.",
                    stateCustom: "Zure adibidea",
                    customText: "Eredutik abiatua.",
                    recorded: "Erregistratutako erabakia",
                    recordedRule: "{{version}}. bertsioko {{number}}. araua · {{decision}}.",
                    recordedLast: "{{version}}. bertsioko azken araua · {{decision}}.",
                    severalApproved: "Erregistroko hainbat bozkatzaile egokitzen ziren.",
                    statusNow: "Orain haren egoera hau da: {{status}}.",
                    noChanges:
                        "Adibide bat probatzeak ez du izen-ematerik aldatzen eta ez du ezer gordetzen.",
                    edit: "Editatu adibidea",
                    editing: "Adibidea editatzen — oraindik aplikatu gabe",
                    editingHelp:
                        "Aldaketek aplikatzen dituzunean bakarrik dute eragina. Ordura arte simulazioak aplikatutako adibidea erabiltzen du pantailako arauekin.",
                    apply: "Aplikatu",
                    notRecorded: "Erregistratu gabe",
                    noLongerOffered: "{{id}} (jada ez da eskaintzen)",
                    simulation: "Uneko simulazioa",
                    rulesOnScreen: "Pantailako arauak",
                    rulesUnsaved: "Pantailako arauak, gorde gabeko aldaketak barne",
                    goToRule: "Joan {{number}}. araura",
                    goToLast: "Joan azken araura",
                    titleEnrollment: "Izen-ematearen simulazioa: {{name}}",
                    titleUnnamed: "Izen-emate baten simulazioa",
                    back: "Itzuli izen-ematera",
                    backLabel: "Itzuli izen-ematera: {{name}}",
                    noChangesEnrollment:
                        "Simulazioak ez du ezer aldatzen izen-emate honetan eta ez du ezer gordetzen.",
                    unreadable:
                        "Ezin da izen-emate honen erregistratutako erabakia irakurri; beraz, simulazioak izen-emate eredua erabiltzen du.",
                    stateRecorded: "Erregistratutako datuak · simulazioan",
                    stateChanged: "Beste datu batzuk · simulazioan",
                    stateUnreadable: "Izen-emate eredua — ez dira bere erregistratutako datuak",
                    changedNote: "Izen-emateak bere erregistratutako datuak gordetzen ditu.",
                    editDetails: "Probatu beste datu batzuk",
                    editingDetails: "Beste datu batzuk probatzen — oraindik ez daude simulazioan",
                    editingDetailsHelp:
                        "Datu hauek ez dute ezer erabakitzen aplikatzen dituzun arte. Ordura arte simulazioak goiko datuak erabiltzen ditu pantailako arauekin.",
                    restore: "Bete erregistratutako datuekin",
                    resetSample: "Bete ereduarekin",
                    decides: "Simulazioan, {{number}}. arauak erabakitzen du.",
                    lastDecides:
                        "Simulazioan ez da araurik egokitzen: azken arauak erabakitzen du.",
                    evaluating: "Simulazioa zein arauk erabakitzen duen kalkulatzen…",
                    stillApplied: "Nabarmendutako arauak simulazioa erabakitzen jarraitzen du.",
                    comparison: {
                        SAME: "Uneko simulazioak erregistratutako erabaki bera ematen du.",
                        DIFFERENT:
                            "Uneko simulazioak erregistratutakoaren desberdina den erabakia ematen du.",
                        EDITED: "Hauek ez dira erregistratutako datuak; beraz, simulazioa ez da erregistratutako erabakiarekin alderatzen.",
                        NOT_RECORDED:
                            "Alderatutako datu bat ez zen erregistratu; beraz, simulazioa ez da erregistratutako erabakiarekin alderatzen.",
                        SEVERAL_VOTERS:
                            "Erregistroko hainbat bozkatzaile alderatu ziren; beraz, simulazioa ez da erregistratutako erabakiarekin alderatzen.",
                        UNKNOWN_VOTERS:
                            "Ez zen erregistratu erregistroko zenbat bozkatzaile alderatu ziren; beraz, simulazioa ez da erregistratutako erabakiarekin alderatzen.",
                    },
                },
                testDetails: "Alderatutako datuak",
                testError: "Ezin izan da simulazioa exekutatu.",
                testInvalid: "Zuzendu arau hauek simulazioa exekutatzeko:",
                ruleError: "{{number}}. araua: {{error}}",
                invariants: {
                    MANUAL_ENTRY_NOT_ACCEPTED:
                        "Eskuz idatzitako identitatea ez da inoiz automatikoki onartzen, beraz hau pertsona bati bidaltzen zaio.",
                    ALREADY_ENROLLED_NOT_ACCEPTED:
                        "Dagoeneko izena emanda duen bozkatzailea ez da inoiz berriro onartzen.",
                    NO_VOTER_NOT_ACCEPTED: "Ez da inor onartzen erregistroan bozkatzailerik gabe.",
                    OTHERWISE_NOT_ACCEPTED: "Azken arauak ez du inoiz onartzen.",
                },
                dialog: {
                    editTitle: "Editatu {{number}}. araua",
                    newTitle: "Arau berria",
                    otherwiseTitle: "Editatu azken araua",
                    summary: "Laburbilduz",
                    whenHelp:
                        "Hauek guztiak bete behar dira. Utzi baldintza bat kanpoan garrantzirik ez duenean.",
                    otherwiseHelp: "Goiko arauetako bat ere aplikatzen ez bada",
                    addCondition: "Gehitu baldintza",
                    remove: "Kendu “{{condition}}”",
                    identity: "Identitatearen egiaztapena",
                    voterFound: "Bozkatzailea erregistroan",
                    alreadyEnrolled: "Dagoeneko izena emanda",
                    validId: "Agiri mota",
                    differing: "Desberdinak diren datuak",
                    decision: "Erabakia",
                    reason: "Bozkatzaileari zer esaten zaion",
                    voterSees: "Bozkatzaileak hau ikusten du",
                    apply: "Aplikatu",
                    close: "Itxi",
                    yes: "Bai",
                    no: "Ez",
                    notReported: "Ez da adierazi",
                },
                identity: {
                    VERIFIED: "Eskaneatutako agiriarekin egiaztatua",
                    MANUAL_ENTRY: "Eskuz idatzia",
                },
                differing: {
                    none: "Bat ere ez",
                    exactly_1: "Zehazki 1",
                    at_most_1: "Gehienez 1",
                    exactly_2: "Zehazki 2",
                    at_most_2: "Gehienez 2",
                    at_least_3: "3 edo gehiago",
                },
                fieldMatch: {
                    MATCHES: "Berdina",
                    DIFFERS: "Desberdina",
                },
                decisions: {
                    ACCEPTED: "Onartu automatikoki",
                    PENDING: "Bidali pertsona bati",
                    REJECTED: "Baztertu",
                },
                outcomeShort: {
                    ACCEPTED: "automatikoki onartu",
                    PENDING: "pertsona bati bidali",
                    REJECTED: "baztertu",
                },
                outcomeHelp: {
                    ACCEPTED: "Bozkatzaileak izena emanda geratzen da, inork begiratu gabe.",
                    PENDING:
                        "Funtzionario batek erabakitzen du, eta bozkatzaileari esaten zaio izen-ematea berrikusten ari direla.",
                    REJECTED: "Bozkatzaileari arrazoia esaten zaio, eta berriro eman dezake izena.",
                },
                outcomeSentence: {
                    ACCEPTED: "izen-ematea automatikoki onartzen da",
                    PENDING: "izen-ematea pertsona bati bidaltzen zaio",
                    REJECTED: "izen-ematea baztertzen da",
                },
                reasons: {
                    NO_VOTER: "Ez dago bat datorren bozkatzailerik",
                    ALREADY_APPROVED: "Dagoeneko onartua",
                    INSUFFICIENT_INFORMATION: "Datuak falta dira",
                    IDENTITY_NOT_VERIFIED: "Identitatea ez dago egiaztatuta",
                    DETAILS_DIFFER: "Datuak ez datoz bat",
                    OTHER: "Bestelakoa",
                },
                voterText: {
                    NO_VOTER:
                        "Ez dugu erregistroan zure datuekin bat datorren bozkatzailerik aurkitu. Egiaztatu zure datuak eta eman izena berriro, edo jarri harremanetan zure hauteskunde-bulegoarekin.",
                    ALREADY_APPROVED:
                        "Dagoeneko izena emanda duzu. Bozketa irekitzen denean saioa hasi ahal izango duzu botoa emateko.",
                    INSUFFICIENT_INFORMATION:
                        "Ezin izan dugu zure izen-ematea egin, zure datu batzuk falta direlako edo ezin direlako irakurri. Eman izena berriro datu osoekin.",
                    IDENTITY_NOT_VERIFIED:
                        "Ezin izan dugu zure identitatea automatikoki egiaztatu, beraz hauteskunde-funtzionario batek berrikusiko du zure izen-ematea.",
                    DETAILS_DIFFER:
                        "Zure datu batzuk ez datoz bat bozkatzaileen erregistroarekin, beraz hauteskunde-funtzionario batek berrikusiko du zure izen-ematea.",
                    OTHER: "Hauteskunde-funtzionario batek idazten du mezu hau erabakitzen duenean.",
                },
                conditions: {
                    any: "Oraindik ez dago baldintzarik",
                    identity: {
                        VERIFIED: "Identitatea eskaneatutako agiriarekin egiaztatuta",
                        MANUAL_ENTRY: "Identitatea eskuz idatzita",
                    },
                    voterFound: {
                        true: "Bozkatzailea erregistroan aurkitu da",
                        false: "Ez da bozkatzailerik aurkitu erregistroan",
                    },
                    alreadyEnrolled: {
                        true: "Dagoeneko izena emanda",
                        false: "Oraindik izena eman gabe",
                    },
                    validId: "Agiria: {{id}}",
                    differing: {
                        none: "Datu guztiak bat datoz",
                        exactly_1: "Zehazki datu 1 desberdina da",
                        at_most_1: "Gehienez datu 1 desberdina da",
                        exactly_2: "Zehazki 2 datu desberdinak dira",
                        at_most_2: "Gehienez 2 datu desberdinak dira",
                        at_least_3: "3 datu edo gehiago desberdinak dira",
                    },
                    field: {
                        MATCHES: "{{field}} bat dator",
                        DIFFERS: "{{field}} desberdina da",
                    },
                },
                errors: {
                    ACCEPTS_MANUAL_ENTRY:
                        "Identitatea eskuz idatzita duten izen-emateak ezin dira automatikoki onartu.",
                    ACCEPTS_ALREADY_ENROLLED:
                        "Dagoeneko izena emanda duen bozkatzailea ezin da berriro onartu.",
                    ACCEPTS_WITHOUT_VOTER:
                        "Izen-emate bat ezin da onartu erregistroan bozkatzailerik gabe.",
                    OTHERWISE_ACCEPTS:
                        "Azken arauak izen-emateak pertsona bati bidali edo baztertu ditzake, baina ez onartu.",
                    MISSING_REASON: "Aukeratu bozkatzaileari zer esaten zaion.",
                    UNEXPECTED_REASON: "Onarpen batek ez du arrazoirik.",
                    REASON_NEEDS_REVIEW:
                        "Arrazoi honek bozkatzaileari esaten dio hauteskunde-funtzionario batek izen-ematea berrikusiko duela; beraz, arauak pertsona bati bidali behar dio.",
                    NO_COMPARED_FIELDS: "Aukeratu gutxienez datu bat erregistroarekin alderatzeko.",
                    DUPLICATE_COMPARED_FIELD: "Alderatutako datu bat errepikatuta dago.",
                    UNKNOWN_FIELD: "Arau batek alderatzen ez den datu bat erabiltzen du.",
                    NO_CONDITIONS:
                        "Gehitu gutxienez baldintza bat. Azken araua bakarrik aplikatzen zaio gainerako guztiari.",
                },
                change: {
                    added: "{{number}}. araua gehitu da",
                    decision: "{{number}}. araua: {{from}} → {{to}}",
                    edited: "{{number}}. araua aldatu da",
                    removed: "Arau bat kendu da ({{text}})",
                    moved: "Arauen ordena aldatu da",
                    otherwise: "Azken araua aldatu da",
                    compared: "Alderatutako datuak aldatu dira",
                },
                save: {
                    button: "Gorde {{version}}. bertsio gisa",
                    title: "{{version}}. bertsio gisa gorde?",
                    body: "Hemendik aurrera izen-emate berriak arau hauekin erabakitzen dira. Dagoeneko erabakitako izen-emateek beren erabakia mantentzen dute.",
                    changes: "Zer aldatu den",
                    log: "Bertsio berria hauteskunde-egunkarian jasotzen da.",
                    confirm: "Gorde {{version}}. bertsioa",
                    success: "{{version}}. bertsio gisa gorde da",
                    error: "Ezin izan da onarpen matrizea gorde",
                },
            },
        },
        monitoring: {
            configuredDashboards: "Aginte-panel konfiguragarriak",
            modeChangeError: "Ezin izan da aginte-panelaren modua aldatu. Saiatu berriro.",
            title: "Monitorizazio-panelak",
            loading: "Monitorizazioa kargatzen",
            unavailableAlert:
                "Ezin izan dira monitorizazio-panelak kargatu; panel estandarra erakusten da.",
            noDashboards: "Gertaera honek ez du monitorizazio-panelik.",
            dashboardFailed: "Ezin izan da monitorizazio-panela kargatu.",
            dashboardInvalid: "Panel hau ezin da erakutsi: {{problem}}",
            retry: "Saiatu berriro",
            errors: {
                busy: "Zerbitzaria lanpetuta dago. Segundo batzuk barru saiatuko da berriro.",
                forbiddenScope:
                    "Ezin duzu eskualde, Post edo herrialde hau ikusi. Aukeratu beste bat.",
                snapshotPruned:
                    "Erakutsitako eguneratzea ez da gehiago gordetzen. Panelak azken eguneratzea erakusten du orain: esportatu berriro hura erabiltzeko.",
                checksUnavailable: "Grafikoen zerbitzua ez dago erabilgarri orain. Saiatu geroago.",
                lockedDown: "Hauteskunde-gertaera blokeatuta dago; beraz, hau ezin da aldatu.",
                notFound: "Panel edo widget hau ez dago konfiguratuta jada. Kargatu berriro orria.",
                badRequest: "Eskaera ez da onartu. Kargatu berriro orria eta saiatu berriro.",
                conflict:
                    "Beste norbaitek aldaketa bat gorde du lehenago. Kargatu berriro eta saiatu berriro.",
                invalid: "Esportazioaren balio batzuk ez dira onartzen.",
                unknown: "Zerbaitek huts egin du. Saiatu geroago.",
            },
            header: {
                dashboard: "Panela",
                updated: "Eguneratua: {{time}} ({{timeZone}})",
                notUpdated: "Oraindik zenbatu gabe",
                refresh: "{{seconds}} s-ro",
                export: "Esportatu",
                helpdesk: "Laguntza-gorabeherak",
                editDashboard: "Editatu panela",
                preset: "Panelen aurrezarpena",
                reload: "Bilatu datu berriak",
            },
            footer: {
                dataThrough: "Datuak {{time}} arte ({{timeZone}})",
            },
            selectors: {
                region: "Eskualdea",
                post: "Postua",
                country: "Herrialdea",
                allRegions: "Eskualde guztiak",
                allPosts: "Postu guztiak",
                allAuthorizedPosts: "Baimendutako postu guztiak",
                allCountries: "Herrialde guztiak",
                authorizedOnly: "{{all}} (baimenduak)",
            },
            widget: {
                menu: "{{widget}} widgetaren ekintzak",
                configure: "Konfiguratu widgeta",
                viewData: "Ikusi datuak",
                export: "Esportatu",
                duplicate: "Bikoiztu",
                loading: "{{widget}} kargatzen",
                missing: "Panelak existitzen ez den widget bat aipatzen du: {{id}}",
                updating: "{{widget}} eguneratzen",
                updatingNote: "Eguneratzen: erakutsitako grafikoa aurrekoa da.",
            },
            frame: {
                title: "{{widget}} grafikoa",
            },
            sources: {
                voter_turnout: "Parte-hartzea",
                test_voting: "Proba-bozketa",
                enrollment_decisions: "Izen-emate erabakiak",
                voting_credentials: "Bozketa-kredentzialak",
                poll_status: "Bozketaren egoera",
                final_testing_lockdown: "Azken probak eta blokeoa",
                counting_transmission: "Zenbaketa eta transmisioa",
                voting_enrollment_activity: "Bozketa eta izen-emate jarduera",
                access_security: "Sarbidea eta segurtasuna",
                attack_detections: "Erasoen detekzioa",
                helpdesk: "Laguntza",
            },
            reasons: {
                CREDENTIAL_ISSUED_EVENT: "kredentzialen igorpena ez da oraindik erregistratzen",
                ATTACK_DETECTION_FEED: "ez dago erasoak detektatzeko iturririk konektatuta",
                HELPDESK_INTEGRATION: "ez dago laguntza-sistemarik konektatuta",
            },
            notices: {
                UNREGISTERED_ATTEMPTS_AT_EVENT_SCOPE_ONLY:
                    "Erregistratu gabeko erabiltzaile-izenen saiakerak ez dira inongo posturenak, eta, beraz, gertaera osorako soilik zenbatzen dira.",
                VOTING_ACTIVITY_UNAVAILABLE_FOR_COUNTRY:
                    englishTranslation.translations.monitoring.notices
                        .VOTING_ACTIVITY_UNAVAILABLE_FOR_COUNTRY,
                VOTING_ACTIVITY_UNAVAILABLE_FOR_REGION:
                    englishTranslation.translations.monitoring.notices
                        .VOTING_ACTIVITY_UNAVAILABLE_FOR_REGION,
                UNREGISTERED_ATTEMPTS_EXCLUDED:
                    "Zifra hauek ez dituzte erregistratu gabeko erabiltzaile-izenen saiakerak barne hartzen; gertaera osorako zenbatzen dira.",
                CREDENTIALS_ISSUED_WHEN_PASSWORD_SET:
                    "Kredentzialak emandakotzat hartzen dira hauteslearen pasahitza ezartzen denean, plataformak ematea erregistratu arte.",
                CONFIG_NEWER_THAN_SNAPSHOT:
                    "Azken ezarpenekin marraztua; zifrak hurrengo zenbaketan zenbatzen dira haiekin.",
                CONFIG_AT_SNAPSHOT_UNAVAILABLE:
                    "Uneko ezarpenekin marraztua: zifrak zenbatzeko erabili ziren ezarpenak ez dira gordetzen.",
                DETECTIONS_BY_SIGN_IN_RULES:
                    "Behin-behineko zifrak: detekzioak saio-hasierako gertaeretatik zenbatzen dira, Step-en arau propioen arabera, erasoak detektatzeko iturri bat konektatu arte.",
                ISSUES_RECORDED_IN_STEP:
                    "Behin-behineko zifrak: Step-en erregistratutako gorabeherak, laguntza-sistema bat konektatu arte.",
            },
            noticeOwners: {
                DETECTIONS_BY_SIGN_IN_RULES:
                    "Behin-behineko zifrak: detekzioak saio-hasierako gertaeretatik zenbatzen dira, Step-en arau propioen arabera, {{owner}} erakundearen erasoak detektatzeko iturria konektatu arte.",
            },
            unavailable: {
                notConnected: "Konektatu gabe · {{reason}}",
                notConnectedHelp: "Ez da ezer erakusten konektatu arte.",
                unknownReason: "datu-iturria ez dago erabilgarri",
                noSnapshot: "Oraindik zenbatu gabe",
                noSnapshotHelp:
                    "Lehen zenbaketa ez da amaitu. Widget hau bere kabuz eguneratzen da.",
                scopePending: "Hautapen hau zenbatzen",
                scopePendingHelp:
                    "Hautapen hau hurrengo pasaldian zenbatzen da, minutu bat inguruan.",
                settingsPending: "Ezarpen berriekin zenbatzen…",
                settingsPendingHelp:
                    "Zifrak gordetako ezarpenekin zenbatzen dira berriro, minutu bat inguruan.",
                renderFailed: "Ezin izan da grafikoa marraztu",
                renderFailedHelp: "Horren ordez, zifrak erakusten dira.",
                invalid: "Widget hau ezin da erakutsi",
                invalidHelp: "Bere konfigurazioak arazo bat du.",
                requestFailed: "Ezin izan da widget hau kargatu",
                requestFailedHelp: "Berriro saiatzen da panela eguneratzean.",
            },
            dataTable: {
                title: "{{widget}} · datuak",
                close: "Itxi",
                empty: "Errenkadarik ez",
                rowsPerPage: "Errenkadak orriko:",
                shownRows: "{{from}}–{{to}} / {{total}}",
                firstPage: "Lehen orria",
                previousPage: "Aurreko orria",
                nextPage: "Hurrengo orria",
                lastPage: "Azken orria",
            },
            columns: {
                numerator: "Zenbakitzailea",
                denominator: "Izendatzailea",
                pct: "Ehunekoa",
                pct_label: "Erakutsitako ehunekoa",
                group: "Taldea",
                group_key: "Taldearen gakoa",
                post: "Postua",
                post_id: "Postuaren IDa",
                region: "Eskualdea",
                country: "Herrialdea",
                reason: "Arrazoia",
                category: "Kategoria",
                state: "Egoera",
                state_label: "Erakutsitako egoera",
                bucket_start: "Aldiaren hasiera",
                bucket_label: "Aldia",
                bucket_utc: "Aldiaren hasiera (UTC)",
                measure: "Neurria",
                label: "Etiketa",
                value: "Balioa",
            },
            measures: {
                registered: "Erroldatuak",
                pre_enrolled: "Aurrez izena emandakoak",
                credentials_issued: "Emandako kredentzialak",
                test_voted: "Probako botoak",
                voted: "Bozkatu dute",
                voted_pre_enrolled: "Aurrez izena emanda bozkatu dute",
                applications: "Eskaerak",
                pending: "Zain",
                approved: "Onartuak",
                disapproved: "Ukatuak",
                posts: "Postuak",
                initialized: "Hasieratuak",
                opened: "Irekiak",
                paused: "Etenda",
                closed: "Itxiak",
                tested: "Probatuak",
                locked_down: "Blokeatuak",
                tallied: "Zenbatuak",
                transmitted: "Bidaliak",
                transmission_failed: "Bidalketak huts egin du",
                logins: "Saio-hasierak",
                login_failures: "Huts egindako saio-hasierak",
                login_failures_valid_user: "Hutsak, baliozko erabiltzailea",
                login_failures_unregistered: "Hutsak, erregistratu gabeko erabiltzailea",
                password_resets: "Pasahitz-berrezarpenak",
                password_reset_requests: "Pasahitza berrezartzeko eskaerak",
                detections: "Detekzioak",
                issues: "Gorabeherak",
                pending_issues: "Zain dauden gorabeherak",
            },
            export: {
                title: "Esportatu monitorizazio-datuak",
                format: "Formatua",
                csv: "CSV",
                sql: "SQL",
                from: "Noiztik",
                to: "Noiz arte",
                timeZoneHelp:
                    "Orduak {{timeZone}} ordu-eremuan daude. Guztizkoak, egoerak eta taldeak erakutsitako eguneratzekoak dira; jarduera-serieen errenkadak soilik mugatzen dira tartera, hasiera-ordutik amaiera-ordura arte, hura barne hartu gabe.",
                cancel: "Utzi",
                export: "Esportatu",
                invalidRange: "Amaierak hasiera baino geroagokoa izan behar du.",
                problems: {
                    unknownSelector:
                        "{{widget}} widgetak ez du jada «{{selector}}» aukera. Kargatu berriro panela eta esportatu berriro.",
                    unknownOption:
                        "{{widget}} widgetean «{{selector}}» aukerarako hautatutako balioa ez dago jada eskuragarri. Hautatu berriro eta esportatu.",
                },
            },
            helpdesk: {
                title: "Laguntza-gorabeherak",
                close: "Itxi",
                saved: "Gordeta. Panelaren zifrak hurrengo zenbaketan eguneratuko dira, gehienez {{seconds}} segundoko epean.",
                timeZone: "Orduak {{timeZone}} ordu-eremuan daude.",
                invalid: "Gorabeheraren balio batzuk ez dira onartzen.",
                log: {
                    title: "Gorabehera erregistratu",
                    post: "Postua",
                    region: "Eskualdea",
                    none: "Zehaztu gabe",
                    category: "Kategoria",
                    categoryHelp: "Derrigorrezkoa, gehienez {{max}} karaktere.",
                    reference: "Erreferentzia",
                    referenceHelp:
                        "Gorabeheraren erreferentzia laguntza-sistema batean, baldin badu.",
                    status: "Egoera",
                    submit: "Gorabehera erregistratu",
                },
                list: {
                    title: "Gorabeherak",
                    filter: "Erakutsi",
                    ALL: "Guztiak",
                    PENDING: "Egiteke",
                    RESOLVED: "Konponduak",
                    empty: "Ez dago erakusteko gorabeherarik.",
                    loading: "Gorabeherak kargatzen",
                    failed: "Ezin izan dira gorabeherak kargatu.",
                },
                columns: {
                    reference: "Erreferentzia",
                    post: "Postua",
                    region: "Eskualdea",
                    category: "Kategoria",
                    status: "Egoera",
                    reported: "Jakinarazia",
                    resolved: "Konpondua",
                    actions: "Ekintzak",
                },
                status: {
                    OPEN: "Irekita",
                    IN_PROGRESS: "Martxan",
                    RESOLVED: "Konponduta",
                },
                actions: {
                    markInProgress: "Markatu martxan",
                    markResolved: "Markatu konponduta",
                    reopen: "Berrireki",
                },
            },
            editor: {
                scopeSelector: {
                    region: "Eskualdea",
                    post: "Postua",
                    country: "Herrialdea",
                },
                sources: {
                    voter_turnout: "Hautesleen partaidetza",
                    test_voting: "Proba-bozketa",
                    enrollment_decisions: "Izen-emateen erabakiak",
                    voting_credentials: "Bozketa-kredentzialak",
                    poll_status: "Bozketaren egoera",
                    final_testing_lockdown: "Azken probak eta blokeoa",
                    counting_transmission: "Zenbaketa eta transmisioa",
                    voting_enrollment_activity: "Bozketa- eta izen-emate jarduera",
                    access_security: "Sarbidea eta segurtasuna",
                    attack_detections: "Erasoen detekzioak",
                    helpdesk: "Laguntza-zerbitzua",
                },
                templates: {
                    summary: "Laburpena",
                    by_group: "Taldeka",
                    by_post: "Postuka",
                    timeseries: "Denboran zehar",
                    by_measure: "Neurrika",
                },
                yaml: {
                    label: "YAML",
                    readOnly:
                        "YAMLak sintaxi-errore bat du. Zuzendu YAML fitxan, berriro formularioak erabiltzeko.",
                },
                diagnostics: {
                    title: "Egiaztapenak",
                    none: "Ez da arazorik aurkitu",
                    localUnavailable:
                        "Nabigatzailean egiten diren egiaztapenak ez daude erabilgarri; arazoak aurrebistaren edo Balidatu-ren ondoren agertzen dira.",
                    line: "{{line}}. lerroa",
                    engineCode: "dbt Charts {{code}}",
                    severity: {
                        ERROR: "Errorea",
                        WARNING: "Abisua",
                    },
                    origin: {
                        SYNTAX: "YAML sintaxia",
                        LOCAL: "Nabigatzailearen egiaztapena",
                        SERVER: "Zerbitzariaren egiaztapena",
                    },
                },
                footer: {
                    preview: "Aurrebista",
                    valid: "Baliozkoa",
                    errors_one: "{{count}} errore",
                    errors_other: "{{count}} errore",
                    noWarnings: "grafiko-abisurik ez",
                    warnings_one: "{{count}} grafiko-abisu",
                    warnings_other: "{{count}} grafiko-abisu",
                    rendering: "Sortzen…",
                    previewFailed: "aurrebistak huts egin du",
                    renderedIn: "{{ms}} ms-tan sortua",
                    revision: "{{revision}}. berrikuspena",
                    savedBy: "{{user}} erabiltzaileak gorde du {{date}}",
                    unknownUser: "administratzaile bat",
                    notSaved: "oraindik gorde gabe",
                    unsaved: "gorde gabeko aldaketak",
                    cancel: "Utzi",
                    validate: "Balidatu",
                },
                preview: {
                    title: "Aurrebista",
                    empty: "Aurrebista YAMLa baliozkoa denean agertzen da.",
                    failed: "Ezin izan da aurrebista sortu: {{reason}}",
                    notConnectedTail: "Ez da ezer erakusten konektatu arte.",
                    queryResult: "Kontsultaren emaitza · lehen errenkadak",
                    noRows: "Kontsultak ez du errenkadarik itzuli.",
                    state: {
                        RENDERED: "Sortua",
                        NOT_CONNECTED: "Konektatu gabe",
                        NO_SNAPSHOT: "Oraindik daturik ez",
                        SCOPE_PENDING: "Eremu hau zenbatzen ari da",
                        RENDER_FAILED: "Ezin izan da grafikoa marraztu",
                        INVALID: "Konfigurazioa ez da baliozkoa",
                    },
                },
                configureWidget: {
                    title: "Konfiguratu widgeta",
                    tabs: {
                        dataQuery: "Datuak eta kontsulta",
                        selectors: "Hautatzaileak",
                        yaml: "YAML",
                        preview: "Aurrebista",
                    },
                    save: "Gorde widgeta",
                    loading: "Widgeta kargatzen…",
                    loadFailed: "Ezin izan da widgeta kargatu: {{reason}}",
                    saved: "Widgeta {{revision}}. berrikuspen gisa gorde da",
                    refused: "Widgeta ez da gorde: zuzendu zerrendatutako arazoak.",
                    validated: "Widgeta baliozkoa da.",
                    invalid: "Widgetak arazoak ditu: ikusi egiaztapenak.",
                    requestFailed: "Eskaerak huts egin du: {{reason}}",
                    discardTitle: "Aldaketak baztertu?",
                    discardBody: "Widget honetan egindako aldaketak ez dira gorde.",
                    discard: "Baztertu",
                    keepEditing: "Jarraitu editatzen",
                },
                dataQuery: {
                    title: "Izenburua",
                    source: "Datu-iturria",
                    template: "Kontsulta",
                    measures: "Neurriak",
                    ratio: "Zenbakitzailea / izendatzailea",
                    numerator: "Zenbakitzailea",
                    denominator: "Izendatzailea",
                    groupBy: "Multzokatu honen arabera",
                    sort: "Ordenatu",
                    sortOrder: "Ordena",
                    templateOrder: "Kontsultaren ordena propioa",
                    sortBy: {
                        label: "Etiketa",
                        value: "Balioa",
                        ratio: "Erratioa",
                    },
                    order: {
                        asc: "Gorantz",
                        desc: "Beherantz",
                    },
                    limit: "Errenkadak",
                    noLimit: "Guztiak",
                    none: "Bat ere ez",
                    fromSelector: "Hautatzailetik: {{name}}",
                    follow: "Jarraitu panelaren hautatzaileei",
                    followHelp: "Markatu gabeko hautatzaile batek ez du widget hau murrizten.",
                    manyQueries: "Widget honek hainbat kontsulta ditu; editatu itzazu YAML fitxan.",
                    notConnected: "Konektatu gabe · {{reason}}",
                    sourceHelp: {
                        DISTINCT_VOTERS:
                            "Hautesle desberdinak zenbatzen ditu; zenbaketa-arauak datu-iturriak finkatzen ditu.",
                        DISTINCT_PRE_ENROLLED_VOTERS:
                            "Aurrez izena emandako hautesle desberdinak zenbatzen ditu; zenbaketa-arauak datu-iturriak finkatzen ditu.",
                        LATEST_DECISION_PER_VOTER:
                            "Hautesleko azken erabakia zenbatzen du; zenbaketa-arauak datu-iturriak finkatzen ditu.",
                        APPROVED_VOTERS:
                            "Onartutako hautesleak zenbatzen ditu; zenbaketa-arauak datu-iturriak finkatzen ditu.",
                        POSTS_IN_SCOPE:
                            "Eremuko postuak zenbatzen ditu; zenbaketa-arauak datu-iturriak finkatzen ditu.",
                        FIRST_EVENT_PER_VOTER:
                            "Hautesle bakoitzaren lehen boto edo onarpen baliozkoa zenbatzen du; zenbaketa-arauak datu-iturriak finkatzen ditu.",
                        ATTEMPTS:
                            "Saiakerak zenbatzen ditu, ez pertsonak; zenbaketa-arauak datu-iturriak finkatzen ditu.",
                        DETECTIONS:
                            "Detekzioak zenbatzen ditu; zenbaketa-arauak datu-iturriak finkatzen ditu.",
                        REPORTED_ISSUES:
                            "Jakinarazitako arazoak zenbatzen ditu; zenbaketa-arauak datu-iturriak finkatzen ditu.",
                        default: "Zenbaketa-arauak datu-iturriak finkatzen ditu.",
                    },
                },
                selectors: {
                    help: "Hautatzaileak widgetaren goiburuan agertzen dira. Haien balioek kontsulta elikatzen dute; panelaren hautatzaileak (Eskualdea, Postua, Herrialdea) widget guztiei aplikatzen zaizkie.",
                    name: "Izena",
                    label: "Etiketa",
                    control: "Kontrola",
                    controls: {
                        dropdown: "Goitibeherakoa",
                        toggle: "Etengailua",
                    },
                    default: "Lehenetsia",
                    optionValue: "Balioa",
                    optionLabel: "Aukeraren etiketa",
                    addOption: "Gehitu aukera",
                    addSelector: "Gehitu hautatzailea",
                    removeOption: "Kendu {{option}} aukera",
                    removeSelector: "Kendu {{name}} hautatzailea",
                    moveUp: "Igo {{name}}",
                    moveDown: "Jaitsi {{name}}",
                    dynamic: "Aukerak datuetatik datoz ({{source}}).",
                    none: "Widget honek ez du hautatzailerik.",
                    newLabel: "Hautatzaile berria",
                    newOption: "Aukera berria",
                    shownWhen: "{{selector}} hau denean erakusten da: {{values}}",
                },
                conflict: {
                    title: "Norbaitek lehenago gorde du",
                    body: "{{user}} erabiltzaileak {{revision}}. berrikuspena gorde du ({{date}}) zu editatzen ari zinen bitartean.",
                    bodyShort:
                        "{{revision}}. berrikuspena gorde da zu editatzen ari zinen bitartean.",
                    saved: "Gordetako berrikuspena",
                    mine: "Nire aldaketak",
                    reload: "Birkargatu",
                    copy: "Kopiatu nire YAMLa",
                    copied: "Zure YAMLa arbelean dago.",
                    copyFailed: "Arbela ez dago erabilgarri; hautatu YAMLa eta kopiatu eskuz.",
                    keepEditing: "Jarraitu editatzen",
                    removed:
                        "Dokumentua ezabatu egin da zu editatzen ari zinen bitartean. Jarraitu editatzen berriro gordetzeko.",
                },
                dashboard: {
                    editing: "Panela editatzen",
                    title: "Izenburua",
                    selectors: "Panelaren hautatzaileak",
                    theme: "Gaia",
                    editTheme: "Editatu gaia",
                    addWidget: "Gehitu widgeta",
                    cancel: "Utzi",
                    save: "Gorde panela",
                    width: "Zabalera",
                    widthValue: "{{n}} / 12",
                    moveUp: "Igo",
                    moveDown: "Jaitsi",
                    remove: "Kendu",
                    duplicate: "Bikoiztu",
                    configure: "Konfiguratu widgeta",
                    empty: "Panel honek ez du widgetik oraindik.",
                    saved: "Panela {{revision}}. berrikuspen gisa gorde da",
                    refused: "Panela ez da gorde: zuzendu zerrendatutako arazoak.",
                    requestFailed: "Eskaerak huts egin du: {{reason}}",
                    dragHandle: "Arrastatu {{title}} berrantolatzeko",
                    widgets: "Widgetak",
                    duplicated: "{{id}} gisa bikoiztu da",
                    resetToPreset: "Berrezarri aurrezarpenera",
                    actions: "{{title}} elementuaren ekintzak",
                    discardBody: "Panel honetan egindako aldaketak ez dira gorde.",
                    duplicateInvalid: "Kopia ez da gorde: {{problem}}",
                    layoutMalformed:
                        "Diseinuko elementu batzuk ez dira zabalera duen widget bat. Konpondu YAML fitxan widgetak berrantolatzeko.",
                },
                catalog: {
                    title: "Gehitu widgeta",
                    search: "Bilatu widgetak, datu-iturriak edo eskakizunak",
                    add: "Gehitu",
                    empty: "Ez dago widget egokirik.",
                    onDashboard: "Panel honetan",
                    close: "Itxi",
                },
                theme: {
                    title: "Panelaren gaia",
                    subtitle: "dbt Charts estiloa, panel honetako widget guztiei aplikatua",
                    appliesTo_one: "{{count}} widgeti aplikatzen zaio",
                    appliesTo_other: "{{count}} widgeti aplikatzen zaie",
                    apply: "Aplikatu gaia",
                    saved: "Gaia {{revision}}. berrikuspen gisa gorde da",
                    discardBody: "Gai honetan egindako aldaketak ez dira gorde.",
                },
                reset: {
                    title: "Berrezarri aurrezarpenera",
                    body: "Ekitaldi honetako panel, widget eta gai guztiak aurrezarpenekoekin ordezkatzen dira. Uneko konfigurazioak historian jarraitzen du.",
                    preset: "Aurrezarpena",
                    confirm: "Berrezarri",
                    cancel: "Utzi",
                    done: "Ekitaldiak orain {{title}} erabiltzen du.",
                    failed: "Berrezarpenak huts egin du: {{reason}}",
                    noPresets: "Ez dago aurrezarpenik erabilgarri.",
                    loading: "Aurrezarpenak kargatzen…",
                },
                lockedDown:
                    "Ekitaldia blokeatuta dago; haren monitorizazio-konfigurazioa ezin da aldatu.",
                document: {
                    loadFailed: "Ezin izan da dokumentua kargatu: {{reason}}",
                    refused: "Ez da gorde: konpondu zerrendako arazoak.",
                    validated: "Dokumentua baliozkoa da.",
                    invalid: "Dokumentuak arazoak ditu: ikusi egiaztapenak.",
                    requestFailed: "Eskaerak huts egin du: {{reason}}",
                    savedWithWarnings_one: "Ohar {{count}}: ikusi egiaztapenak.",
                    savedWithWarnings_other: "{{count}} ohar: ikusi egiaztapenak.",
                },
                errors: {
                    checksUnavailable:
                        "Grafikoen motorrak ezin izan du aldaketa egiaztatu, eta ez da gorde. Saiatu berriro une batean.",
                    busy: "Gertaera honen beste aldaketa batzuk gordetzen ari dira. Saiatu berriro une batean.",
                    lockedDown:
                        "Gertaera blokeatuta dago; bere monitorizazio-konfigurazioa ezin da aldatu.",
                    forbiddenScope:
                        "Ezin dituzu ikusi aukeratutako eskualdeko, postuko edo herrialdeko zifrak.",
                    badRequest:
                        "Editoreak zerbitzariak irakurri ezin duen eskaera bat bidali du. Kargatu berriro orria eta saiatu berriro.",
                },
                duplicate: {
                    copyTitle: "{{title}} (kopia)",
                    done: "{{id}} gehitu da panelera, widgetaren kopia bat.",
                    failed: "Ezin izan da widgeta bikoiztu: {{reason}}",
                    notPlaced:
                        "{{id}} kopia gorde da, baina panelak ez du hartu ({{reason}}). Gehitu Editatu panela erabiliz.",
                },
            },
        },
        monitoringDashboardScreen: {
            voters: {
                title: "Bozkatzaileak",
                enrolledOverseasVoters: "Matrikulatutako Atzerriko Bozkatzaileak",
                approvalStatus: "Onespen Egoera: Onartutako/Baztertutako Bozkatzaileak",
                manuallyApproval: "Eskuz Onartutako/Baztertutako Bozkatzaileak",
                automaticallyApproval: "Automatikoki Onartutako/Baztertutako Bozkatzaileak",
                authenticatedVoters: "Autentifikatutako Bozkatzaileak",
                invalidUserErrors: "Erabiltzaile Baliogabe Erroreak:",
                invalidPasswordErrors: "Pasahitz Baliogabe Erroreak:",
            },
            polls: {
                title: "Inkestak",
                initializedSystems: "Sistema Hasieratuak dituzten Postuak",
                votingOpened: "Lineko Bozketa Irekia duten Postuak",
                votingClosed: "Bozketa Kanal biak Itxita dituzten Postuak",
                votingStarted: "Bozketa Hasita duten Postuak",
                voterTurnout: "Bozkatzaileen Parte-hartzea",
            },
            tally: {
                title: "Zenbaketa",
                activeVotesCounting: "Boto Zenbaketa Aktiboa duten Postuak",
                generatedERs: "ERak Sortuta dituzten Postuak",
                transmittedResults: "Emaitzak Transmitituta dituzten Postuak",
            },
            testing: {
                title: "Probak",
                testElectionVoterCount: "Proba Hauteskunde Bozkatzaile Kopurua",
            },
        },
        certificateAuthorities: {
            title: "Ziurtagiriak",
            subtitle:
                "Hauteskunde-ekitaldi honetarako fidagarriak diren ziurtagiri-agintariak (CA). Inportatutako CA-k bozkatzaileen ziurtagiriak egiaztatzeko erabiltzen dira.",
            importButton: "Ziurtagiriak inportatu",
            type: {
                root: "Erroa",
                intermediate: "Tartekoa",
            },
            expiry: {
                expired: "Iraungita",
                expiringSoon: "Laster iraungiko da",
                valid: "Baliozkoa",
            },
            columns: {
                commonName: "Izen arrunta",
                type: "Mota",
                issuerCn: "Eragilearen CN",
                notBefore: "Baliozko hasieratik",
                notAfter: "Iraungitzen da",
                fingerprint: "SHA256 Hatz-marka",
            },
            importDialog: {
                title: "Ziurtagiri-agintaritzak inportatu",
                subtitle: "PEM fitxategi batetik CA ziurtagiri bat edo gehiago inportatu",
                description:
                    "Hautatu ziurtagiri bat edo gehiago dituen PEM fitxategia. Multzoak onartzen dira — ziurtagiri bakoitza banaka inportatzen da.",
                selectFile: "PEM fitxategia hautatu",
                fileLoaded: "Fitxategia kargatuta ({{bytes}} byte)",
                importButton: "Inportatu",
            },
            notify: {
                importSuccess: "{{inserted}} ziurtagiri inportatuta.",
                importSkipped: "{{count}} saltatu (dagoeneko badaude).",
                importErrors: "Inportazio arazoak: {{errors}}",
                importError: "Inportazioa huts egin du: {{error}}",
                deleteSuccess: "Ziurtagiria ezabatuta.",
                deleteError: "Errorea ziurtagiria ezabatzean.",
                exportSuccess: "Ziurtagiri(ak) arrakastaz esportatu da(dira).",
                exportError: "Errorea ziurtagiriak esportatzean.",
            },
            exportDialog: {
                title: "Ziurtagiri-agintaritzak esportatu",
                description: "{{amount}} ziurtagiri esportatuko duzu.",
                all: "guztiak",
            },
            deleteDialog: {
                description: "Ziur zaude {{count}} ziurtagiri(ak) ezabatu nahi dituzula?",
            },
            emptyHeader:
                "Ez da ziurtagiri-agintaritzarik inportatu hauteskunde-ekitaldi honetarako.",
            fileReadError: "Fitxategia irakurtzean huts egin du.",
            viewDialog: {
                title: "Ziurtagiri-agintaritzaren xehetasunak",
                subject: "Gaia",
                issuer: "Eragilea",
                serialNumber: "Serie-zenbakia",
                pemContent: "PEM edukia",
            },
            confirmDelete: "Ziurtagiri-agintaritza ezabatu",
            confirmDeleteDescription:
                'Ziur al zaude "{{name}}" ziurtagiria (hatz-marka: {{fingerprint}}) ezabatu nahi duzula?',
        },
        signing: {
            localSetup: {
                continue: "Jarraitu saioa hasten",
                register: "Erregistratu nire sinadura-gakoa",
                phase: {
                    "setup-available":
                        "Konfiguratu postu honetako sinadura-gakoa. Lehenik, egiaztatu bigarren faktorea.",
                    "waiting-for-setup-gold":
                        "Jarraitu saioa hasten konfigurazio honetarako zure identitatea egiaztatzeko.",
                    "setup-confirmation-required":
                        "Identitatea egiaztatuta. Hautatu Erregistratu nire sinadura-gakoa postu honetako gakoa sortzeko.",
                    "setup-retry-available":
                        "Gailuak ez du oraindik eskaera hartu. Eskaera bera berriro bidal dezakezu.",
                    "setup-pending":
                        "Konfigurazioa zain dago. Onartu aurretik sinadura-gakoa eta erregistratutako langile-ziurtagiria behar dituzu.",
                    "setup-recovery-required":
                        "Administratzaile batek konfigurazioa berrikusi behar du. Ez da onarpenik erregistratu.",
                },
            },
            serverHeld: englishTranslation.translations.signing.serverHeld,
            operational: englishTranslation.translations.signing.operational,
            terms: {
                post: "Postu",
                posts: "Postuak",
            },
            tab: {
                title: "Sinadurak",
                intro: "Ekintza babestuak behar adina pertsona baimendunek beren ziurtagiri digitalekin sinatu ondoren bakarrik exekutatzen dira. Sinadura bakoitza jaulkitzaile fidagarrien aurka egiaztatzen da eta erregistroan jasotzen da.",
                hsmIntro:
                    "Baimendutako pertsonek ekintza babestuak onartzen dituzte. Onarpen bakoitza hauteskunde-erregistroan jasotzen da.",
                protectedActions: "Ekintza babestuak",
                certificates: "Ziurtagiriak",
                requests: "Eskaerak",
            },
            loadError:
                "Ezin izan da sinadura-ezarpenak kargatu. Kargatu berriro orria berriro saiatzeko.",
            errors: {
                automatedCeremonies:
                    "Ekitaldi honek gakoen zeremonia automatikoak erabiltzen ditu. Zaindariek ez dituzte urrats hauek egiten; beraz, ezin dira haien sinadurak eskatu. Zaindarien sinadurak eskatzeko, erabili eskuzko gakoen zeremoniak.",
                forbidden: "Ez duzu aldaketa hau egiteko baimenik.",
                invalid: "Zerbitzariak balio hauek baztertu ditu. Egiaztatu eta saiatu berriro.",
                conflict:
                    "Beste norbaitek aldatu du bitartean. Kargatu berriro orria eta saiatu berriro.",
                lockedDown:
                    "Hauteskunde-ekitaldia blokeatuta dago: sinadura-arauak konfigurazio-bertsio berri baten bidez bakarrik aldatzen dira.",
                notFound: "Jada ez dago. Kargatu berriro orria.",
            },
            readOnly: {
                chip: "Irakurtzeko soilik",
                rules: "Irakurtzeko soilik. Sinadura-arauak aldatzeko «Sinadurak: editatu ekintza babestuak» baimena behar da.",
                whoCanSign:
                    "Erabiltzaileak eta Rolak atalean «Sinatu: {{action}}» baimena duten rolak. Horiek aldatzeko rolak editatzeko baimena behar da.",
            },
            groups: {
                "voting": "Bozketa",
                "results-and-reports": "Emaitzak eta txostenak",
                "enrollment": "Izen-ematea",
                "configuration-and-keys": "Konfigurazioa eta giltzak",
            },
            actions: {
                "initialize-voting": {
                    label: "Bozketa hasieratu",
                    short: "Hasieratzea",
                    permissionName: "bozketa hasieratu",
                    object: "bozketaren hasieratzea",
                    appliesTo: "$t(signing.terms.post) bakoitza",
                    description:
                        "Argitaratu atalean hasten da. $t(signing.terms.post)a hasieratzen du eta haren Hasieratze Txostena sortzen du.",
                },
                "open-voting": {
                    label: "Bozketa ireki",
                    short: "Irekiera",
                    permissionName: "bozketa ireki",
                    object: "bozketaren irekiera",
                    appliesTo: "$t(signing.terms.post) bakoitza",
                    description:
                        "Argitaratu atalean hasten da, Hasi Bozketa botoiarekin. Bozketa irekitzen du $t(signing.terms.post)an; hauteskunde-gertaera osorako hasita, gertaera eta eskaerak zerrendatzen dituen $t(signing.terms.posts) irekitzen ditu.",
                },
                "close-voting": {
                    label: "Bozketa itxi",
                    short: "Itxiera",
                    permissionName: "bozketa itxi",
                    object: "bozketaren itxiera",
                    appliesTo: "$t(signing.terms.post) bakoitza",
                    description:
                        "Argitaratu atalean hasten da, Gelditu Bozketa botoiarekin. Bozketa ixten du $t(signing.terms.post)an; itxierako sinadurak haren aktan gordetzen dira.",
                    descriptionSealed:
                        "Argitaratu atalean hasten da, Gelditu Bozketa botoiarekin. Bozketa ixten du $t(signing.terms.post)an. Kanal guztiak itxita daudenean, haren hautetsontziak zigilatzen dira, grazia-epearen ondoren, baldin badago: ezin da botorik gehitu, aldatu edo ezabatu, eta bozketa ezin da berriro hasi. Itxierako sinadurak haren aktan gordetzen dira.",
                },
                "generate-election-returns": {
                    label: "Hauteskunde-aktak sortu",
                    short: "Hauteskunde-aktak",
                    permissionName: "hauteskunde-aktak sortu",
                    object: "hauteskunde-aktak",
                    appliesTo: "$t(signing.terms.post) eta herrialde bakoitza",
                    description:
                        "Zenbaketak hasten du, eskaera bat $t(signing.terms.post) eta herrialde bakoitzeko. Sinatutako hauteskunde-aktak askatzen ditu inprimatzeko eta transmititzeko.",
                },
                "generate-reports": {
                    label: "Beste hauteskunde-txosten batzuk sortu",
                    short: "Txostena",
                    permissionName: "beste hauteskunde-txosten batzuk sortu",
                    object: "txostena",
                    appliesTo: "$t(signing.terms.post) bakoitza",
                    description:
                        "Zenbaketak hasten du Hasieratze Txostenerako, eta Txostenak atalak parte-hartze txostenerako. Sinatutako txostena askatzen du.",
                },
                "generate-vvpat": {
                    label: "VVPAT sortu",
                    short: "VVPAT",
                    permissionName: "VVPAT sortu",
                    object: "VVPAT",
                    appliesTo: "Hauteskunde-gertaera bakoitza",
                    description:
                        "Emaitzak > Ekintzak > Deskargatu VVPAT atalean hasten da. VVPAT sortzen du (paperezko egiaztagiri bat buletin bakoitzeko) deskargatzeko.",
                },
                "transmit-results": {
                    label: "Emaitzak transmititu",
                    short: "Transmisioa",
                    permissionName: "emaitzak transmititu",
                    object: "emaitza-paketea",
                    appliesTo: "$t(signing.terms.post) eta herrialde bakoitza",
                    description:
                        "Zenbaketa atalean hasten da, Transmisioa urratsean. Sinatutako emaitza-paketea sortzen du bere helburuetarako; sinadurek haren sinadura-zerrenda betetzen dute.",
                },
                "approve-voter": {
                    label: "Inskripzio-eskaera bat onartu edo baztertu",
                    short: "Inskripzioaren onarpena",
                    permissionName: "inskripzio-eskaera bat onartu",
                    object: "inskripzioaren onarpena",
                    appliesTo: "Hauteslearen $t(signing.terms.post)a",
                    description:
                        "Onarpenak fitxan, eskaera onartu eta hauteslearen kredentzialak ematen dira, edo baztertu eta eskatzaileari jakinarazten zaio.",
                },
                "authorize-manual-verification": {
                    label: "Identitatea eskuz egiaztatzea baimendu",
                    short: "Identitatearen eskuzko egiaztapena",
                    permissionName: "identitatea eskuz egiaztatzea baimendu",
                    object: "identitatearen eskuzko egiaztapena",
                    appliesTo: "Hauteslearen $t(signing.terms.post)a",
                    description:
                        "Hautesleen zerrendan, egiaztapen-esteka duen dokumentu bat ematea baimentzen du. Ez du inskripzio-eskaerarik onartzen.",
                },
                "change-signing-rules": {
                    label: "Ekintza babestuen ezarpenak aldatu",
                    short: "Ekintza babestuen ezarpenak",
                    permissionName: "ekintza babestuen ezarpenak aldatu",
                    object: "ezarpen-aldaketa",
                    appliesTo: "Hauteskunde-gertaera",
                    description:
                        "Sinadurak > Ekintza babestuak atalean hasten da. Sinatutako arau-aldaketa behin aplikatzen du; beti behar du sinadura bat gutxienez.",
                },
                "approve-configuration": {
                    label: "Konfigurazio-bertsio bat onartu",
                    short: "Konfigurazio-bertsioa",
                    permissionName: "konfigurazio-bertsio bat onartu",
                    object: "konfigurazio-bertsioa",
                    appliesTo: "Hauteskunde-ekitaldia",
                    description:
                        "Argitaratu atalean hasten da. Konfigurazio-bertsioa argitaratzen du.",
                },
                "publish-design": {
                    label: "Argitaratu onartutako diseinua (ez da bozkatzeko)",
                    short: "Diseinuaren argitalpena",
                    permissionName: "onartutako diseinua argitaratu",
                    object: "diseinuaren argitalpena",
                    appliesTo: "Hauteskunde-gertaera edo Postu bat",
                    description:
                        "Argitaratu atalean hasten da gakoen zeremoniaren aurretik. Onartutako diseinua erregistratzen du; hautesleek ezin dute jaso, eta ezin da ezer eman, ireki edo zenbatu gako egiaztatuekin argitaratu arte.",
                },
                "key-ceremony": {
                    label: "Giltza-zati bat berretsi (giltzen zeremonia)",
                    short: "Giltza-zatia",
                    permissionName: "giltza-zati bat berretsi",
                    object: "giltza-zatia",
                    appliesTo: "Fideikomisario bakoitza",
                    description:
                        "Fideikomisario bakoitzak hasten du Giltzak atalean. Fideikomisarioaren sinadura zeremonian eta iragarki-taulan jasotzen du.",
                },
                "tally-key": {
                    label: "Giltza-zati bat eman (zenbaketa)",
                    short: "Giltza-zatiaren ekarpena",
                    permissionName: "giltza-zati bat eman",
                    object: "giltza-zatiaren ekarpena",
                    appliesTo: "Fideikomisario bakoitza",
                    description:
                        "Fideikomisario bakoitzak hasten du Zenbaketa atalean. Fideikomisarioaren ekarpena jasotzen du.",
                },
            },
            protectedActions: {
                intro: "Sinadura bakoitza sinatzailearen segurtasun-tokeneko ziurtagiri digitalarekin egiten da.",
                hsmIntro:
                    "Ikusi nork onar dezakeen ekintza bakoitza eta zenbat onarpen behar diren.",
                columns: {
                    action: "Ekintza",
                    appliesTo: "Honi aplikatzen zaio",
                    whoCanSign: "Nork sina dezakeen",
                    signaturesNeeded: "Behar diren sinadurak",
                    requestExpires: "Eskaeraren iraungitzea",
                    waiting: "Zain",
                },
                off: "Desaktibatuta",
                eachTrustee: "Fideikomisario bakoitza",
                footerVersion:
                    "Sinadura-arauak ekitaldi honen {{version}} konfigurazio-bertsioaren parte dira.",
                footerFirstVersion:
                    "Sinadura-arauak gertaera honen lehen konfigurazio-bertsioaren parte izango dira argitaratzen denean.",
                footerChanged: "Azken aldaketa: {{date}}.",
                footerChangedBy: "Azken aldaketa: {{date}}, {{name}}(e)k egina.",
                lockedDown:
                    "Hauteskunde-ekitaldia blokeatuta dago: haren sinadura-arauak bere konfigurazio-bertsioaren parte dira, beraz konfigurazio-bertsio berri baten bidez bakarrik aldatzen dira.",
                edit: "Editatu: {{action}}",
                view: "Ikusi: {{action}}",
                waitingCount_one: "{{count}} eskaera zain",
                waitingCount_other: "{{count}} eskaera zain",
                capacityError:
                    "Ezin izan da kargatu nork sina dezakeen; beraz, sinadura kopurua ezin da egiaztatu $t(signing.terms.posts) kontuan hartuta.",
            },
            expiry: {
                "30": "30 minutu",
                "60": "Ordu 1",
                "120": "2 ordu",
                "1440": "24 ordu",
                "none": "Mugarik gabe",
                "other": "{{count}} minutu",
            },
            rule: {
                needsSignatures: "Sinadurak behar ditu",
                whoCanSign: "Nork sina dezakeen",
                whoCanSignHelp:
                    "Rol hauek «Sinatu: {{action}}» baimena jasotzen dute Erabiltzaileak eta Rolak atalean, hauteskunde-ekitaldi guztietarako. Sinatzaileek $t(signing.terms.post)rako sarbidea ere izan behar dute.",
                signaturesNeeded: "Behar diren sinadurak",
                signaturesNeededHelp:
                    "Sinatzaile bakoitzak bere ziurtagiri digitala erabiltzen du. $t(signing.terms.post) bakoitzak gutxienez sina dezaketen {{n}} pertsona ditu.",
                signaturesNeededShortHelp:
                    "Sinatzaile bakoitzak bere ziurtagiri digitala erabiltzen du.",
                requesterSigning: "Hasten duen pertsonak ere sina dezake",
                expiresAfter: "Eskaera bat iraungitzen da denbora hau igarotakoan:",
                trusteesSign: "Fideikomisarioek sinatzen dute urrats hau",
                trusteesHelp:
                    "Fideikomisario bakoitzak bere urratsa sinatzen du bere ziurtagiri digitalarekin. Giltzen zeremoniak zehazten du zenbat fideikomisariok hartzen duten parte.",
                footer: "Aldaketak hauteskunde-ekitaldiaren erregistroan jasotzen dira eta hurrengo konfigurazio-bertsioaren parte bihurtzen dira.",
                cancel: "Ezeztatu",
                save: "Gorde",
                saved: "Sinadura-araua gorde da.",
                signatureNeeded:
                    "Aldaketa honek sinadura bat behar du lehenik. Sinatuta dagoenean, aplikatu hemen.",
                applySigned: "Aplikatu sinatutako aldaketa",
                notSignedYet: "Aldaketa ez dago oraindik sinatuta. Aplikatu sinatuta dagoenean.",
                startAgain:
                    "Sinatutako eskaera honek ezin du aldaketa aplikatu. Gorde berriro beste bat hasteko.",
                refreshed:
                    "Arau hau bitartean aldatu da. Uneko ezarpenak erakusten dira: berrikusi eta gorde sinatutako aldaketa berri bat hasteko.",
                savedShort_one:
                    "Sinadura-araua gorde da. {{posts}} ezin da oraindik kopurura iritsi: gehitu sinatzaile bat bertan.",
                savedShort_other:
                    "Sinadura-araua gorde da. {{posts}} ezin dira oraindik kopurura iritsi: gehitu sinatzaileak bertan.",
                checkedOnSave: "Gordetzean, kopurua rol berrien arabera egiaztatzen da.",
                savedRequesterShort:
                    "Sinadura-araua gorde da. Badira eskaera bat hasten duen pertsonarik gabe kopurura iritsi ezin diren $t(signing.terms.posts).",
                saveError:
                    "Ezin izan da sinadura-araua gorde. Baliteke beste norbaitek bitartean aldatu izana; kargatu berriro eta saiatu berriro.",
            },
            validation: {
                atLeastOne: "Gutxienez 1.",
                tooMany:
                    "Ez dago sina dezaketen {{n}} pertsona dituen $t(signing.terms.post)rik. Gehienez {{max}} dira.",
                tooManyEvent:
                    "{{max}} pertsonak bakarrik sina dezakete hau. Aukeratu gehienez {{max}}.",
                atMost: "Gehienez {{max}}.",
                shortPosts_one:
                    "{{posts}}(e)k sina dezaketen {{n}} pertsona baino ez ditu, beraz ezin da {{required}} sinadurara iritsi. Gehitu sinatzaile bat bertan edo jaitsi kopurua.",
                requesterShort_one:
                    "Hasten duen pertsonarik gabe, {{posts}}(e)k sina dezaketen {{n}} pertsona baino ez ditu, beraz ezin da {{required}} sinadurara iritsi.",
                requesterShort_other:
                    "Hasten duen pertsonarik gabe, {{posts}}(e)k sina dezaketen {{n}} pertsona baino ez dituzte, beraz ezin dira {{required}} sinadurara iritsi.",
                shortPosts_other:
                    "{{posts}}(e)k sina dezaketen {{n}} pertsona baino ez dituzte, beraz ezin dira {{required}} sinadurara iritsi. Gehitu sinatzaile bat bertan edo jaitsi kopurua.",
            },
            pendingRequests_one:
                "{{count}} eskaera sinaduren zain dago uneko arauarekin. Gordetzeak ezeztatu egingo du; hasi zuen pertsonak berriro hasi beharko du.",
            pendingRequests_other:
                "{{count}} eskaera sinaduren zain daude uneko arauarekin. Gordetzeak ezeztatu egingo ditu; hasi zituzten pertsonek berriro hasi beharko dute.",
            certificates: {
                issuersIntro:
                    "Langileen ziurtagiriek hauetako batekin kateatu behar dute. Hautesleek saioa hasteko erabiltzen dituzten ziurtagirietatik bereizita daude.",
                checkRevocation: "Egiaztatu baliogabetze-zerrendak",
                crlUnavailable: {
                    "label": "Zerrenda bat deskargatu ezin denean",
                    "refuse": "Ez onartu sinadurak",
                    "accept-unchecked": "Onartu eta markatu sinadura egiaztatu gabe gisa",
                },
                registration: {
                    "label": "Ziurtagiri bat pertsona bati erregistratzea",
                    "on-first-use": "Titularrak lehen aldiz harekin sinatzen duenean",
                    "security-officer-only":
                        "Ziurtagiriak erregistra ditzakeen norbaitek erregistratzen duenean bakarrik",
                },
                onePost: "Ziurtagiri batek $t(signing.terms.post) bakarrerako sinatzen du",
                issuers: "Jaulkitzaile fidagarriak",
                import: "Inportatu jaulkitzaileen ziurtagiriak",
                importHelp:
                    "Aukeratu jaulkitzailearen ziurtagiria duen PEM edo CER fitxategi bat. PEM fitxategi batek hainbat ziurtagiri izan ditzake.",
                chooseFile: "Aukeratu ziurtagiri-fitxategi bat",
                fileError: "Ezin izan da fitxategia irakurri.",
                imported:
                    "Jaulkitzaileen {{imported}} ziurtagiri inportatu dira; {{skipped}} fidagarriak ziren jada.",
                importedWithErrors:
                    "Jaulkitzaileen {{imported}} ziurtagiri inportatu dira, {{skipped}} fidagarriak ziren jada. Baztertuak: {{errors}}",
                importError: "Ezin izan dira jaulkitzaileen ziurtagiriak inportatu.",
                deleteIssuer: "Kendu {{name}}",
                deleteIssuerConfirm:
                    "{{name}} jaulkitzaile fidagarrietatik kendu? Hark jaulkitako ziurtagiriek ezin izango dute sinatu.",
                deleteError: "Ezin izan da jaulkitzailea kendu.",
                noIssuers:
                    "Oraindik ez dago jaulkitzaile fidagarririk. Langileek ezin dute sinatu bat inportatu arte.",
                root: "Erroa",
                intermediate: "Tartekoa",
                columns: {
                    issuer: "Jaulkitzailea",
                    type: "Mota",
                    issuedBy: "Nork jaulkia",
                    validUntil: "Baliozkoa noiz arte",
                    sha256: "SHA-256",
                    person: "Pertsona",
                    post: "$t(signing.terms.post)a",
                    certificate: "Ziurtagiria",
                    registered: "Erregistratua",
                    status: "Egoera",
                },
                checks: "Egiaztapenak",
                checksSaved: "Ziurtagirien egiaztapenak gorde dira.",
                checksError: "Ezin izan dira ziurtagirien egiaztapenak gorde.",
                crlSchedule: "Jaulkitzaile bakoitzetik orduro deskargatzen dira.",
                crlUpdated: "{{url}}: eguneratua {{time}}",
                crlFailed: "{{url}}: ezin izan da deskargatu (azken saiakera {{time}})",
                registeredTitle: "Erregistratutako ziurtagiriak",
                search: "Bilatu pertsonak, ziurtagiriak edo $t(signing.terms.posts)",
                status: "Egoera",
                statusAll: "Guztiak",
                statuses: {
                    "active": "Aktiboa",
                    "expires-soon": "Laster iraungiko da",
                    "expired": "Iraungita",
                    "revoked": "Baliogabetuta",
                },
                revokedOn: "Baliogabetua: {{date}}",
                allPosts: "Guztiak",
                noCertificates: "Ez dago erregistratutako ziurtagiririk.",
                registeredHow: {
                    "first-use": "Lehen sinaduran",
                    "security-officer": "Administratzaile batek erregistratua",
                },
                register: "Erregistratu ziurtagiri bat",
                registerSubmit: "Erregistratu",
                registerDone: "Ziurtagiria erregistratu da.",
                registerError: "Ezin izan da ziurtagiria erregistratu.",
                person: "Pertsona",
                personSearchHelp: "Idatzi erabiltzaile-izen baten zati bat pertsona aurkitzeko.",
                registeredBy: "Egilea: {{name}}",
                registerRefused:
                    "Ziurtagiri hau ezin da erregistratu: egiaztatu jaulkitzaile fidagarri batek jaulki duela, gaur baliozkoa dela eta sinatzeko egina dagoela.",
                registeredToOther:
                    "Ziurtagiri hau {{name}}(r)en izenean erregistratuta dago. Kontu hau ere {{name}}(r)ena bada, lotu bere bigarren kontu gisa.",
                linkAccount: "Lotu pertsona beraren bigarren kontu gisa",
                alreadyRegistered:
                    "Ziurtagiri hau pertsona honen izenean erregistratuta dago jada.",
                pem: "Ziurtagiria (PEM)",
                revoke: "Baliogabetu",
                revokeOf: "Baliogabetu {{name}}(r)en ziurtagiria",
                revokeTitle: "Baliogabetu {{name}}(r)en ziurtagiria",
                revokeHelp:
                    "Baliogabetutako ziurtagiri batek ezin du gehiago sinatu. Lehendik egindako sinadurek balio dute.",
                revokeReason: "Arrazoia",
                revokeDone: "Ziurtagiria baliogabetu da.",
                revokeError: "Ezin izan da ziurtagiria baliogabetu.",
            },
            requests: {
                exportCsv: "Esportatu CSV",
                exportError: "Ezin izan dira eskaerak esportatu.",
                exportFileName: "signing-requests.csv",
                status: "Egoera",
                statusAll: "Guztiak",
                view: "Erakutsi",
                views: {
                    active: "Unekoak",
                    archived: "Artxibatuak",
                    all: "Guztiak",
                },
                archivedOn: "Artxibatua {{time}}",
                emptyArchived: "Ez dago sinadura-eskaera artxibaturik.",
                archive: "Artxibatu",
                unarchive: "Leheneratu",
                archiveError: "Ezin izan da sinadura-eskaera artxibatu edo leheneratu.",
                statusCount: "{{status}} · {{count}} / {{total}}",
                expires: "Iraungitzea: {{time}}",
                lastSignatureBy: "{{name}}, {{time}}",
                serverHeldKey: "Zerbitzarian gordetako gakoarekin",
                empty: "Oraindik ez dago sinadura-eskaerarik.",
                columns: {
                    request: "Eskaera",
                    status: "Egoera",
                    started: "Hasiera",
                    by: "Egilea",
                    lastSignature: "Azken sinadura",
                    code: "Kodea",
                },
            },
            reports: {
                postRequired:
                    "Hautatu hauteskunde-postu bat txosten hau sortzeko sinadurak behar direnean.",
                generateNotice:
                    "{{post}}: dokumentua orain sortzen da. {{n}} pertsonak sinatu ondoren inprimatu eta transmititu ahal izango da.",
            },
            status: {
                waiting: "Zain",
                completed: "Sinatuta",
                executed: "Eginda",
                cancelled: "Ezeztatuta",
                expired: "Iraungita",
                failed: "Huts egin du",
            },
            cancelReasons: {
                "by-requester": "Hasi zuen pertsonak ezeztatu zuen",
                "by-operator": "Operadore batek ezeztatu zuen",
                "rule-changed": "Ekintzaren sinadura-araua aldatu zen",
                "payload-changed": "Sinatzen duena aldatu zen",
                "superseded": "Eskaera berriago batek ordezkatu zuen",
                "certificate-revoked": "Hura sinatu zuen ziurtagiri edo gako bat baliogabetu zen",
            },
            panel: {
                rulePost:
                    "{{post}}(e)ko sinatzaileen {{n}} sinadura behar ditu, bakoitza bere ziurtagiri digitalarekin.",
                ruleEvent:
                    "{{n}} sinadura behar ditu, bakoitza sinatzailearen ziurtagiri digitalarekin.",
                signingCode: "Sinadura-kodea",
                signers: "Sinatzaileak",
                sign: "Sinatu",
                handover: "Hurrengo kideak saioa hasten du",
                cancel: "Ezeztatu eskaera",
                signedAt: "Sinatua {{time}}",
                notSigned: "Sinatu gabe",
                certificate: "{{name}} ziurtagiria",
                you: "(zu)",
                expiresAt: "Iraungitzea: {{time}}",
                progress: "{{count}} / {{total}}",
                openDocument: "Ireki dokumentua",
                configurationVersion: "{{version}}. konfigurazio-bertsioa",
                configurationChanges: "Bertsio honetako aldaketak",
                ineligible: {
                    "no-permission":
                        "Eskaera hau ikus dezakezu, baina ez duzu ekintza hau sinatzen.",
                    "outside-post":
                        "Eskaera hau ikus dezakezu, baina sinatzen ez duzun $t(signing.terms.post) baterakoa da.",
                    "requester":
                        "Zuk hasi zenuen eskaera hau, eta bere arauak ez dio uzten hasi zuenari sinatzen.",
                    "not-the-trustee":
                        "Eskaera hau ikus dezakezu, baina bere fideikomisarioak bakarrik sinatzen du.",
                    "no-trustee-link":
                        "Eskaera hau ikus dezakezu, baina ezin duzu sinatu: zure kontua ez dago fideikomisario bati lotuta.",
                    "key-disabled":
                        "Eskaera hau ikus dezakezu, baina ezin duzu sinatu: zerbitzarian gordetako zure gakoa desgaituta dago.",
                },
                cannotComplete_one:
                    "Eskaera hau ezin da osatu: oraindik {{count}} sinadura behar du, baina beste {{available}} pertsonak bakarrik sina dezakete.",
                cannotComplete_other:
                    "Eskaera hau ezin da osatu: oraindik {{count}} sinadura behar ditu, baina beste {{available}} pertsonak bakarrik sina dezakete.",
            },
            dialog: {
                title: "Sinatu: {{object}}",
                steps: {
                    check: "Berrikusi",
                    certificate: "Ziurtagiria",
                    signed: "Sinatuta",
                },
                localNote:
                    "Sinadura nabigatzaile honetan egiten da. Zure ziurtagiri-fitxategia, haren giltza pribatua eta pasahitza ez dira inoiz bidaltzen. Zure sinadura eta zure ziurtagiri publikoa bakarrik iristen dira zerbitzarira.",
                check: {
                    signingAs: "{{name}} gisa sinatzen ari zara",
                    titlePost: "{{title}}, {{post}}",
                    sameCode: "Sinatzen duten guztiek kode bera ikusten dute.",
                    confirmDocument: "Sinatzen dudana berrikusi dut: {{object}}",
                },
                certificate: {
                    intro: "Sartu zure segurtasun-tokena eta aukeratu zure ziurtagiri-fitxategia.",
                    password: "Ziurtagiriaren pasahitza",
                    open: "Ireki ziurtagiria",
                    chooseAnother: "Aukeratu beste fitxategi bat",
                },
                checks: {
                    "passed": {
                        "trusted-issuer": "Jaulkitzaile fidagarri batek jaulkia ({{root}})",
                        "valid-now": "Gaur baliozkoa",
                        "signing-key-usage": "Sinatzeko egina",
                        "not-revoked": "Baliogabetu gabea (zerrendak eguneratuta {{time}})",
                        "registered": "Zure izenean erregistratua {{date}}(e)an",
                        "registered-to-other": "Ez dago beste inoren izenean erregistratuta",
                        "already-signed": "Oraindik ez da eskaera honetarako erabili",
                        "post-binding": "$t(signing.terms.post) honetarako erregistratua",
                        "signature": "Sinadurak eskaera hau estaltzen du",
                    },
                    "failed": {
                        "trusted-issuer": "Ez du jaulkitzaile fidagarri batek jaulki",
                        "valid-now": "Gaur ez da baliozkoa",
                        "signing-key-usage": "Ez dago sinatzeko egina",
                        "not-revoked":
                            "Baliogabetuta, edo ez dago hura egiaztatzeko baliogabetze-zerrenda eguneraturik",
                        "registered": "Ez dago zure izenean erregistratuta",
                        "registered-to-other": "{{name}}(r)en izenean erregistratua",
                        "already-signed": "Eskaera honetarako erabili da jada",
                        "post-binding": "Beste $t(signing.terms.post) baterako erregistratua",
                        "signature": "Sinadurak ez du eskaera hau estaltzen",
                    },
                    "first-use": "Lehen erabilera: zure izenean erregistratuko da",
                },
                problems: {
                    wrongPassword: "Pasahitz okerra. Egiaztatu eta saiatu berriro.",
                    notForYou:
                        "Ziurtagiri honek ezin du zure izenean sinatu. Erabili zure segurtasun-tokeneko ziurtagiria.",
                    issuerNotAccepted:
                        "Erabili {{organization}}(e)k zuretzat erregistratu duen ziurtagiria. Ez dira beste jaulkitzaile batzuen ziurtagiriak onartzen.",
                    cancelled:
                        "Eskaera hau ezeztatu da: {{reason}}. Harentzat emandako sinadurek ez dute balio. Hasi berriro uneko bertsioa sinatzeko.",
                },
                signed: {
                    title: "Sinatuta",
                    withCertificate: "{{name}}(r)en ziurtagiriarekin",
                    count: "{{n}} / {{total}} sinadura.",
                    allIn: "{{total}} sinadurak jasota daude.",
                    next: "Hurrengo sinatzaileak: {{names}}.",
                },
                handover:
                    "Zure saioa itxiko da. Hurrengo kideak ordenagailu honetan hasiko du saioa eta eskaera honetara itzuliko da sinatzeko. Eskaera irekita egongo da {{time}} arte.",
                sign: "Sinatu",
                back: "Atzera",
                cancel: "Ezeztatu",
            },
            widget: {
                continue: "Jarraitu",
                done: "Eginda",
                close: "Itxi",
                retry: "Saiatu berriro",
                loading: "Eskaera kargatzen…",
                loadError: "Ezin izan da eskaera kargatu.",
                chooseFile: "Aukeratu ziurtagiri-fitxategia",
                fileInput: "Ziurtagiri-fitxategia",
                fileSize: "{{size}} KB",
                showPassword: "Erakutsi pasahitza",
                hidePassword: "Ezkutatu pasahitza",
                opening: "Ziurtagiria irekitzen…",
                checking: "Ziurtagiria egiaztatzen…",
                signing: "Sinatzen…",
                certificateCard:
                    "Jaulkitzailea: {{issuer}} · baliozkoa {{date}} arte · {{algorithm}}",
                fingerprint: "SHA-256 {{fingerprint}}",
                algorithms: {
                    "rsa-pkcs1-sha256": "RSA",
                    "ecdsa-p256-sha256": "EC P-256",
                },
                document: "{{type}} · SHA-256 {{hash}}",
                documentPages: "{{type}} · {{pages}} orri · SHA-256 {{hash}}",
                checksTitle: "Ziurtagiriaren egiaztapenak",
                untrustedIssuer:
                    "{{issuer}} ez da hauteskunde-ekitaldi honetarako jaulkitzaile fidagarria",
                registeredToSomeoneElse: "Beste norbaiten izenean erregistratua",
                checkPassedNoDetail: {
                    "trusted-issuer": "Jaulkitzaile fidagarri batek jaulkia",
                    "not-revoked": "Baliogabetu gabea",
                },
                organization: "zure erakundea",
                cantSign: "Ziurtagiri honek ezin du eskaera hau sinatu.",
                checkError: "Ezin izan da ziurtagiria egiaztatu. Saiatu berriro.",
                fileErrors: {
                    UNREADABLE_FILE:
                        "Fitxategi hau ez da ziurtagiri-fitxategi bat (.p12 edo .pfx), edo hondatuta dago.",
                    UNSUPPORTED_ENCRYPTION:
                        "Nabigatzaile honek ezin du fitxategi honek erabiltzen duen zifratzea ireki.",
                    NO_PRIVATE_KEY:
                        "Fitxategi honek ez du giltza pribaturik. Aukeratu zure segurtasun-tokeneko ziurtagiri-fitxategia.",
                    NO_CERTIFICATE: "Fitxategi honek ez du ziurtagiririk.",
                    UNSUPPORTED_KEY:
                        "Ziurtagiri honen giltza-mota ez da onartzen. Erabili RSA edo EC P-256 ziurtagiri bat.",
                    KEY_CERTIFICATE_MISMATCH:
                        "Fitxategi honetako ziurtagiria ez dator bat haren giltzarekin.",
                },
                openError: "Ezin izan da ziurtagiria ireki. Saiatu berriro.",
                signError: "Ezin izan da sinadura bidali. Saiatu berriro.",
                refused: "Zerbitzariak sinadura baztertu du.",
                stale: "Dokumentua aldatu egin da sinatzen ari zinen bitartean. Sinatu berriro.",
                mismatch:
                    "Sinatuko litzatekeena ez dator bat eskaera honekin. Itxi elkarrizketa-koadroa eta ireki berriro eskaera.",
                documentMismatch: "Dokumentua ez dator bat eskaera honek sinatzen duenarekin.",
                documentError: "Ezin izan da dokumentua deskargatu. Saiatu berriro.",
                alreadySigned: "Eskaera hau sinatu duzu jada.",
                closed: {
                    changed:
                        "Eskaera hau aldatu egin da ireki ondoren. Itxi leiho hau eta berrikusi berriro sinatu aurretik.",
                    allSigned: "Eskaera honek bere sinadura guztiak ditu jada.",
                },
                chooseCertificate: "Sinatzeko ziurtagiria",
                renderError: "Ezin izan da sinadura-eskaera erakutsi. Itxi eta ireki berriro.",
                signedAt: "{{time}}",
                panel: {
                    completedAt: "Sinatua {{time}}",
                    expired:
                        "Eskaera hau iraungi da. Harentzat emandako sinadurek ez dute balio. Hasi berriro sinatzeko.",
                    failed: "Sinadura guztiak jasota daude, baina ekintzak huts egin du. Erregistroan daude xehetasunak.",
                    refused: "Sinadura guztiak jasota daude, baina ekintza baztertu da:",
                    details: "Xehetasunak",
                    close: "Itxi eskaeraren panela",
                },
                cancelDialog: {
                    title: "Eskaera hau ezeztatu?",
                    body: "Harentzat emandako sinadurek ez dute balio. Hasi zuen pertsonak berriro hasi beharko du.",
                    reason: "Arrazoia (aukerakoa)",
                    confirm: "Ezeztatu eskaera",
                    back: "Mantendu",
                    error: "Ezin izan da eskaera ezeztatu. Saiatu berriro.",
                },
                handoverDialog: {
                    title: "Hurrengo kideak saioa hasten du",
                    noExpiry:
                        "Zure saioa itxiko da. Hurrengo kideak ordenagailu honetan hasiko du saioa eta eskaera honetara itzuliko da sinatzeko.",
                    confirm: "Itxi saioa",
                    back: "Mantendu saioa",
                    error: "Ezin izan da txandakatzea erregistratu. Saiatu berriro.",
                },
            },
            details: {
                keys_ceremony_id: "Zeremonia",
                tally_session_id: "Zenbaketa-saioa",
                trustee_id: "Fideikomisarioa",
                custody_proof_sha256: "Zaintza-frogaaren SHA-256",
                channel: "Kanala",
                channels: "Kanalak",
                publication_id: "Boto-txartelen argitalpena",
                ballot_publication_id: "Boto-txartelen argitalpena",
                digest: "Konfigurazioaren SHA-256",
                signing_rules: "Sinadura-arauak",
                scheduled_events: "Programatutako gertaera berriak",
                ballots_and_contests: "Boto-txartelak eta lehiaketak",
                application_id: "Izen-emate eskaera",
                voter_id: "Hauteslearen kontua",
                initiation_id: "Egiaztapen-eskaera",
                post_id: "$t(signing.terms.post)",
                posts: "$t(signing.terms.posts)",
                area_id: "Hauteslearen eremua",
                requester_id: "Eskaera egin duen langilearen kontua",
                secret_attributes: "Babestutako atributuen izenak",
                applicant_registry_id: "Erroldako kontua",
                decision: "Erabakia",
                submitted_at: "Bidalia",
                reason: "Zergatik behar duen pertsona bat",
                registry_record: "Erroldako erregistroa",
                rejection_reason: "Baztertzeko arrazoia",
                rejection_message: "Eskatzaileari mezua",
                status: "Izen-emate eskaeraren egoera",
                from: "Aurreko egoera",
            },
            closed: {
                pending: "Sinadura guztiak jasota daude. Bozketa berehala itxiko da.",
                title: "Bozketa {{time}}(e)an itxi da.",
                titleSealed: "Bozketa {{time}}(e)an itxi da. Boto-txartelak zigilatuta.",
                record: "Zigilatze-akta",
                ballots: "Zigiluko boto-txartelak",
                sealHash: "Zigiluaren {{algorithm}}",
                signedBy: "Sinatzaileak",
                signatures: "Zigilatze-aktako itxierako sinadurak",
                signaturesValue_one: "{{count}}, sinadura-kodea {{code}}",
                signaturesValue_other: "{{count}}, sinadura-kodea {{code}}",
                signers: "Kideek sinatua",
            },
            values: {
                ballots_and_contests: {
                    "first-version": "Lehen bertsioa",
                    "no-changes": "Aldaketarik ez",
                    "changed": "Aldatuta",
                },
                signing_rules: {
                    "initialize-voting": "$t(signing.actions.initialize-voting.label)",
                    "open-voting": "$t(signing.actions.open-voting.label)",
                    "close-voting": "$t(signing.actions.close-voting.label)",
                    "generate-election-returns":
                        "$t(signing.actions.generate-election-returns.label)",
                    "generate-reports": "$t(signing.actions.generate-reports.label)",
                    "generate-vvpat": "$t(signing.actions.generate-vvpat.label)",
                    "transmit-results": "$t(signing.actions.transmit-results.label)",
                    "approve-voter": "$t(signing.actions.approve-voter.label)",
                    "authorize-manual-verification":
                        "$t(signing.actions.authorize-manual-verification.label)",
                    "approve-configuration": "$t(signing.actions.approve-configuration.label)",
                    "key-ceremony": "$t(signing.actions.key-ceremony.label)",
                    "tally-key": "$t(signing.actions.tally-key.label)",
                },
                channels: {
                    ONLINE: "Linean",
                    KIOSK: "Kioskoa",
                    EARLY_VOTING: "Boto aurreratua",
                    TELEPHONE: "Telefonoa",
                },
                statuses: {
                    NOT_STARTED: "Hasi gabe",
                    OPEN: "Irekita",
                    PAUSED: "Etenda",
                    CLOSED: "Itxita",
                },
                channelStatus: "{{channel}}: {{status}}",
                ruleChange: "{{action}}: {{rule}}",
                ruleChangeFrom: "{{action}}: {{rule}} (lehen {{was}})",
                ruleNeeds: "{{n}} behar ditu",
                ruleOff: "desaktibatuta",
                decision: {
                    approve: "Onartu",
                    reject: "Baztertu",
                },
            },
            results: {
                signatures: "Sinadurak",
                needs: "{{n}} behar ditu",
                off: "Desaktibatuta",
                openRequest: "Ireki sinadura-eskaera",
                downloadSigned: "Deskargatu sinatutako PDFa",
                sign: "Sinatu",
                awaitingChip: "Zain {{signatures}}/{{required}}",
                signed: "Sinatuta",
                copyCode: "Kopiatu kodea",
                downloadReportPdf: "Deskargatu txostenaren PDFa",
                print: "Inprimatu",
                transmit: "Transmititu emaitzak",
                sendTo: "Bidali {{count}} helburutara",
                awaiting: "{{item}}: sinaduren zain",
                awaitingProgress: "{{item}}: awaiting signatures ({{signatures}}/{{required}})",
                failedItem: "{{item}}: signing failed. Open the request to see why",
                downloadSignedItem: "Download signed {{item}} PDF",
                reportTitle: {
                    post: "{{report}} – {{post}}",
                    area: "{{report}} – Area {{area}}",
                    ELECTORAL_RESULTS: "Election Results (Election Return)",
                    ELECTORAL_RESULTS_AREA: "Election Results",
                    INITIALIZATION_REPORT: "Initialization Report",
                    PARTICIPATION_REPORT: "Participation Report",
                },
                transmission: {
                    title: "Sinadurak",
                    description:
                        "Sinatzaile bakoitzak paketearen emaitzak sinatzen ditu bere ziurtagiri digitalarekin, nabigatzaile honetan. Paketea bidali ahal izango da {{n}} pertsonak sinatu ondoren.",
                    waiting:
                        "Paketea bidali ahal izango da bere sinadura-eskaerak sinadura guztiak dituenean.",
                    signed: "Paketeak bere sinadura guztiak ditu eta bidal daiteke.",
                    ended: "Pakete honen sinadura-eskaera amaitu da. Sortu berriro paketea hura sinatzeko.",
                },
            },
            waiting: {
                title: "Nire sinaduraren zain",
                buttonCount_one: "Nire sinaduraren zain: sinatzeko {{count}} eskaera",
                buttonCount_other: "Nire sinaduraren zain: sinatzeko {{count}} eskaera",
                intro: "Sina ditzakezun ekintzen sinaduren zain dauden eskaerak. $t(signing.terms.posts): zureak soilik.",
                close: "Itxi zerrenda",
                empty: "Ez dago ezer zure sinaduraren zain.",
                loadError: "Ezin izan dira kargatu sinaduren zain dauden eskaerak.",
                signedByYou: "Zuk sinatua",
                dismiss: "Baztertu",
                dismissHint:
                    "Ezkutatu nire zerrendatik. Eskaera, bere sinadurak eta beste sinatzaileen zerrendak ez dira aldatzen.",
                showDismissed: "Erakutsi baztertutakoak ({{count}})",
                hideDismissed: "Ezkutatu baztertutakoak",
                restore: "Itzuli nire zerrendara",
                open: "Ireki",
                postNotice: "{{action}} sinaduren zain dago ({{count}}/{{total}}, kodea {{code}}).",
                postNoticeSigned:
                    "{{action}} gainerako sinaduren zain dago ({{count}}/{{total}}, kodea {{code}}). Zuk sinatu duzu.",
            },
            notes: {
                afterApproval: "Onartu ondoren",
                afterApprovalValue: "Hautesleari kredentzialak igorri eta bidaltzen zaizkio",
                afterRejection: "Baztertu ondoren",
                afterRejectionValue: "Eskaera baztertzen da eta eskatzaileari jakinarazten zaio",
                custodyProof: "Zure zaintza-frogaa",
                custodyProofChecked: "Egiaztatuta: zeremonia honetarako zure zaintza-frogaa da",
                recordedIn: "Non jasotzen den",
                recordedInCeremony: "Giltzen zeremonia eta iragarki-taula",
                recordedInTally: "Zenbaketa-saioa",
            },
            custodyProof: {
                signing:
                    "Sinatu zure zaintza-frogaa sinadura-panelean. Sinatu ondoren erregistratzen da.",
                record: "Erregistratu nire zaintza-frogaa",
                failed: "Ezin izan da zure zaintza-froga sinatua erregistratu: {{error}}",
                dropAgain:
                    "Jaregin berriro zure zaintza-frogaaren fitxategia zure zaintza-froga sinatua erregistratzeko. (signed-custody-proof.json)",
                redo: "Zure zaintza-frogaa zure sinadurarik gabe eman zen, eta hauteskunde honek orain sinadura behar du. Eman berriro eta sinatu.",
                notTaken:
                    "Zeremoniak ez du zaintza-froga hau onartzen jada. Jaregin berriro zure zaintza-frogaaren fitxategia. (signed-custody-proof.json)",
            },
        },
        lifecycle: {
            signedClose: {
                title: "Itxiera automatikoa: {{election}}",
                notice: "Bozketa automatikoki itxiko da {{time}} unean ({{code}} konfigurazioan sinatua; sinatzaileak: {{signers}}). Egutegia aldatzeak ez du hau mugitzen; sinatutako konfigurazio berri bat behar da.",
                noticeNoSigners:
                    "Bozketa automatikoki itxiko da {{time}} unean ({{code}} konfigurazioa). Egutegia aldatzeak ez du hau mugitzen; konfigurazio berri bat behar da.",
                channels: "Kanalak: {{channels}}.",
                reached:
                    "Ordu hau igaro da, baina itxiera ez da oraindik erregistratu. Egiaztatu bozketaren egoera eta auditoretza-erregistroa.",
                processed: "Sinatutako itxiera {{time}} unean exekutatu da",
                result: "{{time}} unerako zegoen ezarrita ({{code}} konfigurazioan sinatua; sinatzaileak: {{signers}}). Bozketaren egoerak eta auditoretza-erregistroak erakusten dute zer aldatu zuen.",
                resultNoSigners:
                    "{{time}} unerako zegoen ezarrita ({{code}} konfigurazioa). Bozketaren egoerak eta auditoretza-erregistroak erakusten dute zer aldatu zuen.",
                signedAt: "Sinatutako itxiera-ordua: {{time}}.",
                unavailable:
                    "Ezin izan dira sinatutako itxiera-orduak kargatu. Egiaztatu argitaratutako egutegia eta auditoretza-erregistroa.",
            },
            picker: {
                noMatch:
                    "Ez dago bat datorren ordu-eremurik. Idatzi hiri, herrialde, eremu, laburdura edo desfase bat.",
            },
            input: {
                timezone: "Ordu-eremua",
                scheduledAt: "Programatutako unea",
                meetingStart: "Bileraren hasiera",
                cronZone: "Programazioa gertaeraren ordu-eremu nagusian exekutatzen da: {{zone}}.",
                unconfiguredZone:
                    "{{zone}} ez da gertaeraren ordu-eremu konfiguratuetako bat. Aukeratu horietako bat.",
                pastVotingTime:
                    "Ordu hau iragan da edo {{minutes}} minutu baino gutxiago falta dira, eta bozketa ireki edo ixteak sinadurak behar ditu, beraz programatzaileak agian ez du garaiz exekutatuko. Exekutatzen ez bada, erabili {{action}} ekintza sinatua.",
            },
            schedule: {
                allElections: "Hauteskunde guztiak",
                outcome: "Emaitza",
                noOffset: "Ordu-eremuaren desfaserik gabe: ez da inoiz exekutatzen",
                unpublished: "Oraindik argitaratu gabe",
                notPublished:
                    "Oraindik ez dago ezer argitaratuta: hautesleek lehen argitalpenaren ondoren ikusiko dute programazioa.",
                unpublishedChanges_one:
                    "Programatutako gertaera {{count}} aldatu da azken argitalpenetik. Hautesleek argitaratu ondoren ikusiko dute.",
                unpublishedChanges_other:
                    "Programatutako {{count}} gertaera aldatu dira azken argitalpenetik. Hautesleek argitaratu ondoren ikusiko dituzte.",
                offsetless_one:
                    "Programatutako ordu {{count}}ek ez du ordu-eremuaren desfaserik, eta beraz ez da inoiz exekutatuko. Editatu bere ordu-eremua ezartzeko.",
                offsetless_other:
                    "Programatutako {{count}} orduk ez dute ordu-eremuaren desfaserik, eta beraz ez dira inoiz exekutatuko. Editatu itzazu beren ordu-eremua ezartzeko.",
                outcomeChange:
                    "Gordetzean, programatutako trantsizio honek egiten duena aldatuko da: {{before}} → {{after}}.",
                outcomeNew: "Gorde ondoren, programatutako trantsizio hau: {{after}}.",
                outcomeElections: "{{total}} hauteskundetatik {{count}}",
                exportError: "Ezin izan da programazioa esportatu.",
                exportFileName: "schedule.csv",
                totals: {
                    refused_one:
                        "Programatutako errenkada {{count}} baztertuko da ({{transitions}} hauteskunde-trantsizio).",
                    refused_other:
                        "Programatutako {{count}} errenkada baztertuko dira ({{transitions}} hauteskunde-trantsizio).",
                    runsUnsigned_one:
                        "Programatutako itxiera {{count}} sinadurarik gabe exekutatuko da ({{transitions}} hauteskunde-trantsizio).",
                    runsUnsigned_other:
                        "Programatutako {{count}} itxiera sinadurarik gabe exekutatuko dira ({{transitions}} hauteskunde-trantsizio).",
                    review: "Berrikusi",
                    showAll: "Erakutsi guztiak",
                    showing: {
                        refused:
                            "Baztertuko diren programatutako {{count}} errenkadak erakusten dira ({{transitions}} hauteskunde-trantsizio).",
                        runsUnsigned:
                            "Sinadurarik gabe exekutatuko diren programatutako {{count}} itxierak erakusten dira ({{transitions}} hauteskunde-trantsizio).",
                    },
                },
                recompute: {
                    title_one:
                        "Ordu-eremuen datu-basearen eguneratze batek etorkizuneko programatutako ordu {{count}} mugitzen du. Ez da ezer aldatuko aplikatzen duzun arte.",
                    title_other:
                        "Ordu-eremuen datu-basearen eguneratze batek etorkizuneko programatutako {{count}} ordu mugitzen ditu. Ez da ezer aldatuko aplikatzen dituzun arte.",
                    change: "{{type}}: {{before}} → {{after}}",
                    apply: "Aplikatu",
                    applied_one: "Programatutako ordu {{count}} eguneratu da.",
                    applied_other: "Programatutako {{count}} ordu eguneratu dira.",
                    error: "Ezin izan dira programatutako orduak eguneratu.",
                },
                outcomeChangeElections_one:
                    "Gordetzeak emaitza aldatzen du {{count}} hauteskundetan:",
                outcomeChangeElections_other:
                    "Gordetzeak emaitza aldatzen du {{count}} hauteskundetan:",
            },
            authorizes: {
                reportTemplates: "Txostenen txantiloiak",
                reportTemplateOf: "{{alias}}: SHA-256 {{digest}}",
                templateChanged: "txantiloia aldatu da",
                templatesComparedWith:
                    "Txantiloiak aurreko konfigurazio onartuarekin alderatzen dira, {{code}} onarpena.",
                reportPolicyOf: "{{election}}: {{value}}",
                initializationRetained:
                    "Sinatutako konfigurazio honetan derrigorrezkoa den txostenak derrigorrezkoa izaten jarraitzen du, uneko postuaren ezarpena derrigorrezkoa ez izatera aldatzen bada.",
                title: "Onarpen honek baimentzen duena",
                schedule: "Programatutako irekierak eta itxierak",
                noSchedule:
                    "Ez dago programatutako irekierarik edo itxierarik: sinatzaileek irekitzen eta ixten dute bozketa.",
                opens: "Irekiera: {{time}}",
                closes: "Itxiera: {{time}}",
                settings: "Ezarpenak",
                unsignedClose: "Sinadurarik gabeko programatutako itxiera: {{value}}",
                initialization: "Hasieratzea: {{value}}",
                firstConfiguration:
                    "Hau da onartutako lehen konfigurazioa: ez dago zerekin alderatu.",
                sameAsPrevious: "Ezarpenak onartutako aurreko konfigurazioko berberak dira.",
                rule: {
                    openNeeds_one: "Irekitzeko sinadura {{count}} behar da",
                    openNeeds_other: "Irekitzeko {{count}} sinadura behar dira",
                    openNoSignatures: "Irekitzeko ez da sinadurarik behar",
                    closeNeeds_one: "Ixteko sinadura {{count}} behar da",
                    closeNeeds_other: "Ixteko {{count}} sinadura behar dira",
                    closeNoSignatures: "Ixteko ez da sinadurarik behar",
                    openSetting: "Bozketa irekitzea",
                    closeSetting: "Bozketa ixtea",
                    signatures_one: "Sinadura {{count}}",
                    signatures_other: "{{count}} sinadura",
                    none: "sinadurarik ez",
                },
                diff: {
                    tightens: "Zorrozten du: {{setting}} {{before}} → {{after}}",
                    loosens: "Malgutzen du: {{setting}} {{before}} → {{after}}",
                    mixed: "Aldaketak: {{setting}} {{before}} → {{after}} (zorrotzagoa alde batetik, malguagoa bestetik)",
                },
                comparedWith: "Aurreko konfigurazio onartuarekin alderatuta, {{code}} onarpena:",
                channels: "Bozketa-kanalak hauteskundeka",
                channelsOf: "{{election}}: {{channels}}",
                noChannels: "bat ere ez",
            },
            publish: {
                openedAuthorized:
                    "Bozketa programazioaren arabera ireki da {{time}}(e)an, {{code}} konfigurazio-onarpenak baimenduta (sinatzaileak: {{names}}).",
                closedAuthorized:
                    "Bozketa programazioaren arabera itxi da {{time}}(e)an, {{code}} konfigurazio-onarpenak baimenduta (sinatzaileak: {{names}}).",
                closedUnsigned:
                    "Bozketa programazioaren arabera itxi da {{time}}(e)an. Itxierako sinadurarik ez: programazioak itxi du bozketa epemugan.",
                authorizedBy: "Baimena eman du",
                cancelledRequest:
                    "{{code}} eskaerak {{k}} sinaduratik {{n}} zituen, eta bertan behera utzi da.",
                openedRefused: "{{time}}(e)ko irekiera programatua baztertu da.",
                closedRefused: "{{time}}(e)ko itxiera programatua baztertu da.",
                openedNoSignaturesNeeded:
                    "Bozketa programazioaren arabera ireki da ({{time}}); ez zen sinadurarik behar.",
                closedNoSignaturesNeeded:
                    "Bozketa programazioaren arabera itxi da ({{time}}); ez zen sinadurarik behar.",
                openedNothingToChange:
                    "{{time}}(e)an irekiera programatuak ez zuen ezer irekitzeko: bere kanalak irekita zeuden jada.",
                closedNothingToChange:
                    "{{time}}(e)an itxiera programatuak ez zuen ezer ixteko: bere kanalak itxita zeuden jada.",
            },
            import: {
                title: "Inportatu programazioa",
                subtitle:
                    "Errenkada bat gertaera eta hauteskunde bakoitzeko, tokiko orduan. Utzi ordu-eremua hutsik hauteskundearen ordu-eremua erabiltzeko.",
                chooseFile: "Aukeratu CSV fitxategi bat",
                template: "Deskargatu txantiloia",
                templateFileName: "schedule-template.csv",
                ready: "{{ok}} gertaera prest {{posts}} hauteskundetarako.",
                needsAttention_one:
                    "{{ok}} gertaera prest {{posts}} hauteskundetarako. Errenkada {{count}} berrikusi behar da; zuzendu fitxategia eta igo berriro.",
                needsAttention_other:
                    "{{ok}} gertaera prest {{posts}} hauteskundetarako. {{count}} errenkada berrikusi behar dira; zuzendu fitxategia eta igo berriro.",
                preview: "Inportatu beharreko errenkadak",
                row: "Errenkada",
                asWritten: "{{local}} · {{place}}",
                moreRows: "…eta beste {{count}} errenkada",
                imported:
                    "Programazioa inportatu da: {{created}} sortuta, {{updated}} eguneratuta.",
                uploadError: "Ezin izan da fitxategia egiaztatu. Igo berriro.",
                importError: "Ezin izan da programazioa inportatu.",
                error: {
                    unknownElection: "Ez dago {{election}} aliasa duen hauteskunderik.",
                    unknownEventType: "{{type}} ez da programatutako gertaera mota bat.",
                    invalidTimeZone: "{{zone}} ez da ordu-eremu bat.",
                    invalidDateTime: "Data eta orduak YYYY-MM-DDTHH:MM formatua izan behar du.",
                    invalidVotingChannels:
                        "Bozketa-kanalak ezezagunak dira, edo Online bozketa eta Aldez aurreko bozketa batera irekitzen dituzte.",
                    dstGap: "{{dateTime}} ez da existitzen {{city}}(e)n, erlojuak aurrera egiten duelako. Idatzi existitzen den ordu bat.",
                    duplicate:
                        "Beste errenkada batek gertaera bera programatzen du hauteskunde honetarako.",
                    other: "Ezin da errenkada hau inportatu ({{code}}).",
                    ambiguousElection: "Hauteskunde batek baino gehiagok du {{election}} aliasa.",
                },
            },
            settings: {
                accordion: "Hizkuntza, data eta ordua",
                dateAndTime: "Data eta ordua",
                configured: "Konfiguratutako ordu-eremuak",
                configuredHelp:
                    "{{count}} ordu-eremu. Hauteskundeek zerrenda honetatik aukeratzen dute berea; idatzi hiri edo herrialde bat ordu-eremu bat gehitzeko.",
                moreZones: "+{{count}}",
                primary: "Ordu-eremu nagusia",
                primaryHelp:
                    "Gertaera osoko programazioetarako, txostenetarako eta ordu-eremu propiorik ez duten hauteskundeetarako erabiltzen da.",
                primaryInUse:
                    "{{zone}} da ordu-eremu nagusia. Aukeratu lehenik beste ordu-eremu nagusi bat.",
                inUse: "{{names}}(e)k erabiltzen du {{zone}}. Aldatu lehenik hauteskunde horiek.",
                logs: "Orduak erregistroetan eta erregistroen esportazioetan",
                logsPrimary: "Ordu-eremu nagusia ({{abbr}})",
                logsElection: "Errenkada bakoitzeko hauteskundearen ordu-eremua",
                logsHelp: "Hauteskunderik gabeko errenkadek ordu-eremu nagusia erabiltzen dute.",
                electionZone: "Ordu-eremua",
                electionPrimary: "Gertaeraren nagusia: {{zone}}",
                electionZoneHelp:
                    "Hauteskunde honen programazioek, hautesleen pantailek eta txostenek ordu-eremu hau erabiltzen dute, haren azpiko eremu guztiak barne. Hutsik badago, gertaeraren ordu-eremu nagusia erabiltzen da.",
                electionUnconfigured:
                    "Gertaerak jada ez du ordu-eremu hau konfiguratzen; beraz, hauteskundeak ordu-eremu nagusia erabiltzen du: {{zone}}. Aukeratu konfiguratutako ordu-eremuetako bat.",
                electionUnconfiguredSave: "Aukeratu gertaeraren ordu-eremu konfiguratuetako bat.",
            },
            policies: {
                accordion: "Bozketaren bizi-zikloa",
                intro: "Ezarpen hauek hauteskunde-gertaeraren konfigurazioaren parte dira: konfigurazio-onarpenak sinatzen ditu, eta programatutako irekierek eta itxierek uneko ezarpenen eta argitaratutakoen artean zorrotzenari jarraitzen diote.",
                nothingPublished:
                    "Oraindik ez dago ezer argitaratuta: lehen argitalpenera arte, programatutako irekierek eta itxierek balio lehenetsiak erabiltzen dituzte (hauteskunde bakoitzeko, ukatu).",
                publishedValue: "Argitaratutako konfigurazioa: {{value}}",
                changedSincePublished:
                    "Argitaratutako konfiguraziotik aldatu da: programatutako irekierek eta itxierek bien artean zorrotzena jarraitzen dute hurrengo argitalpen onartura arte.",
                scope: {
                    title: "Hasieratzea bozketa ireki aurretik",
                    post: {
                        label: "Hauteskunde bakoitzeko",
                        help: "Hauteskunde bat hasieratuta dagoenean irekitzen da.",
                    },
                    event: {
                        label: "Gertaera osoa",
                        help: "Ez da hauteskunderik irekitzen hauteskunde guztiak hasieratu arte.",
                        warning:
                            "Hasieratu gabeko hauteskunde bakar batek hauteskunde guztiak itxita mantentzen ditu, baita programatutako irekieretan ere.",
                    },
                    postAndCountry: {
                        label: "Hauteskunde eta herrialde bakoitzeko",
                        help: "Hauteskunde bat irekitzen da haren azpiko herrialde (eremu) guztiak hasieratuta daudenean.",
                        warning:
                            "Hauteskunde bat itxita geratzen da, baita programatutako irekieran ere, haren azpiko herrialde guztiak hasieratu arte; herrialde bakoitza bere txostenarekin hasieratzen da.",
                    },
                },
                close: {
                    title: "Sinadurarik gabeko programatutako itxiera",
                    help: "Bozketa ixteko sinadurak behar direnean eta programatutako itxiera bat sinatutako konfigurazioan ez dagoenean.",
                    refuse: {
                        label: "Ukatu",
                        help: "Itxiera ez da exekutatzen; hauteskundearen sinatzaileek ixten dute bozketa beren sinadurekin.",
                    },
                    runAsSystem: {
                        label: "Exekutatu sistema gisa",
                        help: "Bozketa epemugan ixten da, eta programazioak sinadurarik gabe itxi duela erregistratzen da.",
                        warning:
                            "Sinatutako konfiguraziotik kanpoko programatutako itxierek inoren sinadurarik gabe ixten dute bozketa. Erregistroak eta dokumentuek hala adierazten dute.",
                    },
                },
                onSave: {
                    outcomes_zero:
                        "Programatutako trantsizio batek ere ez du bere emaitza aldatzen.",
                    outcomes_one:
                        "Programatutako trantsizio {{count}}ek bere emaitza aldatzen du. Berrikusi Programatutako Gertaerak atalean.",
                    outcomes_other:
                        "Programatutako {{count}} trantsiziok beren emaitza aldatzen dute. Berrikusi Programatutako Gertaerak atalean.",
                },
                saveError: "Ezin izan dira bozketaren bizi-zikloaren ezarpenak gorde.",
                publishedPerTarget: "Argitaratutako konfigurazioa, helburuka: {{values}}",
                publishedCount_one: "{{value}} ({{count}} helburu)",
                publishedCount_other: "{{value}} ({{count}} helburu)",
                savedWithoutPolicies:
                    "Hauteskunde-gertaera gorde da, baina bozketaren bizi-zikloaren ezarpenak ez: {{reason}}. Gorde berriro.",
            },
        },
        scheduledOutcome: {
            chip: {
                waitingForInitialization: "Hasieratzearen zain",
                runs: "Exekutatuko da",
                runsUnsigned: "Sinadurarik gabe exekutatuko da",
                refused: "Ukatuko da",
            },
            note: {
                waitingForInitialization: "Hasieratzearen zain",
                authorized: "{{code}} konfigurazioak baimenduta",
                noSignaturesNeeded: "Ez da sinadurarik behar",
                closesUnsigned: "Sinadurarik gabe ixten da",
                refused: {
                    initialization: "Beharrezko hasieratzea osatu gabe dago",
                    votingClose: "Bozketa ezin da itxiera-epearen ondoren ireki",
                    needsSignatures: "Sinatzaileen sinadurak behar ditu",
                    covered: "Ez dago sinatutako konfigurazioan",
                    unsignedClose: "Sinadurarik gabeko itxiera baztertu egiten da",
                    stricterCopy:
                        "Argitaratutako konfiguraziotik aldatu da, eta hark erabakitzen du oraindik",
                    defaults: "Oraindik ez da ezer argitaratu: balio lehenetsiak aplikatzen dira",
                },
                refusedWithStep: "{{reason}}. {{next}}",
            },
            why: {
                button: "Zergatik?",
                title: {
                    waitingForInitialization: "Zergatik dago hasieratzearen zain",
                    runs: "Zergatik exekutatuko den",
                    runsUnsigned: "Zergatik exekutatuko den sinadurarik gabe",
                    refused: "Zergatik ukatuko den",
                },
                checks: "Egiaztapenak",
                check: "Egiaztapena",
                current: "Uneko ezarpenak",
                published: "Argitaratutako konfigurazioa",
                verdict: "Ebazpena",
                allows: "Baimentzen du",
                blocks: "Blokeatzen du",
                deciding: "Egiaztapen erabakigarria",
                nextStep: "Hurrengo urratsa:",
                signedBy: "Sinatzaileak: {{names}}",
            },
            question: {
                initialization: "Beharrezko hasieratzea osatu al da?",
                votingClose: "Irekiera honek bozketaren itxiera-epea errespetatzen al du?",
                needsSignatures: "Ekintza honek sinadurak behar ditu?",
                covered: "Programazio zehatz hau sinatutako konfigurazioan dago?",
                unsignedClose: "Zer gertatzen da sinadurarik gabeko itxiera batekin?",
                stricterCopy:
                    "Uneko ezarpenak eta argitaratutakoak desberdinak dira? Zeinek erabakitzen du?",
                defaults: "Ba al dago ezer argitaratuta?",
            },
            check: {
                initialization: {
                    waiting:
                        "Uneko eta argitaratutako ezarpenek eskatutako hasieratze guztiak osatu behar dira.",
                },
                votingClose: {
                    passed: "Bozketa {{closes_at}} unean ixten da; irekiera hau ezin da une horretan edo geroago exekutatu.",
                },
                needsSignatures: {
                    yes: "Bai, {{signatures}} sinadura",
                    yes_one: "Bai, sinadura {{count}}",
                    yes_other: "Bai, {{count}} sinadura",
                    no: "Ez",
                },
                covered: {
                    overriddenBySignedPostRow:
                        "Sinatutako {{code}} konfigurazioak postu honen {{scheduled_event_id}} irekiera propioa erabiltzen du. Ekitaldi osorako irekiera ez da aplikatzen.",
                    yes: "Bai: {{code}} onarpena, aldatu gabe",
                    changed: "Ez: aldatu egin da {{code}} onarpenetik",
                    changedBy:
                        "Ez: {{edited_by}}(e)k editatu du {{edited_at}}(e)an, {{code}} onarpenaren ondoren",
                    notInApproval: "Ez: {{code}} onarpenak ez du barne hartzen",
                    noApproval: "Oraindik ez dago onartutako konfiguraziorik",
                    channelsChanged:
                        "Ez: hauteskundearen bozketa-kanalak aldatu dira {{code}} onarpenetik",
                    alreadyFired:
                        "Ez: {{code}} onarpenaren trantsizio hau {{fired_at}}(e)an exekutatu zen jada; berriro exekutatzeko sinadurak behar dira",
                    late: "Ez: 15 minutu baino gehiago igaro dira {{scheduled_date}}(e)tik ({{code}} onarpena); orain exekutatzeko sinadurak behar dira",
                },
                unsignedClose: {
                    refuse: "Ukatu",
                    runAsSystem: "Exekutatu sistema gisa",
                },
                stricterCopy: {
                    same: "Biak berdinak dira",
                    currentStricter: "Uneko ezarpenak zorrotzagoak dira: orain aplikatzen dira",
                    currentLooser:
                        "Uneko ezarpenak malguagoak dira: onartutako hurrengo argitalpenaren ondoren aplikatuko dira",
                    combined: "Bakoitza zorrotzagoa da balio batean: biak aplikatzen dira",
                },
                defaults: {
                    published: "{{published_at}}(e)an argitaratua",
                    nothingPublished:
                        "Ez dago ezer argitaratuta: balio lehenetsiak aplikatzen dira",
                    noSnapshot:
                        "{{published_at}}(e)an argitaratua, argitalpenek ezarpen hauek gorde aurretik: balio lehenetsiak aplikatzen dira",
                },
            },
            nextStep: {
                initialize:
                    "Osatu beharrezko hasieratzea. Planifikatzailea berriro saiatuko da bozketa itxi aurretik.",
                closed: "Irekiera hau ez da exekutatuko bozketa itxi ondoren.",
                none: "Ez da ekintzarik behar.",
                publishAndApprove: "Argitaratu eta onartu konfigurazioa.",
                requireConfigurationApproval:
                    "Ezarri Onartu konfigurazioa ekintzak sinadurak behar ditzan, eta ondoren argitaratu eta onartu konfigurazioa.",
                askSignersToOpen: "Eskatu hauteskundearen sinatzaileei bozketa irekitzeko.",
                askSignersToClose: "Eskatu hauteskundearen sinatzaileei bozketa ixteko.",
            },
            applies: {
                tightens: "Orain aplikatzen da eskuzko eta programatutako ekintzetan.",
                loosens:
                    "Orain aplikatzen da eskuzko ekintzetan; programatutako irekieretan eta itxieretan, onartutako hurrengo argitalpenaren ondoren.",
                tightensAndLoosens:
                    "Haren alde zorrotzagoa orain aplikatzen da eskuzko eta programatutako ekintzetan; alde malguagoa orain aplikatzen da eskuzko ekintzetan, eta programatutako irekieretan eta itxieretan onartutako hurrengo argitalpenaren ondoren.",
            },
        },
        messagingEvent: {
            tab: "Mezularitza",
            intro: "Gertaera honetako hautesleek kodeetarako eta jakinarazpenetarako aukera ditzaketen kanalak, eta bakoitzak zein kontutatik bidaltzen duen. Kontuak Ezarpenak > Mezularitza atalean kudeatzen dira.",
            readOnly:
                "Ezarpen hauek ikus ditzakezu. Aldatzeko messaging-config-write baimena behar da.",
            savingNote:
                "Gordetzean, izen-emate orriek Post bakoitzean eskaintzen dituzten kanalak ere eguneratzen dira.",
            save: "Gorde",
            saved: "Mezularitza-ezarpenak gorde dira.",
            saveRejected: "Ez dira mezularitza-ezarpenak gorde. Konpondu adierazitako arazoak.",
            saveError: "Ezin izan dira mezularitza-ezarpenak gorde.",
            accountLabel: "{{channel}} kontua",
            notUsed: "Erabili gabe",
            missingAccount: "Ez da kontua aurkitu",
            noAccount: "Gehitu lehenik kontu bat Ezarpenak > Mezularitza atalean",
            missing: "Falta da: {{blockers}}",
            purposeSwitch: "{{channel}}: {{purpose}}",
            sections: {
                channels: "Kanalak",
                templates: "Txantiloi onartuak",
                posts: "Kanalak Post-eko",
                postsCount: "Kanalak Post-eko ({{count}} Post)",
                delivery: "Entregaren egoera",
            },
            column: {
                channel: "Kanala",
                account: "Nondik bidaltzen du",
                purpose: "Helburua",
                language: "Hizkuntza",
                template: "Hornitzailearen txantiloia",
                status: "Egoera",
                post: "Post",
                key: "Mezu mota edo txantiloia",
                providerLanguage: "Hornitzailearen hizkuntza",
                voters: "Erabiltzen duten hautesleak",
                sent24h: "Bidaliak, azken 24 h",
                sent24hHelp:
                    "Azken 24 orduetan azken saiakera izan duen mezu oro, edozein egoeratan, hutsegindakoak barne. Egoera-zutabeek gertaerako mezu guztiak zenbatzen dituzte.",
            },
            outOfWindow: {
                utility:
                    "24 orduko leihotik kanpo, {{channel}} kanalak Txantiloi onartuak atalean jakinarazpenei lotutako utilitate-txantiloi onartuarekin bidaltzen ditu jakinarazpenak.",
            },
            messageTypes: {
                otp: "Egiaztapen kodea",
                otl: "Saioa hasteko esteka",
                enrollmentAccepted: "Izen-ematea onartuta",
                enrollmentAcceptedKiosk: "Izen-ematea onartuta (kioskoa)",
                enrollmentPending: "Izen-ematea onarpenaren zain",
                enrollmentRejected: "Izen-ematea baztertuta",
                passwordReset: "Pasahitza berrezartzea",
                temporaryPassword: "Aldi baterako pasahitza",
                contactChanged: "Harremanetarako metodoa aldatuta",
            },
            templates: {
                empty: "Aukeratu txantiloi onartuak bidaltzen dituen kontu bat, hala nola WhatsApp, Viber edo Messenger, bere txantiloiak hemen lotzeko.",
                help: "Aukeratu sistemako mezu mota bat edo Txantiloiak ataleko alias bat. Utzi hutsik helburu honetarako onartutako txantiloia lehenespenez erabiltzeko. Hizkuntza hauteslearen hizkuntza da. Hornitzailearen txantiloia txantiloiak hornitzailean duen izena edo IDa da. Hornitzailearen hizkuntza hornitzaileak txantiloi horretarako duen kodea da, hauteslearen hizkuntzatik desberdina denean: WhatsApp-ek txantiloi onartuaren kode zehatza behar du, adibidez en_US.",
                order: "Mezu bakoitzerako errenkada zehatzenak irabazten du: mezuaren errenkada hauteslearen hizkuntzan, gero mezuaren errenkada edozein hizkuntzatan, gero helbururako lehenetsia hauteslearen hizkuntzan, eta azkenik helbururako edozein lehenetsi.",
                noneRequired:
                    "{{channel}} kanalak txantiloi onartuak soilik bidaltzen ditu. Gehitu gutxienez txantiloi lehenetsi bat erabiltzen den helburu bakoitzerako.",
                noneOptional:
                    "Ez dago txantiloirik lotuta {{channel}} kanalerako. Elkarrizketa-leihotik kanpo jakinarazpenak bidaltzeko soilik behar dira.",
                row: "{{channel}} txantiloia, {{position}}.",
                keyDefault: "Helburu honetarako lehenetsia",
                add: "Gehitu {{channel}} txantiloia",
                remove: "Kendu {{channel}} txantiloia, {{position}}.",
                incomplete:
                    "Idatzi hizkuntza eta hornitzailearen txantiloia, edo kendu errenkada hau.",
                approval: {
                    APPROVED: "Onartua",
                    NOT_APPROVED: "Onartu gabea",
                    NOT_CHECKED: "Onarpena egiaztatu gabe",
                },
            },
            posts: {
                noChannels:
                    "Aktibatu kanal baten kodeak edo jakinarazpenak Post bakoitzaren kanalak aukeratzeko.",
                help: "Izen-emateak Post bakoitzeko hautesleei hemen markatutako kanalak erakusten dizkie.",
                restricted:
                    "{{count}} Post-ek {{total}} kanalak baino gutxiago eskaintzen dituzte.",
                allChannels:
                    "Post guztiek {{total}} kanalak eskaintzen dituzte; desmarkatu kanal bat funtzionatzen ez duen Post-ean.",
                search: "Bilatu Post-ak",
                cell: "{{post}}: {{channel}}",
                showing:
                    "{{total}} Post-etatik {{shown}} erakusten dira. Bilatu besteak aurkitzeko.",
            },
            delivery: {
                notConfigured: "Gertaera honek ez du eskaintzen",
                empty: "Ez da kanalik erabiltzen.",
                help: "Zenbaketak mezuko dira, azken saiakeraren egoeraren arabera. Onartua esan nahi du hornitzaileak mezua onartu duela, ez hautesleak jaso duela. Ezezaguna esan nahi du entrega ez dagoela oraindik berretsita; 24 ordu igarotakoan Ebatzi gabe gisa erakusten da, inoiz ez huts egindako gisa. Entrega-txostenik gabeko kontu batek entrega ez erabilgarri gisa erakusten du.",
                loadError: "Ezin izan dira mezuen zenbaketak kargatu.",
                noReceipts:
                    "Kontu honek ez du entrega-txostenik jasotzen; beraz, ezin da entrega erakutsi.",
                showFailed:
                    "Erakutsi {{channel}} kanalean huts egin duten mezuak Egunkariak atalean",
                noChannelHelp:
                    "Harremanetarako kanalik erregistratuta ez duten hautesleak. Haien jakinarazpenek huts egiten dute eta ez dira inoiz kanal baten barruan zenbatzen.",
                showFailedNoChannel:
                    "Erakutsi harremanetarako kanalik gabeko hautesleen mezu hutsak Egunkariak atalean",
            },
            error: {
                UNSUPPORTED_VERSION:
                    "Konfigurazio honek {{version}} bertsioa erabiltzen du, eta ez da onartzen.",
                DUPLICATE_CHANNEL: "{{channel}} behin baino gehiagotan dago konfiguratuta.",
                UNKNOWN_ACCOUNT: "{{channel}} kontua ez dago jada. Aukeratu beste kontu bat.",
                ACCOUNT_OF_ANOTHER_TENANT: "Hautatutako kontua beste maizter batena da.",
                ACCOUNT_CHANNEL_MISMATCH:
                    "Hautatutako kontuak ez du {{channel}} mezurik bidaltzen.",
                PURPOSE_NOT_READY:
                    "{{channel}}-ek ezin ditu oraindik {{purpose}} bidali. Falta da: {{blockers}}.",
                TEMPLATE_NOT_APPROVED:
                    "{{channel}} txantiloia ({{purpose}}, {{language}}) ez dago hornitzaileak onartuta.",
                TEMPLATE_BUTTON_WITHOUT_VALUE:
                    "{{channel}} txantiloiaren botoi batek ez du baliorik ({{purpose}}, {{language}}).",
                OUT_OF_WINDOW_NOT_SUPPORTED:
                    "{{channel}} kanalak ezin du elkarrizketa-leihotik kanpo bidali kontu honekin: ez du elkarrizketa-leihorik, edo bere jakinarazpenek dagoeneko txantiloi bat behar dute.",
                ELECTION_CHANNEL_NOT_ENABLED:
                    "{{election}}-ek {{channel}} eskaintzen du, eta gertaera honek ez du erabiltzen.",
                UNKNOWN_ELECTION: "{{election}} ez da gertaera honetako hauteskunde bat.",
                UTILITY_TEMPLATE_MISSING:
                    "{{channel}} kanalaren jakinarazpenek, 24 orduko leihotik kanpo, utilitate-txantiloi onartua behar dute. Lotu jakinarazpenei Txantiloi onartuak atalean.",
            },
            noReadPermission: "Ezarpen hauek irakurtzeko messaging-config-read baimena behar da.",
            chooseAccount: "Aukeratu lehenik kontu bat.",
            needsSavingAgain: "Konfigurazioa berriro gorde behar da.",
            needsSavingAgainHelp:
                "Aurreko biltegitik kopiatu zen, eta ez zituen gainditu gordetzean egiten diren egiaztapenak. Konpondu agertzen diren arazoak, eta gorde berriro.",
            missingTemplates: {
                title: "Mezu batzuk ez zaizkie hautesleei iritsiko",
                channel:
                    "{{channel}} kanalak txantiloi onartuak soilik bidaltzen ditu, eta ez du bat ere honetarako: {{messages}}. {{channel}} erabiltzen duten hautesleek ez dituzte mezu hauek jasoko.",
                help: "Gehitu txantiloi bat bakoitzarentzat Txantiloi onartuetan, edo xederako lehenetsi bat. Lehenetsia bere txantiloirik ez duen mezu orotan erabiltzen da; beraz, haren markatzaileek guztietarako balio behar dute.",
            },
        },
        messaging: {
            providerChoice: {
                accountsSimulated:
                    "Tokiko hornitzailea etiketa duten kontuek simulatutako mezuak bidaltzen dituzte.",
                local: "Tokiko hornitzailea",
                real: "Benetako hornitzailea",
                useLocal: "Erabili tokiko hornitzailea",
                forced: "Hedapen hau mezu guztiak tokiko hornitzailearen bidez bidaltzeko konfiguratuta dago.",
                forcedChannel:
                    "Inplementazio honek tokiko hornitzailea erabiltzen du kanal honetarako",
                accountSelected: "Kontu hau tokiko hornitzailea erabiltzeko konfiguratuta dago.",
                forcedChannels:
                    "Hedapen honek tokiko hornitzailea erabiltzen du {{channels}} kanaletan.",
                statusUnavailable:
                    "Ezin izan da egiaztatu hedapen honek tokiko hornitzailea behar duen.",
                switchNeedsCredentials: "Aldaketak kredentzialak behar ditu",
                keepCurrent: "Mantendu uneko hornitzailea",
            },
            channel: {
                EMAIL: "Posta elektronikoa",
                SMS: "SMS",
                WHATSAPP: "WhatsApp",
                VIBER: "Viber",
                MESSENGER: "Facebook Messenger",
            },
            provider: {
                AWS_SES: "Amazon SES",
                SMTP: "SMTP zerbitzaria",
                AWS_SNS: "Amazon SNS",
                WHATSAPP_CLOUD_API: "WhatsApp Cloud API (Meta)",
                MESSENGER_SEND_API: "Messenger Platform (Meta)",
                VIBER_INFOBIP: "Viber Business Messages (Infobip)",
                WHATSAPP_INFOBIP: "WhatsApp Business (Infobip)",
                CONSOLE: "Kontsola (jada ez da onartzen)",
                HTTP_API: "HTTP API pertsonalizatua (jada ez da onartzen)",
            },
            purpose: {
                OTP: "Kodeak",
                NOTICE: "Jakinarazpenak",
            },
            state: {
                QUEUED: "Ilaran",
                ACCEPTED: "Onartua",
                DELIVERED: "Entregatua",
                FAILED: "Huts egin du",
                UNKNOWN: "Ezezaguna",
                UNRESOLVED: "Ebatzi gabe",
            },
            stateHelp: {
                QUEUED: "Hornitzaileari emateko zain.",
                ACCEPTED:
                    "Hornitzaileak mezua onartu du. Horrek ez du esan nahi hautesleak jaso duenik.",
                DELIVERED: "Hornitzaileak mezua entregatu dela jakinarazi du.",
                FAILED: "Hornitzaileak berretsi du mezua ez dela entregatu.",
                UNKNOWN: "Entrega ez dago oraindik berretsita.",
                UNRESOLVED:
                    "Ezin izan da entrega 24 orduren barruan berretsi. Horrek ez du esan nahi huts egin duenik.",
            },
            blocker: {
                UNCHECKED: "Egiaztatu gabe uneko zenbakirako, orrirako edo igorlerako",
                NOT_CONNECTED: "Konektatu gabe",
                UNSUPPORTED_PURPOSE: "Hornitzaile honek ez du onartzen",
                NEEDS_PROVIDER_APPROVAL: "Hornitzailearen onarpena behar du",
                NEEDS_PRODUCTION_ACCESS: "Ekoizpen-sarbidea behar du",
                NEEDS_APPROVED_TEMPLATE: "Txantiloi onartua behar du",
                UNSUPPORTED_PROVIDER: "Hornitzaile ez onartua: ordeztu kontu hau",
                CALLBACK_NOT_CONFIGURED: "Itzulera-helbidea ez dago konfiguratuta",
                FAKE_PROVIDER_NOT_CONFIGURED: "Inplementazio honek ez du tokiko hornitzailerik",
                REPORT_CREDENTIALS_MISSING: "Txostenen kredentzialak sortu gabe",
            },
            readiness: {
                connected: "Konektatuta",
                notConnected: "Konektatu gabe",
                readyOtp: "Kodeetarako prest",
                readyNotice: "Jakinarazpenetarako prest",
                notReady: "Ez dago prest",
                lastCheck: "Egiaztatua: {{date}}",
                neverChecked: "Oraindik egiaztatu gabe",
            },
            approval: {
                PENDING: "Hornitzailearen onarpenaren zain",
                CONFIRMED: "Hornitzailearen onarpena berretsita",
            },
            credential: {
                ACCESS_TOKEN: "Sarbide-tokena",
                APP_SECRET: "Aplikazioaren sekretua",
                VERIFY_TOKEN: "Egiaztatze-tokena",
                API_KEY: "API gakoa",
                SMTP_PASSWORD: "Pasahitza",
                AWS_ACCESS_KEY_ID: "AWS sarbide-gakoaren IDa",
                AWS_SECRET_ACCESS_KEY: "AWS sarbide-gako sekretua",
                REPORT_USERNAME: "Txostenen erabiltzaile-izena",
                REPORT_PASSWORD: "Txostenen pasahitza",
            },
            deliveryUnavailable: "Entrega ez dago erabilgarri",
            templateButtons: {
                title: "Txantiloiaren botoiak",
                help: "Txantiloiaren botoiak bidaltzeko balioak, txantiloian agertzen diren ordenan. {{code}} bidaltzen den kodearekin ordezten da.",
                choice: {
                    DEFAULT: "Helbururako lehenetsiak",
                    CUSTOM: "Txantiloi honetarako ezarriak",
                },
                type: "Botoi mota",
                parameter: "Balioa",
                add: "Gehitu botoia",
                remove: "Kendu botoia",
                none: "Botoirik ez",
                required: "Idatzi balio bat",
                types: {
                    URL: "URLa (kodea kopiatu edo esteka)",
                    QUICK_REPLY: "Erantzun azkarra",
                },
            },
            templates: {
                noMethod: "Aukeratu gutxienez metodo bat txantiloirako.",
                parameters: "Txantiloiaren parametroak",
                parametersHelp:
                    "Txantiloi onartuaren leku-marka bakoitza zerk betetzen duen, ordenan, adibidez user.first_name edo vote_url. Parametro izendunak dituen txantiloi baterako idatzi @izena=balioa, adibidez @first_name=user.first_name; beste edozein sarrera posizionala da.",
                parameter: "{{position}}. parametroa",
                removeParameter: "Kendu {{position}}. parametroa",
                addParameter: "Gehitu parametroa",
                noAccount:
                    "Oraindik ez dago {{channel}} konturik. Gehitu bat Ezarpenak > Mezularitza atalean zein hizkuntza dauden onartuta ikusteko.",
                account: "Kontua",
                approvalTitle: "Txantiloi onartuak",
                language: "Hizkuntza",
                approvalFor: "Onartua honetarako: {{purpose}}",
                approved: "Onartua",
                notApproved: "Onartu gabea",
                approvalHelp:
                    "Onarpenak hornitzailetik datoz eta kontuaren konexio-egiaztapenak eguneratzen ditu.",
                messengerIntro:
                    "Hautesleak azken mezua bidali eta 24 orduko epean, Messenger-ek beheko testua bidaltzen du.",
                messengerMessage: "24 orduko epeko mezua",
                messengerWindow:
                    "Gordetako Messenger hartzaile bat ez da bidaltzeko baimena. 24 orduko leihotik kanpo jakinarazpen hau behean ezarritako edo hauteskunde-gertaeran lotutako utilitate-txantiloi onartuarekin bidaltzen da; halakorik gabe ez da bidaltzen, eta hutsegitea bere arrazoiarekin erakusten da. Utilitate-mezuek page_utility_messaging baimena eta orrian onartutako UTILITY txantiloi bat behar dituzte.",
                intro: {
                    WHATSAPP:
                        "WhatsApp-ek Meta-k WhatsApp Business kontuarentzat onartutako txantiloiak soilik bidaltzen ditu. Mezuak txantiloi onartuarekin bat etorri behar du; aukeratu zerk betetzen dituen parametroak.",
                    VIBER: "Viber kontu batek Viber bazkideak onartutako txantiloiak edo testu librea bidaltzen ditu. Txantiloi onartuekin, mezuak txantiloiarekin bat etorri behar du; aukeratu zerk betetzen dituen parametroak. Testu librearekin, beheko testua dagoen bezala bidaltzen da.",
                },
                approvedWording: "Testu onartua",
                approvedWordingHelp:
                    "Txantiloi onartuaren kopia bat, aurrebista gisa erabilia. Hemen aldatzeak ez du aldatzen hornitzaileak bidaltzen duena.",
                buttonsHelp:
                    "Infobip bidezko WhatsApp-ek erabiltzen ditu goiko hornitzailearen txantiloiarekin. Hura gabe, gertaeraren txantiloia eta haren botoiak erabiltzen dira.",
                viberWording: "Testua",
                viberWordingHelp:
                    "Testu librea bidaltzen duen kontu batek testu hau dagoen bezala bidaltzen du. Txantiloi onartuekin, txantiloiaren kopia bat da, aurrebista gisa erabilia, eta ez du aldatzen bidaltzen dena.",
                sendsWrittenText:
                    "Kontu honek testu librea bidaltzen du: goiko testua dagoen bezala bidaltzen da eta ez du txantiloi onarturik behar.",
                providerTemplateTitle: "Hornitzailearen txantiloia",
                providerTemplateHelp:
                    "Aukerakoa. Txantiloi onartuak hornitzailean duen izena edo IDa. Hutsik badago, txantiloi honen aliasari lotutako hauteskunde-gertaeraren txantiloia erabiltzen da, edo gertaeraren helbururako lehenetsia.",
                providerTemplate: "Hornitzailearen txantiloiaren izena edo IDa",
                providerLanguage: "Hornitzailearen hizkuntza-kodea",
                providerLanguageHelp: {
                    WHATSAPP:
                        "Erabili onartutako WhatsApp txantiloiaren hizkuntza-kode zehatza, adibidez en edo en_US. Eskualde-kodea txantiloia kode horrekin onartu bazen soilik behar da.",
                    VIBER: "Viber hornitzaileak txantiloia ezagutzeko erabiltzen duen hizkuntza-kodea, behar duenean.",
                    MESSENGER:
                        "Onartutako utilitate-txantiloiaren hizkuntza-kodea, adibidez en_US.",
                },
                noReadPermission: "Kontuak irakurtzeko messaging-config-read baimena behar da.",
            },
            send: {
                eachVoter: "Hautesle bakoitzaren kanala",
                eachVoterHelp:
                    "Hautesle bakoitzak mezu bat jasotzen du bere kanalean. Entregak huts egiten badu, kanal berean berriro saiatzen da, eta hutsegitea gertaeraren Mezularitza fitxan erakusten da. Berretsi gabeko entrega Ezezaguna gisa erakusten da.",
                channelColumn: "Kanala",
                sendsFrom: "Honetatik bidaltzen da",
                noAccount: "Konturik ez",
                missingContent: "Jakinarazpen honek ez du edukirik honetarako: {{channels}}.",
                approvedTemplateHelp:
                    "{{channel}} txantiloiak hornitzaileak onartu dituenez, haien testua, hornitzailearen txantiloia eta hizkuntza ezin dira hemen aldatu. Hautatu gordetako beste txantiloi bat onartutako beste eduki bat erabiltzeko.",
                voters: "Hautesleak",
                environment: "Instalazioaren igorle lehenetsia",
                noNoticeChannels:
                    "Gertaera honen mezularitza-ezarpenek ez dute jakinarazpenik aktibatzen inolako kanaletan, beraz, hautesle batek ere ez luke jakinarazpen hau jasoko. Aktibatu kanal baten jakinarazpenak gertaeraren Mezularitza fitxan.",
                noReadPermission:
                    "Hautesle bakoitzaren kanala erakusteko messaging-config-read baimena behar da. Hautesle bakoitzak bere kanalean jasotzen du jakinarazpena hala ere.",
            },
            audience: {
                notOfferedRow:
                    "Hautesle hauen Post-etako batek ere ez du kanal hau eskaintzen jakinarazpenetarako, beraz haietako inork ez du jasotzen: {{reason}}.",
                willSend: "Jakinarazpena jasoko dute: {{willSend}}",
                selectedTimedOut:
                    "Hautatutako hautesleak zenbatzeak gehiegi iraun du, beraz ez da zenbaketarik erakusten. Hautesle bakoitzak bere kanaletik jasotzen du jakinarazpena hala ere.",
                notSent: "Ez da bidaltzen",
                deletedAccount: "Ezabatutako kontua",
                notOffered: "Haietako {{notOffered}}k ez dute jasotzen: {{reason}}.",
                noAccountHelp:
                    "Ez dago kanal honetan bidaltzen duen konturik; beraz, hautesle hauen abisuek huts egiten dute: {{reason}}.",
                noChannelHelp:
                    "Hautesle hauek ez dute harremanetarako kanalik erregistratuta. Ez dute ezer jasotzen, eta bakoitza huts egindako gisa agertzen da: {{reason}}.",
                total: "Audientzia honetako hautesleak: {{total}}",
                loadError:
                    "Ezin izan da hautesle kopurua kargatu. Hautesle bakoitzak bere kanalean jasotzen du jakinarazpena hala ere.",
            },
            voterCount: {
                countedAt: "Zenbatua: {{time}}.",
                never: "Oraindik ez da zenbatu.",
                pending: "Birzenbaketa bat bidean dago.",
                timedOut: "Azken birzenbaketak gehiegi iraun du eta gelditu egin da.",
                failed: "Azken birzenbaketak huts egin du.",
                previous: "Erakutsitako zenbaketak aurrekoarenak dira.",
                recount: "Berriro zenbatu",
                recountAsked:
                    "Birzenbaketa eskatu da. Zenbaketak amaitzen denean eguneratuko dira.",
                recountAlreadyAsked: "Birzenbaketa bat bidean dago dagoeneko.",
                recountError: "Ezin izan da birzenbaketa eskatu.",
                loadError: "Ezin izan dira hautesleen zenbaketak kargatu.",
            },
            volumes: {
                title: "Hileko bolumenak",
                intro: "Hilero hornitzaile bati emandako saiakerak kanalaren, bidalketa-kontuaren, helmuga-herrialdearen eta fakturazio-kategoriaren arabera, hornitzaileen fakturak bateratzeko. Saiakera bakoitza egin zen hilabetean zenbatzen da, beraz berriro saiatzeak berriro zenbatzen du. Fakturazio-kategoria bidaltzean espero zena da, edo hornitzaileak jakinarazitakoa; saiakera fakturagarria den hornitzaileak jakinarazitakoa da. Ez da preziorik erakusten.",
                month: "Hilabetea",
                monthHelp: "Hilabeteak UTC orduan zenbatzen dira.",
                loading: "Hileko bolumenak kargatzen",
                loadError: "Ezin izan dira bolumenak kargatu.",
                empty: "Ez zaio saiakerarik eman hornitzaileri {{month}} hilabetean.",
                noPermission:
                    "Bolumenak ikusteko messaging-account-read edo messaging-config-read baimena behar da.",
                notReported: "Jakinarazi gabe",
                deploymentOrDeleted: "Instalazioaren igorlea edo ezabatutako kontu bat",
                category: {
                    AUTHENTICATION: "Autentifikazioa",
                    UTILITY: "Erabilgarritasuna",
                    SERVICE: "Zerbitzua",
                    TRANSACTIONAL: "Transakzionala",
                    EMAIL: "Posta elektronikoa",
                },
                billableYes: "Fakturagarria",
                billableNo: "Ez fakturagarria",
                total: "Saiakera guztiak",
                column: {
                    account: "Nondik bidalia",
                    country: "Helmuga-herrialdea",
                    category: "Fakturazio-kategoria",
                    billable: "Fakturagarria",
                    messages: "Saiakerak",
                },
            },
            voter: {
                listChannel: "Mezularitza kanala",
                title: "Mezularitza",
                notSet: "Ezarri gabe",
                channel: "Kanala",
                destination: "Hona bidaltzen da",
                messengerPage: "Messenger orria",
                consent: "Onespena",
                lastFailure: "Azken hutsegitea",
                noFailure: "Bat ere ez",
                failureNeedsPermission: "messaging-config-read baimenarekin erakusten da.",
                noChannel: "Ez dago kontakturik erregistratuta",
                notConfirmed: "Entrega berretsi gabe",
                notConfirmedHelp:
                    "Entrega oraindik berretsi gabe duen azken mezua. 24 orduren buruan Ebatzi gabe gisa agertzen da, eta horrek ez du esan nahi huts egin duenik.",
            },
            logs: {
                channel: "Kanala",
                status: "Egoera",
                statusAsLogged:
                    "Sarrera idatzi zeneko egoera; uneko egoerak messaging-config-read baimena behar du.",
            },
            stats: {
                sent: {
                    WHATSAPP: "Bidalitako WhatsApp mezuak",
                    VIBER: "Bidalitako Viber mezuak",
                    MESSENGER: "Bidalitako Messenger mezuak",
                },
            },
            reason: {
                REAL_CREDENTIALS_CHECK:
                    "Benetako kredentzialak benetako hornitzailearekin soilik egiazta daitezke",
                CANDIDATE_REFUSED:
                    "Kredentzial berriek ez dute konektatu: aurrekoak mantentzen dira",
                ACCOUNT_IN_USE:
                    "Hauteskunde-gertaera baten mezularitza-ezarpenek erabiltzen dute: kendu hortik lehenik",
                NUMBER_CHANGED:
                    "Hautesle batek WhatsApp zenbakia aldatu du: eskatu kontaktua berriro egiaztatzeko",
                IDENTITY_CHANGED:
                    "Kontuaren bidaltze-identitatea aldatu da: berriro egiaztatzen da",
                TEMPLATES_NOT_READ: "Ezin izan dira hornitzailearen txantiloiak irakurri",
                PARTNER_LOGIN_REFUSED: "Infobip-ek kontuaren API gakoa baztertu du",
                NO_PAGES_MESSAGING: "Orriaren tokenak ez du pages_messaging baimena",
                NOT_SUBSCRIBED: "Aplikazioa ez dago orrira harpidetuta",
                NUMBER_STATUS_NOT_READ: "Ezin izan da zenbakiaren egoera irakurri",
                CALLBACK_NOT_CONFIGURED: "Itzulera-helbidea ez dago konfiguratuta",
                FAKE_PROVIDER_NOT_CONFIGURED: "Inplementazio honek ez du tokiko hornitzailerik",
                UNSUPPORTED_PROVIDER: "Hornitzaile ez onartua: ordeztu kontu hau",
                CREDENTIALS_FOLLOW_ENDPOINT: "Idatzi berriro kredentzialak helbide berrirako",
                NO_CONTACT_CHANNEL: "Ez dago harremanetarako kanalik",
                NOT_RETRYABLE_NO_TEMPLATE: "Ezin da berriro saiatu: ez dago gordetako txantiloirik",
                CHANNEL_NOT_OFFERED_FOR_NOTICES: "Kanala ez dago jakinarazpenetarako eskainita",
                CHANNEL_NOT_OFFERED_FOR_CODES: "Kanala ez dago kodeetarako eskainita",
                NO_CONTENT_FOR_CHANNEL: "Ez dago edukirik kanalerako",
                NO_ACCOUNT_FOR_CHANNEL: "Ez dago bidalketa-konturik kanalerako",
                INVALID_DESTINATION: "Helmuga baliogabea kanalerako",
                NOT_RETRYABLE_PROTECTED_FIELDS: "Ezin da berriro saiatu: eremu babestuak ditu",
                REPORTED_TOO_LATE: "Beranduegi jakinarazi da berriro saiatzeko",
                CHANNEL_CHANGED: "Hauteslearen kanala aldatu da: ez da berriro saiatzen",
                WORKER_STOPPED_BEFORE_SENDING: "Prozesua bidali aurretik gelditu da",
                WORKER_STOPPED_AFTER_SENDING: "Prozesua emaitza erregistratu aurretik gelditu da",
                CODE_EXPIRED_BEFORE_SENDING: "Kodea iraungi egin da bidali ahal izan aurretik",
                CODE_EXPIRED_UNCONFIRMED: "Kodea iraungi egin da entrega berretsi aurretik",
                CODE_REPLACED_UNCONFIRMED: "Kode berriago bat bidali da hau berretsi aurretik",
                CAPACITY_BUSY: "Ez da bidali: kontuak denbora luzeegia eman du bidalketa-mugan",
                PROVIDER_ANSWER_LATE:
                    "Hornitzaileak ez du garaiz erantzun: baliteke mezua bidali izana",
                UNRESOLVED: "Ezin izan da entrega berretsi",
                SELECTED_WITHOUT_VOTERS: "Hautatu hautesle bat gutxienez",
                WRONG_RECIPIENT_KIND: "Helmuga ez da kanal honek bidaltzen duen motakoa",
                UNSUPPORTED_PURPOSE: "Hornitzaileak ez du mota honetako mezurik bidaltzen",
                MISSING_APPROVED_TEMPLATE: "Ez dago mezu honetarako txantiloi onarturik",
                OUTSIDE_CONVERSATION_WINDOW: "Elkarrizketa-leihotik kanpo",
                DESTINATION_NOT_ALLOWED: "Kontu honek ez du helmugaren herrialdera bidaltzen",
                CODE_EXPIRED: "Kodea iraungi egin da",
                MISSING_CODE: "Ez dago bidaltzeko koderik",
                ENDPOINT_NOT_HTTPS: "Hornitzailearen helbideak https:// hasiera izan behar du",
                PROVIDER_CODE: "Hornitzailearen errore-kodea: {{code}}",
                CHECK_DROPPED:
                    "Kontua aldatu egin da egiaztatzen ari zen bitartean: egiaztatu berriro",
                ACCOUNT_NOT_READY: "Ez da bidali: kontua ez dago prest ({{blocker}})",
                PROVIDER_UNREACHABLE: "Ezin izan da hornitzailearekin konektatu",
                PROVIDER_STATUS: "Hornitzaileak {{status}} egoerarekin erantzun du",
                MISSING_CREDENTIAL: "Kredentziala falta da: {{credential}}",
                PROVIDER_CHECK_FAILED: "Hornitzailearen egiaztapenak huts egin du: {{detail}}",
                NUMBER_STATUS: "Zenbakiaren egoera {{status}} da",
                NUMBER_NAME_STATUS: "Zenbakiaren izen ikusgaiaren egoera {{status}} da",
                NUMBER_IN_SANDBOX: "Zenbakia sandbox moduan dago",
                NUMBER_NOT_VERIFIED: "Zenbakiaren kodea ez dago egiaztatuta",
                SMS_SANDBOX: "Kontua SMSen sandboxean dago",
                SES_SANDBOX: "Kontua SESen sandboxean dago",
                SES_SENDING_DISABLED: "Bidalketa desgaituta dago kontu honetan",
                SMTP_REFUSED:
                    "SMTP zerbitzaria ez dago eskuragarri edo kredentzialak baztertu ditu",
                TOKEN_INVALID: "Sarbide-tokena ez da baliozkoa edo iraungi egin da",
                TOKEN_CANNOT_SEND: "Sarbide-tokenak ez du bidaltzeko baimenik",
                TOKEN_NOT_CHECKED: "Ezin izan da sarbide-tokena egiaztatu",
                APP_SECRET_REFUSED: "Metak aplikazioaren sekretua baztertu du",
                APP_SECRET_NOT_CHECKED: "Ezin izan da aplikazioaren sekretua egiaztatu",
                RETRY_NOT_PREPARED: "Ezin da berriro saiatu: ezin izan da mezua berriro prestatu",
                NOT_THE_VOTERS_CHANNEL: "Ez da hauteslearen kanala",
                REPORT_CREDENTIALS_MISSING:
                    "Sortu txostenen kredentzialak eta sortu Infobip-eko harpidetza",
                CALLBACK_NOT_HTTPS: "Itzulera-helbideak https izan behar du",
                UNKNOWN_ACCOUNT:
                    "Kontu hau jada ez dago: baliteke beste fitxa batean ezabatu izana. Kargatu berriro zerrenda.",
                INTERNAL_ERROR: "Zerbitzariak ezin izan du eskaera osatu. Saiatu berriro geroago.",
                VERIFY_TOKEN_GENERATED: "Egiaztatze-tokena sistemak sortzen du; ez da sartzen",
                CREDENTIAL_GENERATED: "{{credential}}: sistemak sortzen du; ez da sartzen",
                CREDENTIAL_NOT_USED: "{{provider}} kontuek ez dute {{credential}} erabiltzen",
                CREDENTIAL_EMPTY: "{{credential}} ezin da hutsik egon",
                NO_REPORT_CREDENTIALS: "{{provider}} kontuek ez dute txostenen kredentzialik",
                UNKNOWN_AUDIENCE: "Hartzaile-hautapen ezezaguna",
                INVALID_MONTH: "Hilabetea UUUU-HH gisa idatzi behar da",
                INVALID_SUPPORT_REFERENCE: "Ez da laguntza-erreferentzia bat",
                MESSENGER_PAGE_CHANGED:
                    "Ez da bidali: hauteslea Messengerreko beste orri batekin dago konektatuta",
            },
        },
        messagingAccounts: {
            status: {
                title: "Hornitzailearen egoera",
                daily: "Kontuak egunean behin egiaztatzen dira, eta konexioa egiaztatzen duzun bakoitzean.",
                unchecked:
                    "Zenbakia, orria edo igorlea aldatu da azken egiaztapenetik. Kontua berriro egiaztatu arte, haren bidezko kodeek eta jakinarazpenek huts egiten dute prest ez dagoelako; proba-mezua, ordea, bidaltzen da.",
                notReported: "Jakinarazi gabe",
                yes: "Bai",
                no: "Ez",
                token: "Sarbide-tokena",
                tokenExpires: "Baliozkoa · {{date}} iraungiko da",
                tokenNoExpiry: "Baliozkoa · ez da iraungitzen",
                tokenInvalid: "Ez da baliozkoa",
                missingScopes: "Baimenak falta dira: {{scopes}}",
                numberStatus: "Zenbakiaren egoera",
                nameStatus: "Bistaratzeko izena: {{status}}",
                qualityRating: "Kalitate-balorazioa",
                quality: {
                    GREEN: "Altua",
                    YELLOW: "Ertaina",
                    RED: "Baxua",
                    UNKNOWN: "Ezezaguna",
                },
                messagingLimit: "Mezu-muga",
                pagesMessaging: "Bidaltzeko baimena (pages_messaging)",
                subscribed: "Aplikazioa orrira harpidetuta",
                getStarted: "Hasi botoia",
                getStartedMissing:
                    "Botoirik gabe, orriari inoiz idatzi ez dioten hautesleek ezin dute haien kodea dakarren elkarrizketa hasi.",
                partnerLogin: "Bazkidearen saio-hasiera",
                appSecret: "Aplikazioaren sekretua",
                notChecked: "Ezin izan da egiaztatu",
                numberQualityWarning:
                    "Metaren kalitate-abisu bat: zenbakiak bidaltzen jarraitzen du, baina kalitate baxuak mezu-muga jaitsi dezake.",
                accepted: "Onartua",
                refused: "Baztertua",
                callback: "Itzulera-helbidea",
                callbackReady: "Konfiguratuta",
                approvalFromCheck: "Hornitzailearen egiaztapenak jakinarazia",
                approvalEntered:
                    "Administratzaile batek sartua: hornitzailearen egiaztapenak ez du jakinarazi",
                approvalEnteredHelp:
                    "Hornitzailearen egiaztapenak onarpena jakinarazi arte bakarrik erabiltzen da.",
                templates: {
                    title: "Hornitzailearen txantiloiak",
                    none: "Txantiloirik ez",
                    name: "Txantiloia",
                    language: "Hizkuntza",
                    category: "Kategoria",
                    status: "Egoera",
                    entered:
                        "Viber txantiloiak administratzaile batek sartzen ditu Txantiloi onartuak atalean: bazkideak ez du txantiloiak onartzeko APIrik.",
                },
                templateCategory: {
                    AUTHENTICATION: "Autentifikazioa",
                    UTILITY: "Erabilgarritasuna",
                    MARKETING: "Marketina",
                },
                templateStatus: {
                    APPROVED: "Onartua",
                    PENDING: "Berrikusten",
                    REJECTED: "Baztertua",
                    PAUSED: "Pausatuta",
                    DISABLED: "Desgaituta",
                },
                numberChanges: {
                    title: "WhatsApp zenbakia aldatu duten hautesleak",
                    description:
                        "WhatsApp-ek zenbaki-aldaketa hauek jakinarazi ditu. Eskatu hautesle hauei kontaktua berriro egiaztatzeko; ez da ezer automatikoki aldatu.",
                    item: "{{old}} zenbakia {{new}} bihurtu zen ({{date}}).",
                    voters: "Hautesleak: {{voters}}",
                    noVoters:
                        "Ez dago kontu honen mezurik aurreko zenbakian jaso duen hautesle bakar bat ere.",
                },
            },
            tab: "MEZULARITZA",
            description:
                "Hautesleei beren kodeak eta jakinarazpenak bidaltzen dizkieten kontuak. Hauteskunde-gertaera bakoitzak kanal bakoitzeko kontua aukeratzen du; gertaera berriak kontu lehenetsiarekin hasten dira.",
            list: {
                title: "Bidalketa-kontuak",
                add: "Gehitu kontua",
                loading: "Kontuak kargatzen",
                loadError: "Ezin izan dira bidalketa-kontuak kargatu.",
                empty: "Oraindik ez dago bidalketa-konturik.",
            },
            column: {
                channel: "Kanala",
                name: "Kontua",
                sender: "Honela bidaltzen du",
                provider: "Hornitzailea",
                default: "Lehenetsia",
                isDefault: "Kontu lehenetsia",
                lastCheck: "Azken egiaztapena",
                actions: "Ekintzak",
            },
            action: {
                edit: "Editatu",
                editNamed: "Editatu {{name}}",
                view: "Ikusi",
                viewNamed: "Ikusi {{name}}",
                check: "Egiaztatu konexioa",
                checkNamed: "Egiaztatu {{name}} kontuaren konexioa",
                test: "Bidali proba-mezua",
                testNamed: "Bidali proba-mezu bat {{name}} kontutik",
                delete: "Ezabatu",
                deleteNamed: "Ezabatu {{name}}",
            },
            check: {
                done: "{{name}} egiaztatu da. Bere egoera eguneratuta dago.",
                error: "Ezin izan da {{name}} egiaztatu.",
            },
            delete: {
                refused: "Kontua ez da ezabatu: {{reason}}",
                title: "Ezabatu kontua",
                body: "{{name}} ezabatu? Erabiltzen duten hauteskunde-gertaerek bere kanaletik bidaltzeari utziko diote.",
                success: "Kontua ezabatu da",
                error: "Ezin izan da kontua ezabatu.",
            },
            editor: {
                addTitle: "Gehitu kontua",
                editTitle: "Editatu {{channel}} kontua",
                subtitle:
                    "Hautesleek kontu honen kodeak eta jakinarazpenak jasotzen dituzte hura erabiltzen duten kanaletan.",
                channel: "Kanala",
                provider: "Hornitzailea",
                save: "Gorde",
                cancel: "Utzi",
                close: "Itxi",
                channelHelp: "Ezin da aldatu kontua sortu ondoren.",
                saveAnyway: "Gorde hala ere",
                saveAnywayHelp:
                    "Gorde hala ere aukerak kredentzial berriak gordetzen ditu hornitzailearekin egiaztatu gabe. Kontua dagoen bezala geratzen da berriro egiaztatu arte: egiaztatu hornitzailearekin konektatu ahal denean.",
            },
            field: {
                name: "Kontuaren izena",
                from_address: "Igorlearen helbidea",
                from_name: "Igorlearen izena",
                region: "AWS eskualdea",
                notification_topic_arn: "Entrega-jakinarazpenen gaia (SNS ARN)",
                server_url: "Zerbitzaria eta ataka",
                sender_id: "Igorlearen IDa",
                origination_number: "Jatorri-zenbakia",
                business_account_id: "WhatsApp Business kontuaren IDa",
                phone_number_id: "Telefono-zenbakiaren IDa",
                display_phone_number: "Zenbakia",
                display_name: "Bistaratzeko izena",
                api_version: "Graph API bertsioa",
                page_id: "Facebook orriaren IDa",
                page_name: "Orriaren izena",
                page_username: "Orriaren erabiltzaile-izena",
                base_url: "APIaren oinarrizko URLa",
                sender_number: "Igorlearen zenbakia",
                sender: "Igorlearen izena",
                provider_approval: "Hornitzailearen onarpena",
                is_default: "{{channel}} kontu lehenetsia hauteskunde-gertaera berrietarako",
                api_base_url: "Graph API oinarrizko URLa",
            },
            fieldHelp: {
                from_address:
                    "Hautesleek ikusten duten helbidea. Bere domeinuak hornitzailearekin egiaztatuta egon behar du.",
                notification_topic_arn:
                    "SESek entrega- eta errebote-gertaerak argitaratzen dituen SNS gaia. Beste edozein gairen jakinarazpenak baztertu egiten dira.",
                sender_id:
                    "Gehienez 11 letra eta digitu. Herrialde batzuek erregistroa eskatzen dute.",
                origination_number:
                    "Igorlearen IDaren ordez erabiltzen da herrialde batek zenbaki bat eskatzen duenean.",
                phone_number_id: "Mezuak bidaltzen diren zenbakia.",
                display_name: "Metak zenbakirako onartutako bistaratzeko izena.",
                page_username:
                    "Hautesleek beren kodea lortzeko irekitzen duten m.me estekan erabiltzen da.",
                api_version: "Adibidez, v23.0.",
                base_url: "Kontuaren Infobip APIaren oinarrizko URLa.",
                sender_number:
                    "Infobip-en erregistratutako WhatsApp zenbakia, nazioarteko formatuan, adibidez 447796344125.",
                sender: "Hautesleek ikusten duten igorle onartua.",
                provider_approval:
                    "Meta-k gobernuen WhatsApp mezularitza onartutako akordio baten bidez soilik baimentzen du. Aukeratu Hornitzailearen onarpena berretsita Meta-k kontu honetarako onartu duenean; bitartean, ezin dira kodeak eta jakinarazpenak gaitu kontu honetan.",
                api_base_url:
                    "Graph API Meta-rena ez denean soilik, adibidez soluzio-hornitzaile baten amaiera-puntua. Hutsik badago, Meta-rena erabiltzen da.",
            },
            error: {
                REQUIRED: "Derrigorrezkoa",
                NOT_A_COUNT: "Idatzi zenbaki oso bat",
                AT_LEAST_ONE: "Sartu 1 edo gehiago",
                OTP_ABOVE_TOTAL: "Ezin du segundoko mezuen kopurua gainditu",
                INVALID_CALLING_CODE:
                    "Idatzi 1etik 3 digitura bitarteko herrialde-aurrezenbakiak, adibidez 63",
                DUPLICATE_LANGUAGE:
                    "Hizkuntza honek badu dagoeneko txantiloi bat helburu honetarako",
                NOT_A_URL: "Idatzi https:// hasten den helbide bat",
                UNSUPPORTED_PROVIDER: "Hornitzaile ez onartua: ordeztu kontu hau",
                CREDENTIALS_FOLLOW_ENDPOINT: "Idatzi berriro kredentzialak helbide berrirako",
            },
            warning: {
                pageChangeCount:
                    "{{page}} orriarekin konektatuta dauden eta berriro konektatu beharko duten hautesleak: {{count}}.",
                pageChangeCounting: "Orriarekin konektatutako hautesleak zenbatzen…",
                pageChangeCountError:
                    "Ezin izan da orriarekin konektatutako hautesleen kopurua irakurri.",
                recheck:
                    "Gordetzean, kontua berriro egiaztatzen da atzeko planoan. Egiaztapen horrek ondo amaitu arte, haren bidezko kodeek eta jakinarazpenek huts egiten dute prest ez dagoelako; proba-mezua, ordea, bidaltzen da.",
                pageChange:
                    "Messenger elkarrizketak orri batenak dira. Orria aldatu ondoren, ez zaie koderik ez jakinarazpenik bidaltzen {{page}} orriarekin konektatutako hautesleei, berriro konektatu arte. Hautesleak hurrengo saio-hasieran konektatzen du berriro, pasahitza sartu ondoren: saio-hasierak orri berriaren konexio-urratsa erakusten du, hautesleak Hasi sakatzen du Messengerren, eta han jasotzen du kodea. Pasahitzarekin saioa hasi ezin duen hautesleak, adibidez ahaztu duelako, langileek bere kanala aldatzea behar du.",
                numberChange:
                    "Mezuak beste zenbaki batetik iritsiko dira. Bere txantiloiek enpresa-kontu horretan onartuta egon behar dute kodeak bidali ahal izateko, eta hautesleek txat berri bat ikusiko dute.",
            },
            viber: {
                title: "Txantiloi onartuak",
                description:
                    "Idatzi Viberrek bazkidearen bidez onartutako txantiloiak, helburu eta hizkuntza bakoitzeko. Bazkidearen txantiloien APIa ez dago erabilgarri; beraz, zerrenda hau eskuz mantentzen da eta konexio-egiaztapenak irakurtzen du.",
                purpose: "Helburua",
                language: "Hizkuntza",
                templateId: "Bazkidearen txantiloi-IDa",
                add: "Gehitu txantiloia",
                remove: "Kendu txantiloia",
                contentMode: {
                    title: "Mezuen edukia",
                    APPROVED_TEMPLATES: "Txantiloi onartuak",
                    FREE_TEXT: "Testu librea",
                },
                contentModeHelp: {
                    APPROVED_TEMPLATES:
                        "Kodeak eta mezuak Viber bazkideak onartutako txantiloiekin bidaltzen dira, behean adierazitakoekin.",
                    FREE_TEXT:
                        "Kodeak eta mezuak beren testuarekin bidaltzen dira, SMSak bezala. Ez da txantiloi onarturik behar.",
                },
                freeTextWarning:
                    "Viber-ek txantiloi onarturik gabe bidalitako transakzio-mezuak sustapen-tarifan kobratzen ditu, eta hautesle bati bidalitako lehen mezu gisa sustapen-edukia uka dezake. Berretsi bazkidearekin kontu honek kodeak testu libre gisa bidal ditzakeela.",
            },
            limits: {
                title: "Bidalketa-mugak",
                messagesPerSecond: "Mezuak segundoko",
                messagesPerSecondHelp: "Hutsik: mezuak ez dira mugatzen.",
                otpReservedPerSecond: "Kodeetarako gordeak segundoko",
                otpReservedHelp:
                    "Kontuaren bidalketa-aurrekontu partekatu bakarraren barruko gutxienekoa: abisuak hor gelditzen dira eta kodeak lehenik doaz. Koderik bidaltzen ez bada, bidalketa masibo batek erritmo osoa erabil dezake.",
                otpConcurrency: "Aldi berean bidalitako kodeak",
                otpConcurrencyHelp:
                    "Hutsik: 8. Kodeek eta Keycloak-en jakinarazpenek (berrezartze-estekak, aldi baterako pasahitzak) toki bana hartzen dute bidaltzen diren bitartean. Zerbitzari-prozesu bakoitzeko zenbatzen da; gainerako bidalketek beren txanda itxaroten dute.",
                allowedCallingCodes: "Baimendutako helmugak (herrialde-aurrezenbakiak)",
                allowedCallingCodesHelp:
                    "Komaz bereizita, adibidez 63, 971. Hutsik badago, edozein helmuga baimentzen da.",
            },
            credentials: {
                title: "Kredentzialak",
                description:
                    "Kredentzialak idazteko soilik dira: gorde ondoren, bakoitza azkenekoz noiz ordeztu zen soilik erakusten da.",
                set: "Ezarrita · ordeztua {{date}}. Zifratuta gordetzen da eta ez da inoiz erakusten.",
                replace: "Ordeztu",
                replaceNamed: "Ordeztu {{name}}",
                reenter: "Helbidea aldatu da: idatzi berriro kredentzial hau.",
            },
            credentialHelp: {
                AWS_SES: {
                    AWS_ACCESS_KEY_ID:
                        "Aukerakoa. Gakorik gabe, zerbitzuaren rol propioa erabiltzen da.",
                    AWS_SECRET_ACCESS_KEY: "Aukerakoa. Ezarri sarbide-gakoaren IDarekin batera.",
                },
                AWS_SNS: {
                    AWS_ACCESS_KEY_ID:
                        "Aukerakoa. Gakorik gabe, zerbitzuaren rol propioa erabiltzen da.",
                    AWS_SECRET_ACCESS_KEY: "Aukerakoa. Ezarri sarbide-gakoaren IDarekin batera.",
                },
                SMTP: {
                    SMTP_PASSWORD: "SMTP zerbitzariaren pasahitza.",
                },
                WHATSAPP_CLOUD_API: {
                    ACCESS_TOKEN:
                        "Jabearen enpresa-zorroko sistema-erabiltzaile baten tokena, whatsapp_business_messaging baimenarekin.",
                    APP_SECRET: "Webhook deiak Metatik datozela egiaztatzen du.",
                },
                MESSENGER_SEND_API: {
                    ACCESS_TOKEN: "Orri-sarbiderako token bat, pages_messaging baimenarekin.",
                    APP_SECRET: "Webhook deiak Metatik datozela egiaztatzen du.",
                },
                VIBER_INFOBIP: {
                    API_KEY: "Infobip API gakoa.",
                },
                WHATSAPP_INFOBIP: {
                    API_KEY:
                        "Infobip-en API gakoa, whatsapp:manage eta whatsapp:message:send esparruekin.",
                },
            },
            webhook: {
                title: "Entrega-txostenak",
                description: {
                    WHATSAPP_CLOUD_API:
                        "Idatzi itzulera-URL hau Metaren webhook ezarpenetan. Entrega-txostenak hona iristen dira eta aplikazioaren sekretuarekin egiaztatzen dira.",
                    MESSENGER_SEND_API:
                        "Idatzi itzulera-URL hau Metaren webhook ezarpenetan. Entrega-txostenak eta hautesleak Hasi botoian egindako sakatzea hona iristen dira eta aplikazioaren sekretuarekin egiaztatzen dira.",
                    VIBER_INFOBIP:
                        "Infobip-ek Viber-en entrega-txostenak itzulera-URL honetara bidaltzen ditu, Basic autentifikazioa duen harpidetza baten bidez.",
                    WHATSAPP_INFOBIP:
                        "Infobip-ek WhatsApp-en entrega-txostenak itzulera-URL honetara bidaltzen ditu, Basic autentifikazioa duen harpidetza baten bidez.",
                    AWS_SES:
                        "Harpidetu itzulera-URL hau (HTTPS) entrega-jakinarazpenen gaiari. Entrega- eta errebote-gertaerak hona iristen dira eta Amazonen sinadurarekin egiaztatzen dira.",
                },
                afterSaving: "Gorde ondoren erakusten da",
                tokenSet: "Ezarrita · ordeztua {{date}}",
                tokenMissing: "Oraindik sortu gabe",
                tokenAfterSaving: "Gorde ondoren sortzen da",
                generate: "Sortu egiaztatze-tokena",
                tokenTitle: "Egiaztatze-tokena",
                tokenOnce:
                    "Idatzi orain token hau Metaren webhook ezarpenetan. Behin bakarrik erakusten da.",
                copyToken: "Kopiatu egiaztatze-tokena",
                tokenDone: "Eginda",
                tokenError: "Ezin izan da egiaztatze-tokena sortu.",
                url: "Itzulera-URLa",
                copyUrl: "Kopiatu itzulera-URLa",
                needsWrite:
                    "Mezularitza-kontuak kudea ditzaketen administratzaileei erakusten zaie.",
                loading: "Kargatzen…",
                unavailable: "Ez dago erabilgarri",
                loadError: "Ezin izan da itzulera-URLa kargatu.",
            },
            copy: {
                success: "Kopiatuta",
                error: "Ezin izan da kopiatu",
            },
            save: {
                success: "Kontua gorde da",
                error: "Ezin izan da kontua gorde.",
                refused: "Ez da kontua gorde: {{reason}}",
            },
            test: {
                title: "Bidali proba-mezu bat {{name}} kontutik",
                description:
                    "Aukeratutako helbururako benetako mezu bat bidaltzen du helmuga honetara. Emaitzak hornitzaileak jakinarazitakoa erakusten du.",
                purpose: "Helburua",
                destination: {
                    EMAIL_ADDRESS: "Helbide elektronikoa",
                    PHONE_NUMBER: "Telefono-zenbakia (E.164)",
                    PAGE_SCOPED_ID: "Orriaren esparruko IDa",
                },
                language: "Hizkuntza",
                send: "Bidali proba-mezua",
                reason: "Arrazoia: {{reason}}",
                error: "Ezin izan da proba-mezua bidali.",
                template: "Txantiloi onartua",
                templateHelp:
                    "Hornitzaileak helburu eta hizkuntza honetarako onartu duen txantiloiaren izena edo IDa.",
                viberTemplate:
                    "Viber-ek kontu honek aukeratutako helburu eta hizkuntzarako onartutzat duen txantiloia erabiltzen du.",
                languageHelp:
                    "Txantiloi onartuak bidaltzen dituen hornitzaile baterako, idatzi hornitzaileak txantiloirako duen hizkuntza-kodea, adibidez en_US.",
            },
            unsupported:
                "Hornitzaile ez onartua: ordeztu kontu hau. Bere hornitzailea jada ez da onartzen; beraz, ezin du bidali. Gehitu kanal honetarako kontu bat hornitzaile onartu batekin, aukeratu hau erabiltzen duten hauteskunde-gertaeretan, eta ondoren ezabatu kontu hau.",
            reports: {
                label: "Txostenen kredentzialak",
                missing: "Oraindik sortu gabe",
                generate: "Sortu txostenen kredentzialak",
                title: "Txostenen kredentzialak",
                once: "Idatzi orain Infobip-eko harpidetzan. Behin bakarrik erakusten dira; berriak sortzeak ordeztu egiten ditu.",
                copyUsername: "Kopiatu txostenen erabiltzaile-izena",
                copyPassword: "Kopiatu txostenen pasahitza",
                error: "Ezin izan dira txostenen kredentzialak sortu.",
                step: {
                    subscription:
                        "Infobip-en, sortu harpidetza bat {{channel}}-en entrega-txostenetarako.",
                    url: "Ezarri haren URLa kontu honen itzulera-URLa gisa.",
                    auth: "Aukeratu Basic autentifikazioa eta idatzi txostenen erabiltzaile-izena eta pasahitza.",
                },
                confirmTitle: "Txostenen kredentzialak ordeztu?",
                confirmBody:
                    "Txostenen egungo erabiltzaile-izenak eta pasahitzak berehala uzten diote funtzionatzeari. Infobip-eko harpidetzak berriak izan arte, {{channel}}-en entrega-txostenak baztertu egiten dira eta mezuak Onartua egoeran geratzen dira.",
                confirm: "Ordeztu",
            },
        },
        sentMessages: {
            showMore: "Erakutsi gehiago",
            showLess: "Erakutsi gutxiago",
            tab: "Bidalitako mezuak",
            accountsTab: "Kontuak",
            tabsLabel: "Mezularitzaren atalak",
            description:
                "Ikusi tokiko hornitzaileak jasotako mezuen aurrebista, hautesleek ikusiko luketen bezala. Bidalketa simulatua da.",
            modeLabel: "Erakutsi mezu hauek",
            all: "Guztiak",
            refresh: "Freskatu",
            refreshing: "Freskatzen…",
            refreshError:
                "Ezin izan dira mezuak freskatu. Erakusten den zerrenda irakurritako azkena da.",
            empty: "Oraindik ez dago mezurik.",
            emptyChannel: "Oraindik ez dago {{channel}} mezurik.",
            column: {
                time: "Ordua",
                channel: "Kanala",
                from: "Nork",
                to: "Nori",
                message: "Mezua",
                report: "Entrega-txostena",
            },
            report: {
                accepted: "Webhook osagaiak txostena onartu du (HTTP 200)",
                refused: "Txostena baztertuta: HTTP {{status}}",
                pending: "Txostena oraindik bidali gabe",
                notSent: "Txostena ez da bidali: {{reason}}",
                noAnswer: "Txostenak ez du erantzunik jaso: {{reason}}",
                noReason: "arrazoirik eman gabe",
                unavailable: "Kanal honek ez du entrega-txostenik",
            },
            content: {
                demoCode:
                    "{{code}} zure egiaztapen kodea da. Zure segurtasunerako, ez partekatu kode hau inorekin.",
                demoNotice:
                    "Bozkatzeko oroigarria\n\nKaixo {{name}}, {{event}} ekitaldirako bozketa irekita dago.\n\nHasi saioa bozketa atarian zure boto-papera berrikusi eta botoa emateko:\n{{url}}\n\nEz partekatu saioa hasteko kodea inorekin. Botoa eman baduzu, ez duzu beste ezer egin behar.",
                demoLegacyNotice:
                    "Bozkatzeko oroigarria\n\nKaixo {{name}}, bozketa irekita dago. Hasi saioa bozketa atarian botoa emateko:\n{{url}}\n\nEz partekatu saioa hasteko kodea inorekin.",

                template: "{{name}} txantiloia ({{language}})",
                noText: "(testurik gabe)",
                code: "Kodea",
                copyCode: "Kopiatu kodea",
                copied: "Kodea kopiatuta",
                copyFailed: "Ezin izan da kodea kopiatu",
                truncated:
                    "Moztuta: tokiko hornitzaileak eremu bakoitzaren lehen 64 KiB-ak bakarrik gordetzen ditu.",
            },
            chat: {
                phone: "{{channel}} telefono batean",
                chats: "{{channel}} txatak",
                open: "Ireki {{sender}} igorlearen txata: {{recipient}}",
                back: "Itzuli txatetara",
                from: "Nork: {{sender}}",
                messages: "{{recipient}} hartzaileari bidalitako mezuak",
            },
            getStarted: {
                title: "Hasi",
                help: "Itsatsi izen-emate orriak erakusten duen Messenger esteka eta sakatu Hasi, hautesleak Messengerren egingo lukeen bezala. Ondoren, kodea txatera iristen da.",
                link: "Messenger esteka",
                submit: "Hasi",
                accepted: "Webhook osagaiak 200 erantzun du. Kodea txatera iristen da.",
                answered: "Webhook osagaiak {{status}} erantzun du.",
                failed: "Ezin izan da hasi: {{reason}}",
            },
            email: {
                inbox: "Sarrera-ontzia",
                reading: "Hautatutako mezu elektronikoa",
                noSubject: "(gairik gabe)",
                from: "Nork",
                to: "Nori",
                view: "Erakutsi mezua honela",
                html: "HTML",
                text: "Testu laua",
                htmlFrame: "Mezu elektronikoaren edukia",
                noContent: "Mezu elektroniko honek ez du edukirik.",
                loading: "Mezu elektronikoa kargatzen…",
                loadError:
                    "Ezin izan da mezuaren HTMLa irakurri: baliteke tokiko hornitzaileak jada ez gordetzea.",
            },
            reason: {
                SEVERAL_ACCOUNTS: "Hainbat kontuk erabiltzen dute igorle hau",
                ACCOUNTS_UNREADABLE: "Ezin izan dira kontuak irakurri",
                UNREACHABLE: "Webhook osagaiak ez du erantzun",
                LINK_UNREADABLE: "Itsatsi izen-emate orriko m.me esteka",
                LINK_WITHOUT_REF: "Estekak ez du ref-ik: kopiatu esteka osoa",
                NO_PAGE_ACCOUNT:
                    "Erakunde honen Messenger kontu batek ere ez du orri hau erabiltzen",
                SEVERAL_PAGE_ACCOUNTS:
                    "Erakunde honen hainbat Messenger kontuk erabiltzen dute orri hau",
            },
        },
        electoralLogConsole: {
            title: "Hauteskunde Erregistroa",
            subtitle:
                "Arakatu hauteskunde-gertaera baten hauteskunde-erregistroa eta hautetontzia, edo kontsultatu haren hauteskunde-erregistroaren datu-basea. Orri honetan ez da daturik aldatzen.",
            notAllowed:
                "electoral-log-console-read baimena behar duzu hauteskunde-erregistroa irekitzeko.",
            tabs: {
                tables: "Taulak",
                query: "Kontsulta",
            },
            electionEvent: "Hauteskunde Gertaera",
            tenant: "Maizterra",
            table: "Taula",
            tables: {
                records: "Sarrerak",
                ballots: "Botoak",
                voters: "Hautesleak",
                queue: "Sekuentziadorearen Ilara",
            },
            order: {
                "label": "Ordena",
                "newest-first": "Berrienak lehenik",
                "oldest-first": "Zaharrenak lehenik",
            },
            filters: {
                statement_kind: "Mota",
                election_id: "Hauteskundea",
                area_id: "Eremuaren IDa",
                user_id: "Erabiltzaile edo Hautesle IDa",
                ballot_id: "Botoaren IDa",
                status: "Egoera",
                created_after: "Noiztik",
                created_before: "Noiz arte",
                any: "Edozein",
                apply: "Aplikatu Iragazkiak",
                clear: "Garbitu",
                invalid:
                    "Berrikusi markatutako iragazkiak: datek baliozkoak izan behar dute eta hautetontziaren eremu IDek UUIDak izan behar dute.",
            },
            statuses: {
                valid: "Baliozkoa",
                pending: "Zain",
                rejected: "Baztertua",
            },
            estimatedRows: "{{rows}} errenkada inguru taula honetan iragazi aurretik.",
            personalDataHidden:
                "Erabiltzaile-izenak, IP helbideak eta herrialdeak ezkutatuta daude: ikusteko electoral-log-personal-data-read baimena behar da.",
            loadError: "Ezin izan da hauteskunde-erregistroa irakurri.",
            record: {
                title: "{{position}}. sarrera",
                view: "Ikusi sarrera",
                message: "Mezua (deskodetua)",
                copy: "Kopiatu JSONa",
                close: "Itxi",
                loadError: "Ezin izan da sarrera irakurri.",
            },
            query: {
                help: "Kontsultak hauteskunde-gertaeraren hauteskunde-erregistroaren datu-basean exekutatzen dira, irakurtzeko soilik den transakzio batean. Bere taulak hauek dira: electoral_log_messages, ballot_box_ballot, ballot_box_voter, ballot_box_pending eta ballot_box_sequencer; trellis_logs taulak bere Merkle erregistroak deskribatzen ditu.",
                scope: "Hauteskunde-gertaera bakoitzak bere datu-basea du, beraz kontsulta batek gertaera bakarra irakurtzen du.",
                chooseEvent: "Aukeratu kontsultatu nahi duzun hauteskunde-gertaera.",
                placeholder: "SELECT …",
                limits: "Irakurtzeko soilik · gehienez 1.000 errenkada · 30 s-ko muga · kontsulta bakoitza zerbitzariaren erregistroetan gordetzen da zure erabiltzailearekin",
                run: "Exekutatu Kontsulta",
                summary: "Errenkadak: {{rows}} · {{ms}} ms",
                truncated: "Lehen {{rows}} errenkadak bakarrik erakusten dira.",
                error: "Ezin izan da kontsulta exekutatu.",
            },
        },
        taskQueues: {
            title: "Ataza-ilarak",
            subtitle:
                "Ingurunearen ataza-ilarak: zer dagoen zain, zer prozesatu den eta zenbat denbora behar izan duen. Ilaren zerrendek ez dituzte inoiz atazen argumentuak erakusten.",
            notAllowed:
                "Super-administrazio tenantaren task-queues-read baimena behar duzu ataza-ilarak irekitzeko.",
            live: "Zuzenean",
            updated: "Eguneratuta: {{time}}",
            error: "Ezin izan dira ataza-ilarak kargatu.",
            columns: {
                queue: "Ilara",
                ready: "Prest",
                runningOrScheduled: "Exekutatzen edo programatuta",
                oldest: "Zaharrena",
                processed: "Prozesatuak (azken ordua)",
                lastHour: "Emaitzak (azken ordua)",
                sent: "Bidaliak (guztira)",
            },
            outcomes: {
                succeeded: "Ondo",
                failed: "Huts eginda",
                expired: "Iraungita",
                rejected: "Baztertuta",
                discarded: "Alde batera utzita",
                unknown: "Ezezaguna",
            },
            graphs: {
                title: "Errendimendua",
                period: "Epea",
                periods: {
                    hour: "Azken ordua",
                    sixHours: "Azken 6 orduak",
                    day: "Azken 24 orduak",
                    week: "Azken 7 egunak",
                },
                outcomes: "Prozesatutako mezuak emaitzaren arabera",
                durations: "Batez besteko itxaron- eta prozesatze-denbora",
                wait: "Itxaronaldia",
                processing: "Prozesatzea",
                seconds: "Segundoak",
                empty: "Epe honetan ez da ilara honetako mezurik prozesatu.",
            },
            messages: {
                title: "Mezuak",
                states: {
                    queued: "Ilaran",
                    archived: "Artxibatuak",
                },
                argumentsHidden:
                    "Atazen argumentuak ez dira inoiz erakusten, hautesleen datuak izan ditzaketelako.",
                refresh: "Freskatu",
                newest: "Berrienak",
                newer: "Berriagoak",
                older: "Zaharragoak",
                empty: "Ez dago mezurik",
                unreadable: "Mezu irakurtezina",
                columns: {
                    id: "IDa",
                    task: "Ataza",
                    outcome: "Emaitza",
                    event: "Gertaera",
                    error: "Errorea",
                    enqueued: "Ilaratuta",
                    reads: "Irakurketak",
                    retries: "Berriro saiakerak",
                    archived: "Artxibatuta",
                    visible: "Ikusgai noiztik",
                    size: "Tamaina",
                    taskId: "Atazaren IDa",
                },
            },
            deadLetters: {
                help: "Hauteskunde-erregistroko gertaera hauek ezin izan dira prozesatu. Hautatu gertaerak gertaera-ilarara berriro bidaltzeko edo alde batera uzteko; alde batera utzitako gertaerak artxiboan geratzen dira.",
                noWrite:
                    "task-queues-write baimena behar duzu gertaera hauek berriro bidaltzeko edo alde batera uzteko.",
                replay: "Berriro bidali",
                discard: "Alde batera utzi",
                cancel: "Utzi",
                confirmTitle: {
                    replay: "Gertaerak berriro bidali?",
                    discard: "Gertaerak alde batera utzi?",
                },
                confirmBody: {
                    replay_one:
                        "{{count}} gertaera hauteskunde-erregistroko gertaera-ilarara bidaliko da berriro. Berriro huts egiten badu, hona itzuliko da.",
                    replay_many:
                        "{{count}} gertaera hauteskunde-erregistroko gertaera-ilarara bidaliko dira berriro. Berriro huts egiten duten gertaerak hona itzuliko dira.",
                    replay_other:
                        "{{count}} gertaera hauteskunde-erregistroko gertaera-ilarara bidaliko dira berriro. Berriro huts egiten duten gertaerak hona itzuliko dira.",
                    discard_one:
                        "{{count}} gertaera artxibora eramango da eta ez da hauteskunde-erregistroan gehituko.",
                    discard_many:
                        "{{count}} gertaera artxibora eramango dira eta ez dira hauteskunde-erregistroan gehituko.",
                    discard_other:
                        "{{count}} gertaera artxibora eramango dira eta ez dira hauteskunde-erregistroan gehituko.",
                },
                queued: {
                    replay_one:
                        "{{count}} gertaeraren birbidalketa {{taskId}} ataza gisa ilaratu da.",
                    replay_many:
                        "{{count}} gertaeraren birbidalketa {{taskId}} ataza gisa ilaratu da.",
                    replay_other:
                        "{{count}} gertaeraren birbidalketa {{taskId}} ataza gisa ilaratu da.",
                    discard_one:
                        "{{count}} gertaera alde batera uztea {{taskId}} ataza gisa ilaratu da.",
                    discard_many:
                        "{{count}} gertaera alde batera uztea {{taskId}} ataza gisa ilaratu da.",
                    discard_other:
                        "{{count}} gertaera alde batera uztea {{taskId}} ataza gisa ilaratu da.",
                },
                failed: "Ezin izan da eragiketa ilaratu.",
            },
            tabs: {
                queues: "Ilarak",
                query: "Kontsulta",
            },
            query: {
                help: "Kontsultak ingurunearen ataza-ilaren datu-basean exekutatzen dira, irakurtzeko soilik den transakzio batean, bere irakurketa-rolarekin. Ilara bakoitzak zain dauden mezuen taula bat du, pgmq.q_<ilara>, eta prozesatutako mezuena beste bat, pgmq.a_<ilara>.",
                arguments:
                    "Kontsultek mezuak gordeta dauden bezala irakurtzen dituzte, atazen argumentuekin, eta horiek hautesleen datuak izan ditzakete.",
                placeholder: "SELECT …",
                limits: "Irakurtzeko soilik · gehienez 1.000 errenkada · 30 s-ko muga · kontsulta bakoitza zerbitzariaren erregistroetan gordetzen da zure erabiltzailearekin",
                run: "Exekutatu Kontsulta",
                summary: "Errenkadak: {{rows}} · {{ms}} ms",
                truncated: "Lehen {{rows}} errenkadak bakarrik erakusten dira.",
                error: "Ezin izan da kontsulta exekutatu.",
            },
        },
    },
}

export default basqueTranslation
