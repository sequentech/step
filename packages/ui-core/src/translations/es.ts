// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {TranslationType} from "./en"

const spanishTranslation: TranslationType = {
    translations: {
        language: "Español",
        breadcrumbSteps: {
            select: "Seleccionar un Verificador",
            import: "Importar Datos",
            verify: "Verificar",
            finish: "Terminar",
        },
        electionEventBreadcrumbSteps: {
            created: "Creado",
            keys: "Claves",
            publish: "Publicar",
            started: "Iniciado",
            ended: "Finalizado",
            results: "Resultados",
        },
        a11y: {
            closeDialog: "Cerrar diálogo",
            languageSelector: "Idioma: {{language}}",
            dismissMessage: "Descartar mensaje",
            ballotIdHelp: "Acerca de su ID de voto",
            loading: "Cargando",
            severity: {
                error: "Error",
                warning: "Advertencia",
                success: "Correcto",
                info: "Información",
            },
            selectList: "Seleccionar toda la lista",
            preferenceLabel: "Preferencia",
            writeInFor: "Nombre del candidato por escrito",
        },
        accessibility: {
            button: "Accesibilidad",
            title: "Ajustes de accesibilidad",
            description: "Cambie el aspecto de este sitio en este dispositivo.",
            textSize: {
                label: "Tamaño del texto",
                default: "Predeterminado",
                large: "Grande",
                larger: "Más grande",
            },
            contrast: {
                label: "Contraste",
                default: "Predeterminado",
                high: "Alto contraste",
            },
            textSpacing: {
                label: "Espaciado del texto",
                default: "Predeterminado",
                wide: "Amplio",
            },
            motion: {
                label: "Movimiento",
                default: "Predeterminado",
                reduced: "Reducido",
            },
            reset: "Restablecer ajustes",
            close: "Cerrar",
            applied: "{{setting}}: {{value}}",
            resetDone: "Ajustes restablecidos",
        },
        audioInstructions: {
            label: "Instrucciones en audio",
            play: "Escuchar las instrucciones",
            pause: "Pausar las instrucciones",
            resume: "Reanudar las instrucciones",
            stop: "Detener las instrucciones",
            showTranscript: "Leer las instrucciones",
            hideTranscript: "Ocultar las instrucciones",
            playing: "Reproduciendo las instrucciones",
            paused: "Instrucciones en pausa",
            stopped: "Instrucciones detenidas",
        },
        candidate: {
            moreInformationLink: "Más información",
            writeInsPlaceholder: "Teclee aquí el candidato por escrito",
            blankVote: "Voto en blanco",
            preferential: {
                position: "Posición",
                none: "Ninguna",
                ordinals: {
                    first: "º",
                    second: "º",
                    third: "º",
                    other: "º",
                },
            },
        },
        homeScreen: {
            title: "Verificador de Voto Sequent",
            description1:
                "El verificador de voto se usa cuando el votante elige auditar la papeleta en la cabina de votación. La verificación debe tomar de 1 a 2 minutos.",
            description2:
                "El verificador de voto le permite al votante asegurarse de que el voto cifrado capture correctamente las selecciones realizadas en la cabina de votación. Permitir realizar esta verificación se denomina verificabilidad de transmisión según lo previsto y evita errores y actividades maliciosas durante el cifrado del voto.",
            descriptionMore: "Más información",
            startButton: "Seleccione fichero",
            dragDropOption: "O arrastre el fichero aquí",
            importErrorDescription:
                "Hubo un problema al importar el voto auditable. ¿Eligió el archivo correcto?",
            importErrorMoreInfo: "Más información",
            importErrorTitle: "Error",
            useSampleText: "¿No tiene un voto verificable?",
            useSampleLink: "Use un voto verificable de ejemplo",
        },
        confirmationScreen: {
            title: "Verificador de Voto Sequent",
            topDescription1:
                "En base a la información del voto auditable importado, calculamos que:",
            topDescription2: "Si este ID de voto es mostrado en la Cabina de Votación:",
            bottomDescription1:
                "Su voto fue cifrado correctamente. Ahora puede cerrar esta ventana y volver a la Cabina de Votación.",
            bottomDescription2:
                "Si no coinciden, haga clic aquí para obtener más información sobre los posibles motivos y las acciones que puede tomar.",
            ballotChoicesDescription: "Y sus selecciones de voto son:",
            helpAndFaq: "Ayuda y Preguntas Frecuentes",
            backButton: "Atrás",
            markedInvalid: "Voto explícitamente marcado inválido",
        },
        ballotSelectionsScreen: {
            statusModal: {
                title: "Estado",
                content:
                    "El panel de estado le da información sobre las verificaciones realizadas.",
                ok: "OK",
            },
        },
        footer: {
            poweredBy: "Funciona con <sequent />",
        },
        errors: {
            encoding: {
                notEnoughChoices: "No hay suficientes opciones para decodificar",
                writeInChoiceOutOfRange: "Opción de voto escrita fuera de rango: {{index}}",
                writeInNotEndInZero: "Opción de voto escrita no finaliza en 0",
                writeInCharsExceeded_one: "Acorte la escritura libre en {{count}} carácter.",
                writeInCharsExceeded_many: "Acorte la escritura libre en {{count}} caracteres.",
                writeInCharsExceeded_other: "Acorte la escritura libre en {{count}} caracteres.",
                bytesToUtf8Conversion:
                    "Error convirtiendo bytes de opción de voto escrita a cadena UTF-8: {{errorMessage}}",
                ballotTooLarge: "Voto más grande de lo esperado",
                duplicatedSelection: "La misma opción se ha seleccionado más de una vez",
                blankBallotWithSelections:
                    "Voto marcado como en blanco pero la pregunta tiene selecciones",
            },
            implicit: {
                selectedMax_one: "Desmarque {{count}} candidato.",
                selectedMax_many: "Desmarque {{count}} candidatos.",
                selectedMax_other: "Desmarque {{count}} candidatos.",
                selectedMin_one: "Seleccione {{count}} candidato más.",
                selectedMin_many: "Seleccione {{count}} candidatos más.",
                selectedMin_other: "Seleccione {{count}} candidatos más.",
                maxSelectionsPerType_one: "Desmarque {{count}} candidato de {{type}}.",
                maxSelectionsPerType_many: "Desmarque {{count}} candidatos de {{type}}.",
                maxSelectionsPerType_other: "Desmarque {{count}} candidatos de {{type}}.",
                underVote_one: "Seleccione hasta {{count}} candidato más.",
                underVote_many: "Seleccione hasta {{count}} candidatos más.",
                underVote_other: "Seleccione hasta {{count}} candidatos más.",
                overVoteDisabled_one:
                    "Ha seleccionado el máximo de {{count}} candidato. Desmárquelo para elegir otro.",
                overVoteDisabled_many:
                    "Ha seleccionado el máximo de {{count}} candidatos. Desmarque uno para elegir otro.",
                overVoteDisabled_other:
                    "Ha seleccionado el máximo de {{count}} candidatos. Desmarque uno para elegir otro.",
                blankVote: "No ha seleccionado ningún candidato.",
                preferenceOrderWithGaps:
                    "¡Voto inválido! El orden de preferencia tiene uno o más huecos.",
                duplicatedPosition:
                    "¡Voto inválido! La misma posición fue seleccionada para dos o más candidatos.",
                selectedDisabledCandidate:
                    "¡Voto inválido! Se ha seleccionado un candidato deshabilitado.",
            },
            explicit: {
                notAllowed:
                    "Voto marcado explícitamente como inválido pero la pregunta no lo permite",
                alert: "La selección marcada será considerada voto inválido.",
            },
            configuration: {
                multipleExplicitInvalidCandidates:
                    "Configuración de voto inválida: la pregunta define {{count}} candidatos explícitamente inválidos, pero solo se permite uno.",
                multipleExplicitBlankCandidates:
                    "Configuración de voto inválida: la pregunta define {{count}} candidatos de voto en blanco explícito, pero solo se permite uno.",
                invalidSlateConfiguration:
                    "Configuración de voto inválida: las candidaturas conjuntas no son válidas ({{reason}}).",
            },
        },
        ballotHash: "Su Localizador de Voto: {{ballotId}}",
        version: {
            header: "Versión:",
        },
        hash: {
            header: "Hash:",
            copy: "Copiar hash",
            copied: "Hash copiado",
            copyUnavailable:
                "No se puede copiar aquí. El hash está seleccionado: cópielo con el teclado.",
        },
        logout: {
            buttonText: "Cerrar sesión",
            modal: {
                title: "¿Está seguro de que quiere cerrar sesión?",
                content:
                    "Está a punto de cerrar esta aplicación. Esta acción no se puede deshacer.",
                ok: "OK",
                close: "Cerrar",
            },
        },
        stories: {
            openDialog: "Abrir Diálogo",
        },
        dragNDrop: {
            firstLine: "Arrastrar y soltar ficheros o",
            browse: "Cargar fichero",
            format: "Formatos soportados: txt",
            importError: "No se pudo importar este archivo. Inténtalo de nuevo.",
        },
        selectElection: {
            electionWebsite: "Sitio web electoral",
            countdown:
                "La elección comienza en {{years}} años, {{months}} meses, {{weeks}} semanas, {{days}} días, {{hours}} horas, {{minutes}} minutos, {{seconds}} segundos",
            openElection: "Abierta",
            closedElection: "Cerrada",
            pausedElection: "En pausa",
            notStartedElection: "No iniciada",
            voted: "Votado",
            notVoted: "No votado",
            resultsButton: "Resultados de Votación",
            voteButton: "Haga clic para votar",
            openDate: "Abierta: ",
            closeDate: "Cerrada: ",
            ballotLocator: "Localice su voto",
        },
        header: {
            profile: "Perfil",
            welcome: "Bienvenido/a,<br><span>{{name}}</span>",
            session: {
                title: "Su sesión está a punto de expirar.",
                timeLeft: "Le quedan {{time}} para emitir su voto.",
                timeLeftMinutesAndSeconds: "{{timeLeftInMinutes}} minutos y {{time}} segundos",
                timeLeftSeconds: "{{timeLeft}} segundos",
            },
        },
        problems: {
            noProblems: "Nada que señalar. Esto se importaría.",
            errors_one: "{{count}} error",
            errors_other: "{{count}} errores",
            errorsExplained:
                "Esto no se podrá importar hasta que se corrija cada uno de estos puntos.",
            warnings_one: "{{count}} aviso",
            warnings_other: "{{count}} avisos",
            warningsExplained:
                "Esto se importará. Cada uno de estos puntos es algo que probablemente no era lo que se quería.",
            warningsStrict: "El modo estricto está activado, así que estos impiden construir.",
            messages: {
                "area": {
                    "cycle": {
                        lead: "Circunscripciones unas dentro de otras",
                        text: "Circunscripciones unas dentro de otras — «{{area}}» forma parte de un ciclo de circunscripciones madre, que bloquearía el Portal de Administración.",
                    },
                    "duplicate-name": {
                        lead: "Dos circunscripciones repetidas",
                        text: "Dos circunscripciones repetidas — «{{name}}» es a la vez «{{first}}» y «{{second}}». El CSV de votantes resuelve por nombre, así que los votantes acabarían en la que el importador encontrara primero.",
                    },
                    "early-voting-unknown": {
                        lead: "Voto anticipado desconocido",
                        text: "Voto anticipado desconocido — «{{value}}» no es válido para una circunscripción. La plataforma acepta {{allowed}}.",
                    },
                    "empty-ballot": {
                        lead: "Circunscripción con papeleta vacía",
                        text: "Circunscripción con papeleta vacía — «{{area}}» no vota en ninguna pregunta, ni propia ni heredada de la circunscripción que la contiene, así que sus votantes verían una papeleta vacía.",
                    },
                    "inside-itself": {
                        lead: "Circunscripción dentro de sí",
                        text: "Circunscripción dentro de sí — no puede ser su propia madre.",
                    },
                    "no-identifier": {
                        lead: "Circunscripción sin identificador",
                        text: "Circunscripción sin identificador — todas necesitan uno.",
                    },
                    "no-name": {
                        lead: "Circunscripción sin nombre",
                        text: "Circunscripción sin nombre — el CSV de votantes identifica la circunscripción por nombre, no por id, así que en una sin nombre no se puede poner a nadie.",
                    },
                    "parent-missing": {
                        lead: "Falta la circunscripción madre",
                        text: "Falta la circunscripción madre — la circunscripción está dentro de otra que no está en este archivo.",
                    },
                    "parent-unknown": {
                        lead: "Circunscripción madre desconocida",
                        text: "Circunscripción madre desconocida — nada tiene el identificador «{{parent}}».",
                    },
                },
                "ballot": {
                    "no-elections": {
                        lead: "Sin elecciones",
                        text: "Sin elecciones — un evento electoral necesita al menos una.",
                    },
                },
                "bundle": {
                    "duplicate-id": {
                        lead: "Identificador repetido",
                        text: "Identificador repetido — {{id}} en {{kind}} también lo usa {{previous}}.",
                    },
                    "event-no-encryption": {
                        lead: "Sin protocolo de cifrado",
                        text: "Sin protocolo de cifrado — el evento electoral no dice cómo se cifran las papeletas.",
                    },
                    "event-no-id": {
                        lead: "Evento sin id",
                        text: "Evento sin id — el evento electoral de este archivo no tiene identificador.",
                    },
                    "no-areas": {
                        lead: "Sin circunscripciones",
                        text: "Sin circunscripciones — no se puede dar papeleta a ningún votante hasta que el evento tenga al menos una circunscripción.",
                    },
                    "no-elections": {
                        lead: "Sin elecciones",
                        text: "Sin elecciones — un evento electoral necesita al menos una elección.",
                    },
                    "no-tenant": {
                        lead: "Sin tenant",
                        text: "Sin tenant — el archivo no dice a qué tenant pertenece.",
                    },
                    "tenant-not-uuid": {
                        lead: "El tenant no es un identificador",
                        text: "El tenant no es un identificador — «{{value}}» no es un id de tenant válido.",
                    },
                },
                "candidate": {
                    "inline-photo": {
                        lead: "Foto de candidato no válida",
                        text: "Foto de candidato no válida — Usa un único PNG o JPEG estático por candidatura, salvo en las opciones de voto por escrito. Comprueba los límites del archivo y del libro.",
                    },
                    "sql-photo": {
                        lead: "Foto SQL no válida",
                        text: "Foto SQL no válida — PICTURE debe ser un BLOB con una imagen estática PNG, JPEG, WebP o AVIF dentro de los límites de importación. Expórtala sin rotación EXIF ni transformaciones de visualización AVIF.",
                    },
                    "photo-source-conflict": {
                        lead: "Dos fuentes para la foto",
                        text: "Dos fuentes para la foto — Deja la foto en PICTURE de SQL o en image_data_url de Excel, pero no en ambos.",
                    },
                    "contest-missing": {
                        lead: "Falta la pregunta de la candidatura",
                        text: "Falta la pregunta de la candidatura — la candidatura pertenece a una pregunta que no está en este archivo.",
                    },
                    "no-contest": {
                        lead: "Candidatura sin pregunta",
                        text: "Candidatura sin pregunta — toda candidatura debe pertenecer a una pregunta.",
                    },
                    "picture-mismatch": {
                        lead: "La imagen apunta a otro sitio",
                        text: "La imagen apunta a otro sitio — la papeleta muestra «{{url}}», que no nombra el documento «{{document}}» que la acompaña. Tras importar, cada uno apuntaría a un archivo distinto.",
                    },
                    "picture-not-shown": {
                        lead: "Imagen que nunca se muestra",
                        text: "Imagen que nunca se muestra — una candidatura nombra una imagen a la que no apunta ninguna entrada de la papeleta, así que se subiría y nunca se vería.",
                    },
                    "picture-unrecorded": {
                        lead: "Imagen sin registrar",
                        text: "Imagen sin registrar — la imagen de una candidatura aparece en la papeleta y nada registra qué documento es, así que después no se podrá cambiar ni quitar en la plataforma.",
                    },
                },
                "census": {
                    "column-not-declared": {
                        lead: "Columna del censo no declarada",
                        text: "Columna del censo no declarada — {{message}}",
                    },
                    "no-area-column": {
                        lead: "El censo no nombra ninguna",
                        text: "El censo no nombra ninguna — esta elección tiene circunscripciones pero todos los votantes recibirían la papeleta por defecto. Si la división debe aplicarse, el censo necesita una columna de circunscripción.",
                    },
                    "note": {
                        lead: "Sobre el censo",
                        text: "Sobre el censo — {{message}}",
                    },
                    "unreadable": {
                        lead: "Censo ilegible",
                        text: "Censo ilegible — {{message}}",
                    },
                    "unreadable-member": {
                        lead: "Censo del zip ilegible",
                        text: "Censo del zip ilegible — {{message}}",
                    },
                },
                "channels": {
                    "early-voting-closed": {
                        lead: "Voto anticipado desactivado",
                        text: "Voto anticipado desactivado — {{areas}} permiten el voto anticipado y el evento no abre ese canal, así que el ajuste no hace nada.",
                    },
                    "early-voting-no-area": {
                        lead: "Voto anticipado sin circunscripciones",
                        text: "Voto anticipado sin circunscripciones — el voto anticipado está abierto y ninguna circunscripción lo permite, así que el periodo anticipado no tendría votantes.",
                    },
                    "kiosk-client": {
                        lead: "El quiosco necesita su propio cliente",
                        text: "El quiosco necesita su propio cliente — votar en quiosco requiere un cliente de autenticación con el nombre del habitual terminado en «-kiosk», y este archivo no lo crea.",
                    },
                    "none-open": {
                        lead: "Ninguna forma de votar",
                        text: "Ninguna forma de votar — todos los canales de votación están desactivados, así que nadie puede votar.",
                    },
                    "telephone-elsewhere": {
                        lead: "Voto telefónico, después",
                        text: "Voto telefónico, después — el voto por teléfono se configura en la pestaña IVR del evento tras importar; nada de ello viene en este archivo.",
                    },
                    "unknown": {
                        lead: "Forma de votar desconocida",
                        text: "Forma de votar desconocida — nada lee «{{name}}». Las formas de votar que la plataforma entiende son {{allowed}}.",
                    },
                },
                "contacts": {
                    none: {
                        lead: "Sin puntos de contacto",
                        text: "Sin puntos de contacto — el día de la elección es a quien se llama.",
                    },
                },
                "contest": {
                    "algorithm-unknown": {
                        lead: "Método de recuento desconocido",
                        text: "Método de recuento desconocido — «{{value}}» no es un algoritmo de recuento. La plataforma acepta {{allowed}}.",
                    },
                    "area-unknown": {
                        lead: "Circunscripción desconocida",
                        text: "Circunscripción desconocida — nada tiene el identificador «{{area}}».",
                    },
                    "cap-invalid": {
                        lead: "Límite de selección imposible",
                        text: "Límite de selección imposible — {{cap}} no es un número de selecciones.",
                    },
                    "cap-never-applies": {
                        lead: "Límite de selección que nunca se aplica",
                        text: "Límite de selección que nunca se aplica — un límite de {{cap}} por tipo nunca se aplica en una pregunta en la que se pueden elegir {{max}} en total.",
                    },
                    "chooses-more-than-available": {
                        lead: "Más opciones que candidaturas",
                        text: "Más opciones que candidaturas — un votante puede elegir {{max}} entre {{available}} candidaturas.",
                    },
                    "chooses-more-than-offered": {
                        lead: "Más opciones que candidaturas",
                        text: "Más opciones que candidaturas — un votante puede elegir hasta {{chosen}} pero solo hay {{offered}} entre las que elegir.",
                    },
                    "columns-invalid": {
                        lead: "Diseño imposible",
                        text: "Diseño imposible — {{columns}} columnas no es un diseño.",
                    },
                    "columns-too-many": {
                        lead: "Demasiadas columnas",
                        text: "Demasiadas columnas — {{columns}} columnas serán ilegibles en un móvil, que es como vota la mayoría.",
                    },
                    "count-missing": {
                        lead: "Falta un número en la pregunta",
                        text: "Falta un número en la pregunta — la pregunta necesita {{field}}.",
                    },
                    "count-negative": {
                        lead: "Número negativo",
                        text: "Número negativo — {{field}} vale {{value}}, y un recuento no puede ser menor que cero.",
                    },
                    "election-missing": {
                        lead: "Falta la elección de la pregunta",
                        text: "Falta la elección de la pregunta — la pregunta pertenece a una elección que no está en este archivo.",
                    },
                    "elects-more-than-available": {
                        lead: "Más puestos que candidaturas",
                        text: "Más puestos que candidaturas — la pregunta elige {{winners}} de {{available}} candidaturas.",
                    },
                    "elects-more-than-chosen": {
                        lead: "Elige más de lo permitido",
                        text: "Elige más de lo permitido — la votación elige {{winners}} pero un votante solo puede elegir {{chosen}}.",
                    },
                    "elects-more-than-standing": {
                        lead: "Más puestos que candidaturas",
                        text: "Más puestos que candidaturas — la votación elige {{winners}} de un total de {{standing}}.",
                    },
                    "elects-nobody": {
                        lead: "No elige a nadie",
                        text: "No elige a nadie — la votación no tiene ganadores.",
                    },
                    "max-votes-below-one": {
                        lead: "Nada que votar",
                        text: "Nada que votar — un votante puede elegir menos de una candidatura.",
                    },
                    "min-above-max": {
                        lead: "Mínimo por encima del máximo",
                        text: "Mínimo por encima del máximo — un votante debe elegir al menos {{min}} pero puede elegir como mucho {{max}}.",
                    },
                    "no-candidates": {
                        lead: "Sin candidaturas",
                        text: "Sin candidaturas — todavía no hay nadie en esta pregunta.",
                    },
                    "no-candidates-in-bundle": {
                        lead: "Sin candidaturas",
                        text: "Sin candidaturas — la pregunta no tiene candidaturas, así que nadie puede votar en ella.",
                    },
                    "on-no-ballot": {
                        lead: "Pregunta en ninguna papeleta",
                        text: "Pregunta en ninguna papeleta — ninguna circunscripción incluye esta pregunta en su papeleta, así que nadie puede votar en ella.",
                    },
                    "policy-not-text": {
                        lead: "Regla de papeleta que no es texto",
                        text: "Regla de papeleta que no es texto — {{key}} debería ser texto, y es {{value}}.",
                    },
                    "policy-unknown": {
                        lead: "Regla de papeleta desconocida",
                        text: "Regla de papeleta desconocida — «{{value}}» no es un valor válido de {{key}}. La plataforma acepta {{allowed}}.",
                    },
                    "ranked-counted-unranked": {
                        lead: "Papeleta ordenada contada sin orden",
                        text: "Papeleta ordenada contada sin orden — una pregunta preferencial se cuenta con «{{algorithm}}», que ignora el orden que dan los votantes.",
                    },
                    "tie-breaking-unknown": {
                        lead: "Regla de desempate desconocida",
                        text: "Regla de desempate desconocida — «{{value}}» no es una política de desempate. La plataforma acepta {{allowed}}.",
                    },
                    "unranked-counted-ranked": {
                        lead: "Papeleta simple contada por orden",
                        text: "Papeleta simple contada por orden — una pregunta no preferencial se cuenta con «{{algorithm}}», que necesita papeletas ordenadas.",
                    },
                    "voting-type-unknown": {
                        lead: "Tipo de votación desconocido",
                        text: "Tipo de votación desconocido — «{{value}}» no es un tipo de votación. La plataforma acepta {{allowed}}.",
                    },
                    "write-in-slots-not-allowed": {
                        lead: "Huecos de escritura no permitidos",
                        text: "Huecos de escritura no permitidos — hay {{count}} huecos para escribir candidaturas en una pregunta que no las permite, lo que pone opciones sin nombre en la papeleta.",
                    },
                    "write-ins-no-slot": {
                        lead: "Candidaturas escritas sin hueco",
                        text: "Candidaturas escritas sin hueco — se permiten candidaturas escritas y la pregunta no tiene hueco para ellas, así que el votante no tiene dónde escribir un nombre.",
                    },
                },
                "delivery": {
                    "no-importable": {
                        lead: "Sin archivo importable",
                        text: "Sin archivo importable — este zip tiene un plan pero no el archivo que importa el Portal de Administración, así que no contiene el censo ni los archivos que nombra.",
                    },
                },
                "design": {
                    "no-stable-key": {
                        lead: "Diseño de papeleta sin clave",
                        text: "Diseño de papeleta sin clave — {{kind}} {{id}} no tiene nombre ni id externo, así que sus diseños de papeleta no se pueden reconocer tras una importación.",
                    },
                    "unreadable-style": {
                        lead: "Estilo de papeleta ilegible",
                        text: "Estilo de papeleta ilegible — no se ha podido leer el estilo de papeleta de la plataforma para calcular la huella de su diseño: {{reason}}",
                    },
                },
                "election": {
                    "channels-differ": {
                        lead: "Elección y evento no coinciden",
                        text: "Elección y evento no coinciden — {{channels}} difiere del evento, así que los controles de inicio de esta elección no coincidirían.",
                    },
                    "grace-disallowed": {
                        lead: "Periodo de gracia desactivado",
                        text: "Periodo de gracia desactivado — hay {{seconds}} segundos de gracia configurados y no se permite periodo de gracia, así que la votación cierra a la hora límite.",
                    },
                    "grace-negative": {
                        lead: "Periodo de gracia negativo",
                        text: "Periodo de gracia negativo — {{value}} segundos no es una duración.",
                    },
                    "grace-zero": {
                        lead: "Periodo de gracia sin tiempo",
                        text: "Periodo de gracia sin tiempo — se permite un periodo de gracia y dura cero segundos, así que no hay ninguno.",
                    },
                    "no-contests": {
                        lead: "Sin preguntas",
                        text: "Sin preguntas — nadie vota en esta elección.",
                    },
                    "revotes-negative": {
                        lead: "Número de votos imposible",
                        text: "Número de votos imposible — {{value}} no es un número de veces que se pueda votar.",
                    },
                    "setting-unknown": {
                        lead: "Ajuste de la elección desconocido",
                        text: "Ajuste de la elección desconocido — «{{value}}» no es un valor válido de {{key}}. La plataforma acepta {{allowed}}.",
                    },
                    "spoil-without-revote": {
                        lead: "Anular sin segunda oportunidad",
                        text: "Anular sin segunda oportunidad — un votante puede desechar una papeleta emitida y no tiene otro intento para sustituirla.",
                    },
                },
                "event": {
                    "ballot-identity-unknown": {
                        lead: "Identidad de papeleta desconocida",
                        text: "Identidad de papeleta desconocida — '{{value}}' no es compatible. Use voter-id o pseudonym.",
                    },
                    "pseudonym-incompatible": {
                        lead: "Configuración de seudónimo incompatible",
                        text: "Configuración de seudónimo incompatible — {{reason}}. La plataforma rechaza importar esta configuración.",
                    },
                    "checks-period-invalid": {
                        lead: "Periodo de comprobación no válido",
                        text: "Periodo de comprobación no válido — no se pudo leer el periodo en el que los votantes pueden comprobar su voto emitido: {{reason}}",
                    },
                    "no-identifier": {
                        lead: "Sin identificador",
                        text: "Sin identificador — cada id generado se deriva de él, así que sin uno nada puede construirse dos veces igual.",
                    },
                    "no-name": {
                        lead: "Sin nombre",
                        text: "Sin nombre — los votantes lo ven encima de la papeleta, y pasa a ser el título de la página de acceso.",
                    },
                    "setting-unknown": {
                        lead: "Ajuste del evento desconocido",
                        text: "Ajuste del evento desconocido — «{{value}}» no es un valor válido de {{key}}. La plataforma acepta {{allowed}}.",
                    },
                },
                "file": {
                    "shared-scanovate-config": {
                        lead: "Configuración compartida de Scanovate",
                        text: "Configuración compartida de Scanovate — una configuración del autenticador Scanovate se comparte con otro proveedor. Asigna a Scanovate su propia configuración antes de exportarla o importarla.",
                    },
                    "cannot-decrypt": {
                        lead: "No se pudo descifrar",
                        text: "No se pudo descifrar — el archivo está cifrado y no se ha abierto. Comprueba la contraseña.",
                    },
                    "checksum-mismatch": {
                        lead: "No es el archivo esperado",
                        text: "No es el archivo esperado — su SHA-256 no coincide con el indicado, así que no es el archivo que se pretendía. Revisa la suma de comprobación o vuelve a subir el archivo.",
                    },
                    "duplicate-name": {
                        lead: "Nombre de archivo repetido",
                        text: "Nombre de archivo repetido — «{{file}}» nombra dos cosas distintas. Los archivos viajan identificados por nombre, así que uno reemplazaría al otro en silencio.",
                    },
                    "missing": {
                        lead: "Falta un archivo",
                        text: "Falta un archivo — se nombra «{{file}}» y nada aquí lo contiene. Una entrada vacía en el archivo hace fallar la importación en vez de perder un fichero.",
                    },
                    "masked-integration-secret": {
                        lead: "Secreto de integración enmascarado",
                        text: "Secreto de integración enmascarado — la configuración de Scanovate «{{config}}» contiene el marcador de Keycloak (**********) en lugar de su secreto de liveness, así que importarla instalaría el marcador. Exporta el evento de nuevo incluyendo los secretos de integración; una configuración que Scanovate comparte con otro autenticador necesita antes una propia.",
                    },
                    "masked-scanovate-settings": {
                        lead: "Ajustes de Scanovate omitidos",
                        text: "Ajustes de Scanovate omitidos — la configuración de Scanovate «{{config}}» contiene el marcador de Keycloak (**********) en lugar de estos ajustes: {{settings}}. El servidor que exportó el evento no los usa, así que sus valores no viajaron; se omiten y se aplican los valores por defecto de este servidor. Revisa la configuración tras la importación.",
                    },
                    "not-a-bundle": {
                        lead: "No es una exportación de evento electoral",
                        text: "No es una exportación de evento electoral — el archivo se ha leído pero no tiene la forma de una: {{reason}}",
                    },
                    "not-json": {
                        lead: "Archivo ilegible",
                        text: "Archivo ilegible — no es una exportación de evento electoral que la plataforma pueda leer: {{reason}}",
                    },
                    "unreadable-archive": {
                        lead: "Archivo comprimido ilegible",
                        text: "Archivo comprimido ilegible — {{reason}}",
                    },
                    "unused": {
                        lead: "Archivo sin usar",
                        text: "Archivo sin usar — se ha aportado «{{file}}» y nada lo nombra, así que viajaría en la entrega y no se le mostraría a nadie.",
                    },
                    "version-incompatible": {
                        lead: "Exportado con otra versión",
                        text: "Exportado con otra versión — el archivo viene de la versión {{found}}, que la versión {{current}} no puede importar.",
                    },
                    "version-major-mismatch": {
                        lead: "Otra versión principal",
                        text: "Otra versión principal — el archivo viene de la versión {{found}}, de una versión principal distinta de la {{current}} de esta plataforma. Esa diferencia no bloquea la importación y el resto de comprobaciones del archivo siguen aplicándose; los ajustes que esta versión no admite pueden no importarse.",
                    },
                },
                "historical": {
                    "sql-column-credentials-required": {
                        lead: "Falta la contraseña de las columnas SQL",
                        text: "Falta la contraseña de las columnas SQL — la hoja EncryptedSqlColumns indica columnas SQL cifradas, y para leerlas hacen falta la contraseña de las columnas SQL y el IV compartido. Introduce ambos.",
                    },
                },
                "identifier": {
                    duplicate: {
                        lead: "Identificador repetido",
                        text: "Identificador repetido — «{{identifier}}» ya lo usa {{first}}. Los identificadores son únicos en todo el evento electoral, así que el segundo reemplaza al primero en vez de añadirse.",
                    },
                },
                "ivr": {
                    "language-not-spoken": {
                        lead: "Idioma no disponible por teléfono",
                        text: "Idioma no disponible por teléfono — la llamada solo habla inglés, francés y español, así que no se ofrece {{languages}} a quien llama.",
                    },
                    "missing-prompts": {
                        lead: "Faltan mensajes de la llamada",
                        text: "Faltan mensajes de la llamada — {{prompts}} no tienen texto en «{{language}}», y el sistema telefónico rechaza todas las llamadas hasta que lo tengan.",
                        lead_one: "Falta un mensaje de la llamada",
                        text_one:
                            "Falta un mensaje de la llamada — {{prompts}} no tiene texto en «{{language}}», y el sistema telefónico rechaza todas las llamadas hasta que lo tenga.",
                    },
                },
                "labels": {
                    "in-use": {
                        lead: "Etiquetas de permiso en uso",
                        text: "Etiquetas de permiso en uso — {{labels}}. Todo lo que lleva una etiqueta queda oculto a quien no la tiene, así que quien importe esto necesita una de ellas en su propia cuenta o el Portal de Administración le mostrará una lista vacía.",
                    },
                },
                "languages": {
                    "default-not-offered": {
                        lead: "Idioma por defecto no ofrecido",
                        text: "Idioma por defecto no ofrecido — «{{chosen}}» no está entre {{offered}}, así que los votantes recibirían el primero.",
                    },
                    "detection-unknown": {
                        lead: "Detección de idioma desconocida",
                        text: "Detección de idioma desconocida — «{{policy}}» no es una política que la plataforma conozca.",
                    },
                    "none": {
                        lead: "Sin idiomas",
                        text: "Sin idiomas — la papeleta recurre al inglés, que es una red de seguridad y no una elección.",
                    },
                },
                "link": {
                    "area-missing": {
                        lead: "Papeleta de una circunscripción inexistente",
                        text: "Papeleta de una circunscripción inexistente — una pregunta se pone en la papeleta de una circunscripción que no está en este archivo.",
                    },
                    "contest-missing": {
                        lead: "Papeleta con una pregunta inexistente",
                        text: "Papeleta con una pregunta inexistente — la papeleta de una circunscripción incluye una pregunta que no está en este archivo.",
                    },
                },
                "logo": {
                    "file-and-link": {
                        lead: "Dos logotipos",
                        text: "Dos logotipos — este plan tiene a la vez un logotipo subido («{{file}}») y un enlace («{{url}}»). Se usa el archivo; el enlace se ignora.",
                    },
                    "file-missing": {
                        lead: "Falta el logotipo",
                        text: "Falta el logotipo — «{{file}}» se nombra como logotipo y no se ha aportado. Pon el archivo junto al libro con exactamente ese nombre.",
                    },
                    "no-bytes": {
                        lead: "Logotipo vacío",
                        text: "Logotipo vacío — «{{file}}» se nombra como logotipo y no tiene contenido. Una entrada vacía hace fallar la importación en vez de perder una imagen.",
                    },
                },
                "material": {
                    "empty-document": {
                        lead: "Material con documento vacío",
                        text: "Material con documento vacío — se importaría como un enlace a nada. Si el material no tiene archivo, omite el documento por completo.",
                    },
                    "file-missing": {
                        lead: "Falta el archivo del material",
                        text: "Falta el archivo del material — «{{file}}» se nombra aquí y no se ha aportado. Pon el archivo junto al libro con exactamente ese nombre.",
                    },
                    "file-unused": {
                        lead: "Archivo de material sin usar",
                        text: "Archivo de material sin usar — se ha aportado «{{file}}» y ninguna fila lo nombra, así que se subiría y no se le mostraría a nadie.",
                    },
                    "no-identifier": {
                        lead: "Material sin identificador",
                        text: "Material sin identificador — el id de su documento se deriva de él, así que sin uno el archivo no puede emparejarse con la fila.",
                    },
                    "tab-off": {
                        lead: "Pestaña de materiales desactivada",
                        text: "Pestaña de materiales desactivada — hay {{count}} materiales de apoyo en este archivo y la pestaña que los muestra está desactivada, así que los votantes nunca los verían.",
                    },
                    "wrong-event": {
                        lead: "Material de otro evento",
                        text: "Material de otro evento — este material de apoyo pertenece a un evento electoral distinto.",
                    },
                },
                "messages": {
                    "weekly-no-time": {
                        lead: "Una repetición sin hora",
                        text: "Una repetición sin hora — un mensaje se repite cada semana pero no dice a qué hora, así que quien lo envíe tiene que elegir una que nadie escribió.",
                    },
                },
                "passwords": {
                    "column-already-there": {
                        lead: "Contraseñas por partida doble",
                        text: "Contraseñas por partida doble — el censo ya tiene una columna de contraseña, así que las generadas serían una segunda respuesta a la misma pregunta. Quita la columna o desactiva la generación.",
                    },
                    "no-characters": {
                        lead: "Contraseñas sin caracteres",
                        text: "Contraseñas sin caracteres — las contraseñas generadas necesitan al menos un tipo de carácter con el que formarse.",
                    },
                    "no-seed": {
                        lead: "Contraseñas sin semilla",
                        text: "Contraseñas sin semilla — la semilla es lo que hace que reconstruir produzca las mismas contraseñas y no otras nuevas.",
                    },
                },
                "package": {
                    "companion-of-companion": {
                        lead: "Una prueba final con un evento acompañante",
                        text: "Una prueba final con un evento acompañante — {{external_id}} tiene nombre de prueba final, así que no puede declarar un evento acompañante.",
                    },
                    "companion-duplicate-role": {
                        lead: "Acompañante declarado dos veces",
                        text: "Acompañante declarado dos veces — la configuración declara más de un evento acompañante {{role}}.",
                    },
                    "companion-external-id": {
                        lead: "ID externo del acompañante incorrecto",
                        text: "ID externo del acompañante incorrecto — el evento acompañante debe ser {{expected}}, y la configuración dice {{actual}}.",
                    },
                    "ambiguous-signature-member": {
                        lead: "Archivo de firma ambiguo",
                        text: "Archivo de firma ambiguo — {{file}} debe usar el nombre exacto del archivo de firma y estar en la raíz del paquete.",
                    },
                    "webauthn-not-enabled": {
                        lead: "Firmas con llave deshabilitadas",
                        text: "Firmas con llave deshabilitadas — Este importador no está configurado para verificar las llaves de seguridad de los responsables. No se importó nada.",
                    },
                    "webauthn-refused": {
                        lead: "Firmas con llave rechazadas",
                        text: "Firmas con llave rechazadas — No se pudieron verificar las firmas o aprobaciones: {{reason}}",
                    },
                    "content-mismatch": {
                        lead: "El contenido del paquete no coincide",
                        text: "El contenido del paquete no coincide — El resumen criptográfico del manifiesto no coincide con el contenido del paquete. No se importó nada.",
                    },
                    "webauthn-not-next": {
                        lead: "El paquete no es la siguiente revisión",
                        text: "El paquete no es la siguiente revisión — Este paquete no continúa desde la última revisión importada para esta configuración.",
                    },
                    "already-imported": {
                        lead: "Ya importada",
                        text: "Ya importada — la revisión {{revision}} de esta configuración ya se importó; importa una revisión más reciente.",
                    },
                    "approval-invalid": {
                        lead: "La aprobación no cuenta",
                        text: "La aprobación no cuenta — no se ha podido verificar la aprobación de {{name}}: {{reason}}",
                    },
                    "approval-repeated": {
                        lead: "La misma persona aprobó dos veces",
                        text: "La misma persona aprobó dos veces — {{name}} aprobó más de una vez, y cuenta una sola vez.",
                    },
                    "approver-key-usage": {
                        lead: "El aprobador no puede firmar",
                        text: "El aprobador no puede firmar — el certificado de un aprobador no está hecho para firmar.",
                    },
                    "bad-signature": {
                        lead: "La firma no coincide",
                        text: "La firma no coincide — la firma del paquete no se verifica, así que se modificó después de firmarlo o lo firmó otra clave: {{reason}}",
                    },
                    "content-digest": {
                        lead: "La huella del contenido no coincide",
                        text: "La huella del contenido no coincide — el manifiesto dice {{expected}} y su contenido da {{actual}}.",
                    },
                    "duplicate-member": {
                        lead: "Nombre de archivo repetido",
                        text: "Nombre de archivo repetido — «{{file}}» aparece dos veces en {{archive}}, así que dos lectores podrían tomar archivos distintos.",
                    },
                    "file-changed": {
                        lead: "Modificado tras la firma",
                        text: "Modificado tras la firma — {{file}} tiene SHA-256 {{actual}}, y el manifiesto dice {{expected}}. No se ha leído nada del paquete.",
                    },
                    "file-extra": {
                        lead: "Archivo fuera del manifiesto",
                        text: "Archivo fuera del manifiesto — {{file}} está en el paquete pero no se firmó. No se ha leído nada del paquete.",
                    },
                    "file-missing": {
                        lead: "Falta un archivo firmado",
                        text: "Falta un archivo firmado — {{file}} está en el manifiesto y no en el paquete. No se ha leído nada del paquete.",
                    },
                    "invalid-time": {
                        lead: "No es una fecha y hora",
                        text: "No es una fecha y hora — «{{value}}» en el manifiesto no es una fecha y hora.",
                    },
                    "member-too-large": {
                        lead: "Archivo demasiado grande",
                        text: "Archivo demasiado grande — «{{file}}» en {{archive}} ocupa, descomprimido, más de los {{limit}} bytes que puede ocupar un archivo.",
                    },
                    "nested-too-deep": {
                        lead: "Demasiados zips anidados",
                        text: "Demasiados zips anidados — «{{file}}» está dentro de más zips de los {{limit}} en que puede estar anidado un archivo.",
                    },
                    "no-importable": {
                        lead: "Nada que importar",
                        text: "Nada que importar — el paquete no tiene official_election_setup.zip, el archivo comprimido que lee el importador.",
                    },
                    "report-template-changed": {
                        lead: "La plantilla del informe ha cambiado",
                        text: "La plantilla del informe ha cambiado — la plantilla del informe {{report}} no es la aprobada: su huella es {{actual}}, y la configuración firmada dice {{expected}}.",
                    },
                    "report-template-missing": {
                        lead: "Falta la plantilla del informe",
                        text: "Falta la plantilla del informe — el informe {{report}} se genera con la plantilla «{{template}}», que no está en la configuración, así que su diseño no se puede firmar.",
                    },
                    "report-unreadable": {
                        lead: "El informe no se puede firmar",
                        text: "El informe no se puede firmar — {{message}}",
                    },
                    "revoked-approver": {
                        lead: "Certificado de aprobador revocado",
                        text: "Certificado de aprobador revocado — el certificado de un aprobador ha sido revocado, así que la aprobación no cuenta.",
                    },
                    "revoked-signer": {
                        lead: "Clave de firma revocada",
                        text: "Clave de firma revocada — la clave que firmó este paquete ha sido revocada, y sus paquetes se rechazan.",
                    },
                    "rollback": {
                        lead: "No es una revisión más reciente",
                        text: "No es una revisión más reciente — la revisión {{revision}} no es más reciente que la revisión {{last}}, la última importada.",
                    },
                    "signed-in-the-future": {
                        lead: "Firmado en el futuro",
                        text: "Firmado en el futuro — el paquete indica {{at}} como momento de la firma, y ahora es {{now}}.",
                    },
                    "signer-key-usage": {
                        lead: "La clave de firma no puede firmar",
                        text: "La clave de firma no puede firmar — el certificado de la clave que firmó este paquete no está hecho para firmar.",
                    },
                    "too-few-approvals": {
                        lead: "Muy pocas aprobaciones",
                        text: "Muy pocas aprobaciones — {{count}} aprobaciones válidas de personas distintas, y se necesitan {{required}}.",
                    },
                    "too-large": {
                        lead: "Paquete demasiado grande",
                        text: "Paquete demasiado grande — descomprimido ocupa más de los {{limit}} bytes que puede ocupar un paquete: «{{file}}» en {{archive}} los sobrepasa.",
                    },
                    "too-many-members": {
                        lead: "Demasiados archivos",
                        text: "Demasiados archivos — {{archive}} contiene más archivos que los {{limit}} que puede contener un paquete.",
                    },
                    "unhashable-content": {
                        lead: "No se puede calcular la huella",
                        text: "No se puede calcular la huella — no se ha podido escribir el contenido de la configuración para calcular su huella: {{reason}}",
                    },
                    "unknown-format": {
                        lead: "Formato de manifiesto desconocido",
                        text: "Formato de manifiesto desconocido — el manifiesto está en el formato «{{format}}», que esta versión no puede leer.",
                    },
                    "unreadable-chain": {
                        lead: "Certificados del firmante ilegibles",
                        text: "Certificados del firmante ilegibles — no se ha podido leer la cadena de certificados del paquete: {{reason}}",
                    },
                    "unreadable-manifest": {
                        lead: "Manifiesto ilegible",
                        text: "Manifiesto ilegible — no se ha podido leer el manifiesto del paquete: {{reason}}",
                    },
                    "unreadable-revocation-list": {
                        lead: "Lista de revocación ilegible",
                        text: "Lista de revocación ilegible — no se ha podido leer una lista de revocación, así que no se puede aplicar: {{reason}}",
                    },
                    "unreadable-trust": {
                        lead: "Certificados de confianza ilegibles",
                        text: "Certificados de confianza ilegibles — no se ha podido leer el ajuste {{setting}}: {{reason}}",
                    },
                    "unreadable-zip": {
                        lead: "Archivo comprimido ilegible",
                        text: "Archivo comprimido ilegible — no se ha podido leer {{archive}} como zip: {{reason}}",
                    },
                    "unsigned": {
                        lead: "Paquete sin firmar",
                        text: "Paquete sin firmar — no tiene {{missing}}, y esta instalación solo importa paquetes firmados.",
                    },
                    "untrusted-approver": {
                        lead: "Aprobador no confiable",
                        text: "Aprobador no confiable — el certificado de un aprobador no es de confianza: {{reason}}",
                    },
                    "untrusted-signer": {
                        lead: "Firmante no confiable",
                        text: "Firmante no confiable — la clave que firmó este paquete no es una en la que confíe esta instalación: {{reason}}",
                    },
                    "unwritable-manifest": {
                        lead: "No se puede escribir el manifiesto",
                        text: "No se puede escribir el manifiesto — no se ha podido escribir el manifiesto: {{reason}}",
                    },
                    "needs-clock": {
                        lead: "Sin hora de confianza",
                        text: "Sin hora de confianza — esta comprobación necesita el reloj de la propia plataforma y no se ha dado ninguno.",
                    },
                    "no-signing-policy": {
                        lead: "Sin política de firma",
                        text: "Sin política de firma — los paquetes de formato 2 necesitan la política de firma instalada del tenant, y este no tiene ninguna.",
                    },
                    "mixed-format": {
                        lead: "Formato de paquete mezclado",
                        text: "Formato de paquete mezclado — el formato del manifiesto y sus datos de firma no concuerdan: un manifiesto de formato 2 dice para quién está firmado, y uno de formato 1 no.",
                    },
                    "wrong-tenant": {
                        lead: "Paquete de otro tenant",
                        text: "Paquete de otro tenant — el paquete se aprobó y firmó para otro tenant.",
                    },
                    "policy-changed": {
                        lead: "La política de firma cambió",
                        text: "La política de firma cambió — el paquete se aprobó y firmó con una política de firma que no es la actual de este tenant.",
                    },
                    "final-signer-role": {
                        lead: "Rol de firma final incorrecto",
                        text: "Rol de firma final incorrecto — el rol de la firma final debe ser final-signer.",
                    },
                    "final-signer-not-enrolled": {
                        lead: "Firmante final no inscrito",
                        text: "Firmante final no inscrito — la clave que hizo la firma final no está inscrita para este tenant.",
                    },
                    "final-signer-id-mismatch": {
                        lead: "Firmante final equivocado",
                        text: "Firmante final equivocado — el paquete nombra a un firmante final, y su clave pertenece a otro.",
                    },
                    "final-signer-approved": {
                        lead: "El firmante final también aprobó",
                        text: "El firmante final también aprobó — el firmante final también aprobó este paquete, y este tenant los mantiene separados.",
                    },
                    "approval-algorithm": {
                        lead: "Algoritmo de aprobación rechazado",
                        text: "Algoritmo de aprobación rechazado — el formato 2 solo acepta aprobaciones hechas con RSA-PSS o ECDSA P-256.",
                    },
                    "approval-role-label": {
                        lead: "El rol de aprobación no es approver",
                        text: "El rol de aprobación no es approver — toda aprobación de formato 2 debe llevar el rol approver.",
                    },
                    "approver-id-mismatch": {
                        lead: "Clave de aprobador no inscrita",
                        text: "Clave de aprobador no inscrita — la clave de una aprobación no está inscrita para el firmante que nombra, o para este tenant.",
                    },
                    "approver-role": {
                        lead: "El firmante no puede aprobar",
                        text: "El firmante no puede aprobar — una aprobación viene de alguien que no está inscrito como aprobador.",
                    },
                    "duplicate-signer": {
                        lead: "La misma persona aprobó dos veces",
                        text: "La misma persona aprobó dos veces — una persona inscrita aprobó más de una vez, con certificados distintos; cada persona aprueba una vez.",
                    },
                    "downgrade-refused": {
                        lead: "Paquete de formato 1 rechazado",
                        text: "Paquete de formato 1 rechazado — este tenant solo importa paquetes de formato 2.",
                    },
                    "companion-display-name": {
                        lead: "Sufijo de nombre incorrecto",
                        text: "Sufijo de nombre incorrecto — el nombre de un evento ERT termina en ERT, y el de una prueba final no lleva sufijo.",
                    },
                    "companion-census-missing": {
                        lead: "El evento ERT no tiene censo",
                        text: "El evento ERT no tiene censo — el evento ERT necesita su propio censo sintético en el paquete; nunca se importa con los votantes oficiales.",
                    },
                    "companion-census-unexpected": {
                        lead: "La prueba final nombra un censo",
                        text: "La prueba final nombra un censo — un evento de prueba final usa el censo oficial, así que no puede nombrar uno propio.",
                    },
                    "companion-census-member": {
                        lead: "Ruta del censo ERT no válida",
                        text: "Ruta del censo ERT no válida — el censo ERT debe ser una ruta relativa a un archivo dentro del paquete.",
                    },
                    "companion-census-digest": {
                        lead: "Huella del censo ERT no válida",
                        text: "Huella del censo ERT no válida — la huella del censo ERT debe tener 64 dígitos hexadecimales en minúscula.",
                    },
                    "companion-census-digest-mismatch": {
                        lead: "La huella del censo ERT no coincide",
                        text: "La huella del censo ERT no coincide — el censo ERT del paquete tiene otra huella que la firmada para el evento ERT.",
                    },
                    "companion-census-absent": {
                        lead: "Censo ERT ausente del paquete",
                        text: "Censo ERT ausente del paquete — el censo del evento ERT no es un archivo firmado del paquete.",
                    },
                    "companion-census-ambiguous": {
                        lead: "Censo ERT nombrado dos veces",
                        text: "Censo ERT nombrado dos veces — el censo del evento ERT coincide con más de un archivo firmado del paquete.",
                    },
                },
                "ert": {
                    "roster-missing": {
                        lead: "Sin votantes ERT sintéticos",
                        text: "Sin votantes ERT sintéticos — el evento ERT necesita sus votantes de prueba: filas de Voters con ert = TRUE, area_name y authorized-election-ids. Los votantes reales nunca son su censo.",
                    },
                    "roster-without-event": {
                        lead: "Votantes ERT sin evento ERT",
                        text: "Votantes ERT sin evento ERT — el plan incluye votantes ERT sintéticos pero no declara un evento ERT; se rechazan en lugar de importarse con el evento oficial.",
                    },
                },
                "plan": {
                    "not-a-plan": {
                        lead: "Plan no válido",
                        text: "Plan no válido — el archivo no se ha podido leer como tal: {{error}}",
                    },
                    "saved-by-newer-version": {
                        lead: "Guardado con otra versión",
                        text: "Guardado con otra versión — {{saved}} frente a {{supported}}. Abrirlo aquí descartaría en silencio lo que esa versión añadiera.",
                    },
                    "unreadable": {
                        lead: "Plan ilegible",
                        text: "Plan ilegible — {{error}}",
                    },
                },
                "project-tasks": {
                    "bad-kind": {
                        lead: "Tipo de tarea desconocido",
                        text: "Tipo de tarea desconocido — el tipo es task o milestone.",
                    },
                    "member-invalid": {
                        lead: "Archivo de tareas del proyecto rechazado",
                        text: "Archivo de tareas del proyecto rechazado — las tareas del proyecto del paquete no superaron sus comprobaciones: {{message}}",
                    },
                    "required-column": {
                        lead: "Columna de tareas ausente o repetida",
                        text: "Columna de tareas ausente o repetida — la pestaña ProjectTasks necesita cada una de id, kind, title, start, end exactamente una vez.",
                    },
                    "text-required": {
                        lead: "Valor de tarea que no es texto",
                        text: "Valor de tarea que no es texto — las celdas de ProjectTasks deben ser texto. Escribe las fechas como marcas de tiempo ISO 8601 con desfase, como 2027-03-01T09:00:00+01:00, para que la hoja de cálculo no las convierta en fechas.",
                    },
                    "too-many": {
                        lead: "Demasiadas tareas del proyecto",
                        text: "Demasiadas tareas del proyecto — {{message}}. Reparte el trabajo en menos tareas.",
                    },
                    "unheaded-data": {
                        lead: "Datos de tareas sin encabezado",
                        text: "Datos de tareas sin encabezado — {{message}}. Pon un encabezado a esa columna o vacíala.",
                    },
                    "unknown-column": {
                        lead: "Columna de ProjectTasks desconocida",
                        text: "Columna de ProjectTasks desconocida — la pestaña ProjectTasks solo tiene las columnas id, kind, title, start, end. Renómbrala o elimínala.",
                    },
                    "unreadable": {
                        lead: "Tareas del proyecto ilegibles",
                        text: "Tareas del proyecto ilegibles — {{message}}",
                    },
                },
                "reports": {
                    "duplicate": {
                        lead: "Informe configurado dos veces",
                        text: "Informe configurado dos veces — el informe {{report}} está configurado más de una vez para la misma elección.",
                    },
                    "no-copies": {
                        lead: "Sin copias",
                        text: "Sin copias — el informe {{report}} está configurado para no imprimir ninguna copia. Indique al menos una.",
                    },
                    "template-type-mismatch": {
                        lead: "Plantilla de otro tipo",
                        text: "Plantilla de otro tipo — el informe {{report}} usa la plantilla «{{template}}», que es una plantilla de tipo {{template_type}}.",
                    },
                    "unknown-election": {
                        lead: "Elección desconocida",
                        text: "Elección desconocida — el informe {{report}} trata de la elección «{{election}}», que este plan no tiene.",
                    },
                    "unknown-template": {
                        lead: "Plantilla desconocida",
                        text: "Plantilla desconocida — el informe {{report}} usa la plantilla «{{template}}», que la hoja Templates del libro no tiene.",
                    },
                    "unsupported-format": {
                        lead: "Formato no disponible",
                        text: "Formato no disponible — el informe {{report}} no se puede generar en {{format}}.",
                    },
                },
                "schedule": {
                    "closes-before-opens": {
                        lead: "Cierra antes de abrirse",
                        text: "Cierra antes de abrirse — la votación nunca estaría abierta.",
                    },
                    "crosses-daylight-saving": {
                        lead: "Cruza un cambio de hora",
                        text: "Cruza un cambio de hora — la ventana dura una hora más o una hora menos de lo que indican los relojes.",
                    },
                    "key-ceremony-not-first": {
                        lead: "Ceremonia de claves tardía",
                        text: "Ceremonia de claves tardía — la clave de elección tiene que existir antes de que se pueda cifrar un voto con ella.",
                    },
                    "tally-ceremony-too-early": {
                        lead: "Recuento demasiado pronto",
                        text: "Recuento demasiado pronto — contaría votos que aún no se han emitido.",
                    },
                    "window-incomplete": {
                        lead: "Ventana de votación incompleta",
                        text: "Ventana de votación incompleta — el periodo habrá que abrirlo o cerrarlo a mano en el Portal de Administración.",
                    },
                },
                "scanovate": {
                    "credentials-included": {
                        lead: "Archivos con credenciales",
                        text: "Archivos con credenciales — el libro y los archivos de plan/importación derivados incluyen credenciales proporcionadas en el realm, incluido el secreto real de Scanovate. Mantén estos archivos privados y cifrados al almacenarlos y transferirlos; compártelos solo con administradores autorizados para configurar este servicio.",
                    },
                },
                "signing": {
                    "duplicate-action": {
                        lead: "Dos reglas para una acción",
                        text: "Dos reglas para una acción — '{{action}}' tiene más de una regla de firma. Deja solo una.",
                    },
                    "signatures-out-of-range": {
                        lead: "Firmas fuera de rango",
                        text: "Firmas fuera de rango — la regla de '{{action}}' debe pedir entre {{min}} y {{max}} firmas.",
                    },
                    "expiry-out-of-range": {
                        lead: "Caducidad fuera de rango",
                        text: "Caducidad fuera de rango — una solicitud de '{{action}}' debe caducar tras 1 a 525.600 minutos (un año), o nunca.",
                    },
                    "export-unreadable": {
                        lead: "Ajustes de firma ilegibles",
                        text: "Ajustes de firma ilegibles — las reglas de firma o las comprobaciones de certificados de la exportación no se pueden leer, así que la importación las rechazaría.",
                    },
                    "unknown-column": {
                        lead: "Columna de firma desconocida",
                        text: "Columna de firma desconocida — una hoja de firmas tiene una columna que no define. Renómbrala o quítala para que ningún ajuste vuelva sin aviso a su valor por defecto.",
                    },
                    "checks-not-one-row": {
                        lead: "Las comprobaciones no son una fila",
                        text: "Las comprobaciones no son una fila — la hoja SigningChecks debe tener exactamente una fila.",
                    },
                    "matrix-unreadable": {
                        lead: "Matriz de aprobación ilegible",
                        text: "Matriz de aprobación ilegible — la celda de ApprovalMatrix no es JSON válido.",
                    },
                    "matrix-not-one-cell": {
                        lead: "La matriz no es una celda",
                        text: "La matriz no es una celda — la hoja ApprovalMatrix debe tener una fila con una celda matrix.",
                    },
                    "not-a-number": {
                        lead: "No es un número entero",
                        text: "No es un número entero — un ajuste de firma que cuenta firmas, minutos o revisiones debe ser un número entero.",
                    },
                    "row-unreadable": {
                        lead: "Fila de firma ilegible",
                        text: "Fila de firma ilegible — una fila de firmas tiene un valor que la plataforma no acepta, como una acción desconocida.",
                    },
                    "trust-not-carried": {
                        lead: "Confianza de certificados no conservada",
                        text: "Confianza de certificados no conservada — el archivo abierto tenía '{{member}}', que el Architect no conserva. Las firmas que dependan de ello pueden fallar hasta que se restaure con la configuración de certificados autorizada de la plataforma.",
                    },
                    "manual-verification-profile-conflict": {
                        lead: "Perfil de firma en conflicto",
                        text: "Perfil de firma en conflicto — este perfil sustituiría «{{action}}». La regla no se ha modificado. Abre el plan sin el perfil en conflicto para seguir editándolo.",
                    },
                    "manual-verification-receiver-required": {
                        lead: "Se necesita un receptor compatible",
                        text: "Se necesita un receptor compatible — este receptor no puede aplicar «{{action}}». La regla se conserva en el libro y en el plan. Para generar una entrega, usa un Architect y un receptor que admitan la firma de la verificación manual.",
                    },
                },
                "threshold": {
                    "above-trustees": {
                        lead: "Umbral demasiado alto",
                        text: "Umbral demasiado alto — se exigen {{threshold}} de {{trustees}} personas depositarias, lo que no se puede cumplir. La clave se generaría y el resultado no podría descifrarse nunca.",
                    },
                    "one": {
                        lead: "Umbral de uno",
                        text: "Umbral de uno — cualquier persona depositaria puede abrir el recuento sola, diga lo que diga la lista: la misma garantía que tener una sola, y ninguna frente a esa persona.",
                    },
                    "zero": {
                        lead: "Umbral de cero",
                        text: "Umbral de cero — el recuento podría abrirse sin ninguna persona depositaria.",
                    },
                },
                "trustee": {
                    "email-malformed": {
                        lead: "Correo no válido",
                        text: "Correo no válido — «{{email}}» no lo parece.",
                    },
                    "no-email": {
                        lead: "Depositaria sin correo",
                        text: "Depositaria sin correo — es como se la invita a la ceremonia de claves.",
                    },
                    "no-name": {
                        lead: "Depositaria sin nombre",
                        text: "Depositaria sin nombre — el importador resuelve por nombre quiénes son los miembros de la ceremonia de claves, contra las ya provisionadas en el tenant, y un nombre vacío se convierte en silencio en un miembro que no existe.",
                    },
                },
                "trustees": {
                    "none": {
                        lead: "Sin personas depositarias",
                        text: "Sin personas depositarias — una clave de elección necesita al menos dos que la custodien. Con una sola, esa persona puede descifrar todas las papeletas por su cuenta, que es justo la garantía que aporta el cifrado.",
                    },
                    "only-one": {
                        lead: "Una sola persona depositaria",
                        text: "Una sola persona depositaria — una clave de elección necesita al menos dos que la custodien. Con una sola, esa persona puede descifrar todas las papeletas por su cuenta, que es justo la garantía que aporta el cifrado.",
                    },
                },
                "voter": {
                    "area-unknown": {
                        lead: "Circunscripción desconocida",
                        text: "Circunscripción desconocida — nada se llama «{{area}}». Los votantes se emparejan con su circunscripción por nombre, así que esta persona no recibiría papeleta. Copia el nombre en vez de volver a escribirlo.",
                    },
                    "duplicate-username": {
                        lead: "Nombre de usuario repetido",
                        text: "Nombre de usuario repetido — «{{username}}» es también la fila {{first}}. Dos votantes que lo comparten se convierten en una sola cuenta, y esta reemplazaría a la otra sin decirlo.",
                    },
                    "no-area": {
                        lead: "Votante sin circunscripción",
                        text: "Votante sin circunscripción — la circunscripción decide qué papeleta recibe cada votante, y la construcción rechaza una fila del censo sin ella.",
                    },
                    "no-username": {
                        lead: "Votante sin nombre de usuario",
                        text: "Votante sin nombre de usuario — es con lo que accede y de lo que se deriva su cuenta.",
                    },
                },
                "voters": {
                    "duplicate-column": {
                        lead: "Columna repetida",
                        text: "Columna repetida — dos columnas indican «{{column}}». Deja solo una.",
                    },
                    "unreadable-row": {
                        lead: "Fila ilegible",
                        text: "Fila ilegible — no se ha podido leer la fila {{row}}: {{reason}}",
                    },
                    "vote-weight-misspelled": {
                        lead: "Columna de peso mal escrita",
                        text: "Columna de peso mal escrita — no se reconoce «{{column}}». La columna se escribe exactamente «{{expected}}»; si no, cada votante contaría con peso 1.",
                    },
                    "vote-weight-not-a-number": {
                        lead: "El peso del voto no es un número",
                        text: "El peso del voto no es un número — «{{value}}» en la fila {{row}} debe ser un número entero entre 1 y {{max}}.",
                    },
                    "vote-weight-out-of-range": {
                        lead: "Peso del voto fuera de rango",
                        text: "Peso del voto fuera de rango — {{value}} en la fila {{row}} debe estar entre {{min}} y {{max}}.",
                    },
                },
                "configuration-signing": {
                    "invalid-stored-policy": {
                        lead: "Política de firma ilegible",
                        text: "Política de firma ilegible — la política de firma guardada de este tenant no es válida, así que nada se importa hasta que un administrador guarde una válida.",
                    },
                    "no-package-roots": {
                        lead: "Sin raíces de firma de paquetes",
                        text: "Sin raíces de firma de paquetes — se exigen firmas, pero no hay ninguna autoridad de certificación para la clave de firma de la organización.",
                    },
                    "no-staff-roots": {
                        lead: "Sin raíces de aprobadores",
                        text: "Sin raíces de aprobadores — se exigen aprobaciones, pero no hay ninguna autoridad de certificación para los certificados de los aprobadores.",
                    },
                    "too-many-approvals": {
                        lead: "Demasiadas aprobaciones exigidas",
                        text: "Demasiadas aprobaciones exigidas — un tenant puede exigir como máximo 16 aprobaciones.",
                    },
                    "no-approvals": {
                        lead: "Ninguna aprobación exigida",
                        text: "Ninguna aprobación exigida — se exigen firmas, pero ninguna aprobación, así que a un paquete le basta la firma final.",
                    },
                    "not-only-certificates": {
                        lead: "No solo certificados",
                        text: "No solo certificados — las raíces de confianza solo pueden contener certificados PEM; cualquier otra cosa, sobre todo una clave privada, se rechaza.",
                    },
                    "not-a-ca": {
                        lead: "La raíz no es una autoridad",
                        text: "La raíz no es una autoridad — una raíz de confianza debe ser una autoridad de certificación.",
                    },
                    "root-expired": {
                        lead: "Certificado raíz caducado",
                        text: "Certificado raíz caducado — una raíz de confianza ha caducado y ya no puede avalar ninguna firma.",
                    },
                    "root-not-yet-valid": {
                        lead: "Raíz aún no válida",
                        text: "Raíz aún no válida — la validez de una raíz de confianza aún no ha empezado.",
                    },
                },
                "signing-policy": {
                    "unreadable": {
                        lead: "Archivo de política ilegible",
                        text: "Archivo de política ilegible — el archivo de política de firma no se puede leer como la política de firma de un tenant.",
                    },
                    "no-tenant": {
                        lead: "Política sin tenant",
                        text: "Política sin tenant — el archivo de política de firma debe indicar su tenant.",
                    },
                    "not-v2": {
                        lead: "La política no es de formato 2",
                        text: "La política no es de formato 2 — esta página necesita una política de firma que exija paquetes de formato 2.",
                    },
                },
                "request": {
                    "unreadable": {
                        lead: "Solicitud de aprobación ilegible",
                        text: "Solicitud de aprobación ilegible — el archivo de solicitud de aprobación no se puede leer.",
                    },
                    "unreadable-approvals": {
                        lead: "Aprobaciones ilegibles",
                        text: "Aprobaciones ilegibles — uno o más archivos de aprobación no se pueden leer.",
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
            myTime: "{{dateTime}} {{zone}} · mi hora",
            placeTime: "{{dateTime}} {{zone}} · {{place}}",
            voterDateTimeZone: "{{dateTime}} {{zoneName}}",
            onThisDevice: "En este dispositivo: {{dateTime}}",
            gap: "{{dateTime}} no existe en {{city}} porque los relojes se adelantan. Se ejecutará a la hora indicada.",
            overlap: "{{dateTime}} ocurre dos veces en {{city}}. Se usa la primera.",
        },
    },
}

export default spanishTranslation
