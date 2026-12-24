// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import englishTranslation, {TranslationType} from "./en"

const catalanTranslation: TranslationType = {
    translations: {
        architectApprovalPolicy: englishTranslation.translations.architectApprovalPolicy,
        configurationSigning: {
            title: "Confiança en la signatura de paquets",
            description:
                "Quins paquets de configuració importa aquest inquilí: si un paquet ha d'estar signat, les arrels a les quals han d'encadenar la seva clau de signatura i els certificats dels aprovadors, i quantes aprovacions de persones diferents necessita. Aquí només s'accepten certificats, mai claus.",
            current: "Ara:",
            policy: "Signatures",
            requiredApprovals: "Aprovacions requerides",
            requiredApprovalsHelp:
                "Aprovacions vàlides de persones diferents que necessita un paquet (0 a 16).",
            packageRoots: "Arrels de signatura de paquets (PEM)",
            packageRootsHelp:
                "Les autoritats de certificació que emeten la clau que signa els paquets.",
            staffRoots: "Arrels d'aprovadors (PEM)",
            staffRootsHelp:
                "Les autoritats de certificació que emeten els certificats dels aprovadors.",
            certificates_one: "{{count}} certificat.",
            certificates_other: "{{count}} certificats.",
            loadFile: "Carregar un fitxer PEM",
            save: "Comprovar i desar",
            saved: "Desat. Les importacions es comproven amb això a partir d'ara.",
            refused: "No desat: corregiu els problemes següents.",
            invalidApprovals: "Les aprovacions han de ser un nombre enter de 0 a {{max}}.",
            noAnswer: "La plataforma no ha respost; no consta que s'hagi desat res.",
            states: {
                "not-configured":
                    "Sense configurar: els fitxers sense signar s'importen, els paquets signats es rebutgen",
                "optional":
                    "Opcional: els paquets signats es comproven, els fitxers sense signar s'importen",
                "required":
                    "Requerida: només s'importen paquets signats amb {{approvals}} aprovacions",
                "unreadable": "Il·legible: tota importació falla fins que es torni a desar",
            },
            policies: {
                optional: "Opcional",
                required: "Requerida",
            },
            columns: {
                setting: "Paràmetre",
                subject: "Subjecte",
                validUntil: "Vàlid fins a",
                fingerprint: "Empremta SHA-256",
                signerId: "ID del signant",
                name: "Nom",
                roles: "Funcions",
                keys: "Empremtes de clau (SPKI SHA-256)",
            },
            minimumFormat: "Format de paquet més antic",
            formats: {
                v1: "Format 1 (sense signants inscrits)",
                v2: "Format 2 (només signants inscrits)",
            },
            separation: "Signant final",
            separations: {separate: "Diferent dels aprovadors", allowed: "Pot haver aprovat també"},
            loadPolicy: "Carrega el fitxer de política de signatura",
            policyDigest: "SHA-256 de la política:",
            policyErrors: {
                "not-json": "El fitxer no és JSON.",
                "not-a-policy": "El fitxer no és una política de signatura.",
                "other-tenant": "El fitxer és d'un altre inquilí.",
                "no-minimum": "La política ha d'indicar el format mínim de paquet.",
                "unknown-field":
                    "El fitxer té un camp que la política de signatura no defineix (mal escrit?).",
                "no-tenant": "El fitxer ha d'indicar el seu tenant (tenant_id).",
            },
        },
        configurationPackage: {
            ...englishTranslation.translations.configurationPackage,
            importChoice: {
                title: "Importar d'aquest paquet",
                help: "El que la previsualització i l'aplicació importen realment. Una part desmarcada no es previsualitza ni es canvia en aquest llogater, encara que el paquet la porti, i el resultat la indica com a omesa. Canviar-ho descarta la previsualització actual.",
                section: "Importar {{section}}",
                trusteesHelp:
                    "Desmarcat per defecte. Mentre ho estigui, no es registra ni es canvia cap autoritat ni cap clau d'autoritat, i els administradors que el paquet assigna a una autoritat bloquegen la previsualització.",
                needsEvent:
                    "Requereix l'esdeveniment electoral: seleccioneu-ne primer la importació.",
                census: "Importar el cens de l'esdeveniment electoral",
                censusHelp:
                    "Va amb l'esdeveniment electoral: l'esdeveniment signat s'importa sencer, de manera que el seu cens no es pot importar ni deixar fora per separat.",
                summary: "S'importen {{selected}} de {{available}} seccions",
                summarySkipped: "Omeses: {{sections}}",
                summaryAll: "S'importen totes les seccions que porta el paquet",
            },
            hub: {
                ...englishTranslation.translations.configurationPackage.hub,
                badge: {
                    ...englishTranslation.translations.configurationPackage.hub.badge,
                    skipped: "Omesa",
                },
            },
            reset: {
                title: "Zona de perill",
                explain:
                    "Restablir torna aquest llogater a com era abans del seu primer paquet de configuració: se n'eliminen els esdeveniments electorals, votants, ajustos importats, comptes de personal i els fitxers que fan servir, perquè es puguin tornar a importar el paquet i la seva llista de signants. Es conserven el registre propi del llogater i la constància d'aquest restabliment.",
                unfinished:
                    "Un restabliment d'aquest llogater no va acabar. El llogater no admet canvis fins que acabi: torneu-lo a executar per acabar-lo.",
                noBaseline:
                    "No es va registrar l'estat previ a la importació d'aquest llogater: el seu primer paquet de configuració es va importar abans que existissin els restabliments, o ja tenia aleshores un esdeveniment electoral. Un restabliment el torna a l'estat d'un llogater acabat de crear.",
                open: "Restablir llogater…",
                finish: "Acabar el restabliment…",
                dialogTitle: "Restablir el llogater",
                loading: "Comprovant què eliminaria un restabliment…",
                running:
                    "Restablint el llogater. Pot trigar uns minuts; manteniu aquesta finestra oberta per veure'n el resultat.",
                succeeded:
                    "El llogater s'ha restablert. Podeu tornar a importar el paquet de configuració i la seva llista de signants.",
                failed: "El restabliment no va acabar. El llogater continua bloquejat fins que n'acabi un: torneu-lo a executar.",
                failedUnchanged:
                    "El restabliment s'ha rebutjat abans de canviar res: el llogater no està bloquejat.",
                previewFailed: "No s'ha pogut llegir què esborraria un restabliment.",
                retry: "Torna-ho a provar",
                unknown:
                    "No es pot llegir el progrés del restabliment, així que no se sap si ha acabat. Torna-ho a comprovar, o tanca i torna a obrir aquesta pàgina.",
                checkAgain: "Torna a comprovar",
                willDelete:
                    "S'eliminaran {{events}} esdeveniment(s) electoral(s) i {{rows}} registre(s), amb els seus votants, paperetes, registres, fitxers i dominis d'accés. No es pot desfer.",
                keeps: "Es conserva: el mateix llogater, el seu registre, la seva configuració de signatura i els comptes de personal i ajustos que tenia abans del primer paquet de configuració.",
                keepsNewTenant:
                    "Es conserva: el mateix llogater, el seu registre, la seva configuració de signatura i els comptes de personal creats abans del primer paquet de configuració. Els seus ajustos, la seva imatge i els grups i textos d'inici de sessió tornen als d'un llogater nou.",
                gold: "Per restablir cal verificar amb Gold: confirmeu amb el segon factor (codi de l'aplicació d'autenticació o clau d'accés). Quan torneu, el restabliment comença si encara està permès.",
                goldIncomplete:
                    "La verificació amb Gold no s'ha completat, de manera que no s'ha restablert res. Torneu a verificar amb Gold per restablir.",
                confirmWithGold: "Verificar amb Gold i restablir",
                erasePhrase:
                    "S'han emès paperetes o segellat urnes. Per esborrar-les també, escriviu {{phrase}}",
                otherTenants:
                    "Aquest és el llogater d'administració. Els altres llogaters es conserven tal com estan i continuen funcionant. Per esborrar-ne alguns amb aquest restabliment, amb tot el que contenen, marqueu-los:",
                deleteTenant:
                    "Esborrar {{slug}}: {{events}} esdeveniment(s) electoral(s), {{rows}} registre(s) desat(s)",
                tenantRefusals: "Ara no es pot esborrar: {{reasons}}",
                deletesTenants:
                    "El restabliment també esborra {{count}} llogater(s), amb tot el que contenen. No es pot desfer.",
                deleteTenantLabel: "Escriviu {{slug}} per esborrar aquest llogater",
                confirmLabel: "Escriviu {{phrase}} per confirmar",
                votingOpenIn: "Oberta a: {{elections}}",
                ballotsIn:
                    "{{event}}, {{election}}: {{cast}} papereta(es) emesa(es), {{sealed}} urna(es) segellada(es)",
                ballotsInDeletedEvents:
                    "Esdeveniments electorals eliminats: {{cast}} papereta(es) emesa(es)",
                confirm: "Restablir llogater",
                cancel: "Cancel·lar",
                close: "Tancar",
                noTask: "El servidor no ha retornat la tasca de restabliment.",
                refusal: {
                    disabled: "Els restabliments estan desactivats en aquest desplegament.",
                    other_tenant: "Llogater {{tenant}}: {{reason}}",
                    operator_provisioned:
                        "L'operador del desplegament l'ha configurat ({{tables}}), de manera que no es pot esborrar.",
                    nothing_to_reset: "Encara no s'ha importat res en aquest llogater.",
                    task_running: "Espereu que acabi la tasca en curs: {{name}}.",
                    voting_open: "La votació és oberta a {{event}}. Tanqueu-la primer.",
                    locked_down: "{{event}} està bloquejat.",
                    ballots:
                        "S'han emès paperetes ({{cast}}) o segellat urnes ({{sealed}}). Aquest desplegament no permet esborrar-les.",
                    ballots_overridable:
                        "S'han emès paperetes ({{cast}}) o segellat urnes ({{sealed}}). Escriviu la frase de sota per esborrar-les també.",
                    ballots_unknown:
                        "Ara no se'n poden comptar les paperetes, així que no se sap què esborraria eliminar-lo. Torneu-ho a provar més tard.",
                    caller_access: {
                        groups_deleted:
                            "El vostre compte té accés per grups que el restabliment elimina ({{groups}}). Demaneu a un administrador amb accés per grups que es conserven que restableixi el llogater.",
                        roles_lost:
                            "El vostre compte perdria rols que ara li donen els seus grups ({{roles}}). Demaneu a un administrador que conservi aquests rols que restableixi el llogater.",
                        emails_held:
                            "Hi ha usuaris amb correus que eren d'altres usuaris abans de la primera importació ({{emails}}), i el restabliment no els pot alliberar. Canvieu els correus d'aquests usuaris i torneu a restablir.",
                    },
                },
            },
        },
        ballotPrivacy: englishTranslation.translations.ballotPrivacy,
        readiness: {
            close: "Tanca",
            action: "Verificar preparació",
            title: "Preparació electoral",
            description:
                "Compareu aquest esdeveniment oficial amb un assaig finalitzat. Si la verificació és satisfactòria, es registra evidència signada al registre de l’esdeveniment oficial.",
            testedEvent: "Esdeveniment provat",
            archived: "Arxivat",
            noEvents: "No hi ha altres esdeveniments disponibles",
            retry: "Torna-ho a provar",
            eventsError: "No s’han pogut carregar els esdeveniments.",
            run: "Executa la verificació",
            running: "Verificant la preparació…",
            error: "No s’ha pogut completar la verificació. Reviseu el registre abans de tornar-ho a provar; la resposta es pot haver perdut després de registrar l’evidència.",
            refused: "El servidor va rebutjar la verificació abans de registrar res.",
            labels: {
                preflight:
                    "No teniu les etiquetes de permís: {{labels}}. La verificació seria rebutjada, així que encara no es pot executar.",
                list: "Eleccions a les quals no teniu accés",
                election: "{{election}} ({{event}}): etiqueta {{label}}",
                fix: "Demaneu a un gestor d’usuaris que concedeixi {{labels}} a aquest administrador (Usuaris, Etiquetes de permís) i torneu a iniciar la sessió.",
                refused:
                    "No teniu les etiquetes de permís: {{labels}}. La verificació es va rebutjar abans de registrar res.",
                refusedUnnamed:
                    "No teniu les etiquetes de permís de totes les eleccions dels dos esdeveniments. La verificació es va rebutjar abans de registrar res.",
            },
            downloadError: "No s’ha pogut descarregar l’informe. Torneu-ho a provar.",
            success:
                "Preparació verificada. S’ha registrat evidència signada al registre de l’esdeveniment oficial.",
            failed: "La preparació ha fallat. Resoleu les verificacions fallides i repetiu. No s’ha registrat cap entrada de preparació.",
            download: "Descarrega l’informe JSON",
            snapshot:
                "Aquest informe és una instantània. Repetiu després de canvis rellevants; no bloqueja l’esdeveniment ni substitueix l’aprovació operativa.",
            results: "Resultats de la verificació",
            condition: "Condició comprovada pel servidor",
            noDetail: "El servidor no ha donat més detalls sobre aquesta comprovació.",
            reasons: "Per què ha fallat",
            noArea: "cap àrea o una àrea desconeguda",
            peer: {
                ambiguous:
                    "Diversos esdeveniments tenen l’id extern {{externalId}}, així que no se n’ha preseleccionat cap. Trieu l’esdeveniment correcte pel seu ID.",
                refused:
                    "{{event}} no pot ser l’esdeveniment {{slot}} d’aquesta comparació: {{reason}}. Trieu un altre esdeveniment o una altra comparació.",
                signed: "el seu paquet signat l’ha importat com a {{role}}",
                externalId: "el seu id extern {{externalId}} l’identifica com a {{role}}",
                pending:
                    "S’està llegint com van importar tots dos esdeveniments els seus paquets signats. La comparació es podrà executar quan es conegui.",
                unresolved:
                    "No s’ha pogut llegir com van importar aquests esdeveniments els seus paquets signats, així que la comparació no es pot executar. Torneu-ho a provar o trieu un altre esdeveniment.",
                roles: {
                    finalTest: "una prova final",
                    ert: "un assaig ERT",
                },
            },
            rehearsal: {
                label: "Comparació",
                readOnly:
                    "Comparació d’assaig només de lectura. No s’escriu res a cap esdeveniment ni es registra preparació.",
                modes: {
                    production: "Preparació de producció (signada)",
                    rehearsal_ert_stl: "Assaig: ERT i STL (només lectura)",
                    rehearsal_official_ert: "Assaig: oficial i ERT (només lectura)",
                    rehearsal_official_stl: "Assaig: oficial i STL (només lectura)",
                },
                roles: {
                    official: "Esdeveniment oficial",
                    tested: "Esdeveniment de prova",
                    ert: "Esdeveniment ERT",
                    stl: "Esdeveniment STL",
                },
                verdicts: {
                    consistent:
                        "Comparació d’assaig coherent. No és una verificació de preparació.",
                    inconsistent:
                        "Comparació d’assaig incoherent. Resoleu les troballes i torneu-la a executar.",
                    not_verified:
                        "No verificat. L’evidència disponible no pot provar aquesta comparació.",
                },
                chips: {
                    consistent: "Coherent",
                    inconsistent: "Incoherent",
                    not_verified: "No verificat",
                },
                checks: {
                    configuration: "Mateixa configuració signada aprovada, importada per separat",
                    own_census: "Cens certificat propi de cada esdeveniment",
                    census_subset: "El cens STL és un subconjunt del cens oficial",
                    lifecycle: "Cicle de vida: oficial intacte, assajos tancats",
                    seal: "Publicació i segells propis de cada assaig",
                },
                findings: {
                    revision_not_distinct:
                        "Tots dos esdeveniments tenen la revisió de paquet {{revision}}; cadascun necessita la seva pròpia revisió importada per separat.",
                    subset_area_exceeds:
                        "El cens STL té {{stl}} votants a {{area}}, més que els {{official}} del cens oficial certificat.",
                    subset_not_verified:
                        "Subconjunt no verificat: les importacions certificades només registren hashes de fitxer i recomptes per àrea. No hi ha identitat estable de votant, registre certificat de pertinença ni selecció aprovada de votants STL que provi que cada votant STL és votant oficial.",
                },
            },
            eventRoles: {
                official: "oficial",
                tested: "de prova",
                both: "tots dos",
                ert: "ERT",
                stl: "STL",
            },
            scope: {
                event: "L'esdeveniment {{event}}",
                election: "L'elecció {{election}}",
            },
            certification: {
                declared_sha256_missing: "no s'ha indicat el SHA-256",
                declared_sha256_mismatch: "el SHA-256 indicat no coincideix amb el del fitxer",
                no_counts: "no té votants per àrea",
                blank_area: "hi ha votants sense àrea",
                invalid_sha256: "el seu SHA-256 no és vàlid",
            },
            findings: {
                same_event: "L'esdeveniment oficial i el de prova són el mateix esdeveniment.",
                configuration_missing:
                    "L'esdeveniment {{event}} no es va importar d'un paquet de configuració signat.",
                configuration_incomplete:
                    "La configuració signada de l'esdeveniment oficial no té un valor vàlid per a «{{field}}».",
                external_id_mismatch:
                    "Els esdeveniments provenen de configuracions diferents: {{official}} (oficial) i {{tested}} (de prova).",
                content_mismatch:
                    "El contingut signat és diferent: SHA-256 {{official}} (oficial) i {{tested}} (de prova).",
                approvers_mismatch:
                    "Els aprovadors verificats són diferents: {{only_official}} només a l'esdeveniment oficial i {{only_tested}} només al de prova.",
                areas_mismatch:
                    "{{area}} només és al contingut signat de l'esdeveniment {{event}}.",
                voter_import_missing:
                    "L'esdeveniment {{event}} no té cap importació certificada de votants.",
                voter_import_in_progress:
                    "Encara hi ha una importació de votants en curs a l'esdeveniment {{event}}.",
                voter_file_not_certified:
                    "L'última importació de votants de l'esdeveniment {{event}} no està certificada: {{reason}}.",
                voter_receipt_not_signed:
                    "El registre de l'esdeveniment {{event}} no té cap entrada signada que correspongui a la importació de votants {{import_id}}.",
                registry_count_changed:
                    "L'esdeveniment {{event}} té ara {{current}} votants a {{area}}, però la seva importació certificada en té {{imported}}.",
                voter_area_not_configured:
                    "Els votants certificats de l'esdeveniment {{event}} inclouen {{area}}, que no és al seu contingut signat.",
                voter_file_mismatch:
                    "Els fitxers certificats de votants són diferents: SHA-256 {{official}} (oficial) i {{tested}} (de prova).",
                voter_count_mismatch:
                    "Els fitxers certificats difereixen a {{area}}: {{official}} votants (oficial) i {{tested}} (de prova).",
                ballots_present: "L'esdeveniment oficial té {{count}} paperetes emmagatzemades.",
                received_ballots_present:
                    "L'esdeveniment oficial té {{count}} paperetes rebudes per revisar.",
                tally_sessions_present: "L'esdeveniment oficial té {{count}} sessions de recompte.",
                status_missing: "{{scope}} no té estat de votació.",
                voting_started: "{{scope}}: el canal {{channel}} és {{status}}.",
                voting_dates_recorded:
                    "{{scope}}: el canal {{channel}} té dates de votació registrades.",
                lifecycle_unverifiable:
                    "{{scope}} no té paperetes ni estat de votació, o en té un que el seu cicle de vida no pot produir: no es pot verificar si ha tingut votació.",
                no_elections: "L'esdeveniment {{event}} no té eleccions.",
                publication_missing: "L'esdeveniment {{event}} no té cap publicació activa.",
                publication_mismatch:
                    "Els {{design_count}} dissenys de papereta publicats de l'esdeveniment {{event}} no són exactament els dissenys signats de les eleccions que publiquen.",
                publication_empty:
                    "Els dissenys de papereta publicats de l'esdeveniment {{event}} no s'han pogut comprovar amb una configuració signada.",
                channels_open: "{{scope}} va obrir la votació i encara no l'ha acabat de tancar.",
                seal_at_close_off: "L'esdeveniment de prova no segella les urnes en tancar.",
                no_expected_boxes: "{{scope}} no té cap urna per segellar.",
                no_election_voted:
                    "Cap elecció de l'esdeveniment {{event}} no va arribar a obrir la votació.",
                boxes_unsealed:
                    "L'elecció {{election}} de l'esdeveniment de prova té {{unsealed}} urnes sense segellar.",
            },
        },
        plugins: {
            title: "Complements",
            description:
                "Els complements s'inclouen en aquesta versió. En activar-ne un s'afegeixen el seu element de menú i els seus permisos per a aquest inquilí; en desactivar-lo s'amaga i se'n conserven les dades i els permisos.",
            enabled: "Activat",
            disabled: "Desactivat",
            compatible: "Compatible",
            incompatible: "Les dades desades requereixen una versió més recent",
            api: "API de complements {{major}}",
            permissions: "Permisos",
            adminGroup: "es concedeixen al grup admin en activar-lo",
            enable: "Activa",
            disable: "Desactiva",
            confirmEnableTitle: "Voleu activar {{name}}?",
            confirmDisableTitle: "Voleu desactivar {{name}}?",
            confirmEnable:
                "{{name}} apareix al menú dels usuaris amb els seus permisos. Els seus permisos es creen en aquest inquilí i es concedeixen al grup admin.",
            confirmDisable:
                "{{name}} s'amaga i les seves sol·licituds es rebutgen. Se'n conserven les dades, l'historial i els permisos, i no canvia res més de l'inquilí.",
            confirm: "Confirma",
            noPermission: "Canviar els complements requereix el permís tenant-write.",
            retry: "Torna-ho a provar",
            loading: "S'estan carregant els complements…",
            signIn: "Inicieu la sessió a l'inquilí seleccionat per fer servir els seus complements.",
            unavailable: "Aquest complement no forma part d'aquesta versió.",
            incompatibleRoute:
                "Les dades desades d'aquest complement requereixen una versió més recent. Les dades no han canviat.",
            disabledRoute:
                "{{name}} no està activat per a aquest inquilí. Un administrador de l'inquilí el pot activar a Configuració → Complements.",
            forbidden: "No teniu permís per fer servir {{name}}.",
        },
        projects: {
            title: "Projectes",
            subtitle:
                "Planifiqueu la feina de l'inquilí en una línia de temps. Els projectes mai no canvien els calendaris electorals.",
            cancel: "Cancel·la",
            retry: "Torna-ho a provar",
            loading: "S'està carregant…",
            list: {
                create: "Projecte nou",
                import: "Importa",
                emptyTitle: "Encara no hi ha projectes",
                emptyHelp:
                    "Creeu un projecte o importeu un fitxer CSV exportat d'un altre projecte.",
                emptyViewer: "No s'ha creat cap projecte en aquest inquilí.",
                active_one: "Actius ({{count}})",
                active_other: "Actius ({{count}})",
                archived_one: "Arxivats ({{count}})",
                archived_other: "Arxivats ({{count}})",
                name: "Nom",
                dates: "Dates",
                tasks: "Tasques",
                timezone: "Zona horària",
                updated: "Darrer canvi",
                updatedBy: "{{at}} · {{actor}}",
                archivedChip: "Arxivat",
                noneInTab: "Aquí no hi ha projectes.",
            },
            create: {
                title: "Projecte nou",
                name: "Nom del projecte",
                timezone: "Zona horària",
                timezoneHelp:
                    "Totes les dates del projecte s'introdueixen i es mostren en aquesta zona horària IANA.",
                submit: "Crea el projecte",
            },
            import: {
                title: "Importa un projecte",
                help: "Importar sempre crea un projecte nou. Feu servir un fitxer CSV en UTF-8 amb les columnes {{columns}}, tal com s'exporta d'un projecte, amb un desfasament UTC a cada data. No es desa res fins que creeu el projecte.",
                choose: "Tria un fitxer CSV",
                noFile: "Cap fitxer triat",
                fileLimit: "El fitxer ha d'ocupar com a màxim 1 MiB.",
                invalidFile: "El fitxer no és text UTF-8 vàlid.",
                valid_one: "{{count}} tasca està a punt per importar.",
                valid_other: "{{count}} tasques estan a punt per importar.",
                invalid_one:
                    "{{count}} de {{total}} files té errors. Corregiu el fitxer i torneu-lo a triar.",
                invalid_other:
                    "{{count}} de {{total}} files tenen errors. Corregiu el fitxer i torneu-lo a triar.",
                previewTable: "Previsualització de la importació",
                line: "Línia",
                result: "Comprovació",
                rowValid: "A punt",
                commit: "Crea el projecte",
            },
            package: {
                open: "Des d'un paquet de configuració",
                title: "Planificar el calendari d'un paquet de configuració",
                help: "Tria el paquet de configuració signat (.zip). El servidor en comprova la signatura i n'agafa el calendari, la revisió i el resum. Importar una revisió posterior actualitza el mateix projecte: canvien les dates importades i es conserven l'estat, les notes i les tasques afegides per persones. No es desa res fins que importis.",
                nameHelp: "Només s'usa quan el paquet encara no té projecte.",
                timezoneHelp: "Només cal si el calendari indica més d'una zona horària.",
                choose: "Tria el paquet",
                encrypted: "És un paquet xifrat (.ezip). Tria el ZIP signat.",
                uploadFailed: "No s'ha pogut pujar el paquet.",
                useApplied: "Fes servir el paquet aplicat a Configuració",
                applied: "Aplicat a Configuració el {{date}} (SHA-256 {{sha}}…)",
                noneApplied:
                    "Encara no s'ha aplicat cap paquet de configuració a Configuració. Apliqueu-lo primer allà; els paquets xifrats s'hi desbloquegen.",
                preview: "Previsualitza",
                stale: "Els valors han canviat. Torna a previsualitzar abans d'importar.",
                create: "Crea el projecte «{{name}}» a partir de la revisió {{revision}}.",
                update: "Actualitza el projecte «{{name}}» de la revisió {{from}} a la revisió {{revision}}.",
                noChanges:
                    "El projecte ja coincideix amb aquest paquet; importar-lo no canvia res.",
                counts: "{{create}} noves, {{update}} actualitzades, {{unchanged}} sense canvis, {{delete}} eliminades.",
                kept_one: "Es conserva {{count}} tasca afegida per persones.",
                kept_other: "Es conserven {{count}} tasques afegides per persones.",
                source: "Paquet {{key}} · {{sha}}…",
                invalid: "El calendari no es pot importar:",
                line: "Línia {{line}}: {{message}}",
                table: "Canvis del calendari",
                when: "Quan",
                change: "Canvi",
                commit: "Importa el calendari",
                changes: {
                    create: "Nova",
                    update: "Actualitzada",
                    unchanged: "Sense canvis",
                    delete: "Eliminada",
                },
            },
            detail: {
                timezone: "Totes les dates i hores són en {{timezone}}.",
                export: "Exporta",
                archive: "Arxiva",
                restore: "Restaura",
                addTask: "Afegeix una tasca",
                viewOnly: "Només lectura. Canviar tasques requereix el permís projects-write.",
                archivedNotice:
                    "Aquest projecte està arxivat. Restaureu-lo per canviar-ne les tasques.",
            },
            notices: {
                saved: "S'ha desat «{{title}}».",
                moved: "S'ha desat «{{title}}»: {{start}} – {{end}}.",
                deleted: "S'ha suprimit «{{title}}».",
                archived: "Projecte arxivat.",
                restored: "Projecte restaurat.",
                minSpan:
                    "Una tasca no pot durar menys d'un minut. El final continua després de l'inici.",
                moveConflict:
                    "«{{title}}» no s'ha mogut: {{actor}} l'ha canviada mentrestant. La línia de temps ara mostra la seva versió.",
            },
            panel: {
                details: "Detalls de la tasca",
                edit: "Edita la tasca",
                add: "Afegeix una tasca",
                close: "Tanca els detalls de la tasca",
                hint: "Seleccioneu una tasca a la línia de temps per veure'n els detalls sota la seva fila.",
                noTasks: "Aquest projecte encara no té tasques.",
            },
            conflict: {
                body: "Una altra persona ha canviat aquesta tasca ({{actor}}, {{at}}). Els vostres canvis encara hi són. Reviseu la seva versió abans de tornar a desar.",
                load: "Carrega la seva versió",
            },
            unsaved: {
                body: "Teniu canvis sense desar. Deseu-los o descarteu-los per {{action}}.",
                keep: "Continua editant",
                discard: "Descarta els canvis",
                actions: {
                    open: "obrir «{{title}}»",
                    add: "afegir una tasca nova",
                    leave: "tornar als projectes",
                    close: "tancar la tasca",
                    state: "canviar el projecte",
                },
            },
            deleteDialog: {
                title: "Voleu suprimir la tasca?",
                body: "«{{title}}» se suprimeix del projecte. Se'n conserva l'historial de canvis.",
                confirm: "Suprimeix",
            },
            history: {
                task: "Historial de canvis",
                project: "Historial del projecte",
                empty: "Encara no hi ha canvis registrats.",
                more: "Mostra canvis anteriors",
                by: "{{actor}} · {{at}}",
                actions: {
                    create: "Creat {{subject}}",
                    update: "Canviat {{subject}}",
                    delete: "Suprimit {{subject}}",
                    import_one: "Importada {{count}} tasca",
                    import_other: "Importades {{count}} tasques",
                    export: "Exportat com a CSV",
                    other: "{{action}}",
                },
            },
            editor: {
                title: "Títol",
                type: "Tipus",
                status: "Estat",
                start: "Inici",
                end: "Final",
                at: "Data i hora",
                notes: "Notes",
                order: "Ordre",
                orderHelp: "Les tasques s'ordenen per ordre i després per inici.",
                timezoneNote: "Les hores són en {{timezone}}.",
                offset: "UTC{{offset}}",
                localTime: {
                    invalid: "Introduïu una data i hora entre 1900 i 2200.",
                    skipped:
                        "Aquesta hora no existeix a {{timezone}}: els rellotges se la salten. Trieu una altra hora.",
                    repeated:
                        "Aquesta hora passa dues vegades a {{timezone}}. Trieu a quina us referiu.",
                },
                chooseInstant: "Quina vegada",
                instantChoice: "A UTC{{offset}}",
                saving: "S'està desant…",
                toFix_one: "{{count}} camp per corregir",
                toFix_other: "{{count}} camps per corregir",
                save: "Desa",
                delete: "Suprimeix",
                scheduleNote:
                    "Aquesta tasca prové de la programació d'un paquet. La propera importació de la programació en restableix el títol, el tipus i les dates.",
            },
            validation: {
                title: "Introduïu un títol de com a màxim 200 caràcters.",
                offset: "Introduïu dates vàlides.",
                range: "El final ha de ser posterior a l'inici.",
                milestone: "Una fita no té final.",
                notes: "Les notes han de tenir com a màxim 16.000 caràcters.",
                order: "L'ordre ha de ser un nombre enter de 0 a 1.000.000.",
            },
            status: {
                not_started: "No començada",
                in_progress: "En curs",
                done: "Feta",
            },
            type: {
                task: "Tasca",
                milestone: "Fita",
            },
            units: {
                days_one: "{{count}} dia",
                days_other: "{{count}} dies",
                hours_one: "{{count}} h",
                hours_other: "{{count}} h",
                minutes_one: "{{count}} min",
                minutes_other: "{{count}} min",
            },
            timeline: {
                title: "Línia de temps",
                tasks_one: "{{count}} tasca",
                tasks_other: "{{count}} tasques",
                empty: "Encara no hi ha tasques.",
                editHelp:
                    "Assenyaleu o enfoqueu una tasca per veure'n un resum; seleccioneu-la per editar-la sota la seva fila, o premeu F2 per canviar-ne el nom. Arrossegueu una barra o feu servir ← → per moure-la 24 hores; arrossegueu-ne la vora d'inici o de final, o afegiu Maj a les fletxes, per canviar un extrem.",
                viewHelp:
                    "Assenyaleu o enfoqueu una tasca per veure'n un resum. Seleccioneu-la per veure'n els detalls a sota.",
                touchEditHelp:
                    "Toqueu una tasca per editar-la sota la seva fila. Arrossegueu una barra per moure-la dies sencers, o la vora d'una barra seleccionada per canviar-ne l'inici o el final.",
                touchViewHelp: "Toqueu una tasca per veure'n els detalls a sota.",
                taskLabel: "{{title}}, de {{start}} a {{end}}, {{status}}",
                milestoneLabel: "{{title}}, fita el {{at}}, {{status}}",
                previewEdit: "Feu clic o premeu Retorn per editar, F2 per canviar el nom",
                previewView: "Feu clic o premeu Retorn per veure els detalls",
                resizeStart: "Arrossegueu per canviar l'inici",
                resizeEnd: "Arrossegueu per canviar el final",
                renameLabel: "Canvia el nom de «{{title}}». Retorn desa, Escapada cancel·la.",
                addTask: "Tasca nova",
                addMilestone: "Fita nova",
                untitled: "Sense títol",
                unsaved: "sense desar",
                unsavedLabel: "{{label}}; canvis sense desar, títol «{{title}}»",
                fromSchedule: "De la programació",
                dragReadout: "Deixeu anar per desar. Escapada cancel·la.",
            },
        },
        philippinePassport: "Passaport filipí",
        seamanBook: "Llibreta de mariner",
        philSysID: "Identificació PhilSys",
        iBP: "Col·legi d'Advocats Integrat de Filipines (IBP)",
        driversLicense: "Permís de conduir",
        loading: "Carregant...",
        loadingDataProvider: "Carregant proveïdor de dades...",
        loadingTenantLook: "Carregant...",
        tallySheetImport: {
            title: "Importacions d'actes d'escrutini",
            subtitle:
                "Importa fitxers d'actes d'escrutini ES&S o CSV, previsualitza les urnes generades i aprova-les abans de crear actes d'escrutini.",
            createTitle: "Importar actes d'escrutini",
            detailTitle: "Importació d'acta d'escrutini",
            empty: "Encara no hi ha importacions d'actes d'escrutini.",
            emptyBody:
                "Comença important un fitxer ES&S Enhanced XML o CSV canònic per a aquest esdeveniment electoral.",
            sourceFormat: {
                ESS_ENHANCED_XML: "ES&S Enhanced XML",
                CANONICAL_CSV: "CSV canònic",
            },
            channel: {
                PAPER: "Paper",
                POSTAL: "Postal",
                IN_PERSON: "Presencial",
            },
            table: {
                created: "Creat",
                createdBy: "Creat per",
                file: "Fitxer",
                format: "Format",
                channel: "Canal",
                status: "Estat",
                labels: "Etiquetes",
                annotations: "Anotacions",
                actions: "Accions",
            },
            summary: {
                imported: "Importades",
                changed: "Modificades",
                new: "Noves",
                unchanged: "Sense canvis",
                conflicted: "En conflicte",
                errors: "Errors",
            },
            status: {
                PENDING_REVIEW: "Pendent de revisió",
                APPROVED: "Aprovada",
                DISAPPROVED: "Desaprovada",
                FAILED_VALIDATION: "Validació fallida",
                CONFLICTED: "En conflicte",
                NEW: "Nova",
                CHANGED: "Modificada",
                UNCHANGED: "Sense canvis",
            },
            fields: {
                format: "Format",
                channel: "Canal",
                supportedFormats: "Formats admesos: XML, CSV",
                generatedTallySheet: "Acta d'escrutini generada",
                sourceCandidates: "IDs de candidats d'origen",
                none: "Cap",
            },
            actions: {
                create: "Importar actes d'escrutini",
                review: "Revisar",
                source: "Origen",
                cancel: "Cancel·lar",
                preview: "Previsualitzar",
                save: "Desar importació",
                approve: "Aprovar",
                disapprove: "Desaprovar",
                close: "Tancar",
                openExisting: "Obrir existent",
            },
            notifications: {
                selectFile: "Selecciona un fitxer d'importació abans de previsualitzar-lo",
                duplicateSource:
                    "Aquest hash de fitxer d'origen ja apareix en una importació d'acta d'escrutini anterior.",
                uploadUrlError: "No s'ha pogut crear la URL de pujada",
                uploadError: "No s'ha pogut pujar el fitxer d'importació",
                previewEmpty: "La resposta de la previsualització estava buida",
                previewError: "No s'ha pogut previsualitzar la importació",
                importEmpty: "La resposta de la importació estava buida",
                created: "S'ha creat la importació de l'acta d'escrutini",
                createError: "No s'ha pogut crear la importació",
                reviewEmpty: "La resposta de la revisió estava buida",
                conflicted: "La importació té conflictes de línia base desactualitzats",
                approved: "S'ha aprovat la importació",
                disapproved: "S'ha desaprovat la importació",
                reviewError: "No s'ha pogut revisar la importació",
                sourceUrlError: "No s'ha pogut crear la URL de descàrrega d'origen",
                sourceDownloadError: "No s'ha pogut descarregar el fitxer d'origen",
            },
            pagination: {
                range: "{{rangeStart}}-{{rangeEnd}} de {{total}}",
                previous: "Anterior",
                next: "Següent",
            },
        },
        reconciliation: {
            menuButton: "Sincr. votants ext.",
            categories: {
                VOTED_INTERNET: "Ha votat per Internet",
                VOTED_OTHER_CHANNEL: "Ha votat per un altre canal",
                DISABLED_DELETE_CALL: "Votant deshabilitat",
                DELETION_REVERTED: "Eliminació revertida",
                PROFILE_UPDATE: "Perfil actualitzat",
                VOTER_ADDED: "Votant afegit",
                REENABLED: "Votant rehabilitat",
                VOTED_UNMARKED: "Votant desmarcat com a votat",
                ROW_FAILURE: "Error de fila",
            },
            table: {
                voterId: "ID de Votant",
                field: "Camp",
                category: "Categoria",
                currentValue: "Valor actual",
                newValue: "Valor nou",
                reason: "Motiu",
                rowLabel: "Fila",
                noDifferences: "No s'han trobat diferències - els sistemes estan sincronitzats.",
            },
            wizard: {
                title: "Sincronització de reconciliació externa",
                subtitle: "Sincronitza la llista de votants amb el sistema extern",
                drop: {
                    description:
                        "Deixa anar el fitxer de reconciliació generat pel sistema extern - ambdós diffs (costat extern i costat Sequent) es calculen automàticament i es mostren en taules separades.",
                    fileFormatLabel: "Fitxer CSV",
                    uploading: "Pujant {{fileName}} i calculant ambdós diffs...",
                },
                review: {
                    fileSummary: "{{fileName}} - Seqüència {{sequence}}, generat {{generatedAt}}",
                    rowFailuresWarning:
                        "{{count}} fila(es) no s'han pogut reconciliar de manera segura i queden excloses d'ambdós diffs - vegeu els detalls a continuació.",
                    noDifferences: "No hi ha diferències - ambdós sistemes ja estan sincronitzats.",
                    diffOnlyDifferences:
                        "Aquesta és una comprovació de convergència d'una seqüència ja aplicada. Les diferències es mostren per fer-ne seguiment, però aquesta ronda no es pot tornar a aplicar.",
                    externalDiffTitle: "Diff extern",
                    sequentDiffTitle: "Diff de Sequent",
                    downloadExternalPatch: "Descarregar pedaç extern",
                    externalDiffCaption:
                        "Descarrega el pedaç i lliura'l al sistema extern fora d'aquesta eina. Un cop l'apliqui i generi el següent fitxer de reconciliació, fes clic a 'Enrere' i deixa anar aquest fitxer - 'Aplicar' s'habilita quan aquesta taula estigui buida.",
                    noExternalDifferences: "No hi ha diferències del costat extern.",
                    sequentDiffCaption:
                        "Aplica els canvis directament a Sequent fent clic a 'Aplicar' - no es genera cap fitxer de pedaç per aquests.",
                    noSequentDifferences: "No hi ha diferències del costat de Sequent.",
                },
                applying: {
                    inProgress: "Aplicant els canvis del costat de Sequent...",
                    rowFailures:
                        "{{count}} fila(es) han quedat excloses d'aquesta ronda i necessiten seguiment manual - vegeu els detalls a continuació.",
                    rowFailuresTruncated:
                        "Es mostren les primeres {{shown}} de {{count}} errades de fila. Resoleu la causa comuna i torneu-ho a provar per veure les errades restants.",
                    success: "Tots els canvis del costat de Sequent s'han aplicat correctament.",
                },
                actions: {
                    cancel: "Cancel·lar",
                    back: "Enrere",
                    apply: "Aplicar",
                    next: "Següent",
                    startOver: "Tornar a començar",
                    close: "Tancar",
                },
                confirm: {
                    title: "Confirmar canvis de reconciliació",
                    categoriesNote:
                        "Les categories ressaltades en taronja ({{categories}}) afecten l'estat de vot o deshabiliten votants.",
                    applyChanges: "Aplicar canvis",
                    continue: "Continuar",
                },
                summary: {
                    votedOtherChannel:
                        "marca {{count}} votant(s) com a votat(s) per un altre canal",
                    disabled: "deshabilita {{count}} votant(s)",
                    reenabled: "rehabilita {{count}} votant(s)",
                    votedUnmarked: "desmarca {{count}} votant(s) com a votat",
                    profileUpdated: "actualitza {{count}} perfil(s)",
                    voterAdded: "afegeix {{count}} votant(s)",
                    prefix: "Això aplicarà canvis que {{parts}}.",
                    empty: "No hi ha canvis del costat de Sequent per aplicar.",
                },
                notifications: {
                    envelopeLoadError:
                        "No s'ha pogut carregar el diff de reconciliació - torna-ho a provar.",
                    generateFailed:
                        "No s'ha pogut calcular el diff de reconciliació - consulta el widget de tasques per a més detalls.",
                    applyFailed:
                        "No s'han pogut aplicar els canvis del costat de Sequent - consulta el widget de tasques per a més detalls.",
                    uploadUrlError: "No s'ha pogut obtenir una URL de pujada",
                    generateTaskError: "No s'ha pogut iniciar la tasca de diff de reconciliació",
                    uploadError: "No s'ha pogut pujar el fitxer de reconciliació",
                    applyTaskError: "No s'ha pogut iniciar la tasca d'aplicació",
                    applyError: "No s'han pogut aplicar els canvis de reconciliació",
                },
            },
        },
        tasksScreen: {
            noPermissions: "No tens permís per accedir als registres.",
            title: "Execució de tasques",
            subtitle: "Informació sobre les tasques executades",
            taskInformation: "Informació de la tasca",
            status: "estat: {{status}}",
            ok: "D'acord",
            column: {
                id: "Índex",
                name: "Nom de la tasca",
                type: "Tipus",
                execution_status: "Estat",
                progress: "Progrés",
                start_at: "Hora d'inici",
                end_at: "Hora de finalització",
                executed_by_user: "Executor",
                annotations: "Anotacions",
                labels: "Etiquetes",
                logs: "Registres",
            },
            tasksExecution: {
                APPLY_RECONCILIATION_PATCH: "Aplicar pedaç de reconciliació",
                CREATE_BALLOT_RECEIPT: "Crear justificant de papereta",
                GENERATE_BALLOT_PUBLICATION: "Generar publicació de paperetes",
                GENERATE_RECONCILIATION_PATCHES: "Generar pedaços de reconciliació",
                GENERATE_TEMPLATE: "Generar plantilla",
                IMPORT_APPLICATION: "Importar sol·licituds",
                DELETE_TENANT: "Suprimir llogater",
                RESET_TENANT: "Restablir llogater",
                RUN_SIGNED_ACTION: "Executar acció signada",
                PUBLISH_BALLOT: "Publicar papereta",
                VOTER_INFORMATION_LETTER: "Carta d'informació per al votant",
                EXPORT_MONITORING_DATA: "Exportar Dades de Monitorització",
                AUDIT_ELECTORAL_LOG: "Auditar registre electoral",
                EXPORT_ELECTION_EVENT: "Exportar esdeveniment electoral",
                CREATE_ELECTION_EVENT: "Crear Esdeveniment Electoral",
                IMPORT_ELECTION_EVENT: "Importar esdeveniment electoral",
                IMPORT_USERS: "Importar usuaris",
                EDIT_USER: "Editar votant",
                IMPORT_CANDIDATES: "Importar candidats",
                EXPORT_VOTERS: "Exportar votants",
                CREATE_TRANSMISSION_PACKAGE: "Crear paquet de transmissió",
                EXPORT_BALLOT_PUBLICATION: "Exporta Publicació de Butlleta",
                EXPORT_ACTIVITY_LOGS_REPORT: "Exportar Informe de Registres d'Activitat",
                EXPORT_TENANT_LOGS: "Exportar Bitàcola de l'Inquilí",
                GENERATE_REPORT: "Generar informe",
                GENERATE_TRANSMISSION_REPORT: "Generar informe de transmissió",
                EXPORT_TRUSTEES: "Exportar Autoritats",
                EXPORT_APPLICATION: "Exportar Sol·licituds",
                EXPORT_TENANT_CONFIG: "Exporta la Configuració del Llogater",
                IMPORT_TENANT_CONFIG: "Importa la Configuració del Llogater",
                APPLY_CONFIGURATION_PACKAGE: "Aplica el Paquet de Configuració",
                RENDER_DOCUMENT_PDF: "Generar el document PDF",
                CREATE_TENANT: "Crear Llogater",
                EXPORT_TEMPLATES: "Exportar plantilles",
                IMPORT_TEMPLATES: "Importar plantilles",
                DELETE_ELECTION_EVENT: "Esborrar esdeveniment electoral",
                DELETE_VOTERS: "Esborrar votants",
                PREPARE_PUBLICATION_PREVIEW: "Preparar la vista prèvia de la publicació",
                EXPORT_TALLY_RESULTS_XLSX: "Exporta els resultats del recompte en format XLSX",
                EXPORT_CERTIFICATE_AUTHORITIES: "Exportar autoritats de certificació",
                PUBLISH_RESULTS_WEBSITE: "Publicar el lloc web de resultats",
            },
            documentAccess: {
                title: "Accés al document",
                sensitivityNotice:
                    "Informació sensible. Compartiu aquesta contrasenya només amb el destinatari previst.",
                passwordLabel: "Contrasenya per obrir el PDF xifrat",
                showPassword: "Mostra la contrasenya",
                copyPassword: "Copia la contrasenya",
                passwordCopied: "Contrasenya copiada",
                passwordError: "No s'ha pogut recuperar la contrasenya del PDF",
                copyError: "No s'ha pogut copiar la contrasenya",
                guidance:
                    "La contrasenya només es carrega després de triar Mostra la contrasenya. Després de carregar-la, aquí apareix un camp de només lectura amb l'opció de copiar.",
            },
            progress: {
                unreported: "Aquesta tasca no informa del seu progrés",
                ofTotal: "{{done}} de {{total}}",
                ofTotalWithUnit: "{{done}} de {{total}} {{unit}}",
                soFar: "{{done}} fins ara",
                soFarWithUnit: "{{done}} {{unit}} fins ara",
                stale_one: "sense novetats des de fa {{count}} minut",
                stale_other: "sense novetats des de fa {{count}} minuts",
                updatedSeconds_one: "Actualitzat fa {{count}} segon",
                updatedSeconds_other: "Actualitzat fa {{count}} segons",
                updatedMinutes_one: "Actualitzat fa {{count}} minut",
                updatedMinutes_other: "Actualitzat fa {{count}} minuts",
                units: {
                    areas: "àrees",
                    files: "fitxers",
                    voters: "votants",
                },
                ballotPublication: {
                    building: "Creant paperetes",
                    uploading: "Pujant fitxers de paperetes",
                },
                importVoters: {
                    creating: "Creant votants",
                },
            },
            widget: {
                taskTitle: "Tasca: {{title}}",
                viewTask: "Veure Tasca",
                showLogs: "Mostrar registres",
                hideLogs: "Amagar registres",
                downloadDocument: "Descarregar Fitxer",
                downloadHashManifest: "Manifest de hashes",
            },
            exportTasksExecution: {
                success: "L'exportació s'ha completat amb èxit",
                error: "Error en exportar l'Execució de Tasques",
            },
        },
        tenantLogs: {
            explanation: {
                action: "Acció: {{action}}",
                outcome: {
                    succeeded: "Acceptada (HTTP {{status}})",
                    denied: "Denegada (HTTP {{status}})",
                    failed: "Fallida (HTTP {{status}})",
                },
                by: "Demanada per {{username}} ({{userId}})",
                detail: "{{name}}: {{value}}",
                board: "Registre: {{board}}",
                publicKey: "Clau pública del registre: {{key}}",
            },
        },
        logsScreen: {
            configurationPackage: englishTranslation.translations.logsScreen.configurationPackage,
            readiness: {
                passed: "Superat",
                failed: "Fallat",
                checkResult: "{{outcome}}: {{description}}",
                checkResultWithMessage:
                    "{{outcome}}: {{description}} Condició registrada: «{{message}}»",
                description: {
                    VotersImported: "Fitxer de votants importat.",
                    ReadinessVerified:
                        "Preparació de l’esdeveniment oficial verificada amb l’esdeveniment provat.",
                },
                checks: {
                    configuration:
                        "Tots dos esdeveniments tenen el mateix contingut aprovat, aprovadors verificats i àrees.",
                    certified_voters:
                        "Tots dos esdeveniments coincideixen en el fitxer certificat de votants i els recomptes actuals per àrea.",
                    official_zero:
                        "L’esdeveniment oficial mai ha obert la votació i no té vots ni sessions de recompte.",
                    publication:
                        "La publicació oficial coincideix amb la seva configuració signada.",
                    tested_finished:
                        "Cada elecció provada que va obrir la votació està tancada i les seves urnes estan segellades; les eleccions sense usar no ho necessiten.",
                },
                fields: {
                    report: "Informe de preparació",
                    passed: "Superat",
                    checked_at: "Data de comprovació",
                    evidence: "Evidència",
                    official: "Esdeveniment oficial",
                    tested: "Esdeveniment provat",
                    official_event_id: "ID de l’esdeveniment oficial",
                    tested_event_id: "ID de l’esdeveniment provat",
                    event_id: "ID de l’esdeveniment",
                    election_id: "ID de l’elecció",
                    configuration: "Configuració",
                    external_id: "ID extern",
                    revision: "Revisió",
                    content_sha256: "SHA-256 del contingut",
                    manifest_sha256: "SHA-256 del manifest",
                    approvers: "Aprovadors verificats",
                    areas: "Àrees",
                    voters: "Importació de votants",
                    import_id: "ID d’importació",
                    document_id: "ID del document",
                    file_name: "Nom del fitxer",
                    sha256: "SHA-256 del fitxer",
                    declared_sha256: "SHA-256 declarat",
                    counts_by_area: "Votants per àrea",
                    imported_at: "Data d’importació",
                    voter_log_delivered: "Importació signada registrada",
                    current_voter_counts: "Votants actuals per àrea",
                    voter_import_in_progress: "Importació de votants activa",
                    status: "Estat",
                    elections: "Eleccions",
                    ballot_count: "Vots emmagatzemats",
                    received_ballot_count: "Vots rebuts en revisió",
                    tally_session_count: "Sessions de recompte",
                    publication: "Publicació",
                    publication_id: "ID de publicació",
                    publication_ids: "ID de les publicacions",
                    matches_manifest: "Coincideix amb el manifest signat",
                    design_count: "Dissenys publicats",
                    seal_at_close: "Segellar al tancament",
                    expected_boxes: "Urnes previstes",
                    sealed_boxes: "Urnes segellades",
                    all_channels_closed: "Tots els canals tancats",
                    locked_down: "Bloquejat",
                    log_entry_id: "ID de l’entrada del registre",
                },
            },
            noPermissions: "No tens permís per accedir a les bitàcoles.",
            title: "Bitàcoles",
            subtitle:
                "Tot el que es fa en aquest esdeveniment electoral. Els inicis de sessió i els canvis fora d'ell són a Configuració > Bitàcoles.",
            empty: "No s'han trobat entrades.",
            tenant: {
                subtitle:
                    "Inicis de sessió, comptes del personal i rols, configuració i esdeveniments electorals d'aquesta organització. Cada esdeveniment electoral desa la seva pròpia bitàcola a la seva pestanya Bitàcoles.",
                noPermissions: "No tens permís per veure aquesta bitàcola.",
            },
            entry: {
                title: "Entrada de bitàcola {{id}}",
                statementKind: "Tipus de declaració",
                eventType: "Tipus d'esdeveniment",
                logType: "Tipus de registre",
                when: "Quan",
                utc: "{{time}} UTC",
                who: "Qui",
                userId: "ID d'usuari {{id}}",
                role: "Rol {{role}}",
                unknownAccount: "Compte desconegut (no es registra el nom escrit)",
                madeIn: "Fet a",
                changed: "Canviat",
                objectId: "ID {{id}}",
                actionLabel: "Acció",
                details: "Detalls",
                origin: {
                    "hasura": "Portal d'administració (a través de Hasura)",
                    "harvest": "Portal d'administració (a través de Harvest)",
                    "windmill": "Portal d'administració (una tasca de Windmill)",
                    "keycloak-console":
                        "Consola d'administració de Keycloak, fora del portal d'administració",
                    "service-account":
                        "Compte de servei de Step, per un canvi fet al portal d'administració",
                },
                action: {
                    create: "Creat",
                    update: "Actualitzat",
                    delete: "Eliminat",
                    import: "Importat",
                    export: "Exportat",
                    archive: "Arxivat",
                    unarchive: "Desarxivat",
                    enable: "Activat",
                    disable: "Desactivat",
                    reset_password: "Contrasenya restablerta",
                    grant: "Concedit",
                    revoke: "Revocat",
                },
                objectType: {
                    tenant: "Configuració de l'inquilí",
                    tenant_log: "Bitàcola de l'inquilí",
                    staff_account: "Compte del personal",
                    role: "Rol",
                    template: "Plantilla",
                    trustee: "Fideïcomissari",
                    election_type: "Tipus d'elecció",
                    election_event: "Esdeveniment electoral",
                    election: "Elecció",
                    contest: "Contesa",
                    candidate: "Candidat",
                    area: "Àrea",
                },
                values: {
                    title: "Valors anteriors i nous",
                    field: "Camp",
                    old: "Valor anterior",
                    new: "Valor nou",
                    none: "(cap)",
                    secret: "Canviat. Els valors secrets no es registren mai.",
                    yes: "Sí",
                    no: "No",
                    sha: "SHA-256 {{hash}}",
                },
                field: {
                    tenant: {
                        slug: "Nom curt",
                        isActive: "Actiu",
                        logsTimezone: "Fus horari de la bitàcola de l'inquilí (Idiomes)",
                        languages: "Idiomes",
                        enabledLanguages: "Idiomes habilitats (Idiomes)",
                        defaultLanguage: "Idioma per defecte (Idiomes)",
                        languageDetection: "Detecció de l'idioma (Idiomes)",
                        translations: "Traduccions (Localització)",
                        sms: "SMS",
                        mail: "Correu electrònic",
                        gapiKey: "Clau de l'API de Google (Integracions)",
                        gapiEmail: "Correu de l'API de Google (Integracions)",
                        helpLinks: "Enllaços d'ajuda (Aparença)",
                        displayName: "Nom de l'organització (Aparença)",
                        votingCountries: "Països bloquejats per votar (Països)",
                        enrollCountries: "Països bloquejats per inscriure's (Països)",
                        logoUrl: "Logotip (Aparença)",
                        css: "CSS personalitzat (Aparença)",
                        votingChannels: "Canals de votació",
                        onlineVoting: "Vot en línia (Canals de votació)",
                        kioskVoting: "Vot en quiosc (Canals de votació)",
                        telephoneVoting: "Vot telefònic (Canals de votació)",
                        earlyVoting: "Vot anticipat (Canals de votació)",
                        paperVoting: "Vot en paper (Canals de votació)",
                    },
                },
                signIn: {
                    title: "Inici de sessió i seguretat del compte",
                    event: "Esdeveniment de Keycloak",
                    error: "Error",
                    authentication: "Autenticació",
                    credential: "Credencial",
                    failures: "Errors seguits",
                    client: "Client",
                    ipAddress: "Adreça IP",
                },
                keycloak: {
                    title: "Canvi a Keycloak",
                    account: "Compte",
                    operation: "Operació",
                    appliesTo: "S'aplica a",
                    resource: "Recurs",
                    newValue: "Valor nou",
                    error: "Error",
                },
                importedFile: {
                    title: "El fitxer importat",
                    declared: "Suma de verificació declarada",
                    sha256: "SHA-256 del fitxer",
                    declaredSha256: "SHA-256 declarat",
                    document: "Document",
                    checksum: {
                        undeclared: "No se n'ha declarat cap",
                        matches: "Coincideix amb el fitxer",
                        mismatch: "No coincideix amb el fitxer",
                    },
                    counts: {
                        count: "Files",
                        elections: "Eleccions",
                        contests: "Contesses",
                        candidates: "Candidats",
                        areas: "Àrees",
                        area_contests: "Àrees per contesa",
                        sections: "Seccions de configuració",
                    },
                },
                deletedEvent: {
                    title: "La bitàcola de l'esdeveniment electoral eliminat",
                    lastEntry: "Darrera entrada",
                    stateHash: "Hash d'estat",
                    logDatabase: "Base de dades de la bitàcola",
                    status: "Estat",
                    retired:
                        "Descarregada i conservada fins que s'esborri segons la política de conservació",
                    task: "Tasca",
                    systemKey: "La clau de sistema de la bitàcola",
                },
                exported: {
                    title: "Exportació",
                    entries: "Entrades",
                    sha256: "SHA-256 del fitxer",
                    document: "Document",
                    scope: {
                        TENANT_LOG: "Tota la bitàcola de l'inquilí",
                        ACCOUNT: "Un compte",
                        ACCOUNT_WITH_EVENTS:
                            "Un compte, amb les seves entrades a cada esdeveniment electoral",
                        ALL: "Tot l'esdeveniment electoral",
                        ELECTION: "Una elecció",
                        AREA: "Una àrea",
                    },
                },
                writer: {
                    title: "Escriptor de la bitàcola",
                    release: "Versió",
                    lastEntry: "Darrera entrada publicada",
                },
                signatures: {
                    title: "Bitàcola i signatures",
                    log: "Bitàcola",
                    tenantLog: "Bitàcola de l'inquilí",
                    eventLog: "Bitàcola de l'esdeveniment electoral",
                    signedBy: "Signat per",
                    adminKey: "Clau d'administració de {{name}}",
                    systemOnly: "Només la clau de sistema de la bitàcola",
                    systemSignature: "Signatura del sistema",
                    approverKeyFingerprint: "Empremta SHA-256 de la clau pública de qui ha aprovat",
                    approverKeyFingerprintDetail:
                        "Tal com la va registrar aquesta aprovació. No és l'empremta del certificat, la signatura, una clau en ús avui ni la signatura del sistema del registre.",
                    publicKey: "Clau d'administració publicada",
                },
            },
            actions: {
                csv: "Exportar en CSV",
                pdf: "Exportar en PDF",
                audit: "Auditar",
            },
            auditDialog: {
                title: "Auditar el registre electoral",
                confirm: "Auditar",
                description:
                    "L'auditoria comprova cada entrada del registre amb el seu registre Merkle i verifica els punts de control publicats. El resultat es desa com una tasca.",
            },
            exportdialog: {
                description:
                    "Si us plau, confirmeu que voleu executar aquesta acció; pot trigar una estona a completar-se.",
                title: "Exporta els registres",
                from: "Des de",
                to: "Fins a",
                timeZone: "Fus horari",
                format: "Format",
                csv: "CSV",
                pdf: "PDF",
                sql: "SQL",
                scope: {
                    label: "Abast",
                    tenant: {
                        TENANT_LOG: "Tota la bitàcola de l'inquilí",
                        ACCOUNT: "Un compte",
                    },
                    event: {
                        ALL: "Tot l'esdeveniment electoral",
                        ELECTION: "Una elecció",
                        AREA: "Una àrea",
                        ACCOUNT: "Un compte",
                    },
                },
                username: "Nom d'usuari",
                election: "Elecció",
                area: "Àrea",
                filters: {
                    all: "Tots",
                    countries: "Països",
                    accountKind: "Tipus de compte",
                    tallyAuthorization:
                        "Només autoritzacions d'escrutini i tancament (signatures SBEI)",
                    kind: {
                        SBEI: "SBEI",
                        OFOV: "OFOV",
                        VOTER: "Votants",
                    },
                },
                withElectionEvents:
                    "Inclou les entrades d'aquest compte a cada esdeveniment electoral",
                rowsNameLog: "Les files dels esdeveniments electorals indiquen la seva bitàcola.",
                recorded: "La mateixa exportació queda registrada en aquesta bitàcola.",
                zoneNote:
                    "Cada fila conserva la seva hora en UTC (ISO 8601) i en {{abbr}}, amb el nom del fus horari. L'interval de dates inclou els dos extrems, en {{abbr}}.",
                zoneNotePdf:
                    "El PDF mostra cada hora en {{abbr}}. L'interval de dates inclou els dos extrems, en {{abbr}}.",
                rowZones: "El fus horari de l'elecció de cada fila",
                zoneNoteRows:
                    "Cada fila conserva la seva hora en UTC (ISO 8601) i en el fus horari de la seva elecció, amb el nom del fus horari. L'interval de dates inclou els dos extrems, en {{abbr}}.",
                zoneNoteRowsPdf:
                    "El PDF mostra cada hora en el fus horari de la seva elecció. L'interval de dates inclou els dos extrems, en {{abbr}}.",
            },
            filter: {
                createdFrom: "Creat des de",
                reference: "Codi de referència",
                createdTo: "fins a",
                statementTimestampFrom: "Marca de temps de la declaració des de",
                statementTimestampTo: "Marca de temps de la declaració fins a",
                timeZone: "Fus horari",
            },
            statementKind: {
                Unknown: "Entrada desconeguda",
                CastVote: "Vot emès",
                CastVoteError: "Error en emetre el vot",
                ElectionPublish: "Elecció publicada",
                ElectionVotingPeriodOpen: "Votació oberta (elecció)",
                ElectionVotingPeriodClose: "Votació tancada (elecció)",
                ElectionVotingPeriodPause: "Votació en pausa (elecció)",
                ElectionEventVotingPeriodOpen: "Votació oberta (esdeveniment)",
                ElectionEventVotingPeriodClose: "Votació tancada (esdeveniment)",
                ElectionEventVotingPeriodPause: "Votació en pausa (esdeveniment)",
                KeyGeneration: "Claus generades",
                KeyInsertionStart: "Inici de la inserció de claus",
                KeyInsertionCeremony: "Cerimònia d'inserció de claus",
                TallyOpen: "Recompte iniciat",
                TallyClose: "Recompte finalitzat",
                TallyResumedWithResolution: "Recompte reprès després d'una resolució",
                TallyPausedPendingResolution: "Recompte en pausa pendent de resolució",
                TallyTieResolved: "Empat resolt",
                TallyTieResolutionUpdated: "Resolució d'empat actualitzada",
                SendTemplate: "Plantilla enviada",
                SendCommunications: "Missatges enviats",
                KeycloakUserEvent: "Esdeveniment de compte d'usuari",
                VoterPublicKey: "Clau pública del votant",
                AdminPublicKey: "Clau pública de l'administrador",
                CertificateAuthEvent: "Inici de sessió amb certificat",
                PhoneBlacklistUpdated: "Llista de telèfons bloquejats actualitzada",
                ResultsPublicationAction: "Publicació de resultats",
                ExternalApiRequest: "Sol·licitud a l'API externa",
                ExternalReconciliation: "Conciliació externa",
                BallotPublicationFailure: "Error en publicar la papereta",
                ElectoralLogCheckpoint: "Punt de control de la bitàcola",
                ElectoralLogContinuation: "Continuació de la bitàcola",
                MonitoringConfigChanged: "Configuració de monitoratge canviada",
                SigningRequestCreated: "Sol·licitud de signatura creada",
                SigningCertificateOpenFailed: "No s'ha pogut obrir el certificat de signatura",
                SigningRequestSigned: "Sol·licitud de signatura signada",
                SigningSignatureRefused: "Signatura rebutjada",
                SigningCertificateRegistered: "Certificat de signatura registrat",
                SigningHandover: "Signatura traspassada",
                SigningRequestCancelled: "Sol·licitud de signatura cancel·lada",
                SigningRequestExpired: "Sol·licitud de signatura caducada",
                SigningRequestCompleted: "Llindar d'aprovacions assolit",
                SigningActionExecuted: "Acció aprovada finalitzada o fallida",
                SigningRuleChanged: "Regla de signatura canviada",
                SigningPermissionChanged: "Permís de signatura canviat",
                SigningIssuerChanged: "Emissor de signatura canviat",
                SigningChecksChanged: "Comprovacions de signatura canviades",
                SigningCertificateRevoked: "Certificat de signatura revocat",
                SigningRequestsExported: "Sol·licituds de signatura exportades",
                LifecycleWindowChanged: "Finestra del calendari de votació canviada",
                ScheduleRecomputeApplied: "Calendari recalculat",
                ScheduleImported: "Calendari importat",
                ScheduledOutcomeChanged: "Resultat programat canviat",
                ElectionInitialized: "Elecció inicialitzada",
                LockdownChanged: "Bloqueig canviat",
                ConfigurationPackageImported: "Paquet de configuració importat",
                ReportGenerated: "Informe generat",
                ApprovalMatrixUpdated: "Matriu d'aprovacions actualitzada",
                BallotBoxSealed: "Urna segellada",
                BallotBoxSealFailed: "Error en segellar l'urna",
                TallyBallotBoxVerified: "Urna verificada per al recompte",
                TallyBallotBoxRejected: "Urna rebutjada per al recompte",
                TenantLogOpened: "Bitàcola de l'inquilí oberta",
                TenantAdminAction: "Acció d'administració de l'inquilí",
                AdminChange: "Canvi administratiu",
                KeycloakAdminEvent: "Esdeveniment d'administració d'identitats",
                LogsExported: "Bitàcoles exportades",
                LogWriterStarted: "Escriptor de la bitàcola iniciat",
                LogWriterStopped: "Escriptor de la bitàcola aturat",
                TransmissionFileDownloaded: "Fitxer de transmissió descarregat",
                VotersImported: "Votants importats",
                ReadinessVerified: "Preparació verificada",
                BallotReceived: "Papereta rebuda",
                BallotAudited: "Papereta auditada",
                PseudonymResolved: "Pseudònim resolt",
                ForensicRead: "Lectura forense",
                CastVoteSealKeyPublished: "Publicació de la clau de xifratge dels vots emesos",
                BallotDatabaseSealed: "Base de dades de vots segellada",
            },
            signingActivity: {
                row: {
                    created: "S’ha creat una sol·licitud de signatura per a {{action}}",
                    approved: "S’ha signat l’aprovació per a {{action}}",
                    quorum: "S’han recollit les aprovacions necessàries per a {{action}}",
                    completed: "Acció completada: {{action}}",
                    failed: "L’acció ha fallat: {{action}}",
                    cancelled: "S’ha cancel·lat la sol·licitud de signatura per a {{action}}",
                    expired: "La sol·licitud de signatura per a {{action}} ha caducat",
                    rejected: "S’ha rebutjat la signatura",
                    progress: "({{approved}} de {{required}})",
                    reference: "referència {{reference}}",
                },
            },
            scheduledOutcome: {
                outcome: {
                    "waiting-for-initialization": "Esperant la inicialització",
                    "runs": "s'executa",
                    "runs-unsigned": "s'executa sense signatures",
                    "refused": "es rebutja",
                },
                check: {
                    "initialization": "La inicialització requerida és incompleta",
                    "voting-close": "La votació no es pot obrir després del termini de tancament",
                    "needs-signatures": "signatures necessàries",
                    "covered": "a la configuració signada",
                    "unsigned-close": "tancament sense signatures",
                    "stricter-copy": "configuració actual o publicada",
                    "defaults": "encara no s'ha publicat res",
                },
                changed: "Ara {{after}} (abans: {{before}}).",
                result: "Resultat: {{outcome}}.",
                deciding: "Comprovació decisiva: {{check}}. {{value}}",
                authorizedBy: "Autoritzat per la configuració {{code}}.",
                nextStep: "Pas següent: {{step}}",
                reason: {
                    "ballot-box-seal-policy":
                        "Es manté tancada: amb «Segellar en tancar», la votació que s'ha tancat continua tancada.",
                    "never-opened-kept-open":
                        "No hi ha res a tancar segons la programació: el lloc de votació no s'ha obert mai, així que es queda com està.",
                },
            },
            column: {
                id: "ID",
                statement_kind: "Tipus de declaració",
                created: "Creat",
                statement_timestamp: "Marca de temps de declaració",
                message: "Missatge",
                user_id: "ID d'usuari",
                username: "Nom d'Usuari",
                sender_pk: "Clau primària de l'emissor",
                log_type: "Tipus de registre",
                event_type: "Tipus d'esdeveniment",
                description: "Descripció",
                version: "Versió",
            },
            main: {
                title: "Bitàcola de Base de Dades Principal",
            },
            iam: {
                title: "Bitàcola de Base de Dades de IAM",
            },
            ballotBoxSeal: {
                sealHash: "Hash del segell: {{hash}}",
                counted: "{{counted}} de {{inBox}} paperetes comptades.",
                notCounted_one:
                    "L'altra papereta es va substituir per una papereta posterior del mateix votant, es va descartar o la va emetre un votant que no és elegible.",
                notCounted_other:
                    "Les altres {{count}} paperetes es van substituir per una papereta posterior del mateix votant, es van descartar o les van emetre votants que no són elegibles.",
                closeRequest:
                    "Tancada per la sol·licitud de signatura «Tancar la votació» {{request}}.",
                noCloseRequest:
                    "Tancada sense sol·licitud de signatura «Tancar la votació» («Detenir el període de votació» o el tancament programat).",
                failedReason: "Motiu: {{reason}}",
                failedLocked: "L'urna continua bloquejada i no està segellada: és una incidència.",
                verifiedCounted: "{{counted}} paperetes comptades a partir del segell.",
                tallySession: "Sessió de recompte {{session}}.",
                differs: "Diferències: {{differs}}",
            },
        },
        areas: {
            common: {
                title: "Àrees",
                subTitle: "Configuració d'Àrea.",
                deleteError: "Error esborrant Àrea",
            },
            createAreaSuccess: "Àrea creada",
            updateAreaSuccess: "Àrea actualizada",
            createAreaError: "Error creant àrea",
            sequent_backend_area_contest: "Preguntes de l'Àrea",
            empty: {
                header: "No hi ha Àrees encara.",
                action: "Crear una Àrea",
            },
            formImputs: {
                allowEarlyVoting: "Permetre Votació Anticipada",
            },
        },
        integrationsScreen: {
            common: {
                gapiKey: "Clau de Compte de Servei de Google Calendar",
                gapiEmail: "Correu d'Autenticació de Google Calendar",
                gapiKeyHelper:
                    "La clau desada no es mostra. Enganxeu una clau nova per substituir-la.",
                gapiKeySaved: "Clau de Compte de Servei de Google Calendar desada",
            },
            errors: {
                invalidGapiKey: "Format de Clau de Compte de Servei de Google Calendar invàlid",
                saveGapiKey: "No s'ha pogut desar la Clau de Compte de Servei de Google Calendar",
            },
        },
        lookAndFeelScreen: {
            common: {
                helpLinks: "Enllaços d'Ajuda",
                logoUrl: "URL del Logotip",
                css: "CSS Personalitzat",
                displayName: "Nom visible",
                displayNameHelp:
                    "El nom de l'organització en els missatges que l'esmenten. Buit: el nom curt del llogater.",
            },
            errors: {
                invalidHelpLinks: "Format d'Enllaços d'Ajuda invàlid",
            },
        },
        electionTypeScreen: {
            noPermissions: "No tens permís per accedir a la configuració.",
            common: {
                title: "Tipus d'Elecció",
                subtitle: "Configuració del Tipus d'Elecció",
                onlineVoting: "Votació en Línia",
                kioskVoting: "Votació en Quiosc",
                telephoneVoting: "Votació Telefònica",
                settingTitle: "Configuració",
                settingSubtitle: "Ajustos generals",
                createNew: "Crear un Tipus d'Elecció",
                emptyHeader: "No hi ha Tipus d'Elecció encara.",
                emptyBody: "Vols crear-ne un?",
            },
            create: {
                title: "Crear Tipus d'Elecció",
            },
            edit: {
                title: "Editar Tipus d'Elecció",
            },
            tabs: {
                votingChannels: "CANALS DE VOTACIÓ",
                electionTypes: "TIPUS D'ELECCIÓ",
                localization: "LOCALITZACIÓ",
                languages: "IDIOMES",
                integrations: "INTEGRACIONS",
                lookAndFeel: "PERSONALITZACIÓ D'APARENÇA",
                schedules: "ESDEVENIMENTS PROGRAMATS",
                trustees: "AUTORITATS",
                BackupRestore: "SAUVEGARDE / RESTAURATION",
                logs: "BITÀCOLES",
            },
        },
        trusteesSettingsScreen: {
            common: {
                emptyHeader: "Encara no hi ha fiduciàries.",
                createNew: "Crear fiduciari",
                title: "Fiduciari",
                subtitle: "Configuració del fiduciari",
                emptyBody: "Vols crear-ne un?",
            },
            create: {
                title: "Crear fiduciari",
            },
            edit: {
                title: "Editar fiduciari",
            },
        },
        scheduleScreen: {
            noPermissions: "No tens permís per accedir a la configuració.",
            createScheduleSuccess: "Data creada",
            createScheduleError: "Error creant data",
            deleteScheduleSuccess: "Data esborrada",
            deleteScheduleError: "Error esborrant data",
            common: {
                title: "Programat",
                subtitle: "Configuració de dates",
                createNew: "Crear data",
                emptyHeader: "Encara no hi ha dates.",
                emptyBody: "Vols crear-ne una?",
            },
            create: {
                title: "Crear data",
                selectSchedule:
                    "Seleccioneu un horari de la llista predefinida o escriviu-ne un de personalitzat",
            },
            edit: {
                title: "Editar data",
            },
            eventTypes: {
                SYSTEM_LOCKDOWN_FOR_INTERNET_VOTING_SETTINGS:
                    "Bloqueig del sistema per a la finalització de la configuració de votació per Internet",
                START_PRE_REGISTRATION_OVCS: "Inici de la preinscripció per a OVCS",
                END_PRE_REGISTRATION_OVCS: "Fi de la preinscripció per a OVCS",
                START_TEST_VOTING_PERIOD: "Inici del període de votació de prova",
                END_TEST_VOTING_PERIOD: "Fi del període de votació de prova",
                START_INTERNET_VOTING_PERIOD: "Inici del període de votació per Internet",
                END_INTERNET_VOTING_PERIOD: "Fi del període de votació per Internet",
                LAB_TEST: "Prova de laboratori",
                FIELD_TEST: "Prova de camp",
                MOCK_ELECTIONS: "Eleccions simulades",
                FTS: "FTS",
            },
        },
        dashboard: {
            voteByDay: "Vots per dia",
            votesOverTime: "Vots al llarg del temps",
            timeResolution: "Resolució temporal",
            timeRange: "Interval de temps",
            minute: "Minut",
            hour: "Hora",
            day: "Dia",
            votersByChannels: "Votants per canals",
            voterLoginURL: "URL d'inici de sessió dels votants",
            voterEnrollURL: "URL d'inscripció de votants",
            voterEnrollKioskURL: "Kiosk URL d'inscripció de votants",
            showQrCode: "Mostra el codi QR: {{link}}",
            closeQrCode: "Tanca",
            copyUrl: "Copia l'URL: {{link}}",
            urlCopied: "URL copiada: {{link}}",
            urlCopyError: "No s'ha pogut copiar l'URL: {{link}}",
            ballotBoxes: {
                show: "Mostra les urnes",
                loadError:
                    "No s'han pogut llegir els segells de les urnes. Recarregueu la pàgina o comproveu la connexió amb el servidor.",
                title: "Urnes",
                sealing:
                    "La votació s'ha tancat a les {{closed}}. Les urnes se segellen quan acaba el període de gràcia, a les {{deadline}}.",
                sealed: "La votació s'ha tancat a les {{closed}}. Les urnes estan segellades: no es pot afegir, canviar ni esborrar cap papereta.",
                failed: "La votació s'ha tancat a les {{closed}}. Una urna no s'ha pogut segellar: continua bloquejada i la incidència consta als registres.",
                closedBySignatures:
                    "Tancada amb les signatures de {{names}}, codi de signatura {{code}}.",
                closedByUser: "Tancada per {{username}}.",
                closedBySchedule: "Tancada pel tancament programat de la votació.",
                column: {
                    area: "Àrea",
                    status: "Estat",
                    inTheBox: "A l'urna",
                    counted: "Comptades",
                    sealedAt: "Segellada",
                    sealHash: "Hash del segell",
                    record: "Acta de segellat",
                },
                status: {
                    open: "Oberta",
                    sealing: "Es segella a les {{time}}",
                    publishing: "Segellada, en publicació",
                    sealed: "Segellada",
                    failed: "No segellada: incidència",
                    due: "Segellant ara",
                    overdue: "Segellat endarrerit",
                },
                help: {
                    publishing:
                        "L'urna està bloquejada i el seu segell és al tauler d'anuncis. S'està publicant la seva acta de segellat.",
                    counted:
                        "Paperetes que compten: l'última papereta vàlida de cada votant elegible. Les altres de l'urna es van substituir per una papereta posterior del mateix votant, es van descartar o les van emetre votants que no són elegibles.",
                },
                copyHash: "Copiar el hash del segell",
                copied: "Hash del segell copiat",
                copyError: "No s'ha pogut copiar el hash del segell",
                notYet: "Encara no",
                openRecord: "Obrir l'acta de segellat de {{area}}",
                downloadRecord: "Descarregar l'acta de segellat de {{area}}",
                recordRestricted:
                    "Restringida: demaneu-la a un administrador que pugui descarregar documents.",
                recordError: "No s'ha pogut descarregar l'acta de segellat. Torneu-ho a provar.",
                recordMissing:
                    "Falta el document de l'acta de segellat: notifiqueu-ho com a incidència.",
                beforeClose: "L'urna de cada àrea se segella quan es tanca la votació.",
                notStarted:
                    "La votació encara no s'ha obert. L'urna de cada àrea se segella quan es tanca la votació.",
                openOn: "La votació està oberta a: {{channels}}. L'urna de cada àrea se segella quan es tanca la votació.",
                paused: "La votació està en pausa. L'urna de cada àrea se segella quan es tanca la votació.",
                holding_one:
                    "{{channels}} està habilitat i no s'ha tancat: atureu-lo per segellar les urnes.",
                holding_other:
                    "{{channels}} estan habilitats i no s'han tancat: atureu-los per segellar les urnes.",
                sealingNow: "La votació s'ha tancat a les {{closed}}. S'estan segellant les urnes.",
                sealingPastGrace:
                    "La votació s'ha tancat a les {{closed}}. El període de gràcia ha acabat a les {{deadline}}; s'estan segellant les urnes.",
                why: {
                    due: "S'està segellant: pot trigar fins a un minut.",
                    channelOpen:
                        "{{channel}} continua habilitat i no s'ha tancat: atureu-lo per segellar l'urna.",
                    channelNotEnabled:
                        "{{channel}} no està tancat ni habilitat en aquesta elecció: atureu-lo per segellar l'urna.",
                    channelHasBallots:
                        "{{channel}} té paperetes en aquesta urna i no s'ha tancat: atureu-lo per segellar l'urna.",
                    datafixVotes_one:
                        "Hi ha {{count}} vot en curs a Datafix: l'urna se segellarà quan es resolgui.",
                    datafixVotes_other:
                        "Hi ha {{count}} vots en curs a Datafix: l'urna se segellarà quan es resolguin.",
                    sequencer_one:
                        "Hi ha {{count}} papereta que encara no és al tauler d'anuncis: l'urna se segellarà quan el seqüenciador l'afegeixi.",
                    sequencer_other:
                        "Hi ha {{count}} paperetes que encara no són al tauler d'anuncis: l'urna se segellarà quan el seqüenciador les afegeixi.",
                    stale: "Últim intent a les {{time}}: és possible que el segellador no s'estigui executant. Comproveu Beat i el treballador de segellat.",
                    notTried:
                        "Encara no s'ha intentat: és possible que el segellador no s'estigui executant. Comproveu Beat i el treballador de segellat.",
                    errorCategory: {
                        board: "L'últim intent no ha pogut accedir al tauler d'anuncis; es torna a intentar cada minut.",
                        census: "L'últim intent no ha pogut llegir el cens de votants; es torna a intentar cada minut.",
                        keystore:
                            "L'últim intent no ha pogut obtenir la clau de signatura; es torna a intentar cada minut.",
                        storage:
                            "L'últim intent no ha pogut pujar l'acta de segellat a l'emmagatzematge de fitxers; es torna a intentar cada minut.",
                        settings:
                            "L'últim intent no ha pogut llegir la configuració de l'elecció; es torna a intentar cada minut.",
                        other: "L'últim intent ha fallat; es torna a intentar cada minut. El registre del servei en conté els detalls.",
                        ballots:
                            "L'últim intent ha trobat una papereta que encara no es pot llegir o que encara està en curs; es torna a intentar cada minut.",
                        database:
                            "L'últim intent no s'ha pogut completar a la base de dades; es torna a intentar cada minut.",
                    },
                },
                failure: {
                    ballotIdMismatch: "Una papereta no coincideix amb el seu ID de papereta.",
                    missingContent: "Una papereta no té contingut o no té ID de papereta.",
                    unreadable: "No es pot llegir una papereta.",
                    inProgress: "Una papereta encara està en curs.",
                    alreadyOnBoard: "Ja hi ha un segell d'aquesta urna al tauler d'anuncis.",
                    noBoard: "L'esdeveniment electoral no té tauler d'anuncis.",
                    unknownChannel: "Una papereta té un canal de votació desconegut.",
                    unrecorded: "Una papereta no té registre de vot al tauler d'anuncis.",
                },
                incident: {
                    title_one: "{{count}} urna no s'ha pogut segellar",
                    title_other: "{{count}} urnes no s'han pogut segellar",
                    body: "És una incidència: cadascuna d'aquestes urnes continua bloquejada i no es pot incloure en el recompte. Seguiu el procediment per a un segellat fallit.",
                    line: "{{election}}, {{area}}: {{reason}}",
                },
            },
            ipAddress: {
                emptyState: "Encara no hi ha vots.",
                title: "Adreces IP",
                ip: "IP",
                country: "País",
                VoteCount: "Nombre de vots",
                ElectionName: "Nom de l'elecció",
                VotersId: "Identificadors dels votants",
            },
        },
        electionEventScreen: {
            dataUnavailable: "Les dades no estan disponibles per a aquest esdeveniment electoral.",
            noAccessibleTabs:
                "No tens accés a cap pestanya disponible d’aquest esdeveniment electoral.",

            common: {
                subtitle: "Configuració de l'Esdeveniment Electoral.",
                showMore: "Mostra'n més",
                showLess: "Mostra'n menys",
                adminPortal: "Portal d'administració",
                allowPublishAfterLockdown:
                    "Permetre la publicació de l'esdeveniment electoral només després del bloqueig",
                reset: "Restablir filtre personalitzat",
            },
            edit: {
                general: "General",
                dates: "Dates",
                customUrls: "Prefix d'URL personalitzats",
                language: "Idiomes",
                votingPeriod: "Període de votació",
                allowed: "Canals de Vot Permesos",
                materials: "Materials de Suport",
                ballotReceipts: "Rebuts de papereta",
                ballotDesign: "Disseny de la Papereta",
                templates: "Plantillas",
                reorder: "Reordenar eleccions",
                advancedConfigurations: "Voting Portal Countdown Policy",
                importCandidates: "Importar Candidats",
                custom_filters: "Filtres personalitzats",
                voter_authentication: "Autenticació del votant",
                realm_attributes: "Atributs del realm de Keycloak",
                realm_attributes_load_error: "Error en carregar els atributs del realm de Keycloak",
                realm_attributes_update_error:
                    "Error en actualitzar els atributs del realm de Keycloak",
                realm_attributes_not_loaded:
                    "Els atributs del realm de Keycloak no s'han carregat; els canvis no s'han desat",
                password_policy: "Política de contrasenyes",
                password_policy_load_error:
                    "Error en carregar la política de contrasenyes de Keycloak",
                password_policy_update_error:
                    "Error en actualitzar la política de contrasenyes de Keycloak",
                password_policy_not_loaded:
                    "La política de contrasenyes de Keycloak no s'ha carregat; els canvis no s'han desat",
            },
            customUrls: {
                login: "Inici de sessió",
                enrollment: "Inscripció",
            },
            localization: {
                emptyHeader: "No s'han establert idiomes per a l'esdeveniment",
                selectLanguage: "Selecciona idioma",
                notify: {
                    success: "La localització s'ha actualitzat correctament",
                    error: "La actualització de la localització ha fallat",
                    duplicateKey:
                        "Ja existeix una substitució amb aquesta clau i àmbit del portal.",
                    invalidDateTimeFormat:
                        "Format de data/hora no vàlid. Utilitza els tokens yyyy, MM, dd, HH, mm, ss (p. ex. dd/MM/yyyy HH:mm).",
                    invalidTimeZoneText: "Aquest text ha de conservar {{placeholders}}.",
                },
                common: {
                    title: "Localització",
                    subTitle: "Configuració de la localització",
                },
                labels: {
                    key: "Clau",
                    scope: "Àmbit del portal",
                    value: "Valor",
                },
                scopes: {
                    legacy: "Anterior ({{portal}})",
                    global: "Global",
                    votingPortal: "Portal de votació",
                    ballotVerifier: "Verificador de paperetes",
                    resultsPortal: "Portal de resultats",
                    adminPortal: "Portal d'administració",
                    templates: "Informes i missatges",
                },
            },
            field: {
                passwordPolicy: {
                    minimumLength: "Longitud mínima",
                    maximumLength: "Longitud màxima",
                    includeUppercase: "Incloure lletres majúscules",
                    includeLowercase: "Incloure lletres minúscules",
                    includeDigits: "Incloure dígits",
                    includeSpecialCharacters: "Incloure caràcters especials",
                    help: {
                        minimumLength:
                            "El nombre mínim de caràcters necessaris per a la contrasenya.",
                        maximumLength:
                            "El nombre màxim de caràcters permesos per a la contrasenya.",
                        includeUppercase:
                            "La contrasenya ha d'incloure almenys una lletra majúscula.",
                        includeLowercase:
                            "La contrasenya ha d'incloure almenys una lletra minúscula.",
                        includeDigits: "La contrasenya ha d'incloure almenys un dígit.",
                        includeSpecialCharacters:
                            "La contrasenya ha d'incloure almenys un caràcter especial.",
                    },
                    notConfigured:
                        "No hi ha cap política de contrasenyes configurada. En desar, s'aplicaran els valors predeterminats següents.",
                    errors: {
                        lengthRange:
                            "Les longituds de la contrasenya han de ser nombres enters entre 1 i 256.",
                        minimumExceedsMaximum:
                            "La longitud mínima no pot superar la longitud màxima.",
                        characterClassRequired:
                            "Seleccioneu almenys una classe de caràcters per a la contrasenya.",
                    },
                },
                name: "Nom",
                alias: "Àlies",
                externalId: "ID extern",
                description: "Descripció",
                startDateTime: "Data i hora d'inici",
                endDateTime: "Data i hora de finalització",
                language: "Idioma",
                votingChannels: "Canals de Vot",
                materialActivated: "Materials de Suport activats",
                supportMaterialsPolicy: {
                    label: "Política de Materials de Suport",
                    helperText:
                        "L'opció Obligatòria per Votar requereix que els votants obrin cada Material de Suport i confirmin que l'han llegit abans de poder votar.",
                    options: {
                        off: "Desactivada",
                        optional: "Opcional",
                        mandatory_for_voting: "Obligatòria per Votar",
                    },
                },
                materialTitle: "Títol",
                materialSubTitle: "Subtítol",
                logoUrl: "URL del Logotip",
                userVerification:
                    "Podeu introduir una plantilla personalitzada que s'utilitzarà per verificar manualment els votants",
                redirectFinishUrl: "URL de redirecció en finalitzar",
                kioskRedirectFinishUrl: "URL de redirecció en finalitzar del quiosc",
                css: "CSS personalitzat",
                skipElectionList: "Saltar pantalla per escollir elecció",
                showUserProfile: "Mostra el perfil de l'usuari",
                ballotReceipts: {
                    checksPeriod: {
                        policyLabel: "Període de comprovació dels vots emesos",
                        helper: "Durant quant de temps els votants poden localitzar el seu vot emès i imprimir-ne el rebut al Portal de Votació.",
                        options: {
                            "unlimited": "Sense límit",
                            "until-date": "Fins a una data",
                        },
                    },
                    checksAvailableUntil: "Comprovacions disponibles fins a ({{timezone}})",
                    checksAvailableUntilRequired:
                        "Introdueix la data i l'hora fins a la qual es poden comprovar els vots.",
                },
                voterAccessibilitySettingsPolicy: {
                    policyLabel: "Configuració d'accessibilitat del votant",
                    options: {
                        disabled: "Amaga la configuració d'accessibilitat",
                        enabled: "Ofereix la mida del text, el contrast, l'espaiat i el moviment",
                    },
                },
                audioInstructionsPolicy: {
                    policyLabel: "Instruccions en àudio",
                    options: {
                        "disabled": "Sense instruccions en àudio",
                        "recorded": "Només enregistraments pujats",
                        "recorded-or-synthesized":
                            "Enregistraments pujats, o la veu del navegador on no n'hi hagi",
                    },
                },
                screenCapturePolicy: {
                    policyLabel: "Mesures contra la captura de pantalla",
                    options: {
                        "disabled": "Cap",
                        "warn": "Avís, recordatoris i marca d'aigua",
                        "warn-and-mask":
                            "Avís, recordatoris i marca d'aigua; la papereta s'amaga quan la finestra no està en ús i no s'imprimeix",
                    },
                },
                showCastVoteLogs: {
                    policyLabel: "Mostra els registres de votació",
                    options: {
                        "show-logs-tab": "Mostra els registres de votació",
                        "hide-logs-tab": "Amaga els registres de votació",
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
                        start: "Bloquejar ara",
                        end: "Acabar el bloqueig ara",
                        startConfirm:
                            "Bloquejar ara aquest esdeveniment electoral? La seva configuració (paperetes, àrees, contesses, candidats, configuració i regles de signatura) es congela en segons. Les aprovacions, els votants, les dates de votació, les claus i el recompte continuen disponibles.",
                        endConfirm:
                            "Acabar ara el bloqueig d'aquest esdeveniment electoral? La seva configuració torna a ser editable en segons.",
                        startOk: "Bloquejar",
                        endOk: "Acabar el bloqueig",
                        startScheduled: "Bloqueig programat per ara; s'aplica en segons.",
                        endScheduled: "Fi del bloqueig programat per ara; s'aplica en segons.",
                    },
                    scheduleEnd: "Programa el final del bloqueig",
                    replaceEnd: "Substitueix el final programat",
                    cancelEnd: "Cancel·la el final programat",
                    ambiguousEnd: "El final del bloqueig pendent no és vàlid o és ambigu.",
                    cancelInvalidEnds: "Cancel·la tots els finals de bloqueig pendents",
                    since: "Bloquejat des de {{date}}.",
                    scheduledEnd: "Final del bloqueig programat per a {{date}}.",
                    endScheduled: "Hi ha un final del bloqueig programat.",
                    noScheduledEnd: "No hi ha cap final del bloqueig programat.",
                    banner: "Aquest esdeveniment electoral està bloquejat.",
                    policyLabel: "Estat de Confinament",
                    helperText:
                        "Programeu l’inici o el final del període de bloqueig per canviar aquest estat.",
                    options: {
                        "locked-down": "Confinat",
                        "not-locked-down": "No Confinat",
                    },
                },
                ballotBoxSealPolicy: {
                    policyLabel: "Política de segellat d'urnes",
                    helperText:
                        "Quan es tanca la votació, l'urna de cada àrea se segella: un hash signat de les seves paperetes es publica al tauler d'anuncis, no es pot afegir, canviar ni esborrar cap papereta, i la votació no pot tornar a començar.",
                    locked: "No es pot canviar un cop s'ha obert la votació.",
                    options: {
                        "seal-at-close": "Segellar en tancar",
                        "do-not-seal": "No segellar",
                    },
                    checking: "Comprovant si la votació s'ha obert…",
                    lockedUnknown:
                        "Bloquejada: no s'han pogut llegir les eleccions, així que no se sap si la votació s'ha obert.",
                    lockedOpened: "Bloquejada: la votació s'ha obert a {{names}}.",
                    lockedEvent:
                        "Bloquejada: la votació s'ha obert en aquest esdeveniment electoral.",
                    refused:
                        "La Política de segellat d'urnes no es pot canviar un cop s'ha obert la votació.",
                    settingLocked: "Amb «Segellar en tancar», el segell depèn d'aquesta opció.",
                    settingRefused:
                        "Aquesta opció no es pot canviar un cop s'ha obert la votació: amb «Segellar en tancar», el segell en depèn.",
                    boardRefused:
                        "El tauler d'anuncis de l'esdeveniment electoral no pot canviar un cop s'ha obert la votació: amb «Segellar en tancar», els segells s'hi publiquen.",
                },
                ballotBoxSealRecordPolicy: {
                    policyLabel: "Acta de segellat d'urnes",
                    options: {
                        restricted: "Restringida",
                        public: "Pública",
                    },
                    help: {
                        restricted:
                            "Només els administradors la poden descarregar; compartiu-la amb els observadors.",
                        public: "Qualsevol persona amb els identificadors de l'esdeveniment la pot descarregar, sense iniciar sessió; mostra com ha comptat cada papereta.",
                    },
                },
                decodedBallots: {
                    policyLabel:
                        "Inclou les paperetes descodificades a la base de dades de resultats",
                    options: {"included": "Inclou", "not-included": "No incloguis"},
                },
                fileIntegrityPolicy: {
                    policyLabel: "Integritat del fitxer de votants",
                    helperText:
                        "Exigeix el SHA-256 certificat de manera independent abans d’importar votants.",
                    options: {
                        OPTIONAL: "SHA-256 opcional",
                        REQUIRED_SHA256: "SHA-256 obligatori",
                    },
                },
                contestEncryptionPolicy: {
                    options: {
                        "single-contest": "Pregunta única",
                        "multiple-contests": "Diverses preguntes",
                    },
                    policyLabel: "Política de xifrat de pregunta",
                },
                votingPortalDateTimeFormat: {
                    policyLabel: "Format de data i hora del portal de votació",
                    helperText:
                        "S'aplica a tot l'esdeveniment. Per substituir-ho per idioma, afegeix la clau \"votingPortalDateTimeFormat\" a la pestanya Localització amb els tokens yyyy, MM, dd, HH, mm, ss (p. ex. dd/MM/yyyy HH:mm). Consulta la documentació per a més detalls.",
                    options: {
                        "legacy-gb-24h": "GB heretat 24 h (dd/MM/yyyy HH:mm, 24h)",
                        "iso-local": "ISO local (yyyy-MM-dd HH:mm)",
                        "us-12h": "EUA 12 h (MM/dd/yyyy h:mm AM/PM)",
                        "locale-medium": "Locale Medium (data mitjana, hora curta)",
                        "date-only": "Date Only (sense hora)",
                        "custom": "Format personalitzat",
                    },
                    customFormat: {
                        label: "Format de data i hora personalitzat",
                        helperText:
                            "Utilitza els tokens yyyy, MM, dd, HH, mm, ss (p. ex. dd/MM/yyyy HH:mm). Qualsevol altre caràcter es mostra literalment.",
                        invalid:
                            "Format no vàlid. Utilitza almenys un dels tokens yyyy, MM, dd, HH, mm, ss.",
                    },
                },
                countDownPolicyOptions: {
                    NO_COUNTDOWN: "Sense compte enrere",
                    COUNTDOWN: "Compte enrere",
                    COUNTDOWN_WITH_ALERT: "Compte enrere amb avís",
                    sectionTitle: "Portal de votació",
                    policyLabel: "Política de compte enrere del portal de votació",
                    coundownSecondsLabel:
                        "temps en segons abans de la caducitat per mostrar el compte enrere",
                    alertSecondsLabel:
                        "temps en segons abans de la caducitat per mostrar l'avís de tancament de sessió",
                },
                voterSigningPolicy: {
                    "policyLabel": "Política de Signatura de Votants",
                    "no-signature": "Sense signatura",
                    "with-signature": "Amb signatura",
                    "with-credential": "Amb signatura i credencial del votant",
                },
                receiptsPolicy: {
                    "policyLabel": "Rebuts signats per l'urna",
                    "disabled": "Desactivat",
                    "signed-by-ballot-box": "Signats per l'urna",
                    "helperText":
                        "Quan està activat, l'urna emmagatzema i signa cada papereta a la pantalla de revisió, i el votant veu un ID de papereta només quan l'urna l'ha rebuda. Els votants signen les seves paperetes. Torneu a publicar les paperetes després de canviar-ho.",
                    "lockedHelperText": "No es pot canviar un cop iniciada la votació.",
                },
                VoterCertificatePolicy: {
                    policyLabel: "Política de certificat digital del votant",
                    enabled: "Habilitat",
                    disabled: "Deshabilitat",
                },
                enrollment: {
                    policyLabel: "Inscripció",
                    options: {
                        enabled: "Habilitat",
                        disabled: "Deshabilitat",
                    },
                },
                otp: {
                    policyLabel: "OTP",
                    options: {
                        enabled: "Habilitat",
                        disabled: "Deshabilitat",
                    },
                },
                ceremoniesPolicy: {
                    policyLabel: "Política de cerimònies de claus/recompte",
                    options: {
                        "automated-ceremonies": "Permetre cerimònies automàtiques",
                        "manual-ceremonies": "Cerimònies manuals",
                    },
                },
                automaticRecountPolicy: {
                    policyLabel: "Recompte automàtic després d'aprovar una importació",
                    options: {
                        enabled: "Activat",
                        disabled: "Desactivat",
                    },
                },
                weightedVotingPolicy: {
                    policyLabel: "Política de Votació Ponderada",
                    options: {
                        "areas-weighted-voting": "Votació Ponderada per Àrees",
                        "voters-weighted-voting": "Votació Ponderada per Votants",
                        "disabled-weighted-voting": "Votació Ponderada Desactivada",
                    },
                    noDelegated:
                        "La Votació Ponderada per Votants no es pot combinar amb el Vot Delegat",
                    noDecodedBallots:
                        "La Votació Ponderada per Votants no es pot combinar amb la inclusió de paperetes desxifrades als resultats",
                },
                delegatedVotingPolicy: {
                    policyLabel: "Política de Votació Delegada",
                    options: {
                        enabled: "Activada",
                        disabled: "Desactivada",
                    },
                },
                batchAnonymityPolicy: {
                    policyLabel: "Política d'Anonimat de Lots",
                    helperText:
                        "Rebutjar atura el recompte quan el lot de paperetes d'una àrea té menys de cinc votants, o difereix del lot que un altre recompte ja va publicar per a la mateixa àrea i pregunta.",
                    options: {
                        warn: "Advertir",
                        refuse: "Rebutjar",
                    },
                },
                languageDetectionPolicy: {
                    policyLabel: "Política de detecció de llengua",
                    options: {
                        "browser-detect": "Detectar del navegador",
                        "force-default": "Forçar per defecte",
                    },
                },
            },
            error: {
                endDate: "La data de finalització ha de ser posterior a la data d'inici",
                startDate: "La data d'inici ha de ser en el futur",
                noResult: "Encara no hi ha Esdeveniment Electoral",
                endDateInvalid: "La data de finalització ha de ser en el futur",
            },
            voters: {
                title: "Votants",
            },
            createElectionEventSuccess: "Esdeveniment Electoral creat",
            createElectionEventError: "Error creant Esdeveniment Electoral",
            ivr: {
                tabs: {
                    config: "Configuració",
                    blacklist: "Llista de bloqueig",
                    prompts: "Locucions",
                    emulator: "Emulador",
                },
                common: {
                    saveSuccess: "S'ha desat correctament",
                    saveError: "No s'ha pogut desar",
                    deleteSuccess: "S'ha eliminat correctament",
                    deleteError: "No s'ha pogut eliminar",
                },
                config: {
                    configuredPhone: "Número de telèfon configurat",
                    infoMsg:
                        "Configureu el flux de l’IVR i les seves propietats a continuació. Per a més informació, poseu-vos en contacte amb Sequent.",
                },
                prompts: {
                    emptyMsg: "Encara no s’ha creat cap missatge",
                    infoMsg:
                        "Configureu els missatges utilitzats per l’IVR. Els missatges d’anunci són obligatoris, i els missatges del sistema es poden sobreescriure per als idiomes desitjats. S’admet SSML, també per barrejar idiomes.",
                    editorTitle: "Missatge",
                    editorSubtitle: "Configuració del missatge",
                },
                blacklist: {
                    columns: {
                        phone: "Número de telèfon",
                        reason: "Motiu",
                        createdAt: "Creat el",
                        createdBy: "Creat per",
                        createdBefore: "Creat abans",
                        createdAfter: "Creat després",
                    },
                    emptyMsg: "No hi ha cap entrada a la llista de bloqueig",
                    infoMsg:
                        "Configureu la llista de bloqueig de l’IVR. Les trucades d’aquests números seran desconnectades automàticament pel sistema.",

                    noFilterMatch: "Cap entrada no coincideix amb els filtres indicats",
                    phoneRequired: "El número de telèfon és obligatori",
                },
                emulator: {
                    infoMsg:
                        "Seleccioneu una àrea i les eleccions desitjades per provar la sessió IVR.",
                    apiStatus: {
                        unavailable: "El sistema de l'emulador no està disponible al vostre entorn",
                        loading: "S'està carregant el sistema de l'emulador",
                        error: "S'ha produït un error en carregar el sistema de l'emulador",
                    },
                    hints: {
                        title: "Consells",
                        publishRequired:
                            "Qualsevol canvi fet a les eleccions, les preguntes o els candidats s'ha de publicar primer perquè estigui disponible. A l'emulador només s'utilitzaran els estils de papereta publicats més recentment per a l'àrea corresponent.",
                        eventChangesImmediate:
                            "Els canvis fets a l'esdeveniment electoral, com ara la configuració IVR o les substitucions dels missatges, estan disponibles immediatament en reiniciar la sessió de l'emulador.",
                        credentials:
                            'L\'identificador de votant i el PIN vàlids són "123" i "123".',
                    },
                    sendDtmf: "Envia una entrada DTMF",
                    keypadInput: "Entrada del teclat",
                    sendTimeout: "Envia el temps d'espera",
                    disconnected: "Desconnectat",
                    startSession: "Inicia una sessió nova",
                    endSession: "Finalitza la sessió",
                    noStylesFound:
                        "No s'ha trobat cap estil de papereta publicat que coincideixi amb les vostres seleccions",
                    inputPlaceholder: "Premeu {{keys}} (temps d'espera={{timeout}} s)",
                    inputPlaceholderOr: "o",
                    inputPlaceholderAnyKeys:
                        "Introduïu fins a {{maxDigits}} dígits (qualsevol dígit, temps d'espera={{timeout}} s)",
                    blacklistCaller: "Bloqueja la persona que truca",
                    elections: "Eleccions",
                    area: "Àrea",
                },
            },
            stats: {
                elegibleVoters: "Votants Elegibles",
                voters: "Votants",
                elections: "Eleccions",
                contests: "Preguntes",
                areas: "Àrees",
                sentEmails: "Correus enviats",
                sentSMS: "SMS enviats",
                calendar: {
                    title: "Calendari",
                    scheduled: "Programat",
                },
            },
            keys: {
                createNew: "Crear Cerimònia de Claus",
                emptyHeader: "Encara no hi ha Cerimònia de Claus.",
                statusLabel: "Estat",
                waitingKeys: "Esperant a la Generació de Claus..",
                started: "Iniciada en",
                actions: {
                    participate: "Participa en la cerimònia de claus",
                    view: "Mostra la cerimònia de claus",
                },
                breadCrumbs: {
                    configure: "Configurar",
                    ceremony: "Cerimònia",
                    created: "Acabat",
                    start: "Començament",
                    status: "Estat",
                    download: "Descarregar",
                    check: "Comprovar",
                    success: "Finalitzat",
                },
                notify: {
                    participateNow:
                        "Ha estat convidat a participar a una Cerimònia de Claus. Si us plau <1>feu clic a continuació en l'acció de clau de la cerimònia</1> per participar.",
                },
            },
            tabs: {
                dashboard: "Tauler de Control",
                monitoring: "Monitoratge",
                data: "Dades",
                ivr: "IVR",
                localization: "Localització",
                voters: "Votants",
                areas: "Àrees",
                keys: "Claus",
                tally: "Recompte",
                tallySheetImports: "Importació d'actes",
                publish: "Publicar",
                logs: "Registres",
                tasks: "Tasques",
                events: "Esdeveniment Programat",
                notifications: "Notificacions",
                reports: "Informe",
                approvals: "Aprovacions",
                cas: "Certificats",
            },
            tally: {
                emptyHeader: "Encara no hi ha Recompte.",
                title: "Recompte de l'Esdeveniment Electoral",
                elections: "Eleccions",
                electionNumber: "Número d'Eleccions",
                trustees: "Custodis de claus",
                permissionLabels: "Etiquetes de Permís",
                status: "Estat",
                tallyType: {
                    label: "Tipus de Recompte",
                    ELECTORAL_RESULTS: "Resultats Electorals",
                    INITIALIZATION_REPORT: "Resultats d'Inicialització",
                },
                create: {
                    title: "Crear Recompte",
                    subtitle: "Crear un nou Recompte per a aquest Esdeveniment Electoral",
                    createTallyButton: "Iniciar la Cerimònia de Recompte",
                    createInitializationReportButton: "Crear Informe d'Inicialització",
                    error: {
                        create: "Error creant Recompte",
                    },
                    success: "Recompte creat",
                },
                logs: {
                    noLogs: "No hi ha registres disponibles",
                },
                notify: {
                    noKeysTally:
                        "La Cerimònia del Compte no pot començar fins que la Cerimònia de Fideïcomissaris no s'hagi completat amb èxit.",
                    noPublication:
                        "La Cerimònia de Còmput no pot començar fins que no creïs una publicació a la pestanya Publicar.",
                    participateNow:
                        "Ha estat convidat a participar a una Cerimònia de Recompte. Si us plau <1>feu clic a continuació en l'acció de recompte de la cerimònia</1> per participar.",
                    startDisabled:
                        "No podeu continuar amb la cerimònia perquè no s'ha seleccionat cap elecció o les eleccions no estan publicades.",
                    ceremonyDisabled:
                        "No podeu continuar amb la cerimònia perquè la sessió de recompte no està connectada o l'inici de la cerimònia no està permès.",
                },
            },
            importAreas: {
                title: "Importar Àrees",
                subtitle: "Importar dades d'àrees",
                areaParagraph:
                    "Importar àrees utilitzant un fitxer de full de càlcul en format de valors separats per comes (CSV).",
                importSuccess: "Àrees Importades amb Èxit",
                importError: "Error en importar Àrees",
                upsert: "Inserir o actualitzar àrees",
            },
            import: {
                eetitle: "Importar Esdeveniment Electoral",
                eesubtitle: "Importar dades de l'Esdeveniment Electoral",
                title: "Importar votants",
                subtitle: "Importar votants a l'Esdeveniment Electoral",
                voters: "Votants",
                votersParagraph:
                    "Importa votants utilitzant una fulla de càlcul en format Comma Separated Values (CSV). Descarregueu un exemple de fitxer d'importació CSV aquí.",
                electionEventParagraph:
                    "Importa Esdeveniments Electorals utilitzant un fitxer JSON.",
                elections: "Eleccions",
                areas: "Àrees",
                sha: "Verificació d'Integritat (SHA 256)",
                cancel: "Cancel·lar",
                import: "Importar",
                fileUploadSuccess: "Fitxer pujat al servidor - però no importat encara",
                fileUploadError: "Error pujant el fitxer",
                importVotersSuccess: "Importació de Votants llançada en segon pla amb èxit.",
                importVotersError: "Error Important Votants.",
                importElectionEventSuccess: "Esdeveniment electoral importat correctament",
                importElectionEventError: "Error en importar l'esdeveniment electoral",
                shaRequiredHelp:
                    "Introduïu el SHA-256 hexadecimal certificat de 64 caràcters. És obligatori per importar.",
                shaDialog: {
                    ok: "Sí, Importar Sense Verificació d'Integritat",
                    cancel: "Tornar",
                    title: "Importar Sense Verificació d'Integritat?",
                    description:
                        "No va introduir el camp Verificació d'integritat (SHA-256). Confirmeu que està importanr el fitxer correcte i que desitja importar-lo.",
                },
                passwordDialog: {
                    title: "Contrasenya de Desxifrat",
                    description: "Introdueix la contrasenya per desxifrar l'arxiu",
                    label: "Contrasenya",
                    copyPassword: "Copiar Contrasenya",
                    ok: "D'acord",
                },
            },
            export: {
                title: "Exportar Esdeveniment Electoral",
                subtitle:
                    "L'exportació pot ser una operació llarga. Estàs segur que vols exportar els registres?",
                encryptWithPassword: "Xifrar amb Contrasenya",
                passwordForcedNote:
                    "L'arxiu es protegirà amb contrasenya igualment: els informes, les sol·licituds i les dades del tauler sempre es xifren. Marca la casella per incloure també els camps secrets de votant desxifrats.",
                integrationSecrets: "Secrets d'integració (credencials de servei)",
                integrationSecretsNote:
                    "Un cop desxifrat, el fitxer contindrà en clar el secret de liveness de Scanovate. Mantén en secret el fitxer i la seva contrasenya, i importa'l només on s'hagi d'utilitzar aquest servei de Liveness Plus.",
                includeVoters: "Incloure Votants",
                activityLogs: "Registres d'Activitat",
                bulletinBoard: "Tauler d'Anuncis",
                publications: "Publicacions",
                s3Files: "Fitxers S3",
                scheduledEvents: "Esdeveniments Programats",
                exportSuccess: "Esdeveniment Electoral exportat amb èxit",
                exportError: "Error en exportar l'Esdeveniment Electoral",
                passwordTitle: "Contrasenya",
                passwordDescription: "Contrasenya per desxifrar el fitxer:",
                copiedSuccess: "Contrasenya copiada al porta-retalls",
                copiedError: "Error copiant la contrasenya",
                reports: "Informes",
                applications: "Aplicacions",
                tally: "Recompte",
                certificates: "Certificats",
            },
            taskNotification:
                "{{action}} ha començat. Podeu veure el seu estat a la taula d'Execució de Tasques.",
        },
        electionScreen: {
            common: {
                title: "Elecció",
                subtitle: "Configuració de l'elecció.",
                fileLoaded: "Fitxer carregat",
                noPermission: "No tens permís per accedir a aquesta elecció.",
            },
            edit: {
                general: "General",
                dates: "Dates",
                votingPeriod: "Període de votació",
                language: "Idioma",
                allowed: "Canals de Vot Permesos",
                default: "Per defecte",
                defaultLang: "Idioma per defecte",
                receipts: "Rebuts",
                image: "Imatge",
                advanced: "Configuració Avançada",
                numAllowedVotes: "Número de vots permesos",
                reorder: "Reordenar preguntes",
                castVoteConfirm: "Modal de Confirmació de Vot",
                gracePeriodPolicy: "Política de període de gràcia",
                allowTallyPolicy: "Permetre recompte",
                permissionLabel: "Etiqueta de permís",
                custom_filters: "Filtres personalitzats",
            },
            field: {
                name: "Nom",
                language: "Idioma",
                votingChannels: "Canals de Vot",
                startDateTime: "Data i hora d'inici",
                endDateTime: "Data i hora de finalització",
                startDateTimeWithTimezone: "Data i hora d'inici ({{timezone}})",
                endDateTimeWithTimezone: "Data i hora de finalització ({{timezone}})",
                scheduledOpening: "Obertura Programada",
                scheduledClosing: "Tancament Programat",
                alias: "Àlies",
                description: "Descripció",
                securityConfirmationHtml: "Confirmació de seguretat HTML",
                ivrPrompt: "Missatge IVR",
                externalId: "ID extern",
            },
            securityConfirmationPolicy: {
                label: "Política de la casella de confirmació de seguretat",
                none: "Cap",
                mandatory: "Obligatori",
            },
            error: {
                fileError: "Error al carregar el fitxer",
                fileLoaded: "Fitxer carregat",
                endDate: "La data de finalització ha de ser posterior a la data d'inici",
                startDate: "La data d'inici ha de ser en el futur",
                endDateInvalid: "La data de finalització ha de ser en el futur",
            },
            createElectionEventSuccess: "Creada l'elecció",
            createElectionEventError: "Error Creant l'elecció",
            tabs: {
                dashboard: "Tauler de Control",
                monitoring: "Monitoratge",
                data: "Dades",
                voters: "Votants",
                publish: "Publicar",
                logs: "Registres",
                approvals: "Aprovacions",
                tallySheets: "Fulls de recompte",
            },
            gracePeriodPolicy: {
                "label": "Política de període de gràcia",
                "no-grace-period": "Sense període de gràcia",
                "grace-period-without-alert": "Període de gràcia sense avís",
                "gracePeriodSecs": "Període de gràcia (segons)",
            },
            allowTallyPolicy: {
                "allowed": "Permès",
                "disallowed": "No Permès",
                "requires-voting-period-end": "Requereix el final del període de votació",
            },
            initializeReportPolicy: {
                "label": "Inicialitzar política d'informes",
                "not-required": "No requereix",
                "required": "Requerit",
            },
            castVoteGoldLevelPolicy: {
                label: "Política d'autenticació de nivell or",
                options: {
                    "gold-level": "Autenticació de nivell or",
                    "no-gold-level": "Sense autenticació de nivell or",
                },
            },
            slates: {
                title: "Candidatures",
                configuration: "Configuració de candidatures (JSON)",
                helper: "Candidatures amb nom i els candidats que cadascuna presenta a cada contesa. Deixa-ho buit per a una elecció sense candidatures.",
                loading:
                    "Les conteses i els candidats de l'elecció encara s'estan carregant. Torna-ho a provar d'aquí a un moment.",
                mobileCandidateLists: {
                    label: "Llistes de candidats al mòbil",
                    helper: "Com apareix inicialment la llista de candidats de cada candidatura al mòbil. El votant sempre la pot obrir o tancar.",
                    options: {
                        collapsed: "Replegades",
                        expanded: "Desplegades",
                    },
                },
            },
            startScreenTitlePolicy: {
                label: "Política de títol de la pantalla d'inici",
                options: {
                    "election": "Títol de l'elecció",
                    "election-event": "Títol de l'esdeveniment electoral",
                },
            },
            consolidatedReportPolicy: {
                label: "Política d'informe consolidat",
                options: {
                    "generate": "Generar",
                    "do-not-generate": "No generar",
                },
            },
            declineToVotePolicy: {
                label: "Política de declinació de vot",
                options: {
                    enabled: "Habilitat",
                    disabled: "Desactivat",
                },
            },
            blankBallotsPolicy: {
                label: "Política de paperetes en blanc",
                options: {
                    enabled: "Habilitat",
                    disabled: "Desactivat",
                },
            },
            votingScreenBackPolicy: {
                label: "Política del botó Enrere de la pantalla de votació",
                options: {
                    "election-selection-screen": "Vés a la pantalla de selecció d'eleccions",
                    "start-screen": "Vés a la pantalla d'inici de l'elecció",
                },
            },
        },
        tenantScreen: {
            common: {
                title: "Llogaters",
            },
            new: {
                subtitle: "Crear nou llogater",
            },
            createSuccess: "Llogater creat",
            createError: "Error en crear el llogater",
        },
        usersAndRolesScreen: {
            noPermissions: "No tens permís per accedir als usuaris o rols.",
            common: {
                title: "Usuaris i Rols",
                subtitle: "Configuració general",
                mobileNumber: "Mòbil",
            },
            editPassword: {
                passwordPolicyViolation:
                    "La contrasenya no compleix la Política de contrasenyes d'aquest esdeveniment electoral. Reviseu la política a Dades de l'esdeveniment electoral i introduïu una contrasenya vàlida.",
                passwordPolicyRules: {
                    minimumLength: "La longitud mínima de la contrasenya és {{count}}.",
                    maximumLength: "La longitud màxima de la contrasenya és {{count}}.",
                    uppercase: "Caràcters en majúscula necessaris: {{count}}.",
                    lowercase: "Caràcters en minúscula necessaris: {{count}}.",
                    digits: "Dígits necessaris: {{count}}.",
                    specialCharacters: "Caràcters especials necessaris: {{count}}.",
                },
                label: "Canviar contrasenya",
                temporatyLabel: "Temporal",
                temporatyInfo:
                    "Si està habilitat, l'usuari haurà de canviar la contrasenya en el pròxim inici de sessió.",
            },
            users: {
                title: "Usuaris",
                subtitle: "Veure i editar dades de l'usuari",
                review: {
                    title: "Revisar canvis",
                    subtitle: "Confirma aquestes actualitzacions abans d'enviar-les.",
                    confirm: "Confirmar canvis",
                    noChanges: "No hi ha canvis per revisar",
                    field: "Camp",
                    currentValue: "Valor actual",
                    newValue: "Valor nou",
                },
                edit: {
                    title: "Informació de l'Usuari",
                    subtitle: "Veure i editar Usuari",
                },
                create: {
                    title: "Usuari",
                    subtitle: "Crear usuari",
                },
                fields: {
                    "has_voted": "Ha votat",
                    "support_materials_viewed": "Materials de Suport vistos",
                    "vote-weight": "Pes del vot",
                    "voted-channel": "Canal de vot",
                    "disable-comment": "Comentari de desactivació",
                    "username": "Nom d'Usuari",
                    "first_name": "Nom",
                    "last_name": "Cognom",
                    "email": "Correu",
                    "enabled": "Habilitat",
                    "emailVerified": "Correu Verificat",
                    "groups": "Grups",
                    "attributes": "Atributs",
                    "area": "Àrea",
                    "password": "Contrasenya",
                    "savePassword": "Desa la contrasenya",
                    "repeatPassword": "Repetir Contrasenya",
                    "passwordMismatch": "Les contrasenyes han de coincidir",
                    "passwordLengthValidate": "La contrasenya ha de tenir almenys 8 caràcters",
                    "passwordUppercaseValidate":
                        "La contrasenya ha de contenir almenys una lletra majúscula",
                    "passwordLowercaseValidate":
                        "La contrasenya ha de contenir almenys una lletra minúscula",
                    "passwordDigitValidate": "La contrasenya ha de contenir almenys un dígit",
                    "passwordSpecialCharValidate":
                        "La contrasenya ha de contenir almenys un caràcter especial",
                    "trustee": "Actuar com a fideïcomissari",
                    "permissionLabel": "Etiqueta de permís",
                    "authorized-election-ids": "Eleccions",
                },
                delete: {
                    body: "Estàs segur que vols esborrar aquest usuari?",
                    bulkBody: "Estàs segur que vols esborrar els usuaris seleccionats?",
                    bulkBodySelected:
                        "Vols esborrar els {{count}} usuaris seleccionats? Aquesta acció no es pot desfer.",
                    bulkBodyChoose:
                        "Hi ha {{count}} usuaris seleccionats. En lloc d'això, pots esborrar tots els usuaris que coincideixen amb els filtres actuals, que poden ser més. Aquesta acció no es pot desfer.",
                    okSelected: "Esborrar {{count}} seleccionats",
                    okAllMatching: "Esborrar tots els coincidents",
                },
                notifications: {
                    exportError: "Error exportant usuaris",
                    deleteError: "Error esborrant usuari",
                    deleteSuccess: "Usuari esborrat",
                    multipleDeleteSuccess: "Usuaris esborrats",
                },
            },
            voters: {
                voterInformationLetter: {
                    label: "Carta d'informació per al votant",
                    generate: "Genera",
                    confirmation:
                        "Voleu generar una Carta d'informació per a aquest votant? S'assignarà una contrasenya nova i s'inclourà en un PDF xifrat.",
                    generationStarted: "S'ha iniciat la generació de la Carta d'informació",
                    generationError: "No s'ha pogut generar la Carta d'informació",
                    policyNotConfigured:
                        "La Política de contrasenyes no està configurada. Configureu-la a Dades de l'esdeveniment electoral abans de generar una carta.",
                    policyMinimumLengthMissing:
                        "La Política de contrasenyes ha d'incloure una longitud mínima abans de generar una carta.",
                    policyCharacterClassMissing:
                        "La Política de contrasenyes ha d'incloure almenys una classe de caràcters abans de generar una carta.",
                },
                title: "Votants",
                subtitle: "Veure i editar dades del votant",
                secretAttribute: {
                    storedPlaceholder: "Valor xifrat emmagatzemat",
                    reveal: "Mostra",
                    hide: "Amaga",
                    revealError: "No s'ha pogut mostrar el camp xifrat del votant",
                    includeInExport: "Inclou els camps secrets desxifrats del votant",
                    exportWarning:
                        "Exportació sensible: el CSV descarregat contindrà aquests camps en text pla.",
                    clear: "Esborra",
                    add: "Afegeix un valor",
                    remove: "Elimina el valor",
                },
                review: {
                    title: "Revisar canvis",
                    subtitle: "Confirma aquestes actualitzacions abans d'enviar-les.",
                    confirm: "Confirmar canvis",
                    noChanges: "No hi ha canvis per revisar",
                    field: "Camp",
                    currentValue: "Valor actual",
                    newValue: "Valor nou",
                },
                logs: {
                    label: "Registres de l'usuari",
                },
                emptyHeader: "Encara no hi ha votant.",
                askCreate: "Vols crear-ne un?",
                create: {
                    title: "Votant",
                    subtitle: "Crear votant",
                },
                manualVerification: {
                    label: "Verificar la identitat manualment",
                    verify: "Sol·licitar el document de verificació",
                    body: "Sol·licita un PDF privat amb un codi QR per a aquest votant. Si calen signatures, el document només s’emet després de l’aprovació. Això no aprova cap sol·licitud d’inscripció.",
                    noEmailOrPhone:
                        "Aquest votant no pot ser verificat manualment perquè no té una adreça de correu electrònic o un número de telèfon assignat.",
                    waiting: "El document està pendent de signatures.",
                    download: "Descarregar el document de verificació",
                },
                errors: {
                    editError: "Error editant votant",
                    editErrorReason: "Error editant votant: {{reason}}",
                    editSuccess: "Votant editat",
                    createError: "Error creant votant",
                    createErrorReason: "Error creant votant: {{reason}}",
                    createSuccess: "Votant creat",
                    attribute: {
                        invalidNamed: 'S\'ha rebutjat "{{field}}": {{constraint}}',
                        fieldsToCorrect: "Alguns camps s'han de corregir abans de desar",
                        hintBetween: "Entre {{min}} i {{max}} caràcters",
                        hintMin: "Com a mínim {{min}} caràcters",
                        hintMax: "Com a màxim {{max}} caràcters",
                        andMore: "i {{count}} més",
                        invalidLength: '"{{field}}" ha de tenir entre {{min}} i {{max}} caràcters',
                        tooShort: '"{{field}}" ha de tenir com a mínim {{min}} caràcters',
                        tooLong: '"{{field}}" ha de tenir com a màxim {{max}} caràcters',
                        required: '"{{field}}" és obligatori',
                        invalidEmail:
                            '"{{field}}" ha de ser una adreça de correu electrònic vàlida',
                        invalidFormat: '"{{field}}" no té el format esperat',
                        invalid: '"{{field}}" té un valor no vàlid',
                    },
                    createPasswordError:
                        "Votant creat, però no s'ha pogut establir la seva contrasenya",
                    createPasswordErrorReason:
                        "Votant creat, però no s'ha pogut establir la seva contrasenya: {{reason}}",
                },
                delete: {
                    body: "Estàs segur que vols esborrar aquest votant?",
                    bulkBody: "Estàs segur que vols esborrar els votants seleccionats?",
                    bulkBodySelected:
                        "Vols esborrar els {{count}} votants seleccionats? Aquesta acció no es pot desfer.",
                    bulkBodyChoose:
                        "Hi ha {{count}} votants seleccionats. En lloc d'això, pots esborrar tots els votants que coincideixen amb els filtres actuals, que poden ser més. Aquesta acció no es pot desfer.",
                    okSelected: "Esborrar {{count}} seleccionats",
                    okAllMatching: "Esborrar tots els coincidents",
                },
                notifications: {
                    exportError: "Error exportant votants",
                    deleteError: "Error esborrant votant",
                    deleteSuccess: "Votant esborrat",
                    multipleDeleteSuccess: "Votants esborrats",
                    manualVerificationError:
                        "No s’ha pogut sol·licitar la verificació manual de la identitat",
                    manualVerificationSuccess:
                        "S’està descarregant el document de verificació manual de la identitat.",
                },
            },
            roles: {
                title: "Rols",
                edit: {
                    title: "Informació del Rol",
                    subtitle: "Veure i editar Rol",
                },
                create: {
                    title: "Rol",
                    subtitle: "Crear rol",
                },
                errors: {
                    createError: "Error creant rol",
                    createSuccess: "Rol creat",
                },
                fields: {
                    name: "Nom",
                },
                delete: {
                    body: "Estàs segur que vols esborrar aquest rol?",
                },
                notifications: {
                    deleteError: "Error esborrant rol",
                    deleteSuccess: "Rol esborrat",
                    permissionEditError: "Error editant permís",
                    permissionEditSuccess: "Permís editat",
                },
            },
            permissions: {
                "voter-information-letter": "Genera una Carta d'informació per al votant",
                "admin-user": "Administració",
                "admin-dashboard-view": "Vista del Tauler d'Administració",
                "monitoring-view": "Veure Taulers de Monitoratge",
                "monitoring-configure": "Configurar Taulers de Monitoratge",
                "monitoring-helpdesk-write": "Registrar incidències de suport i canviar-ne l'estat",
                "election-event-signatures-tab": "Pestanya Signatures de l'Esdeveniment Electoral",
                "signing-rules-read": "Signatures: veure accions protegides",
                "signing-rules-write": "Signatures: editar accions protegides",
                "signing-certificates-read": "Signatures: veure certificats",
                "signing-issuers-write": "Signatures: importar i suprimir emissors de confiança",
                "signing-checks-write": "Signatures: editar comprovacions de certificats",
                "signing-certificates-register": "Signatures: registrar certificats",
                "signing-certificates-revoke": "Signatures: revocar certificats",
                "signing-requests-read": "Signatures: veure sol·licituds",
                "signing-requests-cancel": "Signatures: cancel·lar sol·licituds",
                "signing-requests-export": "Signatures: exportar sol·licituds",
                "sign-initialize-voting": "Signar: inicialitzar la votació",
                "sign-open-voting": "Signar: obrir la votació",
                "sign-close-voting": "Signar: tancar la votació",
                "sign-generate-election-returns": "Signar: generar actes electorals",
                "sign-generate-reports": "Signar: generar altres informes electorals",
                "sign-generate-vvpat": "Signar: generar el VVPAT",
                "sign-transmit-results": "Signar: transmetre resultats",
                "sign-approve-voter": "Signar: aprovar una sol·licitud d’inscripció",
                "sign-authorize-manual-verification":
                    "Signar: autoritzar la verificació manual de la identitat",
                "sign-approve-configuration": "Signar: aprovar una versió de configuració",
                "sign-change-signing-rules":
                    "Signar: canviar la configuració de les accions protegides",
                "sign-key-ceremony": "Signar: confirmar un fragment de clau",
                "sign-tally-key": "Signar: aportar un fragment de clau",
                "application-export": "Exportació d'Aplicacions",
                "application-import": "Importació d'Aplicacions",
                "tenant-create": "Crear Inquilí",
                "tenant-read": "Llegir Inquilí",
                "tenant-write": "Editar Inquilí",
                "tenant-delete": "Esborrar llogater",
                "tenant-reset":
                    "Restablir el llogater a abans del seu primer paquet de configuració",
                "election-event-create": "Crear Esdeveniment Electoral",
                "election-event-read": "Llegir Esdeveniment Electoral",
                "election-event-write": "Editar Esdeveniment Electoral",
                "keycloak-realm-attributes-read": "Llegir atributs del realm de Keycloak",
                "keycloak-realm-attributes-write": "Editar atributs del realm de Keycloak",
                "election-event-delete": "Esborrar Esdeveniment Electoral",
                "voter-create": "Crear Votant",
                "voter-read": "Llegir Votant",
                "voter-write": "Editar Votant",
                "voter-secret-attribute-read": "Mostrar Camps Secrets del Votant",
                "voter-secret-attribute-write": "Editar Camps Secrets del Votant",
                "integration-secret-read": "Exportar Secrets d'Integració",
                "user-create": "Crear Usuari",
                "user-read": "Llegir Usuari",
                "user-write": "Editar Usuari",
                "user-permission-create": "Crear Permís d'Usuari",
                "user-permission-read": "Llegir Permís d'Usuari",
                "user-permission-write": "Editar Permís d'Usuari",
                "role-create": "Crear Rol",
                "role-read": "Llegir Rol",
                "role-write": "Editar Rol",
                "role-assign": "Assignar Rol",
                "communication-template-create": "Crear Plantilla de Comunicació",
                "communication-template-read": "Llegir Plantilla de Comunicació",
                "communication-template-write": "Editar Plantilla de Comunicació",
                "notification-read": "Llegir Notificació",
                "notification-write": "Editar Notificació",
                "notification-send": "Enviar Notificació",
                "area-read": "Llegir Àrea",
                "area-write": "Editar Àrea",
                "election-state-write": "Editar Estat d'Elecció",
                "election-type-create": "Crear Tipus d'Elecció",
                "election-type-read": "Llegir Tipus d'Elecció",
                "election-type-write": "Editar Tipus d'Elecció",
                "voting-channel-read": "Llegir Canal de Votació",
                "voting-channel-write": "Editar Canal de Votació",
                "trustee-create": "Crear Fideïcomissari",
                "trustee-read": "Llegir Fideïcomissari",
                "trustee-write": "Editar Fideïcomissari",
                "tally-read": "Llegir Recompte",
                "tally-start": "Iniciar Recompte",
                "tally-write": "Editar Recompte",
                "tally-results-read": "Llegir Resultats de Recompte",
                "publish-read": "Llegir Publicació",
                "publish-write": "Editar Publicació",
                "publish-election-write": "Publicar una Elecció",
                "publish-results-read": "Llegir Publicació de Resultats",
                "publish-results-write": "Editar Publicació de Resultats",
                "logs-read": "Llegir Registres",
                "electoral-log-audit": "Auditar Registre Electoral",
                "electoral-log-console-read": "Explorar Registre Electoral",
                "electoral-log-console-query": "Consultar Registre Electoral",
                "electoral-log-personal-data-read": "Llegir Dades Personals del Registre Electoral",
                "task-queues-read": "Llegir Cues de Tasques",
                "task-queues-write": "Gestionar Cues de Tasques",
                "task-queues-query": "Consultar Cues de Tasques",
                "tasks-read": "Llegir l'Execució de Tasques",
                "keys-read": "Llegir Claus",
                "document-upload": "Pujar Documents",
                "document-download": "Descarregar Documents",
                "document-password-read": "Llegir contrasenyes de documents",
                "tally-sheet-create": "Crear Acta de Recompte",
                "tally-sheet-import-create": "Crear importació d'actes de recompte",
                "tally-sheet-import-review": "Revisar importació d'actes de recompte",
                "tally-sheet-import-view": "Veure importació d'actes de recompte",
                "tally-recount-execute": "Executar recompte de resultats",
                "trustee-ceremony": "Cerimònia de Fideïcomissari",
                "tally-sheet-review": "Revisar full de recompte",
                "tally-sheet-view": "Veure Acta de Recompte",
                "admin-ceremony": "Administrar Cerimònia de Claus",
                "tally-sheet-delete": "Esborrar Acta de Recompte",
                "document-read": "Llegir Documents",
                "document-write": "Editar Documents",
                "support-material-read": "Llegir Materials de Suport",
                "support-material-write": "Editar Materials de Suport",
                "miru-create": "Crear Miru",
                "miru-download": "Descarregar Miru",
                "miru-send": "Enviar Miru",
                "miru-sign": "Signar Miru",
                "contest-write": "Editar Pregunta",
                "contest-read": "Llegir Pregunta",
                "candidate-write": "Editar Candidats",
                "candidate-read": "Llegir Candidats",
                "permission-label-write": "Edita l'etiqueta de permís",
                "scheduled-event-write": "Editar Esdeveniments Programats",
                "contest-create": "Crear Pregunta",
                "contest-delete": "Esborrar Pregunta",
                "candidate-create": "Crear Candidat",
                "candidate-delete": "Esborrar Candidat",
                "election-create": "Crear Election",
                "election-read": "Llegir Elecció",
                "election-write": "Editar Elecció",
                "election-delete": "Esborrar Elecció",
                "election-event-archive": "Arxivar Event Electoral",
                "election-data-tab": "Veure Dades de l'Elecció",
                "election-event-areas-tab": "Veure Àrees de l'Esdeveniment Electoral",
                "election-event-data-tab": "Veure Dades de l'Esdeveniment Electoral",
                "election-event-keys-tab": "Veure Claus de l'Esdeveniment Electoral",
                "election-event-logs-tab": "Veure Registres de l'Esdeveniment Electoral",
                "election-event-publish-tab": "Veure Publicació de l'Esdeveniment Electoral",
                "election-event-reports-tab": "Veure Informes de l'Esdeveniment Electoral",
                "election-event-scheduled-tab": "Veure Programació de l'Esdeveniment Electoral",
                "election-event-tally-tab": "Veure Recompte de l'Esdeveniment Electoral",
                "election-event-tasks-tab": "Veure Tasques de l'Esdeveniment Electoral",
                "election-event-voters-tab": "Veure Votants de l'Esdeveniment Electoral",
                "election-publish-tab": "Veure Publicació de l'Elecció",
                "election-voters-tab": "Veure Votants de l'Elecció",
                "report-write": "Editar Informes",
                "report-read": "Llegir Informes",
                "users-menu": "Veure usuaris i rols",
                "settings-menu": "Veure configuració",
                "templates-menu": "Veure plantilles",
                "settings-election-types-tab": "Veure configuració de tipus d'elecció",
                "settings-voting-channels-tab": "Veure configuració de canals de votació",
                "settings-templates-tab": "Veure configuració de plantilles",
                "settings-languages-tab": "Veure configuració d'idiomes",
                "settings-localization-tab": "Veure configuració de localització",
                "settings-look-feel-tab": "Veure configuració d'aparença",
                "settings-trustees-tab": "Veure configuració de fideïcomissaris",
                "settings-countries-tab": "Veure configuració de països",
                "voter-import": "Importar Votant",
                "ee-voters-columns": "Veure Columnes de Votants de l'Esdeveniment Electoral",
                "voter-manually-verify": "Verificar Votant Manualment",
                "ee-voters-logs": "Veure Registres de Votants de l'Esdeveniment Electoral",
                "voter-export": "Exportar Votant",
                "ee-voters-filters": "Veure Filtres de Votants de l'Esdeveniment Electoral",
                "voter-delete": "Eliminar Votant",
                "voter-change-password": "Canviar la Contrasenya del Votant",
                "election-event-localization-selector":
                    "Selector de Localització de l'Esdeveniment Electoral",
                "localization-create": "Crear Localització",
                "localization-read": "Llegir Localització",
                "localization-write": "Editar Localització",
                "localization-delete": "Eliminar Localització",
                "area-create": "Crear Àrea",
                "area-delete": "Eliminar Àrea",
                "area-export": "Exportar Àrea",
                "area-import": "Importar Àrea",
                "area-upsert": "Inserir o Actualitzar Àrea",
                "election-event-areas-columns": "Columnes de les Àrees de l'Esdeveniment Electoral",
                "election-event-areas-filters": "Filtres de les Àrees de l'Esdeveniment Electoral",
                "election-event-tasks-back-button":
                    "Tornar a les Tasques de l'Esdeveniment Electoral",
                "election-event-tasks-columns":
                    "Columnes de les Tasques de l'Esdeveniment Electoral",
                "election-event-tasks-filters":
                    "Filtres de les Tasques de l'Esdeveniment Electoral",
                "task-export": "Exportar Tasques",
                "application-read": "Llegir Aplicació",
                "application-write": "Editar Aplicació",
                "approval-matrix-write": "Editar la Matriu d'Aprovació",
                "readiness-check": "Verificar la preparació electoral",
                "forensic-read": "Llegir dades forenses de xarxa aïllades",
                "voter-pseudonym-resolve": "Resoldre un pseudònim de votant amb un motiu auditat",
                "logs-export": "Exportar Registres",
                "tenant-logs-read": "Llegir Bitàcola de l'Inquilí",
                "tenant-logs-export": "Exportar Bitàcola de l'Inquilí",
                "election-event-logs-columns":
                    "Columnes dels Registres de l'Esdeveniment Electoral",
                "election-events-logs-filters":
                    "Filtres dels Registres de l'Esdeveniment Electoral",
                "election-event-scheduled-event-columns":
                    "Columnes dels Esdeveniments Programats de l'Esdeveniment Electoral",
                "scheduled-event-create": "Crear Esdeveniment Programat",
                "scheduled-event-delete": "Eliminar Esdeveniment Programat",
                "election-event-reports-columns":
                    "Columnes dels Informes de l'Esdeveniment Electoral",
                "report-create": "Crear Informe",
                "report-delete": "Eliminar Informe",
                "report-generate": "Generar Informe",
                "report-preview": "Vista Prèvia de l'Informe",
                "monitor-authenticated-voters": "Monitoreig de Votants Autenticats",
                "monitor-all-approve-disapprove-voters":
                    "Llegir Monitoreig de Votants Aprovat i Rebutjat",
                "monitor-automatic-approve-disapprove-voters":
                    "Llegir Monitoreig d'Aprovacions i Rebutjos Automàtics",
                "monitor-manually-approve-disapprove-voters":
                    "Llegir Monitoreig d'Aprovacions i Rebutjos Manuals",
                "monitor-enrolled-overseas-voters":
                    "Llegir Monitoreig de Votants Registrats a l'Estranger",
                "monitor-posts-already-closed-voting":
                    "Llegir Monitoreig de Publicacions amb Votació Tancada",
                "monitor-posts-already-generated-election-results":
                    "Llegir Monitoreig de Publicacions amb Resultats Generats",
                "monitor-posts-already-opened-voting":
                    "Llegir Monitoreig de Publicacions amb Votació Oberta",
                "monitor-posts-already-started-counting-votes":
                    "Llegir Monitoreig de Publicacions que Han Començat a Comptar Vots",
                "monitor-posts-initialized-the-system":
                    "Llegir Monitoreig de Publicacions que Han Inicialitzat el Sistema",
                "monitor-posts-started-voting":
                    "Llegir Monitoreig de Publicacions que Han Començat a Votar",
                "monitor-posts-transmitted-results":
                    "Llegir Monitoreig de Publicacions que Han Transmès Resultats",
                "monitor-voters-voted-test-election":
                    "Llegir Monitoreig de Votants a l'Elecció de Prova",
                "monitor-voters-who-voted": "Llegir Monitoreig de Votants que Han Votat",
                "election-event-publish-preview":
                    "Vista Prèvia de la Publicació de l'Esdeveniment Electoral",
                "election-event-publish-back-button":
                    "Tornar a la Publicació de l'Esdeveniment Electoral",
                "election-event-publish-columns":
                    "Columnes de la Publicació de l'Esdeveniment Electoral",
                "election-event-publish-filters":
                    "Filtres de la Publicació de l'Esdeveniment Electoral",
                "publish-create": "Crear Publicació",
                "publish-regenerate": "Regenerar Publicació",
                "publish-export": "Exportar Publicació",
                "publish-start-voting": "Iniciar Votació",
                "publish-pause-voting": "Pausar Votació",
                "publish-stop-voting": "Aturar Votació",
                "publish-changes": "Publicar Canvis",
                "election-event-publish-view": "Veure la Publicació de l'Esdeveniment Electoral",
                "election-event-keys-columns": "Columnes de les Claus de l'Esdeveniment Electoral",
                "create-ceremony": "Crear Cerimònia",
                "export-ceremony": "Exportar Cerimònia",
                "election-event-tally-columns": "Columnes del Recompte de l'Esdeveniment Electoral",
                "election-event-tally-back-button":
                    "Tornar al Recompte de l'Esdeveniment Electoral",
                "transmition-ceremony": "Cerimònia de Transmissió",
                "admin-ip-address-view": "Veure Adreça IP",
                "election-approvals-tab": "Veure Aprovacions d'Elecció",
                "election-event-approvals-tab": "Veure Aprovacions de l'Esdeveniment Electoral",
                "election-ip-address-view": "Veure Adreça IP d'Elecció",
                "election-dashboard-tab": "Veure Panell de Monitoreig d'Elecció",
                "trustees-export": "Exportar Fideïcomissaris",
                "user-import": "Importar Usuaris",
                "voter-voted-edit": "Edita els votants que han votat",
                "voter-email-tlf-edit": "Edita els camps de correu electrònic/telèfon dels votants",
                "cloudflare-write": "Edita les regles de bloqueig per país a Cloudflare",
                "transmission-report-generate": "Generar Informe de Transmissió",
                "google-meet-link": "Generar Enllaç de Google Meet",
                "service-account": "Compte de servei",
                "datafix-account": "Compte de correcció de dades",
                "gold": "Or",
                "silver": "Plata",
                "election-event-ivr-tab": "Mostra l’IVR de l’esdeveniment electoral",
                "election-event-cas-tab": "Mostra el CAS de l’esdeveniment electoral",
                "ca-read": "Consulta les autoritats de certificació",
                "ca-write": "Edita les autoritats de certificació",
                "generate-preview": "Genera la previsualització",
                "preview-read": "Consulta la previsualització",
                "tally-resolution-submit": "Envia la resolució del recompte",
                "phone-blacklist-read": "Consulta la llista negra de telèfons",
                "phone-blacklist-create": "Crea entrades a la llista negra de telèfons",
                "phone-blacklist-update": "Edita entrades de la llista negra de telèfons",
                "phone-blacklist-delete": "Suprimeix entrades de la llista negra de telèfons",
                "election-event-voter-list-reconciliation":
                    "Concilia la llista de votants de l’esdeveniment electoral",
                "messaging-account-read": "Veure comptes de missatgeria",
                "messaging-account-write": "Gestionar comptes de missatgeria",
                "messaging-config-write": "Configurar la missatgeria de l'esdeveniment electoral",
                "messaging-config-read": "Veure la missatgeria de l'esdeveniment electoral",
            },
        },
        generalSettingsScreen: {
            body: "Activeu els idiomes al sistema. Només els idiomes activats aquí estaran disponibles per a esdeveniments electorals.",
        },
        eventsScreen: {
            title: "Esdeveniments Programats",
            subtitle:
                "Gestiona la configuració de l'execució automàtica d'esdeveniments com l'inici o el final del període de votació.",
            messages: {
                createSuccess: "Esdeveniment Programat creat amb èxit",
                createError: "Error en crear l'Esdeveniment Programat",
                editSuccess: "Esdeveniment Programat editat amb èxit",
                editError: "Error en editar l'Esdeveniment Programat",
                onlineWithEarlyVoting:
                    "Una programació d'inici no pot obrir alhora el vot en línia i el vot anticipat: el vot anticipat ha de començar abans que el vot en línia.",
            },
            eventType: {
                label: "Tipus",
                ALLOW_INIT_REPORT: "Permetre informe d'inicialització",
                START_VOTING_PERIOD: "Inici del Període de Votació",
                END_VOTING_PERIOD: "Final del Període de Votació",
                ALLOW_VOTING_PERIOD_END: "Permetre el final del període de votació",
                START_ENROLLMENT_PERIOD: "Inici del període de matrícula",
                END_ENROLLMENT_PERIOD: "Finalització del període de matrícula",
                START_LOCKDOWN_PERIOD: "Inici del Período de Bloc de Dades Censals",
                END_LOCKDOWN_PERIOD: "Final del Período de Bloc de Dades Censals",
                ALLOW_TALLY: "Permetre el recompte",
                START_READINESS_TEST: "Iniciar la prova de preparació electoral",
                END_READINESS_TEST: "Finalitzar la prova de preparació electoral",
                START_FINAL_TESTING: "Iniciar les proves finals i el bloqueig",
                END_FINAL_TESTING: "Finalitzar les proves finals i el bloqueig",
                START_TEST_VOTING: "Iniciar la votació de prova",
                END_TEST_VOTING: "Finalitzar la votació de prova",
            },
            warning: {
                votingWindowDays:
                    "El període de votació de {{election}} abasta {{days}} dies locals (del {{start_local}} al {{end_local}}, {{time_zone}}); la regla demana {{expected}}.",
                finalTestingLeadTime:
                    "Les proves finals de {{election}} comencen el {{final_testing_local}}, menys de {{minimum_days}} dies abans que s'obri la votació el {{voting_start_local}} ({{time_zone}}).",
                closeBeforeOpen:
                    "La votació de {{election}} es tanca abans o en el moment d'obrir-se ({{start_local}} a {{end_local}}, {{time_zone}}).",
                shortLastDay:
                    "L'últim dia de votació de {{election}} té {{hours}} hores, menys de {{minimum_hours}}: la votació es tanca el {{end_local}} ({{time_zone}}).",
            },
            election: {
                label: "Elecció",
            },
            empty: {
                header: "Encara no hi ha Esdeveniments Programats.",
                body: "Voleu crear-ne un?",
                button: "Crear Esdeveniment Programat",
            },
            create: {
                title: "Crear Esdeveniment Programat",
                subtitle: "Crea una nova configuració d'Esdeveniment Programat.",
            },
            edit: {
                title: "Editar Esdeveniment Programat",
                subtitle: "Edita la configuració de l'Esdeveniment Programat.",
                delete: "Esteu segur que voleu suprimir aquest Esdeveniment Programat?",
            },
            lockedNote: "Locked: only voting rows can be changed.",
            fields: {
                electionId: "Elecció",
                eventProcessor: "Tipus",
                stoppedAt: "Aturat A",
                status: "Status",
                statusKind: {
                    pending: "Pending",
                    ran: "Ran",
                    refused: "Rebutjat",
                    skipped: "Sense canvis",
                    mixed: "Resultats diversos",
                    unknownOutcome: "Intentat (resultat desconegut)",
                    cancelled: "Cancelled",
                    overdue: "Overdue",
                },
                predictedOutcome: "Predicted outcome",
                scheduledDate: "Programat A",
            },
        },
        reportsScreen: {
            title: "Informes",
            subtitle: "Generar informes per als esdeveniments electorals",
            messages: {
                createSuccess: "Informe creat amb èxit",
                createError: "Error en crear l'informe",
                submitError: "Error en enviar l'Informe",
                updateSuccess: "Informe actualitzat amb èxit",
                passwordMismatch:
                    "La contrasenya i la confirmació no coincideixen. Assegura't que tots dos camps continguin la mateixa contrasenya.",
                incorectPassword: "Contrasenya incorrecta",
                decryptFileTitle: "Desxifrar arxiu",
                decryptInstructions:
                    "1. '-in': La ruta al fitxer xifrat. \n2. '-out': La ruta on es desarà el fitxer desxifrat. \n3. '-pass': La contrasenya utilitzada per xifrar el fitxer. \n",
                encryptSuccess: "S'ha configurat correctament l'encriptació de l'informe",
                encryptError: "Error en configurar l'encriptació de l'informe",
            },
            reportType: {
                BALLOT_RECEIPT: "Rebut de la Papereta",
                ELECTORAL_RESULTS: "Resultats Electorals",
                MANUAL_VERIFICATION: "Verificació Manual",
                PARTICIPATION_REPORT: "Informe de Participació",
                OV_WHO_VOTED: "Llista de votants que han votat",
                ENROLLMENT_STATUS: "Llista d'estat d'inscripció",
                CONFIGURATION_REPORT: "Informe de configuració EMS-OV",
                TRANSMISSION_REPORT: "Informe de transmissió",
                STATISTICAL_REPORT: "Informe Estadístic",
                OVCS_EVENTS: "Seguiment del Vot a l'Estranger - Esdeveniments OVCS",
                AUDIT_LOGS: "Registres d'Auditoria",
                ACTIVITY_LOG: "Registres d'Activitat",
                STATUS: "Estat",
                OVCS_INFORMATION: "Informació de l'OVCS",
                OVERSEAS_VOTERS: "Llista de Votants a l'Estranger",
                OV_USERS_WHO_VOTED: "Llista de Votants a l'Estranger que han Votat",
                OV_WITH_VOTING_STATUS: "Llista de Votants a l'Estranger amb Estat de Votació",
                OVCS_STATISTICS: "Seguiment del Vot a l'Estranger - Estadístiques de l'OVCS",
                PRE_ENROLLED_OV_BUT_DISAPPROVED:
                    "Llista de Votants a l'Estranger Preinscrits però Desaprovats",
                PRE_ENROLLED_OV_SUBJECT_TO_MANUAL_VALIDATION:
                    "Llista de Votants a l'Estranger Preinscrits però Sotmesos a Validació Manual",
            },
            reportEncryptionPolicy: {
                title: "Política de xifrat",
                UNENCRYPTED: "Sense xifrar",
                CONFIGURED_PASSWORD: "Contrasenya configurada",
            },
            empty: {
                header: "Encara no hi ha informes.",
                body: "Vols crear-ne un?",
                button: "Crear informe",
            },
            create: {
                title: "Crear informe",
                subtitle: "Crear una nova configuració d'informe.",
            },
            edit: {
                title: "Editar informe",
                subtitle: "Editar la configuració de l'informe.",
                delete: "Estàs segur que vols eliminar aquest informe?",
            },
            fields: {
                electionId: "Elecció",
                template: "Plantilla",
                reportType: "Tipus d'informe",
                repeatable: "Repetible",
                cronExpression: "Expressió Cron",
                emailRecipients: "Destinataris de correu electrònic",
                emailRecipientsPlaceholder: "Escriviu el correu electrònic i premeu Enter",
            },
            delete: {
                body: "Estàs segur que vols eliminar aquest informe?",
            },
            actions: {
                generate: "Generar",
                delete: "Eliminar",
                edit: "Editar",
                preview: "Previsualitzar",
            },
        },
        googleMeet: {
            title: "Generar Enllaç de Google Meet",
            generateButton: "Google Meet",
            meetingTitle: "Títol de la Reunió",
            description: "Descripció (Opcional)",
            startDate: "Data d'Inici",
            startTime: "Hora d'Inici",
            duration: "Durada (minuts)",
            attendeeEmails: "Emails dels Participants",
            attendeeEmailHelp: "Emails separats per comes per als participants de la reunió",
            note: "Nota: Això crearà un esdeveniment de calendari al teu Google Calendar amb un enllaç de Google Meet. Necessitaràs iniciar sessió al teu compte de Google.",
            success: "Enllaç de Google Meet Generat Correctament!",
            copy: "Copiar al porta-retalls",
            copied: "Enllaç copiat al porta-retalls!",
            instructions:
                "Comparteix aquest enllaç amb els participants per unir-se a la reunió. L'esdeveniment de calendari s'ha afegit al teu Google Calendar.",
            generating: "Generant...",
            generate: "Generar Enllaç de Meet",
        },
        common: {
            export: "L'exportació pot ser un procés llarg. Estàs segur que vols exportar?",
            resources: {
                electionEvent: "Esdeveniment Electoral",
                election: "Elecció",
                contest: "Pregunta",
                candidate: "Candidat",
                noResult: {
                    askCreate: "Vols crear-ne una?",
                },
            },
            label: {
                add: "Afegir",
                actions: "Accions",
                create: "Crear",
                delete: "Esborrar",
                archive: "Arxivar",
                unarchive: "Desarxivar",
                cancel: "Cancel·lar",
                edit: "Editar",
                yes: "Sí",
                no: "No",
                save: "Guardar",
                close: "Tancar",
                back: "Enrere",
                next: "Següent",
                warning: "Avis",
                json: "Vista prèvia",
                noResult: "Sense resultats",
                import: "Importar",
                export: "Exportar",
                loadingData: "Carregant dades...",
                exportFormat: "Exporta en format {{format}} - Resultats de '{{item}}'",
                allResults: "de l'esdeveniment electoral",
                globalAreaResults: "de totes les àrees",
                title: "Títol",
                subtitle: "Subtítol",
                kind: "Tipus d'arxiu",
                filter: "Filtres Personalizats",
                approve: "Aprovar",
                continue: "Continuar",
                logout: "Sortir",
                selectTenant: "Seleccionar Llogater",
                processing: "Processant...",
                tenantName: "Nom del Llogater",
            },
            language: {
                es: "Espanyol",
                en: "Anglès",
                fr: "Francès",
                cat: "Valencià",
                tl: "Tagal",
                gl: "Galego",
                nl: "Holandés",
                eu: "Euskera",
            },
            channel: {
                online: "En línia",
                kiosk: "Quiosc",
                early_voting: "Votació anticipada",
                telephone: "Votació telefònica",
                other: "Altres",
            },
            message: {
                delete: "Estàs segur que vols esborrar aquest element?",
                continueOrLogout: "Vols continuar conectat o sortir?",
            },
        },
        createResource: {
            electionEvent: "Crear un Esdeveniment Electoral",
            election: "Crear una Elecció",
            contest: "Crear una Pregunta",
            candidate: "Crear un Candidat",
        },
        importResource: {
            electionEvent: "Importar un Esdeveniment Electoral",
            election: "Importar una Elecció",
            contest: "Importar una Pregunta",
            candidate: "Importar un Candidat",
            ImportHashMismatch: "Els hash no coincideixen. Ha fallat la comprovació d'integritat.",
        },
        sideMenu: {
            electionEvents: "Processos Electorals",
            search: "Cercar",
            usersAndRoles: "Usuaris i Rols",
            electoralLogConsole: "Registre Electoral",
            taskQueues: "Cues de Tasques",
            logs: "Bitàcora",
            settings: "Configuració",
            help: "Ajuda",
            templates: "Plantilles",
            active: "Actius",
            archived: "Arxivats",
            addResource: {
                electionEvent: "Crear un Esdeveniment Electoral",
                election: "Crear una Elecció",
                contest: "Crear una Pregunta",
                candidate: "Crear un Candidat",
            },
            menuActions: {
                archive: {
                    electionEvent: "Arxivar aquest Esdeveniment Electoral",
                },
                unarchive: {
                    electionEvent: "Desarxivar aquest Esdeveniment Electoral",
                    election: "Desarxivar aquesta Elecció",
                    contest: "Desarxivar aquesta Pregunta",
                    candidate: "Desarxivar aquest Candidat",
                },
                remove: {
                    electionEvent: "Eliminar aquest Esdeveniment Electoral",
                    election: "Eliminar aquesta Elecció",
                    contest: "Eliminar aquesta Pregunta",
                    candidate: "Eliminar aquest Candidat",
                },
                messages: {
                    confirm: {
                        archive: "Estàs segur de que vols arxivar aquest element?",
                        unarchive: "Estàs segur de que vols desarxivar aquest element?",
                        delete: "Estàs segur de que vols eliminar aquest element?",
                        sealsUnknown:
                            "No s'han pogut comprovar els segells de les urnes: si té urnes segellades, l'esborrat es rebutjarà.",
                        archiveNamed: 'Estàs segur de que vols arxivar "{{name}}"?',
                        unarchiveNamed: 'Estàs segur de que vols desarxivar "{{name}}"?',
                        deleteNamed: 'Estàs segur de que vols eliminar "{{name}}"?',
                    },
                    notification: {
                        success: {
                            archive: "L'element ha estat arxivat",
                            unarchive: "L'element ha estat desarxivat",
                            delete: "L'element ha estat eliminat",
                            reloading: "Espera. La pàgina serà recarregada en alguns moments",
                        },
                        error: {
                            archive: "Error intentant arxivar aquest element",
                            unarchive: "Error intentant desarxivar aquest element",
                            delete: "Error intentant eliminar aquest element",
                            deleteSealedElection:
                                "Aquesta elecció té urnes segellades i no es pot esborrar. En lloc d'això, arxiveu el seu esdeveniment electoral.",
                            deleteSealedEvent:
                                "Aquest esdeveniment electoral té urnes segellades i no es pot esborrar. En lloc d'això, arxiveu-lo.",
                            deleteMaybeSealed:
                                "Error intentant esborrar aquest element. Si té urnes segellades, no es pot esborrar.",
                        },
                    },
                },
            },
        },
        candidateScreen: {
            common: {
                subtitle: "Configuració de candidats.",
            },
            edit: {
                externalId: "ID extern",
                general: "General",
                type: "Tipus",
                image: "Imatge",
                isDisabled: "Deshabilitat",
                isExplicitInvalid: "Vot Invàlid",
                isExplicitBlank: "Vot en Blanc",
                isCategoryList: "Llista",
                isWriteIn: "Vot per escrit",
            },
            field: {
                name: "Nom",
                alias: "Àlies",
                description: "Descripció",
            },
            options: {
                "candidate": "Candidat",
                "option": "Opció",
                "write-in": "Vot per escrit",
                "open-list": "Llista oberta",
                "closed-list": "Llista tancada",
                "semi-open-list": "Llista semioberta",
                "invalid-vote": "Vot Invàlid",
                "blank-vote": "Vot en blanc",
            },
            invalidVotePosition: {
                label: "Posició del Vot Invàlid",
                null: "Cap (Per defecte)",
                top: "Superior",
                bottom: "Inferior",
            },
            error: {},
            createCandidateSuccess: "Candidat creat",
            createCandidateError: "Error creant candidat",
        },
        contestScreen: {
            common: {
                subtitle: "Configuració de pregunta.",
            },
            edit: {
                externalId: "ID extern",
                general: "General",
                type: "Tipus",
                image: "Imatge",
                system: "Sistema de votació de paperetes",
                design: "Disseny de la papereta",
                reorder: "Reordenar candidats",
                policies: "Polítiques",
            },
            field: {
                name: "Nom",
                alias: "Àlies",
                description: "Descripció",
            },
            options: {
                "non-preferential": "Sense Preferència",
                "plurality-at-large": "Majoria Plural",
                "instant-runoff": "Segona Volta Instantània",
                "random": "Aleatòries",
                "external-procedure": "Procediment extern",
                "custom": "Personalitzat",
                "alphabetical": "Alfabètic",
            },
            tieBreakingPolicy: {
                label: "Política de desempat",
            },
            auditButtonConfig: {
                "label": "Opció de visualització del botó d'auditoria",
                "show": "Mostrar",
                "not-show": "No mostrar",
                "show-in-help": "Mostra al diàleg d'ajuda",
            },
            underVotePolicy: {
                "label": "Política de Votació Inferior",
                "allowed": "Permès",
                "warn-only-in-review": "Advertir en Revisió",
                "warn": "Advertir",
                "warn-and-alert": "Advertir i Alertar",
                "warn-and-confirm-in-review": "Advertir i Confirmar en Revisió",
            },
            invalidVotePolicy: {
                "label": "Política de vot invàlid",
                "allowed": "Permesa",
                "warn": "Advertència",
                "warn-invalid-implicit-and-explicit": "Advertir Invàlids Implícits i Explícits",
                "not-allowed": "No Permesa",
                "allowed-with-exclusive-explicit": "Permesa amb Vot Invàlid Exclusiu",
            },
            candidatesIconCheckboxPolicy: {
                "label": "Forma de la icona de la casella de verificació dels candidats",
                "square-checkbox": "Caixa de verificació quadrada",
                "round-checkbox": "Caixa de verificació rodona",
            },
            candidatesLayout: {
                "label": "Disposició de les candidatures",
                "helperText":
                    "La graella de papereta de paper mostra les candidatures com a cel·les numerades amb un cercle per omplir, columna per columna, segons Columnes (4 si és buit). Les votacions per ordre de preferència sempre fan servir la llista.",
                "list": "Llista",
                "paper-grid": "Graella de papereta de paper",
            },
            checkableListPolicy: {
                "allow-selecting-candidates-and-lists": "Candidats I Llistes",
                "allow-selecting-candidates": "Només Candidats",
                "allow-selecting-lists": "Només Llistes",
                "disabled": "Deshabilitat",
            },
            collapsibleListsPolicy: {
                "label": "Llistes plegables",
                "disabled": "Desactivat",
                "enabled-expanded": "Activat (comença expandit)",
                "enabled-collapsed": "Activat (comença contret)",
            },
            blankVotePolicy: {
                "label": "Política de vot en blanc",
                "allowed": "Permès",
                "warn-only-in-review": "Advertir en Revisió",
                "warn": "Advertir",
                "not-allowed": "No permès",
            },
            overVotePolicy: {
                "label": "Política de vot excessiva",
                "allowed": "Permès",
                "allowed-with-msg": "Permès amb missatge d'avís",
                "allowed-with-msg-and-alert": "Permès amb missatge d'avís i alerta",
                "not-allowed-with-msg-and-alert": "No es permet amb missatge d'avís i alerta",
                "not-allowed-with-msg-and-disable":
                    "No es permet amb missatge d'avís i desactiva més seleccions",
            },
            duplicatedRankPolicy: {
                "label": "Vot invàlid - Política de rang duplicat",
                "allowed-warn-and-dialog": "Mostrar advertiment i diàleg (el votant pot continuar)",
                "not-allowed-warn-and-dialog":
                    "Mostrar advertiment i diàleg (el votant no pot continuar)",
            },
            preferenceGapsPolicy: {
                "label": "Vot invàlid - Política de rangs omesos",
                "allowed-warn-and-dialog": "Mostrar advertiment i diàleg (el votant pot continuar)",
                "not-allowed-warn-and-dialog":
                    "Mostrar advertiment i diàleg (el votant no pot continuar)",
            },
            paginationPolicy: {
                label: "Nom de la pàgina",
            },
            isAcclaimed: {
                label: "Resolt per aclamació",
                helperText:
                    "Els votants veuen aquesta votació però no poden seleccionar res, no es registra res i totes les candidatures es declaren guanyadores amb zero vots. Configureu-ho abans de publicar les paperetes: canviar-ho després invalida les paperetes ja emeses.",
            },
            allowWriteins: {
                label: "Permetre candidatures manuals",
            },
            maxVotes: {
                helperText:
                    "Nombre màxim de candidats que un votant pot seleccionar (votació no preferencial).",
                helperTextPreferential:
                    "Posició de rang més alta disponible per als votants (p.ex. '5' significa posicions 1–5). Ha de ser almenys igual al nombre de candidats a ordenar (votació preferencial).",
            },
            error: {},
            createContestSuccess: "Pregunta creada",
            createContestError: "Error en crear la pregunta",
        },
        keysGeneration: {
            ...englishTranslation.translations.keysGeneration,
            startStep: {
                ...englishTranslation.translations.keysGeneration.startStep,
                one: "<strong>Descarrega</strong> el fitxer de custòdia.",
                sealedTwo:
                    "Desa dues còpies del teu <strong>fitxer de custòdia</strong> en llocs segurs diferents.",
                sealedThree:
                    "<strong>Carrega’l</strong> de nou i torna a iniciar sessió amb el segon factor; el teu servidor custodi obre les claus i crea una prova de custòdia signada. Completa qualsevol signatura d’aprovació necessària.",
            },
            downloadStep: {
                ...englishTranslation.translations.keysGeneration.downloadStep,
                subtitle:
                    "Desa aquest fitxer de custòdia per confirmar la custòdia i per als recomptes futurs:",
                downloaded: "Fitxer de custòdia descarregat correctament.",
                sealing:
                    "S’està preparant el teu fitxer de custòdia. La descàrrega començarà quan estigui a punt…",
                sealingTimeout:
                    "El teu fitxer de custòdia encara no està a punt. Torna a provar la descàrrega d’aquí a uns minuts.",
                title: "Descarregar fitxer de custòdia",
                downloadButton: "Descarregar fitxer de custòdia",
                confirmdDialog: {
                    ...englishTranslation.translations.keysGeneration.downloadStep.confirmdDialog,
                    sealedDescription:
                        "Desa dues còpies del fitxer de custòdia en llocs segurs diferents. Sense ell, el teu custodi no podrà participar en un recompte.",
                    title: "Desar el fitxer de custòdia",
                },
            },
            checkStep: {
                ...englishTranslation.translations.keysGeneration.checkStep,
                subtitle: "Carrega el fitxer de custòdia desat o una prova de custòdia signada:",
                sealedSubtitle: "Carrega el fitxer de custòdia desat:",
                required: "Cal confirmar la custòdia",
                reconfirmButton: "Tornar a confirmar la custòdia (opcional)",
                reconfirmDescription:
                    "La teva custòdia ja està confirmada. Aquesta confirmació addicional és opcional.",
            },
            serverCustody: {
                stepUpRedirect: "Et portem a iniciar sessió de nou amb el segon factor…",
                stepUpRequired:
                    "Torna a iniciar sessió amb el segon factor per obrir el teu fitxer de custòdia.",
                signInAgain:
                    "El teu inici de sessió ja no permet obrir el teu fitxer de custòdia. Torna a iniciar sessió per continuar.",
                signInAgainButton: "Torna a iniciar sessió",
                fileRefused:
                    "L’HSM s’ha negat a obrir aquest fitxer per a tu. Comprova que és el fitxer de custòdia del teu custodi.",
                fileDamaged:
                    "Aquest fitxer de custòdia està malmès o no es va crear per a les claus del teu custodi. Carrega una de les còpies desades.",
                keysNotHeld:
                    "El teu servidor custodi no té les claus que necessita aquest pas. Demana a un operador que el revisi.",
                hsmUnavailable:
                    "L’HSM no ha pogut obrir ara el teu fitxer de custòdia. Torna-ho a provar d’aquí a uns minuts.",
                wrongFile:
                    "Aquest no és el fitxer de custòdia del teu custodi per a aquesta cerimònia de claus. Puja {{filename}}.",
                custodyMismatch:
                    "Aquest fitxer no correspon a com desa les claus el teu custodi. Carrega el fitxer de custòdia que vas descarregar a la cerimònia de claus.",
                sealedKeysPending:
                    "El teu fitxer de custòdia encara s’està preparant. Torna-ho a provar d’aquí a un minut.",
                sealedDownloadInstructions:
                    "Aquest fitxer de custòdia conté les claus del teu custodi, xifrades per l’HSM de la plataforma. No serveix sense aquest HSM i sense el teu inici de sessió amb el segon factor. Desa’n dues còpies en llocs segurs diferents; sense ell, el teu custodi no podrà participar en un recompte.",
                sealedUploadInstructions:
                    "Carrega el fitxer de custòdia desat. Tornaràs a iniciar sessió amb el segon factor; després la plataforma l’obrirà i confirmarà la custòdia.",
                sealedTallyInstructions:
                    "Carrega el fitxer de custòdia desat durant la cerimònia de claus. Tornaràs a iniciar sessió amb el segon factor; després la plataforma l’obrirà per a aquest recompte.",
                recoveryInstructions:
                    "Si heu importat aquest esdeveniment electoral o heu perdut el fitxer desat, descarregueu aquí el fitxer de custòdia actual. Deseu-lo i després carregueu-lo a continuació.",
                fileFormat: "Format admès: JSON",
                waiting: "Esperant que el teu servidor custodi creï una prova de custòdia…",
                unavailable:
                    "El servidor custodi no ha respost. Comprova que està actiu i torna a carregar el fitxer de custòdia.",
                failed: "El servidor custodi no ha pogut crear la prova: {{error}}",
                invalidReply:
                    "El servidor custodi ha retornat una resposta incompleta. Torna-ho a provar.",
                cancelled:
                    "La sol·licitud s’ha cancel·lat. Torna a carregar el fitxer per continuar.",
                downloadInstructions:
                    "Descarrega i desa aquest fitxer de custòdia. Carrega el mateix fitxer al pas següent i als recomptes futurs. No és una còpia de seguretat de les teves claus privades.",
                uploadInstructions:
                    "Carrega el fitxer de custòdia descarregat. El teu servidor custodi crearà la prova. També pots carregar una prova creada per un custodi fora de línia o de navegador.",
                tallyInstructions:
                    "Carrega el fitxer desat durant la cerimònia de claus. El teu servidor custodi crearà una prova nova per a aquest recompte. També s’accepten proves de custodis fora de línia o de navegador.",
            },
            configureStep: {
                create: "Crear Cerimònia de Claus",
                name: "Nom de la Cerimònia de Claus",
                allElections: "Totes les Eleccions",
                title: "Crear Cerimònia de Claus de l'Esdeveniment Electoral",
                subtitle:
                    "Cada autoritat genera i conserva les claus localment i en confirma la custòdia. Trieu les autoritats i el nombre mínim necessari per al recompte.",
                trusteeList: "Autoritats",
                threshold: "Llindar",
                errorMinTrustees_one:
                    "Has seleccionat només {{selected}} autoritat, però has de seleccionar almenys {{threshold}}.",
                errorMinTrustees_many:
                    "Has seleccionat només {{selected}} autoritats, però has de seleccionar almenys {{threshold}}.",
                errorMinTrustees_other:
                    "Has seleccionat només {{selected}} autoritats, però has de seleccionar almenys {{threshold}}.",
                errorThreshold:
                    "Has seleccionat un llindar de {{selected}} però ha d'estar entre {{min}} i {{max}}.",
                errorCreatingCeremony: "Error creant Cerimònia de Claus: {{error}}",
                createCeremonySuccess: "Cerimònia de Claus creada",
                confirmdDialog: {
                    ok: "Sí, Crear Cerimònia de Claus",
                    cancel: "Cancel·lar",
                    title: "Estàs segur de que vols Crear una Cerimònia de Claus?",
                    automaticCeremonyTitle:
                        "Estàs segur que vols crear una cerimònia de claus automàtica?",
                    description:
                        "Estàs a punt de Crear una Cerimònia de Claus. Aquesta acció notificarà a les Autoritats per participar en la creació i distribució de les Claus de l'Esdeveniment Electoral.",
                    automaticCeremonyDescription:
                        "Les cerimònies automàtiques ometen les confirmacions manuals de custòdia. Els executors de les autoritats han de generar i verificar les claus electorals.",
                },
                filterTrustees: "Filtrar Autoritats",
                errorPermisionLabels:
                    "No es pot crear la cerimònia de claus: falta almenys una etiqueta de permís.",
                errorAllElectionsPermissionLabels:
                    "Tria una elecció: els usuaris amb etiquetes de permís no poden crear una cerimònia de claus per a totes les eleccions.",
                errorTrusteeRunnerNotRegistered:
                    "No s'ha creat la cerimònia de claus: l'executor HSM d'un o més dels custodis seleccionats encara no ha registrat les seves claus actuals (per exemple, després d'un reinici del tenant). Els executors es tornen a registrar sols en pocs minuts: espera i torna a crear la cerimònia de claus.",
                errorTenantResetting:
                    "No s'ha creat la cerimònia de claus: aquest tenant s'està reiniciant. Espera que acabi el reinici i torna a crear la cerimònia de claus.",
                automaticCeremonyToggle: "Cerimònia automàtica",
                trusteeSelection:
                    englishTranslation.translations.keysGeneration.configureStep.trusteeSelection,
            },
            // Native custody instructions use the English fallback until translated.
            ceremonyStep: {
                ...englishTranslation.translations.keysGeneration.ceremonyStep,
                custodyConfirmed: "Custòdia confirmada",
                custodyComplete: "La teva part ha finalitzat. No cal que facis cap altra acció.",
                waitingForTrustees:
                    "S’està esperant que les autoritats restants completin la confirmació de custòdia i qualsevol aprovació requerida.",
                moreActions: "Més accions",
                cancel: "Cancel·lar Cerimònia de Claus",
                progressHeader: "Progrés de Cerimònia de Claus",
                executionStatus: "Estat: {{status}}",
                confirmdDialog: {
                    ok: "Sí, Cancel·lar Creació de Cerimònia de Claus",
                    cancel: "Tornar a la Cerimònia de Claus",
                    title: "Estàs segur de que vols Cancel·lar la Cerimònia de Claus?",
                    description:
                        "Estàs a punt de Cancel·lar la Cerimònia de Claus. Després de realitzar aquesta acció, per tenir una Cerimònia de Claus exitosa hauràs de Crear una nova.",
                },
                header: {
                    ...englishTranslation.translations.keysGeneration.ceremonyStep.header,
                    trusteeName: "Nom d'Autoritat",
                    fragment: "Fragment de Clau Generat",
                },
                logsHeader: {
                    title: "Registres",
                    date: "Data",
                    entry: "Entrada",
                },
                emptyLogs: "Sense logs encara.",
            },
        },
        miruExport: {
            create: {
                success: "Paquet de Transmissió Creat",
                error: "Error en crear el Paquet de Transmissió",
            },
            send: {
                success: "Paquet de Transmissió Enviat",
                error: "Error en enviar el Paquet de Transmissió",
            },
        },
        tally: {
            errorUploadingSignature: "S'ha produït un error en carregar la signatura",
            downloadTransmissionPackage: "Descarregar paquet",
            publicVerification: {
                sectionTitle: "Verificació criptogràfica",
                description:
                    "Verifica al navegador el tauler d'anuncis d'aquest recompte: la prova de coneixement zero de cada papereta xifrada, la prova de barreja de cada mescla i la prova de desxifratge de cada autoritat. Les comprovacions es basen en els registres dels taulers d'aquesta plataforma. Per a una auditoria independent, executa l'ordre trustee verify amb ancoratges presos del paquet de configuració signat.",
                verify: "Verificar el tauler d'anuncis",
                verifyAgain: "Tornar a verificar",
                unavailable: "Disponible quan el recompte hagi acabat.",
                loading: "Llegint els taulers del recompte…",
                progress: "Verificant el lot {{current}} de {{total}}…",
                empty: "Aquest recompte no té lots al tauler d'anuncis per verificar.",
                failed: "No s'ha pogut fer la verificació: {{message}}",
                verifierUnavailable:
                    "Aquest navegador no ha pogut iniciar el verificador: {{message}}",
                summary: {
                    verified: "Tots els lots verificats: {{count}} de {{total}}.",
                    invalid: "Lots que no han superat la verificació: {{count}} de {{total}}.",
                    error: "Lots que no s'han pogut verificar: {{count}} de {{total}}. Cada fila n'indica el motiu.",
                    incomplete:
                        "Lots incomplets: {{count}} de {{total}}. Hi falten publicacions necessàries, per tant no estan verificats.",
                },
                checks: {
                    title: "Verificat a cada lot:",
                    ballots: "La prova de coneixement zero de cada papereta xifrada",
                    mixing: "La prova de barreja de cada mescla, en ordre, avalada per les altres autoritats",
                    decryption:
                        "La prova de desxifratge de cada autoritat, amb els resultats recalculats i coincidents",
                },
                columns: {
                    batch: "Lot",
                    ballots: "Paperetes",
                    result: "Resultat",
                    detail: "Detall",
                },
                batch: "Lot {{batch}}",
                status: {
                    verified: "Verificat",
                    incomplete: "Incomplet",
                    invalid: "No vàlid",
                    error: "Sense verificar",
                },
                detail: {
                    verified: "S'han comprovat totes les proves i publicacions del lot.",
                    incomplete: "Falten publicacions necessàries al tauler.",
                },
                download: "Descarregar les evidències",
                actions: "Accions de verificació",
                inclusion: {
                    title: "Comprovar la inclusió d'una papereta",
                    close: "Tancar",
                    description:
                        "Introdueix l'ID de papereta imprès al rebut d'un votant, o el hash complet de la papereta, per comprovar si la seva papereta és entre les entrades que aquest escrutini va registrar haver comptat. La resposta mai no mostra el votant ni les opcions de la papereta. Localitzar una papereta al Portal de Votació només mostra que es va emetre, no que aquest escrutini la va comptar.",
                    ballotId: "ID de papereta",
                    check: "Comprovar la inclusió",
                    checking: "S'estan comprovant les entrades de l'escrutini…",
                    included:
                        "Inclosa: cada àrea de contesa d'aquest escrutini a la qual pertany la papereta la compta, al segell de l'urna des del qual l'escrutini va registrar comptar, a les entrades signades dels seus taulers d'escrutini, o a tots dos. Un segell sol mostra la pertinença al manifest congelat del segell, no que la papereta arribés als taulers dels custodis.",
                    absent: "No inclosa: cap àrea de contesa d'aquest escrutini a la qual pertany la papereta la compta, segons el segell de l'urna des del qual l'escrutini va registrar comptar, segons les entrades signades completes dels seus taulers d'escrutini, o segons tots dos. Un segell sol mostra només que el manifest congelat del segell no llista la papereta com a comptada, no que s'hagi cercat als taulers dels custodis ni que no hi sigui.",
                    malformed:
                        "Això no és ni un ID de papereta ni un hash complet de papereta. Un ID de papereta té vuit caràcters en dos grups de quatre, com FTBE-MHRX; un hash complet té exactament 64 dígits hexadecimals.",
                    unavailable: {
                        unresolved:
                            "No es pot comprovar la inclusió: aquesta referència no identifica una única papereta de les eleccions i àrees d'aquest escrutini, ni mitjançant un únic rebut signat autèntic ni, per a un hash complet amb els rebuts desactivats, com una única papereta emesa directament amb aquest hash.",
                        not_cast:
                            "No es pot comprovar la inclusió: la papereta amb aquest ID es va rebre però no es va emetre mai.",
                        not_electoral:
                            "No es pot comprovar la inclusió: aquest escrutini és un informe d'inicialització, que no compta paperetes emeses.",
                        sealed: "No es pot comprovar la inclusió: aquesta papereta està segellada amb la clau HSM de l'esdeveniment electoral i aquest escrutini no va guardar cap segell d'urna amb què comprovar-la.",
                        inconsistent:
                            "No es pot comprovar la inclusió: els registres de les entrades d'aquest escrutini no coincideixen entre si. Comunica-ho als auditors de l'elecció.",
                        partial:
                            "No es pot confirmar la inclusió: només algunes de les preguntes d'aquesta papereta són entre les entrades d'aquest escrutini.",
                        no_evidence:
                            "No es pot comprovar la inclusió: aquest escrutini no va guardar cap registre de les seves entrades amb què comprovar-la.",
                        incomplete:
                            "No es pot comprovar la inclusió: el registre de les entrades d'aquest escrutini és incomplet, i no es pot concloure l'absència.",
                        error: "No s'ha pogut comprovar la inclusió. Torna-ho a provar més tard.",
                    },
                },
            },
            resultsPublication: {
                sectionTitle: "Publicar al lloc web de resultats",
                policyTitle: "Lloc web de resultats",
                policyAccess: "Accés al lloc web de resultats",
                policyVisibility: "Visibilitat del lloc web de resultats",
                enabled: "Activat",
                disabled: "Desactivat",
                fullEvent: "Esdeveniment complet",
                areaBased: "Per àrea",
                publishStarted: "Publicació de resultats iniciada",
                publishError: "No s'ha pogut iniciar la publicació de resultats",
                revoked: "Publicació de resultats revocada",
                revokeError: "No s'ha pogut revocar la publicació de resultats",
                waitingForTally:
                    "Els resultats es poden publicar quan aquest recompte hagi finalitzat.",
                writePermissionRequired:
                    "Necessiteu el permís publish-results-write per publicar o revocar resultats.",
                readPermissionRequired:
                    "Necessiteu el permís publish-results-read per veure l'historial de publicacions.",
                disabledPolicy:
                    "La publicació al lloc web de resultats està desactivada per a aquest esdeveniment electoral. Activeu-la a les dades de l'esdeveniment electoral abans de publicar resultats.",
                loadingElectionContext:
                    "La publicació de resultats està carregant el context de l'elecció.",
                route: "Ruta",
                eventResults: "Resultats de l'esdeveniment",
                electionResults: "Resultats de l'elecció",
                election: "Elecció",
                access: "Accés",
                publicAccess: "Accés públic",
                authenticatedAccess: "Accés autenticat",
                visibility: "Visibilitat",
                fullPublishedScope: "Àmbit publicat complet",
                personalVisibility: "Visibilitat personal",
                contests: "Preguntes",
                noTalliedContests: "No hi ha preguntes escrutades disponibles.",
                publishSelectedContests: "Publicar les preguntes seleccionades",
                selectedContestCount_one: "{{count}} pregunta seleccionada",
                selectedContestCount_many: "{{count}} preguntes seleccionades",
                selectedContestCount_other: "{{count}} preguntes seleccionades",
                history: "Historial de publicacions",
                version: "Versió",
                status: "Estat",
                published: "Publicat",
                revokedAt: "Revocat",
                actions: "Accions",
                open: "Obrir",
                revoke: "Revocar",
                noPublications: "Encara no hi ha publicacions.",
                confirmTitle: "Voleu iniciar la publicació al lloc web de resultats?",
                confirmDescription:
                    "Això crearà una nova publicació a partir del recompte actual. Els resultats que veuen els votants es mantindran actius fins que aquesta tasca de publicació acabi correctament.",
                close: "Tancar",
            },
            transmissionPackage: {
                title: "Paquet de Transmissió per a l'Àrea '{{name}}' y Elección '{{eventName}}'",
                description:
                    "Et permet exportar un Paquet de Transmissió als Servidors de Destinació o descarregar-lo.",
                erFileSha256: "Fitxer ER SHA-256:",
                actions: {
                    sign: {
                        title: "Regenerar",
                        dialog: {
                            title: "Vols signar el paquet de transmissió?",
                            description:
                                "Si us plau, confirma que vols regenerar el paquet de transmissió per a l'àrea `{{name}}`",
                            confirm: "Signar el paquet de transmissió",
                            cancel: "Tancar",
                            input: {
                                placeholder: "Introdueix la teva contrasenya",
                            },
                        },
                    },
                    send: {
                        title: "Enviar",
                        dialog: {
                            title: "Vols enviar el Paquet de Transmissió?",
                            description:
                                "Si us plau, confirma que vols enviar el Paquet de Transmissió per a l'Àrea '{{name}}' als Servidors de Destinació.",
                            confirm: "Enviar Paquet de Transmissió",
                            cancel: "Tancar",
                        },

                        disabled:
                            "Falten les signatures necessàries o el paquet de transmissió ja s’ha enviat a totes les destinacions.",
                    },
                    regenerate: {
                        title: "Regenerar",
                        dialog: {
                            title: "Vol regenerar el paquet de transmissió?",
                            description:
                                "Si us plau, confirmi que vol regenerar el paquet de transmissió per a l'àrea `{{name}}`",
                            confirm: "Regenerar paquet de transmissió",
                            cancel: "Tancar",
                        },
                    },
                    download: {
                        title: "Descarregar",
                        emlTitle: "Descarregar EML {{date}}",
                        transmissionPackageTitle: "Descarregar el Paquet de Transmissió {{date}}",
                        transmissionReportTitle: "Descarrega l'informe de transmissió",
                        csvTitle: "Descarrega el CSV de resultats {{date}}",
                        ovcsPublicKeyTitle: "Descarrega la clau pública de l'OVCS",
                        recordError:
                            "No s'ha pogut registrar la baixada, així que no s'ha iniciat. Torna-ho a provar.",
                        dialog: {
                            title: "Vols descarregar el Paquet de Transmissió?",
                            description:
                                "Si us plau, confirma que vols descarregar el Paquet de Transmissió per a l'Àrea '{{name}}.'",
                            confirm: "Descarregar Paquet de Transmissió",
                            cancel: "Tancar",
                        },
                    },
                },
                destinationServers: {
                    title: "Servidors de Destinació",
                    description:
                        "La taula a continuació mostra l'estat d'enviament de cadascun dels Servidors de Destinació.",
                    status: "Enviat a {{signed}} de {{total}}",
                    manualReceipt: "Recepció manual",
                    handOver: "Descarrega el paquet i lliura'l en mà",
                    sealedFor: "Segellat per a la seva clau, SHA-256 {{key}}…",
                    table: {
                        serverName: "Nom del Servidor",
                        sendStatus: "Estat d'Enviament",
                    },
                },
                signatures: {
                    title: "Signatures",
                    description:
                        "Els membres poden signar el paquet de transmissió. La taula mostra l’estat de signatura de cada membre.",
                    table: {
                        trusteeName: "Membre",
                        signed: "Ha Signat",
                    },
                    status: "{{signed}} de {{total}}, se'n necessiten {{minimum}}",
                    statusNoMinimum: "{{signed}} de {{total}}",
                },
            },
            sendToTransmissionPackageServers:
                "Enviar paquet de transmissió per a l'àrea '{{name}}'",
            uploadTransmissionPackage: "Carregar",
            uploadTransmissionPackageDesc:
                "Carrega la teva signatura per signar el paquet de Resultats Electorals. Aquesta operació és opcional.",
            exportElectionArea: "Envia paquet de transmissió per a l'àrea '{{name}}'",
            generateReport: "Genera {{name}}",
            downloadVvpat: "Descarrega VVPAT",
            templateTitle: "Plantilla de Resultats",
            initializationTitle: "Eleccions per a l'informe d'inicialització",
            templateSubTitle: "Opcionalment sobreescriure la plantilla de resultats.",
            keysCeremonyTitle: "Cerimònia de Claus",
            keysCeremonySubTitle: "Selecciona la Cerimònia de Claus per a aquest recompte",
            ceremonyTitle: "Eleccions per al Recompte",
            ceremonySubTitle: "Seleccioneu les eleccions per al recompte",
            tallyTitle: "Progrés del Recompte d'Eleccions",
            logsTitle: "Registres",
            resultsTitle: "Resultats & Participació",
            generalInfoTitle: "Informació General",
            sessionId: "ID de la sessió de recompte",
            selectedQuorum: "Quòrum seleccionat",
            trusteeTallyTitle: "Trustee",
            trusteeTallySubTitle: "Estat de confirmació de custòdia",
            ballotBoxes: {
                unavailable: "Segells no disponibles",
                sealed: "{{sealed}} de {{total}} segellades",
                publishing: "Segellades, {{published}} de {{total}} actes de segellat publicades",
                sealing: "Es segellen a les {{time}}",
                notSealed: "No segellades",
                help: "Una elecció es pot incloure en el recompte quan totes les seves urnes estan segellades i les seves actes de segellat estan publicades.",
                failed: "No segellades: incidència",
                overdue: "Segellat endarrerit",
                blocked: "{{name}}: {{reason}}",
                reason: {
                    "not-sealed":
                        "la votació no s'ha tancat, així que les seves urnes encara no tenen segells",
                    "sealing": "les seves urnes se segellen quan acaba el període de gràcia",
                    "overdue":
                        "les seves urnes han superat el termini i encara no estan segellades (vegeu el seu Tauler de Control)",
                    "publishing":
                        "les actes de segellat d'algunes de les seves urnes encara s'estan publicant",
                    "failed":
                        "una urna no s'ha pogut segellar, és una incidència (vegeu el seu Tauler de Control)",
                    "unavailable": "no s'han pogut llegir els segells de les seves urnes",
                },
            },
            eligibility: {
                ballotBoxesUnavailable:
                    "No s'han pogut llegir els segells de les urnes d'una elecció seleccionada, així que encara no es pot incloure en el recompte. Recarregueu la pàgina per tornar-ho a provar.",
                selectElection: "Selecciona almenys una elecció.",
                publishElection: "Publica cada elecció seleccionada abans de crear-ne el recompte.",
                tallyDisallowed: "El recompte està deshabilitat per a una elecció seleccionada.",
                endVoting:
                    "Finalitza la votació de cada elecció seleccionada i atura els canals actius abans de crear el recompte.",
                sealBallotBoxes:
                    "Una elecció es pot incloure en el recompte quan totes les seves urnes estan segellades i les seves actes de segellat estan publicades.",
            },
            failure: {
                title: "El recompte ha fallat",
                detail: "Detalls",
                reason: {
                    BOARD_CONFIGURATION_MISMATCH:
                        "Un tauler de recompte no coincideix amb la configuració registrada a la cerimònia de claus.",
                    INVALID_BOARD_CONTENT:
                        "Un tauler de recompte té contingut que no es pot fer servir.",
                    TRUSTEE_HALTED: "Un trustee va aturar el recompte i va informar d'un error.",
                    SEALED_BALLOTS_REFUSED:
                        "Algunes paperetes emmagatzemades no es poden comptar: no s'obren o no coincideixen amb els seus registres. No s'ha comptat cap papereta. Resol la causa i després inicia un nou recompte.",
                    unknown: "No s'ha pogut completar el recompte.",
                },
            },
            createTallySuccess: "Recompte creat",
            createTallyError: "Error creant recompte",
            startTallySuccess: "Recompte iniciat",
            startTallyError: "Error iniciant recompte",
            startTallyCeremonySuccess: "Iniciada la cerimònia del recompte",
            startTallyCeremonyError: "No s'ha pogut iniciar la cerimònia del recompte",
            cancelTallyCeremonySuccess: "Cancel·lada la cerimònia del recompte",
            cancelTallyCeremonyError: "No s'ha pogut cancel·lar la cerimònia del recompte",
            recountTallyCeremony: "Repetir el recompte",
            recountTallyCeremonyMessage:
                "Això generarà un nou esdeveniment de resultats per a la sessió de recompte completada.",
            recountTallyCeremonyStarting: "S'està iniciant el recompte...",
            recountTallyCeremonySuccess: "Recompte iniciat",
            recountTallyCeremonyError: "No s'ha pogut iniciar el recompte",
            recountTallyCeremonyOk: "Repetir el recompte",
            trusteeTitle: "Proces del trustee",
            trusteeSubTitle: "Carrega el fitxer de custòdia desat o una prova de custòdia signada:",
            invited: "Has estat convidat a participar en una cerimònia de recompte. Si us plau, ",
            click: "feu clic en l'acció de recompte",
            participate: "per participar.",
            breadcrumbSteps: {
                start: "Inici",
                finish: "Final",
                tally: "Recompte",
                results: "Resultats",
                ceremony: "Cerimònia",
            },
            common: {
                title: "Recompte",
                subTitle: "Configuració del Recompte.",
                cancel: "Enrere",
                next: "Següent",
                date: "Data de Recompte",
                global: "Global",
                noTrustees: "Encara no hi ha trustees",
                imported: " autoritats han confirmat la custòdia",
                needed: " trustees necessaris per al recompte",
                start: "Iniciar Recompte",
                ceremony: "Iniciar Cerimònia de Recompte",
                initialization: "Inicia l'informe d'inicialització",
                results: "Resultats",
                dialog: {
                    ok: "D'acord",
                    okTally: "Iniciar recompte",
                    okCancel: "Cancel·lar recompte",
                    cancel: "Tancar",
                    title: "Estàs segur de que vols iniciar una cerimònia?",
                    tallyTitle: "Estàs segur de que vols iniciar el recompte?",
                    cancelTitle: "Estàs segur de que vols cancel·lar el recompte?",
                    message:
                        "Aquesta cerimònia demana proves públiques de custòdia a les autoritats. Manteniu els seus executors actius amb l’estat local del protocol.",
                    cancelMessage:
                        "Estàs a punt de cancel·lar la cerimònia de recompte. Aquesta acció no es pot desfer.",
                    ceremony:
                        "Les autoritats necessàries han confirmat la custòdia. Voleu iniciar el recompte amb els seus executors actius?",
                    startAutomatedTallyMessage:
                        "Seleccioneu 'Start Tally' per executar el procés de recompte i mostrar els resultats, o 'Close' per cancel·lar.",
                },
            },
            table: {
                ballotBoxes: "Urnes",
                elections: "Eleccions",
                selected: "Seleccionades",
                status: "Estat",
                progress: "Progrés",
                method: "Mètode de Recompte",
                elegible: "Votants Elegibles",
                number: "Número de Vots",
                total: "Total",
                turnout: "%",
                candidates: "Resultats de Candidats",
                options: "Opcions",
                global: "Resum de participació",
                elegible_census: "Cens de votants elegibles",
                cast_votes: "Número de Vots",
                cast_votes_percent: "Percentatges de Vots",
                total_votes: "Total de votants",
                total_votes_percent: "Participació",
                total_votes_counted: "Total de Vots Comptats",
                total_auditable_votes: "Total de Vots Auditables",
                total_valid_votes: "Total de vots vàlids",
                total_valid_votes_percent: "Percentatge de vots vàlids",
                total_invalid_votes: "Total de vots invàlids",
                total_invalid_votes_percent: "Percentatge de vots invàlids",
                explicit_invalid_votes: "Vots explícitament invàlids",
                explicit_invalid_votes_percent: "Percentatge de vots explícitament invàlids",
                implicit_invalid_votes: "Vots implícitament invàlids",
                implicit_invalid_votes_percent: "Percentatge de vots implícitament invàlids",
                blank_votes: "Vots en blanc",
                explicit_blank_votes: "Vots en blanc explícits",
                implicit_blank_votes: "Vots en blanc implícits",
                blank_votes_percent: "Percentatge de vots en blanc",
                number_of_votes: "Número de vots",
                winning_position: "Posició guanyadora",
                weight: "Pes",
                preferential: {
                    candidate: "Candidat",
                    winner: "Guanyador",
                    eliminated: "Eliminat",
                    round: "Ronda",
                },
                total_declined_to_vote: "Total de vots de renúncia",
                total_blank_ballots: "Total de Paperetes en Blanc",
                participation_by_channel: "Participació per canal",
                channel: "Canal",
                channel_online: "En línia",
                channel_kiosk: "Quiosc",
                channel_early_voting: "Votació anticipada",
                channel_telephone: "Telèfon",
                channel_paper: "Paper",
                channel_postal: "Postal",
                channel_in_person: "Presencial",
                acclamation_note:
                    "Elegit per aclamació. Aquesta votació es va resoldre sense votació, per la qual cosa no es va registrar cap vot.",
            },
            pendingResolutions: {
                round: "Ronda {{round}}",
                tieResolutionRequired: "Cal resolució d'empat",
                tieResolved: "Empat resolt",
                globalArea: "Global",
                pendingResolutionsHeader: "Resolucions pendents",
                pendingResolutionStatus: "Resolució pendent",
                resolvedStatus: "Resolta",
                resolutionTitle: "Resolució",
                selectContest: "Seleccioneu un element a l'esquerra per veure els detalls",
                selectCandidateToAdvance: "Seleccioneu el candidat a avançar",
                undoResolution: "Desfer la resolució",
                applyResolutions: "Aplicar resolucions i recalcular",
                submitSuccess: "Resolucions enviades. El recompte s'està reprenent...",
                submitError: "Error en enviar les resolucions. Torneu-ho a intentar.",
                filter: "Filtra",
                save: "Desa",
                pendingApplyStatus: "Càlcul pendent",
                filterElection: "Elecció",
                filterContest: "Pregunta",
                filterArea: "Àrea",
                filterStatusLabel: "Estat",
                clearFilters: "Esborrar filtres",
                candidateWithVotes: "{{name}} ({{votes}} vots)",
                candidateWithVotesAndPercent: "{{name}} ({{votes}} vots, {{percent}}%)",
                tieInfoTitle: "Recompte pausat per empat sense resoldre (Ronda {{round}})",
                tieInfoBody:
                    "Candidats empatats ({{votes}} vots, {{percent}}%): {{candidates}}. Cal un desempat manual per continuar el recompte.",
                tallyResumedTitle: "Recompte reprès després d'aplicar la resolució",
                tallyResumedBody: "L'empat va ser resolt el {{date}} per {{user}}",
            },
            chart: {
                votesForCandidates: "Vots per Candidats",
                blankVotes: "Vots en Blanc",
                invalidVotes: "Vots Invàlids",
                totalVoters: "Total de Votants",
                nonVoters: "No Votants",
            },
            exportAllAreas:
                "Exporta els resultats de totes les àrees en format {{format}} per a '{{item}}'",
        },
        publish: {
            initialization: {
                countryInfo:
                    "Genereu l’informe per a tot el lloc de votació o per a un país. La votació continua bloquejada fins que es completi tota la inicialització requerida per país i per a l’esdeveniment.",
                countriesError:
                    "No s’han pogut carregar els països elegibles. Tanqueu i torneu-ho a intentar.",
                noCountries:
                    "Aquest lloc de votació no té països elegibles amb estils de papereta actius. Comproveu-ne les àrees i la publicació abans d’inicialitzar.",
                country: "País",
                entirePost: "Tot el lloc de votació",
            },
            preview: {
                publicationAreas: "Selecciona l'àrea per a la vista prèvia",
                action: "Vista prèvia",
                copy: "Copia l'enllaç",
                copy_success: "Copia correctament l'enllaç de previsualització",
                copy_error: "No s'ha pogut copiar l'enllaç de previsualització",
                success: "Previsualització oberta amb èxit",
            },
            header: {
                change: "Canvis a Publicar",
                viewChange: "Veure Publicació",
                history: "Històric de Canvis",
            },
            history: {
                status: "Estat",
                notPublished: "Sense publicar",
                published: "Publicada",
                replaced: "Reemplaçada",
                failed: "Fallida",
                notGenerated: "Sense generar",
                failedReason: "No s'han pogut generar les paperetes.",
                publishThese: "Publicar aquests canvis",
            },
            review: {
                leaveAndPublish:
                    "Pots sortir d'aquesta pàgina. La tasca continuarà en marxa i podràs publicar el resultat més tard des de {{history}}.",
                leave: "Pots sortir d'aquesta pàgina. La tasca continuarà en marxa.",
                created: "Creada el {{date}}. Els canvis posteriors no hi estan inclosos.",
                regenerate: "Per incloure'ls, selecciona {{action}}.",
                notGenerated:
                    "Les paperetes d'aquesta publicació no s'han generat, així que no hi ha canvis per mostrar.",
            },
            action: {
                chooseColumns: "Triar les columnes que es mostren",
                generateInitializationReport: "Genera l'Informe d'Inicialització",
                startVotingPeriod: "Començar el període de votació",
                startKioskVoting: "Començar Votació al Quiosc",
                startOnlineVoting: "Començar Votació en Línia",
                startEarlyVoting: "Començar Votació Anticipada",
                startTelephoneVoting: "Començar Votació Telefònica",
                stopVotingPeriod: "Detenir el període de votació",
                stopOnlineVoting: "Detenir la Votació en Línia",
                stopEarlyVoting: "Detenir la Votació Anticipada",
                stopTelephoneVoting: "Detenir la Votació Telefònica",
                stopKioskVotingPeriod: "Aturar la Votació al Quiosc",
                pauseVotingPeriod: "Pausar el període de votació",
                pauseKioskVoting: "Pausar la Votació al Quiosc",
                pauseOnlineVoting: "Pausar la Votació en Línia",
                pauseEarlyVoting: "Pausar la Votació Anticipada",
                pauseTelephoneVoting: "Pausar la Votació Telefònica",
                generate: "Regenerar",
                publish: "Publicar Canvis",
                back: "Enrere",
            },
            empty: {
                header: "Encara no hi ha Publicació.",
                action: "Generar Publicació",
            },
            forbidden: {
                header: "No es pot publicar fins que s'hagi completat la cerimònia de claus.",
            },
            designReview: {
                check: "Comprova el disseny aprovat",
                checking: "S'està comprovant el disseny",
                failed: "No s'ha pogut comprovar el disseny.",
                approvedTitle: "Disseny aprovat",
                approved:
                    "Totes les paperetes són el disseny aprovat a la revisió signada {{revision}}.",
                notApprovedTitle: "No és el disseny aprovat",
                notApproved:
                    "Restaureu el disseny aprovat, o feu aprovar i signar el canvi en una nova revisió de la configuració:",
                unsigned:
                    "Aquest esdeveniment no es va importar d'una configuració signada, per tant no hi ha cap disseny aprovat amb què comparar.",
                notForVotingTitle: "No apte per votar",
                keysPending:
                    "Aquest esborrany només serveix per revisar el disseny. Encara no té claus electorals oficials: els votants no el poden rebre i no es pot emetre, obrir ni escrutar res fins que es publiqui després de la cerimònia de claus.",
                notPublished:
                    "Aquest esborrany no està publicat: els votants no el poden rebre fins que es publiqui.",
                designPublish: "Publica el disseny (no apte per votar)",
                designPublishedTitle: "Disseny publicat — no apte per votar",
                designPublished:
                    "El disseny aprovat queda registrat com a publicat abans de la cerimònia de claus. Els votants no el poden rebre i no es pot emetre, obrir ni escrutar res fins que es publiqui amb claus verificades.",
                designPublishWaiting:
                    "La publicació del disseny espera {{count}} signatures (sol·licitud {{code}}).",
                designPublishFailed: "No s'ha pogut publicar el disseny.",
                listColumn: "Disseny",
            },
            skippedElections: {
                dismiss: "Descartar",
                title: "Algunes eleccions continuen tancades",
                publicationTitle_one: "{{count}} elecció no forma part d'aquesta publicació",
                publicationTitle_other: "{{count}} eleccions no formen part d'aquesta publicació",
                ballotBoxSealPolicy:
                    "{{name}} continua tancada: la seva votació s'ha tancat i «Segellar en tancar» fa que el tancament sigui definitiu.",
                keysCeremonyMissing:
                    "{{name}} encara no té cerimònia de claus. Feu la seva cerimònia de claus i després torneu a generar la publicació de l'esdeveniment o publiqueu-la des de la seva pròpia pestanya Publicar.",
                keysCeremonyUnfinished:
                    "La cerimònia de claus de {{name}} no ha acabat. Quan acabi, torneu a generar la publicació de l'esdeveniment o publiqueu-la des de la seva pròpia pestanya Publicar.",
                noPublishedBallots:
                    "{{name}} no s'ha obert: no té paperetes publicades. Quan es publiquin les seves paperetes, inicieu-la des de la seva pròpia pestanya Publicar.",
                other: "{{name}} s'ha deixat com estava ({{reason}}).",
            },
            dialog: {
                title: "Confirmar Acció",
                info: "Has fet clic en una acció sensible, per la qual cosa necessitem que la confirmis per poder continuar.",
                initializationInfo:
                    "Esteu a punt de generar l'informe d'inicialització. Esteu segur que voleu continuar?",
                startInfo:
                    "Està a punt de començar el període de votació. Està segur que vol continuar?",
                stopInfo:
                    "Està a punt de detenir el període de votació. Està segur que vol continuar?",
                stopSeal:
                    "Esteu a punt de detenir la votació a {{name}}. Llavors se segellaran les seves urnes: no es podrà afegir, canviar ni esborrar cap papereta, i la votació no podrà tornar a començar. Esteu segur que voleu continuar?",
                stopSealEvent:
                    "Esteu a punt de detenir la votació a totes les eleccions. Llavors se segellaran les seves urnes: no es podrà afegir, canviar ni esborrar cap papereta, i la votació no podrà tornar a començar. Esteu segur que voleu continuar?",
                startSealNote:
                    "Amb «Segellar en tancar», la votació tancada continua tancada: les eleccions amb la votació tancada no s'obriran.",
                channel: {
                    ONLINE: "En línia",
                    KIOSK: "Quiosc",
                    EARLY_VOTING: "Votació anticipada",
                    TELEPHONE: "Telèfon",
                },
                kioskStopInfo:
                    "Esteu a punt d'aturar el període de votació del quiosc. Esteu segur que voleu continuar?",
                pauseInfo:
                    "Està a punt de pausar el període de votació. Està segur que vol continuar?",
                publishInfo: "Esteu a punt de generar una publicació. Segur que voleu continuar?",
                ok: "Confirmar",
                ko: "Cancel·lar",
                error: "Error carregant les paperetes publicades",
                error_publish: "Error publicant la papereta",
                error_capacity: "Error en generar l'estil de papereta: {{message}}",
                error_status: "Error canviant l'estat de la publicació",
                error_preview: "S'ha produït un error en visualitzar la publicació",
                diff: "Renderitzar tots els canvis podria fer que la pàgina no respongui. Esteu segur que voleu continuar?",
                confirmation:
                    "L'acció que esteu a punt de realitzar és sensible i requereix confirmació. Torneu a iniciar la sessió amb el segon factor per continuar amb {{action}}.",
                stopSealNotYet:
                    "Esteu a punt de detenir el període de votació. {{holding}} Esteu segur que voleu continuar?",
                sealHolding_one:
                    "Amb «Segellar en tancar», les seves urnes se segellen quan tots els canals habilitats estan tancats: {{channels}} continua habilitat i no s'ha tancat.",
                sealHolding_other:
                    "Amb «Segellar en tancar», les seves urnes se segellen quan tots els canals habilitats estan tancats: {{channels}} continuen habilitats i no s'han tancat.",
                sealNotEnabled:
                    "{{channel}} no està tancat ni habilitat en aquesta elecció: atureu-lo per segellar les urnes.",
                sealNotEnabledPost:
                    "A {{post}}, {{channel}} no està tancat ni habilitat: atureu-lo en aquesta elecció per segellar les seves urnes.",
                sealNoChannel:
                    "Cap canal no està habilitat en aquesta elecció i cap no ha estat obert, així que les seves urnes no se segellen.",
                stopNeverOpened_one: "{{channels}} no s'ha obert mai: si l'atureu, ja no s'obrirà.",
                stopNeverOpened_other:
                    "{{channels}} no s'han obert mai: si els atureu, ja no s'obriran.",
                stopSealGrace_one:
                    "Esteu a punt de detenir la votació a {{name}}. Les seves urnes se segellaran quan acabi el període de gràcia, {{count}} minut després: a partir de llavors no es podrà afegir, canviar ni esborrar cap papereta. La votació no podrà tornar a començar. Esteu segur que voleu continuar?",
                stopSealGrace_other:
                    "Esteu a punt de detenir la votació a {{name}}. Les seves urnes se segellaran quan acabi el període de gràcia, {{count}} minuts després: a partir de llavors no es podrà afegir, canviar ni esborrar cap papereta. La votació no podrà tornar a començar. Esteu segur que voleu continuar?",
                stopSealEventGrace_one:
                    "Esteu a punt de detenir la votació a totes les eleccions. Les seves urnes se segellaran quan acabi el període de gràcia de cada elecció, fins a {{count}} minut després: a partir de llavors no es podrà afegir, canviar ni esborrar cap papereta. La votació no podrà tornar a començar. Esteu segur que voleu continuar?",
                stopSealEventGrace_other:
                    "Esteu a punt de detenir la votació a totes les eleccions. Les seves urnes se segellaran quan acabi el període de gràcia de cada elecció, fins a {{count}} minuts després: a partir de llavors no es podrà afegir, canviar ni esborrar cap papereta. La votació no podrà tornar a començar. Esteu segur que voleu continuar?",
                stopSealEventSome:
                    "Esteu a punt de detenir la votació a totes les eleccions. {{sealed}} {{holding}} Esteu segur que voleu continuar?",
                sealedNowPart:
                    "Llavors se segellaran les urnes de {{names}}: no es podrà afegir, canviar ni esborrar cap papereta, i la votació no hi podrà tornar a començar.",
                sealedGracePart_one:
                    "Les urnes de {{names}} se segellaran quan acabi el seu període de gràcia, fins a {{count}} minut després.",
                sealedGracePart_other:
                    "Les urnes de {{names}} se segellaran quan acabi el seu període de gràcia, fins a {{count}} minuts després.",
                holdingEventPart_one:
                    "{{names}} manté un altre canal habilitat i sense tancar: les seves urnes se segellaran quan aquest canal es tanqui.",
                holdingEventPart_other:
                    "{{names}} mantenen un altre canal habilitat i sense tancar: les seves urnes se segellaran quan aquests canals es tanquin.",
                noChannelEventPart_one:
                    "{{names}} no habilita cap canal i cap no hi ha estat obert: les seves urnes no se segellen.",
                noChannelEventPart_other:
                    "{{names}} no habiliten cap canal i cap no hi ha estat obert: les seves urnes no se segellen.",
                startSealNoteList:
                    "Amb «Segellar en tancar», la votació tancada continua tancada: {{items}}.",
                startKeptChannels_one: "{{post}}: {{channels}} continua tancat",
                startKeptChannels_other: "{{post}}: {{channels}} continuen tancats",
                startKeptSealed:
                    "{{post}} continua tancat, perquè les seves urnes estan segellades",
                startNotEnabledList:
                    "Amb «Segellar en tancar», un inici obre un canal només als Posts que l'habiliten: {{items}}.",
                startNotEnabledChannels_one:
                    "{{post}}: {{channels}} no hi està habilitat i continua No iniciat",
                startNotEnabledChannels_other:
                    "{{post}}: {{channels}} no hi estan habilitats i continuen No iniciats",
                stopNeverOpenedPosts_one:
                    "{{names}} no s'ha obert mai: detenir-lo el tanca i segella les seves urnes buides.",
                stopNeverOpenedPosts_other:
                    "{{names}} no s'han obert mai: detenir-los els tanca i segella les seves urnes buides.",
            },
            label: {
                current: "Actual",
                previous: "Publicació Anterior",
                diff: "Canvis a publicar",
                publication: "Publicació",
            },
            notifications: {
                generated: "Papereta generada",
                published: "Papereta publicada",
                change_status: "Votació canviada d'estat",
            },
            startNeedsPublication: {
                event: "Per començar la votació cal una publicació de l'esdeveniment: publiqueu primer l'esdeveniment o comenceu cada elecció des de la seva pròpia pestanya Publicar.",
                election:
                    "Per començar la votació cal una publicació d'aquesta elecció: publiqueu-la primer.",
            },
            initializeNeedsKeysCeremony: "Executeu primer la cerimònia de claus d'aquesta elecció.",
            postPaused: {
                column: "Estat",
                post: "En pausa",
                event: "En pausa a nivell de l'esdeveniment",
            },
            sealRefusals: {
                startAgain:
                    "La votació no pot tornar a començar: amb «Segellar en tancar», la votació que s'ha tancat continua tancada i les seves urnes estan segellades.",
                startDisabled:
                    "«Començar el període de votació» no està disponible: les urnes d'aquesta elecció estan segellades o s'estan segellant, i amb «Segellar en tancar» la votació tancada continua tancada.",
                closedIsFinal:
                    "La votació tancada no pot canviar: amb «Segellar en tancar», la votació tancada continua tancada.",
            },
        },
        emailEditor: {
            subject: "Assumpte de l'Email",
            tabs: {
                plaintext: "Cos de Text Pla",
                richtext: "Cos de Text Enriquit",
            },
        },
        sendCommunication: {
            send: "Enviar",
            title: "Enviar Notificació",
            subtitle: "Enviar una notificació a usuaris/votants.",
            sendButton: "Enviar Notificació",
            voters: "Audiència",
            schedule: "Calendari",
            nowInput: "Enviar ara",
            dateInput: "Data i hora de començament d'enviament",
            chooseDate: "Si us plau trieu una data",
            languages: "Idiomes",
            smsMessage: "Missatge SMS",
            errorSending: "Error enviant la notificació: {{error}}",
            successSending: "Notificació programada amb èxit",
            method: "Mètode de Plantilles",
            type: "Tipus de Comunicació",
            alias: "Àlies de la Plantilla",
            votersSelection: {
                ALL_USERS: "Tots",
                NOT_VOTED: "Els que no han votat",
                VOTED: "Els que ja han votat",
                SELECTED: "A {{total}} {{voters}} seleccionats",
            },
            path: {
                users: "usuaris",
                voters: "votants",
            },
            methodTitle: "Mètode de Comunicació",
            communicationMethod: {
                EMAIL: "Email",
                SMS: "SMS",
                WHATSAPP: "WhatsApp",
                VIBER: "Viber",
                MESSENGER: "Facebook Messenger",
            },
            communicationType: {
                CREDENTIALS: "Credencials",
                BALLOT_RECEIPT: "Comprovant de Votació",
            },
            email: {
                subject: "Assumpte",
            },
        },
        tallysheet: {
            title: "Urnes",
            subtitle: "Urnes digitalitzades per canal",
            createTallySuccess: "Acta de Recompte creada",
            createTallyError: "Error creant Acta de Recompte",
            createTallyErrorSameKindExists:
                "El full de recompte ja existeix per a aquesta pregunta amb el mateix canal i àrea",
            allFieldsRequired: "Tots els camps són obligatoris",
            header: {
                change: "Canvis a Publicar",
                viewChange: "Veure Publicació",
                history: "Historial de Publicació",
            },
            action: {
                start: "Començar Elecció",
                stop: "Aturar Elecció",
                pause: "Pausar",
                generate: "Regenerar",
                publish: "Publicar Canvis",
                back: "Enrere",
            },
            inputError: {
                totalValidDoesNotMatch:
                    "Els vots de candidats ({{candidateVotesSum}}) han d'estar entre {{lowerBound}} i {{upperBound}} segons les regles de votació d'aquesta pregunta ({{nonBlankValidVotes}} vots vàlids no en blanc × fins a {{maxMarks}} marques per papereta)",
                censusTooSmall:
                    "El total de vots ({{totalVotes}}) no pot ser major que el cens ({{census}})",
                totalInvalidDoesNotMatch:
                    "El total de vots invàlids ({{totalInvalid}}) ha de ser igual als vots invàlids implícits ({{implicitInvalid}}) més els vots invàlids explícits ({{explicitInvalid}})",
                totalVotesDoesNotMatch:
                    "El total de vots ({{totalVotes}}) ha de ser igual al total de vots vàlids ({{totalValidVotes}}) més el total de vots invàlids ({{totalInvalid}})",
                tallyCountOutOfRange:
                    "Aquest recompte ({{count}}) és més gran del que admet un escrutini ({{limit}})",
                candidateVotesOutOfRange:
                    "Els vots dels candidats sumen {{count}}, més del que admet un escrutini ({{limit}})",
                totalInvalidOutOfRange:
                    "Els vots invàlids implícits més els explícits sumen {{count}}, més del que admet un escrutini ({{limit}})",
                totalVotesOutOfRange:
                    "El total de vots vàlids més el total de vots invàlids suma {{count}}, més del que admet un escrutini ({{limit}})",
                unknownCountingAlgorithm:
                    "L'algorisme de recompte d'aquesta pregunta ({{countingAlgorithm}}) no es reconeix, de manera que no es pot determinar el nombre permès de vots de candidats. Reviseu la configuració de la pregunta.",
                blankBallotsInconsistent:
                    "Les Paperetes en Blanc han de tenir el mateix valor a tots els fulls de recompte d'aquesta urna",
                blankBallotsOutOfBounds:
                    "El valor de Paperetes en Blanc està fora del rang que impliquen els recomptes de vots en blanc per pregunta d'aquesta urna",
            },
            label: {
                area: "Àrea",
                channel: "Canal",
                total_votes: "Vots Totals",
                total_valid_votes: "Vots Vàlids Totals",
                total_invalid: "Vots Invàlids Totals",
                explicit_invalid: "Vots Explícitament Invàlids",
                implicit_invalid: "Vots Implícitament Invàlids",
                total_blank_votes: "Vots en Blanc Totals",
                blank_ballots: "Paperetes en Blanc",
                census: "Cens",
            },
            common: {
                tallyCeremony: {
                    manage: "Gestionar la Cerimònia de Còmput",
                    view: "Veure la Cerimònia de Còmput",
                    cancel: "Cancel·lar la Cerimònia de Còmput",
                    addKey: "Afegir Clau de Còmput",
                },
                edit: "Editar",
                confirm: "Confirmar",
                back: "Enrere",
                next: "Següent",
                cancel: "Enrere",
                data: "Dades",
                title: "Acta de Recompte",
                subtitle: "Configuració de l'Acta de Recompte.",
                candidates: "Candidats",
                save: "Guardar",
                approve: "Aprovar",
                disapprove: "Desaprovar",
                show: "Mostrar",
                add: "Afegir",
                versions: "Versions",
                warningDisapprove: "Estàs segur de desaprovar aquest Full de Recompte?",
                warningApprove: "Estàs segur d'aprovar aquest Full de Recompte?",
            },
            empty: {
                header: "No hi ha Actes de Recompte.",
                action: "Generar Acta de Recompte",
                add: "Afegir",
            },
            breadcrumbSteps: {
                start: "Inici",
                edit: "Editar",
                confirm: "Confirmar",
                view: "Veure",
            },
            table: {
                area: "Àrea",
                contest: "Pregunta",
                approvedVersion: "Versió aprovada",
                latestVersion: "Última versió",
                labels: "Etiquetes",
                annotations: "Anotacions",
            },
            versionsTable: {
                title: "Versions de l'urna",
                version: "Versió",
                createdBy: "Creat per",
                reviewedBy: "Revisat per",
                createdAt: "Creat el",
                reviewedAt: "Revisat el",
                sourceImport: "Importació d'origen",
                importStatus: "Estat de la importació",
                openImport: "Obrir importació",
                sourceFile: "Fitxer d'origen",
            },
            message: {
                reviewError: "Error revisant l'Acta de Recompte",
                reviewSuccess: "Acta de Recompte revisada",
            },
        },
        application: {
            import: {
                title: "Importar Aplicacions",
                subtitle: "Importar dades d'aplicacions",
                paragraph:
                    "Importa aplicacions utilitzant un fitxer de full de càlcul en format de valors separats per comes (CSV). Descarrega un fitxer CSV d'exemple aquí.",
                messages: {
                    success: "Aplicacions importades amb èxit",
                    error: "Error en importar les aplicacions",
                },
            },
            export: {
                title: "Exportar Aplicacions",
                subtitle: "Exportar dades d'aplicacions",
                button: "Exportar",
                paragraph:
                    "Exporta aplicacions utilitzant un fitxer de full de càlcul en format de valors separats per comes (CSV).",
                messages: {
                    success: "Aplicacions exportades amb èxit",
                    error: "Error en exportar les aplicacions",
                },
            },
        },
        template: {
            noPermissions: "No tens permisos per accedir a les Plantilles.",
            title: "Plantilles",
            subtitle: "Llistat de plantilles",
            chooseMethods: "Trieu Mètodes",
            default: "Utilitzeu la plantilla predeterminada",
            empty: {
                title: "No hi ha plantilles",
                subtitle: "Vols crear-ne una de nova?",
            },
            action: {
                createOne: "Crear Plantilla",
            },
            create: {
                title: "Crear una Plantilla",
                success: "Plantilla creada",
                error: "Error creant plantilla",
            },
            update: {
                success: "Plantilla actualitzada",
                error: "Error actualitzant plantilla",
            },
            edit: {
                title: "Editar una Plantilla",
            },
            form: {
                smsMessage: "Missatge SMS",
                document: "Document",
                pdfOptions: "Opcions PDF",
                reportOptions: "Opcions Report",
                activityLogsReportOptionsHint:
                    'Registres d\'activitat: "country" conserva només les entrades d\'un país (el seu nom o id d\'àrea) i "account_kind" només les de "SBEI", "OFOV" o "VOTER". "log_view": "TALLY_AUTHORIZATION" imprimeix cada escrutini i tancament de la votació amb les signatures de la SBEI que el van autoritzar. Omet-los per conservar totes les entrades de l\'informe.',
                name: "Nom de la Plantilla",
                alias: "Àlies de la Plantilla",
                type: "Tipus",
                communicationMethod: "Mètode",
            },
            type: {
                CREDENTIALS: "Credencials",
                INITIALIZATION_REPORT: "Informe d'Inicialització",
                ELECTORAL_RESULTS: "Resultats Electorals",
                BALLOT_IMAGES: "Imatges de Butlleta",
                VVPAT: "VVPAT (rastre d'auditoria en paper)",
                BALLOT_RECEIPT: "Rebut de Vot",
                ACTIVITY_LOGS: "Registres d'Activitats",
                MANUAL_VERIFICATION: "Verificació Manual",
                PARTICIPATION_REPORT: "Informe de Participació",
                OV_WHO_VOTED: "Llista de votants que han votat",
                ENROLLMENT_STATUS: "Llista d'estat d'inscripció",
                CONFIGURATION_REPORT: "Informe de configuració EMS-OV",
                TRANSMISSION_REPORT: "Informe de transmissió",
            },
            method: {
                email: "Email",
                sms: "SMS",
                document: "Document",
                whatsapp: "WhatsApp",
                viber: "Viber",
                messenger: "Facebook Messenger",
            },
            import: {
                title: "Importar Plantilles",
                subtitle: "Importar dades de plantilles",
                paragraph:
                    "Importa plantilles utilitzant un fitxer de full de càlcul en format de valors separats per comes (CSV). Descarrega un fitxer CSV d'exemple aquí.",
            },
        },
        materials: {
            audioInstructions: {
                screenLabel: "Instruccions en àudio per a la pantalla",
                languageLabel: "Idioma de l'enregistrament",
                none: "No són instruccions en àudio",
                helperText:
                    "Els votants senten aquest fitxer quan demanen les instruccions en aquesta pantalla.",
                screens: {
                    "election-chooser": "Llista d'eleccions",
                    "start": "Inici",
                    "ballot": "Papereta",
                    "review": "Revisió",
                    "confirmation": "Confirmació",
                    "audit": "Auditoria",
                    "ballot-locator": "Localitzador de paperetes",
                    "support-materials": "Materials de suport",
                },
            },
            createMaterialSuccess: "Material de suport creat",
            createMaterialError: "Error creant material de suport",
            updateMaterialSuccess: "Material de suport actualitzat",
            updateMaterialError: "Error actualitzant material de suport",
            common: {
                title: "Materials de Suport",
                subtitle: "Introduir dades del material de suport.",
            },
            error: {
                title: "El títol és obligatori",
                document: "El document és obligatori",
            },
            fields: {
                isHidden: "Ocult",
                publicUrl: "Enllaç públic",
            },
            empty: {
                header: "Encara no hi ha material de suport",
                action: "Genera material de suport",
            },
        },
        widget: {
            logs: "Registres",
        },
        settings: {
            countries: {
                title: "Bloqueig de Països",
                votingDescription:
                    "Trieu a continuació els països dels quals voleu bloquejar les votacions.",
                enrollmentDescription:
                    "Trieu a continuació els països dels quals voleu bloquejar la preinscripció.",
                error: {
                    errorSaving: "Error en desar la llista de països",
                },
            },
            backupRestore: {
                title: "Còpia de seguretat / Restaurar la configuració del llogater",
                backup: {
                    label: "còpia de seguretat",
                    subtitle: "Còpia de seguretat de les configuracions del llogater",
                },
                restore: {
                    label: "Restaurar",
                    subtitle: "Restaura la configuració del llogater",
                    title: "Importa les configuracions del llogater",
                    paragraph:
                        "Importa configuracions de llogater, configuracions de Keycloak, rols i dades de permisos utilitzant una carpeta comprimida.",
                    tenantConfigOption: "Importa les configuracions del llogater",
                    keycloakConfigOption: "Importa les configuracions de Keycloak",
                    RolesConfigOption: "Importa les configuracions de rols i permisos",
                },
            },
            previewScreen: {
                label: "Prèvies",
                noContent: "No s'han trobat prèvies",
                table: {
                    title: "Vistes prèvies externes",
                    description:
                        "Un registre de les vistes prèvies d'estils de papereta generades mitjançant peticions externes",
                    requestedBy: "Sol·licitat per",
                    document: "Document",
                    url: "URL",
                },
            },
            languages: {
                logsTimezone: "Fus horari de la bitàcola de l'inquilí",
                default: "Llengua per defecte",
            },
        },
        approvalsScreen: {
            column: {
                status: "Estat",
                id: "ID de la sol·licitud",
                applicantId: "ID del sol·licitant",
                verificationType: "Verificació",
                createdAt: "Sol·licitada",
                verified_by: "Verificada per",
                voter: "Votant",
                what: "Què ha passat",
                post: "Lloc",
                when: "Quan",
            },
            status: {
                PENDING: "Pendent de revisió",
                ACCEPTED: "Aprovada",
                REJECTED: "Rebutjada",
            },
            verification: {
                AUTOMATIC: "Automàtica",
                MANUAL: "Manual",
            },
            time: {
                minutes_one: "{{count}} minut",
                minutes_other: "{{count}} minuts",
                hours_one: "{{count}} hora",
                hours_other: "{{count}} hores",
                days_one: "{{count}} dia",
                days_other: "{{count}} dies",
            },
            summary: {
                join: "{{head}} i {{last}}",
                differs_one: "{{fields}} no coincideix amb el registre",
                differs_other: "{{fields}} no coincideixen amb el registre",
                typedByHand: "Dades escrites a mà, no llegides d'un document escanejat",
                needsFaceToFace: "Cal una comprovació cara a cara",
                scanVerified: "Document escanejat i verificat",
                noVoter: "No s'ha trobat cap votant al registre",
                allMatch: "Totes les dades coincideixen amb el registre",
                needsReview: "A l'espera que una persona decideixi",
                approvedBy: "Aprovada per {{name}}",
                approvedAuto: "Aprovada automàticament",
                rejectedBy: "Rebutjada per {{name}}",
                rejectedAuto: "Rebutjada automàticament",
            },
            list: {
                title: "Aprovacions",
                subtitle:
                    "Les inscripcions que les regles no poden decidir soles esperen aquí una persona.",
                search: "Cerca",
                review: "Revisa la inscripció",
                openRecord: "Obre la inscripció",
                seeRule: "Mostra la regla que va decidir",
                middleFromRegistry: "Segon nom del cens",
                unnamed: "Sol·licitant sense nom",
                waiting: "Fa {{time}} que espera",
                applied: "Sol·licitada el {{date}}",
                empty: {
                    title: "Aquí no hi ha res",
                    text: "Les inscripcions amb aquest estat apareixeran aquí. Proveu una altra cerca o un altre estat.",
                },
                reference: "Referència {{reference}}",
                searchHelp:
                    "Un nom, un correu electrònic o un número d'identificació, o la referència de suport que es va donar al votant, com ara Q5KW-8RFX.",
                referenceError: "No s'ha pogut cercar la referència de suport.",
            },
            flow: {
                stepsLabel: "Passos de la revisió",
                steps: {
                    identity: "Comprova la identitat",
                    voter: "Cerca el votant",
                    decide: "Decideix",
                },
                continue: "Continua",
                backToList: "Torna a Aprovacions",
                identity: {
                    details: "Dades de la inscripció",
                    confirm:
                        "He comprovat el document d'identitat del votant en persona o per videotrucada, i coincideix amb aquesta inscripció.",
                    checked: "Comprovació cara a cara confirmada",
                    notChecked: "Comprovació cara a cara encara sense confirmar",
                },
                voter: {
                    none: "Cap d'aquests és el votant",
                    noneHint:
                        "En aquest cas la inscripció només es pot rebutjar, perquè no hi ha cap votant coincident.",
                    noneChosen: "Cap d'aquests és el votant",
                    notChosen: "Encara no s'ha triat cap votant",
                },
                decide: {
                    approve: "Aprova",
                    reject: "Rebutja",
                    approveText:
                        "Vincula aquesta inscripció amb {{voter}} al registre. S'avisa el votant per correu electrònic o SMS i podrà iniciar la sessió per votar quan s'obri la votació.",
                    rejectText: "Es diu al votant el motiu. Això no es pot desfer.",
                    chooseVoter: "Trieu el votant coincident al pas 2 per aprovar.",
                    noVoter:
                        "No heu trobat cap votant coincident, de manera que aquesta inscripció només es pot rebutjar.",
                    enrolled: "El votant triat ja està inscrit.",
                    faceToFace: "Confirmeu la comprovació cara a cara al pas 1 per aprovar.",
                },
            },
            review: {
                policyTag: "Enviada a una persona per la política d'aquest esdeveniment",
                registryNow: "Registre ara",
                alreadyEnrolledBy: "Ja inscrit · {{source}}",
                middleNameOcr: "Llegit del passaport (nivell {{tier}})",
                postWithArea: "{{post}} (àrea {{area}})",
                recorded: {
                    title: "En inscriure's ({{date}})",
                    help: "El que van veure les regles d'aprovació en decidir. El registre pot haver canviat des d'aleshores.",
                    decided: "Les regles van decidir",
                },
                registryChanged: {
                    title: "El registre va canviar després de decidir-se aquesta inscripció",
                    NOW_MATCHES:
                        "{{voter}} té ara totes les dades comparades d'aquesta inscripció.",
                    NO_LONGER_MATCHES:
                        "{{voter}} ja no té totes les dades comparades d'aquesta inscripció.",
                    NO_LONGER_MATCHES_unknown:
                        "La consulta actual del registre no ha retornat cap votant amb totes les dades comparades d'aquesta inscripció.",
                    ENROLLED_CHANGED:
                        "Si {{voter}} ja està inscrit ha canviat des que van decidir les regles.",
                    nowEnrolled: "Ara ja està inscrit.",
                    editedBy: "Editat per darrer cop per {{user}} el {{date}}.",
                    someone: "un administrador",
                    openLog: "Mostra les edicions de votants als Registres",
                    recheck:
                        "La decisió de dalt va fer servir el registre tal com era aleshores; aprovar o rebutjar ara fa servir el registre tal com és.",
                },
                enrolledBy: {
                    attributes_one: "{{attributes}} establert",
                    attributes_other: "{{attributes}} establerts",
                    application: "inscripció aprovada el {{date}}",
                },
                loadError: "No s'ha pogut carregar la inscripció.",
                applied: "Sol·licitada el {{date}}",
                waiting: "Fa {{time}} que espera",
                whyTitle: "Per què cal una persona",
                decisionTitle: "Com es va decidir",
                rule: "Regla {{rule}} de la versió {{version}} de la matriu",
                ruleLast: "Última regla de la versió {{version}} de la matriu",
                seeRule: "Mostra la regla",
                why: {
                    policyNoVoter:
                        "Les regles la van rebutjar (cap votant coincideix). La política d'aquest esdeveniment envia aquestes inscripcions a una persona.",
                    policyRejected:
                        "Les regles la van rebutjar ({{reason}}). La política d'aquest esdeveniment l'envia a una persona.",
                    typedByHand:
                        "El votant va escriure les seves dades a mà en lloc d'escanejar un document d'identitat. Aquestes inscripcions mai s'aproven automàticament: abans, un funcionari confirma qui és.",
                    differs_one:
                        "Una dada no coincideix amb el registre: {{details}}. Les regles d'aprovació demanen que una persona revisi aquesta inscripció.",
                    differs_other:
                        "{{count}} dades no coincideixen amb el registre: {{details}}. Les regles d'aprovació demanen que una persona revisi aquesta inscripció.",
                    differsFields_one:
                        "Una dada no coincideix amb el registre: {{fields}}. Les regles d'aprovació demanen que una persona revisi aquesta inscripció.",
                    differsFields_other:
                        "{{count}} dades no coincideixen amb el registre: {{fields}}. Les regles d'aprovació demanen que una persona revisi aquesta inscripció.",
                    difference:
                        "a {{field}}, la inscripció diu “{{enrollment}}” i el registre diu “{{registry}}”",
                    noVoter:
                        "Cap votant del registre tenia aquestes dades quan es va decidir aquesta inscripció.",
                    severalVoters:
                        "Més d'un votant del registre encaixa amb aquesta inscripció. Una persona tria el correcte.",
                    pending:
                        "Les regles d'aprovació demanen que una persona revisi aquesta inscripció.",
                    unknown: "Aquesta inscripció està a l'espera que una persona decideixi.",
                    approvedAuto:
                        "Les regles d'aprovació van aprovar aquesta inscripció automàticament. Es van superar totes les comprovacions que exigeixen.",
                    approvedBy: "{{name}} va aprovar aquesta inscripció el {{date}}.",
                    rejectedAuto:
                        "Les regles d'aprovació van rebutjar aquesta inscripció automàticament: {{reason}}.",
                    rejectedBy: "{{name}} va rebutjar aquesta inscripció el {{date}}: {{reason}}.",
                },
                registryHelp:
                    "Hem cercat votants amb les mateixes dades: {{fields}}. Trieu aquell a qui pertany aquesta inscripció.",
                registrySearching:
                    "Aquests són els votants del registre que coincideixen amb la vostra cerca. Trieu aquell a qui pertany aquesta inscripció.",
                registrySearch:
                    "No és a la llista? Cerqueu al registre per nom o correu electrònic",
                registryLoading: "S'està cercant al registre",
                registryError: "No s'ha pogut cercar al registre.",
                registryOutOfReach:
                    "Les vostres etiquetes de permís no arriben al Lloc d'aquesta inscripció, així que no se'n poden cercar els votants al registre.",
                noCandidates:
                    "Cap votant del registre coincideix. Proveu de cercar per nom o correu electrònic.",
                candidates: "Votants del registre",
                alreadyEnrolled: "Ja inscrit",
                bestMatch: "Millor coincidència",
                detailsMatch: "Coincideixen {{count}} de {{total}} dades",
                compareTitle: "Comparació amb {{name}} al registre",
                col: {
                    detail: "Dada",
                    enrollment: "A la inscripció",
                    registry: "Al registre",
                    result: "Resultat",
                },
                same: "Igual",
                differs: "Diferent",
                compareNote: "En els noms no es tenen en compte majúscules, accents ni guionets.",
                applicationId: "ID de la sol·licitud",
                supportReference: "Referència de suport",
                enrolledVoter: "Votant inscrit",
                openVoter: "Mostra aquest votant a la pestanya Votants",
                copy: "Copia",
                copied: "Copiat",
                approve: "Aprova la inscripció",
                approveDialog: {
                    title: "Voleu aprovar {{name}}?",
                    body: "Això vincula la inscripció amb el votant del registre que apareix a sota. S'avisa el votant per correu electrònic o SMS i podrà iniciar la sessió per votar quan s'obri la votació.",
                    checked: "Heu comprovat el document d'identitat del votant cara a cara.",
                    irreversible: "Això no es pot desfer.",
                    confirm: "Aprova",
                },
                reject: "Rebutja la inscripció",
            },
            idCheck: {
                title: "Comprovació del document",
                method: {
                    VERIFIED: "Document escanejat i verificat",
                    MANUAL_ENTRY: "Escrit a mà",
                    UNKNOWN: "No indicat",
                },
                verified: "El procés d'inscripció va verificar el document d'identitat del votant",
                typedByHand: "El votant va escriure les seves dades a mà",
                unknown: "El procés d'inscripció no va indicar com es va comprovar la identitat",
                faceToFaceTitle: "Comproveu-ne la identitat cara a cara abans d'aprovar",
                faceToFaceText:
                    "Reuniu-vos amb el votant en persona o per videotrucada i compareu el seu document d'identitat amb les dades d'aquesta pàgina.",
            },
            reject: {
                rejectReason: "Motiu del rebuig",
                message: "Missatge per al votant",
                messageRequired: "Escriviu un missatge per al votant quan el motiu sigui Altre.",
                reasons: {
                    "undefined": "-",
                    "insufficient-information": "Dades insuficients",
                    "no-matching-voter": "Votant no trobat",
                    "voter-already-approved": "Ja aprovat",
                    "EMAIL_IN_USE": "Correu usat per un altre votant",
                    "PHONE_IN_USE": "Telèfon usat per un altre votant",
                    "PASSPORT_IN_USE": "Passaport usat per un altre votant",
                    "other": "Altre",
                },
                hint: {
                    "insufficient-information": "Falten dades o no es poden llegir.",
                    "no-matching-voter": "La persona no és al registre de votants.",
                    "voter-already-approved": "Aquest votant ja està inscrit.",
                    "other": "Escriviu el vostre propi missatge.",
                },
                preview: {
                    "insufficient-information":
                        "No us hem pogut inscriure perquè falten algunes de les vostres dades o no es poden llegir. Torneu a inscriure-us amb les dades completes.",
                    "no-matching-voter":
                        "No hem trobat al registre cap votant que coincideixi amb les vostres dades. Reviseu les dades i torneu a inscriure-us, o poseu-vos en contacte amb la vostra oficina electoral.",
                    "voter-already-approved":
                        "Ja esteu inscrit. Podreu iniciar la sessió per votar quan s'obri la votació.",
                },
                previewTitle: "El votant veurà",
            },
            notifications: {
                approveError: "No s'ha pogut aprovar la inscripció",
                approveSuccess: "Inscripció de {{name}} aprovada. S'ha avisat el votant.",
                rejectError: "No s'ha pogut rebutjar la inscripció",
                rejectSuccess: "Inscripció de {{name}} rebutjada. S'ha avisat el votant.",
                VoterApprovedAlready: "Aquest votant ja està inscrit.",
            },
            export: {
                success: "L'exportació de sol·licituds s'ha completat amb èxit",
                error: "Error en exportar les sol·licituds",
            },
            matrix: {
                noVoterPolicy: {
                    title: "Quan cap votant del registre coincideix",
                    REJECT: "La inscripció es rebutja automàticament.",
                    PENDING_APPROVAL:
                        "La inscripció espera a Aprovacions que una persona decideixi, encara que les regles la rebutgin.",
                    unknown:
                        "Cap inscripció ha indicat encara la política d'aquest esdeveniment. La decideixen els paràmetres del flux d'inscripció.",
                    source: "Segons la darrera inscripció, {{date}}.",
                },
                button: "Matriu d'aprovació",
                title: "Matriu d'aprovació",
                back: "Aprovacions",
                subtitle:
                    "Les regles decideixen què passa amb cada inscripció. Decideix la primera regla que es compleix.",
                versionChip: "Versió {{version}}",
                savedBy: "Desada el {{date}} per {{user}}",
                builtIn: "Regles integrades, en ús fins que es desi una versió",
                unsaved: "Canvis sense desar",
                viewOnly: "Només lectura",
                readOnlyTitle: "Podeu veure les regles, però no canviar-les",
                readOnlyText:
                    "Demaneu a un administrador que tingui el permís approval-matrix-write que faci els canvis.",
                loadError: "No s'ha pogut carregar la matriu d'aprovació.",
                compared: "Què comparem",
                comparedHelp:
                    "Cada inscripció es compara amb el votant trobat al registre. En els noms no es tenen en compte majúscules, accents ni guionets.",
                addCompared: "Compara una altra dada",
                rules: "Regles",
                rulesHelp:
                    "Les regles es comproven des de dalt. Decideix la primera que es compleix; si no se'n compleix cap, s'aplica l'última regla.",
                when: "Quan",
                then: "Aleshores",
                otherwise: "Altrament",
                noneApply: "No s'aplica cap de les regles anteriors",
                andWord: "i",
                and: " i ",
                appliesToExample: "Decideix a la simulació",
                voterIsTold: "Al votant se li diu: “{{reason}}”.",
                sentence: "Quan {{when}}, {{outcome}}.",
                sentenceOtherwise: "Si no s'aplica cap de les regles anteriors, {{outcome}}.",
                sentenceEmpty: "Afegiu una condició per indicar quan s'aplica aquesta regla.",
                addRule: "Afegeix una regla",
                discard: "Descarta els canvis",
                actions: {
                    edit: "Edita la regla {{number}}",
                    editOtherwise: "Edita l'última regla",
                    moveUp: "Puja la regla {{number}}",
                    moveDown: "Baixa la regla {{number}}",
                    delete: "Elimina la regla {{number}}",
                },
                saveBar: {
                    title: "Teniu canvis sense desar",
                    fix_one: "Corregiu 1 regla abans de desar",
                    fix_other: "Corregiu {{count}} regles abans de desar",
                    more: "+{{count}} més",
                },
                test: "Prova un exemple",
                example: {
                    asRecorded: "tal com es va registrar en inscriure's",
                    asEdited: "al teu exemple",
                    policyOverride:
                        "Les regles la van rebutjar; la política d'aquest esdeveniment envia a una persona les inscripcions sense votant coincident.",
                    stateSample: "Inscripció de mostra",
                    sampleText:
                        "Un votant verificat del registre, encara no inscrit, amb totes les dades comparades iguals.",
                    stateCustom: "El vostre exemple",
                    customText: "Ha partit de la mostra.",
                    recorded: "Decisió registrada",
                    recordedRule: "Regla {{number}} de la versió {{version}} · {{decision}}.",
                    recordedLast: "Última regla de la versió {{version}} · {{decision}}.",
                    severalApproved: "Hi encaixaven diversos votants del registre.",
                    statusNow: "Ara el seu estat és {{status}}.",
                    noChanges: "Provar un exemple no canvia cap inscripció ni desa res.",
                    edit: "Edita l'exemple",
                    editing: "Editant l'exemple — encara no aplicat",
                    editingHelp:
                        "Els canvis només compten quan els apliqueu. Fins llavors la simulació fa servir l'exemple aplicat amb les regles de la pantalla.",
                    apply: "Aplica",
                    notRecorded: "No registrat",
                    noLongerOffered: "{{id}} (ja no s'ofereix)",
                    simulation: "Simulació actual",
                    rulesOnScreen: "Regles de la pantalla",
                    rulesUnsaved: "Regles de la pantalla, amb canvis sense desar",
                    goToRule: "Vés a la regla {{number}}",
                    goToLast: "Vés a l'última regla",
                    titleEnrollment: "Simulació de la inscripció de {{name}}",
                    titleUnnamed: "Simulació d'una inscripció",
                    back: "Torna a la inscripció",
                    backLabel: "Torna a la inscripció de {{name}}",
                    noChangesEnrollment:
                        "La simulació no canvia res d'aquesta inscripció ni desa res.",
                    unreadable:
                        "No es pot llegir la decisió registrada d'aquesta inscripció, per això la simulació fa servir la inscripció de mostra.",
                    stateRecorded: "Dades registrades · a la simulació",
                    stateChanged: "Altres dades · a la simulació",
                    stateUnreadable: "Inscripció de mostra — no són les seves dades registrades",
                    changedNote: "La inscripció conserva les seves dades registrades.",
                    editDetails: "Prova altres dades",
                    editingDetails: "Provant altres dades — encara no són a la simulació",
                    editingDetailsHelp:
                        "Aquestes dades no decideixen res fins que les apliqueu. Fins llavors la simulació fa servir les dades de dalt amb les regles de la pantalla.",
                    restore: "Omple amb les dades registrades",
                    resetSample: "Omple amb la mostra",
                    decides: "A la simulació, decideix la regla {{number}}.",
                    lastDecides: "A la simulació no encaixa cap regla: decideix l'última regla.",
                    evaluating: "Calculant quina regla decideix la simulació…",
                    stillApplied: "La regla destacada continua decidint la simulació.",
                    comparison: {
                        SAME: "La simulació actual dona la mateixa decisió que la registrada.",
                        DIFFERENT:
                            "La simulació actual dona una decisió diferent de la registrada.",
                        EDITED: "Aquestes no són les dades registrades, per això la simulació no es compara amb la decisió registrada.",
                        NOT_RECORDED:
                            "Una dada comparada no es va registrar, per això la simulació no es compara amb la decisió registrada.",
                        SEVERAL_VOTERS:
                            "Es van comparar diversos votants del registre, per això la simulació no es compara amb la decisió registrada.",
                        UNKNOWN_VOTERS:
                            "No es va registrar quants votants del registre es van comparar, per això la simulació no es compara amb la decisió registrada.",
                    },
                },
                testDetails: "Dades comparades",
                testError: "No s'ha pogut executar la simulació.",
                testInvalid: "Corregiu aquestes regles per executar la simulació:",
                ruleError: "Regla {{number}}: {{error}}",
                invariants: {
                    MANUAL_ENTRY_NOT_ACCEPTED:
                        "Una identitat escrita a mà mai s'aprova automàticament, de manera que això s'envia a una persona.",
                    ALREADY_ENROLLED_NOT_ACCEPTED:
                        "Un votant que ja està inscrit mai s'aprova de nou.",
                    NO_VOTER_NOT_ACCEPTED: "No s'aprova ningú sense un votant al registre.",
                    OTHERWISE_NOT_ACCEPTED: "L'última regla mai aprova.",
                },
                dialog: {
                    editTitle: "Edita la regla {{number}}",
                    newTitle: "Regla nova",
                    otherwiseTitle: "Edita l'última regla",
                    summary: "En resum",
                    whenHelp: "S'han de complir totes. Ometeu una condició quan no importi.",
                    otherwiseHelp: "Si no s'aplica cap de les regles anteriors",
                    addCondition: "Afegeix una condició",
                    remove: "Treu “{{condition}}”",
                    identity: "Comprovació d'identitat",
                    voterFound: "Votant al registre",
                    alreadyEnrolled: "Ja inscrit",
                    validId: "Tipus de document",
                    differing: "Dades que difereixen",
                    decision: "Decisió",
                    reason: "Què es diu al votant",
                    voterSees: "El votant veu",
                    apply: "Aplica",
                    close: "Tanca",
                    yes: "Sí",
                    no: "No",
                    notReported: "No indicat",
                },
                identity: {
                    VERIFIED: "Verificada amb document escanejat",
                    MANUAL_ENTRY: "Escrita a mà",
                },
                differing: {
                    none: "Cap",
                    exactly_1: "Exactament 1",
                    at_most_1: "Com a màxim 1",
                    exactly_2: "Exactament 2",
                    at_most_2: "Com a màxim 2",
                    at_least_3: "3 o més",
                },
                fieldMatch: {
                    MATCHES: "Igual",
                    DIFFERS: "Diferent",
                },
                decisions: {
                    ACCEPTED: "Aprova automàticament",
                    PENDING: "Envia a una persona",
                    REJECTED: "Rebutja",
                },
                outcomeShort: {
                    ACCEPTED: "aprovar automàticament",
                    PENDING: "enviar a una persona",
                    REJECTED: "rebutjar",
                },
                outcomeHelp: {
                    ACCEPTED: "El votant queda inscrit sense que ningú ho revisi.",
                    PENDING:
                        "Decideix un funcionari, i al votant se li diu que la seva inscripció està en revisió.",
                    REJECTED: "Al votant se li diu el motiu, i pot tornar a inscriure's.",
                },
                outcomeSentence: {
                    ACCEPTED: "s'aprova la inscripció automàticament",
                    PENDING: "s'envia la inscripció a una persona",
                    REJECTED: "es rebutja la inscripció",
                },
                reasons: {
                    NO_VOTER: "Votant no trobat",
                    ALREADY_APPROVED: "Ja aprovat",
                    INSUFFICIENT_INFORMATION: "Dades insuficients",
                    IDENTITY_NOT_VERIFIED: "Identitat no verificada",
                    DETAILS_DIFFER: "Dades que no coincideixen",
                    OTHER: "Altre",
                },
                voterText: {
                    NO_VOTER:
                        "No hem trobat al registre cap votant que coincideixi amb les vostres dades. Reviseu les dades i torneu a inscriure-us, o poseu-vos en contacte amb la vostra oficina electoral.",
                    ALREADY_APPROVED:
                        "Ja esteu inscrit. Podreu iniciar la sessió per votar quan s'obri la votació.",
                    INSUFFICIENT_INFORMATION:
                        "No us hem pogut inscriure perquè falten algunes de les vostres dades o no es poden llegir. Torneu a inscriure-us amb les dades completes.",
                    IDENTITY_NOT_VERIFIED:
                        "No hem pogut verificar la vostra identitat automàticament, de manera que un funcionari electoral revisarà la vostra inscripció.",
                    DETAILS_DIFFER:
                        "Algunes de les vostres dades no coincideixen amb el registre de votants, de manera que un funcionari electoral revisarà la vostra inscripció.",
                    OTHER: "Un funcionari electoral escriu aquest missatge quan decideix.",
                },
                conditions: {
                    any: "Encara no hi ha condicions",
                    identity: {
                        VERIFIED: "Identitat verificada amb document escanejat",
                        MANUAL_ENTRY: "Identitat escrita a mà",
                    },
                    voterFound: {
                        true: "Votant trobat al registre",
                        false: "Cap votant trobat al registre",
                    },
                    alreadyEnrolled: {
                        true: "Ja inscrit",
                        false: "Encara no inscrit",
                    },
                    validId: "Document: {{id}}",
                    differing: {
                        none: "Totes les dades coincideixen",
                        exactly_1: "Exactament 1 dada difereix",
                        at_most_1: "Com a màxim 1 dada difereix",
                        exactly_2: "Exactament 2 dades difereixen",
                        at_most_2: "Com a màxim 2 dades difereixen",
                        at_least_3: "3 o més dades difereixen",
                    },
                    field: {
                        MATCHES: "{{field}} coincideix",
                        DIFFERS: "{{field}} difereix",
                    },
                },
                errors: {
                    ACCEPTS_MANUAL_ENTRY:
                        "Les inscripcions amb la identitat escrita a mà no es poden aprovar automàticament.",
                    ACCEPTS_ALREADY_ENROLLED:
                        "Un votant que ja està inscrit no es pot aprovar de nou.",
                    ACCEPTS_WITHOUT_VOTER:
                        "No es pot aprovar una inscripció sense un votant al registre.",
                    OTHERWISE_ACCEPTS:
                        "L'última regla pot enviar inscripcions a una persona o rebutjar-les, però no aprovar-les.",
                    MISSING_REASON: "Trieu què es diu al votant.",
                    UNEXPECTED_REASON: "Una aprovació no té motiu.",
                    REASON_NEEDS_REVIEW:
                        "Aquest motiu indica al votant que un funcionari electoral revisarà la inscripció, per tant la regla només pot enviar-la a una persona.",
                    NO_COMPARED_FIELDS: "Trieu almenys una dada per comparar amb el registre.",
                    DUPLICATE_COMPARED_FIELD: "Hi ha una dada comparada repetida.",
                    UNKNOWN_FIELD: "Una regla fa servir una dada que no es compara.",
                    NO_CONDITIONS:
                        "Afegiu almenys una condició. Només l'última regla s'aplica a tota la resta.",
                },
                change: {
                    added: "Regla {{number}} afegida",
                    decision: "Regla {{number}}: {{from}} → {{to}}",
                    edited: "Regla {{number}} modificada",
                    removed: "S'ha eliminat una regla ({{text}})",
                    moved: "S'han reordenat les regles",
                    otherwise: "L'última regla ha canviat",
                    compared: "Les dades comparades han canviat",
                },
                save: {
                    button: "Desa com a versió {{version}}",
                    title: "Voleu desar com a versió {{version}}?",
                    body: "A partir d'ara, les noves inscripcions es decideixen amb aquestes regles. Les inscripcions ja decidides conserven la seva decisió.",
                    changes: "Què ha canviat",
                    log: "La nova versió queda anotada a la bitàcola electoral.",
                    confirm: "Desa la versió {{version}}",
                    success: "Desada com a versió {{version}}",
                    error: "No s'ha pogut desar la matriu d'aprovació",
                },
            },
        },
        monitoring: {
            configuredDashboards: "Taulers configurables",
            modeChangeError: "No s’ha pogut canviar el mode del tauler. Torneu-ho a provar.",
            title: "Monitoratge",
            loading: "Carregant el monitoratge",
            unavailableAlert:
                "No s'han pogut carregar els taulers de monitoratge, així que es mostra el tauler estàndard.",
            noDashboards: "Aquest esdeveniment no té taulers de monitoratge.",
            dashboardFailed: "No s'ha pogut carregar el tauler de monitoratge.",
            dashboardInvalid: "Aquest tauler no es pot mostrar: {{problem}}",
            retry: "Torna-ho a provar",
            errors: {
                busy: "El servidor està ocupat. Es tornarà a provar d'aquí a uns segons.",
                forbiddenScope: "No podeu veure aquesta regió, Post o país. Trieu-ne un altre.",
                snapshotPruned:
                    "L'actualització mostrada ja no es conserva. El tauler mostra ara l'última actualització: torneu a exportar per fer-la servir.",
                checksUnavailable:
                    "El servei de gràfics no està disponible ara. Torneu-ho a provar més tard.",
                lockedDown:
                    "L'esdeveniment electoral està bloquejat, així que això no es pot canviar.",
                notFound:
                    "Aquest tauler o giny ja no està configurat. Torneu a carregar la pàgina.",
                badRequest:
                    "No s'ha acceptat la sol·licitud. Torneu a carregar la pàgina i torneu-ho a provar.",
                conflict:
                    "Una altra persona ha desat un canvi abans. Torneu a carregar i torneu-ho a provar.",
                invalid: "Alguns valors de l'exportació no s'accepten.",
                unknown: "Alguna cosa ha fallat. Torneu-ho a provar més tard.",
            },
            header: {
                dashboard: "Tauler",
                updated: "Actualitzat {{time}} ({{timeZone}})",
                notUpdated: "Encara sense recompte",
                refresh: "cada {{seconds}} s",
                export: "Exportar",
                helpdesk: "Incidències de suport",
                editDashboard: "Editar el tauler",
                preset: "Valor predefinit de taulers",
                reload: "Cerca xifres noves",
            },
            footer: {
                dataThrough: "Dades fins a {{time}} ({{timeZone}})",
            },
            selectors: {
                region: "Regió",
                post: "Lloc",
                country: "País",
                allRegions: "Totes les regions",
                allPosts: "Tots els llocs",
                allAuthorizedPosts: "Tots els llocs autoritzats",
                allCountries: "Tots els països",
                authorizedOnly: "{{all}} (autoritzats)",
            },
            widget: {
                menu: "Accions de {{widget}}",
                configure: "Configurar el giny",
                viewData: "Veure les dades",
                export: "Exportar",
                duplicate: "Duplicar",
                loading: "Carregant {{widget}}",
                missing: "El tauler anomena un giny que no existeix: {{id}}",
                updating: "S'està actualitzant {{widget}}",
                updatingNote: "S'està actualitzant: el gràfic mostrat és l'anterior.",
            },
            frame: {
                title: "Gràfic de {{widget}}",
            },
            sources: {
                voter_turnout: "Participació",
                test_voting: "Votació de prova",
                enrollment_decisions: "Decisions d'inscripció",
                voting_credentials: "Credencials de vot",
                poll_status: "Estat de la votació",
                final_testing_lockdown: "Proves finals i bloqueig",
                counting_transmission: "Recompte i transmissió",
                voting_enrollment_activity: "Activitat de vot i inscripció",
                access_security: "Accés i seguretat",
                attack_detections: "Detecció d'atacs",
                helpdesk: "Suport",
            },
            reasons: {
                CREDENTIAL_ISSUED_EVENT: "encara no es registra l'emissió de credencials",
                ATTACK_DETECTION_FEED: "no hi ha cap font de detecció d'atacs connectada",
                HELPDESK_INTEGRATION: "no hi ha cap sistema de suport connectat",
            },
            notices: {
                UNREGISTERED_ATTEMPTS_AT_EVENT_SCOPE_ONLY:
                    "Els intents amb noms d'usuari no registrats no pertanyen a cap lloc, de manera que només es compten per a tot l'esdeveniment.",
                VOTING_ACTIVITY_UNAVAILABLE_FOR_COUNTRY:
                    englishTranslation.translations.monitoring.notices
                        .VOTING_ACTIVITY_UNAVAILABLE_FOR_COUNTRY,
                VOTING_ACTIVITY_UNAVAILABLE_FOR_REGION:
                    englishTranslation.translations.monitoring.notices
                        .VOTING_ACTIVITY_UNAVAILABLE_FOR_REGION,
                UNREGISTERED_ATTEMPTS_EXCLUDED:
                    "Aquestes xifres no inclouen els intents amb noms d'usuari no registrats; es compten per a tot l'esdeveniment.",
                CREDENTIALS_ISSUED_WHEN_PASSWORD_SET:
                    "Les credencials compten com a emeses quan s'estableix la contrasenya del votant, fins que la plataforma en registri l'emissió.",
                CONFIG_NEWER_THAN_SNAPSHOT:
                    "Dibuixat amb la configuració més recent; les xifres es compten amb ella a la propera passada.",
                CONFIG_AT_SNAPSHOT_UNAVAILABLE:
                    "Dibuixat amb la configuració actual: la configuració amb què es van comptar les xifres ja no es conserva.",
                DETECTIONS_BY_SIGN_IN_RULES:
                    "Xifres provisionals: les deteccions es compten a partir dels esdeveniments d'inici de sessió amb les regles pròpies de Step fins que es connecti una font de detecció d'atacs.",
                ISSUES_RECORDED_IN_STEP:
                    "Xifres provisionals: incidències registrades a Step fins que es connecti un sistema de suport.",
            },
            noticeOwners: {
                DETECTIONS_BY_SIGN_IN_RULES:
                    "Xifres provisionals: les deteccions es compten a partir dels esdeveniments d'inici de sessió amb les regles pròpies de Step fins que es connecti la font de detecció d'atacs de {{owner}}.",
            },
            unavailable: {
                notConnected: "No connectat · {{reason}}",
                notConnectedHelp: "No es mostra res fins que ho estigui.",
                unknownReason: "font de dades no disponible",
                noSnapshot: "Encara sense recompte",
                noSnapshotHelp: "El primer recompte no ha acabat. Aquest giny s'actualitza sol.",
                scopePending: "Comptant aquesta selecció",
                scopePendingHelp:
                    "Aquesta selecció es compta en la passada següent, en aproximadament un minut.",
                settingsPending: "Comptant amb la nova configuració…",
                settingsPendingHelp:
                    "Les xifres es tornen a comptar amb la configuració desada, en un minut aproximadament.",
                renderFailed: "No s'ha pogut dibuixar el gràfic",
                renderFailedHelp: "En el seu lloc es mostren les xifres.",
                invalid: "Aquest giny no es pot mostrar",
                invalidHelp: "La seva configuració té un problema.",
                requestFailed: "No s'ha pogut carregar aquest giny",
                requestFailedHelp: "Es torna a provar quan el tauler s'actualitza.",
            },
            dataTable: {
                title: "{{widget}} · dades",
                close: "Tancar",
                empty: "Sense files",
                rowsPerPage: "Files per pàgina:",
                shownRows: "{{from}}–{{to}} de {{total}}",
                firstPage: "Primera pàgina",
                previousPage: "Pàgina anterior",
                nextPage: "Pàgina següent",
                lastPage: "Última pàgina",
            },
            columns: {
                numerator: "Numerador",
                denominator: "Denominador",
                pct: "Percentatge",
                pct_label: "Percentatge mostrat",
                group: "Grup",
                group_key: "Clau del grup",
                post: "Lloc",
                post_id: "ID del lloc",
                region: "Regió",
                country: "País",
                reason: "Motiu",
                category: "Categoria",
                state: "Estat",
                state_label: "Estat mostrat",
                bucket_start: "Inici del període",
                bucket_label: "Període",
                bucket_utc: "Inici del període (UTC)",
                measure: "Mesura",
                label: "Etiqueta",
                value: "Valor",
            },
            measures: {
                registered: "Registrats",
                pre_enrolled: "Preinscrits",
                credentials_issued: "Credencials emeses",
                test_voted: "Vots de prova",
                voted: "Han votat",
                voted_pre_enrolled: "Preinscrits que han votat",
                applications: "Sol·licituds",
                pending: "Pendents",
                approved: "Aprovades",
                disapproved: "Rebutjades",
                posts: "Llocs",
                initialized: "Inicialitzats",
                opened: "Oberts",
                paused: "En pausa",
                closed: "Tancats",
                tested: "Provats",
                locked_down: "Bloquejats",
                tallied: "Escrutats",
                transmitted: "Transmesos",
                transmission_failed: "Transmissió fallida",
                logins: "Inicis de sessió",
                login_failures: "Inicis de sessió fallits",
                login_failures_valid_user: "Fallits, usuari vàlid",
                login_failures_unregistered: "Fallits, usuari no registrat",
                password_resets: "Restabliments de contrasenya",
                password_reset_requests: "Sol·licituds de restabliment de contrasenya",
                detections: "Deteccions",
                issues: "Incidències",
                pending_issues: "Incidències pendents",
            },
            export: {
                title: "Exportar dades de monitoratge",
                format: "Format",
                csv: "CSV",
                sql: "SQL",
                from: "Des de",
                to: "Fins a",
                timeZoneHelp:
                    "Les hores són en {{timeZone}}. Els totals, els estats i els grups són els de l'actualització mostrada; només les files de les sèries d'activitat es limiten a l'interval, des de l'hora d'inici fins a l'hora de fi, sense incloure-la.",
                cancel: "Cancel·lar",
                export: "Exportar",
                invalidRange: "La fi ha de ser posterior a l'inici.",
                problems: {
                    unknownSelector:
                        "{{widget}} ja no té l'opció «{{selector}}». Torneu a carregar el tauler i exporteu de nou.",
                    unknownOption:
                        "El valor triat per a «{{selector}}» a {{widget}} ja no s'ofereix. Torneu-lo a triar i exporteu.",
                },
            },
            helpdesk: {
                title: "Incidències de suport",
                close: "Tancar",
                saved: "Desat. Les xifres del tauler s'actualitzen en el recompte següent, en un màxim de {{seconds}} segons.",
                timeZone: "Les hores són en {{timeZone}}.",
                invalid: "Alguns valors de la incidència no s'accepten.",
                log: {
                    title: "Registrar incidència",
                    post: "Lloc",
                    region: "Regió",
                    none: "Sense especificar",
                    category: "Categoria",
                    categoryHelp: "Obligatòria, com a màxim {{max}} caràcters.",
                    reference: "Referència",
                    referenceHelp:
                        "La referència de la incidència en un sistema de suport, si en té.",
                    status: "Estat",
                    submit: "Registrar incidència",
                },
                list: {
                    title: "Incidències",
                    filter: "Mostrar",
                    ALL: "Totes",
                    PENDING: "Pendents",
                    RESOLVED: "Resoltes",
                    empty: "No hi ha incidències per mostrar.",
                    loading: "S'estan carregant les incidències",
                    failed: "No s'han pogut carregar les incidències.",
                },
                columns: {
                    reference: "Referència",
                    post: "Lloc",
                    region: "Regió",
                    category: "Categoria",
                    status: "Estat",
                    reported: "Notificada",
                    resolved: "Resolta",
                    actions: "Accions",
                },
                status: {
                    OPEN: "Oberta",
                    IN_PROGRESS: "En curs",
                    RESOLVED: "Resolta",
                },
                actions: {
                    markInProgress: "Marcar en curs",
                    markResolved: "Marcar com a resolta",
                    reopen: "Reobrir",
                },
            },
            editor: {
                scopeSelector: {
                    region: "Regió",
                    post: "Lloc",
                    country: "País",
                },
                sources: {
                    voter_turnout: "Participació de votants",
                    test_voting: "Votació de prova",
                    enrollment_decisions: "Decisions d'inscripció",
                    voting_credentials: "Credencials de votació",
                    poll_status: "Estat de la mesa",
                    final_testing_lockdown: "Proves finals i bloqueig",
                    counting_transmission: "Recompte i transmissió",
                    voting_enrollment_activity: "Activitat de votació i inscripció",
                    access_security: "Accés i seguretat",
                    attack_detections: "Deteccions d'atacs",
                    helpdesk: "Assistència tècnica",
                },
                templates: {
                    summary: "Resum",
                    by_group: "Per grup",
                    by_post: "Per lloc",
                    timeseries: "Al llarg del temps",
                    by_measure: "Per mesura",
                },
                yaml: {
                    label: "YAML",
                    readOnly:
                        "El YAML té un error de sintaxi. Corregiu-lo a la pestanya YAML per tornar a usar els formularis.",
                },
                diagnostics: {
                    title: "Comprovacions",
                    none: "No s'ha trobat cap problema",
                    localUnavailable:
                        "Les comprovacions al navegador no estan disponibles; els problemes apareixen després de la vista prèvia o de Valida.",
                    line: "Línia {{line}}",
                    engineCode: "dbt Charts {{code}}",
                    severity: {
                        ERROR: "Error",
                        WARNING: "Advertència",
                    },
                    origin: {
                        SYNTAX: "Sintaxi YAML",
                        LOCAL: "Comprovació del navegador",
                        SERVER: "Comprovació del servidor",
                    },
                },
                footer: {
                    preview: "Vista prèvia",
                    valid: "Vàlid",
                    errors_one: "{{count}} error",
                    errors_other: "{{count}} errors",
                    noWarnings: "sense advertències de gràfics",
                    warnings_one: "{{count}} advertència de gràfic",
                    warnings_other: "{{count}} advertències de gràfics",
                    rendering: "Generant…",
                    previewFailed: "ha fallat la vista prèvia",
                    renderedIn: "generat en {{ms}} ms",
                    revision: "Revisió {{revision}}",
                    savedBy: "desat {{date}} per {{user}}",
                    unknownUser: "un administrador",
                    notSaved: "encara sense desar",
                    unsaved: "canvis sense desar",
                    cancel: "Cancel·la",
                    validate: "Valida",
                },
                preview: {
                    title: "Vista prèvia",
                    empty: "La vista prèvia apareix quan el YAML és vàlid.",
                    failed: "No s'ha pogut generar la vista prèvia: {{reason}}",
                    notConnectedTail: "No es mostra res fins que ho estigui.",
                    queryResult: "Resultat de la consulta · primeres files",
                    noRows: "La consulta no ha retornat cap fila.",
                    state: {
                        RENDERED: "Generat",
                        NOT_CONNECTED: "No connectat",
                        NO_SNAPSHOT: "Encara sense dades",
                        SCOPE_PENDING: "S'està comptant aquest àmbit",
                        RENDER_FAILED: "No s'ha pogut dibuixar el gràfic",
                        INVALID: "La configuració no és vàlida",
                    },
                },
                configureWidget: {
                    title: "Configura el widget",
                    tabs: {
                        dataQuery: "Dades i consulta",
                        selectors: "Selectors",
                        yaml: "YAML",
                        preview: "Previsualització",
                    },
                    save: "Desa el widget",
                    loading: "Carregant el widget…",
                    loadFailed: "No s'ha pogut carregar el widget: {{reason}}",
                    saved: "Widget desat com a revisió {{revision}}",
                    refused: "No s'ha desat el widget: corregiu els problemes indicats.",
                    validated: "El widget és vàlid.",
                    invalid: "El widget té problemes: consulteu les comprovacions.",
                    requestFailed: "La sol·licitud ha fallat: {{reason}}",
                    discardTitle: "Voleu descartar els canvis?",
                    discardBody: "Els canvis en aquest widget no s'han desat.",
                    discard: "Descarta",
                    keepEditing: "Continua editant",
                },
                dataQuery: {
                    title: "Títol",
                    source: "Font de dades",
                    template: "Consulta",
                    measures: "Mesures",
                    ratio: "Numerador / denominador",
                    numerator: "Numerador",
                    denominator: "Denominador",
                    groupBy: "Agrupa per",
                    sort: "Ordena",
                    sortOrder: "Ordre",
                    templateOrder: "L'ordre propi de la consulta",
                    sortBy: {
                        label: "Etiqueta",
                        value: "Valor",
                        ratio: "Proporció",
                    },
                    order: {
                        asc: "Ascendent",
                        desc: "Descendent",
                    },
                    limit: "Files",
                    noLimit: "Totes",
                    none: "Cap",
                    fromSelector: "Des del selector: {{name}}",
                    follow: "Segueix els selectors del tauler",
                    followHelp: "Un selector sense marcar no limita aquest widget.",
                    manyQueries:
                        "Aquest widget té diverses consultes; editeu-les a la pestanya YAML.",
                    notConnected: "No connectat · {{reason}}",
                    sourceHelp: {
                        DISTINCT_VOTERS:
                            "Compta votants diferents; les regles de recompte les fixa la font de dades.",
                        DISTINCT_PRE_ENROLLED_VOTERS:
                            "Compta votants preinscrits diferents; les regles de recompte les fixa la font de dades.",
                        LATEST_DECISION_PER_VOTER:
                            "Compta l'última decisió per votant; les regles de recompte les fixa la font de dades.",
                        APPROVED_VOTERS:
                            "Compta votants aprovats; les regles de recompte les fixa la font de dades.",
                        POSTS_IN_SCOPE:
                            "Compta els llocs de l'àmbit; les regles de recompte les fixa la font de dades.",
                        FIRST_EVENT_PER_VOTER:
                            "Compta el primer vot o aprovació vàlid de cada votant; les regles de recompte les fixa la font de dades.",
                        ATTEMPTS:
                            "Compta intents, no persones; les regles de recompte les fixa la font de dades.",
                        DETECTIONS:
                            "Compta deteccions; les regles de recompte les fixa la font de dades.",
                        REPORTED_ISSUES:
                            "Compta incidències notificades; les regles de recompte les fixa la font de dades.",
                        default: "Les regles de recompte les fixa la font de dades.",
                    },
                },
                selectors: {
                    help: "Els selectors apareixen a la capçalera del widget. Els seus valors alimenten la consulta; els selectors del tauler (Regió, Lloc, País) s'apliquen a tots els widgets.",
                    name: "Nom",
                    label: "Etiqueta",
                    control: "Control",
                    controls: {
                        dropdown: "Llista desplegable",
                        toggle: "Interruptor",
                    },
                    default: "Per defecte",
                    optionValue: "Valor",
                    optionLabel: "Etiqueta de l'opció",
                    addOption: "Afegeix una opció",
                    addSelector: "Afegeix un selector",
                    removeOption: "Elimina l'opció {{option}}",
                    removeSelector: "Elimina el selector {{name}}",
                    moveUp: "Puja {{name}}",
                    moveDown: "Baixa {{name}}",
                    dynamic: "Les opcions provenen de les dades ({{source}}).",
                    none: "Aquest widget no té selectors.",
                    newLabel: "Selector nou",
                    newOption: "Opció nova",
                    shownWhen: "Es mostra quan {{selector}} és {{values}}",
                },
                conflict: {
                    title: "Algú ha desat primer",
                    body: "{{user}} ha desat la revisió {{revision}} ({{date}}) mentre editàveu.",
                    bodyShort: "S'ha desat la revisió {{revision}} mentre editàveu.",
                    saved: "Revisió desada",
                    mine: "Els meus canvis",
                    reload: "Torna a carregar",
                    copy: "Copia el meu YAML",
                    copied: "El vostre YAML és al porta-retalls.",
                    copyFailed:
                        "El porta-retalls no està disponible; seleccioneu el YAML i copieu-lo a mà.",
                    keepEditing: "Continua editant",
                    removed:
                        "El document s'ha eliminat mentre editàveu. Continueu editant per tornar-lo a desar.",
                },
                dashboard: {
                    editing: "Editant el tauler",
                    title: "Títol",
                    selectors: "Selectors del tauler",
                    theme: "Tema",
                    editTheme: "Edita el tema",
                    addWidget: "Afegeix un widget",
                    cancel: "Cancel·la",
                    save: "Desa el tauler",
                    width: "Amplada",
                    widthValue: "{{n}} de 12",
                    moveUp: "Puja",
                    moveDown: "Baixa",
                    remove: "Elimina",
                    duplicate: "Duplica",
                    configure: "Configura el widget",
                    empty: "Aquest tauler encara no té widgets.",
                    saved: "Tauler desat com a revisió {{revision}}",
                    refused: "No s'ha desat el tauler: corregiu els problemes indicats.",
                    requestFailed: "La sol·licitud ha fallat: {{reason}}",
                    dragHandle: "Arrossegueu per reordenar {{title}}",
                    widgets: "Widgets",
                    duplicated: "Duplicat com a {{id}}",
                    resetToPreset: "Restableix al valor predefinit",
                    actions: "Accions de {{title}}",
                    discardBody: "Els teus canvis en aquest tauler no s'han desat.",
                    duplicateInvalid: "La còpia no s'ha desat: {{problem}}",
                    layoutMalformed:
                        "Alguns elements del disseny no són un widget amb una amplada. Corregeix-los a la pestanya YAML per reordenar els widgets.",
                },
                catalog: {
                    title: "Afegeix un widget",
                    search: "Cerca widgets, fonts de dades o requisits",
                    add: "Afegeix",
                    empty: "Cap widget coincideix.",
                    onDashboard: "En aquest tauler",
                    close: "Tanca",
                },
                theme: {
                    title: "Tema del tauler",
                    subtitle: "estil de dbt Charts aplicat a tots els widgets d'aquest tauler",
                    appliesTo_one: "s'aplica a {{count}} widget",
                    appliesTo_other: "s'aplica a {{count}} widgets",
                    apply: "Aplica el tema",
                    saved: "Tema desat com a revisió {{revision}}",
                    discardBody: "Els canvis en aquest tema no s'han desat.",
                },
                reset: {
                    title: "Restableix al valor predefinit",
                    body: "Tots els taulers, widgets i temes d'aquest esdeveniment se substitueixen pels del valor predefinit. La configuració actual es conserva a l'historial.",
                    preset: "Valor predefinit",
                    confirm: "Restableix",
                    cancel: "Cancel·la",
                    done: "L'esdeveniment ara usa {{title}}.",
                    failed: "El restabliment ha fallat: {{reason}}",
                    noPresets: "No hi ha valors predefinits disponibles.",
                    loading: "Carregant els valors predefinits…",
                },
                lockedDown:
                    "L'esdeveniment està bloquejat; la seva configuració de monitoratge no es pot canviar.",
                document: {
                    loadFailed: "No s'ha pogut carregar el document: {{reason}}",
                    refused: "No s'ha desat: corregeix els problemes indicats.",
                    validated: "El document és vàlid.",
                    invalid: "El document té problemes: consulta les comprovacions.",
                    requestFailed: "La sol·licitud ha fallat: {{reason}}",
                    savedWithWarnings_one: "{{count}} avís: consulta les comprovacions.",
                    savedWithWarnings_other: "{{count}} avisos: consulta les comprovacions.",
                },
                errors: {
                    checksUnavailable:
                        "El motor de gràfics no ha pogut comprovar el canvi, així que no s'ha desat. Torna-ho a provar d'aquí a un moment.",
                    busy: "S'estan desant altres canvis d'aquest esdeveniment. Torna-ho a provar d'aquí a un moment.",
                    lockedDown:
                        "L'esdeveniment està bloquejat; la seva configuració de monitoratge no pot canviar.",
                    forbiddenScope: "No pots veure xifres de la regió, el lloc o el país triats.",
                    badRequest:
                        "L'editor ha enviat una sol·licitud que el servidor no ha pogut llegir. Recarregueu la pàgina i torneu-ho a provar.",
                },
                duplicate: {
                    copyTitle: "{{title}} (còpia)",
                    done: "S'ha afegit {{id}}, una còpia del widget, al tauler.",
                    failed: "No s'ha pogut duplicar el widget: {{reason}}",
                    notPlaced:
                        "La còpia {{id}} s'ha desat, però el tauler no l'ha inclosa ({{reason}}). Afegiu-la amb Edita el tauler.",
                },
            },
        },
        monitoringDashboardScreen: {
            voters: {
                title: "Votants",
                enrolledOverseasVoters: "Votants Inscrits a l'Estranger",
                approvalStatus: "Estat d'Aprovació: Votants Aprovats/Desaprovarats",
                manuallyApproval: "Votants Aprovats/Desaprovarats Manualment",
                automaticallyApproval: "Votants Aprovats/Desaprovarats Automàticament",
                authenticatedVoters: "Votants Autenticats",
                invalidUserErrors: "Errors d'Usuari Invàlid:",
                invalidPasswordErrors: "Errors de Contrasenya Invàlida:",
            },
            polls: {
                title: "Enquestes",
                initializedSystems: "Publicacions amb Sistemes Inicialitzats",
                votingOpened: "Publicacions amb Votació Oberta",
                votingClosed: "Publicacions amb Votació Tancada",
                votingStarted: "Publicacions amb Votació Iniciada",
                voterTurnout: "Participació dels Votants",
            },
            tally: {
                title: "Compte",
                activeVotesCounting: "Publicacions amb Comptatge de Vots Actiu",
                generatedERs: "Publicacions amb ERs Generats",
                transmittedResults: "Publicacions amb Resultats Transmesos",
            },
            testing: {
                title: "Proves",
                testElectionVoterCount: "Comptatge de Votants a l'Elecció de Prova",
            },
        },
        certificateAuthorities: {
            title: "Certificats",
            subtitle:
                "Autoritats de certificació (CA) de confiança per a aquest esdeveniment electoral. Les CA importades s'utilitzen per validar els certificats dels votants.",
            importButton: "Importar certificats",
            type: {
                root: "Arrel",
                intermediate: "Intermedi",
            },
            expiry: {
                expired: "Caducat",
                expiringSoon: "Pròxim a caducar",
                valid: "Vàlid",
            },
            columns: {
                commonName: "Nom comú",
                type: "Tipus",
                issuerCn: "CN de l'emissor",
                notBefore: "Vàlid des de",
                notAfter: "Caduca",
                fingerprint: "Empremta SHA256",
            },
            importDialog: {
                title: "Importar autoritats de certificació",
                subtitle: "Importar un o més certificats CA des d'un fitxer PEM",
                description:
                    "Seleccioneu un fitxer PEM que contingui un o més certificats. S'admeten paquets — cada certificat s'importa individualment.",
                selectFile: "Seleccionar fitxer PEM",
                fileLoaded: "Fitxer carregat ({{bytes}} bytes)",
                importButton: "Importar",
            },
            notify: {
                importSuccess: "S'han importat {{inserted}} certificat(s).",
                importSkipped: "{{count}} omès(os) (ja presents).",
                importErrors: "Problemes en la importació: {{errors}}",
                importError: "Error en la importació: {{error}}",
                deleteSuccess: "Certificat eliminat.",
                deleteError: "Error en eliminar el certificat.",
                exportSuccess: "Certificat(s) exportat(s) correctament.",
                exportError: "Error en exportar els certificats.",
            },
            exportDialog: {
                title: "Exportar autoritats de certificació",
                description: "Esteu a punt d'exportar {{amount}} certificat(s).",
                all: "tots",
            },
            deleteDialog: {
                description: "Esteu segur que voleu suprimir {{count}} certificat(s)?",
            },
            emptyHeader:
                "No s'han importat autoritats de certificació per a aquest esdeveniment electoral.",
            fileReadError: "Error en llegir el fitxer.",
            viewDialog: {
                title: "Detalls de l'autoritat de certificació",
                subject: "Assumpte",
                issuer: "Emissor",
                serialNumber: "Número de sèrie",
                pemContent: "Contingut PEM",
            },
            confirmDelete: "Eliminar autoritat de certificació",
            confirmDeleteDescription:
                'Esteu segurs que voleu eliminar el certificat "{{name}}" (empremta: {{fingerprint}})?',
        },
        signing: {
            localSetup: {
                continue: "Continua iniciant la sessió",
                register: "Registra la meva clau de signatura",
                phase: {
                    "setup-available":
                        "Configura la clau de signatura d’aquest lloc. Primer verifica el segon factor.",
                    "waiting-for-setup-gold":
                        "Continua iniciant la sessió per verificar la teva identitat en aquesta configuració.",
                    "setup-confirmation-required":
                        "Identitat verificada. Selecciona Registra la meva clau de signatura per crear la clau d’aquest lloc.",
                    "setup-retry-available":
                        "El dispositiu encara no ha recollit aquesta sol·licitud. Pots tornar a enviar la mateixa sol·licitud.",
                    "setup-pending":
                        "La configuració està pendent. Cal una clau de signatura i un certificat de personal registrat abans de poder aprovar.",
                    "setup-recovery-required":
                        "Un administrador ha de revisar aquesta configuració. No s’ha registrat cap aprovació.",
                },
            },
            serverHeld: englishTranslation.translations.signing.serverHeld,
            operational: englishTranslation.translations.signing.operational,
            terms: {
                post: "Lloc",
                posts: "Llocs",
            },
            tab: {
                title: "Signatures",
                intro: "Les accions protegides només s'executen quan prou persones autoritzades les signen amb els seus certificats digitals. Cada signatura es comprova amb els emissors de confiança i queda anotada al registre.",
                hsmIntro:
                    "Les persones autoritzades aproven les accions protegides. Cada aprovació es registra al registre electoral.",
                protectedActions: "Accions protegides",
                certificates: "Certificats",
                requests: "Sol·licituds",
            },
            loadError:
                "No s'ha pogut carregar la configuració de signatures. Recarregueu la pàgina per tornar-ho a provar.",
            errors: {
                automatedCeremonies:
                    "Aquest esdeveniment utilitza cerimònies de claus automàtiques. Els custodis no duen a terme aquests passos, per tant no es poden exigir les seves signatures. Per exigir les signatures dels custodis, utilitza cerimònies de claus manuals.",
                forbidden: "No teniu permís per fer aquest canvi.",
                invalid:
                    "El servidor ha rebutjat aquests valors. Reviseu-los i torneu-ho a provar.",
                conflict:
                    "Una altra persona ho ha canviat mentrestant. Recarregueu la pàgina i torneu-ho a provar.",
                lockedDown:
                    "L'esdeveniment electoral està bloquejat: les regles de signatura només canvien mitjançant una nova versió de configuració.",
                notFound: "Ja no existeix. Recarregueu la pàgina.",
            },
            readOnly: {
                chip: "Només lectura",
                rules: "Només lectura. Per canviar les regles de signatura cal el permís «Signatures: editar accions protegides».",
                whoCanSign:
                    "Rols amb el permís «Signar: {{action}}» a Usuaris i Rols. Per canviar-los cal permís per editar rols.",
            },
            groups: {
                "voting": "Votació",
                "results-and-reports": "Resultats i informes",
                "enrollment": "Inscripció",
                "configuration-and-keys": "Configuració i claus",
            },
            actions: {
                "initialize-voting": {
                    label: "Inicialitzar la votació",
                    short: "Inicialització",
                    permissionName: "inicialitzar la votació",
                    object: "inicialització de la votació",
                    appliesTo: "Cada $t(signing.terms.post)",
                    description:
                        "S'inicia a Publicar. Inicialitza el $t(signing.terms.post) i genera el seu Informe d'Inicialització.",
                },
                "open-voting": {
                    label: "Obrir la votació",
                    short: "Obertura",
                    permissionName: "obrir la votació",
                    object: "obertura de la votació",
                    appliesTo: "Cada $t(signing.terms.post)",
                    description:
                        "S'inicia a Publicar amb Començar el període de votació. Obre la votació al $t(signing.terms.post); iniciada per a tot l'esdeveniment electoral, obre l'esdeveniment i els $t(signing.terms.posts) que llista la seva sol·licitud.",
                },
                "close-voting": {
                    label: "Tancar la votació",
                    short: "Tancament",
                    permissionName: "tancar la votació",
                    object: "tancament de la votació",
                    appliesTo: "Cada $t(signing.terms.post)",
                    description:
                        "S'inicia a Publicar amb Detenir el període de votació. Tanca la votació al $t(signing.terms.post); les signatures de tancament es conserven a la seva acta.",
                    descriptionSealed:
                        "S'inicia a Publicar amb Detenir el període de votació. Tanca la votació al $t(signing.terms.post). Quan tots els canals estan tancats, les seves urnes se segellen, després del període de gràcia si n'hi ha: no es pot afegir, canviar ni esborrar cap papereta, i la votació no pot tornar a començar. Les signatures de tancament es conserven a la seva acta.",
                },
                "generate-election-returns": {
                    label: "Generar actes electorals",
                    short: "Actes electorals",
                    permissionName: "generar actes electorals",
                    object: "actes electorals",
                    appliesTo: "Cada $t(signing.terms.post) i país",
                    description:
                        "L'inicia el recompte, una sol·licitud per $t(signing.terms.post) i país. Allibera les actes electorals signades per imprimir-les i transmetre-les.",
                },
                "generate-reports": {
                    label: "Generar altres informes electorals",
                    short: "Informe",
                    permissionName: "generar altres informes electorals",
                    object: "informe",
                    appliesTo: "Cada $t(signing.terms.post)",
                    description:
                        "L'inicia el recompte per a l'Informe d'Inicialització i Informes per a l'informe de participació. Allibera l'informe signat.",
                },
                "generate-vvpat": {
                    label: "Generar el VVPAT",
                    short: "VVPAT",
                    permissionName: "generar el VVPAT",
                    object: "VVPAT",
                    appliesTo: "Cada esdeveniment electoral",
                    description:
                        "S'inicia a Resultats > Accions > Descarregar VVPAT. Genera el VVPAT (un comprovant en paper per papereta) per descarregar-lo.",
                },
                "transmit-results": {
                    label: "Transmetre resultats",
                    short: "Transmissió",
                    permissionName: "transmetre resultats",
                    object: "paquet de resultats",
                    appliesTo: "Cada $t(signing.terms.post) i país",
                    description:
                        "S'inicia a Recompte, Transmissió. Genera el paquet de resultats signat per als seus destins; les signatures completen la seva llista de signatures.",
                },
                "approve-voter": {
                    label: "Aprovar o rebutjar una sol·licitud d’inscripció",
                    short: "Aprovació d’inscripció",
                    permissionName: "aprovar una sol·licitud d’inscripció",
                    object: "aprovació d’inscripció",
                    appliesTo: "El $t(signing.terms.post) del votant",
                    description:
                        "A la pestanya Aprovacions, aprova la sol·licitud i emet les credencials del votant, o la rebutja i ho comunica al sol·licitant.",
                },
                "authorize-manual-verification": {
                    label: "Autoritzar la verificació manual de la identitat",
                    short: "Verificació manual de la identitat",
                    permissionName: "autoritzar la verificació manual de la identitat",
                    object: "verificació manual de la identitat",
                    appliesTo: "El $t(signing.terms.post) del votant",
                    description:
                        "A la llista de votants, permet emetre un document amb un enllaç de verificació. No aprova cap sol·licitud d’inscripció.",
                },
                "change-signing-rules": {
                    label: "Canviar la configuració de les accions protegides",
                    short: "Configuració de les accions protegides",
                    permissionName: "canviar la configuració de les accions protegides",
                    object: "canvi de configuració",
                    appliesTo: "L'esdeveniment electoral",
                    description:
                        "S'inicia a Signatures > Accions protegides. Aplica una vegada el canvi de regla signat; sempre necessita almenys una signatura.",
                },
                "approve-configuration": {
                    label: "Aprovar una versió de configuració",
                    short: "Versió de configuració",
                    permissionName: "aprovar una versió de configuració",
                    object: "versió de configuració",
                    appliesTo: "L'esdeveniment electoral",
                    description: "S'inicia a Publicar. Publica la versió de configuració.",
                },
                "publish-design": {
                    label: "Publica el disseny aprovat (no apte per votar)",
                    short: "Publicació del disseny",
                    permissionName: "publicar el disseny aprovat",
                    object: "publicació del disseny",
                    appliesTo: "L'esdeveniment electoral o un Lloc",
                    description:
                        "S'inicia a Publica abans de la cerimònia de claus. Registra el disseny aprovat; els votants no el poden rebre i no es pot emetre, obrir ni escrutar res fins que es publiqui amb claus verificades.",
                },
                "key-ceremony": {
                    label: "Confirmar un fragment de clau (cerimònia de claus)",
                    short: "Fragment de clau",
                    permissionName: "confirmar un fragment de clau",
                    object: "fragment de clau",
                    appliesTo: "Cada autoritat",
                    description:
                        "L'inicia cada autoritat a Claus. Anota la signatura de l'autoritat a la cerimònia i al tauler d'anuncis.",
                },
                "tally-key": {
                    label: "Aportar un fragment de clau (recompte)",
                    short: "Aportació de fragment de clau",
                    permissionName: "aportar un fragment de clau",
                    object: "aportació de fragment de clau",
                    appliesTo: "Cada autoritat",
                    description:
                        "L'inicia cada autoritat a Recompte. Anota l'aportació de l'autoritat.",
                },
            },
            protectedActions: {
                intro: "Cada signatura es fa amb el certificat digital del testimoni de seguretat del signant.",
                hsmIntro: "Consulta qui pot aprovar cada acció i quantes aprovacions calen.",
                columns: {
                    action: "Acció",
                    appliesTo: "S'aplica a",
                    whoCanSign: "Qui pot signar",
                    signaturesNeeded: "Signatures necessàries",
                    requestExpires: "Caducitat de la sol·licitud",
                    waiting: "En espera",
                },
                off: "Desactivada",
                eachTrustee: "Cada autoritat",
                footerVersion:
                    "Les regles de signatura formen part de la versió de configuració {{version}} d'aquest esdeveniment.",
                footerFirstVersion:
                    "Les regles de signatura passaran a formar part de la primera versió de configuració d'aquest esdeveniment quan es publiqui.",
                footerChanged: "Darrer canvi: {{date}}.",
                footerChangedBy: "Darrer canvi: {{date}}, per {{name}}.",
                lockedDown:
                    "L'esdeveniment electoral està bloquejat: les seves regles de signatura pertanyen a la seva versió de configuració, de manera que només canvien mitjançant una nova versió de configuració.",
                edit: "Editar {{action}}",
                view: "Veure {{action}}",
                waitingCount_one: "{{count}} sol·licitud en espera",
                waitingCount_other: "{{count}} sol·licituds en espera",
                capacityError:
                    "No s'ha pogut carregar qui pot signar, de manera que el nombre de signatures no es pot comprovar amb els $t(signing.terms.posts).",
            },
            expiry: {
                "30": "30 minuts",
                "60": "1 hora",
                "120": "2 hores",
                "1440": "24 hores",
                "none": "Sense límit",
                "other": "{{count}} minuts",
            },
            rule: {
                needsSignatures: "Requereix signatures",
                whoCanSign: "Qui pot signar",
                whoCanSignHelp:
                    "Aquests rols reben el permís «Signar: {{action}}» a Usuaris i Rols, per a tots els esdeveniments electorals. Els signants també han de tenir accés al $t(signing.terms.post).",
                signaturesNeeded: "Signatures necessàries",
                signaturesNeededHelp:
                    "Cada signant fa servir el seu certificat digital. Cada $t(signing.terms.post) té almenys {{n}} persones que poden signar.",
                signaturesNeededShortHelp: "Cada signant fa servir el seu certificat digital.",
                requesterSigning: "La persona que la inicia també pot signar",
                expiresAfter: "Una sol·licitud caduca al cap de",
                trusteesSign: "Les autoritats signen aquest pas",
                trusteesHelp:
                    "Cada autoritat signa el seu propi pas amb el seu certificat digital. La cerimònia de claus determina quantes autoritats hi participen.",
                footer: "Els canvis queden anotats al registre de l'esdeveniment electoral i passen a formar part de la versió de configuració següent.",
                cancel: "Cancel·lar",
                save: "Desar",
                saved: "S'ha desat la regla de signatura.",
                signatureNeeded:
                    "Aquest canvi necessita abans una signatura. Quan estigui signat, aplica'l aquí.",
                applySigned: "Aplica el canvi signat",
                notSignedYet: "El canvi encara no està signat. Aplica'l quan ho estigui.",
                startAgain:
                    "Aquesta sol·licitud signada ja no pot aplicar el canvi. Desa de nou per iniciar-ne una altra.",
                refreshed:
                    "Aquesta regla ha canviat mentrestant. Se'n mostra la configuració actual: reviseu-la i deseu per iniciar un nou canvi signat.",
                savedShort_one:
                    "S'ha desat la regla de signatura. {{posts}} encara no pot arribar al nombre: afegiu-hi un signant.",
                savedShort_other:
                    "S'ha desat la regla de signatura. {{posts}} encara no poden arribar al nombre: afegiu-hi signants.",
                checkedOnSave: "El nombre es comprova amb els nous rols en desar.",
                savedRequesterShort:
                    "S'ha desat la regla de signatura. Alguns $t(signing.terms.posts) no poden arribar al nombre sense la persona que inicia una sol·licitud.",
                saveError:
                    "No s'ha pogut desar la regla de signatura. Potser una altra persona l'ha canviada mentrestant; recarregueu i torneu-ho a provar.",
            },
            validation: {
                atLeastOne: "Almenys 1.",
                tooMany:
                    "Cap $t(signing.terms.post) no té {{n}} persones que puguin signar. El màxim és {{max}}.",
                tooManyEvent:
                    "Només {{max}} persones poden signar això. Trieu-ne com a màxim {{max}}.",
                atMost: "Com a màxim {{max}}.",
                shortPosts_one:
                    "{{posts}} només té {{n}} persones que poden signar, de manera que no pot arribar a {{required}} signatures. Afegiu-hi un signant o reduïu el nombre.",
                requesterShort_one:
                    "Sense la persona que la inicia, {{posts}} només té {{n}} persones que poden signar, de manera que no pot arribar a {{required}} signatures.",
                requesterShort_other:
                    "Sense la persona que la inicia, {{posts}} només tenen {{n}} persones que poden signar, de manera que no poden arribar a {{required}} signatures.",
                shortPosts_other:
                    "{{posts}} només tenen {{n}} persones que poden signar, de manera que no poden arribar a {{required}} signatures. Afegiu-hi un signant o reduïu el nombre.",
            },
            pendingRequests_one:
                "{{count}} sol·licitud espera signatures amb la regla actual. En desar es cancel·la; la persona que la va iniciar haurà de tornar a començar.",
            pendingRequests_other:
                "{{count}} sol·licituds esperen signatures amb la regla actual. En desar es cancel·len; les persones que les van iniciar hauran de tornar a començar.",
            certificates: {
                issuersIntro:
                    "Els certificats del personal han d'encadenar amb un d'aquests. Són diferents dels certificats amb què inicien sessió els votants.",
                checkRevocation: "Comprovar les llistes de revocació",
                crlUnavailable: {
                    "label": "Quan no es pot baixar una llista",
                    "refuse": "No acceptar signatures",
                    "accept-unchecked": "Acceptar i marcar la signatura com a no comprovada",
                },
                registration: {
                    "label": "Registre d'un certificat a nom d'una persona",
                    "on-first-use": "Quan el seu titular hi signa per primera vegada",
                    "security-officer-only":
                        "Només quan el registra algú que pot registrar certificats",
                },
                onePost: "Un certificat només signa per a un $t(signing.terms.post)",
                issuers: "Emissors de confiança",
                import: "Importar certificats d'emissors",
                importHelp:
                    "Trieu un fitxer PEM o CER amb el certificat de l'emissor. Un fitxer PEM pot contenir diversos certificats.",
                chooseFile: "Triar un fitxer de certificat",
                fileError: "No s'ha pogut llegir el fitxer.",
                imported:
                    "{{imported}} certificats d'emissors importats; {{skipped}} ja eren de confiança.",
                importedWithErrors:
                    "{{imported}} certificats d'emissors importats, {{skipped}} ja eren de confiança. Rebutjats: {{errors}}",
                importError: "No s'han pogut importar els certificats d'emissors.",
                deleteIssuer: "Suprimir {{name}}",
                deleteIssuerConfirm:
                    "Voleu suprimir {{name}} dels emissors de confiança? Els certificats que ha emès ja no podran signar.",
                deleteError: "No s'ha pogut suprimir l'emissor.",
                noIssuers:
                    "Encara no hi ha emissors de confiança. El personal no pot signar fins que se n'importi un.",
                root: "Arrel",
                intermediate: "Intermedi",
                columns: {
                    issuer: "Emissor",
                    type: "Tipus",
                    issuedBy: "Emès per",
                    validUntil: "Vàlid fins a",
                    sha256: "SHA-256",
                    person: "Persona",
                    post: "$t(signing.terms.post)",
                    certificate: "Certificat",
                    registered: "Registrat",
                    status: "Estat",
                },
                checks: "Comprovacions",
                checksSaved: "S'han desat les comprovacions de certificats.",
                checksError: "No s'han pogut desar les comprovacions de certificats.",
                crlSchedule: "Es baixen de cada emissor cada hora.",
                crlUpdated: "{{url}}: actualitzada {{time}}",
                crlFailed: "{{url}}: no s'ha pogut baixar (darrer intent {{time}})",
                registeredTitle: "Certificats registrats",
                search: "Cercar persones, certificats o $t(signing.terms.posts)",
                status: "Estat",
                statusAll: "Tots",
                statuses: {
                    "active": "Actiu",
                    "expires-soon": "Caduca aviat",
                    "expired": "Caducat",
                    "revoked": "Revocat",
                },
                revokedOn: "Revocat el {{date}}",
                allPosts: "Tots",
                noCertificates: "No hi ha certificats registrats.",
                registeredHow: {
                    "first-use": "En la primera signatura",
                    "security-officer": "Registrat per un administrador",
                },
                register: "Registrar un certificat",
                registerSubmit: "Registrar",
                registerDone: "S'ha registrat el certificat.",
                registerError: "No s'ha pogut registrar el certificat.",
                person: "Persona",
                personSearchHelp: "Escriviu part d'un nom d'usuari per trobar la persona.",
                registeredBy: "Per {{name}}",
                registerRefused:
                    "Aquest certificat no es pot registrar: comproveu que l'ha emès un emissor de confiança, que és vàlid avui i que està destinat a signar.",
                registeredToOther:
                    "Aquest certificat està registrat a nom de {{name}}. Si aquest compte també és de {{name}}, vinculeu-lo com el seu segon compte.",
                linkAccount: "Vincular com a segon compte de la mateixa persona",
                alreadyRegistered: "Aquest certificat ja està registrat a nom d'aquesta persona.",
                pem: "Certificat (PEM)",
                revoke: "Revocar",
                revokeOf: "Revocar el certificat de {{name}}",
                revokeTitle: "Revocar el certificat de {{name}}",
                revokeHelp:
                    "Un certificat revocat ja no pot signar. Les signatures que ja ha fet continuen sent vàlides.",
                revokeReason: "Motiu",
                revokeDone: "S'ha revocat el certificat.",
                revokeError: "No s'ha pogut revocar el certificat.",
            },
            requests: {
                exportCsv: "Exportar CSV",
                exportError: "No s'han pogut exportar les sol·licituds.",
                exportFileName: "signing-requests.csv",
                status: "Estat",
                statusAll: "Totes",
                view: "Mostra",
                views: {
                    active: "Actuals",
                    archived: "Arxivades",
                    all: "Totes",
                },
                archivedOn: "Arxivada {{time}}",
                emptyArchived: "No hi ha sol·licituds de signatura arxivades.",
                archive: "Arxiva",
                unarchive: "Restaura",
                archiveError: "No s'ha pogut arxivar ni restaurar la sol·licitud de signatura.",
                statusCount: "{{status}} · {{count}} de {{total}}",
                expires: "Caduca {{time}}",
                lastSignatureBy: "{{name}}, {{time}}",
                serverHeldKey: "Amb la clau guardada al servidor",
                empty: "Encara no hi ha sol·licituds de signatura.",
                columns: {
                    request: "Sol·licitud",
                    status: "Estat",
                    started: "Iniciada",
                    by: "Per",
                    lastSignature: "Darrera signatura",
                    code: "Codi",
                },
            },
            reports: {
                postRequired:
                    "Selecciona un lloc per generar aquest informe quan es requereixen signatures.",
                generateNotice:
                    "{{post}}: el document es genera ara. Es podrà imprimir i transmetre quan l'hagin signat {{n}} persones.",
            },
            status: {
                waiting: "En espera",
                completed: "Signada",
                executed: "Feta",
                cancelled: "Cancel·lada",
                expired: "Caducada",
                failed: "Fallida",
            },
            cancelReasons: {
                "by-requester": "La persona que la va iniciar l'ha cancel·lada",
                "by-operator": "Un operador l'ha cancel·lada",
                "rule-changed": "Ha canviat la regla de signatura de l'acció",
                "payload-changed": "Ha canviat el que se signa",
                "superseded": "Una sol·licitud més recent l'ha substituïda",
                "certificate-revoked": "S'ha revocat un certificat o una clau que l'havia signada",
            },
            panel: {
                rulePost:
                    "Requereix {{n}} signatures dels signants de {{post}}, cadascuna amb el seu certificat digital.",
                ruleEvent:
                    "Requereix {{n}} signatures, cadascuna amb el certificat digital del signant.",
                signingCode: "Codi de signatura",
                signers: "Signants",
                sign: "Signar",
                handover: "El següent membre inicia la sessió",
                cancel: "Cancel·lar la sol·licitud",
                signedAt: "Signat {{time}}",
                notSigned: "Sense signar",
                certificate: "Certificat {{name}}",
                you: "(vós)",
                expiresAt: "Caduca a les {{time}}",
                progress: "{{count}} de {{total}}",
                openDocument: "Obrir el document",
                configurationVersion: "Versió de configuració {{version}}",
                configurationChanges: "Canvis en aquesta versió",
                ineligible: {
                    "no-permission":
                        "Pots veure aquesta sol·licitud, però no signes aquesta acció.",
                    "outside-post":
                        "Pots veure aquesta sol·licitud, però és d'un $t(signing.terms.post) per al qual no signes.",
                    "requester":
                        "Vas iniciar aquesta sol·licitud i la seva regla no permet signar-la a qui la va iniciar.",
                    "not-the-trustee":
                        "Pots veure aquesta sol·licitud, però només la signa el seu fideïcomissari.",
                    "no-trustee-link":
                        "Pots veure aquesta sol·licitud, però no la pots signar: el teu compte no està vinculat a cap fideïcomissari.",
                    "key-disabled":
                        "Pots veure aquesta sol·licitud, però no la pots signar: la teva clau guardada al servidor està desactivada.",
                },
                cannotComplete_one:
                    "Aquesta sol·licitud no es pot completar: encara necessita {{count}} signatura, però només {{available}} persones més la poden signar.",
                cannotComplete_other:
                    "Aquesta sol·licitud no es pot completar: encara necessita {{count}} signatures, però només {{available}} persones més la poden signar.",
            },
            dialog: {
                title: "Signar {{object}}",
                steps: {
                    check: "Revisar",
                    certificate: "Certificat",
                    signed: "Signat",
                },
                localNote:
                    "La signatura es fa en aquest navegador. El vostre fitxer de certificat, la seva clau privada i la contrasenya no s'envien mai. Només la vostra signatura i el vostre certificat públic arriben al servidor.",
                check: {
                    signingAs: "Esteu signant com a {{name}}",
                    titlePost: "{{title}}, {{post}}",
                    sameCode: "Totes les persones que signen veuen el mateix codi.",
                    confirmDocument: "He revisat el que signo: {{object}}",
                },
                certificate: {
                    intro: "Inseriu el vostre testimoni de seguretat i trieu el vostre fitxer de certificat.",
                    password: "Contrasenya del certificat",
                    open: "Obrir el certificat",
                    chooseAnother: "Triar un altre fitxer",
                },
                checks: {
                    "passed": {
                        "trusted-issuer": "Emès per un emissor de confiança ({{root}})",
                        "valid-now": "Vàlid avui",
                        "signing-key-usage": "Destinat a signar",
                        "not-revoked": "No revocat (llistes actualitzades {{time}})",
                        "registered": "Registrat a nom vostre el {{date}}",
                        "registered-to-other": "No registrat a nom de cap altra persona",
                        "already-signed": "Encara no s'ha fet servir per a aquesta sol·licitud",
                        "post-binding": "Registrat per a aquest $t(signing.terms.post)",
                        "signature": "La signatura cobreix aquesta sol·licitud",
                    },
                    "failed": {
                        "trusted-issuer": "No emès per un emissor de confiança",
                        "valid-now": "No vàlid avui",
                        "signing-key-usage": "No destinat a signar",
                        "not-revoked":
                            "Revocat, o no hi ha cap llista de revocació vigent per comprovar-ho",
                        "registered": "No registrat a nom vostre",
                        "registered-to-other": "Registrat a nom de {{name}}",
                        "already-signed": "Ja s'ha fet servir per a aquesta sol·licitud",
                        "post-binding": "Registrat per a un altre $t(signing.terms.post)",
                        "signature": "La signatura no cobreix aquesta sol·licitud",
                    },
                    "first-use": "Primer ús: es registrarà a nom vostre",
                },
                problems: {
                    wrongPassword: "Contrasenya incorrecta. Reviseu-la i torneu-ho a provar.",
                    notForYou:
                        "Aquest certificat no pot signar per vós. Feu servir el certificat del vostre propi testimoni de seguretat.",
                    issuerNotAccepted:
                        "Feu servir el certificat que {{organization}} us ha registrat. No s'accepten certificats d'altres emissors.",
                    cancelled:
                        "Aquesta sol·licitud s'ha cancel·lat: {{reason}}. Les signatures que s'hi van donar ja no compten. Torneu-la a iniciar per signar la versió actual.",
                },
                signed: {
                    title: "Signat",
                    withCertificate: "amb el certificat de {{name}}",
                    count: "{{n}} de {{total}} signatures.",
                    allIn: "Ja hi són totes les {{total}} signatures.",
                    next: "A continuació signen: {{names}}.",
                },
                handover:
                    "Es tancarà la vostra sessió. El següent membre inicia la sessió en aquest ordinador i torna a aquesta sol·licitud per signar. La sol·licitud continua oberta fins a les {{time}}.",
                sign: "Signar",
                back: "Enrere",
                cancel: "Cancel·lar",
            },
            widget: {
                continue: "Continuar",
                done: "Fet",
                close: "Tancar",
                retry: "Tornar-ho a provar",
                loading: "S'està carregant la sol·licitud…",
                loadError: "No s'ha pogut carregar la sol·licitud.",
                chooseFile: "Triar el fitxer de certificat",
                fileInput: "Fitxer de certificat",
                fileSize: "{{size}} KB",
                showPassword: "Mostrar la contrasenya",
                hidePassword: "Amagar la contrasenya",
                opening: "S'està obrint el certificat…",
                checking: "S'està comprovant el certificat…",
                signing: "S'està signant…",
                certificateCard: "Emès per {{issuer}} · vàlid fins a {{date}} · {{algorithm}}",
                fingerprint: "SHA-256 {{fingerprint}}",
                algorithms: {
                    "rsa-pkcs1-sha256": "RSA",
                    "ecdsa-p256-sha256": "EC P-256",
                },
                document: "{{type}} · SHA-256 {{hash}}",
                documentPages: "{{type}} · {{pages}} pàgines · SHA-256 {{hash}}",
                checksTitle: "Comprovacions del certificat",
                untrustedIssuer:
                    "{{issuer}} no és un emissor de confiança per a aquest esdeveniment electoral",
                registeredToSomeoneElse: "Registrat a nom d'una altra persona",
                checkPassedNoDetail: {
                    "trusted-issuer": "Emès per un emissor de confiança",
                    "not-revoked": "No revocat",
                },
                organization: "la vostra organització",
                cantSign: "Aquest certificat no pot signar aquesta sol·licitud.",
                checkError: "No s'ha pogut comprovar el certificat. Torneu-ho a provar.",
                fileErrors: {
                    UNREADABLE_FILE:
                        "Aquest fitxer no és un fitxer de certificat (.p12 o .pfx), o està malmès.",
                    UNSUPPORTED_ENCRYPTION:
                        "Aquest navegador no pot obrir el xifratge que fa servir aquest fitxer.",
                    NO_PRIVATE_KEY:
                        "Aquest fitxer no té clau privada. Trieu el fitxer de certificat del vostre testimoni de seguretat.",
                    NO_CERTIFICATE: "Aquest fitxer no té cap certificat.",
                    UNSUPPORTED_KEY:
                        "El tipus de clau d'aquest certificat no és compatible. Feu servir un certificat RSA o EC P-256.",
                    KEY_CERTIFICATE_MISMATCH:
                        "El certificat d'aquest fitxer no coincideix amb la seva clau.",
                },
                openError: "No s'ha pogut obrir el certificat. Torneu-ho a provar.",
                signError: "No s'ha pogut enviar la signatura. Torneu-ho a provar.",
                refused: "El servidor ha rebutjat la signatura.",
                stale: "El document ha canviat mentre signàveu. Torneu a signar.",
                mismatch:
                    "El que se signaria no coincideix amb aquesta sol·licitud. Tanqueu el diàleg i torneu a obrir la sol·licitud.",
                documentMismatch: "El document no coincideix amb el que signa aquesta sol·licitud.",
                documentError: "No s'ha pogut baixar el document. Torneu-ho a provar.",
                alreadySigned: "Ja heu signat aquesta sol·licitud.",
                closed: {
                    changed:
                        "Aquesta sol·licitud ha canviat després que l'obríssiu. Tanqueu aquesta finestra i torneu-la a revisar abans de signar.",
                    allSigned: "Aquesta sol·licitud ja té totes les seves signatures.",
                },
                chooseCertificate: "Certificat amb què signar",
                renderError:
                    "No s'ha pogut mostrar la sol·licitud de signatura. Tanqueu-la i torneu-la a obrir.",
                signedAt: "{{time}}",
                panel: {
                    completedAt: "Signada a les {{time}}",
                    expired:
                        "Aquesta sol·licitud ha caducat. Les signatures que s'hi van donar ja no compten. Torneu-la a iniciar per signar.",
                    failed: "Hi són totes les signatures, però l'acció ha fallat. El registre en té els detalls.",
                    refused: "Hi són totes les signatures, però l'acció s'ha rebutjat:",
                    details: "Detalls",
                    close: "Tancar el tauler de la sol·licitud",
                },
                cancelDialog: {
                    title: "Voleu cancel·lar aquesta sol·licitud?",
                    body: "Les signatures que s'hi van donar ja no compten. La persona que la va iniciar haurà de tornar a començar.",
                    reason: "Motiu (opcional)",
                    confirm: "Cancel·lar la sol·licitud",
                    back: "Mantenir-la",
                    error: "No s'ha pogut cancel·lar la sol·licitud. Torneu-ho a provar.",
                },
                handoverDialog: {
                    title: "El següent membre inicia la sessió",
                    noExpiry:
                        "Es tancarà la vostra sessió. El següent membre inicia la sessió en aquest ordinador i torna a aquesta sol·licitud per signar.",
                    confirm: "Tancar la sessió",
                    back: "Mantenir la sessió",
                    error: "No s'ha pogut registrar el relleu. Torneu-ho a provar.",
                },
            },
            details: {
                keys_ceremony_id: "Cerimònia",
                tally_session_id: "Sessió de recompte",
                trustee_id: "Autoritat",
                custody_proof_sha256: "SHA-256 del prova de custòdia",
                channel: "Canal",
                channels: "Canals",
                publication_id: "Publicació de paperetes",
                ballot_publication_id: "Publicació de paperetes",
                digest: "SHA-256 de la configuració",
                signing_rules: "Regles de signatura",
                scheduled_events: "Nous esdeveniments programats",
                ballots_and_contests: "Paperetes i concursos",
                application_id: "Sol·licitud d'inscripció",
                voter_id: "Compte del votant",
                initiation_id: "Sol·licitud de verificació",
                post_id: "$t(signing.terms.post)",
                posts: "$t(signing.terms.posts)",
                area_id: "Àrea del votant",
                requester_id: "Compte del personal sol·licitant",
                secret_attributes: "Noms dels atributs protegits",
                applicant_registry_id: "Compte del registre",
                decision: "Decisió",
                submitted_at: "Enviada",
                reason: "Per què requereix una persona",
                registry_record: "Registre del cens",
                rejection_reason: "Motiu del rebuig",
                rejection_message: "Missatge al sol·licitant",
                status: "Estat de la sol·licitud d'inscripció",
                from: "Estat anterior",
            },
            closed: {
                pending: "Ja hi són totes les signatures. La votació es tanca d'aquí a un moment.",
                title: "La votació s'ha tancat a les {{time}}.",
                titleSealed: "La votació s'ha tancat a les {{time}}. Paperetes segellades.",
                record: "Acta de segellat",
                ballots: "Paperetes al segell",
                sealHash: "{{algorithm}} del segell",
                signedBy: "Signat per",
                signatures: "Signatures de tancament a l'acta de segellat",
                signaturesValue_one: "{{count}}, codi de signatura {{code}}",
                signaturesValue_other: "{{count}}, codi de signatura {{code}}",
                signers: "Signat pels membres",
            },
            values: {
                ballots_and_contests: {
                    "first-version": "Primera versió",
                    "no-changes": "Sense canvis",
                    "changed": "Amb canvis",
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
                    ONLINE: "En línia",
                    KIOSK: "Quiosc",
                    EARLY_VOTING: "Votació anticipada",
                    TELEPHONE: "Telèfon",
                },
                statuses: {
                    NOT_STARTED: "No iniciada",
                    OPEN: "Oberta",
                    PAUSED: "En pausa",
                    CLOSED: "Tancada",
                },
                channelStatus: "{{channel}}: {{status}}",
                ruleChange: "{{action}}: {{rule}}",
                ruleChangeFrom: "{{action}}: {{rule}} (abans {{was}})",
                ruleNeeds: "necessita {{n}}",
                ruleOff: "desactivada",
                decision: {
                    approve: "Aprovar",
                    reject: "Rebutjar",
                },
            },
            results: {
                signatures: "Signatures",
                needs: "Requereix {{n}}",
                off: "Desactivada",
                openRequest: "Obrir la sol·licitud de signatura",
                downloadSigned: "Baixar el PDF signat",
                sign: "Signar",
                awaitingChip: "Pendent {{signatures}}/{{required}}",
                signed: "Signat",
                copyCode: "Copia el codi",
                downloadReportPdf: "Baixar el PDF de l’informe",
                print: "Imprimir",
                transmit: "Transmetre resultats",
                sendTo: "Enviar a {{count}} destins",
                awaiting: "{{item}}: esperant signatures",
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
                    title: "Signatures",
                    description:
                        "Cada signant signa els resultats del paquet amb el seu certificat digital, en aquest navegador. El paquet es pot enviar quan l'hagin signat {{n}} persones.",
                    waiting:
                        "El paquet es pot enviar quan la seva sol·licitud de signatura tingui totes les signatures.",
                    signed: "El paquet porta totes les seves signatures i es pot enviar.",
                    ended: "La sol·licitud de signatura d'aquest paquet ha acabat. Torneu a crear el paquet per signar-lo.",
                },
            },
            waiting: {
                title: "Pendent de la meva signatura",
                buttonCount_one: "Pendent de la meva signatura: {{count}} sol·licitud per signar",
                buttonCount_other:
                    "Pendent de la meva signatura: {{count}} sol·licituds per signar",
                intro: "Sol·licituds que esperen les signatures de les accions que podeu signar, als vostres $t(signing.terms.posts).",
                close: "Tanca la llista",
                empty: "No hi ha res pendent de la vostra signatura.",
                loadError: "No s'han pogut carregar les sol·licituds que esperen signatures.",
                signedByYou: "Signada per vós",
                dismiss: "Descarta",
                dismissHint:
                    "Amaga-la de la meva llista. La sol·licitud, les seves signatures i les llistes dels altres signants no canvien.",
                showDismissed: "Mostra les descartades ({{count}})",
                hideDismissed: "Amaga les descartades",
                restore: "Torna-la a la meva llista",
                open: "Obrir",
                postNotice: "{{action}} espera signatures ({{count}} de {{total}}, codi {{code}}).",
                postNoticeSigned:
                    "{{action}} espera la resta de signatures ({{count}} de {{total}}, codi {{code}}). Vós ja heu signat.",
            },
            notes: {
                afterApproval: "Després de l'aprovació",
                afterApprovalValue: "S'emeten les credencials del votant i se li envien",
                afterRejection: "Després del rebuig",
                afterRejectionValue: "Es rebutja la sol·licitud i s'avisa el sol·licitant",
                custodyProof: "El vostre prova de custòdia",
                custodyProofChecked:
                    "Comprovat: és el vostre prova de custòdia per a aquesta cerimònia",
                recordedIn: "S'anota a",
                recordedInCeremony: "La cerimònia de claus i el tauler d'anuncis",
                recordedInTally: "La sessió de recompte",
            },
            custodyProof: {
                signing:
                    "Signeu el vostre prova de custòdia al tauler de signatura. Queda anotat un cop l'hàgiu signat.",
                record: "Anotar el meu prova de custòdia",
                failed: "No s'ha pogut anotar el vostre prova de custòdia signat: {{error}}",
                dropAgain:
                    "Torneu a deixar anar el vostre fitxer de prova de custòdia per anotar el prova de custòdia signat. (signed-custody-proof.json)",
                redo: "El vostre prova de custòdia es va aportar sense la vostra signatura, que ara aquesta elecció requereix. Torneu-lo a aportar i signeu-lo.",
                notTaken:
                    "La cerimònia ja no accepta aquest prova de custòdia. Torneu a deixar anar el vostre fitxer de prova de custòdia. (signed-custody-proof.json)",
            },
        },
        lifecycle: {
            signedClose: {
                title: "Tancament automàtic a {{election}}",
                notice: "La votació es tanca automàticament el {{time}} (tancament signat a la configuració {{code}} per {{signers}}). Canviar el calendari no el mou: cal una nova configuració signada.",
                noticeNoSigners:
                    "La votació es tanca automàticament el {{time}} (configuració {{code}}). Canviar el calendari no el mou: cal una nova configuració.",
                channels: "Canals: {{channels}}.",
                reached:
                    "Aquesta hora ja ha passat, però encara no s’ha registrat el tancament. Comproveu l’estat de la votació i el registre d’auditoria.",
                processed: "El tancament signat es va executar el {{time}}",
                result: "Estava previst per al {{time}} (signat a la configuració {{code}} per {{signers}}). L’estat de la votació i el registre d’auditoria mostren què va canviar.",
                resultNoSigners:
                    "Estava previst per al {{time}} (configuració {{code}}). L’estat de la votació i el registre d’auditoria mostren què va canviar.",
                signedAt: "Hora de tancament signada: {{time}}.",
                unavailable:
                    "No s’han pogut carregar les hores de tancament signades. Comproveu el calendari publicat i el registre d’auditoria.",
            },
            picker: {
                noMatch:
                    "Cap fus horari coincideix. Escriu una ciutat, un país, una zona, una abreviatura o un desplaçament.",
            },
            input: {
                timezone: "Fus horari",
                scheduledAt: "Programat per a",
                meetingStart: "Inici de la reunió",
                cronZone:
                    "La programació s'executa en el fus horari principal de l'esdeveniment, {{zone}}.",
                unconfiguredZone:
                    "{{zone}} no és un dels fusos horaris configurats de l'esdeveniment. Trieu-ne un.",
                pastVotingTime:
                    "Aquesta hora ja ha passat o falten menys de {{minutes}} minuts, i obrir o tancar la votació necessita signatures, així que el planificador podria no executar-ho a temps. Si no s'executa, fes servir l'acció signada {{action}}.",
            },
            schedule: {
                allElections: "Totes les eleccions",
                outcome: "Resultat",
                noOffset: "Sense desplaçament horari: no s'executa mai",
                unpublished: "Encara no publicat",
                notPublished:
                    "Encara no hi ha res publicat: els votants veuen la programació després de la primera publicació.",
                unpublishedChanges_one:
                    "{{count}} esdeveniment programat ha canviat des de l'última publicació. Els votants el veuran quan publiquis.",
                unpublishedChanges_other:
                    "{{count}} esdeveniments programats han canviat des de l'última publicació. Els votants els veuran quan publiquis.",
                offsetless_one:
                    "{{count}} hora programada no té desplaçament horari, així que no s'executa mai. Edita-la per fixar-ne el fus horari.",
                offsetless_other:
                    "{{count}} hores programades no tenen desplaçament horari, així que no s'executen mai. Edita-les per fixar-ne el fus horari.",
                outcomeChange:
                    "En desar canvia el que fa aquesta transició programada: {{before}} → {{after}}.",
                outcomeNew: "Un cop desada, aquesta transició programada: {{after}}.",
                outcomeElections: "{{count}} de {{total}} eleccions",
                exportError: "No s'ha pogut exportar la programació.",
                exportFileName: "schedule.csv",
                totals: {
                    refused_one:
                        "{{count}} fila programada es rebutjarà ({{transitions}} transicions d'eleccions).",
                    refused_other:
                        "{{count}} files programades es rebutjaran ({{transitions}} transicions d'eleccions).",
                    runsUnsigned_one:
                        "{{count}} tancament programat s'executarà sense signatures ({{transitions}} transicions d'eleccions).",
                    runsUnsigned_other:
                        "{{count}} tancaments programats s'executaran sense signatures ({{transitions}} transicions d'eleccions).",
                    review: "Revisar",
                    showAll: "Mostrar-ho tot",
                    showing: {
                        refused:
                            "Es mostren les {{count}} files programades que es rebutjaran ({{transitions}} transicions d'eleccions).",
                        runsUnsigned:
                            "Es mostren els {{count}} tancaments programats que s'executaran sense signatures ({{transitions}} transicions d'eleccions).",
                    },
                },
                recompute: {
                    title_one:
                        "Una actualització de la base de dades de fusos horaris mou {{count}} hora programada futura. No canvia res fins que l'apliquis.",
                    title_other:
                        "Una actualització de la base de dades de fusos horaris mou {{count}} hores programades futures. No canvia res fins que les apliquis.",
                    change: "{{type}}: {{before}} → {{after}}",
                    apply: "Aplicar",
                    applied_one: "{{count}} hora programada actualitzada.",
                    applied_other: "{{count}} hores programades actualitzades.",
                    error: "No s'han pogut actualitzar les hores programades.",
                },
                outcomeChangeElections_one: "Desar canvia el resultat a {{count}} elecció:",
                outcomeChangeElections_other: "Desar canvia el resultat a {{count}} eleccions:",
            },
            authorizes: {
                reportTemplates: "Plantilles d'informes",
                reportTemplateOf: "{{alias}}: SHA-256 {{digest}}",
                templateChanged: "plantilla modificada",
                templatesComparedWith:
                    "Les plantilles es comparen amb la configuració aprovada anterior, aprovació {{code}}.",
                reportPolicyOf: "{{election}}: {{value}}",
                initializationRetained:
                    "Un informe obligatori en aquesta configuració signada continua sent obligatori si la configuració actual del lloc canvia a no obligatori.",
                title: "Què autoritza aquesta aprovació",
                schedule: "Obertures i tancaments programats",
                noSchedule:
                    "No hi ha obertures ni tancaments programats: els signants obren i tanquen la votació.",
                opens: "S'obre {{time}}",
                closes: "Es tanca {{time}}",
                settings: "Configuració",
                unsignedClose: "Tancament programat sense signatures: {{value}}",
                initialization: "Inicialització: {{value}}",
                firstConfiguration:
                    "És la primera configuració aprovada: no hi ha res amb què comparar.",
                sameAsPrevious:
                    "La configuració és la mateixa que en la configuració aprovada anterior.",
                rule: {
                    openNeeds_one: "Obrir requereix {{count}} signatura",
                    openNeeds_other: "Obrir requereix {{count}} signatures",
                    openNoSignatures: "Obrir no requereix signatures",
                    closeNeeds_one: "Tancar requereix {{count}} signatura",
                    closeNeeds_other: "Tancar requereix {{count}} signatures",
                    closeNoSignatures: "Tancar no requereix signatures",
                    openSetting: "Obertura de la votació",
                    closeSetting: "Tancament de la votació",
                    signatures_one: "{{count}} signatura",
                    signatures_other: "{{count}} signatures",
                    none: "sense signatures",
                },
                diff: {
                    tightens: "Endureix: {{setting}} {{before}} → {{after}}",
                    loosens: "Relaxa: {{setting}} {{before}} → {{after}}",
                    mixed: "Canvia: {{setting}} {{before}} → {{after}} (més estricte en un aspecte i menys en un altre)",
                },
                comparedWith: "Comparat amb la configuració aprovada anterior, aprovació {{code}}:",
                channels: "Canals de votació per elecció",
                channelsOf: "{{election}}: {{channels}}",
                noChannels: "cap",
            },
            publish: {
                openedAuthorized:
                    "La votació es va obrir segons la programació ({{time}}), autoritzada per l'aprovació de configuració {{code}} (signada per {{names}}).",
                closedAuthorized:
                    "La votació es va tancar segons la programació ({{time}}), autoritzada per l'aprovació de configuració {{code}} (signada per {{names}}).",
                closedUnsigned:
                    "La votació es va tancar segons la programació ({{time}}). Sense signatures de tancament: la programació va tancar la votació a l'hora límit.",
                authorizedBy: "Autoritzat per",
                cancelledRequest:
                    "La sol·licitud {{code}} tenia {{n}} de {{k}} signatures i es va cancel·lar.",
                openedRefused: "L'obertura programada de {{time}} s'ha rebutjat.",
                closedRefused: "El tancament programat de {{time}} s'ha rebutjat.",
                openedNoSignaturesNeeded:
                    "La votació s'ha obert segons la programació ({{time}}); no calien signatures.",
                closedNoSignaturesNeeded:
                    "La votació s'ha tancat segons la programació ({{time}}); no calien signatures.",
                openedNothingToChange:
                    "A les {{time}} l'obertura programada no tenia res a obrir: els seus canals ja eren oberts.",
                closedNothingToChange:
                    "A les {{time}} el tancament programat no tenia res a tancar: els seus canals ja eren tancats.",
            },
            import: {
                title: "Importar la programació",
                subtitle:
                    "Una fila per esdeveniment i elecció, en hora local. Deixa el fus horari buit per utilitzar el fus horari de l'elecció.",
                chooseFile: "Tria un fitxer CSV",
                template: "Baixar la plantilla",
                templateFileName: "schedule-template.csv",
                ready: "{{ok}} esdeveniments a punt per a {{posts}} eleccions.",
                needsAttention_one:
                    "{{ok}} esdeveniments a punt per a {{posts}} eleccions. {{count}} fila requereix atenció; corregeix el fitxer i torna'l a pujar.",
                needsAttention_other:
                    "{{ok}} esdeveniments a punt per a {{posts}} eleccions. {{count}} files requereixen atenció; corregeix el fitxer i torna'l a pujar.",
                preview: "Files que s'importaran",
                row: "Fila",
                asWritten: "{{local}} · {{place}}",
                moreRows: "…i {{count}} files més",
                imported: "Programació importada: {{created}} creats, {{updated}} actualitzats.",
                uploadError: "No s'ha pogut comprovar el fitxer. Torna'l a pujar.",
                importError: "No s'ha pogut importar la programació.",
                error: {
                    unknownElection: "Cap elecció no té l'àlies {{election}}.",
                    unknownEventType: "{{type}} no és un tipus d'esdeveniment programat.",
                    invalidTimeZone: "{{zone}} no és un fus horari.",
                    invalidDateTime: "La data i l'hora han de tenir el format YYYY-MM-DDTHH:MM.",
                    invalidVotingChannels:
                        "Els canals de votació són desconeguts o obren alhora la votació en línia i l'anticipada.",
                    dstGap: "{{dateTime}} no existeix a {{city}} perquè s'avancen els rellotges. Escriu una hora que existeixi.",
                    duplicate:
                        "Una altra fila programa el mateix esdeveniment per a aquesta elecció.",
                    other: "Aquesta fila no es pot importar ({{code}}).",
                    ambiguousElection: "Més d'una elecció té l'àlies {{election}}.",
                },
            },
            settings: {
                accordion: "Idioma, data i hora",
                dateAndTime: "Data i hora",
                configured: "Fusos horaris configurats",
                configuredHelp:
                    "{{count}} fusos horaris. Les eleccions trien el seu d'aquesta llista; escriu una ciutat o un país per afegir-ne un.",
                moreZones: "+{{count}}",
                primary: "Fus horari principal",
                primaryHelp:
                    "S'utilitza per a les programacions de tot l'esdeveniment, els informes i les eleccions sense fus horari propi.",
                primaryInUse:
                    "{{zone}} és el fus horari principal. Tria abans un altre fus horari principal.",
                inUse: "{{zone}} l'utilitzen {{names}}. Canvia abans aquestes eleccions.",
                logs: "Hores als registres i a les seves exportacions",
                logsPrimary: "Fus horari principal ({{abbr}})",
                logsElection: "El fus horari de l'elecció de cada fila",
                logsHelp: "Les files sense elecció utilitzen el fus horari principal.",
                electionZone: "Fus horari",
                electionPrimary: "Principal de l'esdeveniment: {{zone}}",
                electionZoneHelp:
                    "Les programacions, les pantalles dels votants i els informes d'aquesta elecció utilitzen aquest fus horari, també en totes les seves àrees. Buit utilitza el fus horari principal de l'esdeveniment.",
                electionUnconfigured:
                    "L'esdeveniment ja no configura aquest fus horari, així que l'elecció utilitza el fus horari principal, {{zone}}. Tria un dels fusos horaris configurats.",
                electionUnconfiguredSave:
                    "Trieu un dels fusos horaris configurats de l'esdeveniment.",
            },
            policies: {
                accordion: "Cicle de la votació",
                intro: "Aquesta configuració forma part de la configuració de l'esdeveniment electoral: l'aprovació de la configuració la signa, i les obertures i els tancaments programats segueixen la més estricta entre la configuració actual i la publicada.",
                nothingPublished:
                    "Encara no hi ha res publicat: fins a la primera publicació, les obertures i els tancaments programats utilitzen els valors per defecte (per elecció, rebutjar).",
                publishedValue: "Configuració publicada: {{value}}",
                changedSincePublished:
                    "Ha canviat des de la configuració publicada: les obertures i els tancaments programats segueixen la més estricta de les dues fins a la propera publicació aprovada.",
                scope: {
                    title: "Inicialització abans d'obrir la votació",
                    post: {
                        label: "Per elecció",
                        help: "Una elecció s'obre quan està inicialitzada.",
                    },
                    event: {
                        label: "Tot l'esdeveniment",
                        help: "Cap elecció no s'obre fins que totes estiguin inicialitzades.",
                        warning:
                            "Una elecció sense inicialitzar manté tancades totes les eleccions, també a les seves obertures programades.",
                    },
                    postAndCountry: {
                        label: "Per elecció i país",
                        help: "Una elecció s'obre quan tots els seus països (àrees) estan inicialitzats.",
                        warning:
                            "Una elecció continua tancada, també a la seva obertura programada, fins que tots els seus països estan inicialitzats; cada país s'inicialitza amb el seu propi informe.",
                    },
                },
                close: {
                    title: "Tancament programat sense signatures",
                    help: "Quan tancar la votació requereix signatures i un tancament programat no és a la configuració signada.",
                    refuse: {
                        label: "Rebutjar",
                        help: "El tancament no s'executa; els signants de l'elecció tanquen la votació amb les seves signatures.",
                    },
                    runAsSystem: {
                        label: "Executar com a sistema",
                        help: "La votació es tanca a l'hora límit i queda registrada com a tancada per la programació sense signatures.",
                        warning:
                            "Els tancaments programats fora de la configuració signada tanquen la votació sense la signatura de ningú. El registre i els documents ho indiquen.",
                    },
                },
                onSave: {
                    outcomes_zero: "Cap transició programada no canvia de resultat.",
                    outcomes_one:
                        "{{count}} transició programada canvia de resultat. Revisa-la a Esdeveniments Programats.",
                    outcomes_other:
                        "{{count}} transicions programades canvien de resultat. Revisa-les a Esdeveniments Programats.",
                },
                saveError: "No s'ha pogut desar la configuració del cicle de la votació.",
                publishedPerTarget: "Configuració publicada, per destinació: {{values}}",
                publishedCount_one: "{{value}} ({{count}} destinació)",
                publishedCount_other: "{{value}} ({{count}} destinacions)",
                savedWithoutPolicies:
                    "L'esdeveniment electoral s'ha desat, però la configuració del cicle de la votació no: {{reason}}. Torneu-la a desar.",
            },
        },
        scheduledOutcome: {
            chip: {
                waitingForInitialization: "Esperant la inicialització",
                runs: "S'executarà",
                runsUnsigned: "S'executarà sense signatures",
                refused: "Es rebutjarà",
            },
            note: {
                waitingForInitialization: "Esperant la inicialització",
                authorized: "Autoritzat per la configuració {{code}}",
                noSignaturesNeeded: "No necessita signatures",
                closesUnsigned: "Es tanca sense signatures",
                refused: {
                    initialization: "La inicialització requerida és incompleta",
                    votingClose: "La votació no es pot obrir després del termini de tancament",
                    needsSignatures: "Necessita les signatures dels signants",
                    covered: "No és a la configuració signada",
                    unsignedClose: "Un tancament sense signatures es rebutja",
                    stricterCopy:
                        "Ha canviat des de la configuració publicada, que encara decideix",
                    defaults: "Encara no s'ha publicat res: s'apliquen els valors per defecte",
                },
                refusedWithStep: "{{reason}}. {{next}}",
            },
            why: {
                button: "Per què?",
                title: {
                    waitingForInitialization: "Per què espera la inicialització",
                    runs: "Per què s'executarà",
                    runsUnsigned: "Per què s'executarà sense signatures",
                    refused: "Per què es rebutjarà",
                },
                checks: "Comprovacions",
                check: "Comprovació",
                current: "Configuració actual",
                published: "Configuració publicada",
                verdict: "Resultat",
                allows: "Permet",
                blocks: "Bloqueja",
                deciding: "Comprovació decisiva",
                nextStep: "Següent pas:",
                signedBy: "Signat per {{names}}",
            },
            question: {
                initialization: "S’ha completat la inicialització requerida?",
                votingClose: "Aquesta obertura respecta el termini de tancament de la votació?",
                needsSignatures: "Aquesta acció necessita signatures?",
                covered: "Aquesta programació exacta és a la configuració signada?",
                unsignedClose: "Què passa amb un tancament sense signatures?",
                stricterCopy: "Difereixen la configuració actual i la publicada? Quina decideix?",
                defaults: "Ja hi ha alguna cosa publicada?",
            },
            check: {
                initialization: {
                    waiting:
                        "Cal completar les inicialitzacions exigides per la configuració actual i la publicada.",
                },
                votingClose: {
                    passed: "La votació es tanca a les {{closes_at}}; aquesta obertura no es pot executar en aquell moment ni després.",
                },
                needsSignatures: {
                    yes: "Sí, {{signatures}} signatures",
                    yes_one: "Sí, {{count}} signatura",
                    yes_other: "Sí, {{count}} signatures",
                    no: "No",
                },
                covered: {
                    overriddenBySignedPostRow:
                        "La configuració signada {{code}} utilitza l’obertura pròpia d’aquest lloc de votació, {{scheduled_event_id}}. L’obertura per a tot l’esdeveniment no s’aplica.",
                    yes: "Sí: aprovació {{code}}, sense canvis",
                    changed: "No: ha canviat des de l'aprovació {{code}}",
                    changedBy:
                        "No: editat el {{edited_at}} per {{edited_by}}, després de l'aprovació {{code}}",
                    notInApproval: "No: l'aprovació {{code}} no ho inclou",
                    noApproval: "Encara no hi ha cap configuració aprovada",
                    channelsChanged:
                        "No: els canals de votació de l'elecció han canviat des de l'aprovació {{code}}",
                    alreadyFired:
                        "No: aquesta transició de l'aprovació {{code}} ja s'ha executat el {{fired_at}}; tornar-la a executar necessita signatures",
                    late: "No: han passat més de 15 minuts des de {{scheduled_date}} (aprovació {{code}}); executar-la ara necessita signatures",
                },
                unsignedClose: {
                    refuse: "Rebutjar",
                    runAsSystem: "Executar com a sistema",
                },
                stricterCopy: {
                    same: "Totes dues són iguals",
                    currentStricter: "La configuració actual és més estricta: s'aplica ja",
                    currentLooser:
                        "La configuració actual és menys estricta: s'aplica després de la propera publicació aprovada",
                    combined: "Cadascuna és més estricta en un valor: s'apliquen totes dues",
                },
                defaults: {
                    published: "Publicat el {{published_at}}",
                    nothingPublished: "Res publicat: s'apliquen els valors per defecte",
                    noSnapshot:
                        "Publicat el {{published_at}}, abans que les publicacions desessin aquesta configuració: s'apliquen els valors per defecte",
                },
            },
            nextStep: {
                initialize:
                    "Completeu la inicialització requerida. El planificador ho tornarà a intentar abans del tancament de la votació.",
                closed: "Aquesta obertura no s’executarà després del tancament de la votació.",
                none: "No cal fer res.",
                publishAndApprove: "Publica i aprova la configuració.",
                requireConfigurationApproval:
                    "Fes que Aprovar la configuració requereixi signatures i, després, publica i aprova la configuració.",
                askSignersToOpen: "Demana als signants de l'elecció que obrin la votació.",
                askSignersToClose: "Demana als signants de l'elecció que tanquin la votació.",
            },
            applies: {
                tightens: "S'aplica ja a les accions manuals i programades.",
                loosens:
                    "S'aplica ja a les accions manuals; a les obertures i els tancaments programats, després de la propera publicació aprovada.",
                tightensAndLoosens:
                    "La seva part més estricta s'aplica ja a les accions manuals i programades; la seva part menys estricta s'aplica ja a les accions manuals i, a les obertures i els tancaments programats, després de la propera publicació aprovada.",
            },
        },
        messagingEvent: {
            tab: "Missatgeria",
            intro: "Els canals que els votants d'aquest esdeveniment poden triar per a codis i avisos, i el compte des del qual envia cadascun. Els comptes es gestionen a Configuració > Missatgeria.",
            readOnly:
                "Podeu veure aquesta configuració. Per canviar-la cal el permís messaging-config-write.",
            savingNote:
                "En desar també s'actualitzen els canals que les pàgines d'inscripció ofereixen a cada Post.",
            save: "Desa",
            saved: "S'ha desat la configuració de missatgeria.",
            saveRejected:
                "No s'ha desat la configuració de missatgeria. Corregiu els problemes indicats.",
            saveError: "No s'ha pogut desar la configuració de missatgeria.",
            accountLabel: "Compte de {{channel}}",
            notUsed: "Sense ús",
            missingAccount: "Compte no trobat",
            noAccount: "Afegiu primer un compte a Configuració > Missatgeria",
            missing: "Falta: {{blockers}}",
            purposeSwitch: "{{channel}}: {{purpose}}",
            sections: {
                channels: "Canals",
                templates: "Plantilles aprovades",
                posts: "Canals per Post",
                postsCount: "Canals per Post ({{count}} Posts)",
                delivery: "Estat del lliurament",
            },
            column: {
                channel: "Canal",
                account: "Envia des de",
                purpose: "Finalitat",
                language: "Idioma",
                template: "Plantilla del proveïdor",
                status: "Estat",
                post: "Post",
                key: "Tipus de missatge o plantilla",
                providerLanguage: "Idioma del proveïdor",
                voters: "Votants que el fan servir",
                sent24h: "Enviats, últimes 24 h",
                sent24hHelp:
                    "Cada missatge amb l'últim intent en les darreres 24 hores, en qualsevol estat, inclosos els fallits. Les columnes d'estat compten tots els missatges de l'esdeveniment.",
            },
            outOfWindow: {
                utility:
                    "Fora de la finestra de 24 hores, {{channel}} envia els avisos amb la plantilla d'utilitat aprovada vinculada als avisos a Plantilles aprovades.",
            },
            messageTypes: {
                otp: "Codi de verificació",
                otl: "Enllaç d’accés",
                enrollmentAccepted: "Inscripció acceptada",
                enrollmentAcceptedKiosk: "Inscripció acceptada (quiosc)",
                enrollmentPending: "Inscripció pendent d’aprovació",
                enrollmentRejected: "Inscripció rebutjada",
                passwordReset: "Restabliment de contrasenya",
                temporaryPassword: "Contrasenya temporal",
                contactChanged: "Mètode de contacte canviat",
            },
            templates: {
                empty: "Trieu un compte que enviï plantilles aprovades, com ara WhatsApp, Viber o Messenger, per vincular-ne aquí les plantilles.",
                help: "Trieu un tipus de missatge del sistema o un àlies de Plantilles. Deixeu-lo buit per utilitzar la plantilla aprovada per defecte per a aquest propòsit. Idioma és l'idioma del votant. Plantilla del proveïdor és el nom o l'ID de la plantilla al proveïdor. Idioma del proveïdor és el codi del proveïdor per a aquesta plantilla quan difereix de l'idioma del votant: WhatsApp necessita el codi exacte de la plantilla aprovada, com ara en_US.",
                order: "Per a cada missatge guanya la fila més específica: la fila del missatge en l'idioma del votant, després la fila del missatge en qualsevol idioma, després la predeterminada del propòsit en l'idioma del votant i, finalment, qualsevol predeterminada del propòsit.",
                noneRequired:
                    "{{channel}} només envia plantilles aprovades. Afegiu almenys una plantilla predeterminada per a cada propòsit en ús.",
                noneOptional:
                    "No hi ha plantilles vinculades per a {{channel}}. Només calen per enviar avisos fora de la finestra de conversa.",
                row: "Plantilla {{position}} de {{channel}}",
                keyDefault: "Predeterminada per a aquest propòsit",
                add: "Afegeix una plantilla de {{channel}}",
                remove: "Treu la plantilla {{position}} de {{channel}}",
                incomplete:
                    "Indiqueu l'idioma i la plantilla del proveïdor, o traieu aquesta fila.",
                approval: {
                    APPROVED: "Aprovada",
                    NOT_APPROVED: "No aprovada",
                    NOT_CHECKED: "Aprovació no comprovada",
                },
            },
            posts: {
                noChannels: "Activeu codis o avisos en un canal per triar els canals de cada Post.",
                help: "La inscripció mostra als votants de cada Post els canals marcats aquí.",
                restricted: "{{count}} Posts ofereixen menys dels {{total}} canals.",
                allChannels:
                    "Tots els Posts ofereixen els {{total}} canals; desmarqueu un canal al Post on no funcioni.",
                search: "Cerca Posts",
                cell: "{{post}}: {{channel}}",
                showing: "Es mostren {{shown}} de {{total}} Posts. Cerqueu per trobar-ne d'altres.",
            },
            delivery: {
                notConfigured: "Aquest esdeveniment no l'ofereix",
                empty: "No s'utilitza cap canal.",
                help: "Els recomptes són per missatge, segons l'estat del seu darrer intent. Acceptat vol dir que el proveïdor ha acceptat el missatge, no que el votant l'hagi rebut. Desconegut vol dir que el lliurament encara no està confirmat; passades 24 hores es mostra com a Sense resoldre, mai com a fallit. Un compte sense informes de lliurament mostra el lliurament com a no disponible.",
                loadError: "No s'han pogut carregar els recomptes de missatges.",
                noReceipts:
                    "Aquest compte no rep informes de lliurament, així que no es pot mostrar el lliurament.",
                showFailed: "Mostra els missatges fallits de {{channel}} a Registres",
                noChannelHelp:
                    "Votants sense cap canal de contacte registrat. Els seus avisos fallen i mai no es compten en cap canal.",
                showFailedNoChannel:
                    "Mostra a Registres els missatges fallits dels votants sense canal de contacte",
            },
            error: {
                UNSUPPORTED_VERSION:
                    "Aquesta configuració utilitza la versió {{version}}, que no s'admet.",
                DUPLICATE_CHANNEL: "{{channel}} està configurat més d'un cop.",
                UNKNOWN_ACCOUNT: "El compte de {{channel}} ja no existeix. Trieu un altre compte.",
                ACCOUNT_OF_ANOTHER_TENANT: "El compte seleccionat pertany a un altre inquilí.",
                ACCOUNT_CHANNEL_MISMATCH:
                    "El compte seleccionat no envia missatges de {{channel}}.",
                PURPOSE_NOT_READY:
                    "{{channel}} encara no pot enviar {{purpose}}. Falta: {{blockers}}.",
                TEMPLATE_NOT_APPROVED:
                    "La plantilla de {{channel}} per a {{purpose}} en {{language}} no està aprovada pel proveïdor.",
                TEMPLATE_BUTTON_WITHOUT_VALUE:
                    "Un botó de la plantilla de {{channel}} per a {{purpose}} en {{language}} no té valor.",
                OUT_OF_WINDOW_NOT_SUPPORTED:
                    "{{channel}} no pot enviar fora d'una finestra de conversa amb aquest compte: no té finestra de conversa o els seus avisos ja necessiten una plantilla.",
                ELECTION_CHANNEL_NOT_ENABLED:
                    "{{election}} ofereix {{channel}}, que aquest esdeveniment no utilitza.",
                UNKNOWN_ELECTION: "{{election}} no és una elecció d'aquest esdeveniment.",
                UTILITY_TEMPLATE_MISSING:
                    "Els avisos de {{channel}} fora de la finestra de 24 hores necessiten la plantilla d'utilitat aprovada. Vinculeu-la als avisos a Plantilles aprovades.",
            },
            noReadPermission: "Per veure aquesta configuració cal el permís messaging-config-read.",
            chooseAccount: "Trieu primer un compte.",
            needsSavingAgain: "Cal tornar a desar la configuració.",
            needsSavingAgainHelp:
                "Es va copiar de l'emmagatzematge anterior i no va superar les comprovacions que fa un desament. Corregiu els problemes que es mostren i torneu-la a desar.",
            missingTemplates: {
                title: "Alguns missatges no arribaran als votants",
                channel:
                    "{{channel}} només envia plantilles aprovades i no en té cap per a: {{messages}}. Els votants que fan servir {{channel}} no rebran aquests missatges.",
                help: "Afegiu una plantilla per a cadascun a Plantilles aprovades, o una de predeterminada per al propòsit. La predeterminada s'utilitza per a cada missatge sense plantilla pròpia, de manera que els seus marcadors han de servir per a tots.",
            },
        },
        messaging: {
            providerChoice: {
                accountsSimulated:
                    "Els comptes marcats com a Proveïdor local envien missatges simulats.",
                local: "Proveïdor local",
                real: "Proveïdor real",
                useLocal: "Fes servir el proveïdor local",
                forced: "Aquest desplegament està configurat per enviar tots els missatges a través del proveïdor local.",
                forcedChannel:
                    "Aquest desplegament fa servir el proveïdor local per a aquest canal",
                accountSelected: "Aquest compte està configurat per utilitzar el proveïdor local.",
                forcedChannels:
                    "Aquest desplegament utilitza el proveïdor local per a {{channels}}.",
                statusUnavailable:
                    "No s’ha pogut comprovar si aquest desplegament requereix el proveïdor local.",
                switchNeedsCredentials: "El canvi requereix credencials",
                keepCurrent: "Mantén el proveïdor actual",
            },
            channel: {
                EMAIL: "Correu electrònic",
                SMS: "SMS",
                WHATSAPP: "WhatsApp",
                VIBER: "Viber",
                MESSENGER: "Facebook Messenger",
            },
            provider: {
                AWS_SES: "Amazon SES",
                SMTP: "Servidor SMTP",
                AWS_SNS: "Amazon SNS",
                WHATSAPP_CLOUD_API: "WhatsApp Cloud API (Meta)",
                MESSENGER_SEND_API: "Messenger Platform (Meta)",
                VIBER_INFOBIP: "Viber Business Messages (Infobip)",
                WHATSAPP_INFOBIP: "WhatsApp Business (Infobip)",
                CONSOLE: "Consola (ja no és compatible)",
                HTTP_API: "API HTTP personalitzada (ja no és compatible)",
            },
            purpose: {
                OTP: "Codis",
                NOTICE: "Avisos",
            },
            state: {
                QUEUED: "En cua",
                ACCEPTED: "Acceptat",
                DELIVERED: "Lliurat",
                FAILED: "Fallit",
                UNKNOWN: "Desconegut",
                UNRESOLVED: "Sense resoldre",
            },
            stateHelp: {
                QUEUED: "Pendent de lliurar al proveïdor.",
                ACCEPTED:
                    "El proveïdor ha acceptat el missatge. Això no vol dir que el votant l'hagi rebut.",
                DELIVERED: "El proveïdor ha informat que el missatge s'ha lliurat.",
                FAILED: "El proveïdor ha confirmat que el missatge no s'ha lliurat.",
                UNKNOWN: "El lliurament encara no està confirmat.",
                UNRESOLVED:
                    "No s'ha pogut confirmar el lliurament en 24 hores. Això no vol dir que hagi fallat.",
            },
            blocker: {
                UNCHECKED: "Sense comprovar per al número, la pàgina o el remitent actuals",
                NOT_CONNECTED: "Sense connexió",
                UNSUPPORTED_PURPOSE: "Aquest proveïdor no ho admet",
                NEEDS_PROVIDER_APPROVAL: "Necessita l'aprovació del proveïdor",
                NEEDS_PRODUCTION_ACCESS: "Necessita accés de producció",
                NEEDS_APPROVED_TEMPLATE: "Necessita una plantilla aprovada",
                UNSUPPORTED_PROVIDER: "Proveïdor no compatible: substituïu aquest compte",
                CALLBACK_NOT_CONFIGURED: "Adreça de retorn no configurada",
                FAKE_PROVIDER_NOT_CONFIGURED: "Aquest desplegament no té cap proveïdor local",
                REPORT_CREDENTIALS_MISSING: "Credencials d'informes no generades",
            },
            readiness: {
                connected: "Connectat",
                notConnected: "Sense connexió",
                readyOtp: "A punt per a codis",
                readyNotice: "A punt per a avisos",
                notReady: "No està a punt",
                lastCheck: "Comprovat {{date}}",
                neverChecked: "Encara no comprovat",
            },
            approval: {
                PENDING: "Pendent d'aprovació del proveïdor",
                CONFIRMED: "Aprovació del proveïdor confirmada",
            },
            credential: {
                ACCESS_TOKEN: "Testimoni d'accés",
                APP_SECRET: "Secret de l'aplicació",
                VERIFY_TOKEN: "Testimoni de verificació",
                API_KEY: "Clau d'API",
                SMTP_PASSWORD: "Contrasenya",
                AWS_ACCESS_KEY_ID: "ID de clau d'accés d'AWS",
                AWS_SECRET_ACCESS_KEY: "Clau d'accés secreta d'AWS",
                REPORT_USERNAME: "Usuari d'informes",
                REPORT_PASSWORD: "Contrasenya d'informes",
            },
            deliveryUnavailable: "Lliurament no disponible",
            templateButtons: {
                title: "Botons de la plantilla",
                help: "Els valors amb què s'envien els botons de la plantilla, en l'ordre en què hi apareixen. {{code}} se substitueix pel codi que s'envia.",
                choice: {
                    DEFAULT: "Predeterminats per al propòsit",
                    CUSTOM: "Definits per a aquesta plantilla",
                },
                type: "Tipus de botó",
                parameter: "Valor",
                add: "Afegeix un botó",
                remove: "Treu el botó",
                none: "Sense botons",
                required: "Introduïu un valor",
                types: {
                    URL: "URL (copiar el codi o enllaç)",
                    QUICK_REPLY: "Resposta ràpida",
                },
            },
            templates: {
                noMethod: "Tria almenys un mètode per a la plantilla.",
                parameters: "Paràmetres de la plantilla",
                parametersHelp:
                    "Què omple cada marcador de la plantilla aprovada, en ordre, com ara user.first_name o vote_url. Per a una plantilla amb paràmetres amb nom escriviu @nom=valor, com ara @first_name=user.first_name; qualsevol altra entrada és posicional.",
                parameter: "Paràmetre {{position}}",
                removeParameter: "Treu el paràmetre {{position}}",
                addParameter: "Afegeix un paràmetre",
                noAccount:
                    "Encara no hi ha cap compte de {{channel}}. Afegeix-ne un a Configuració > Missatgeria per veure quins idiomes estan aprovats.",
                account: "Compte",
                approvalTitle: "Plantilles aprovades",
                language: "Idioma",
                approvalFor: "Aprovada per a {{purpose}}",
                approved: "Aprovada",
                notApproved: "No aprovada",
                approvalHelp:
                    "Les aprovacions venen del proveïdor i s'actualitzen amb la comprovació de connexió del compte.",
                messengerIntro:
                    "En les 24 hores següents a l'últim missatge del votant, Messenger envia el text següent.",
                messengerMessage: "Missatge dins de les 24 hores",
                messengerWindow:
                    "Un destinatari de Messenger desat no és permís per enviar. Fora de la finestra de 24 hores aquest avís s'envia amb la plantilla d'utilitat aprovada indicada a sota o vinculada a l'esdeveniment electoral; sense ella no s'envia, i la fallada es mostra amb el motiu. Els missatges d'utilitat necessiten el permís page_utility_messaging i una plantilla UTILITY aprovada a la pàgina.",
                intro: {
                    WHATSAPP:
                        "WhatsApp només envia plantilles que Meta ha aprovat per al compte de WhatsApp Business. El missatge ha de coincidir amb la plantilla aprovada; tria què omple els seus paràmetres.",
                    VIBER: "Un compte de Viber envia plantilles aprovades pel soci de Viber o text lliure. Amb plantilles aprovades, el missatge ha de coincidir amb la plantilla; tria què omple els seus paràmetres. Amb text lliure, el text de sota s'envia tal qual.",
                },
                approvedWording: "Text aprovat",
                approvedWordingHelp:
                    "Una còpia de la plantilla aprovada, feta servir com a previsualització. Canviar-la aquí no canvia el que envia el proveïdor.",
                buttonsHelp:
                    "Els fa servir WhatsApp a través d'Infobip amb la plantilla del proveïdor de dalt. Sense aquesta, s'usen la plantilla de l'esdeveniment i els seus botons.",
                viberWording: "Text",
                viberWordingHelp:
                    "Un compte que envia text lliure envia aquest text tal qual. Amb plantilles aprovades és una còpia de la plantilla, usada com a vista prèvia, i no canvia el que s'envia.",
                sendsWrittenText:
                    "Aquest compte envia text lliure: el text de dalt s'envia tal qual i no necessita cap plantilla aprovada.",
                providerTemplateTitle: "Plantilla del proveïdor",
                providerTemplateHelp:
                    "Opcional. El nom o l'ID de la plantilla aprovada al proveïdor. Si és buit, s'utilitza la plantilla de l'esdeveniment electoral vinculada a l'àlies d'aquesta plantilla, o la predeterminada de l'esdeveniment per al propòsit.",
                providerTemplate: "Nom o ID de la plantilla del proveïdor",
                providerLanguage: "Codi d'idioma del proveïdor",
                providerLanguageHelp: {
                    WHATSAPP:
                        "Utilitzeu el codi d’idioma exacte de la plantilla de WhatsApp aprovada, com ara en o en_US. Només cal un codi regional si la plantilla es va aprovar amb aquest codi.",
                    VIBER: "El codi d'idioma amb què el proveïdor de Viber coneix la plantilla, quan el necessita.",
                    MESSENGER:
                        "El codi d'idioma de la plantilla d'utilitat aprovada, com ara en_US.",
                },
                noReadPermission: "Per veure els comptes cal el permís messaging-config-read.",
            },
            send: {
                eachVoter: "El canal de cada votant",
                eachVoterHelp:
                    "Cada votant rep un missatge pel seu propi canal. Si el lliurament falla, es torna a intentar pel mateix canal i la fallada es mostra a la pestanya Missatgeria de l'esdeveniment. El lliurament sense confirmar es mostra com a Desconegut.",
                channelColumn: "Canal",
                sendsFrom: "S'envia des de",
                noAccount: "Sense compte",
                missingContent: "Aquesta notificació no té contingut per a {{channels}}.",
                approvedTemplateHelp:
                    "Les plantilles de {{channel}} estan aprovades pel proveïdor, de manera que el text, la plantilla del proveïdor i l’idioma no es poden canviar aquí. Trieu una altra plantilla desada per utilitzar un altre contingut aprovat.",
                voters: "Votants",
                environment: "El remitent per defecte de la instal·lació",
                noNoticeChannels:
                    "La configuració de missatgeria d'aquest esdeveniment no activa els avisos per a cap canal, així que cap votant rebria aquesta notificació. Activeu els avisos d'un canal a la pestanya Missatgeria de l'esdeveniment.",
                noReadPermission:
                    "Per mostrar el canal de cada votant cal el permís messaging-config-read. Cada votant rep igualment la notificació pel seu propi canal.",
            },
            audience: {
                notOfferedRow:
                    "Cap Post d'aquests votants no ofereix aquest canal per als avisos, de manera que cap d'ells no el rep: {{reason}}.",
                willSend: "Rebran la notificació: {{willSend}}",
                selectedTimedOut:
                    "Comptar els votants seleccionats ha trigat massa, de manera que no es mostren recomptes. Cada votant rep igualment la notificació pel seu propi canal.",
                notSent: "No s'envia",
                deletedAccount: "Compte eliminat",
                notOffered: "{{notOffered}} d'ells no el reben: {{reason}}.",
                noAccountHelp:
                    "Cap compte no envia per aquest canal, així que els avisos d'aquests votants fallen: {{reason}}.",
                noChannelHelp:
                    "Aquests votants no tenen cap canal de contacte registrat. No reben res, i cadascun apareix com a fallit: {{reason}}.",
                total: "Votants d'aquesta audiència: {{total}}",
                loadError:
                    "No s'ha pogut carregar el nombre de votants. Cada votant rep igualment la notificació pel seu propi canal.",
            },
            voterCount: {
                countedAt: "Comptat: {{time}}.",
                never: "Encara no s'ha comptat.",
                pending: "Hi ha un recompte en curs.",
                timedOut: "El darrer recompte ha trigat massa i s'ha aturat.",
                failed: "El darrer recompte ha fallat.",
                previous: "Els recomptes que es mostren són de l'anterior.",
                recount: "Torna a comptar",
                recountAsked: "S'ha demanat un recompte. Els recomptes s'actualitzaran quan acabi.",
                recountAlreadyAsked: "Ja hi ha un recompte en curs.",
                recountError: "No s'ha pogut demanar el recompte.",
                loadError: "No s'han pogut carregar els recomptes de votants.",
            },
            volumes: {
                title: "Volums mensuals",
                intro: "Intents lliurats a un proveïdor cada mes, per canal, compte d'enviament, país de destinació i categoria de facturació, per conciliar les factures dels proveïdors. Cada intent compta el mes en què es va fer, de manera que un reintent torna a comptar. La categoria de facturació és la prevista en enviar, o la que ha informat el proveïdor; si un intent és facturable és el que ha informat el proveïdor. No es mostren preus.",
                month: "Mes",
                monthHelp: "Els mesos es compten en UTC.",
                loading: "S'estan carregant els volums mensuals",
                loadError: "No s'han pogut carregar els volums.",
                empty: "No s'ha lliurat cap intent a un proveïdor el {{month}}.",
                noPermission:
                    "Per veure els volums cal el permís messaging-account-read o messaging-config-read.",
                notReported: "Sense informar",
                deploymentOrDeleted: "Remitent de la instal·lació o un compte eliminat",
                category: {
                    AUTHENTICATION: "Autenticació",
                    UTILITY: "Utilitat",
                    SERVICE: "Servei",
                    TRANSACTIONAL: "Transaccional",
                    EMAIL: "Correu electrònic",
                },
                billableYes: "Facturable",
                billableNo: "No facturable",
                total: "Tots els intents",
                column: {
                    account: "Enviat des de",
                    country: "País de destinació",
                    category: "Categoria de facturació",
                    billable: "Facturable",
                    messages: "Intents",
                },
            },
            voter: {
                listChannel: "Canal de missatgeria",
                title: "Missatgeria",
                notSet: "Sense definir",
                channel: "Canal",
                destination: "S'envia a",
                messengerPage: "Pàgina de Messenger",
                consent: "Consentiment",
                lastFailure: "Darrera fallada",
                noFailure: "Cap",
                failureNeedsPermission: "Es mostra amb el permís messaging-config-read.",
                noChannel: "Sense contacte registrat",
                notConfirmed: "Lliurament no confirmat",
                notConfirmedHelp:
                    "El darrer missatge el lliurament del qual encara no està confirmat. Al cap de 24 hores es mostra com a Sense resoldre, cosa que no vol dir que hagi fallat.",
            },
            logs: {
                channel: "Canal",
                status: "Estat",
                statusAsLogged:
                    "L'estat quan es va escriure l'entrada; l'estat actual necessita el permís messaging-config-read.",
            },
            stats: {
                sent: {
                    WHATSAPP: "Missatges de WhatsApp enviats",
                    VIBER: "Missatges de Viber enviats",
                    MESSENGER: "Missatges de Messenger enviats",
                },
            },
            reason: {
                REAL_CREDENTIALS_CHECK:
                    "Les credencials reals només es poden comprovar amb el proveïdor real",
                CANDIDATE_REFUSED:
                    "Les noves credencials no s'han connectat: es mantenen les anteriors",
                ACCOUNT_IN_USE:
                    "La fan servir els paràmetres de missatgeria d'un esdeveniment electoral: traieu-la d'allà primer",
                NUMBER_CHANGED:
                    "Un votant ha canviat el número de WhatsApp: demaneu-li que torni a verificar el contacte",
                IDENTITY_CHANGED:
                    "La identitat d'enviament del compte ha canviat: es torna a comprovar",
                TEMPLATES_NOT_READ: "No s'han pogut llegir les plantilles del proveïdor",
                PARTNER_LOGIN_REFUSED: "Infobip ha rebutjat la clau d'API del compte",
                NO_PAGES_MESSAGING: "El testimoni de la pàgina no té el permís pages_messaging",
                NOT_SUBSCRIBED: "L'aplicació no està subscrita a la pàgina",
                NUMBER_STATUS_NOT_READ: "No s'ha pogut llegir l'estat del número",
                CALLBACK_NOT_CONFIGURED: "Adreça de retorn no configurada",
                FAKE_PROVIDER_NOT_CONFIGURED: "Aquest desplegament no té cap proveïdor local",
                UNSUPPORTED_PROVIDER: "Proveïdor no compatible: substituïu aquest compte",
                CREDENTIALS_FOLLOW_ENDPOINT:
                    "Torneu a introduir les credencials per a la nova adreça",
                NO_CONTACT_CHANNEL: "Sense canal de contacte",
                NOT_RETRYABLE_NO_TEMPLATE:
                    "No es pot tornar a intentar: no hi ha cap plantilla desada",
                CHANNEL_NOT_OFFERED_FOR_NOTICES: "Canal no oferit per a avisos",
                CHANNEL_NOT_OFFERED_FOR_CODES: "Canal no oferit per a codis",
                NO_CONTENT_FOR_CHANNEL: "Sense contingut per al canal",
                NO_ACCOUNT_FOR_CHANNEL: "Sense compte d'enviament per al canal",
                INVALID_DESTINATION: "Destinació no vàlida per al canal",
                NOT_RETRYABLE_PROTECTED_FIELDS: "No es pot reintentar: conté camps protegits",
                REPORTED_TOO_LATE: "Notificat massa tard per reintentar",
                CHANNEL_CHANGED: "El canal del votant ha canviat: no es reintenta",
                WORKER_STOPPED_BEFORE_SENDING: "El procés s'ha aturat abans d'enviar",
                WORKER_STOPPED_AFTER_SENDING:
                    "El procés s'ha aturat abans de registrar el resultat",
                CODE_EXPIRED_BEFORE_SENDING: "El codi ha caducat abans que es pogués enviar",
                CODE_EXPIRED_UNCONFIRMED: "El codi ha caducat abans de confirmar-ne el lliurament",
                CODE_REPLACED_UNCONFIRMED:
                    "S'ha enviat un codi més recent abans de confirmar aquest",
                CAPACITY_BUSY: "No enviat: el compte ha estat al seu límit d'enviament massa temps",
                PROVIDER_ANSWER_LATE:
                    "El proveïdor no ha respost a temps: potser s'ha enviat el missatge",
                UNRESOLVED: "No s'ha pogut confirmar el lliurament",
                SELECTED_WITHOUT_VOTERS: "Seleccioneu almenys un votant",
                WRONG_RECIPIENT_KIND: "La destinació no és del tipus al qual envia aquest canal",
                UNSUPPORTED_PURPOSE: "El proveïdor no envia aquest tipus de missatge",
                MISSING_APPROVED_TEMPLATE: "No hi ha cap plantilla aprovada per a aquest missatge",
                OUTSIDE_CONVERSATION_WINDOW: "Fora de la finestra de conversa",
                DESTINATION_NOT_ALLOWED: "Aquest compte no envia al país de la destinació",
                CODE_EXPIRED: "El codi ha caducat",
                MISSING_CODE: "No hi ha cap codi per enviar",
                ENDPOINT_NOT_HTTPS: "L'adreça del proveïdor ha de començar per https://",
                PROVIDER_CODE: "Codi d'error del proveïdor {{code}}",
                CHECK_DROPPED: "El compte ha canviat mentre es comprovava: torneu-lo a comprovar",
                ACCOUNT_NOT_READY: "No enviat: el compte no està llest ({{blocker}})",
                PROVIDER_UNREACHABLE: "No s'ha pogut contactar amb el proveïdor",
                PROVIDER_STATUS: "El proveïdor ha respost amb l'estat {{status}}",
                MISSING_CREDENTIAL: "Falta la credencial: {{credential}}",
                PROVIDER_CHECK_FAILED: "La comprovació del proveïdor ha fallat: {{detail}}",
                NUMBER_STATUS: "L'estat del número és {{status}}",
                NUMBER_NAME_STATUS: "El nom visible del número és {{status}}",
                NUMBER_IN_SANDBOX: "El número és en mode sandbox",
                NUMBER_NOT_VERIFIED: "El codi del número no està verificat",
                SMS_SANDBOX: "El compte és al sandbox d'SMS",
                SES_SANDBOX: "El compte és al sandbox de SES",
                SES_SENDING_DISABLED: "L'enviament està desactivat per a aquest compte",
                SMTP_REFUSED: "El servidor SMTP no és accessible o ha rebutjat les credencials",
                TOKEN_INVALID: "El token d'accés no és vàlid o ha caducat",
                TOKEN_CANNOT_SEND: "El token d'accés no té el permís per enviar",
                TOKEN_NOT_CHECKED: "No s'ha pogut comprovar el token d'accés",
                APP_SECRET_REFUSED: "Meta ha rebutjat el secret de l'aplicació",
                APP_SECRET_NOT_CHECKED: "No s'ha pogut comprovar el secret de l'aplicació",
                RETRY_NOT_PREPARED:
                    "No es pot reintentar: no s'ha pogut tornar a preparar el missatge",
                NOT_THE_VOTERS_CHANNEL: "No és el canal del votant",
                REPORT_CREDENTIALS_MISSING:
                    "Genereu les credencials d'informes i creeu la subscripció d'Infobip",
                CALLBACK_NOT_HTTPS: "L'adreça de retorn ha de ser https",
                UNKNOWN_ACCOUNT:
                    "Aquest compte ja no existeix: pot ser que s'hagi suprimit en una altra pestanya. Torneu a carregar la llista.",
                INTERNAL_ERROR:
                    "El servidor no ha pogut completar la sol·licitud. Torneu-ho a provar més tard.",
                VERIFY_TOKEN_GENERATED:
                    "El testimoni de verificació el genera el sistema; no s'introdueix",
                CREDENTIAL_GENERATED: "{{credential}}: el genera el sistema; no s'introdueix",
                CREDENTIAL_NOT_USED: "Els comptes de {{provider}} no fan servir {{credential}}",
                CREDENTIAL_EMPTY: "{{credential}} no pot estar buit",
                NO_REPORT_CREDENTIALS:
                    "Els comptes de {{provider}} no tenen credencials d'informes",
                UNKNOWN_AUDIENCE: "Selecció de destinataris desconeguda",
                INVALID_MONTH: "El mes s'ha d'escriure com a AAAA-MM",
                INVALID_SUPPORT_REFERENCE: "No és una referència de suport",
                MESSENGER_PAGE_CHANGED:
                    "No enviat: el votant està connectat a una altra pàgina de Messenger",
            },
        },
        messagingAccounts: {
            status: {
                title: "Estat al proveïdor",
                daily: "Els comptes es comproven un cop al dia i cada vegada que comproveu la connexió.",
                unchecked:
                    "El número, la pàgina o el remitent han canviat des de l'última comprovació. Fins que el compte no es torni a comprovar, els codis i els avisos que hi passin fallen per no estar llest; el missatge de prova sí que s'envia.",
                notReported: "No informat",
                yes: "Sí",
                no: "No",
                token: "Testimoni d'accés",
                tokenExpires: "Vàlid · caduca el {{date}}",
                tokenNoExpiry: "Vàlid · no caduca",
                tokenInvalid: "No vàlid",
                missingScopes: "Falten permisos: {{scopes}}",
                numberStatus: "Estat del número",
                nameStatus: "Nom visible: {{status}}",
                qualityRating: "Qualificació de qualitat",
                quality: {
                    GREEN: "Alta",
                    YELLOW: "Mitjana",
                    RED: "Baixa",
                    UNKNOWN: "Desconeguda",
                },
                messagingLimit: "Límit de missatges",
                pagesMessaging: "Permís per enviar (pages_messaging)",
                subscribed: "Aplicació subscrita a la pàgina",
                getStarted: "Botó Comença",
                getStartedMissing:
                    "Sense el botó, els votants que mai no han escrit a la pàgina no poden iniciar la conversa que els porta el codi.",
                partnerLogin: "Accés del soci",
                appSecret: "Secret de l'aplicació",
                notChecked: "No s'ha pogut comprovar",
                numberQualityWarning:
                    "Un avís de qualitat de Meta: el número continua enviant, però una qualitat baixa pot reduir-ne el límit de missatges.",
                accepted: "Acceptat",
                refused: "Rebutjat",
                callback: "Adreça de retorn",
                callbackReady: "Configurada",
                approvalFromCheck: "Informada per la comprovació del proveïdor",
                approvalEntered:
                    "Introduïda per un administrador: la comprovació del proveïdor no la va informar",
                approvalEnteredHelp:
                    "Només s'utilitza fins que la comprovació del proveïdor informi de l'aprovació.",
                templates: {
                    title: "Plantilles al proveïdor",
                    none: "Sense plantilles",
                    name: "Plantilla",
                    language: "Idioma",
                    category: "Categoria",
                    status: "Estat",
                    entered:
                        "Les plantilles de Viber les introdueix un administrador a Plantilles aprovades: el soci no té API per a l'aprovació de plantilles.",
                },
                templateCategory: {
                    AUTHENTICATION: "Autenticació",
                    UTILITY: "Utilitat",
                    MARKETING: "Màrqueting",
                },
                templateStatus: {
                    APPROVED: "Aprovada",
                    PENDING: "En revisió",
                    REJECTED: "Rebutjada",
                    PAUSED: "En pausa",
                    DISABLED: "Desactivada",
                },
                numberChanges: {
                    title: "Votants que han canviat el número de WhatsApp",
                    description:
                        "WhatsApp ha informat d'aquests canvis de número. Demaneu a aquests votants que tornin a verificar el contacte; no s'ha canviat res automàticament.",
                    item: "{{old}} va canviar a {{new}} el {{date}}.",
                    voters: "Votants: {{voters}}",
                    noVoters:
                        "Cap votant no ha rebut missatges d'aquest compte al número anterior.",
                },
            },
            tab: "MISSATGERIA",
            description:
                "Comptes que envien als votants els seus codis i avisos. Cada esdeveniment electoral tria el compte de cada canal; els esdeveniments nous comencen amb el compte predeterminat.",
            list: {
                title: "Comptes d'enviament",
                add: "Afegeix un compte",
                loading: "S'estan carregant els comptes",
                loadError: "No s'han pogut carregar els comptes d'enviament.",
                empty: "Encara no hi ha comptes d'enviament.",
            },
            column: {
                channel: "Canal",
                name: "Compte",
                sender: "Envia com a",
                provider: "Proveïdor",
                default: "Predeterminat",
                isDefault: "Compte predeterminat",
                lastCheck: "Darrera comprovació",
                actions: "Accions",
            },
            action: {
                edit: "Edita",
                editNamed: "Edita {{name}}",
                view: "Mostra",
                viewNamed: "Mostra {{name}}",
                check: "Comprova la connexió",
                checkNamed: "Comprova la connexió de {{name}}",
                test: "Envia un missatge de prova",
                testNamed: "Envia un missatge de prova des de {{name}}",
                delete: "Suprimeix",
                deleteNamed: "Suprimeix {{name}}",
            },
            check: {
                done: "S'ha comprovat {{name}}. El seu estat està actualitzat.",
                error: "No s'ha pogut comprovar {{name}}.",
            },
            delete: {
                refused: "El compte no s'ha eliminat: {{reason}}",
                title: "Suprimeix el compte",
                body: "Voleu suprimir {{name}}? Els esdeveniments electorals que l'utilitzen deixaran d'enviar pel seu canal.",
                success: "Compte suprimit",
                error: "No s'ha pogut suprimir el compte.",
            },
            editor: {
                addTitle: "Afegeix un compte",
                editTitle: "Edita el compte de {{channel}}",
                subtitle:
                    "Els votants reben codis i avisos d'aquest compte als canals que l'utilitzen.",
                channel: "Canal",
                provider: "Proveïdor",
                save: "Desa",
                cancel: "Cancel·la",
                close: "Tanca",
                channelHelp: "No es pot canviar després de crear el compte.",
                saveAnyway: "Desa igualment",
                saveAnywayHelp:
                    "Desa igualment desa les noves credencials sense comprovar-les amb el proveïdor. El compte queda com està fins que es torni a comprovar: comproveu-lo quan es pugui contactar amb el proveïdor.",
            },
            field: {
                name: "Nom del compte",
                from_address: "Adreça del remitent",
                from_name: "Nom del remitent",
                region: "Regió d'AWS",
                notification_topic_arn: "Tema de notificacions de lliurament (ARN de SNS)",
                server_url: "Servidor i port",
                sender_id: "ID del remitent",
                origination_number: "Número d'origen",
                business_account_id: "ID del compte de WhatsApp Business",
                phone_number_id: "ID del número de telèfon",
                display_phone_number: "Número",
                display_name: "Nom visible",
                api_version: "Versió de Graph API",
                page_id: "ID de la pàgina de Facebook",
                page_name: "Nom de la pàgina",
                page_username: "Nom d'usuari de la pàgina",
                base_url: "URL base de l'API",
                sender_number: "Número del remitent",
                sender: "Nom del remitent",
                provider_approval: "Aprovació del proveïdor",
                is_default:
                    "Compte de {{channel}} predeterminat per a nous esdeveniments electorals",
                api_base_url: "URL base de Graph API",
            },
            fieldHelp: {
                from_address:
                    "L'adreça que veuen els votants. El seu domini ha d'estar verificat amb el proveïdor.",
                notification_topic_arn:
                    "El tema de SNS on SES publica els esdeveniments de lliurament i rebot. Es rebutgen les notificacions de qualsevol altre tema.",
                sender_id: "Fins a 11 lletres i dígits. Alguns països n'exigeixen el registre.",
                origination_number:
                    "S'utilitza en lloc de l'ID del remitent on un país exigeix un número.",
                phone_number_id: "El número des del qual s'envien els missatges.",
                display_name: "El nom visible que Meta ha aprovat per al número.",
                page_username:
                    "S'utilitza a l'enllaç m.me que els votants obren per obtenir el codi.",
                api_version: "Per exemple, v23.0.",
                base_url: "L'URL base de l'API d'Infobip del compte.",
                sender_number:
                    "El número de WhatsApp registrat a Infobip, en format internacional, com ara 447796344125.",
                sender: "El remitent aprovat que veuen els votants.",
                provider_approval:
                    "Meta només permet missatges de WhatsApp de governs mitjançant un acord aprovat. Trieu Aprovació del proveïdor confirmada quan Meta l'hagi aprovat per a aquest compte; fins aleshores no s'hi poden activar codis ni avisos.",
                api_base_url:
                    "Només quan la Graph API no és la de Meta, com ara el punt d'accés d'un proveïdor de solucions. Buit utilitza la de Meta.",
            },
            error: {
                REQUIRED: "Obligatori",
                NOT_A_COUNT: "Introduïu un nombre enter",
                AT_LEAST_ONE: "Introduïu 1 o més",
                OTP_ABOVE_TOTAL: "No pot superar els missatges per segon",
                INVALID_CALLING_CODE:
                    "Introduïu prefixos telefònics de país d'1 a 3 dígits, com 63",
                DUPLICATE_LANGUAGE: "Aquest idioma ja té una plantilla per a aquest propòsit",
                NOT_A_URL: "Introduïu una adreça que comenci per https://",
                UNSUPPORTED_PROVIDER: "Proveïdor no compatible: substituïu aquest compte",
                CREDENTIALS_FOLLOW_ENDPOINT:
                    "Torneu a introduir les credencials per a la nova adreça",
            },
            warning: {
                pageChangeCount:
                    "Votants connectats a {{page}} que s'hauran de tornar a connectar: {{count}}.",
                pageChangeCounting: "S'estan comptant els votants connectats a la pàgina…",
                pageChangeCountError:
                    "No s'ha pogut llegir el nombre de votants connectats a la pàgina.",
                recheck:
                    "En desar, el compte es torna a comprovar en segon pla. Fins que aquesta comprovació no surti bé, els codis i els avisos que hi passin fallen per no estar llest; el missatge de prova sí que s'envia.",
                pageChange:
                    "Les converses de Messenger pertanyen a una pàgina. Després de canviar la pàgina, no s'envien codis ni avisos als votants connectats a {{page}} fins que no es tornin a connectar. El votant es torna a connectar en el següent inici de sessió, després d'introduir la contrasenya: l'inici de sessió mostra el pas de connexió de la pàgina nova, el votant toca Comença a Messenger i hi rep el codi. Un votant que no pot iniciar la sessió amb contrasenya, per exemple perquè l'ha oblidada, necessita que el personal li canviï el canal.",
                numberChange:
                    "Els missatges arribaran des d'un altre número. Les seves plantilles han d'estar aprovades en aquest compte d'empresa abans de poder enviar codis, i els votants veuran un xat nou.",
            },
            viber: {
                title: "Plantilles aprovades",
                description:
                    "Introduïu les plantilles que Viber ha aprovat a través del soci, per propòsit i idioma. L'API de plantilles del soci no està disponible, de manera que aquesta llista es manté a mà i la comprovació de connexió la llegeix.",
                purpose: "Propòsit",
                language: "Idioma",
                templateId: "ID de plantilla del soci",
                add: "Afegeix una plantilla",
                remove: "Treu la plantilla",
                contentMode: {
                    title: "Contingut dels missatges",
                    APPROVED_TEMPLATES: "Plantilles aprovades",
                    FREE_TEXT: "Text lliure",
                },
                contentModeHelp: {
                    APPROVED_TEMPLATES:
                        "Els codis i missatges s'envien amb les plantilles que va aprovar el soci de Viber, indicades a sota.",
                    FREE_TEXT:
                        "Els codis i missatges s'envien amb el seu propi text, com els SMS. No cal cap plantilla aprovada.",
                },
                freeTextWarning:
                    "Viber factura els missatges transaccionals enviats sense plantilla aprovada a la seva tarifa promocional i pot rebutjar contingut promocional com a primer missatge a un votant. Confirma amb el soci que aquest compte pot enviar codis com a text lliure.",
            },
            limits: {
                title: "Límits d'enviament",
                messagesPerSecond: "Missatges per segon",
                messagesPerSecondHelp: "Buit: els missatges no es limiten.",
                otpReservedPerSecond: "Reservats per a codis per segon",
                otpReservedHelp:
                    "Un mínim dins de l'únic pressupost d'enviament compartit del compte: els avisos s'hi aturen i els codis van primer. Si no s'envien codis, un enviament massiu pot fer servir tot el ritme.",
                otpConcurrency: "Codis enviats alhora",
                otpConcurrencyHelp:
                    "Buit: 8. Els codis i els avisos de Keycloak (enllaços de restabliment, contrasenyes temporals) ocupen cadascun una plaça mentre s'envien. Es compta per procés del servidor; els altres enviaments esperen el seu torn.",
                allowedCallingCodes: "Destinacions permeses (prefixos telefònics de país)",
                allowedCallingCodesHelp:
                    "Separats per comes, per exemple 63, 971. Buit permet qualsevol destinació.",
            },
            credentials: {
                title: "Credencials",
                description:
                    "Les credencials són només d'escriptura: després de desar, només es mostra la data en què es va substituir cadascuna.",
                set: "Configurada · substituïda {{date}}. Es desa xifrada i mai no es mostra.",
                replace: "Substitueix",
                replaceNamed: "Substitueix {{name}}",
                reenter: "L'adreça ha canviat: torneu a introduir aquesta credencial.",
            },
            credentialHelp: {
                AWS_SES: {
                    AWS_ACCESS_KEY_ID: "Opcional. Sense claus, s'utilitza el rol propi del servei.",
                    AWS_SECRET_ACCESS_KEY:
                        "Opcional. Configureu-la juntament amb l'ID de clau d'accés.",
                },
                AWS_SNS: {
                    AWS_ACCESS_KEY_ID: "Opcional. Sense claus, s'utilitza el rol propi del servei.",
                    AWS_SECRET_ACCESS_KEY:
                        "Opcional. Configureu-la juntament amb l'ID de clau d'accés.",
                },
                SMTP: {
                    SMTP_PASSWORD: "La contrasenya del servidor SMTP.",
                },
                WHATSAPP_CLOUD_API: {
                    ACCESS_TOKEN:
                        "Un testimoni d'un usuari del sistema del portafoli empresarial del propietari, amb whatsapp_business_messaging.",
                    APP_SECRET: "Comprova que les crides al webhook provenen de Meta.",
                },
                MESSENGER_SEND_API: {
                    ACCESS_TOKEN: "Un testimoni d'accés de pàgina amb pages_messaging.",
                    APP_SECRET: "Comprova que les crides al webhook provenen de Meta.",
                },
                VIBER_INFOBIP: {
                    API_KEY: "La clau d'API d'Infobip.",
                },
                WHATSAPP_INFOBIP: {
                    API_KEY:
                        "La clau d'API d'Infobip, amb els àmbits whatsapp:manage i whatsapp:message:send.",
                },
            },
            webhook: {
                title: "Informes de lliurament",
                description: {
                    WHATSAPP_CLOUD_API:
                        "Introduïu aquest URL de retorn a la configuració de webhooks de Meta. Els informes de lliurament hi arriben i es comproven amb el secret de l'aplicació.",
                    MESSENGER_SEND_API:
                        "Introduïu aquest URL de retorn a la configuració de webhooks de Meta. Els informes de lliurament i el toc del votant a Comença hi arriben i es comproven amb el secret de l'aplicació.",
                    VIBER_INFOBIP:
                        "Infobip envia els informes de lliurament de Viber a aquest URL de retorn mitjançant una subscripció amb autenticació Basic.",
                    WHATSAPP_INFOBIP:
                        "Infobip envia els informes de lliurament de WhatsApp a aquest URL de retorn mitjançant una subscripció amb autenticació Basic.",
                    AWS_SES:
                        "Subscriviu aquest URL de retorn (HTTPS) al tema de notificacions de lliurament. Els esdeveniments de lliurament i de rebot hi arriben i es comproven amb la signatura d'Amazon.",
                },
                afterSaving: "Es mostra després de desar",
                tokenSet: "Configurat · substituït {{date}}",
                tokenMissing: "Encara no s'ha generat",
                tokenAfterSaving: "Es genera després de desar",
                generate: "Genera un testimoni de verificació",
                tokenTitle: "Testimoni de verificació",
                tokenOnce:
                    "Introduïu ara aquest testimoni a la configuració de webhooks de Meta. Només es mostra una vegada.",
                copyToken: "Copia el testimoni de verificació",
                tokenDone: "Fet",
                tokenError: "No s'ha pogut generar el testimoni de verificació.",
                url: "URL de retorn",
                copyUrl: "Copia l'URL de retorn",
                needsWrite:
                    "Es mostra als administradors que poden gestionar comptes de missatgeria.",
                loading: "S'està carregant…",
                unavailable: "No disponible",
                loadError: "No s'ha pogut carregar l'URL de retorn.",
            },
            copy: {
                success: "Copiat",
                error: "No s'ha pogut copiar",
            },
            save: {
                success: "Compte desat",
                error: "No s'ha pogut desar el compte.",
                refused: "No s'ha desat el compte: {{reason}}",
            },
            test: {
                title: "Envia un missatge de prova des de {{name}}",
                description:
                    "Envia un missatge real per al propòsit triat a aquesta destinació. El resultat mostra el que ha informat el proveïdor.",
                purpose: "Propòsit",
                destination: {
                    EMAIL_ADDRESS: "Adreça electrònica",
                    PHONE_NUMBER: "Número de telèfon (E.164)",
                    PAGE_SCOPED_ID: "ID d'àmbit de pàgina",
                },
                language: "Idioma",
                send: "Envia un missatge de prova",
                reason: "Motiu: {{reason}}",
                error: "No s'ha pogut enviar el missatge de prova.",
                template: "Plantilla aprovada",
                templateHelp:
                    "El nom o l'ID de la plantilla que el proveïdor ha aprovat per a aquest propòsit i idioma.",
                viberTemplate:
                    "Viber fa servir la plantilla que aquest compte indica com a aprovada per al propòsit i l'idioma triats.",
                languageHelp:
                    "Per a un proveïdor que envia plantilles aprovades, introduïu el codi d'idioma del proveïdor per a la plantilla, com ara en_US.",
            },
            unsupported:
                "Proveïdor no compatible: substituïu aquest compte. El seu proveïdor ja no és compatible, així que no pot enviar. Afegiu un compte per a aquest canal amb un proveïdor compatible, trieu-lo als esdeveniments electorals que fan servir aquest i després suprimiu aquest compte.",
            reports: {
                label: "Credencials d'informes",
                missing: "Encara no s'han generat",
                generate: "Genera credencials d'informes",
                title: "Credencials d'informes",
                once: "Introduïu-les ara a la subscripció d'Infobip. Només es mostren una vegada; generar-ne de noves les substitueix.",
                copyUsername: "Copia l'usuari d'informes",
                copyPassword: "Copia la contrasenya d'informes",
                error: "No s'han pogut generar les credencials d'informes.",
                step: {
                    subscription:
                        "A Infobip, creeu una subscripció per als informes de lliurament de {{channel}}.",
                    url: "Poseu com a URL l'URL de retorn d'aquest compte.",
                    auth: "Trieu l'autenticació Basic i introduïu l'usuari i la contrasenya d'informes.",
                },
                confirmTitle: "Voleu substituir les credencials d'informes?",
                confirmBody:
                    "L'usuari i la contrasenya d'informes actuals deixen de funcionar immediatament. Fins que la subscripció d'Infobip no tingui els nous, els informes de lliurament de {{channel}} es rebutgen i els missatges es queden com a Acceptat.",
                confirm: "Substitueix",
            },
        },
        sentMessages: {
            showMore: "Mostra més",
            showLess: "Mostra menys",
            tab: "Missatges enviats",
            accountsTab: "Comptes",
            tabsLabel: "Seccions de missatgeria",
            description:
                "Previsualitza els missatges rebuts pel proveïdor local tal com els veurien els votants. El lliurament és simulat.",
            modeLabel: "Mostra missatges de",
            all: "Tots",
            refresh: "Actualitza",
            refreshing: "S'està actualitzant…",
            refreshError:
                "No s'han pogut actualitzar els missatges. La llista que es mostra és l'última que s'ha llegit.",
            empty: "Encara no hi ha missatges.",
            emptyChannel: "Encara no hi ha missatges de {{channel}}.",
            column: {
                time: "Hora",
                channel: "Canal",
                from: "De",
                to: "Per a",
                message: "Missatge",
                report: "Informe de lliurament",
            },
            report: {
                accepted: "Informe acceptat pel component de webhooks (HTTP 200)",
                refused: "Informe rebutjat: HTTP {{status}}",
                pending: "Informe encara no enviat",
                notSent: "Informe no enviat: {{reason}}",
                noAnswer: "L'informe no ha obtingut resposta: {{reason}}",
                noReason: "sense motiu indicat",
                unavailable: "Aquest canal no té informes de lliurament",
            },
            content: {
                demoCode:
                    "{{code}} és el vostre codi de verificació. Per seguretat, no el compartiu amb ningú.",
                demoNotice:
                    "Recordatori de votació\n\nHola {{name}}, la votació de {{event}} ja està oberta.\n\nAccediu al portal de votació per revisar la papereta i emetre el vostre vot:\n{{url}}\n\nNo compartiu el codi d’accés amb ningú. Si ja heu votat, no cal fer res més.",
                demoLegacyNotice:
                    "Recordatori de votació\n\nHola {{name}}, la votació ja està oberta. Accediu al portal de votació per emetre el vostre vot:\n{{url}}\n\nNo compartiu el codi d’accés amb ningú.",

                template: "Plantilla {{name}} ({{language}})",
                noText: "(sense text)",
                code: "Codi",
                copyCode: "Copia el codi",
                copied: "Codi copiat",
                copyFailed: "No s'ha pogut copiar el codi",
                truncated:
                    "Retallat: el proveïdor local només conserva els primers 64 KiB de cada camp.",
            },
            chat: {
                phone: "{{channel}} en un telèfon",
                chats: "Xats de {{channel}}",
                open: "Obre el xat amb {{recipient}} des de {{sender}}",
                back: "Torna als xats",
                from: "De {{sender}}",
                messages: "Missatges per a {{recipient}}",
            },
            getStarted: {
                title: "Comença",
                help: "Enganxeu l'enllaç de Messenger que mostra la pàgina d'inscripció i premeu Comença, com ho faria el votant a Messenger. Després, el codi arriba al xat.",
                link: "Enllaç de Messenger",
                submit: "Comença",
                accepted: "El component de webhooks ha respost 200. El codi arriba al xat.",
                answered: "El component de webhooks ha respost {{status}}.",
                failed: "No s'ha pogut començar: {{reason}}",
            },
            email: {
                inbox: "Safata d'entrada",
                reading: "Correu seleccionat",
                noSubject: "(sense assumpte)",
                from: "De",
                to: "Per a",
                view: "Mostra el correu com a",
                html: "HTML",
                text: "Text pla",
                htmlFrame: "Contingut del correu",
                noContent: "Aquest correu no té contingut.",
                loading: "S'està carregant el correu…",
                loadError:
                    "No s'ha pogut llegir l'HTML del correu: potser el proveïdor local ja no el conserva.",
            },
            reason: {
                SEVERAL_ACCOUNTS: "Diversos comptes fan servir aquest remitent",
                ACCOUNTS_UNREADABLE: "No s'han pogut llegir els comptes",
                UNREACHABLE: "El component de webhooks no ha respost",
                LINK_UNREADABLE: "Enganxeu l'enllaç m.me de la pàgina d'inscripció",
                LINK_WITHOUT_REF: "L'enllaç no té ref: copieu l'enllaç sencer",
                NO_PAGE_ACCOUNT:
                    "Cap compte de Messenger d'aquesta organització no fa servir aquesta pàgina",
                SEVERAL_PAGE_ACCOUNTS:
                    "Diversos comptes de Messenger d'aquesta organització fan servir aquesta pàgina",
            },
        },
        electoralLogConsole: {
            title: "Registre Electoral",
            subtitle:
                "Exploreu el registre electoral i l'urna d'un esdeveniment electoral, o consulteu-ne la base de dades del registre electoral. Res d'aquesta pàgina modifica dades.",
            notAllowed:
                "Necessiteu el permís electoral-log-console-read per obrir el registre electoral.",
            tabs: {
                tables: "Taules",
                query: "Consulta",
            },
            electionEvent: "Esdeveniment Electoral",
            tenant: "Inquilí",
            table: "Taula",
            tables: {
                records: "Entrades",
                ballots: "Paperetes",
                voters: "Votants",
                queue: "Cua del Seqüenciador",
            },
            order: {
                "label": "Ordre",
                "newest-first": "Més recents primer",
                "oldest-first": "Més antics primer",
            },
            filters: {
                statement_kind: "Tipus",
                election_id: "Elecció",
                area_id: "ID d'Àrea",
                user_id: "ID d'Usuari o Votant",
                ballot_id: "ID de Papereta",
                status: "Estat",
                created_after: "Des de",
                created_before: "Fins a",
                any: "Qualsevol",
                apply: "Aplicar Filtres",
                clear: "Netejar",
                invalid:
                    "Reviseu els filtres marcats: les dates han de ser vàlides i els ID d'àrea de l'urna han de ser UUID.",
            },
            statuses: {
                valid: "Vàlida",
                pending: "Pendent",
                rejected: "Rebutjada",
            },
            estimatedRows: "Unes {{rows}} files en aquesta taula abans de filtrar.",
            personalDataHidden:
                "Els noms d'usuari, les adreces IP i els països apareixen ocults: veure'ls requereix el permís electoral-log-personal-data-read.",
            loadError: "No s'ha pogut llegir el registre electoral.",
            record: {
                title: "Entrada {{position}}",
                view: "Veure entrada",
                message: "Missatge (descodificat)",
                copy: "Copiar JSON",
                close: "Tancar",
                loadError: "No s'ha pogut llegir l'entrada.",
            },
            query: {
                help: "Les consultes s'executen sobre la base de dades del registre electoral de l'esdeveniment electoral en una transacció de només lectura. Les seves taules són electoral_log_messages, ballot_box_ballot, ballot_box_voter, ballot_box_pending i ballot_box_sequencer; trellis_logs descriu els seus registres Merkle.",
                scope: "Cada esdeveniment electoral té la seva pròpia base de dades, així que una consulta llegeix un sol esdeveniment.",
                chooseEvent: "Trieu l'esdeveniment electoral que voleu consultar.",
                placeholder: "SELECT …",
                limits: "Només lectura · fins a 1.000 files · límit de 30 s · cada consulta queda anotada als registres del servidor amb el vostre usuari",
                run: "Executar Consulta",
                summary: "Files: {{rows}} · {{ms}} ms",
                truncated: "Només es mostren les primeres {{rows}} files.",
                error: "No s'ha pogut executar la consulta.",
            },
        },
        taskQueues: {
            title: "Cues de Tasques",
            subtitle:
                "Les cues de tasques de l'entorn: què està esperant, què s'ha processat i quant ha trigat. Les llistes de les cues no mostren mai els arguments de les tasques.",
            notAllowed:
                "Necessiteu el permís task-queues-read del tenant de superadministració per obrir les cues de tasques.",
            live: "En directe",
            updated: "Actualitzat a les {{time}}",
            error: "No s'han pogut carregar les cues de tasques.",
            columns: {
                queue: "Cua",
                ready: "Preparats",
                runningOrScheduled: "En curs o programats",
                oldest: "Més antic",
                processed: "Processats (última hora)",
                lastHour: "Resultats (última hora)",
                sent: "Enviats (total)",
            },
            outcomes: {
                succeeded: "Correctes",
                failed: "Fallits",
                expired: "Caducats",
                rejected: "Rebutjats",
                discarded: "Descartats",
                unknown: "Desconegut",
            },
            graphs: {
                title: "Rendiment",
                period: "Període",
                periods: {
                    hour: "Última hora",
                    sixHours: "Últimes 6 hores",
                    day: "Últimes 24 hores",
                    week: "Últims 7 dies",
                },
                outcomes: "Missatges processats per resultat",
                durations: "Temps mitjà d'espera i de procés",
                wait: "Espera",
                processing: "Procés",
                seconds: "Segons",
                empty: "No s'ha processat cap missatge d'aquesta cua en aquest període.",
            },
            messages: {
                title: "Missatges",
                states: {
                    queued: "En cua",
                    archived: "Arxivats",
                },
                argumentsHidden:
                    "Els arguments de les tasques no es mostren mai, perquè poden contenir dades de votants.",
                refresh: "Actualitzar",
                newest: "Més recents",
                newer: "Més nous",
                older: "Més antics",
                empty: "No hi ha missatges",
                unreadable: "Missatge il·legible",
                columns: {
                    id: "ID",
                    task: "Tasca",
                    outcome: "Resultat",
                    event: "Esdeveniment",
                    error: "Error",
                    enqueued: "Encuat",
                    reads: "Lectures",
                    retries: "Reintents",
                    archived: "Arxivat",
                    visible: "Visible des de",
                    size: "Mida",
                    taskId: "ID de tasca",
                },
            },
            deadLetters: {
                help: "Aquests esdeveniments del registre electoral no s'han pogut processar. Seleccioneu esdeveniments per reenviar-los a la cua d'esdeveniments o per descartar-los; els esdeveniments descartats es queden a l'arxiu.",
                noWrite:
                    "Necessiteu el permís task-queues-write per reenviar o descartar aquests esdeveniments.",
                replay: "Reenviar",
                discard: "Descartar",
                cancel: "Cancel·lar",
                confirmTitle: {
                    replay: "Reenviar els esdeveniments?",
                    discard: "Descartar els esdeveniments?",
                },
                confirmBody: {
                    replay_one:
                        "Es reenviarà {{count}} esdeveniment a la cua d'esdeveniments del registre electoral. Si torna a fallar, tornarà aquí.",
                    replay_many:
                        "Es reenviaran {{count}} esdeveniments a la cua d'esdeveniments del registre electoral. Els esdeveniments que tornin a fallar tornaran aquí.",
                    replay_other:
                        "Es reenviaran {{count}} esdeveniments a la cua d'esdeveniments del registre electoral. Els esdeveniments que tornin a fallar tornaran aquí.",
                    discard_one:
                        "Es mourà {{count}} esdeveniment a l'arxiu i no s'afegirà al registre electoral.",
                    discard_many:
                        "Es mouran {{count}} esdeveniments a l'arxiu i no s'afegiran al registre electoral.",
                    discard_other:
                        "Es mouran {{count}} esdeveniments a l'arxiu i no s'afegiran al registre electoral.",
                },
                queued: {
                    replay_one:
                        "Reenviament de {{count}} esdeveniment encuat com a tasca {{taskId}}.",
                    replay_many:
                        "Reenviament de {{count}} esdeveniments encuat com a tasca {{taskId}}.",
                    replay_other:
                        "Reenviament de {{count}} esdeveniments encuat com a tasca {{taskId}}.",
                    discard_one: "Descart de {{count}} esdeveniment encuat com a tasca {{taskId}}.",
                    discard_many:
                        "Descart de {{count}} esdeveniments encuat com a tasca {{taskId}}.",
                    discard_other:
                        "Descart de {{count}} esdeveniments encuat com a tasca {{taskId}}.",
                },
                failed: "No s'ha pogut encuar l'operació.",
            },
            tabs: {
                queues: "Cues",
                query: "Consulta",
            },
            query: {
                help: "Les consultes s'executen sobre la base de dades de cues de tasques de l'entorn en una transacció de només lectura, amb el seu rol de lectura. Cada cua té una taula de missatges en espera, pgmq.q_<cua>, i una altra de missatges processats, pgmq.a_<cua>.",
                arguments:
                    "Les consultes llegeixen els missatges tal com estan desats, amb els arguments de les seves tasques, que poden incloure dades de votants.",
                placeholder: "SELECT …",
                limits: "Només lectura · fins a 1.000 files · límit de 30 s · cada consulta queda anotada als registres del servidor amb el vostre usuari",
                run: "Executar Consulta",
                summary: "Files: {{rows}} · {{ms}} ms",
                truncated: "Només es mostren les primeres {{rows}} files.",
                error: "No s'ha pogut executar la consulta.",
            },
        },
    },
}

export default catalanTranslation
