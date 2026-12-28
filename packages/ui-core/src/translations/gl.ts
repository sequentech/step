// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {TranslationType} from "./en"

const galegoTranslation: TranslationType = {
    translations: {
        language: "Galego",
        breadcrumbSteps: {
            select: "Seleccionar un Verificador",
            import: "Importar Datos",
            verify: "Verificar",
            finish: "Rematar",
        },
        electionEventBreadcrumbSteps: {
            created: "Creado",
            keys: "Chaves",
            publish: "Publicar",
            started: "Iniciado",
            ended: "Finalizado",
            results: "Resultados",
        },
        a11y: {
            closeDialog: "Pechar o diálogo",
            languageSelector: "Idioma: {{language}}",
            dismissMessage: "Descartar a mensaxe",
            ballotIdHelp: "Sobre o seu ID de voto",
            loading: "Cargando",
            severity: {
                error: "Erro",
                warning: "Aviso",
                success: "Correcto",
                info: "Información",
            },
            selectList: "Seleccionar toda a lista",
            preferenceLabel: "Preferencia",
            writeInFor: "Nome do candidato escrito",
        },
        accessibility: {
            button: "Accesibilidade",
            title: "Axustes de accesibilidade",
            description: "Cambie o aspecto deste sitio neste dispositivo.",
            textSize: {
                label: "Tamaño do texto",
                default: "Predeterminado",
                large: "Grande",
                larger: "Máis grande",
            },
            contrast: {
                label: "Contraste",
                default: "Predeterminado",
                high: "Alto contraste",
            },
            textSpacing: {
                label: "Espazado do texto",
                default: "Predeterminado",
                wide: "Amplo",
            },
            motion: {
                label: "Movemento",
                default: "Predeterminado",
                reduced: "Reducido",
            },
            reset: "Restablecer os axustes",
            close: "Pechar",
            applied: "{{setting}}: {{value}}",
            resetDone: "Axustes restablecidos",
        },
        audioInstructions: {
            label: "Instrucións en audio",
            play: "Escoitar as instrucións",
            pause: "Pausar as instrucións",
            resume: "Retomar as instrucións",
            stop: "Deter as instrucións",
            showTranscript: "Ler as instrucións",
            hideTranscript: "Ocultar as instrucións",
            playing: "Reproducindo as instrucións",
            paused: "Instrucións en pausa",
            stopped: "Instrucións detidas",
        },
        candidate: {
            moreInformationLink: "Máis información",
            writeInsPlaceholder: "Escribe aquí o candidato escrito",
            blankVote: "Voto en Branco",
            preferential: {
                position: "Posición",
                none: "Ningún",
                ordinals: {
                    first: "º",
                    second: "º",
                    third: "º",
                    other: "º",
                },
            },
        },
        homeScreen: {
            title: "Verificador de Papeletas Sequent",
            description1:
                "O verificador de papeletas úsase cando o votante decide auditar a papeleta no lugar de votación. A verificación debería tardar 1-2 minutos.",
            description2:
                "O verificador de papeletas permite ao votante asegurarse de que a papeleta cifrada recolle correctamente as seleccións feitas no lugar de votación. Realizar esta comprobación chámase verificabilidade como votado e prevén erros e actividades maliciosas durante o cifrado da papeleta.",
            descriptionMore: "Saber máis",
            startButton: "Explorar arquivo",
            dragDropOption: "Ou arrastrao aquí",
            importErrorDescription:
                "Houbo un problema ao importar a papeleta auditable. Escolliches o arquivo correcto?",
            importErrorMoreInfo: "Máis información",
            importErrorTitle: "Erro",
            useSampleText: "Non tes unha papeleta auditable?",
            useSampleLink: "Usar un exemplo de papeleta auditable",
        },
        confirmationScreen: {
            title: "Verificador de Papeletas Sequent",
            topDescription1:
                "Baseándose na información da Papeleta Auditable importada, calculamos que:",
            topDescription2: "Se este é o ID de Papeleta que se mostra no Lugar de Votación:",
            bottomDescription1:
                "A túa papeleta foi cifrada correctamente. Agora podes pechar esta ventá e volver ao Lugar de Votación.",
            bottomDescription2:
                "Se non coinciden, fai clic aquí para saber máis sobre os motivos potenciais e que accións podes tomar.",
            ballotChoicesDescription: "E as túas eleccións na papeleta son:",
            helpAndFaq: "Axuda e FAQ",
            backButton: "Volver",
            markedInvalid: "Papeleta marcada explicitamente como inválida",
        },
        ballotSelectionsScreen: {
            statusModal: {
                title: "Estado",
                content: "O panel de estado dálle información sobre as verificacións realizadas.",
                ok: "OK",
            },
        },
        footer: {
            poweredBy: "Desenvolvido por <sequent />",
        },
        errors: {
            encoding: {
                notEnoughChoices: "Non hai suficientes opcións para descodificar",
                writeInChoiceOutOfRange: "A opción escrita está fóra do rango: {{index}}",
                writeInNotEndInZero: "A opción escrita non remata en 0",
                writeInCharsExceeded_one: "Acurta a escritura libre en {{count}} carácter.",
                writeInCharsExceeded_many: "Acurta a escritura libre en {{count}} caracteres.",
                writeInCharsExceeded_other: "Acurta a escritura libre en {{count}} caracteres.",
                bytesToUtf8Conversion:
                    "Erro ao converter a opción escrita de bytes a unha cadea UTF-8: {{errorMessage}}",
                ballotTooLarge: "A papeleta é máis grande do esperado",
                duplicatedSelection: "A mesma opción foi seleccionada máis dunha vez",
                blankBallotWithSelections:
                    "A papeleta está marcada como en branco, pero a pregunta ten seleccións",
            },
            implicit: {
                selectedMax_one: "Desmarca {{count}} candidato.",
                selectedMax_many: "Desmarca {{count}} candidatos.",
                selectedMax_other: "Desmarca {{count}} candidatos.",
                selectedMin_one: "Selecciona {{count}} candidato máis.",
                selectedMin_many: "Selecciona {{count}} candidatos máis.",
                selectedMin_other: "Selecciona {{count}} candidatos máis.",
                maxSelectionsPerType_one: "Desmarca {{count}} candidato de {{type}}.",
                maxSelectionsPerType_many: "Desmarca {{count}} candidatos de {{type}}.",
                maxSelectionsPerType_other: "Desmarca {{count}} candidatos de {{type}}.",
                underVote_one: "Selecciona ata {{count}} candidato máis.",
                underVote_many: "Selecciona ata {{count}} candidatos máis.",
                underVote_other: "Selecciona ata {{count}} candidatos máis.",
                overVoteDisabled_one:
                    "Seleccionaches o máximo de {{count}} candidato. Desmárcao para elixir outro.",
                overVoteDisabled_many:
                    "Seleccionaches o máximo de {{count}} candidatos. Desmarca un para elixir outro.",
                overVoteDisabled_other:
                    "Seleccionaches o máximo de {{count}} candidatos. Desmarca un para elixir outro.",
                blankVote: "Non seleccionaches ningún candidato.",
                preferenceOrderWithGaps:
                    "Voto non válido! A orde de preferencia ten un ou máis ocos.",
                duplicatedPosition:
                    "Voto non válido! A mesma posición foi seleccionada para dous ou máis candidatos.",
                selectedDisabledCandidate:
                    "Voto non válido! Seleccionouse un candidato deshabilitado.",
            },
            explicit: {
                notAllowed:
                    "A papeleta está marcada como explícitamente inválida, pero a pregunta non o permite",
                alert: "A selección marcada será considerada voto inválido.",
            },
            configuration: {
                multipleExplicitInvalidCandidates:
                    "Configuración de voto inválida: a pregunta define {{count}} candidatos explicitamente inválidos, pero só se permite un.",
                multipleExplicitBlankCandidates:
                    "Configuración de voto inválida: a pregunta define {{count}} candidatos de voto en branco explícito, pero só se permite un.",
                invalidSlateConfiguration:
                    "Configuración de voto inválida: as candidaturas conxuntas non son válidas ({{reason}}).",
            },
        },
        ballotHash: "O teu ID de Papeleta: {{ballotId}}",
        version: {
            header: "Versión:",
        },
        hash: {
            header: "Hash:",
            copy: "Copiar o hash",
            copied: "Hash copiado",
            copyUnavailable:
                "Non se pode copiar aquí. O hash está seleccionado: cópieo co teclado.",
        },
        logout: {
            buttonText: "Pechar sesión",
            modal: {
                title: "Seguro que queres pechar a sesión?",
                content:
                    "Estás a piques de pechar esta aplicación. Esta acción non se pode desfacer.",
                ok: "OK",
                close: "Pechar",
            },
        },
        stories: {
            openDialog: "Abrir Diálogo",
        },
        dragNDrop: {
            firstLine: "Arrastra e solta arquivos ou",
            browse: "Explorar",
            format: "Formato soportado: txt",
            importError: "Non se puido importar este ficheiro. Téntao de novo.",
        },
        selectElection: {
            electionWebsite: "Sitio Web da Papeleta",
            countdown:
                "A elección comeza en {{years}} anos, {{months}} meses, {{weeks}} semanas, {{days}} días, {{hours}} horas, {{minutes}} minutos, {{seconds}} segundos",
            openElection: "Aberta",
            closedElection: "Pechada",
            pausedElection: "En pausa",
            notStartedElection: "Non iniciada",
            voted: "Votado",
            notVoted: "Non votado",
            resultsButton: "Resultados da Papeleta",
            voteButton: "Premer para Votar",
            openDate: "Apertura: ",
            closeDate: "Peche: ",
            ballotLocator: "Localiza a túa papeleta",
        },
        header: {
            profile: "Perfil",
            welcome: "Benvido,<br><span>{{name}}</span>",
            session: {
                title: "A túa sesión está a piques de expirar.",
                timeLeft: "Tes {{time}} para emitir o teu voto.",
                timeLeftMinutesAndSeconds: "{{timeLeftInMinutes}} minutos e {{time}} segundos",
                timeLeftSeconds: "{{timeLeft}} segundos",
            },
        },
        problems: {
            noProblems: "Nada que sinalar. Isto importaríase.",
            errors_one: "{{count}} erro",
            errors_other: "{{count}} erros",
            errorsExplained:
                "Isto non se poderá importar ata que se corrixa cada un destes puntos.",
            warnings_one: "{{count}} aviso",
            warnings_other: "{{count}} avisos",
            warningsExplained:
                "Isto importarase. Cada un destes puntos é algo que probablemente non era o que se quería.",
            warningsStrict:
                "O modo estrito está activado, así que estes puntos impiden a construción.",
            messages: {
                "area": {
                    "cycle": {
                        lead: "Circunscricións unha dentro doutra",
                        text: "Circunscricións unha dentro doutra — a circunscrición «{{area}}» forma parte dun ciclo de nais, que bloquearía o Portal de Administración.",
                    },
                    "duplicate-name": {
                        lead: "Dúas circunscricións co mesmo nome",
                        text: "Dúas circunscricións co mesmo nome — «{{name}}» é á vez «{{first}}» e «{{second}}». O CSV de votantes resolve a circunscrición polo nome, así que os votantes acabarían na que o importador atopase primeiro.",
                    },
                    "early-voting-unknown": {
                        lead: "Configuración de voto anticipado descoñecida",
                        text: "Configuración de voto anticipado descoñecida — «{{value}}» non é válido para unha circunscrición. A plataforma acepta {{allowed}}.",
                    },
                    "empty-ballot": {
                        lead: "Circunscrición coa papeleta baleira",
                        text: "Circunscrición coa papeleta baleira — a circunscrición «{{area}}» non vota en ningunha votación, nin propia nin herdada dunha circunscrición que a conteña, así que os seus votantes verían unha papeleta baleira.",
                    },
                    "inside-itself": {
                        lead: "Circunscrición dentro de si mesma",
                        text: "Circunscrición dentro de si mesma — unha circunscrición non pode ser a súa propia nai.",
                    },
                    "no-identifier": {
                        lead: "Circunscrición sen identificador",
                        text: "Circunscrición sen identificador — todas necesitan un.",
                    },
                    "no-name": {
                        lead: "Circunscrición sen nome",
                        text: "Circunscrición sen nome — o CSV de votantes identifica a circunscrición dun votante polo nome, non polo id, así que nunha circunscrición sen nome non se pode poñer a ninguén.",
                    },
                    "parent-missing": {
                        lead: "Falta a circunscrición nai",
                        text: "Falta a circunscrición nai — a circunscrición está dentro dunha nai que non está neste ficheiro.",
                    },
                    "parent-unknown": {
                        lead: "Circunscrición nai descoñecida",
                        text: "Circunscrición nai descoñecida — nada ten o identificador «{{parent}}».",
                    },
                },
                "ballot": {
                    "no-elections": {
                        lead: "Sen eleccións",
                        text: "Sen eleccións — un evento electoral necesita polo menos unha.",
                    },
                },
                "bundle": {
                    "duplicate-id": {
                        lead: "Identificador repetido",
                        text: "Identificador repetido — {{id}} en {{kind}} tamén o usa {{previous}}.",
                    },
                    "event-no-encryption": {
                        lead: "Sen protocolo de cifrado",
                        text: "Sen protocolo de cifrado — o evento electoral non di como se cifran as papeletas.",
                    },
                    "event-no-id": {
                        lead: "Evento sen id",
                        text: "Evento sen id — o evento electoral deste ficheiro non ten identificador.",
                    },
                    "no-areas": {
                        lead: "Sen circunscricións",
                        text: "Sen circunscricións — non se lle pode dar papeleta a ningún votante ata que o evento teña polo menos unha circunscrición.",
                    },
                    "no-elections": {
                        lead: "Sen eleccións",
                        text: "Sen eleccións — un evento electoral necesita polo menos unha elección.",
                    },
                    "no-tenant": {
                        lead: "Sen tenant",
                        text: "Sen tenant — o ficheiro non di a que tenant pertence.",
                    },
                    "tenant-not-uuid": {
                        lead: "O tenant non é un identificador",
                        text: "O tenant non é un identificador — «{{value}}» non é un id de tenant válido.",
                    },
                },
                "candidate": {
                    "inline-photo": {
                        lead: "Foto de candidatura non válida",
                        text: "Foto de candidatura non válida — Usa un único PNG ou JPEG estático por candidatura, agás nas opcións de voto por escrito. Comproba os límites do ficheiro e do libro.",
                    },
                    "sql-photo": {
                        lead: "Foto SQL non válida",
                        text: "Foto SQL non válida — PICTURE debe ser un BLOB cunha imaxe estática PNG, JPEG, WebP ou AVIF dentro dos límites de importación. Expórtaa sen rotación EXIF nin transformacións de visualización AVIF.",
                    },
                    "photo-source-conflict": {
                        lead: "Dúas fontes para a foto",
                        text: "Dúas fontes para a foto — Deixa a foto en PICTURE do SQL ou en image_data_url do Excel, pero non nos dous sitios.",
                    },
                    "contest-missing": {
                        lead: "Falta a votación da candidatura",
                        text: "Falta a votación da candidatura — a candidatura pertence a unha votación que non está neste ficheiro.",
                    },
                    "no-contest": {
                        lead: "Candidatura sen votación",
                        text: "Candidatura sen votación — cada candidatura debe pertencer a unha votación.",
                    },
                    "picture-mismatch": {
                        lead: "A imaxe apunta a outro sitio",
                        text: "A imaxe apunta a outro sitio — a papeleta mostra «{{url}}», que non corresponde ao documento «{{document}}» que a acompaña. Despois da importación, ambos apuntarían a ficheiros distintos.",
                    },
                    "picture-not-shown": {
                        lead: "Imaxe que nunca se mostra",
                        text: "Imaxe que nunca se mostra — unha candidatura nomea unha imaxe á que non apunta ningunha entrada da papeleta, así que se subiría e nunca se mostraría.",
                    },
                    "picture-unrecorded": {
                        lead: "Imaxe non rexistrada",
                        text: "Imaxe non rexistrada — a imaxe dunha candidatura está na papeleta e nada rexistra que documento é, así que despois non se poderá cambiar nin eliminar na plataforma.",
                    },
                },
                "census": {
                    "column-not-declared": {
                        lead: "Columna do censo non declarada",
                        text: "Columna do censo non declarada — {{message}}",
                    },
                    "no-area-column": {
                        lead: "O censo non nomea ningunha circunscrición",
                        text: "O censo non nomea ningunha circunscrición — esta elección ten circunscricións pero todos os votantes recibirían a papeleta por defecto. Se a división debe aplicarse, o censo necesita unha columna de circunscrición.",
                    },
                    "note": {
                        lead: "Sobre o censo",
                        text: "Sobre o censo — {{message}}",
                    },
                    "unreadable": {
                        lead: "Censo ilexible",
                        text: "Censo ilexible — {{message}}",
                    },
                    "unreadable-member": {
                        lead: "Censo do zip ilexible",
                        text: "Censo do zip ilexible — {{message}}",
                    },
                },
                "channels": {
                    "early-voting-closed": {
                        lead: "Voto anticipado desactivado",
                        text: "Voto anticipado desactivado — {{areas}} permiten o voto anticipado e o evento non abre esa canle, así que a configuración non fai nada.",
                    },
                    "early-voting-no-area": {
                        lead: "Voto anticipado sen circunscrición",
                        text: "Voto anticipado sen circunscrición — o voto anticipado está aberto e ningunha circunscrición o permite, así que o período anticipado non tería votantes.",
                    },
                    "kiosk-client": {
                        lead: "O quiosco necesita o seu propio cliente",
                        text: "O quiosco necesita o seu propio cliente — o voto en quiosco necesita un cliente de autenticación co nome do ordinario rematado en '-kiosk', que este ficheiro non crea.",
                    },
                    "none-open": {
                        lead: "Ningunha forma de votar",
                        text: "Ningunha forma de votar — todas as canles de votación están desactivadas, así que ninguén pode votar.",
                    },
                    "telephone-elsewhere": {
                        lead: "Voto telefónico configurado despois",
                        text: "Voto telefónico configurado despois — o voto telefónico configúrase na lapela IVR do evento despois da importación; nada diso está neste ficheiro.",
                    },
                    "unknown": {
                        lead: "Forma de votar descoñecida",
                        text: "Forma de votar descoñecida — nada le «{{name}}». As formas de votar coas que traballa a plataforma son {{allowed}}.",
                    },
                },
                "contacts": {
                    none: {
                        lead: "Sen puntos de contacto",
                        text: "Sen puntos de contacto — o día da elección é a quen se chama.",
                    },
                },
                "contest": {
                    "algorithm-unknown": {
                        lead: "Método de reconto descoñecido",
                        text: "Método de reconto descoñecido — «{{value}}» non é un algoritmo de reconto. A plataforma acepta {{allowed}}.",
                    },
                    "area-unknown": {
                        lead: "Circunscrición da votación descoñecida",
                        text: "Circunscrición da votación descoñecida — nada ten o identificador «{{area}}».",
                    },
                    "cap-invalid": {
                        lead: "Límite de selección imposible",
                        text: "Límite de selección imposible — {{cap}} non é un número de seleccións.",
                    },
                    "cap-never-applies": {
                        lead: "O límite de selección nunca se aplica",
                        text: "O límite de selección nunca se aplica — un límite de {{cap}} por tipo nunca se aplica nunha votación na que un votante pode escoller {{max}} en total.",
                    },
                    "chooses-more-than-available": {
                        lead: "Máis eleccións que candidaturas",
                        text: "Máis eleccións que candidaturas — un votante pode escoller {{max}} entre {{available}} candidaturas.",
                    },
                    "chooses-more-than-offered": {
                        lead: "Máis eleccións que opcións",
                        text: "Máis eleccións que opcións — un votante pode escoller ata {{chosen}} pero só hai {{offered}} entre as que escoller.",
                    },
                    "columns-invalid": {
                        lead: "Disposición imposible",
                        text: "Disposición imposible — {{columns}} columnas non é unha disposición.",
                    },
                    "columns-too-many": {
                        lead: "Demasiadas columnas",
                        text: "Demasiadas columnas — {{columns}} columnas serán ilexibles nun móbil, que é como vota a maioría dos votantes.",
                    },
                    "count-missing": {
                        lead: "Á votación fáltalle un número",
                        text: "Á votación fáltalle un número — a votación necesita {{field}}.",
                    },
                    "count-negative": {
                        lead: "Conta negativa",
                        text: "Conta negativa — {{field}} é {{value}}, e unha conta non pode ser inferior a cero.",
                    },
                    "election-missing": {
                        lead: "Falta a elección da votación",
                        text: "Falta a elección da votación — a votación pertence a unha elección que non está neste ficheiro.",
                    },
                    "elects-more-than-available": {
                        lead: "Máis postos que candidaturas",
                        text: "Máis postos que candidaturas — a votación elixe {{winners}} entre {{available}} candidaturas.",
                    },
                    "elects-more-than-chosen": {
                        lead: "Elixe máis do permitido",
                        text: "Elixe máis do permitido — a votación elixe {{winners}} pero un votante só pode escoller {{chosen}}.",
                    },
                    "elects-more-than-standing": {
                        lead: "Máis postos que candidaturas",
                        text: "Máis postos que candidaturas — a votación elixe {{winners}} dun total de {{standing}}.",
                    },
                    "elects-nobody": {
                        lead: "Non elixe a ninguén",
                        text: "Non elixe a ninguén — a votación non ten gañadores.",
                    },
                    "max-votes-below-one": {
                        lead: "Nada que votar",
                        text: "Nada que votar — un votante pode escoller menos dunha candidatura.",
                    },
                    "min-above-max": {
                        lead: "Mínimo por riba do máximo",
                        text: "Mínimo por riba do máximo — un votante debe escoller polo menos {{min}} pero pode escoller como máximo {{max}}.",
                    },
                    "no-candidates": {
                        lead: "Sen candidaturas",
                        text: "Sen candidaturas — aínda non se presenta ninguén a esta votación.",
                    },
                    "no-candidates-in-bundle": {
                        lead: "Sen candidaturas",
                        text: "Sen candidaturas — a votación non ten candidaturas, así que ninguén pode votar nela.",
                    },
                    "on-no-ballot": {
                        lead: "Votación en ningunha papeleta",
                        text: "Votación en ningunha papeleta — a papeleta de ningunha circunscrición inclúe esta votación, así que ninguén pode votar nela.",
                    },
                    "policy-not-text": {
                        lead: "A regra da papeleta non é texto",
                        text: "A regra da papeleta non é texto — {{key}} debería ser texto, e é {{value}}.",
                    },
                    "policy-unknown": {
                        lead: "Regra de papeleta descoñecida",
                        text: "Regra de papeleta descoñecida — «{{value}}» non é un valor válido para {{key}}. A plataforma acepta {{allowed}}.",
                    },
                    "ranked-counted-unranked": {
                        lead: "Papeleta ordenada contada sen orde",
                        text: "Papeleta ordenada contada sen orde — unha votación preferencial cóntase con «{{algorithm}}», que ignora a orde que dan os votantes.",
                    },
                    "tie-breaking-unknown": {
                        lead: "Regra de desempate descoñecida",
                        text: "Regra de desempate descoñecida — «{{value}}» non é unha política de desempate. A plataforma acepta {{allowed}}.",
                    },
                    "unranked-counted-ranked": {
                        lead: "Papeleta simple contada por orde",
                        text: "Papeleta simple contada por orde — unha votación non preferencial cóntase con «{{algorithm}}», que necesita papeletas ordenadas.",
                    },
                    "voting-type-unknown": {
                        lead: "Tipo de votación descoñecido",
                        text: "Tipo de votación descoñecido — «{{value}}» non é un tipo de votación. A plataforma acepta {{allowed}}.",
                    },
                    "write-in-slots-not-allowed": {
                        lead: "Espazos de voto libre non permitidos",
                        text: "Espazos de voto libre non permitidos — hai {{count}} espazos de voto libre nunha votación que non o permite, o que pon opcións sen nome na papeleta.",
                    },
                    "write-ins-no-slot": {
                        lead: "Voto libre sen onde escribir",
                        text: "Voto libre sen onde escribir — permítense candidaturas escritas polo votante e a votación non ten ningún espazo para iso, así que un votante non ten onde escribir un nome.",
                    },
                },
                "delivery": {
                    "no-importable": {
                        lead: "Sen arquivo importable",
                        text: "Sen arquivo importable — este zip ten un plan pero non o arquivo que importa o Portal de Administración, así que non contén o censo nin os ficheiros que nomea.",
                    },
                },
                "design": {
                    "no-stable-key": {
                        lead: "Deseño de papeleta sen clave",
                        text: "Deseño de papeleta sen clave — {{kind}} {{id}} non ten nome nin id externo, así que os seus deseños de papeleta non se poden recoñecer despois dunha importación.",
                    },
                    "unreadable-style": {
                        lead: "Estilo de papeleta ilexible",
                        text: "Estilo de papeleta ilexible — non se puido ler o estilo de papeleta da plataforma para calcular a pegada do seu deseño: {{reason}}",
                    },
                },
                "election": {
                    "channels-differ": {
                        lead: "A elección e o evento non coinciden",
                        text: "A elección e o evento non coinciden — {{channels}} é distinto do do evento, así que os controis de inicio desta elección non coincidirían.",
                    },
                    "grace-disallowed": {
                        lead: "Período de graza desactivado",
                        text: "Período de graza desactivado — hai {{seconds}} segundos de graza configurados e non se permite ningún período de graza, así que a votación pecha na hora límite.",
                    },
                    "grace-negative": {
                        lead: "Período de graza negativo",
                        text: "Período de graza negativo — {{value}} segundos non é unha duración.",
                    },
                    "grace-zero": {
                        lead: "Período de graza sen duración",
                        text: "Período de graza sen duración — permítese un período de graza e dura cero segundos, así que non hai ningún.",
                    },
                    "no-contests": {
                        lead: "Sen votacións",
                        text: "Sen votacións — ninguén vota nesta elección.",
                    },
                    "revotes-negative": {
                        lead: "Número de votos imposible",
                        text: "Número de votos imposible — {{value}} non é un número de veces que un votante poida votar.",
                    },
                    "setting-unknown": {
                        lead: "Configuración da elección descoñecida",
                        text: "Configuración da elección descoñecida — «{{value}}» non é un valor válido para {{key}}. A plataforma acepta {{allowed}}.",
                    },
                    "spoil-without-revote": {
                        lead: "Anular sen segunda oportunidade",
                        text: "Anular sen segunda oportunidade — un votante pode descartar unha papeleta emitida e non ten un segundo intento para substituíla.",
                    },
                },
                "event": {
                    "ballot-identity-unknown": {
                        lead: "Identidade da papeleta descoñecida",
                        text: "Identidade da papeleta descoñecida — '{{value}}' non é compatible. Use voter-id ou pseudonym.",
                    },
                    "pseudonym-incompatible": {
                        lead: "Configuración de pseudónimo incompatible",
                        text: "Configuración de pseudónimo incompatible — {{reason}}. A plataforma rexeita importar esta configuración.",
                    },
                    "checks-period-invalid": {
                        lead: "Período de comprobación non válido",
                        text: "Período de comprobación non válido — non se puido ler o período no que os votantes poden comprobar o seu voto emitido: {{reason}}",
                    },
                    "no-identifier": {
                        lead: "Sen identificador",
                        text: "Sen identificador — todos os id xerados derívanse del, así que sen un nada se pode construír dúas veces igual.",
                    },
                    "no-name": {
                        lead: "Sen nome",
                        text: "Sen nome — os votantes veno enriba da papeleta, e pasa a ser o título da páxina de acceso.",
                    },
                    "setting-unknown": {
                        lead: "Configuración do evento descoñecida",
                        text: "Configuración do evento descoñecida — «{{value}}» non é un valor válido para {{key}}. A plataforma acepta {{allowed}}.",
                    },
                },
                "file": {
                    "shared-scanovate-config": {
                        lead: "Configuración compartida de Scanovate",
                        text: "Configuración compartida de Scanovate — unha configuración do autenticador Scanovate compártese con outro provedor. Asigna a Scanovate a súa propia configuración antes de exportala ou importala.",
                    },
                    "cannot-decrypt": {
                        lead: "Non se puido descifrar",
                        text: "Non se puido descifrar — o ficheiro está cifrado e non se abriu. Comprobe o contrasinal.",
                    },
                    "checksum-mismatch": {
                        lead: "Non é o ficheiro esperado",
                        text: "Non é o ficheiro esperado — o seu SHA-256 non coincide co indicado, así que non é o ficheiro que se quería. Comprobe a suma de verificación ou volva subir o ficheiro.",
                    },
                    "duplicate-name": {
                        lead: "Nome de ficheiro repetido",
                        text: "Nome de ficheiro repetido — «{{file}}» nomea dúas cousas distintas. Os ficheiros viaxan identificados polo nome, así que un substituiría o outro en silencio.",
                    },
                    "missing": {
                        lead: "Falta un ficheiro",
                        text: "Falta un ficheiro — nomease «{{file}}» e aquí non hai nada que o conteña. Unha entrada de arquivo baleira fai fallar a importación en vez de perder un ficheiro.",
                    },
                    "masked-integration-secret": {
                        lead: "Segredo de integración enmascarado",
                        text: "Segredo de integración enmascarado — a configuración de Scanovate «{{config}}» contén o marcador de Keycloak (**********) no canto do seu segredo de liveness, así que importala instalaría o marcador. Exporta de novo o evento incluíndo os segredos de integración; unha configuración que Scanovate comparte con outro autenticador precisa antes unha propia.",
                    },
                    "masked-scanovate-settings": {
                        lead: "Axustes de Scanovate omitidos",
                        text: "Axustes de Scanovate omitidos — a configuración de Scanovate «{{config}}» contén o marcador de Keycloak (**********) no canto destes axustes: {{settings}}. O servidor que exportou o evento non os usa, así que os seus valores non viaxaron; omítense e aplícanse os valores por defecto deste servidor. Revisa a configuración despois da importación.",
                    },
                    "not-a-bundle": {
                        lead: "Non é unha exportación de evento electoral",
                        text: "Non é unha exportación de evento electoral — o ficheiro leuse pero non ten a súa forma: {{reason}}",
                    },
                    "not-json": {
                        lead: "Non é un ficheiro lexible",
                        text: "Non é un ficheiro lexible — isto non é unha exportación de evento electoral que a plataforma poida ler: {{reason}}",
                    },
                    "unreadable-archive": {
                        lead: "Arquivo ilexible",
                        text: "Arquivo ilexible — {{reason}}",
                    },
                    "unused": {
                        lead: "Ficheiro non usado",
                        text: "Ficheiro non usado — achegouse «{{file}}» e nada o nomea, así que viaxaría na entrega e non se lle mostraría a ninguén.",
                    },
                    "version-incompatible": {
                        lead: "Exportado con outra versión",
                        text: "Exportado con outra versión — o ficheiro vén da versión {{found}}, que a versión {{current}} non pode importar.",
                    },
                    "version-major-mismatch": {
                        lead: "Outra versión principal",
                        text: "Outra versión principal — o ficheiro vén da versión {{found}}, dunha versión principal distinta da {{current}} desta plataforma. Esa diferenza non bloquea a importación e as demais comprobacións do ficheiro seguen aplicándose; os axustes que esta versión non admite poden non importarse.",
                    },
                },
                "historical": {
                    "sql-column-credentials-required": {
                        lead: "Falta o contrasinal das columnas SQL",
                        text: "Falta o contrasinal das columnas SQL — a folla EncryptedSqlColumns indica columnas SQL cifradas, e para lelas cómpre o contrasinal das columnas SQL e o IV compartido. Introduza ambos.",
                    },
                },
                "identifier": {
                    duplicate: {
                        lead: "Identificador repetido",
                        text: "Identificador repetido — «{{identifier}}» xa o usa {{first}}. Os identificadores son únicos en todo o evento electoral, así que o segundo substitúe o primeiro en vez de engadirse.",
                    },
                },
                "ivr": {
                    "language-not-spoken": {
                        lead: "Idioma non dispoñible por teléfono",
                        text: "Idioma non dispoñible por teléfono — a chamada só fala inglés, francés e español, así que non se ofrece {{languages}} a quen chama.",
                    },
                    "missing-prompts": {
                        lead: "Faltan mensaxes da chamada",
                        text: "Faltan mensaxes da chamada — {{prompts}} non teñen texto en «{{language}}», e o sistema telefónico rexeita todas as chamadas ata que o teñan.",
                        lead_one: "Falta unha mensaxe da chamada",
                        text_one:
                            "Falta unha mensaxe da chamada — {{prompts}} non ten texto en «{{language}}», e o sistema telefónico rexeita todas as chamadas ata que o teña.",
                    },
                },
                "labels": {
                    "in-use": {
                        lead: "Etiquetas de permiso en uso",
                        text: "Etiquetas de permiso en uso — {{labels}}. Todo o que leva unha etiqueta queda oculto para calquera administrador que non a teña, así que quen importe isto necesita unha desas etiquetas na súa propia conta ou o Portal de Administración mostraralle unha lista baleira.",
                    },
                },
                "languages": {
                    "default-not-offered": {
                        lead: "Idioma por defecto non ofrecido",
                        text: "Idioma por defecto non ofrecido — «{{chosen}}» non está entre {{offered}}, así que os votantes recibirían o primeiro.",
                    },
                    "detection-unknown": {
                        lead: "Detección de idioma descoñecida",
                        text: "Detección de idioma descoñecida — «{{policy}}» non é unha política que a plataforma coñeza.",
                    },
                    "none": {
                        lead: "Sen idiomas",
                        text: "Sen idiomas — a papeleta recorre ao inglés, que é unha rede de seguridade e non unha elección.",
                    },
                },
                "link": {
                    "area-missing": {
                        lead: "Ligazón de papeleta a unha circunscrición que falta",
                        text: "Ligazón de papeleta a unha circunscrición que falta — unha votación ponse na papeleta dunha circunscrición que non está neste ficheiro.",
                    },
                    "contest-missing": {
                        lead: "Ligazón de papeleta a unha votación que falta",
                        text: "Ligazón de papeleta a unha votación que falta — a papeleta dunha circunscrición inclúe unha votación que non está neste ficheiro.",
                    },
                },
                "logo": {
                    "file-and-link": {
                        lead: "Dous logotipos",
                        text: "Dous logotipos — este plan leva á vez un logotipo subido («{{file}}») e unha ligazón («{{url}}»). Envíase o ficheiro; a ligazón ignórase.",
                    },
                    "file-missing": {
                        lead: "Falta o ficheiro do logotipo",
                        text: "Falta o ficheiro do logotipo — «{{file}}» indícase como logotipo e non se achegou. Poña o ficheiro xunto á folla de cálculo con exactamente ese nome.",
                    },
                    "no-bytes": {
                        lead: "Ficheiro do logotipo baleiro",
                        text: "Ficheiro do logotipo baleiro — «{{file}}» indícase como logotipo e non ten ningún byte. Unha entrada de arquivo baleira fai fallar a importación en vez de perder unha imaxe.",
                    },
                },
                "material": {
                    "empty-document": {
                        lead: "Material cun documento baleiro",
                        text: "Material cun documento baleiro — importaríase como unha ligazón a nada. Se o material non ten ficheiro, deixe o documento fóra de todo.",
                    },
                    "file-missing": {
                        lead: "Falta o ficheiro do material",
                        text: "Falta o ficheiro do material — aquí nomease «{{file}}» e non se achegou. Poña o ficheiro xunto á folla de cálculo con exactamente ese nome.",
                    },
                    "file-unused": {
                        lead: "Ficheiro de material non usado",
                        text: "Ficheiro de material non usado — achegouse «{{file}}» e ningunha fila o nomea, así que se subiría e non se lle mostraría a ninguén.",
                    },
                    "no-identifier": {
                        lead: "Material sen identificador",
                        text: "Material sen identificador — o id do seu documento derívase del, así que sen un o ficheiro non se pode emparellar coa fila.",
                    },
                    "tab-off": {
                        lead: "Lapela de materiais desactivada",
                        text: "Lapela de materiais desactivada — este ficheiro contén {{count}} materiais de apoio e a lapela que os mostra está desactivada, así que os votantes nunca os verían.",
                    },
                    "wrong-event": {
                        lead: "Material doutro evento",
                        text: "Material doutro evento — este material de apoio pertence a outro evento electoral.",
                    },
                },
                "messages": {
                    "weekly-no-time": {
                        lead: "Unha repetición sen hora",
                        text: "Unha repetición sen hora — unha mensaxe repítese cada semana pero non di a que hora, así que quen a envíe terá que escoller unha hora que ninguén escribiu.",
                    },
                },
                "passwords": {
                    "column-already-there": {
                        lead: "Contrasinais indicados dúas veces",
                        text: "Contrasinais indicados dúas veces — o censo xa ten unha columna de contrasinal, así que os contrasinais xerados serían unha segunda resposta á mesma pregunta. Elimine a columna ou desactive a xeración.",
                    },
                    "no-characters": {
                        lead: "Contrasinais sen caracteres",
                        text: "Contrasinais sen caracteres — os contrasinais xerados necesitan polo menos un tipo de carácter do que estar feitos.",
                    },
                    "no-seed": {
                        lead: "Contrasinais sen semente",
                        text: "Contrasinais sen semente — a semente é o que fai que unha reconstrución produza os mesmos contrasinais en vez de novos.",
                    },
                },
                "package": {
                    "companion-of-companion": {
                        lead: "Unha proba final cun evento acompañante",
                        text: "Unha proba final cun evento acompañante — {{external_id}} ten nome de proba final, así que non pode declarar un evento acompañante.",
                    },
                    "companion-duplicate-role": {
                        lead: "Acompañante declarado dúas veces",
                        text: "Acompañante declarado dúas veces — a configuración declara máis dun evento acompañante {{role}}.",
                    },
                    "companion-external-id": {
                        lead: "ID externo do acompañante incorrecto",
                        text: "ID externo do acompañante incorrecto — o evento acompañante debe ser {{expected}}, e a configuración di {{actual}}.",
                    },
                    "ambiguous-signature-member": {
                        lead: "Ficheiro de sinatura ambiguo",
                        text: "Ficheiro de sinatura ambiguo — {{file}} debe ter o nome exacto do ficheiro de sinatura e estar na raíz do paquete.",
                    },
                    "webauthn-not-enabled": {
                        lead: "Sinaturas con chave desactivadas",
                        text: "Sinaturas con chave desactivadas — Este importador non está configurado para verificar as chaves de seguridade das persoas responsables. Non se importou nada.",
                    },
                    "webauthn-refused": {
                        lead: "Sinaturas con chave rexeitadas",
                        text: "Sinaturas con chave rexeitadas — Non se puideron verificar as sinaturas ou aprobacións: {{reason}}",
                    },
                    "content-mismatch": {
                        lead: "O contido do paquete non coincide",
                        text: "O contido do paquete non coincide — O resumo criptográfico do manifesto non coincide co contido do paquete. Non se importou nada.",
                    },
                    "webauthn-not-next": {
                        lead: "O paquete non é a seguinte revisión",
                        text: "O paquete non é a seguinte revisión — Este paquete non continúa desde a última revisión importada para esta configuración.",
                    },
                    "already-imported": {
                        lead: "Xa importada",
                        text: "Xa importada — a revisión {{revision}} desta configuración xa se importou; importe unha revisión máis recente.",
                    },
                    "approval-invalid": {
                        lead: "A aprobación non conta",
                        text: "A aprobación non conta — non se puido verificar a aprobación de {{name}}: {{reason}}",
                    },
                    "approval-repeated": {
                        lead: "A mesma persoa aprobou dúas veces",
                        text: "A mesma persoa aprobou dúas veces — {{name}} aprobou máis dunha vez, e conta unha soa vez.",
                    },
                    "approver-key-usage": {
                        lead: "O aprobador non pode asinar",
                        text: "O aprobador non pode asinar — o certificado dun aprobador non está feito para asinar.",
                    },
                    "bad-signature": {
                        lead: "A sinatura non coincide",
                        text: "A sinatura non coincide — a sinatura do paquete non se verifica, así que se modificou despois de asinalo ou asinouno outra chave: {{reason}}",
                    },
                    "content-digest": {
                        lead: "A pegada do contido non coincide",
                        text: "A pegada do contido non coincide — o manifesto di {{expected}} e o seu contido dá {{actual}}.",
                    },
                    "duplicate-member": {
                        lead: "Nome de ficheiro repetido",
                        text: "Nome de ficheiro repetido — «{{file}}» aparece dúas veces en {{archive}}, así que dous lectores poderían coller ficheiros distintos.",
                    },
                    "file-changed": {
                        lead: "Modificado despois de asinar",
                        text: "Modificado despois de asinar — {{file}} ten SHA-256 {{actual}}, e o manifesto di {{expected}}. Non se leu nada do paquete.",
                    },
                    "file-extra": {
                        lead: "Ficheiro fóra do manifesto",
                        text: "Ficheiro fóra do manifesto — {{file}} está no paquete pero non se asinou. Non se leu nada do paquete.",
                    },
                    "file-missing": {
                        lead: "Falta un ficheiro asinado",
                        text: "Falta un ficheiro asinado — {{file}} está no manifesto e non no paquete. Non se leu nada do paquete.",
                    },
                    "invalid-time": {
                        lead: "Non é unha data e hora",
                        text: "Non é unha data e hora — «{{value}}» no manifesto non é unha data e hora.",
                    },
                    "member-too-large": {
                        lead: "Ficheiro demasiado grande",
                        text: "Ficheiro demasiado grande — «{{file}}» en {{archive}} ocupa, descomprimido, máis dos {{limit}} bytes que pode ocupar un ficheiro.",
                    },
                    "nested-too-deep": {
                        lead: "Demasiados zips aniñados",
                        text: "Demasiados zips aniñados — «{{file}}» está dentro de máis zips dos {{limit}} nos que pode estar aniñado un ficheiro.",
                    },
                    "no-importable": {
                        lead: "Nada que importar",
                        text: "Nada que importar — o paquete non ten official_election_setup.zip, o arquivo que le o importador.",
                    },
                    "report-template-changed": {
                        lead: "O modelo do informe cambiou",
                        text: "O modelo do informe cambiou — o modelo do informe {{report}} non é o aprobado: a súa pegada é {{actual}}, e a configuración asinada di {{expected}}.",
                    },
                    "report-template-missing": {
                        lead: "Falta o modelo do informe",
                        text: "Falta o modelo do informe — o informe {{report}} xérase co modelo «{{template}}», que non está na configuración, así que o seu deseño non se pode asinar.",
                    },
                    "report-unreadable": {
                        lead: "O informe non se pode asinar",
                        text: "O informe non se pode asinar — {{message}}",
                    },
                    "revoked-approver": {
                        lead: "Certificado de aprobador revogado",
                        text: "Certificado de aprobador revogado — o certificado dun aprobador foi revogado, así que a aprobación non conta.",
                    },
                    "revoked-signer": {
                        lead: "Chave de sinatura revogada",
                        text: "Chave de sinatura revogada — a chave que asinou este paquete foi revogada, e os seus paquetes rexéitanse.",
                    },
                    "rollback": {
                        lead: "Non é unha revisión máis recente",
                        text: "Non é unha revisión máis recente — a revisión {{revision}} non é máis recente cá revisión {{last}}, a última importada.",
                    },
                    "signed-in-the-future": {
                        lead: "Asinado no futuro",
                        text: "Asinado no futuro — o paquete indica {{at}} como momento da sinatura, e agora é {{now}}.",
                    },
                    "signer-key-usage": {
                        lead: "A chave de sinatura non pode asinar",
                        text: "A chave de sinatura non pode asinar — o certificado da chave que asinou este paquete non está feito para asinar.",
                    },
                    "too-few-approvals": {
                        lead: "Moi poucas aprobacións",
                        text: "Moi poucas aprobacións — {{count}} aprobacións válidas de persoas distintas, e fan falta {{required}}.",
                    },
                    "too-large": {
                        lead: "Paquete demasiado grande",
                        text: "Paquete demasiado grande — descomprimido ocupa máis dos {{limit}} bytes que pode ocupar un paquete: «{{file}}» en {{archive}} sobrepásaos.",
                    },
                    "too-many-members": {
                        lead: "Demasiados ficheiros",
                        text: "Demasiados ficheiros — {{archive}} contén máis ficheiros ca os {{limit}} que pode conter un paquete.",
                    },
                    "unhashable-content": {
                        lead: "Non se pode calcular a pegada",
                        text: "Non se pode calcular a pegada — non se puido escribir o contido da configuración para calcular a súa pegada: {{reason}}",
                    },
                    "unknown-format": {
                        lead: "Formato de manifesto descoñecido",
                        text: "Formato de manifesto descoñecido — o manifesto está no formato «{{format}}», que esta versión non pode ler.",
                    },
                    "unreadable-chain": {
                        lead: "Certificados do asinante ilexibles",
                        text: "Certificados do asinante ilexibles — non se puido ler a cadea de certificados do paquete: {{reason}}",
                    },
                    "unreadable-manifest": {
                        lead: "Manifesto ilexible",
                        text: "Manifesto ilexible — non se puido ler o manifesto do paquete: {{reason}}",
                    },
                    "unreadable-revocation-list": {
                        lead: "Lista de revogación ilexible",
                        text: "Lista de revogación ilexible — non se puido ler unha lista de revogación, así que non se pode aplicar: {{reason}}",
                    },
                    "unreadable-trust": {
                        lead: "Certificados de confianza ilexibles",
                        text: "Certificados de confianza ilexibles — non se puido ler o axuste {{setting}}: {{reason}}",
                    },
                    "unreadable-zip": {
                        lead: "Arquivo ilexible",
                        text: "Arquivo ilexible — non se puido ler {{archive}} como zip: {{reason}}",
                    },
                    "unsigned": {
                        lead: "Paquete sen asinar",
                        text: "Paquete sen asinar — non ten {{missing}}, e esta instalación só importa paquetes asinados.",
                    },
                    "untrusted-approver": {
                        lead: "Aprobador non fiable",
                        text: "Aprobador non fiable — o certificado dun aprobador non é de confianza: {{reason}}",
                    },
                    "untrusted-signer": {
                        lead: "Asinante non fiable",
                        text: "Asinante non fiable — a chave que asinou este paquete non é unha na que confíe esta instalación: {{reason}}",
                    },
                    "unwritable-manifest": {
                        lead: "Non se pode escribir o manifesto",
                        text: "Non se pode escribir o manifesto — non se puido escribir o manifesto: {{reason}}",
                    },
                    "needs-clock": {
                        lead: "Sen hora de confianza",
                        text: "Sen hora de confianza — esta comprobación precisa o reloxo da propia plataforma e non se deu ningún.",
                    },
                    "no-signing-policy": {
                        lead: "Sen política de sinatura",
                        text: "Sen política de sinatura — os paquetes de formato 2 precisan a política de sinatura instalada do tenant, e este non ten ningunha.",
                    },
                    "mixed-format": {
                        lead: "Formato de paquete mesturado",
                        text: "Formato de paquete mesturado — o formato do manifesto e os seus datos de sinatura non concordan: un manifesto de formato 2 di para quen está asinado, e un de formato 1 non.",
                    },
                    "wrong-tenant": {
                        lead: "Paquete doutro tenant",
                        text: "Paquete doutro tenant — o paquete aprobouse e asinouse para outro tenant.",
                    },
                    "policy-changed": {
                        lead: "A política de sinatura cambiou",
                        text: "A política de sinatura cambiou — o paquete aprobouse e asinouse cunha política de sinatura que non é a actual deste tenant.",
                    },
                    "final-signer-role": {
                        lead: "Rol de sinatura final incorrecto",
                        text: "Rol de sinatura final incorrecto — o rol da sinatura final debe ser final-signer.",
                    },
                    "final-signer-not-enrolled": {
                        lead: "Asinante final non inscrito",
                        text: "Asinante final non inscrito — a clave que fixo a sinatura final non está inscrita para este tenant.",
                    },
                    "final-signer-id-mismatch": {
                        lead: "Asinante final equivocado",
                        text: "Asinante final equivocado — o paquete nomea un asinante final, e a súa clave pertence a outro.",
                    },
                    "final-signer-approved": {
                        lead: "O asinante final tamén aprobou",
                        text: "O asinante final tamén aprobou — o asinante final tamén aprobou este paquete, e este tenant mantenos separados.",
                    },
                    "approval-algorithm": {
                        lead: "Algoritmo de aprobación rexeitado",
                        text: "Algoritmo de aprobación rexeitado — o formato 2 só acepta aprobacións feitas con RSA-PSS ou ECDSA P-256.",
                    },
                    "approval-role-label": {
                        lead: "O rol de aprobación non é approver",
                        text: "O rol de aprobación non é approver — toda aprobación de formato 2 debe levar o rol approver.",
                    },
                    "approver-id-mismatch": {
                        lead: "Clave de aprobador non inscrita",
                        text: "Clave de aprobador non inscrita — a clave dunha aprobación non está inscrita para o asinante que nomea, ou para este tenant.",
                    },
                    "approver-role": {
                        lead: "O asinante non pode aprobar",
                        text: "O asinante non pode aprobar — unha aprobación vén de alguén que non está inscrito como aprobador.",
                    },
                    "duplicate-signer": {
                        lead: "A mesma persoa aprobou dúas veces",
                        text: "A mesma persoa aprobou dúas veces — unha persoa inscrita aprobou máis dunha vez, con certificados distintos; cada persoa aproba unha vez.",
                    },
                    "downgrade-refused": {
                        lead: "Paquete de formato 1 rexeitado",
                        text: "Paquete de formato 1 rexeitado — este tenant só importa paquetes de formato 2.",
                    },
                    "companion-display-name": {
                        lead: "Sufixo do nome incorrecto",
                        text: "Sufixo do nome incorrecto — o nome dun evento ERT remata en ERT, e o dunha proba final non leva sufixo.",
                    },
                    "companion-census-missing": {
                        lead: "O evento ERT non ten censo",
                        text: "O evento ERT non ten censo — o evento ERT precisa o seu propio censo sintético no paquete; nunca se importa cos votantes oficiais.",
                    },
                    "companion-census-unexpected": {
                        lead: "A proba final nomea un censo",
                        text: "A proba final nomea un censo — un evento de proba final usa o censo oficial, así que non pode nomear un propio.",
                    },
                    "companion-census-member": {
                        lead: "Ruta do censo ERT non válida",
                        text: "Ruta do censo ERT non válida — o censo ERT debe ser unha ruta relativa a un ficheiro dentro do paquete.",
                    },
                    "companion-census-digest": {
                        lead: "Pegada do censo ERT non válida",
                        text: "Pegada do censo ERT non válida — a pegada do censo ERT debe ter 64 díxitos hexadecimais en minúscula.",
                    },
                    "companion-census-digest-mismatch": {
                        lead: "A pegada do censo ERT non coincide",
                        text: "A pegada do censo ERT non coincide — o censo ERT do paquete ten outra pegada distinta da asinada para o evento ERT.",
                    },
                    "companion-census-absent": {
                        lead: "Censo ERT ausente do paquete",
                        text: "Censo ERT ausente do paquete — o censo do evento ERT non é un ficheiro asinado do paquete.",
                    },
                    "companion-census-ambiguous": {
                        lead: "Censo ERT nomeado dúas veces",
                        text: "Censo ERT nomeado dúas veces — o censo do evento ERT coincide con máis dun ficheiro asinado do paquete.",
                    },
                },
                "ert": {
                    "roster-missing": {
                        lead: "Sen votantes ERT sintéticos",
                        text: "Sen votantes ERT sintéticos — o evento ERT precisa os seus votantes de proba: filas de Voters con ert = TRUE, area_name e authorized-election-ids. Os votantes reais nunca son o seu censo.",
                    },
                    "roster-without-event": {
                        lead: "Votantes ERT sen evento ERT",
                        text: "Votantes ERT sen evento ERT — o plan inclúe votantes ERT sintéticos pero non declara ningún evento ERT; rexéitanse en lugar de importarse co evento oficial.",
                    },
                },
                "plan": {
                    "not-a-plan": {
                        lead: "Non é un plan electoral",
                        text: "Non é un plan electoral — o ficheiro non se puido ler como tal: {{error}}",
                    },
                    "saved-by-newer-version": {
                        lead: "Gardado cunha versión máis nova",
                        text: "Gardado cunha versión máis nova — {{saved}} fronte a {{supported}}. Abrilo aquí descartaría en silencio o que esa versión engadise.",
                    },
                    "unreadable": {
                        lead: "Plan ilexible",
                        text: "Plan ilexible — {{error}}",
                    },
                },
                "project-tasks": {
                    "bad-kind": {
                        lead: "Tipo de tarefa descoñecido",
                        text: "Tipo de tarefa descoñecido — o tipo é task ou milestone.",
                    },
                    "member-invalid": {
                        lead: "Ficheiro de tarefas do proxecto rexeitado",
                        text: "Ficheiro de tarefas do proxecto rexeitado — as tarefas do proxecto do paquete non superaron as súas comprobacións: {{message}}",
                    },
                    "required-column": {
                        lead: "Columna de tarefas ausente ou repetida",
                        text: "Columna de tarefas ausente ou repetida — a lapela ProjectTasks precisa cada unha de id, kind, title, start, end exactamente unha vez.",
                    },
                    "text-required": {
                        lead: "Valor de tarefa que non é texto",
                        text: "Valor de tarefa que non é texto — as celas de ProjectTasks deben ser texto. Escribe as datas como marcas de tempo ISO 8601 con desprazamento, como 2027-03-01T09:00:00+01:00, para que a folla de cálculo non as converta en datas.",
                    },
                    "too-many": {
                        lead: "Demasiadas tarefas do proxecto",
                        text: "Demasiadas tarefas do proxecto — {{message}}. Reparte o traballo en menos tarefas.",
                    },
                    "unheaded-data": {
                        lead: "Datos de tarefas sen cabeceira",
                        text: "Datos de tarefas sen cabeceira — {{message}}. Pon unha cabeceira a esa columna ou baléiraa.",
                    },
                    "unknown-column": {
                        lead: "Columna de ProjectTasks descoñecida",
                        text: "Columna de ProjectTasks descoñecida — a lapela ProjectTasks só ten as columnas id, kind, title, start, end. Renoméaa ou elimínaa.",
                    },
                    "unreadable": {
                        lead: "Tarefas do proxecto ilexibles",
                        text: "Tarefas do proxecto ilexibles — {{message}}",
                    },
                },
                "reports": {
                    "duplicate": {
                        lead: "Informe configurado dúas veces",
                        text: "Informe configurado dúas veces — o informe {{report}} está configurado máis dunha vez para a mesma elección.",
                    },
                    "no-copies": {
                        lead: "Sen copias",
                        text: "Sen copias — o informe {{report}} está configurado para non imprimir ningunha copia. Indique polo menos unha.",
                    },
                    "template-type-mismatch": {
                        lead: "Modelo doutro tipo",
                        text: "Modelo doutro tipo — o informe {{report}} usa o modelo «{{template}}», que é un modelo de tipo {{template_type}}.",
                    },
                    "unknown-election": {
                        lead: "Elección descoñecida",
                        text: "Elección descoñecida — o informe {{report}} trata da elección «{{election}}», que este plan non ten.",
                    },
                    "unknown-template": {
                        lead: "Modelo descoñecido",
                        text: "Modelo descoñecido — o informe {{report}} usa o modelo «{{template}}», que a folla Templates do libro non ten.",
                    },
                    "unsupported-format": {
                        lead: "Formato non dispoñible",
                        text: "Formato non dispoñible — o informe {{report}} non se pode xerar en {{format}}.",
                    },
                },
                "schedule": {
                    "closes-before-opens": {
                        lead: "Pecha antes de abrir",
                        text: "Pecha antes de abrir — a votación nunca estaría aberta.",
                    },
                    "crosses-daylight-saving": {
                        lead: "Atravesa un cambio de hora",
                        text: "Atravesa un cambio de hora — a xanela dura unha hora máis ou unha hora menos do que indican as horas.",
                    },
                    "key-ceremony-not-first": {
                        lead: "Cerimonia de claves demasiado tarde",
                        text: "Cerimonia de claves demasiado tarde — a clave da elección ten que existir antes de que se poida cifrar un voto con ela.",
                    },
                    "tally-ceremony-too-early": {
                        lead: "Cerimonia de reconto demasiado cedo",
                        text: "Cerimonia de reconto demasiado cedo — contaría votos que aínda non se emitiron.",
                    },
                    "window-incomplete": {
                        lead: "Xanela de votación incompleta",
                        text: "Xanela de votación incompleta — haberá que abrir ou pechar o período a man no Portal de Administración.",
                    },
                },
                "scanovate": {
                    "credentials-included": {
                        lead: "Ficheiros con credenciais",
                        text: "Ficheiros con credenciais — o libro e os ficheiros de plan/importación derivados inclúen credenciais proporcionadas no realm, incluído o segredo real de Scanovate. Mantén estes ficheiros privados e cifrados ao almacenalos e transferilos; compárteos só con administradores autorizados para configurar este servizo.",
                    },
                },
                "signing": {
                    "duplicate-action": {
                        lead: "Dúas regras para unha acción",
                        text: "Dúas regras para unha acción — '{{action}}' ten máis dunha regra de sinatura. Deixa só unha.",
                    },
                    "signatures-out-of-range": {
                        lead: "Sinaturas fóra de rango",
                        text: "Sinaturas fóra de rango — a regra de '{{action}}' debe pedir entre {{min}} e {{max}} sinaturas.",
                    },
                    "expiry-out-of-range": {
                        lead: "Caducidade fóra de rango",
                        text: "Caducidade fóra de rango — unha solicitude de '{{action}}' debe caducar despois de 1 a 525.600 minutos (un ano), ou nunca.",
                    },
                    "export-unreadable": {
                        lead: "Axustes de sinatura ilexibles",
                        text: "Axustes de sinatura ilexibles — as regras de sinatura ou as comprobacións de certificados da exportación non se poden ler, así que a importación rexeitaríaas.",
                    },
                    "unknown-column": {
                        lead: "Columna de sinatura descoñecida",
                        text: "Columna de sinatura descoñecida — unha folla de sinaturas ten unha columna que non define. Renoméaa ou quítaa para que ningún axuste volva sen aviso ao seu valor por defecto.",
                    },
                    "checks-not-one-row": {
                        lead: "As comprobacións non son unha fila",
                        text: "As comprobacións non son unha fila — a folla SigningChecks debe ter exactamente unha fila.",
                    },
                    "matrix-unreadable": {
                        lead: "Matriz de aprobación ilexible",
                        text: "Matriz de aprobación ilexible — a cela de ApprovalMatrix non é JSON válido.",
                    },
                    "matrix-not-one-cell": {
                        lead: "A matriz non é unha cela",
                        text: "A matriz non é unha cela — a folla ApprovalMatrix debe ter unha fila cunha cela matrix.",
                    },
                    "not-a-number": {
                        lead: "Non é un número enteiro",
                        text: "Non é un número enteiro — un axuste de sinatura que conta sinaturas, minutos ou revisións debe ser un número enteiro.",
                    },
                    "row-unreadable": {
                        lead: "Fila de sinatura ilexible",
                        text: "Fila de sinatura ilexible — unha fila de sinaturas ten un valor que a plataforma non acepta, como unha acción descoñecida.",
                    },
                    "trust-not-carried": {
                        lead: "Confianza de certificados non conservada",
                        text: "Confianza de certificados non conservada — o arquivo aberto tiña '{{member}}', que o Architect non conserva. As sinaturas que dependan diso poden fallar ata que se restaure coa configuración de certificados autorizada da plataforma.",
                    },
                    "manual-verification-profile-conflict": {
                        lead: "Perfil de sinatura en conflito",
                        text: "Perfil de sinatura en conflito — este perfil substituiría «{{action}}». A regra non se modificou. Abre o plan sen o perfil en conflito para seguir editándoo.",
                    },
                    "manual-verification-receiver-required": {
                        lead: "Precísase un receptor compatible",
                        text: "Precísase un receptor compatible — este receptor non pode aplicar «{{action}}». A regra mantense no libro e no plan. Para xerar unha entrega, utiliza un Architect e un receptor que admitan a sinatura da verificación manual.",
                    },
                },
                "threshold": {
                    "above-trustees": {
                        lead: "Limiar demasiado alto",
                        text: "Limiar demasiado alto — esíxense {{threshold}} de {{trustees}} persoas depositarias, o que non se pode cumprir. A clave xeraríase e o resultado non se podería descifrar nunca.",
                    },
                    "one": {
                        lead: "Limiar de un",
                        text: "Limiar de un — calquera persoa depositaria pode abrir o reconto soa, diga o que diga a lista — a mesma garantía que ter unha soa, e ningunha fronte a esa persoa.",
                    },
                    "zero": {
                        lead: "Limiar de cero",
                        text: "Limiar de cero — o reconto poderíase abrir sen ninguén.",
                    },
                },
                "trustee": {
                    "email-malformed": {
                        lead: "Non é un enderezo de correo",
                        text: "Non é un enderezo de correo — «{{email}}» non o parece.",
                    },
                    "no-email": {
                        lead: "Persoa depositaria sen enderezo",
                        text: "Persoa depositaria sen enderezo — é como se lle convida á cerimonia de claves.",
                    },
                    "no-name": {
                        lead: "Persoa depositaria sen nome",
                        text: "Persoa depositaria sen nome — o importador resolve polo nome os membros da cerimonia de claves, comparándoos coas persoas depositarias xa dadas de alta no tenant, e un nome baleiro convértese en silencio nun membro que non existe.",
                    },
                },
                "trustees": {
                    "none": {
                        lead: "Sen persoas depositarias",
                        text: "Sen persoas depositarias — unha clave de elección necesita polo menos dúas persoas que a custodien. Cunha soa, esa persoa pode descifrar todas as papeletas pola súa conta, que é xusto a garantía que achega o cifrado.",
                    },
                    "only-one": {
                        lead: "Só unha persoa depositaria",
                        text: "Só unha persoa depositaria — unha clave de elección necesita polo menos dúas persoas que a custodien. Cunha soa, esa persoa pode descifrar todas as papeletas pola súa conta, que é xusto a garantía que achega o cifrado.",
                    },
                },
                "voter": {
                    "area-unknown": {
                        lead: "Circunscrición do votante descoñecida",
                        text: "Circunscrición do votante descoñecida — nada se chama «{{area}}». Os votantes emparéllanse coa súa circunscrición polo nome, así que este votante non recibiría papeleta. Copie o nome da circunscrición en vez de volver escribilo.",
                    },
                    "duplicate-username": {
                        lead: "Nome de usuario repetido",
                        text: "Nome de usuario repetido — «{{username}}» tamén está na fila {{first}}. Dous votantes que comparten nome de usuario convértense nunha soa conta, e esta substituiría a outra sen dicilo.",
                    },
                    "no-area": {
                        lead: "Votante sen circunscrición",
                        text: "Votante sen circunscrición — a circunscrición decide que papeleta recibe cada votante, e a construción rexeita unha fila do censo sen ela.",
                    },
                    "no-username": {
                        lead: "Votante sen nome de usuario",
                        text: "Votante sen nome de usuario — é co que accede e do que se deriva a súa conta.",
                    },
                },
                "voters": {
                    "duplicate-column": {
                        lead: "Columna indicada dúas veces",
                        text: "Columna indicada dúas veces — dúas columnas definen «{{column}}». Conserve só unha delas.",
                    },
                    "unreadable-row": {
                        lead: "Fila ilexible",
                        text: "Fila ilexible — a fila {{row}} non se puido ler: {{reason}}",
                    },
                    "vote-weight-misspelled": {
                        lead: "Columna do peso do voto mal escrita",
                        text: "Columna do peso do voto mal escrita — non se recoñece «{{column}}». A columna escríbese exactamente «{{expected}}»; se non, todos os votantes contaríanse con peso 1.",
                    },
                    "vote-weight-not-a-number": {
                        lead: "O peso do voto non é un número",
                        text: "O peso do voto non é un número — «{{value}}» na fila {{row}} debe ser un número enteiro entre 1 e {{max}}.",
                    },
                    "vote-weight-out-of-range": {
                        lead: "Peso do voto fóra de rango",
                        text: "Peso do voto fóra de rango — {{value}} na fila {{row}} debe estar entre {{min}} e {{max}}.",
                    },
                },
                "configuration-signing": {
                    "invalid-stored-policy": {
                        lead: "Política de sinatura ilexible",
                        text: "Política de sinatura ilexible — a política de sinatura gardada deste tenant non é válida, así que non se importa nada ata que un administrador garde unha válida.",
                    },
                    "no-package-roots": {
                        lead: "Sen raíces de sinatura de paquetes",
                        text: "Sen raíces de sinatura de paquetes — esíxense sinaturas, pero non hai ningunha autoridade de certificación para a clave de sinatura da organización.",
                    },
                    "no-staff-roots": {
                        lead: "Sen raíces de aprobadores",
                        text: "Sen raíces de aprobadores — esíxense aprobacións, pero non hai ningunha autoridade de certificación para os certificados dos aprobadores.",
                    },
                    "too-many-approvals": {
                        lead: "Demasiadas aprobacións esixidas",
                        text: "Demasiadas aprobacións esixidas — un tenant pode esixir como máximo 16 aprobacións.",
                    },
                    "no-approvals": {
                        lead: "Ningunha aprobación esixida",
                        text: "Ningunha aprobación esixida — esíxense sinaturas, pero ningunha aprobación, así que a un paquete abóndalle a sinatura final.",
                    },
                    "not-only-certificates": {
                        lead: "Non só certificados",
                        text: "Non só certificados — as raíces de confianza só poden conter certificados PEM; calquera outra cousa, sobre todo unha clave privada, rexéitase.",
                    },
                    "not-a-ca": {
                        lead: "A raíz non é unha autoridade",
                        text: "A raíz non é unha autoridade — unha raíz de confianza debe ser unha autoridade de certificación.",
                    },
                    "root-expired": {
                        lead: "Certificado raíz caducado",
                        text: "Certificado raíz caducado — unha raíz de confianza caducou e xa non pode avalar ningunha sinatura.",
                    },
                    "root-not-yet-valid": {
                        lead: "Raíz aínda non válida",
                        text: "Raíz aínda non válida — a validez dunha raíz de confianza aínda non comezou.",
                    },
                },
                "signing-policy": {
                    "unreadable": {
                        lead: "Ficheiro de política ilexible",
                        text: "Ficheiro de política ilexible — o ficheiro de política de sinatura non se pode ler como a política de sinatura dun tenant.",
                    },
                    "no-tenant": {
                        lead: "Política sen tenant",
                        text: "Política sen tenant — o ficheiro de política de sinatura debe indicar o seu tenant.",
                    },
                    "not-v2": {
                        lead: "A política non é de formato 2",
                        text: "A política non é de formato 2 — esta páxina precisa unha política de sinatura que esixa paquetes de formato 2.",
                    },
                },
                "request": {
                    "unreadable": {
                        lead: "Solicitude de aprobación ilexible",
                        text: "Solicitude de aprobación ilexible — o ficheiro de solicitude de aprobación non se pode ler.",
                    },
                    "unreadable-approvals": {
                        lead: "Aprobacións ilexibles",
                        text: "Aprobacións ilexibles — un ou máis ficheiros de aprobación non se poden ler.",
                    },
                },
            },
        },
        timezones: {
            abbr: {
                "Asia/Manila": "PhST",
            },
            name: {},
            city: {},
            offset: "GMT{{sign}}{{hours}}:{{minutes}}",
            option: "({{offset}}) {{city}}",
            optionPrimary: "{{option}} · principal",
            optionDetail: "{{countries}} · {{name}}",
            dateTimeZone: "{{dateTime}} {{zone}}",
            myTime: "{{dateTime}} {{zone}} · a miña hora",
            placeTime: "{{dateTime}} {{zone}} · {{place}}",
            voterDateTimeZone: "{{dateTime}} {{zoneName}}",
            onThisDevice: "Neste dispositivo: {{dateTime}}",
            gap: "{{dateTime}} non existe en {{city}} porque os reloxos se adiantan. Executarase á hora indicada.",
            overlap: "{{dateTime}} ocorre dúas veces en {{city}}. Úsase a primeira.",
        },
    },
}

export default galegoTranslation
