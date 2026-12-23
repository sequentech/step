// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//

import englishTranslation, {TranslationType} from "./en"

// SPDX-License-Identifier: AGPL-3.0-only
const galegoTranslation: TranslationType = {
    translations: {
        ballotPrivacy: {
            title: "Rexistro da urna",
            subtitle:
                "Todas as papeletas emitidas nesta elección, listadas cun pseudónimo en lugar do nome do votante.",
            private: "Os votantes só aparecen como pseudónimos",
            signed: "Asinado pola autoridade electoral e pola urna",
            device: "Comprobado no teu dispositivo",
            own: "A túa papeleta está na urna",
            listedAs: "Listada como",
            check: "Comprobar a miña papeleta",
            copy: "Copiar o ID da papeleta",
            ballotIdHelp: "Sobre o teu ID da papeleta",
            castTime: "Emitida o {{time}}",
            timesIn: "Fuso horario: {{zone}}",
            signedEntries: "Entradas asinadas do rexistro ({{count}})",
            noMatchHelp:
                "Comproba que non haxa erros de escritura. Os códigos usan os díxitos do 0 ao 9 e letras maiúsculas, sen I, L, O nin U.",
            helpSections: {
                pseudonyms: {
                    title: "Pseudónimos",
                    text: "Cada votante aparece cun pseudónimo, un código como 7QKM-2HXD. O rexistro nunca di quen é o votante.",
                },
                signatures: {
                    title: "Sinaturas",
                    text: "A autoridade electoral asina que clave de votante usa cada pseudónimo. A urna asina cada papeleta que recibe e cada emisión.",
                },
                checks: {
                    title: "Comprobacións no teu dispositivo",
                    text: "Abre unha papeleta para comprobar as súas sinaturas neste navegador. Calquera pode descargar as súas entradas asinadas e comprobalas de novo.",
                },
            },
            copied: "ID da papeleta copiado",
            copyFailed: "Non se puido copiar o ID da papeleta. Selecciona o código para copialo.",
            search: "Buscar un ID de papeleta ou un pseudónimo",
            placeholder: "ID de papeleta ou pseudónimo",
            clear: "Borrar a busca",
            ballots_one: "{{count}} papeleta",
            ballots_other: "{{count}} papeletas",
            matches: "{{count}} de {{total}} papeletas coinciden",
            capped: "Máis de {{count}} de {{total}} papeletas coinciden; escribe máis caracteres do código",
            ballotId: "ID da papeleta",
            pseudonym: "Pseudónimo",
            castAt: "Emitida",
            channel: "Canle",
            yours: "A túa",
            channels: {
                online: "En liña",
                kiosk: "Quiosco",
                telephone: "Teléfono",
            },
            previous: "Anterior",
            next: "Seguinte",
            rows: "Filas por páxina",
            noMatch: "Ningún ID de papeleta nin pseudónimo comeza por {{prefix}}",
            noBallots: "Aínda non se emitiu ningunha papeleta.",
            invalidPrefix:
                "Os códigos usan os díxitos do 0 ao 9 e letras maiúsculas, sen I, L, O nin U. Introduce ata oito caracteres.",
            loadError: "Non se puido cargar o rexistro da urna. Téntao de novo.",
            retry: "Tentar de novo",
            help: "Sobre o rexistro da urna",
            helpText:
                "Cada votante aparece cun pseudónimo, un código como 7QKM-2HXD. O rexistro nunca di quen é o votante. A autoridade electoral asina que clave de votante usa cada pseudónimo. Abre unha papeleta para comprobar as súas sinaturas neste navegador.",
            detailTitle: "Papeleta {{ballotId}}",
            checking: "Comprobando as sinaturas…",
            passed: "Superáronse as catro comprobacións",
            verified: "Comprobado neste dispositivo coas claves publicadas.",
            failed: "Fallou unha comprobación",
            failedHelp: "Non confíes nesta entrada.",
            pending: "Aínda se está a engadir ao rexistro",
            pendingHelp:
                "As entradas asinadas poden aparecer despois de emitir unha papeleta. Comproba de novo máis tarde.",
            proofError:
                "Non se puideron cargar as entradas asinadas nin as claves publicadas. Téntao de novo.",
            checkLabels: {
                binding: "Clave de votante rexistrada",
                received: "Papeleta recibida",
                ballotId: "ID da papeleta",
                cast: "Papeleta emitida",
            },
            checkDescriptions: {
                binding: "A autoridade electoral asinou que clave de votante usa este pseudónimo.",
                received: "A urna recibiu unha papeleta asinada con esa clave de votante.",
                ballotId: "O ID da papeleta calcúlase a partir desa papeleta asinada.",
                cast: "A mesma clave emitiu a papeleta e a urna confirmou a emisión.",
            },
            states: {
                passed: "Superada",
                failed: "Non coincide.",
                pending: "Aínda non está no rexistro.",
            },
            neverPublished:
                "Nunca se publica: o nome, o usuario, o enderezo IP, o país nin o dispositivo do votante.",
            download: "Descargar as entradas asinadas do rexistro",
            downloadAction: "Descargar",
            close: "Pechar",
            systemKey: "Clave do rexistro do evento electoral",
            boxKey: "Clave da urna",
            userLogs:
                "As entradas propias dun votante: inicios de sesión e mensaxes. As súas papeletas están no rexistro cun pseudónimo, polo que nunca aparecen aquí; só unha resolución rexistrada vincula ambos.",
            ballotSection: "Papeleta e pseudónimo",
            resolution: "Resolución do pseudónimo",
            resolutionHelp:
                "A resposta só lle chegou a quen a pediu. O votante nunca se nomea neste rexistro.",
            reason: "Motivo indicado",
            // Admin portal strings; the voting portal never renders them.
            settings: englishTranslation.translations.ballotPrivacy.settings,
            forensic: englishTranslation.translations.ballotPrivacy.forensic,
        },
        startup: {
            error: "Non se puido iniciar o portal de votación. Téntao de novo.",
            retry: "Tentar de novo",
        },
        contactChannel: {
            change: "Método de contacto",
            updated: "Cambiouse o seu contacto. Os códigos e os avisos envíanse agora alí.",
            cancelled: "O seu contacto non se cambiou.",
            failed: "Non puidemos cambiar como contactamos con vostede. Ténteo de novo máis tarde ou contacte co soporte.",
            close: "Pechar",
        },
        common: {
            goBack: "Volver",
            showMore: "Mostrar Máis",
            showLess: "Mostrar Menos",
        },
        audioInstructions: {
            screens: {
                "election-chooser":
                    "Esta páxina mostra as eleccións nas que pode votar. Use a tecla Tabulador para pasar dunha elección á seguinte. Cada elección ten un botón para comezar a votar. Prema Intro nese botón para abrir a súa papeleta.",
                "start":
                    "Esta páxina explica como votar. Primeiro elixe as súas opcións, despois revísaas e por último emite o seu voto. Use a tecla Tabulador para chegar ao botón que inicia a votación e prema Intro. Se se mostra unha declaración, marque antes a súa casa coa barra espazadora.",
                "ballot":
                    "Esta é a súa papeleta. Cada pregunta é un grupo de opcións, e a pregunta indica cantas pode elixir. Use a tecla Tabulador para moverse entre as opcións e a barra espazadora para marcar ou desmarcar unha. Cando remate, vaia ao botón para continuar, ao final da páxina, e prema Intro para revisar as súas opcións. Tamén hai un botón para borrar todas as súas opcións. Non se emite nada ata que o confirme na páxina de revisión.",
                "review":
                    "Esta páxina mostra as opcións que elixiu. Compróbeas con atención. Para cambiar algo, use o botón para editar a súa papeleta. Para emitir o seu voto, vaia ao botón para emitir a papeleta e prema Intro. O identificador da súa papeleta está ao principio da páxina. Pode copialo para localizar a súa papeleta máis adiante.",
                "confirmation":
                    "O seu voto foi emitido. Esta páxina mostra o identificador da súa papeleta, co que pode comprobar que se rexistrou. Pode copialo ou imprimir esta páxina. Cando remate, use o botón do final da páxina para finalizar.",
                "audit":
                    "Esta páxina permítelle auditar a súa papeleta en lugar de emitila. Mostra a información que pode comprobar co verificador de papeletas. Unha papeleta auditada non se emite, así que volva despois á súa papeleta para votar.",
                "ballot-locator":
                    "Esta páxina permítelle comprobar que unha papeleta se rexistrou. Escriba ou pegue un identificador de papeleta no campo de texto e prema Intro. O resultado aparece debaixo do campo.",
                "support-materials":
                    "Esta páxina mostra documentos que lle axudan a votar. Use a tecla Tabulador para moverse entre eles e prema Intro no botón dun documento para abrilo. Use o botón para volver á lista de eleccións.",
            },
        },
        captureProtection: {
            notice: {
                title: "A súa papeleta é secreta",
                text: "Non faga capturas de pantalla, gravacións de pantalla, fotos nin impresións da súa papeleta, e non lla amose a ninguén.",
            },
            reminders: {
                screenshot:
                    "Por favor, non faga capturas de pantalla da súa papeleta. É secreta: non a capture nin lla amose a ninguén.",
                print: "Non está permitido imprimir a súa papeleta. É secreta: non a capture nin lla amose a ninguén.",
                return: "Ola de novo. Lembre que a súa papeleta é secreta: non a capture, non lle faga fotos nin lla amose a ninguén.",
            },
            close: "Pechar",
            watermark: "Voto secreto · non capturar",
            cover: {
                title: "A súa papeleta está oculta",
                text: "Permanece oculta mentres esta xanela non está en uso, e volve amosarse cando vostede regresa.",
            },
            printBlocked: "Non está permitido imprimir a papeleta.",
        },
        a11y: {
            loading: "Cargando…",
            skipToContent: "Ir ao contido principal",
            helpAbout: "Axuda sobre {{topic}}",
            previewMaterial: "Vista previa de {{title}}",
            ballotsTable: "Papeletas",
            ballotLocatorTabs: "Seccións do localizador de papeletas",
            ballotIdLabel: "ID de voto",
            votingProgress: "Progreso da votación",
            stepOf: "Paso {{current}} de {{total}}",
            selectUpTo_one: "Seleccione ata {{count}} opción",
            selectUpTo_many: "Seleccione ata {{count}} opcións",
            selectUpTo_other: "Seleccione ata {{count}} opcións",
            selectExactly_one: "Seleccione {{count}} opción",
            selectExactly_many: "Seleccione {{count}} opcións",
            selectExactly_other: "Seleccione {{count}} opcións",
            selectBetween: "Seleccione entre {{min}} e {{max}} opcións",
        },
        candidatesList: {
            collapseToggle: "Alternar lista {{listTitle}}",
            showCandidates: "Mostrar candidatos",
            hideCandidates: "Ocultar candidatos",
            selectedCandidates_one: "{{count}} candidato seleccionado",
            selectedCandidates_many: "{{count}} candidatos seleccionados",
            selectedCandidates_other: "{{count}} candidatos seleccionados",
            expandAll: "Expandir todo",
            collapseAll: "Contraer todo",
        },
        breadcrumbSteps: {
            electionList: "Papeletas",
            ballot: "Papeleta",
            review: "Revisión",
            confirmation: "Confirmar",
            audit: "Auditoría",
        },
        footer: {
            poweredBy: "Desenvolvido por <1></1>",
        },
        contest: {
            acclamation: {
                description:
                    "Esta pregunta resolveuse por aclamación. As súas candidaturas resultan elixidas sen votación, polo que non se pode seleccionar ningunha opción nin se rexistra ningún voto.",
            },
            paperBallot: {
                voteForNoMoreThan_one: "Vote por non máis de {{count}}",
                voteForNoMoreThan_many: "Vote por non máis de {{count}}",
                voteForNoMoreThan_other: "Vote por non máis de {{count}}",
            },
        },
        votingScreen: {
            backButton: "Volver",
            reviewButton: "Seguinte",
            clearButton: "Limpar selección",
            ballotHelpDialog: {
                title: "Sobre a pantalla da papeleta",
                content:
                    "Esta pantalla mostra a pregunta na que es elixible para votar. Activa a caixa á dereita para seleccionar un Candidato/Resposta. Para restablecer, fai clic en “<b>Limpar selección</b>”; para continuar, fai clic en “<b>Seguinte</b>”.",
                ok: "Aceptar",
            },
            nonVotedDialog: {
                title: "Voto inválido ou en branco",
                content:
                    "Algunhas das túas respostas farán que a papeleta sexa inválida ou quede en branco en unha ou máis preguntas.",
                ok: "Volver e revisar",
                continue: "Continuar",
                cancel: "Cancelar",
            },
            warningDialog: {
                title: "Revisa a túa papeleta",
                content:
                    "A túa papeleta contén seleccións que poden necesitar a túa atención (como seleccionar menos opcións das permitidas). A túa papeleta é válida e contarase tal como se enviou.",
                ok: "Voltar e revisar",
                continue: "Continuar",
                cancel: "Cancelar",
            },
            blankBallotDialog: {
                title: "Non seleccionou ningún candidato",
                content:
                    "Non fixo ningunha selección. A súa papeleta emitirase como papeleta en branco, o cal é unha elección válida e deliberada e contabilizarase como tal.",
                continue: "Continuar",
                cancel: "Cancelar",
            },
        },
        startScreen: {
            startButton: "Comezar a votar",
            declineToVoteButton: "Absterse de votar",
            declineToVoteDialog: {
                title: "Confirmar abstención de voto",
                content:
                    "Seguro que queres absterte de votar?<br />Irás directamente á revisión e o teu estado de participación gardarase como <b>Abstívose de votar</b>.",
                continue: "Absterse de votar",
                cancel: "Cancelar",
            },
            instructionsTitle: "Como votar",
            instructionsDescription: "Siga estes pasos para votar:",
            step1Title: "1. Selecciona as túas opcións",
            step1Description:
                "Elixe os teus candidatos e responde a cada pregunta. Podes editar a túa papeleta ata estar listo.",
            step2Title: "2. Revisa a túa papeleta",
            step2Description:
                "Encriptaremos a túa papeleta e mostrarémosche unha revisión final. Recibirás un ID de seguimento único.",
            step3Title: "3. Emite a túa papeleta",
            step3Description:
                "Emite a túa papeleta para que quede rexistrada, ou auditala para confirmar que foi encriptada correctamente.",
        },
        reviewScreen: {
            castRecovery: {
                uncertain:
                    "Non se confirmou o resultado do envío. Pode tentar de novo a mesma solicitude ou comprobar o identificador da papeleta antes de comezar de novo.",
                checkBallot: "Comprobar papeleta",
            },
            acclamation: {
                title: "Resolto por aclamación",
                helpDialog: {
                    title: "Información: Aclamación",
                    content:
                        "Esta pantalla mostra o que se resolveu por aclamación. Como non se puido seleccionar ningunha opción, non se emite ningunha papeleta e non hai nada que verificar despois.",
                    ok: "Aceptar",
                },
                description:
                    "Revisa o que se resolveu por aclamación nesta elección. Non se emitirá ningunha papeleta.",
                finishButton: "Rematar",
            },
            title: "Revisa a túa papeleta",
            description:
                "Fai clic en “<b>Editar papeleta</b>” para cambiar as túas seleccións, “<b>Emitir papeleta</b>” para confirmar, ou “<b>Comproba a papeleta</b>” para auditala.",
            descriptionNoAudit:
                "Fai clic en “<b>Editar papeleta</b>” para cambiar as túas seleccións, ou “<b>Emitir papeleta</b>” para confirmar.",
            backButton: "Editar papeleta",
            castBallotButton: "Emitir papeleta",
            auditButton: "Comproba a papeleta",
            copyBallotId: "Copiar o ID da papeleta",
            ballotIdCopied: "ID da papeleta copiado",
            ballotIdCopyError: "Non se puido copiar o ID da papeleta",
            copyBallotIdShort: "Copiar",
            ballotIdCopiedShort: "Copiado",
            reviewScreenHelpDialog: {
                title: "Sobre a pantalla de revisión",
                content:
                    "Esta pantalla permíteche revisar as túas seleccións antes de emitir a papeleta.",
                ok: "Aceptar",
            },
            ballotIdHelpDialog: {
                title: "O voto non foi emitido",
                content:
                    "<p>Este é o teu ID de seguimento da papeleta, pero <b>o teu voto aínda non foi emitido</b>. Se tentas rastrexar a papeleta, non a atoparás.</p><p>A razón pola que mostramos o ID de seguimento nesta fase é permitirche auditar a corrección da papeleta encriptada antes de emitila.</p>",
                ok: "Entendo que o meu voto non foi emitido",
                cancel: "Cancelar",
            },
            auditBallotHelpDialog: {
                title: "Queres auditar a papeleta?",
                content:
                    "<p>Ten en conta que auditar a túa papeleta anularaa, polo que terás que reiniciar o proceso de votación. O proceso de auditoría permíteche verificar que a túa papeleta está correctamente codificada, pero implica pasos técnicos avanzados. Recomendamos continuar só se estás seguro das túas habilidades técnicas. Se só queres emitir a túa papeleta, fai clic en <u>Cancelar</u> para volver á pantalla de revisión.</p>",
                ok: "Si, quero descartar a miña papeleta para auditala",
                cancel: "Cancelar",
            },
            confirmCastVoteDialog: {
                title: "Estás seguro de que queres emitir o teu voto?",
                content: "Tras confirmar, o teu voto será emitido.",
                ok: "Si, quero emitir o meu voto",
                cancel: "Cancelar",
            },
            confirmCastBlankBallotDialog: {
                title: "Está seguro de que quere emitir unha papeleta en branco?",
                content:
                    "Non seleccionou ningún candidato. Unha vez confirme, a súa papeleta emitirase en branco.",
                ok: "Si, quero emitir a miña papeleta en branco",
                cancel: "Cancelar",
            },
            unfilledContestsDialog: {
                title: "Hai seleccións sen completar",
                content:
                    "Pode deixar seleccións en branco ou escoller menos opcións das permitidas. Revise o seguinte antes de continuar.",
                selected: "{{selected}} de {{max}} seleccionadas",
                nothingSelected: "Sen selección",
                ok: "Continuar con estas seleccións",
                cancel: "Revisar seleccións",
            },
            error: {
                NETWORK_ERROR:
                    "Houbo un problema de rede. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                UNABLE_TO_FETCH_DATA:
                    "Houbo un problema ao obter os datos. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                LOAD_ELECTION_EVENT:
                    "Non se pode cargar o evento de eleccións. Inténtao de novo máis tarde.",
                CAST_VOTE:
                    "Houbo un erro descoñecido ao emitir o voto. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_AreaNotFound:
                    "Houbo un erro ao emitir o voto: área non atopada. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_CheckStatusFailed:
                    "A elección non permite emitir o voto. A elección pode estar pechada, arquivada ou podes estar intentando votar fóra do período de gracia.",
                CAST_VOTE_InternalServerError:
                    "Produciuse un erro interno ao emitir o voto. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_QueueError:
                    "Houbo un problema ao procesar o teu voto. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_Unauthorized:
                    "Non estás autorizado para emitir un voto. Contacta co soporte para obter axuda.",
                CAST_VOTE_ElectionEventNotFound:
                    "Non se puido atopar o evento de eleccións. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_ElectoralLogNotFound:
                    "Non se puido atopar o rexistro de votación. Contacta co soporte para obter axuda.",
                CAST_VOTE_CheckPreviousVotesFailed:
                    "Produciuse un erro ao comprobar o estado do teu voto. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_GetClientCredentialsFailed:
                    "Non se puideron verificar as túas credenciais. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_GetAreaIdFailed:
                    "Produciuse un erro ao verificar a túa área de votación. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_GetTransactionFailed:
                    "Produciuse un erro ao procesar o teu voto. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_DeserializeBallotFailed:
                    "Produciuse un erro ao ler a túa papeleta. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_DeserializeContestsFailed:
                    "Produciuse un erro ao ler as túas seleccións. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_PokValidationFailed:
                    "Non se puido validar o teu voto. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_UuidParseFailed:
                    "Produciuse un erro ao procesar a túa solicitude. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_unexpected:
                    "Produciuse un erro descoñecido ao emitir o voto. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CAST_VOTE_timeout:
                    "Erro de tempo de espera ao emitir o voto. Por favor, inténteo de novo máis tarde ou contacte co soporte para obter axuda.",
                CAST_VOTE_InsertFailedExceedsAllowedRevotes:
                    "Superou o límite de renovacións de voto. Por favor, inténteo de novo máis tarde ou contacte co soporte para obter axuda.",
                CAST_VOTE_CheckRevotesFailed:
                    "Superou o número permitido de renovacións de voto. Por favor, inténteo de novo máis tarde ou contacte co soporte para obter axuda.",
                CAST_VOTE_CheckVotesInOtherAreasFailed:
                    "Xa votou noutra área. Por favor, inténteo de novo máis tarde ou contacte co soporte para obter axuda.",
                CAST_VOTE_UnknownError:
                    "Produciuse un erro descoñecido ao emitir o voto. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                NO_BALLOT_SELECTION:
                    "O estado de selección para esta elección non está presente. Asegúrate de que seleccionaches as túas eleccións correctamente ou contacta co soporte.",
                NO_BALLOT_STYLE: "O estilo da papeleta non está dispoñible. Contacta co soporte.",
                NO_AUDITABLE_BALLOT: "Non hai papeleta auditable dispoñible. Contacta co soporte.",
                INCONSISTENT_HASH:
                    "Houbo un erro relacionado co proceso de hash da papeleta. O ID da Papeleta: {{ballotId}} non é consistente co hash da Papeleta Auditable: {{auditableBallotHash}}. Informa deste problema ao soporte.",
                ELECTION_EVENT_NOT_OPEN: "O evento de eleccións está pechado. Contacta co soporte.",
                PARSE_ERROR:
                    "Houbo un erro ao analizar a papeleta. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                DESERIALIZE_AUDITABLE_ERROR:
                    "Houbo un erro ao deserializar a papeleta auditable. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                DESERIALIZE_HASHABLE_ERROR:
                    "Houbo un erro ao deserializar a papeleta hashable. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                CONVERT_ERROR:
                    "Houbo un erro ao converter a papeleta. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                SERIALIZE_ERROR:
                    "Houbo un erro ao serializar a papeleta. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                UNKNOWN_ERROR:
                    "Houbo un erro. Inténtao de novo máis tarde ou contacta co soporte para obter axuda.",
                REAUTH_FAILED:
                    "A autenticación fallou. Inténtao de novo ou contacta co soporte para obter axuda.",
                SESSION_EXPIRED:
                    "A túa sesión expirou. Por favor, comeza de novo dende o principio.",
                CAST_VOTE_BallotIdMismatch:
                    "O identificador da papeleta non coincide co do voto emitido.",
                SESSION_STORAGE_ERROR:
                    "O almacenamento de sesión non está dispoñible. Por favor, inténteo de novo ou contacte co soporte.",
                PARSE_BALLOT_DATA_ERROR:
                    "Houbo un erro ao analizar os datos da papeleta. Por favor, inténteo de novo máis tarde ou contacte co soporte para obter axuda.",
                NOT_VALID_BALLOT_DATA_ERROR:
                    "Os datos da papeleta non son válidos. Por favor, inténteo de novo máis tarde ou contacte co soporte para obter axuda.",
                FETCH_DATA_TIMEOUT_ERROR:
                    "Erro de tempo de espera ao obter os datos. Por favor, inténteo de novo máis tarde ou contacte co soporte para obter axuda.",
                TO_HASHABLE_BALLOT_ERROR:
                    "Erro ao converter a papeleta hashable. Por favor, inténteo de novo máis tarde ou contacte co soporte para obter axuda.",
                INTERNAL_ERROR:
                    "Houbo un erro interno ao emitir o voto. Por favor, inténteo de novo máis tarde ou contacte co soporte para obter axuda.",
            },
            declineToVote: "Absterse de votar",
            blankBallot: "Papeleta en branco",
        },
        confirmationScreen: {
            acclamation: {
                title: "Resolto por aclamación",
                description:
                    "Todas as preguntas desta elección resolvéronse por aclamación, polo que non se emitiu ningunha papeleta e non hai identificador de papeleta que consultar.",
                helpDialog: {
                    title: "Información: Aclamación",
                    content:
                        "Todas as preguntas desta elección resolvéronse por aclamación: as súas candidaturas resultan elixidas sen votación. Como non se emitiu ningunha papeleta, non hai identificador de papeleta, comprobante nin código QR que verificar.",
                    ok: "Aceptar",
                },
            },
            title: "O teu voto foi emitido",
            description:
                "O código de confirmación abaixo verifica que <b>o teu voto foi emitido correctamente</b>. Podes usar este código para verificar que a túa papeleta foi contada.",
            blankBallot: {
                description:
                    "A súa papeleta emitiuse en branco, o cal é unha elección válida e deliberada.",
            },
            ballotId: "ID da Papeleta",
            printButton: "Imprimir",
            finishButton: "Rematar",
            remainingElectionsError:
                "Non puidemos comprobar se tes máis eleccións nas que votar. Téntao de novo.",
            retryButton: "Tentar de novo",
            verifyCastTitle: "Verifica que o teu voto foi emitido",
            verifyCastDescription:
                "Podes verificar en calquera momento que o teu voto foi emitido correctamente usando o seguinte código QR:",
            confirmationHelpDialog: {
                title: "Sobre a pantalla de confirmación",
                content:
                    "Esta pantalla amosa que o teu voto foi emitido correctamente. Podes verificar que a papeleta foi almacenada na urna.",
                ok: "Aceptar",
            },
            demoPrintDialog: {
                title: "Imprimindo papeleta",
                content: "Impresión desactivada en modo de demostración",
                ok: "Aceptar",
            },
            demoBallotUrlDialog: {
                title: "ID da Papeleta",
                content: "Non se pode usar o código, desactivado en modo de demostración.",
                ok: "Aceptar",
            },
            ballotIdHelpDialog: {
                title: "Sobre o ID da Papeleta",
                content:
                    "O ID da Papeleta é un código que permite atopar a túa papeleta na urna, este ID é único e non contén información sobre as túas seleccións.",
                ok: "Aceptar",
            },
            ballotIdDemoHelpDialog: {
                title: "Sobre o ID da Papeleta",
                content:
                    "O ID da Papeleta é un código que permite atopar a túa papeleta na urna, este ID é único e non contén información sobre as túas seleccións.",
                ok: "Aceptar",
            },
            errorDialogPrintBallotReceipt: {
                title: "Erro",
                content: "Produciuse un erro, por favor inténteo de novo",
                ok: "OK",
            },
            demoQRText: "O rastrexador de papeletas está desactivado en modo de demostración",
        },
        auditScreen: {
            confirmingAudit: "Confirmando que esta papeleta xa non se pode emitir…",
            auditUnavailable:
                "Non se puido auditar a papeleta. Non se revelou o seu contido. Téntao de novo.",
            printButton: "Imprimir",
            restartButton: "Comezar a votar",
            title: "Comproba a túa Papeleta",
            description: "Segue os pasos abaixo para comprobar a túa papeleta:",
            step1Title: "1. Descarga ou copia a seguinte información",
            step1Description:
                "O teu <b>ID da Papeleta</b> aparece na parte superior da pantalla e a túa papeleta encriptada abaixo:",
            step1HelpDialog: {
                title: "Copia a Papeleta Encriptada",
                content:
                    "Podes descargar ou copiar a túa papeleta encriptada para auditala e verificar que o contido encriptado contén as túas seleccións.",
                ok: "Aceptar",
            },
            downloadButton: "Descargar",
            step2Title: "2. Verifica a túa papeleta",
            step2Description:
                "<VerifierLink>Accede ao verificador de papeletas</VerifierLink>, abrirase unha nova pestana no teu navegador.",
            step2HelpDialog: {
                title: "Tutorial de auditoría da papeleta",
                content:
                    "Para auditar a túa papeleta, necesitarás seguir os pasos mostrados no tutorial, o que inclúe a descarga dunha aplicación de escritorio usada para verificar a papeleta encriptada de forma independente do sitio web.",
                ok: "Aceptar",
            },
            bottomWarning:
                "Por razóns de seguridade, ao auditar a túa papeleta, esta debe ser anulada. Para continuar co proceso de votación, necesitas facer clic en ‘<b>Comezar a votar</b>’ abaixo.",
        },
        electionSelectionScreen: {
            title: "Papeletas",
            description: "Selecciona a papeleta na que queres votar",
            chooserHelpDialog: {
                title: "Sobre a lista de papeletas",
                content:
                    "Esta pantalla amosa a lista de papeletas nas que podes votar. Só poderás acceder á papeleta se o período de votación está aberto.",
                ok: "OK",
            },
            noResults: "Sen papeletas por agora.",
            resultsButton: "Ver resultados",
            demoDialog: {
                title: "Cabina de votación de demostración",
                content:
                    "Estás entrando nunha cabina de votación de demostración. <strong>O teu voto non será emitido.</strong> Só para fins de demostración.",
                ok: "Entendo que o meu voto non será emitido",
            },
            errors: {
                noVotingArea:
                    "Non estás rexistrado como votante nesta elección. Por favor, contacta co soporte.",
                networkError:
                    "Houbo un problema de rede. Inténteo de novo máis tarde ou contacte co soporte para obter asistencia.",
                unableToFetchData:
                    "Houbo un problema ao recuperar os datos. Inténteo de novo máis tarde ou contacte co soporte para obter asistencia.",
                noElectionEvent:
                    "O evento electoral non existe. Inténteo de novo máis tarde ou contacte co soporte para obter asistencia.",
                ballotStylesEmlError:
                    "Houbo un erro co estilo de papeleta publicado. Inténteo de novo máis tarde ou contacte co soporte para obter asistencia.",
                obtainingElectionFromID:
                    "Houbo un erro ao obter as eleccións asociadas cos seguintes IDs de elección: {{electionIds}}. Inténteo de novo máis tarde ou contacte co soporte para obter asistencia.",
            },
            alerts: {
                noElections:
                    "Aínda non hai eleccións nas que poidas votar. As túas eleccións aínda non teñen unha papeleta publicada. Inténteo de novo máis tarde ou contacte co soporte para obter asistencia.",
                electionEventNotPublished:
                    "O evento electoral aínda non foi publicado. Inténteo de novo máis tarde ou contacte co soporte para obter asistencia.",
            },
            materialsGate: {
                instructions:
                    "Debes ler <MaterialsLink>{{materialsTitle}}</MaterialsLink> antes de poder votar.",
            },
            votingClosedAt: "A votación pechou o {{close}} ({{localClose}}).",
            votingClosedOn: "A votación pechou o {{close}}.",
            votingNotOpen: "A votación non está aberta para esta papeleta agora mesmo.",
        },
        errors: {
            encoding: {
                notEnoughChoices: "Non hai suficientes opcións para decodificar",
                writeInChoiceOutOfRange: "Opción de escritura libre fóra de rango: {{index}}",
                writeInNotEndInZero: "A escritura libre non remata en 0",
                bytesToUtf8Conversion:
                    "Erro ao converter a escritura libre de bytes a cadea UTF-8: {{errorMessage}}",
                ballotTooLarge: "A papeleta é máis grande do esperado",
                duplicatedSelection: "A mesma opción foi seleccionada máis dunha vez",
                blankBallotWithSelections:
                    "A papeleta está marcada como en branco, pero a pregunta ten seleccións",
            },
            explicit: {
                notAllowed:
                    "A papeleta está marcada como explicitamente inválida, pero a pregunta non o permite",
                alert: "Esta selección contarase como un voto inválido",
            },
            page: {
                oopsWithStatus: "Vaia! {{status}}",
                oopsWithoutStatus: "Vaia! Erro inesperado",
                somethingWrong: "Algo saiu mal.",
                invalidLoginHintParametersTitle: "Ligazón de votación non válida",
                invalidLoginHintParametersMessage:
                    "Esta ligazón de votación contén información de acceso non válida. Solicite unha nova ligazón e ténteo de novo.",
                certAuthFailedTitle: "Erro de Autenticación con Certificado",
                certAuthFailedMessage:
                    "Non foi posible verificar o seu certificado. Comprobe que está a usar un certificado de votante válido e ténteo de novo.",
            },
        },
        materials: {
            common: {
                label: "Materiais de apoio",
                back: "Voltar á lista de papeletas",
                close: "Pechar",
                preview: "Previsualizar",
                download: "Descargar",
            },
            mandatory: {
                checkboxLabel: "Lin os Materiais de apoio",
                continueButton: "Continuar",
                error: "Houbo un problema ao rexistrar a túa confirmación. Inténtao de novo.",
            },
        },
        slates: {
            title: "Candidaturas conxuntas",
            description:
                "Unha candidatura conxunta é un grupo de candidatos que se presentan xuntos. Cada candidato mostra a candidatura á que pertence.",
            independent: "Independente",
            contestMembers: "Candidatos de {{slate}} para {{contest}}",
            noCandidate: "Sen candidato",
            coverage: {
                full: "Candidatura completa",
                singleContest: "Só {{contest}}",
                partial: "Candidatura parcial",
                candidates_one: "{{count}} candidato",
                candidates_other: "{{count}} candidatos",
                offices_one: "{{count}} cargo",
                offices_other: "{{count}} cargos",
            },
            candidateList: {
                show: "Amosar candidaturas",
                hide: "Agochar candidaturas",
            },
            tabs: {
                label: "Formas de cubrir a súa papeleta",
                slates: "Elixir unha lista",
                candidates: "Candidaturas individuais",
            },
            review: {
                title: "As túas seleccións",
                total: "Candidaturas seleccionadas: {{selected}} de {{seats}}",
                slate: "{{slate}}: {{status}}",
                independent: "Candidaturas independentes seleccionadas: {{count}}",
                note: "O teu voto rexístrase para cada candidatura seleccionada. Unha lista non é un voto por si mesma.",
                contestCount: "{{selected}} de {{max}} seleccionadas",
                edit: "Editar",
                editLabel: "Editar {{contest}}",
            },
            selection: {
                all: "As {{total}} seleccionadas",
                mixed: "Mixta · {{selected}} de {{total}} seleccionadas",
                partly: "Seleccionada en parte · {{selected}} de {{total}}",
                selected: "Seleccionada",
                edit: "Editar a selección",
            },
            apply: {
                button: "Elixir esta candidatura",
                buttonLabel: "Elixir a candidatura {{slate}}",
                chosen: "{{slate}} elixida. Candidatos seleccionados: {{candidates}}. Contendas: {{contests}}.",
                overMaximum:
                    "{{slate}} non se pode elixir: ten {{candidates}} candidaturas para {{contest}}, que permite {{max}}. Pode seguir elixindo candidaturas individualmente.",
                unavailable:
                    "{{slate}} non se pode elixir nesta papeleta. Pode seguir elixindo candidaturas individualmente.",
                replaceDialog: {
                    title: "Substituír as túas opcións actuais?",
                    content:
                        "Elixir {{slate}} substitúe as túas opcións nas contendas seguintes. O resto das túas opcións non cambia.",
                    removed: "Quítase:",
                    added: "Selecciónase no seu lugar:",
                    ok: "Substituír opcións",
                    cancel: "Manter as miñas opcións",
                },
            },
        },
        ballotLocator: {
            title: "Busca a túa Papeleta",
            titleResult: "Resultado da túa busca de Papeleta",
            description: "Verifica que a túa Papeleta foi correctamente enviada",
            locate: "Busca a túa Papeleta",
            locateAgain: "Buscar outra Papeleta",
            found: "O teu ID de papeleta {{ballotId}} foi atopado",
            notFound: "O teu ID de papeleta {{ballotId}} non foi atopado",
            ambiguous:
                "Máis dunha das túas papeletas coincide con {{ballotId}}. Usa o ID completo da papeleta.",
            contentDesc: "Este é o contido da túa Papeleta:",
            contentSealed:
                "A súa papeleta está almacenada de forma selada, polo que o seu contido non se mostra aquí.",
            wrongFormatBallotId: "Formato incorrecto para o ID da Papeleta",
            ballotIdNotFoundAtFilter:
                "Non atopado, comprobe que o ID da Papeleta seja correcto e pertenezca a este usuario.",
            filterByBallotId: "Filtrar por ID da Papeleta",
            totalBallots: "Papeletas: {{total}}",
            checksAvailableUntil: "Podes comprobar a túa papeleta ata o {{date}}.",
            checksEnded: "As comprobacións remataron o {{date}}.",
            castAt: "Emitido o {{date}}",
            steps: {
                lookup: "Busca a túa Papeleta",
                result: "Resultado",
            },
            titleHelpDialog: {
                title: "Sobre o localizador de papeleta",
                content:
                    "O localizador de papeletas permíteche introducir o ID da papeleta para atopar o teu voto e confirmar que foi rexistrado correctamente.",
                ok: "Aceptar",
            },
            tabs: {
                logs: "Rexistros",
                ballotLocator: "Busca de Papeleta",
            },
            column: {
                statement_kind: "Tipo",
                statement_timestamp: "Marca de tempo",
                ballot_id: "ID da papeleta",
            },
        },
    },
}

export default galegoTranslation
