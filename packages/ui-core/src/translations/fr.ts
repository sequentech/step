// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {TranslationType} from "./en"

const frenchTranslation: TranslationType = {
    translations: {
        language: "Français",
        breadcrumbSteps: {
            select: "Sélectionner un vérificateur",
            import: "Importer des données",
            verify: "Vérifier",
            finish: "Terminer",
        },
        electionEventBreadcrumbSteps: {
            created: "Créé",
            keys: "Clés",
            publish: "Publier",
            started: "Commencé",
            ended: "Terminé",
            results: "Résultats",
        },
        a11y: {
            closeDialog: "Fermer la boîte de dialogue",
            languageSelector: "Langue : {{language}}",
            dismissMessage: "Masquer le message",
            ballotIdHelp: "À propos de votre identifiant de vote",
            loading: "Chargement",
            severity: {
                error: "Erreur",
                warning: "Avertissement",
                success: "Succès",
                info: "Information",
            },
            selectList: "Sélectionner toute la liste",
            preferenceLabel: "Préférence",
            writeInFor: "Nom du candidat écrit",
        },
        accessibility: {
            button: "Accessibilité",
            title: "Paramètres d'accessibilité",
            description: "Modifiez l'apparence de ce site sur cet appareil.",
            textSize: {
                label: "Taille du texte",
                default: "Par défaut",
                large: "Grande",
                larger: "Plus grande",
            },
            contrast: {
                label: "Contraste",
                default: "Par défaut",
                high: "Contraste élevé",
            },
            textSpacing: {
                label: "Espacement du texte",
                default: "Par défaut",
                wide: "Large",
            },
            motion: {
                label: "Animations",
                default: "Par défaut",
                reduced: "Réduites",
            },
            reset: "Réinitialiser les paramètres",
            close: "Fermer",
            applied: "{{setting}} : {{value}}",
            resetDone: "Paramètres réinitialisés",
        },
        audioInstructions: {
            label: "Instructions audio",
            play: "Écouter les instructions",
            pause: "Mettre les instructions en pause",
            resume: "Reprendre les instructions",
            stop: "Arrêter les instructions",
            showTranscript: "Lire les instructions",
            hideTranscript: "Masquer les instructions",
            playing: "Lecture des instructions",
            paused: "Instructions en pause",
            stopped: "Instructions arrêtées",
        },
        candidate: {
            moreInformationLink: "Plus d'informations",
            writeInsPlaceholder: "Tapez ici le candidat par écrit",
            blankVote: "Vote blanc",
            preferential: {
                position: "Position",
                none: "Aucune",
                ordinals: {
                    first: "er",
                    second: "e",
                    third: "e",
                    other: "e",
                },
            },
        },
        homeScreen: {
            title: "Vérificateur de vote Sequent",
            description1:
                "Le vérificateur de vote est utilisé lorsque l'électeur choisit d'auditer le bulletin de vote dans l'isoloir. La vérification doit prendre de 1 à 2 minutes.",
            description2:
                "Le vérificateur de vote permet à l'électeur de s'assurer que le vote chiffré capture correctement les choix faits dans l'isoloir. Permettre cette vérification est appelé vérifiabilité de transmission telle que prévue et empêche les erreurs et les activités malveillantes pendant le chiffrement du vote.",
            descriptionMore: "Plus d'informations",
            startButton: "Sélectionnez un fichier",
            dragDropOption: "Ou glissez le fichier ici",
            importErrorDescription:
                "Il y a eu un problème lors de l'importation du vote auditable. Avez-vous choisi le bon fichier ?",
            importErrorMoreInfo: "Plus d'informations",
            importErrorTitle: "Erreur",
            useSampleText: "Vous n'avez pas de vote vérifiable ?",
            useSampleLink: "Utilisez un exemple de vote vérifiable",
        },
        confirmationScreen: {
            title: "Vérificateur de vote Sequent",
            topDescription1:
                "Sur la base des informations du vote auditable importé, nous calculons que :",
            topDescription2: "Si cet ID de vote est affiché dans l'isoloir :",
            bottomDescription1:
                "Votre vote a été correctement chiffré. Vous pouvez maintenant fermer cette fenêtre et retourner à l'isoloir.",
            bottomDescription2:
                "Si elles ne correspondent pas, cliquez ici pour plus d'informations sur les raisons possibles et les mesures à prendre.",
            ballotChoicesDescription: "Et vos choix de vote sont :",
            helpAndFaq: "Aide et FAQ",
            backButton: "Retour",
            markedInvalid: "Vote explicitement marqué invalide",
        },
        ballotSelectionsScreen: {
            statusModal: {
                title: "État",
                content:
                    "Le panneau d'état vous donne des informations sur les vérifications effectuées.",
                ok: "OK",
            },
        },
        footer: {
            poweredBy: "Propulsé par <sequent />",
        },
        errors: {
            encoding: {
                notEnoughChoices: "Il n'y a pas assez d'options pour décoder",
                writeInChoiceOutOfRange: "Option de vote écrite hors de portée : {{index}}",
                writeInNotEndInZero: "Option de vote écrite ne finit pas en 0",
                writeInCharsExceeded_one: "Raccourcissez le texte saisi de {{count}} caractère.",
                writeInCharsExceeded_many: "Raccourcissez le texte saisi de {{count}} caractères.",
                writeInCharsExceeded_other: "Raccourcissez le texte saisi de {{count}} caractères.",
                bytesToUtf8Conversion:
                    "Erreur de conversion des octets de l'option de vote écrite en chaîne UTF-8 : {{errorMessage}}",
                ballotTooLarge: "Bulletin plus grand que prévu",
                duplicatedSelection: "La même option a été sélectionnée plus d'une fois",
                blankBallotWithSelections:
                    "Vote marqué comme blanc mais la question contient des sélections",
            },
            implicit: {
                selectedMax_one: "Désélectionnez {{count}} candidat.",
                selectedMax_many: "Désélectionnez {{count}} candidats.",
                selectedMax_other: "Désélectionnez {{count}} candidats.",
                selectedMin_one: "Sélectionnez {{count}} candidat de plus.",
                selectedMin_many: "Sélectionnez {{count}} candidats de plus.",
                selectedMin_other: "Sélectionnez {{count}} candidats de plus.",
                maxSelectionsPerType_one: "Désélectionnez {{count}} candidat de la liste {{type}}.",
                maxSelectionsPerType_many:
                    "Désélectionnez {{count}} candidats de la liste {{type}}.",
                maxSelectionsPerType_other:
                    "Désélectionnez {{count}} candidats de la liste {{type}}.",
                underVote_one: "Sélectionnez jusqu'à {{count}} candidat de plus.",
                underVote_many: "Sélectionnez jusqu'à {{count}} candidats de plus.",
                underVote_other: "Sélectionnez jusqu'à {{count}} candidats de plus.",
                overVoteDisabled_one:
                    "Vous avez sélectionné le maximum de {{count}} candidat. Désélectionnez-le pour en choisir un autre.",
                overVoteDisabled_many:
                    "Vous avez sélectionné le maximum de {{count}} candidats. Désélectionnez-en un pour en choisir un autre.",
                overVoteDisabled_other:
                    "Vous avez sélectionné le maximum de {{count}} candidats. Désélectionnez-en un pour en choisir un autre.",
                blankVote: "Vous n'avez sélectionné aucun candidat.",
                preferenceOrderWithGaps:
                    "Vote invalide! L'ordre de préférence comporte un ou plusieurs trous.",
                duplicatedPosition:
                    "Vote invalide! La même position a été sélectionnée pour deux ou plusieurs candidats.",
                selectedDisabledCandidate:
                    "Vote invalide! Un candidat désactivé a été sélectionné.",
            },
            explicit: {
                notAllowed:
                    "Vote marqué explicitement comme invalide mais le scrutin ne le permet pas",
                alert: "La sélection marquée sera considérée comme un vote invalide.",
            },
            configuration: {
                multipleExplicitInvalidCandidates:
                    "Configuration du bulletin invalide : le scrutin définit {{count}} candidats explicitement invalides, mais un seul est autorisé.",
                multipleExplicitBlankCandidates:
                    "Configuration du bulletin invalide : le scrutin définit {{count}} candidats de vote blanc explicite, mais un seul est autorisé.",
                invalidSlateConfiguration:
                    "Configuration du bulletin invalide : les listes ne sont pas valides ({{reason}}).",
            },
        },
        ballotHash: "Votre Localisateur de Vote : {{ballotId}}",
        version: {
            header: "Version :",
        },
        hash: {
            header: "Hash:",
            copy: "Copier le hash",
            copied: "Hash copié",
            copyUnavailable:
                "La copie n’est pas disponible ici. Le hash est sélectionné : copiez-le avec le clavier.",
        },
        logout: {
            buttonText: "Fermer la session",
            modal: {
                title: "Êtes-vous sûr de vouloir fermer la session ?",
                content:
                    "Vous êtes sur le point de fermer cette application. Cette action ne peut pas être annulée.",
                ok: "OK",
                close: "Fermer",
            },
        },
        stories: {
            openDialog: "Ouvrir le dialogue",
        },
        dragNDrop: {
            firstLine: "Glisser-déposer des fichiers ou",
            browse: "Charger un fichier",
            format: "Formats supportés : txt",
            importError: "Impossible d’importer ce fichier. Veuillez réessayer.",
        },
        selectElection: {
            electionWebsite: "Site web électoral",
            countdown:
                "L’élection commence dans {{years}} ans, {{months}} mois, {{weeks}} semaines, {{days}} jours, {{hours}} heures, {{minutes}} minutes, {{seconds}} secondes",
            openElection: "Ouverte",
            closedElection: "Fermée",
            pausedElection: "En pause",
            notStartedElection: "Non commencée",
            voted: "Voté",
            notVoted: "Non voté",
            resultsButton: "Résultats de l'élection",
            voteButton: "Cliquez pour voter",
            openDate: "Ouverte : ",
            closeDate: "Fermée : ",
            ballotLocator: "Localisez votre vote",
        },
        header: {
            profile: "Profil",
            welcome: "Bienvenue,<br><span>{{name}}</span>",
            session: {
                title: "Votre session est sur le point d'expirer.",
                timeLeft: "Il vous reste {{time}} pour voter.",
                timeLeftMinutesAndSeconds: "{{timeLeftInMinutes}} minutes et {{time}} secondes",
                timeLeftSeconds: "{{timeLeft}} secondes",
            },
        },
        problems: {
            noProblems: "Rien à signaler. L'importation fonctionnerait.",
            errors_one: "{{count}} erreur",
            errors_other: "{{count}} erreurs",
            errorsExplained:
                "L'importation ne se fera pas tant que chacune de ces erreurs n'est pas corrigée.",
            warnings_one: "{{count}} avertissement",
            warnings_other: "{{count}} avertissements",
            warningsExplained:
                "L'importation se fera. Chacun de ces points ne correspond probablement pas à ce qui était voulu.",
            warningsStrict:
                "Le mode strict est activé, donc ces avertissements bloquent la génération.",
            messages: {
                "area": {
                    "cycle": {
                        lead: "Zones imbriquées l'une dans l'autre",
                        text: "Zones imbriquées l'une dans l'autre — la zone '{{area}}' fait partie d'une boucle de parents, ce qui bloquerait le Portail d'administration.",
                    },
                    "duplicate-name": {
                        lead: "Deux zones portent le même nom",
                        text: "Deux zones portent le même nom — '{{name}}' désigne à la fois '{{first}}' et '{{second}}'. Le CSV des électeurs identifie une zone par son nom, donc les électeurs iraient dans celle que l'importateur trouve en premier.",
                    },
                    "early-voting-unknown": {
                        lead: "Paramètre de vote anticipé inconnu",
                        text: "Paramètre de vote anticipé inconnu — '{{value}}' n'est pas valide pour une zone. La plateforme accepte {{allowed}}.",
                    },
                    "empty-ballot": {
                        lead: "Zone avec un bulletin vide",
                        text: "Zone avec un bulletin vide — la zone '{{area}}' ne vote sur aucun scrutin, ni le sien ni un scrutin hérité d'une zone qui la contient, donc ses électeurs verraient un bulletin vide.",
                    },
                    "inside-itself": {
                        lead: "Zone à l'intérieur d'elle-même",
                        text: "Zone à l'intérieur d'elle-même — une zone ne peut pas être son propre parent.",
                    },
                    "no-identifier": {
                        lead: "Zone sans identifiant",
                        text: "Zone sans identifiant — chaque zone doit en avoir un.",
                    },
                    "no-name": {
                        lead: "Zone sans nom",
                        text: "Zone sans nom — le CSV des électeurs identifie la zone d'un électeur par son nom, pas par son id, donc aucun électeur ne peut être placé dans une zone sans nom.",
                    },
                    "parent-missing": {
                        lead: "Zone parente manquante",
                        text: "Zone parente manquante — la zone se trouve dans un parent qui ne figure pas dans ce fichier.",
                    },
                    "parent-unknown": {
                        lead: "Zone parente inconnue",
                        text: "Zone parente inconnue — rien n'a l'identifiant '{{parent}}'.",
                    },
                },
                "ballot": {
                    "no-elections": {
                        lead: "Aucune élection",
                        text: "Aucune élection — un événement électoral en nécessite au moins une.",
                    },
                },
                "bundle": {
                    "duplicate-id": {
                        lead: "Identifiant utilisé deux fois",
                        text: "Identifiant utilisé deux fois — {{id}} dans {{kind}} est aussi utilisé par {{previous}}.",
                    },
                    "event-no-encryption": {
                        lead: "Aucun protocole de chiffrement",
                        text: "Aucun protocole de chiffrement — l'événement électoral n'indique pas comment les bulletins sont chiffrés.",
                    },
                    "event-no-id": {
                        lead: "Événement sans id",
                        text: "Événement sans id — l'événement électoral de ce fichier n'a pas d'identifiant.",
                    },
                    "no-areas": {
                        lead: "Aucune zone",
                        text: "Aucune zone — aucun électeur ne peut recevoir de bulletin tant que l'événement n'a pas au moins une zone.",
                    },
                    "no-elections": {
                        lead: "Aucune élection",
                        text: "Aucune élection — un événement électoral nécessite au moins une élection.",
                    },
                    "no-tenant": {
                        lead: "Aucun tenant",
                        text: "Aucun tenant — le fichier n'indique pas à quel tenant il appartient.",
                    },
                    "tenant-not-uuid": {
                        lead: "Le tenant n'est pas un identifiant",
                        text: "Le tenant n'est pas un identifiant — '{{value}}' n'est pas un id de tenant valide.",
                    },
                },
                "candidate": {
                    "inline-photo": {
                        lead: "Photo de candidature invalide",
                        text: "Photo de candidature invalide — Utilisez un seul PNG ou JPEG statique par candidature, sauf pour les choix à inscrire. Vérifiez les limites du fichier et du classeur.",
                    },
                    "sql-photo": {
                        lead: "Photo SQL non valide",
                        text: "Photo SQL non valide — PICTURE doit être un BLOB contenant une image statique PNG, JPEG, WebP ou AVIF qui respecte les limites d'importation. Exportez-la sans rotation EXIF ni transformation d'affichage AVIF.",
                    },
                    "photo-source-conflict": {
                        lead: "Deux sources pour la photo",
                        text: "Deux sources pour la photo — Conservez la photo dans PICTURE côté SQL ou dans image_data_url côté Excel, mais pas dans les deux.",
                    },
                    "contest-missing": {
                        lead: "Scrutin du candidat manquant",
                        text: "Scrutin du candidat manquant — le candidat appartient à un scrutin qui ne figure pas dans ce fichier.",
                    },
                    "no-contest": {
                        lead: "Candidat sans scrutin",
                        text: "Candidat sans scrutin — chaque candidat doit appartenir à un scrutin.",
                    },
                    "picture-mismatch": {
                        lead: "La photo pointe ailleurs",
                        text: "La photo pointe ailleurs — le bulletin affiche '{{url}}', qui ne désigne pas le document '{{document}}' à côté. Après l'importation, les deux pointeraient vers des fichiers différents.",
                    },
                    "picture-not-shown": {
                        lead: "Photo jamais affichée",
                        text: "Photo jamais affichée — un candidat nomme une photo vers laquelle aucune entrée du bulletin ne pointe, donc elle serait téléversée sans jamais être affichée.",
                    },
                    "picture-unrecorded": {
                        lead: "Photo non enregistrée",
                        text: "Photo non enregistrée — la photo d'un candidat figure sur le bulletin et rien n'indique de quel document il s'agit, donc elle ne pourra plus être modifiée ni supprimée sur la plateforme.",
                    },
                },
                "census": {
                    "column-not-declared": {
                        lead: "Colonne du registre non déclarée",
                        text: "Colonne du registre non déclarée — {{message}}",
                    },
                    "no-area-column": {
                        lead: "Le registre ne nomme aucune zone",
                        text: "Le registre ne nomme aucune zone — cette élection a des zones, mais chaque électeur recevrait le bulletin par défaut. Si le découpage doit s'appliquer, le registre a besoin d'une colonne de zone.",
                    },
                    "note": {
                        lead: "À propos du registre",
                        text: "À propos du registre — {{message}}",
                    },
                    "unreadable": {
                        lead: "Registre illisible",
                        text: "Registre illisible — {{message}}",
                    },
                    "unreadable-member": {
                        lead: "Registre illisible dans le zip",
                        text: "Registre illisible dans le zip — {{message}}",
                    },
                },
                "channels": {
                    "early-voting-closed": {
                        lead: "Vote anticipé désactivé",
                        text: "Vote anticipé désactivé — {{areas}} autorisent le vote anticipé et l'événement n'ouvre pas ce canal, donc le paramètre n'a aucun effet.",
                    },
                    "early-voting-no-area": {
                        lead: "Vote anticipé sans zone",
                        text: "Vote anticipé sans zone — le vote anticipé est ouvert et aucune zone ne l'autorise, donc la période anticipée n'aurait aucun électeur.",
                    },
                    "kiosk-client": {
                        lead: "Le kiosque a besoin de son propre client",
                        text: "Le kiosque a besoin de son propre client — le vote en kiosque nécessite un client d'authentification portant le nom du client ordinaire suivi de '-kiosk', que ce fichier ne crée pas.",
                    },
                    "none-open": {
                        lead: "Aucun mode de vote",
                        text: "Aucun mode de vote — tous les canaux de vote sont désactivés, donc personne ne peut voter.",
                    },
                    "telephone-elsewhere": {
                        lead: "Vote par téléphone configuré plus tard",
                        text: "Vote par téléphone configuré plus tard — le vote par téléphone se configure dans l'onglet IVR de l'événement après l'importation ; rien de cela ne figure dans ce fichier.",
                    },
                    "unknown": {
                        lead: "Mode de vote inconnu",
                        text: "Mode de vote inconnu — rien ne lit '{{name}}'. Les modes de vote pris en compte par la plateforme sont {{allowed}}.",
                    },
                },
                "contacts": {
                    none: {
                        lead: "Aucun point de contact",
                        text: "Aucun point de contact — le jour de l'élection, ce sont les personnes qu'on appelle.",
                    },
                },
                "contest": {
                    "algorithm-unknown": {
                        lead: "Méthode de dépouillement inconnue",
                        text: "Méthode de dépouillement inconnue — '{{value}}' n'est pas un algorithme de dépouillement. La plateforme accepte {{allowed}}.",
                    },
                    "area-unknown": {
                        lead: "Zone du scrutin inconnue",
                        text: "Zone du scrutin inconnue — rien n'a l'identifiant '{{area}}'.",
                    },
                    "cap-invalid": {
                        lead: "Limite de sélection impossible",
                        text: "Limite de sélection impossible — {{cap}} n'est pas un nombre de sélections.",
                    },
                    "cap-never-applies": {
                        lead: "La limite de sélection ne s'applique jamais",
                        text: "La limite de sélection ne s'applique jamais — une limite de {{cap}} par type ne s'applique jamais dans un scrutin où un électeur peut en choisir {{max}} au total.",
                    },
                    "chooses-more-than-available": {
                        lead: "Plus de choix que de candidats",
                        text: "Plus de choix que de candidats — un électeur peut en choisir {{max}} parmi {{available}} candidats.",
                    },
                    "chooses-more-than-offered": {
                        lead: "Plus de choix que d'options",
                        text: "Plus de choix que d'options — un électeur peut en choisir jusqu'à {{chosen}}, mais il n'y en a que {{offered}} au choix.",
                    },
                    "columns-invalid": {
                        lead: "Mise en page impossible",
                        text: "Mise en page impossible — {{columns}} colonnes n'est pas une mise en page.",
                    },
                    "columns-too-many": {
                        lead: "Trop de colonnes",
                        text: "Trop de colonnes — {{columns}} colonnes seront illisibles sur un téléphone, et c'est ainsi que la plupart des électeurs votent.",
                    },
                    "count-missing": {
                        lead: "Nombre manquant pour le scrutin",
                        text: "Nombre manquant pour le scrutin — le scrutin a besoin de {{field}}.",
                    },
                    "count-negative": {
                        lead: "Nombre négatif",
                        text: "Nombre négatif — {{field}} vaut {{value}}, et un nombre ne peut pas être inférieur à zéro.",
                    },
                    "election-missing": {
                        lead: "Élection du scrutin manquante",
                        text: "Élection du scrutin manquante — le scrutin appartient à une élection qui ne figure pas dans ce fichier.",
                    },
                    "elects-more-than-available": {
                        lead: "Plus de sièges que de candidats",
                        text: "Plus de sièges que de candidats — le scrutin élit {{winners}} parmi {{available}} candidats.",
                    },
                    "elects-more-than-chosen": {
                        lead: "Élit plus que permis",
                        text: "Élit plus que permis — le scrutin élit {{winners}}, mais un électeur ne peut en choisir que {{chosen}}.",
                    },
                    "elects-more-than-standing": {
                        lead: "Plus de sièges que de candidats",
                        text: "Plus de sièges que de candidats — le scrutin élit {{winners}} parmi {{standing}} candidats.",
                    },
                    "elects-nobody": {
                        lead: "N'élit personne",
                        text: "N'élit personne — le scrutin n'a aucun élu.",
                    },
                    "max-votes-below-one": {
                        lead: "Rien à choisir",
                        text: "Rien à choisir — un électeur peut choisir moins d'un candidat.",
                    },
                    "min-above-max": {
                        lead: "Minimum supérieur au maximum",
                        text: "Minimum supérieur au maximum — un électeur doit en choisir au moins {{min}} mais peut en choisir au plus {{max}}.",
                    },
                    "no-candidates": {
                        lead: "Aucun candidat",
                        text: "Aucun candidat — personne ne se présente encore à ce scrutin.",
                    },
                    "no-candidates-in-bundle": {
                        lead: "Aucun candidat",
                        text: "Aucun candidat — le scrutin n'a aucun candidat, donc personne ne peut y voter.",
                    },
                    "on-no-ballot": {
                        lead: "Scrutin sur aucun bulletin",
                        text: "Scrutin sur aucun bulletin — aucun bulletin de zone n'inclut ce scrutin, donc personne ne peut y voter.",
                    },
                    "policy-not-text": {
                        lead: "La règle du bulletin n'est pas du texte",
                        text: "La règle du bulletin n'est pas du texte — {{key}} devrait être du texte, et vaut {{value}}.",
                    },
                    "policy-unknown": {
                        lead: "Règle de bulletin inconnue",
                        text: "Règle de bulletin inconnue — '{{value}}' n'est pas un {{key}} valide. La plateforme accepte {{allowed}}.",
                    },
                    "ranked-counted-unranked": {
                        lead: "Bulletin classé compté sans classement",
                        text: "Bulletin classé compté sans classement — un scrutin préférentiel est compté par '{{algorithm}}', qui ignore les classements donnés par les électeurs.",
                    },
                    "tie-breaking-unknown": {
                        lead: "Règle de départage inconnue",
                        text: "Règle de départage inconnue — '{{value}}' n'est pas une règle de départage. La plateforme accepte {{allowed}}.",
                    },
                    "unranked-counted-ranked": {
                        lead: "Bulletin simple compté par classement",
                        text: "Bulletin simple compté par classement — un scrutin non préférentiel est compté par '{{algorithm}}', qui nécessite des bulletins classés.",
                    },
                    "voting-type-unknown": {
                        lead: "Type de vote inconnu",
                        text: "Type de vote inconnu — '{{value}}' n'est pas un type de vote. La plateforme accepte {{allowed}}.",
                    },
                    "write-in-slots-not-allowed": {
                        lead: "Emplacements libres non autorisés",
                        text: "Emplacements libres non autorisés — {{count}} emplacements de candidature libre figurent sur un scrutin qui ne les autorise pas, ce qui place des options sans nom sur le bulletin.",
                    },
                    "write-ins-no-slot": {
                        lead: "Candidats libres sans espace pour écrire",
                        text: "Candidats libres sans espace pour écrire — les candidatures libres sont autorisées et le scrutin n'a aucun emplacement prévu, donc un électeur n'a nulle part où saisir un nom.",
                    },
                },
                "delivery": {
                    "no-importable": {
                        lead: "Aucune archive importable",
                        text: "Aucune archive importable — ce zip contient un plan mais pas l'archive que le Portail d'administration importe, donc le registre et les fichiers qu'il nomme n'y sont pas.",
                    },
                },
                "design": {
                    "no-stable-key": {
                        lead: "Conception de bulletin sans clé",
                        text: "Conception de bulletin sans clé — {{kind}} {{id}} n'a ni nom ni identifiant externe, donc ses conceptions de bulletin ne peuvent pas être reconnues après une importation.",
                    },
                    "unreadable-style": {
                        lead: "Style de bulletin illisible",
                        text: "Style de bulletin illisible — le style de bulletin de la plateforme n'a pas pu être lu pour calculer l'empreinte de sa conception : {{reason}}",
                    },
                },
                "election": {
                    "channels-differ": {
                        lead: "L'élection et l'événement divergent",
                        text: "L'élection et l'événement divergent — {{channels}} diffère de celui de l'événement, donc les commandes de démarrage de cette élection ne correspondraient pas.",
                    },
                    "grace-disallowed": {
                        lead: "Délai de grâce désactivé",
                        text: "Délai de grâce désactivé — {{seconds}} secondes de grâce sont définies et aucun délai de grâce n'est autorisé, donc le vote se ferme à l'échéance.",
                    },
                    "grace-negative": {
                        lead: "Délai de grâce négatif",
                        text: "Délai de grâce négatif — {{value}} secondes n'est pas une durée.",
                    },
                    "grace-zero": {
                        lead: "Délai de grâce nul",
                        text: "Délai de grâce nul — un délai de grâce est autorisé et dure zéro seconde, donc il n'y en a pas.",
                    },
                    "no-contests": {
                        lead: "Aucun scrutin",
                        text: "Aucun scrutin — personne ne vote dans cette élection.",
                    },
                    "revotes-negative": {
                        lead: "Nombre de votes impossible",
                        text: "Nombre de votes impossible — {{value}} n'est pas un nombre de fois qu'un électeur peut voter.",
                    },
                    "setting-unknown": {
                        lead: "Paramètre d'élection inconnu",
                        text: "Paramètre d'élection inconnu — '{{value}}' n'est pas un {{key}} valide. La plateforme accepte {{allowed}}.",
                    },
                    "spoil-without-revote": {
                        lead: "Annulation sans seconde chance",
                        text: "Annulation sans seconde chance — un électeur peut annuler un bulletin déposé sans avoir de seconde tentative pour le remplacer.",
                    },
                },
                "event": {
                    "ballot-identity-unknown": {
                        lead: "Identité du bulletin inconnue",
                        text: "Identité du bulletin inconnue — '{{value}}' n’est pas pris en charge. Utilisez voter-id ou pseudonym.",
                    },
                    "pseudonym-incompatible": {
                        lead: "Paramètres de pseudonyme incompatibles",
                        text: "Paramètres de pseudonyme incompatibles — {{reason}}. La plateforme refuse d’importer cette configuration.",
                    },
                    "checks-period-invalid": {
                        lead: "Période de vérification non valide",
                        text: "Période de vérification non valide — la période pendant laquelle les électeurs peuvent vérifier leur bulletin n'a pas pu être lue : {{reason}}",
                    },
                    "no-identifier": {
                        lead: "Aucun identifiant",
                        text: "Aucun identifiant — chaque id généré en est dérivé, donc sans lui rien ne peut être généré deux fois de la même façon.",
                    },
                    "no-name": {
                        lead: "Aucun nom",
                        text: "Aucun nom — les électeurs le voient au-dessus du bulletin, et il devient le titre de la page de connexion.",
                    },
                    "setting-unknown": {
                        lead: "Paramètre d'événement inconnu",
                        text: "Paramètre d'événement inconnu — '{{value}}' n'est pas un {{key}} valide. La plateforme accepte {{allowed}}.",
                    },
                },
                "file": {
                    "shared-scanovate-config": {
                        lead: "Configuration Scanovate partagée",
                        text: "Configuration Scanovate partagée — une configuration de l’authentificateur Scanovate est partagée avec un autre fournisseur. Attribuez à Scanovate sa propre configuration avant de l’exporter ou de l’importer.",
                    },
                    "cannot-decrypt": {
                        lead: "Déchiffrement impossible",
                        text: "Déchiffrement impossible — le fichier est chiffré et ne s'est pas ouvert. Vérifiez le mot de passe.",
                    },
                    "checksum-mismatch": {
                        lead: "Pas le fichier attendu",
                        text: "Pas le fichier attendu — son SHA-256 ne correspond pas à celui fourni, donc ce n'est pas le fichier prévu. Vérifiez la somme de contrôle ou téléversez à nouveau le fichier.",
                    },
                    "duplicate-name": {
                        lead: "Nom de fichier utilisé deux fois",
                        text: "Nom de fichier utilisé deux fois — '{{file}}' désigne deux choses différentes. Les fichiers sont transmis par nom, donc l'un deviendrait silencieusement l'autre.",
                    },
                    "missing": {
                        lead: "Fichier manquant",
                        text: "Fichier manquant — '{{file}}' est nommé et rien ici ne le contient. Une entrée d'archive vide fait échouer l'importation plutôt que de perdre un fichier.",
                    },
                    "masked-integration-secret": {
                        lead: "Secret d'intégration masqué",
                        text: "Secret d'intégration masqué — la configuration Scanovate « {{config}} » contient l'espace réservé de Keycloak (**********) au lieu de son secret de liveness ; l'importer installerait cet espace réservé. Exportez de nouveau l'événement en incluant les secrets d'intégration ; une configuration que Scanovate partage avec un autre authentificateur doit d'abord avoir la sienne.",
                    },
                    "masked-scanovate-settings": {
                        lead: "Paramètres Scanovate omis",
                        text: "Paramètres Scanovate omis — la configuration Scanovate « {{config}} » contient le marqueur de Keycloak (**********) à la place de ces paramètres : {{settings}}. Le serveur qui a exporté l'événement ne les utilise pas, leurs valeurs n'ont donc pas été transmises ; ils sont omis et les valeurs par défaut de ce serveur s'appliquent. Vérifiez la configuration après l'import.",
                    },
                    "not-a-bundle": {
                        lead: "Pas un export d'événement électoral",
                        text: "Pas un export d'événement électoral — le fichier a été lu mais n'en a pas la structure : {{reason}}",
                    },
                    "not-json": {
                        lead: "Fichier illisible",
                        text: "Fichier illisible — ce n'est pas un export d'événement électoral que la plateforme peut lire : {{reason}}",
                    },
                    "unreadable-archive": {
                        lead: "Archive illisible",
                        text: "Archive illisible — {{reason}}",
                    },
                    "unused": {
                        lead: "Fichier non utilisé",
                        text: "Fichier non utilisé — '{{file}}' a été fourni et rien ne le nomme, donc il serait transmis avec la livraison et montré à personne.",
                    },
                    "version-incompatible": {
                        lead: "Exporté par une autre version",
                        text: "Exporté par une autre version — le fichier provient de la version {{found}}, que la version {{current}} ne peut pas importer.",
                    },
                    "version-major-mismatch": {
                        lead: "Autre version majeure",
                        text: "Autre version majeure — le fichier provient de la version {{found}}, d'une version majeure différente de la {{current}} de cette plateforme. Cette différence ne bloque pas l'import, et les autres contrôles du fichier s'appliquent toujours ; les réglages que cette version ne prend pas en charge peuvent ne pas être importés.",
                    },
                },
                "historical": {
                    "sql-column-credentials-required": {
                        lead: "Mot de passe des colonnes SQL manquant",
                        text: "Mot de passe des colonnes SQL manquant — la feuille EncryptedSqlColumns liste des colonnes SQL chiffrées, et leur lecture nécessite le mot de passe des colonnes SQL et l'IV partagé. Saisissez les deux.",
                    },
                },
                "identifier": {
                    duplicate: {
                        lead: "Identifiant utilisé deux fois",
                        text: "Identifiant utilisé deux fois — '{{identifier}}' est déjà utilisé par {{first}}. Les identifiants sont uniques dans tout l'événement électoral, donc le second remplace le premier au lieu d'être ajouté.",
                    },
                },
                "ivr": {
                    "language-not-spoken": {
                        lead: "Langue non disponible par téléphone",
                        text: "Langue non disponible par téléphone — l'appel ne parle qu'anglais, français et espagnol, donc {{languages}} n'est pas proposé aux appelants.",
                    },
                    "missing-prompts": {
                        lead: "Messages d'appel manquants",
                        text: "Messages d'appel manquants — {{prompts}} n'ont pas de texte en « {{language}} », et le système téléphonique refuse tous les appels tant qu'ils n'en ont pas.",
                        lead_one: "Message d'appel manquant",
                        text_one:
                            "Message d'appel manquant — {{prompts}} n'a pas de texte en « {{language}} », et le système téléphonique refuse tous les appels tant qu'il n'en a pas.",
                    },
                },
                "labels": {
                    "in-use": {
                        lead: "Étiquettes d'autorisation utilisées",
                        text: "Étiquettes d'autorisation utilisées — {{labels}}. Tout élément portant une étiquette est masqué pour chaque administrateur qui ne l'a pas, donc la personne qui importe ce fichier doit en avoir une sur son propre compte, sinon le Portail d'administration lui affichera une liste vide.",
                    },
                },
                "languages": {
                    "default-not-offered": {
                        lead: "Langue par défaut non proposée",
                        text: "Langue par défaut non proposée — '{{chosen}}' ne fait pas partie de {{offered}}, donc les électeurs recevraient la première à la place.",
                    },
                    "detection-unknown": {
                        lead: "Détection de langue inconnue",
                        text: "Détection de langue inconnue — '{{policy}}' n'est pas une règle connue de la plateforme.",
                    },
                    "none": {
                        lead: "Aucune langue",
                        text: "Aucune langue — le bulletin se rabat sur l'anglais, ce qui est un filet de sécurité plutôt qu'un choix.",
                    },
                },
                "link": {
                    "area-missing": {
                        lead: "Lien de bulletin vers une zone manquante",
                        text: "Lien de bulletin vers une zone manquante — un scrutin est placé sur le bulletin d'une zone qui ne figure pas dans ce fichier.",
                    },
                    "contest-missing": {
                        lead: "Lien de bulletin vers un scrutin manquant",
                        text: "Lien de bulletin vers un scrutin manquant — le bulletin d'une zone liste un scrutin qui ne figure pas dans ce fichier.",
                    },
                },
                "logo": {
                    "file-and-link": {
                        lead: "Deux logos",
                        text: "Deux logos — ce plan contient à la fois un logo téléversé ('{{file}}') et un lien ('{{url}}'). C'est le fichier qui est livré ; le lien est ignoré.",
                    },
                    "file-missing": {
                        lead: "Fichier du logo manquant",
                        text: "Fichier du logo manquant — '{{file}}' est désigné comme logo et n'a pas été fourni. Placez le fichier à côté du classeur sous exactement ce nom.",
                    },
                    "no-bytes": {
                        lead: "Fichier du logo vide",
                        text: "Fichier du logo vide — '{{file}}' est désigné comme logo et ne contient aucun octet. Une entrée d'archive vide fait échouer l'importation plutôt que de perdre une image.",
                    },
                },
                "material": {
                    "empty-document": {
                        lead: "Document d'information vide",
                        text: "Document d'information vide — il serait importé comme un lien vers rien. Omettez complètement le document pour une ressource qui n'a pas de fichier.",
                    },
                    "file-missing": {
                        lead: "Fichier du document manquant",
                        text: "Fichier du document manquant — '{{file}}' est nommé ici et n'a pas été fourni. Placez le fichier à côté du classeur sous exactement ce nom.",
                    },
                    "file-unused": {
                        lead: "Fichier du document non utilisé",
                        text: "Fichier du document non utilisé — '{{file}}' a été fourni et aucune ligne ne le nomme, donc il serait téléversé et montré à personne.",
                    },
                    "no-identifier": {
                        lead: "Document sans identifiant",
                        text: "Document sans identifiant — l'id de son fichier en est dérivé, donc sans lui le fichier ne peut pas être associé à la ligne.",
                    },
                    "tab-off": {
                        lead: "Onglet des documents désactivé",
                        text: "Onglet des documents désactivé — {{count}} documents d'information figurent dans ce fichier et l'onglet qui les affiche est désactivé, donc les électeurs ne les verraient jamais.",
                    },
                    "wrong-event": {
                        lead: "Document d'un autre événement",
                        text: "Document d'un autre événement — ce document d'information appartient à un autre événement électoral.",
                    },
                },
                "messages": {
                    "weekly-no-time": {
                        lead: "Une répétition sans heure",
                        text: "Une répétition sans heure — un message est répété chaque semaine sans préciser à quelle heure, donc la personne qui l'envoie doit choisir une heure que personne n'a notée.",
                    },
                },
                "passwords": {
                    "column-already-there": {
                        lead: "Mots de passe fournis deux fois",
                        text: "Mots de passe fournis deux fois — le registre a déjà une colonne de mot de passe, donc les mots de passe générés seraient une seconde réponse à la même question. Supprimez la colonne, ou désactivez la génération.",
                    },
                    "no-characters": {
                        lead: "Mots de passe sans caractères",
                        text: "Mots de passe sans caractères — les mots de passe générés doivent pouvoir utiliser au moins un type de caractère.",
                    },
                    "no-seed": {
                        lead: "Mots de passe sans graine",
                        text: "Mots de passe sans graine — c'est la graine qui fait qu'une nouvelle génération produit les mêmes mots de passe plutôt que de nouveaux.",
                    },
                },
                "package": {
                    "companion-of-companion": {
                        lead: "Un test final avec un événement compagnon",
                        text: "Un test final avec un événement compagnon — {{external_id}} porte le nom d'un test final : il ne peut donc pas déclarer d'événement compagnon.",
                    },
                    "companion-duplicate-role": {
                        lead: "Compagnon déclaré deux fois",
                        text: "Compagnon déclaré deux fois — la configuration déclare plus d'un événement compagnon {{role}}.",
                    },
                    "companion-external-id": {
                        lead: "ID externe du compagnon incorrect",
                        text: "ID externe du compagnon incorrect — l'événement compagnon doit être {{expected}}, et la configuration indique {{actual}}.",
                    },
                    "ambiguous-signature-member": {
                        lead: "Fichier de signature ambigu",
                        text: "Fichier de signature ambigu — {{file}} doit porter le nom exact du fichier de signature et se trouver à la racine du paquet.",
                    },
                    "webauthn-not-enabled": {
                        lead: "Signatures par clé désactivées",
                        text: "Signatures par clé désactivées — Cet outil d'importation n'est pas configuré pour vérifier les clés de sécurité des responsables. Rien n'a été importé.",
                    },
                    "webauthn-refused": {
                        lead: "Signatures par clé refusées",
                        text: "Signatures par clé refusées — Les signatures ou les approbations n'ont pas pu être vérifiées : {{reason}}",
                    },
                    "content-mismatch": {
                        lead: "Le contenu du paquet ne correspond pas",
                        text: "Le contenu du paquet ne correspond pas — L'empreinte du contenu dans le manifeste ne correspond pas au contenu du paquet. Rien n'a été importé.",
                    },
                    "webauthn-not-next": {
                        lead: "Le paquet n'est pas la révision suivante",
                        text: "Le paquet n'est pas la révision suivante — Ce paquet ne fait pas suite à la dernière révision importée pour cette configuration.",
                    },
                    "already-imported": {
                        lead: "Déjà importée",
                        text: "Déjà importée — la révision {{revision}} de cette configuration a déjà été importée ; importez une révision plus récente.",
                    },
                    "approval-invalid": {
                        lead: "L'approbation ne compte pas",
                        text: "L'approbation ne compte pas — l'approbation de {{name}} n'a pas pu être vérifiée : {{reason}}",
                    },
                    "approval-repeated": {
                        lead: "Approuvé deux fois par la même personne",
                        text: "Approuvé deux fois par la même personne — {{name}} a approuvé plus d'une fois, et ne compte qu'une fois.",
                    },
                    "approver-key-usage": {
                        lead: "L'approbateur ne peut pas signer",
                        text: "L'approbateur ne peut pas signer — le certificat d'un approbateur n'est pas fait pour signer.",
                    },
                    "bad-signature": {
                        lead: "La signature ne correspond pas",
                        text: "La signature ne correspond pas — la signature du paquet ne se vérifie pas, donc il a été modifié après la signature ou signé par une autre clé : {{reason}}",
                    },
                    "content-digest": {
                        lead: "L'empreinte du contenu ne correspond pas",
                        text: "L'empreinte du contenu ne correspond pas — le manifeste indique {{expected}} et son contenu donne {{actual}}.",
                    },
                    "duplicate-member": {
                        lead: "Nom de fichier utilisé deux fois",
                        text: "Nom de fichier utilisé deux fois — '{{file}}' apparaît deux fois dans {{archive}}, donc deux lecteurs pourraient prendre des fichiers différents.",
                    },
                    "file-changed": {
                        lead: "Modifié après la signature",
                        text: "Modifié après la signature — {{file}} a le SHA-256 {{actual}}, et le manifeste indique {{expected}}. Rien dans le paquet n'a été lu.",
                    },
                    "file-extra": {
                        lead: "Fichier absent du manifeste",
                        text: "Fichier absent du manifeste — {{file}} est dans le paquet mais n'a pas été signé. Rien dans le paquet n'a été lu.",
                    },
                    "file-missing": {
                        lead: "Fichier signé manquant",
                        text: "Fichier signé manquant — {{file}} est dans le manifeste et pas dans le paquet. Rien dans le paquet n'a été lu.",
                    },
                    "invalid-time": {
                        lead: "Pas une date et heure",
                        text: "Pas une date et heure — '{{value}}' dans le manifeste n'est pas une date et heure.",
                    },
                    "member-too-large": {
                        lead: "Fichier trop volumineux",
                        text: "Fichier trop volumineux — '{{file}}' dans {{archive}} occupe, une fois décompressé, plus que les {{limit}} octets permis pour un fichier.",
                    },
                    "nested-too-deep": {
                        lead: "Trop de zips imbriqués",
                        text: "Trop de zips imbriqués — '{{file}}' se trouve dans plus de zips que les {{limit}} dans lesquels un fichier peut être imbriqué.",
                    },
                    "no-importable": {
                        lead: "Rien à importer",
                        text: "Rien à importer — le paquet ne contient pas official_election_setup.zip, l'archive que lit l'importateur.",
                    },
                    "report-template-changed": {
                        lead: "Modèle de rapport modifié",
                        text: "Modèle de rapport modifié — le modèle du rapport {{report}} n'est pas celui qui a été approuvé : son empreinte est {{actual}}, et la configuration signée indique {{expected}}.",
                    },
                    "report-template-missing": {
                        lead: "Modèle de rapport manquant",
                        text: "Modèle de rapport manquant — le rapport {{report}} est produit avec le modèle '{{template}}', qui n'est pas dans la configuration, donc sa conception ne peut pas être signée.",
                    },
                    "report-unreadable": {
                        lead: "Rapport impossible à signer",
                        text: "Rapport impossible à signer — {{message}}",
                    },
                    "revoked-approver": {
                        lead: "Certificat d'approbateur révoqué",
                        text: "Certificat d'approbateur révoqué — le certificat d'un approbateur a été révoqué, donc l'approbation ne compte pas.",
                    },
                    "revoked-signer": {
                        lead: "Clé de signature révoquée",
                        text: "Clé de signature révoquée — la clé qui a signé ce paquet a été révoquée, et ses paquets sont refusés.",
                    },
                    "rollback": {
                        lead: "Pas une révision plus récente",
                        text: "Pas une révision plus récente — la révision {{revision}} n'est pas plus récente que la révision {{last}}, la dernière importée.",
                    },
                    "signed-in-the-future": {
                        lead: "Signé dans le futur",
                        text: "Signé dans le futur — le paquet indique {{at}} comme moment de la signature, et il est maintenant {{now}}.",
                    },
                    "signer-key-usage": {
                        lead: "La clé de signature ne peut pas signer",
                        text: "La clé de signature ne peut pas signer — le certificat de la clé qui a signé ce paquet n'est pas fait pour signer.",
                    },
                    "too-few-approvals": {
                        lead: "Trop peu d'approbations",
                        text: "Trop peu d'approbations — {{count}} approbations valides de personnes différentes, et il en faut {{required}}.",
                    },
                    "too-large": {
                        lead: "Paquet trop volumineux",
                        text: "Paquet trop volumineux — une fois décompressé, il occupe plus que les {{limit}} octets permis pour un paquet : '{{file}}' dans {{archive}} les dépasse.",
                    },
                    "too-many-members": {
                        lead: "Trop de fichiers",
                        text: "Trop de fichiers — {{archive}} contient plus de fichiers que les {{limit}} qu'un paquet peut contenir.",
                    },
                    "unhashable-content": {
                        lead: "Contenu impossible à hacher",
                        text: "Contenu impossible à hacher — le contenu de la configuration n'a pas pu être écrit pour être haché : {{reason}}",
                    },
                    "unknown-format": {
                        lead: "Format de manifeste inconnu",
                        text: "Format de manifeste inconnu — le manifeste est au format '{{format}}', que cette version ne sait pas lire.",
                    },
                    "unreadable-chain": {
                        lead: "Certificats du signataire illisibles",
                        text: "Certificats du signataire illisibles — la chaîne de certificats du paquet n'a pas pu être lue : {{reason}}",
                    },
                    "unreadable-manifest": {
                        lead: "Manifeste illisible",
                        text: "Manifeste illisible — le manifeste du paquet n'a pas pu être lu : {{reason}}",
                    },
                    "unreadable-revocation-list": {
                        lead: "Liste de révocation illisible",
                        text: "Liste de révocation illisible — une liste de révocation n'a pas pu être lue, donc elle ne peut pas être appliquée : {{reason}}",
                    },
                    "unreadable-trust": {
                        lead: "Certificats de confiance illisibles",
                        text: "Certificats de confiance illisibles — le paramètre {{setting}} n'a pas pu être lu : {{reason}}",
                    },
                    "unreadable-zip": {
                        lead: "Archive illisible",
                        text: "Archive illisible — {{archive}} n'a pas pu être lu comme un zip : {{reason}}",
                    },
                    "unsigned": {
                        lead: "Paquet non signé",
                        text: "Paquet non signé — il n'a pas de {{missing}}, et cette installation n'importe que des paquets signés.",
                    },
                    "untrusted-approver": {
                        lead: "Approbateur non fiable",
                        text: "Approbateur non fiable — le certificat d'un approbateur n'est pas de confiance : {{reason}}",
                    },
                    "untrusted-signer": {
                        lead: "Signataire non fiable",
                        text: "Signataire non fiable — la clé qui a signé ce paquet n'est pas une clé à laquelle cette installation fait confiance : {{reason}}",
                    },
                    "unwritable-manifest": {
                        lead: "Manifeste impossible à écrire",
                        text: "Manifeste impossible à écrire — le manifeste n'a pas pu être écrit : {{reason}}",
                    },
                    "needs-clock": {
                        lead: "Aucune heure de confiance",
                        text: "Aucune heure de confiance — cette vérification a besoin de l'horloge de la plateforme, et aucune n'a été fournie.",
                    },
                    "no-signing-policy": {
                        lead: "Aucune politique de signature",
                        text: "Aucune politique de signature — les paquets au format 2 ont besoin de la politique de signature installée du tenant, et ce tenant n'en a pas.",
                    },
                    "mixed-format": {
                        lead: "Format de paquet mélangé",
                        text: "Format de paquet mélangé — le format du manifeste et ses informations de signature ne concordent pas : un manifeste au format 2 indique pour qui il est signé, un manifeste au format 1 non.",
                    },
                    "wrong-tenant": {
                        lead: "Paquet d'un autre tenant",
                        text: "Paquet d'un autre tenant — le paquet a été approuvé et signé pour un autre tenant.",
                    },
                    "policy-changed": {
                        lead: "La politique de signature a changé",
                        text: "La politique de signature a changé — le paquet a été approuvé et signé selon une politique de signature qui n'est pas celle, actuelle, de ce tenant.",
                    },
                    "final-signer-role": {
                        lead: "Rôle de signature finale incorrect",
                        text: "Rôle de signature finale incorrect — le rôle de la signature finale doit être final-signer.",
                    },
                    "final-signer-not-enrolled": {
                        lead: "Signataire final non inscrit",
                        text: "Signataire final non inscrit — la clé qui a fait la signature finale n'est pas inscrite pour ce tenant.",
                    },
                    "final-signer-id-mismatch": {
                        lead: "Mauvais signataire final désigné",
                        text: "Mauvais signataire final désigné — le paquet désigne un signataire final, et sa clé appartient à un autre.",
                    },
                    "final-signer-approved": {
                        lead: "Le signataire final a aussi approuvé",
                        text: "Le signataire final a aussi approuvé — le signataire final a aussi approuvé ce paquet, et ce tenant les garde séparés.",
                    },
                    "approval-algorithm": {
                        lead: "Algorithme d'approbation refusé",
                        text: "Algorithme d'approbation refusé — le format 2 n'accepte que les approbations faites avec RSA-PSS ou ECDSA P-256.",
                    },
                    "approval-role-label": {
                        lead: "Le rôle d'approbation n'est pas approver",
                        text: "Le rôle d'approbation n'est pas approver — toute approbation au format 2 doit porter le rôle approver.",
                    },
                    "approver-id-mismatch": {
                        lead: "Clé d'approbateur non inscrite",
                        text: "Clé d'approbateur non inscrite — la clé d'une approbation n'est pas inscrite pour le signataire qu'elle désigne, ou pour ce tenant.",
                    },
                    "approver-role": {
                        lead: "Le signataire ne peut pas approuver",
                        text: "Le signataire ne peut pas approuver — une approbation vient de quelqu'un qui n'est pas inscrit comme approbateur.",
                    },
                    "duplicate-signer": {
                        lead: "La même personne a approuvé deux fois",
                        text: "La même personne a approuvé deux fois — une personne inscrite a approuvé plus d'une fois, avec des certificats différents ; chaque personne approuve une fois.",
                    },
                    "downgrade-refused": {
                        lead: "Paquet au format 1 refusé",
                        text: "Paquet au format 1 refusé — ce tenant n'importe que des paquets au format 2.",
                    },
                    "companion-display-name": {
                        lead: "Suffixe de nom incorrect",
                        text: "Suffixe de nom incorrect — le nom d'un événement ERT se termine par ERT, et celui d'un test final n'a pas de suffixe.",
                    },
                    "companion-census-missing": {
                        lead: "L'événement ERT n'a pas de liste",
                        text: "L'événement ERT n'a pas de liste — l'événement ERT a besoin de sa propre liste électorale synthétique dans le paquet ; il n'est jamais importé avec les électeurs officiels.",
                    },
                    "companion-census-unexpected": {
                        lead: "Le test final nomme une liste",
                        text: "Le test final nomme une liste — un événement de test final utilise la liste officielle, il ne peut donc pas en nommer une propre.",
                    },
                    "companion-census-member": {
                        lead: "Chemin de la liste ERT invalide",
                        text: "Chemin de la liste ERT invalide — la liste ERT doit être un chemin relatif vers un fichier du paquet.",
                    },
                    "companion-census-digest": {
                        lead: "Empreinte de la liste ERT invalide",
                        text: "Empreinte de la liste ERT invalide — l'empreinte de la liste ERT doit compter 64 chiffres hexadécimaux en minuscules.",
                    },
                    "companion-census-digest-mismatch": {
                        lead: "L'empreinte de la liste ERT diffère",
                        text: "L'empreinte de la liste ERT diffère — la liste ERT du paquet a une autre empreinte que celle signée pour l'événement ERT.",
                    },
                    "companion-census-absent": {
                        lead: "Liste ERT absente du paquet",
                        text: "Liste ERT absente du paquet — la liste de l'événement ERT n'est pas un fichier signé du paquet.",
                    },
                    "companion-census-ambiguous": {
                        lead: "Liste ERT nommée deux fois",
                        text: "Liste ERT nommée deux fois — la liste de l'événement ERT correspond à plus d'un fichier signé du paquet.",
                    },
                },
                "ert": {
                    "roster-missing": {
                        lead: "Aucun électeur ERT synthétique",
                        text: "Aucun électeur ERT synthétique — l'événement ERT a besoin de ses électeurs de test : des lignes Voters avec ert = TRUE, area_name et authorized-election-ids. Les vrais électeurs ne sont jamais sa liste.",
                    },
                    "roster-without-event": {
                        lead: "Électeurs ERT sans événement ERT",
                        text: "Électeurs ERT sans événement ERT — le plan contient des électeurs ERT synthétiques mais ne déclare aucun événement ERT ; ils sont refusés plutôt qu'importés avec l'événement officiel.",
                    },
                },
                "plan": {
                    "not-a-plan": {
                        lead: "Pas un plan électoral",
                        text: "Pas un plan électoral — le fichier n'a pas pu être lu comme tel : {{error}}",
                    },
                    "saved-by-newer-version": {
                        lead: "Enregistré par une version plus récente",
                        text: "Enregistré par une version plus récente — {{saved}} contre {{supported}}. L'ouvrir ici supprimerait silencieusement tout ce que cette version a ajouté.",
                    },
                    "unreadable": {
                        lead: "Plan illisible",
                        text: "Plan illisible — {{error}}",
                    },
                },
                "project-tasks": {
                    "bad-kind": {
                        lead: "Type de tâche inconnu",
                        text: "Type de tâche inconnu — le type est task ou milestone.",
                    },
                    "member-invalid": {
                        lead: "Fichier des tâches de projet refusé",
                        text: "Fichier des tâches de projet refusé — les tâches de projet du paquet n'ont pas passé leurs vérifications : {{message}}",
                    },
                    "required-column": {
                        lead: "Colonne de tâches absente ou répétée",
                        text: "Colonne de tâches absente ou répétée — l'onglet ProjectTasks exige chacune des colonnes id, kind, title, start, end exactement une fois.",
                    },
                    "text-required": {
                        lead: "Valeur de tâche non textuelle",
                        text: "Valeur de tâche non textuelle — les cellules de ProjectTasks doivent être du texte. Écrivez les dates sous forme d'horodatages ISO 8601 avec décalage, par exemple 2027-03-01T09:00:00+01:00, pour que le tableur ne les convertisse pas en dates.",
                    },
                    "too-many": {
                        lead: "Trop de tâches de projet",
                        text: "Trop de tâches de projet — {{message}}. Répartissez le travail en moins de tâches.",
                    },
                    "unheaded-data": {
                        lead: "Données de tâche sans en-tête",
                        text: "Données de tâche sans en-tête — {{message}}. Donnez un en-tête à cette colonne ou videz-la.",
                    },
                    "unknown-column": {
                        lead: "Colonne ProjectTasks inconnue",
                        text: "Colonne ProjectTasks inconnue — l'onglet ProjectTasks n'a que les colonnes id, kind, title, start, end. Renommez-la ou supprimez-la.",
                    },
                    "unreadable": {
                        lead: "Tâches de projet illisibles",
                        text: "Tâches de projet illisibles — {{message}}",
                    },
                },
                "reports": {
                    "duplicate": {
                        lead: "Rapport configuré deux fois",
                        text: "Rapport configuré deux fois — le rapport {{report}} est configuré plus d'une fois pour la même élection.",
                    },
                    "no-copies": {
                        lead: "Aucun exemplaire",
                        text: "Aucun exemplaire — le rapport {{report}} est configuré pour n'imprimer aucun exemplaire. Indiquez-en au moins un.",
                    },
                    "template-type-mismatch": {
                        lead: "Modèle d'un autre type",
                        text: "Modèle d'un autre type — le rapport {{report}} utilise le modèle '{{template}}', qui est un modèle de type {{template_type}}.",
                    },
                    "unknown-election": {
                        lead: "Élection inconnue",
                        text: "Élection inconnue — le rapport {{report}} porte sur l'élection '{{election}}', que ce plan ne contient pas.",
                    },
                    "unknown-template": {
                        lead: "Modèle inconnu",
                        text: "Modèle inconnu — le rapport {{report}} utilise le modèle '{{template}}', que la feuille Templates du classeur ne contient pas.",
                    },
                    "unsupported-format": {
                        lead: "Format non disponible",
                        text: "Format non disponible — le rapport {{report}} ne peut pas être généré au format {{format}}.",
                    },
                },
                "schedule": {
                    "closes-before-opens": {
                        lead: "Ferme avant d'ouvrir",
                        text: "Ferme avant d'ouvrir — le vote ne serait jamais ouvert.",
                    },
                    "crosses-daylight-saving": {
                        lead: "Traverse un changement d'heure",
                        text: "Traverse un changement d'heure — la période dure une heure de plus ou de moins que ne le laissent penser les horaires.",
                    },
                    "key-ceremony-not-first": {
                        lead: "Cérémonie des clés trop tardive",
                        text: "Cérémonie des clés trop tardive — la clé de l'élection doit exister avant qu'un vote puisse être chiffré avec elle.",
                    },
                    "tally-ceremony-too-early": {
                        lead: "Cérémonie de dépouillement trop tôt",
                        text: "Cérémonie de dépouillement trop tôt — elle compterait des votes qui n'ont pas encore été exprimés.",
                    },
                    "window-incomplete": {
                        lead: "Période de vote incomplète",
                        text: "Période de vote incomplète — la période devra être ouverte ou fermée manuellement dans le Portail d'administration.",
                    },
                },
                "scanovate": {
                    "credentials-included": {
                        lead: "Fichiers contenant des identifiants",
                        text: "Fichiers contenant des identifiants — le classeur et les fichiers de plan/importation dérivés contiennent les identifiants fournis dans le realm, y compris le véritable secret Scanovate. Gardez ces fichiers privés et chiffrés lors du stockage et du transfert ; partagez-les uniquement avec les administrateurs autorisés à configurer ce service.",
                    },
                },
                "signing": {
                    "duplicate-action": {
                        lead: "Deux règles pour une action",
                        text: "Deux règles pour une action — '{{action}}' a plus d'une règle de signature. N'en gardez qu'une.",
                    },
                    "signatures-out-of-range": {
                        lead: "Signatures hors limites",
                        text: "Signatures hors limites — la règle de '{{action}}' doit demander entre {{min}} et {{max}} signatures.",
                    },
                    "expiry-out-of-range": {
                        lead: "Expiration hors limites",
                        text: "Expiration hors limites — une demande '{{action}}' doit expirer après 1 à 525 600 minutes (un an), ou jamais.",
                    },
                    "export-unreadable": {
                        lead: "Réglages de signature illisibles",
                        text: "Réglages de signature illisibles — les règles de signature ou les contrôles de certificats de l'export sont illisibles, et l'import les refuserait.",
                    },
                    "unknown-column": {
                        lead: "Colonne de signature inconnue",
                        text: "Colonne de signature inconnue — une feuille de signatures a une colonne qu'elle ne définit pas. Renommez-la ou supprimez-la, pour qu'aucun réglage ne revienne en silence à sa valeur par défaut.",
                    },
                    "checks-not-one-row": {
                        lead: "Contrôles sur plus d'une ligne",
                        text: "Contrôles sur plus d'une ligne — la feuille SigningChecks doit contenir exactement une ligne.",
                    },
                    "matrix-unreadable": {
                        lead: "Matrice d'approbation illisible",
                        text: "Matrice d'approbation illisible — la cellule ApprovalMatrix n'est pas un JSON valide.",
                    },
                    "matrix-not-one-cell": {
                        lead: "Matrice hors d'une cellule unique",
                        text: "Matrice hors d'une cellule unique — la feuille ApprovalMatrix doit contenir une ligne avec une cellule matrix.",
                    },
                    "not-a-number": {
                        lead: "Pas un nombre entier",
                        text: "Pas un nombre entier — un réglage de signature qui compte des signatures, des minutes ou des révisions doit être un nombre entier.",
                    },
                    "row-unreadable": {
                        lead: "Ligne de signature illisible",
                        text: "Ligne de signature illisible — une ligne de signatures contient une valeur que la plateforme n'accepte pas, comme une action inconnue.",
                    },
                    "trust-not-carried": {
                        lead: "Confiance de certificats non conservée",
                        text: "Confiance de certificats non conservée — l'archive ouverte contenait '{{member}}', que l'Architect ne conserve pas. Les signatures qui en dépendent peuvent échouer jusqu'à sa restauration par la configuration de certificats autorisée de la plateforme.",
                    },
                    "manual-verification-profile-conflict": {
                        lead: "Profil de signature en conflit",
                        text: "Profil de signature en conflit — ce profil remplacerait « {{action}} ». La règle n’a pas été modifiée. Ouvrez le plan sans le profil en conflit pour continuer à le modifier.",
                    },
                    "manual-verification-receiver-required": {
                        lead: "Un récepteur compatible est requis",
                        text: "Un récepteur compatible est requis — ce récepteur ne peut pas appliquer « {{action}} ». La règle reste dans le classeur et le plan. Pour générer une livraison, utilisez un Architect et un récepteur qui prennent en charge la signature de la vérification manuelle.",
                    },
                },
                "threshold": {
                    "above-trustees": {
                        lead: "Seuil trop élevé",
                        text: "Seuil trop élevé — {{threshold}} dépositaires sur {{trustees}} sont requis, ce qui est impossible à atteindre. La clé serait générée et le résultat ne pourrait jamais être déchiffré.",
                    },
                    "one": {
                        lead: "Seuil de un",
                        text: "Seuil de un — n'importe quel dépositaire peut ouvrir le dépouillement seul, quoi qu'en dise la liste — la même garantie qu'avec un seul dépositaire, et aucune contre cette personne.",
                    },
                    "zero": {
                        lead: "Seuil de zéro",
                        text: "Seuil de zéro — le dépouillement pourrait être ouvert sans personne.",
                    },
                },
                "trustee": {
                    "email-malformed": {
                        lead: "Adresse e-mail invalide",
                        text: "Adresse e-mail invalide — '{{email}}' ne ressemble pas à une adresse e-mail.",
                    },
                    "no-email": {
                        lead: "Dépositaire sans adresse",
                        text: "Dépositaire sans adresse — c'est ainsi qu'il est invité à la cérémonie des clés.",
                    },
                    "no-name": {
                        lead: "Dépositaire sans nom",
                        text: "Dépositaire sans nom — l'importateur associe les membres de la cérémonie des clés par nom aux dépositaires déjà configurés dans le tenant, et un nom vide devient silencieusement un membre qui n'existe pas.",
                    },
                },
                "trustees": {
                    "none": {
                        lead: "Aucun dépositaire",
                        text: "Aucun dépositaire — une clé d'élection doit être détenue par au moins deux personnes. Avec une seule, cette personne peut déchiffrer chaque bulletin seule, alors que le chiffrement est justement là pour l'empêcher.",
                    },
                    "only-one": {
                        lead: "Un seul dépositaire",
                        text: "Un seul dépositaire — une clé d'élection doit être détenue par au moins deux personnes. Avec une seule, cette personne peut déchiffrer chaque bulletin seule, alors que le chiffrement est justement là pour l'empêcher.",
                    },
                },
                "voter": {
                    "area-unknown": {
                        lead: "Zone de l'électeur inconnue",
                        text: "Zone de l'électeur inconnue — rien ne s'appelle '{{area}}'. Les électeurs sont associés à leur zone par nom, donc cet électeur ne recevrait aucun bulletin. Copiez le nom depuis la zone plutôt que de le retaper.",
                    },
                    "duplicate-username": {
                        lead: "Nom d'utilisateur utilisé deux fois",
                        text: "Nom d'utilisateur utilisé deux fois — '{{username}}' figure aussi à la ligne {{first}}. Deux électeurs partageant un nom d'utilisateur deviennent un seul compte, et celui-ci remplacerait l'autre sans le signaler.",
                    },
                    "no-area": {
                        lead: "Électeur sans zone",
                        text: "Électeur sans zone — la zone détermine quel bulletin reçoit un électeur, et la génération refuse une ligne du registre qui n'en a pas.",
                    },
                    "no-username": {
                        lead: "Électeur sans nom d'utilisateur",
                        text: "Électeur sans nom d'utilisateur — c'est l'identifiant de connexion et ce dont son compte est dérivé.",
                    },
                },
                "voters": {
                    "duplicate-column": {
                        lead: "Colonne fournie deux fois",
                        text: "Colonne fournie deux fois — deux colonnes définissent toutes deux '{{column}}'. N'en gardez qu'une.",
                    },
                    "unreadable-row": {
                        lead: "Ligne illisible",
                        text: "Ligne illisible — la ligne {{row}} n'a pas pu être lue : {{reason}}",
                    },
                    "vote-weight-misspelled": {
                        lead: "Colonne du poids du vote mal orthographiée",
                        text: "Colonne du poids du vote mal orthographiée — '{{column}}' n'est pas reconnue. La colonne s'écrit exactement '{{expected}}', sinon chaque électeur serait compté avec un poids de 1.",
                    },
                    "vote-weight-not-a-number": {
                        lead: "Le poids du vote n'est pas un nombre",
                        text: "Le poids du vote n'est pas un nombre — '{{value}}' à la ligne {{row}} doit être un nombre entier entre 1 et {{max}}.",
                    },
                    "vote-weight-out-of-range": {
                        lead: "Poids du vote hors limites",
                        text: "Poids du vote hors limites — {{value}} à la ligne {{row}} doit être compris entre {{min}} et {{max}}.",
                    },
                },
                "configuration-signing": {
                    "invalid-stored-policy": {
                        lead: "Politique de signature illisible",
                        text: "Politique de signature illisible — la politique de signature enregistrée de ce tenant n'est pas valide : rien n'est importé tant qu'un administrateur n'en enregistre pas une valide.",
                    },
                    "no-package-roots": {
                        lead: "Aucune racine de signature de paquets",
                        text: "Aucune racine de signature de paquets — les signatures sont exigées, mais aucune autorité de certification n'est définie pour la clé de signature de l'organisation.",
                    },
                    "no-staff-roots": {
                        lead: "Aucune racine d'approbateurs",
                        text: "Aucune racine d'approbateurs — les approbations sont exigées, mais aucune autorité de certification n'est définie pour les certificats des approbateurs.",
                    },
                    "too-many-approvals": {
                        lead: "Trop d'approbations exigées",
                        text: "Trop d'approbations exigées — un tenant peut exiger au plus 16 approbations.",
                    },
                    "no-approvals": {
                        lead: "Aucune approbation exigée",
                        text: "Aucune approbation exigée — les signatures sont exigées, mais aucune approbation : un paquet n'a besoin que de la signature finale.",
                    },
                    "not-only-certificates": {
                        lead: "Pas uniquement des certificats",
                        text: "Pas uniquement des certificats — les racines de confiance ne peuvent contenir que des certificats PEM ; tout le reste, une clé privée avant tout, est refusé.",
                    },
                    "not-a-ca": {
                        lead: "La racine n'est pas une autorité",
                        text: "La racine n'est pas une autorité — une racine de confiance doit être une autorité de certification.",
                    },
                    "root-expired": {
                        lead: "Certificat racine expiré",
                        text: "Certificat racine expiré — une racine de confiance a expiré et ne peut plus garantir aucune signature.",
                    },
                    "root-not-yet-valid": {
                        lead: "Racine pas encore valide",
                        text: "Racine pas encore valide — la validité d'une racine de confiance n'a pas encore commencé.",
                    },
                },
                "signing-policy": {
                    "unreadable": {
                        lead: "Fichier de politique illisible",
                        text: "Fichier de politique illisible — le fichier de politique de signature ne peut pas être lu comme la politique de signature d'un tenant.",
                    },
                    "no-tenant": {
                        lead: "Politique sans tenant",
                        text: "Politique sans tenant — le fichier de politique de signature doit indiquer son tenant.",
                    },
                    "not-v2": {
                        lead: "La politique n'est pas au format 2",
                        text: "La politique n'est pas au format 2 — cette page a besoin d'une politique de signature qui exige des paquets au format 2.",
                    },
                },
                "request": {
                    "unreadable": {
                        lead: "Demande d'approbation illisible",
                        text: "Demande d'approbation illisible — le fichier de demande d'approbation ne peut pas être lu.",
                    },
                    "unreadable-approvals": {
                        lead: "Approbations illisibles",
                        text: "Approbations illisibles — un ou plusieurs fichiers d'approbation ne peuvent pas être lus.",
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
            offset: "UTC{{sign}}{{hours}}:{{minutes}}",
            option: "({{offset}}) {{city}}",
            optionPrimary: "{{option}} · principal",
            optionDetail: "{{countries}} · {{name}}",
            dateTimeZone: "{{dateTime}} {{zone}}",
            myTime: "{{dateTime}} {{zone}} · mon heure",
            placeTime: "{{dateTime}} {{zone}} · {{place}}",
            voterDateTimeZone: "{{dateTime}} {{zoneName}}",
            onThisDevice: "Sur cet appareil : {{dateTime}}",
            gap: "{{dateTime}} n'existe pas à {{city}}, car on avance l'heure. L'action aura lieu à l'heure affichée.",
            overlap: "{{dateTime}} a lieu deux fois à {{city}}. La première est utilisée.",
        },
    },
}

export default frenchTranslation
