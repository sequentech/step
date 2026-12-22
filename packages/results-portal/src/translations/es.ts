// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

import {TranslationType} from "./en"

const spanishTranslation: TranslationType = {
    translations: {
        language: "Español",
        footer: {
            poweredBy: "Funciona con <1></1>",
        },
        version: {
            header: "Versión:",
        },
        hash: {
            header: "Hash:",
        },
        logout: {
            buttonText: "Cerrar sesión",
            modal: {
                title: "¿Seguro que quiere cerrar sesión?",
                content: "Está a punto de cerrar esta aplicación.",
                ok: "OK",
                close: "Cerrar",
            },
        },
        header: {
            profile: "Perfil",
            welcome: "Bienvenido/a,<br><span>{{name}}</span>",
            session: {
                title: "Su sesión va a caducar.",
                timeLeft: "Le queda {{time}}.",
                timeLeftMinutesAndSeconds: "{{timeLeftInMinutes}} minutos y {{time}} segundos",
                timeLeftSeconds: "{{timeLeft}} segundos",
            },
        },
        resultsPortal: {
            pageTitle: "Resultados de la elección",
            publishedResultsDescription: "Resultados publicados para este evento electoral.",
            resultsAndParticipationTitle: "Resultados y participación",
            electionsTitle: "Elecciones",
            contestsTitle: "Preguntas",
            areasTitle: "Áreas",
            globalArea: "Global",
            noResultsForSelection: "No hay resultados disponibles para esta selección.",
            version: "Versión {{version}}",
            publicAccess: "Acceso público",
            signedInAccess: "Acceso con sesión iniciada",
            acclaimed: "Elegido por aclamación",
            acclamationNote:
                "Elegido por aclamación. Esta votación se resolvió sin votación, por lo que no se registró ningún voto.",
            published: "Publicado",
            notPublishedYet: "Todavía no publicado",
            publishedOn: "Publicado el {{date}}",
            allElections: "Todas las elecciones",
            position_one: "{{count}} puesto",
            position_many: "{{count}} puestos",
            position_other: "{{count}} puestos",
            fallbackElectionName: "Elección",
            fallbackContestName: "Pregunta {{contestId}}",
            areaLookup: {
                title: "Encuentre su área",
                area: "Área",
                areaInside: "Área de {{area}}",
                choose: "Elija un área",
                search: "Buscar por nombre o número",
                chooseFirst: "Primero elija un área y después busque dentro de ella.",
                noMatches: "Ningún área coincide con su búsqueda.",
                clear: "Limpiar",
                invitation: "Elija su área, o búsquela, para ver sus resultados.",
                smallerArea:
                    "No hay resultados para esta área en su conjunto. Elija un área dentro de ella.",
                resultsOf: "Resultados de",
                thisArea: "Esta área",
                wholeContest: "Toda la votación",
                tryAgain: "Volver a intentarlo",
            },
            state: {
                unexpectedErrorTitle: "Error inesperado",
                loadErrorMessage:
                    "No hemos podido cargar los resultados ahora mismo. Inténtelo de nuevo en unos minutos.",
                signInErrorMessage:
                    "No hemos podido completar el inicio de sesión para los resultados ahora mismo. Inténtelo de nuevo en unos minutos.",
                signInRequiredTitle: "Inicio de sesión requerido",
                signInRequiredMessage:
                    "Inicie sesión con su cuenta de votante para ver estos resultados.",
                notPublishedTitle: "Resultados todavía no publicados",
                notPublishedMessage:
                    "Los resultados no están disponibles en este momento. Vuelva a comprobarlo más tarde.",
            },
            summary: {
                title: "Información general",
                ariaLabel: "Información general de resultados",
                election: "Elección",
                eligibleVoters: "Votantes elegibles",
                totalVotesCounted: "Total de votos contados",
                validVotes: "Votos válidos",
                participation: "Participación",
                totalBlankBallots: "Total de papeletas en blanco",
            },
            resultsAndParticipation: {
                participationSummary: "Resumen de participación",
                candidateResults: "Resultados de candidatos",
                total: "Total",
                turnout: "%",
                eligibleCensus: "Votantes elegibles",
                totalAuditableVotes: "Total de votos auditables",
                totalVotesCounted: "Total de votos contados",
                totalValidVotes: "Total de votos válidos",
                totalInvalidVotes: "Total de votos inválidos",
                explicitInvalidVotes: "Votos explícitamente inválidos",
                implicitInvalidVotes: "Votos implícitamente inválidos",
                blankVotes: "Votos en blanco",
                explicitBlankVotes: "Votos en blanco explícitos",
                implicitBlankVotes: "Votos en blanco implícitos",
                blankVotesChart: "Votos en blanco",
                weight: "Peso",
                options: "Opciones",
                castVotes: "Número de votos",
                castVotesPercent: "Porcentaje de votos",
                winningPosition: "Puesto ganador",
                votesForCandidates: "Votos a candidatos",
                invalidVotes: "Votos inválidos",
                nonVoters: "No votantes",
                others: "Otros",
                candidate: "Candidato",
                round: "Ronda",
                winner: "Ganador",
                eliminated: "Eliminado",
                empty: "Sin elementos",
                previousRounds: "Ir a rondas anteriores",
                nextRounds: "Ir a rondas siguientes",
                participationByChannel: "Participación por canal",
                channel: "Canal",
                channelOnline: "En línea",
                channelKiosk: "Quiosco",
                channelEarlyVoting: "Votación anticipada",
                channelTelephone: "Teléfono",
                channelPaper: "Papel",
                channelPostal: "Postal",
                channelInPerson: "Presencial",
            },
        },
    },
}

export default spanishTranslation
