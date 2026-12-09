// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import englishTranslation, {TranslationType} from "./en"

const frenchTranslation: TranslationType = {
    translations: {
        ballotPrivacy: {
            title: "Journal de l'urne",
            subtitle:
                "Tous les bulletins déposés dans cette élection, listés sous un pseudonyme au lieu du nom de l'électeur.",
            private: "Les électeurs n'apparaissent que sous un pseudonyme",
            signed: "Signé par l'autorité électorale et l'urne",
            device: "Vérifié sur votre appareil",
            own: "Votre bulletin est dans l'urne",
            listedAs: "Listé sous",
            check: "Vérifier mon bulletin",
            copy: "Copier l'identifiant du bulletin",
            ballotIdHelp: "À propos de votre identifiant de bulletin",
            castTime: "Déposé le {{time}}",
            timesIn: "Fuseau horaire : {{zone}}",
            signedEntries: "Entrées signées du journal ({{count}})",
            noMatchHelp:
                "Vérifiez qu'il n'y a pas de faute de frappe. Les codes utilisent les chiffres de 0 à 9 et des lettres majuscules, sans I, L, O ni U.",
            helpSections: {
                pseudonyms: {
                    title: "Pseudonymes",
                    text: "Chaque électeur est listé sous un pseudonyme, un code comme 7QKM-2HXD. Le journal ne dit jamais qui est l'électeur.",
                },
                signatures: {
                    title: "Signatures",
                    text: "L'autorité électorale signe la clé d'électeur qu'utilise chaque pseudonyme. L'urne signe chaque bulletin qu'elle reçoit et chaque dépôt.",
                },
                checks: {
                    title: "Vérifications sur votre appareil",
                    text: "Ouvrez un bulletin pour vérifier ses signatures dans ce navigateur. Tout le monde peut télécharger ses entrées signées et les vérifier à nouveau.",
                },
            },
            copied: "Identifiant du bulletin copié",
            copyFailed:
                "Impossible de copier l'identifiant du bulletin. Sélectionnez le code pour le copier.",
            search: "Rechercher un identifiant de bulletin ou un pseudonyme",
            placeholder: "Identifiant de bulletin ou pseudonyme",
            clear: "Effacer la recherche",
            ballots_one: "{{count}} bulletin",
            ballots_other: "{{count}} bulletins",
            matches: "{{count}} bulletins sur {{total}} correspondent",
            capped: "Plus de {{count}} bulletins sur {{total}} correspondent ; saisissez davantage de caractères du code",
            ballotId: "Identifiant du bulletin",
            pseudonym: "Pseudonyme",
            castAt: "Dépôt",
            channel: "Canal",
            yours: "Le vôtre",
            channels: {
                online: "En ligne",
                kiosk: "Borne",
                telephone: "Téléphone",
            },
            previous: "Précédent",
            next: "Suivant",
            rows: "Lignes par page",
            noMatch: "Aucun identifiant de bulletin ni pseudonyme ne commence par {{prefix}}",
            noBallots: "Aucun bulletin n'a encore été déposé.",
            invalidPrefix:
                "Les codes utilisent les chiffres de 0 à 9 et des lettres majuscules, sans I, L, O ni U. Saisissez jusqu'à huit caractères.",
            loadError: "Le journal de l'urne n'a pas pu être chargé. Veuillez réessayer.",
            retry: "Réessayer",
            help: "À propos du journal de l'urne",
            helpText:
                "Chaque électeur est listé sous un pseudonyme, un code comme 7QKM-2HXD. Le journal ne dit jamais qui est l'électeur. L'autorité électorale signe la clé d'électeur qu'utilise chaque pseudonyme. Ouvrez un bulletin pour vérifier ses signatures dans ce navigateur.",
            detailTitle: "Bulletin {{ballotId}}",
            checking: "Vérification des signatures…",
            passed: "Les quatre vérifications ont réussi",
            verified: "Vérifié sur cet appareil avec les clés publiées.",
            failed: "Une vérification a échoué",
            failedHelp: "Ne vous fiez pas à cette entrée.",
            pending: "En cours d'ajout au journal",
            pendingHelp:
                "Les entrées signées peuvent apparaître après le dépôt d'un bulletin. Vérifiez à nouveau plus tard.",
            proofError:
                "Les entrées signées ou les clés publiées n'ont pas pu être chargées. Réessayez.",
            checkLabels: {
                binding: "Clé d'électeur enregistrée",
                received: "Bulletin reçu",
                ballotId: "Identifiant du bulletin",
                cast: "Bulletin déposé",
            },
            checkDescriptions: {
                binding:
                    "L'autorité électorale a signé la clé d'électeur qu'utilise ce pseudonyme.",
                received: "L'urne a reçu un bulletin signé avec cette clé d'électeur.",
                ballotId: "L'identifiant du bulletin est calculé à partir de ce bulletin signé.",
                cast: "La même clé a déposé le bulletin, et l'urne a confirmé le dépôt.",
            },
            states: {
                passed: "Réussie",
                failed: "Ne correspond pas.",
                pending: "Pas encore dans le journal.",
            },
            neverPublished:
                "Jamais publiés : le nom, l'identifiant de connexion, l'adresse IP, le pays ou l'appareil de l'électeur.",
            download: "Télécharger les entrées signées du journal",
            downloadAction: "Télécharger",
            close: "Fermer",
            systemKey: "Clé du journal de l'événement électoral",
            boxKey: "Clé de l'urne",
            userLogs:
                "Les entrées propres à un électeur : connexions et messages. Ses bulletins figurent dans le journal sous un pseudonyme et n'apparaissent donc jamais ici ; seule une levée de pseudonyme journalisée relie les deux.",
            ballotSection: "Bulletin et pseudonyme",
            resolution: "Levée du pseudonyme",
            resolutionHelp:
                "La réponse n'a été transmise qu'à la personne qui l'a demandée. L'électeur n'est jamais nommé dans ce journal.",
            reason: "Motif indiqué",
            // Admin portal strings; the voting portal never renders them.
            settings: englishTranslation.translations.ballotPrivacy.settings,
            forensic: englishTranslation.translations.ballotPrivacy.forensic,
        },
        startup: {
            error: "Le portail de vote n’a pas pu démarrer. Veuillez réessayer.",
            retry: "Réessayer",
        },
        contactChannel: {
            change: "Mode de contact",
            updated: "Votre contact a été modifié. Les codes et les avis y sont désormais envoyés.",
            cancelled: "Votre contact n’a pas été modifié.",
            failed: "Nous n’avons pas pu modifier la façon dont nous vous contactons. Réessayez plus tard ou contactez l’assistance.",
            close: "Fermer",
        },
        common: {
            goBack: "Retour",
            showMore: "Afficher plus",
            showLess: "Afficher moins",
        },
        audioInstructions: {
            screens: {
                "election-chooser":
                    "Cette page présente les élections auxquelles vous pouvez voter. Utilisez la touche Tabulation pour passer d'une élection à la suivante. Chaque élection a un bouton pour commencer à voter. Appuyez sur Entrée sur ce bouton pour ouvrir son bulletin.",
                "start":
                    "Cette page explique comment voter. Vous choisissez d'abord vos options, puis vous les vérifiez, et enfin vous déposez votre bulletin. Utilisez la touche Tabulation pour atteindre le bouton qui lance le vote et appuyez sur Entrée. Si une déclaration est affichée, cochez d'abord sa case avec la barre d'espace.",
                "ballot":
                    "Voici votre bulletin. Chaque question est un groupe d'options, et la question indique combien vous pouvez en choisir. Utilisez la touche Tabulation pour passer d'une option à l'autre et la barre d'espace pour en cocher ou décocher une. Quand vous avez terminé, allez au bouton pour continuer, à la fin de la page, et appuyez sur Entrée pour vérifier vos choix. Il y a aussi un bouton pour effacer tous vos choix. Rien n'est déposé tant que vous n'avez pas confirmé sur la page de vérification.",
                "review":
                    "Cette page montre les choix que vous avez faits. Vérifiez-les attentivement. Pour modifier quelque chose, utilisez le bouton pour modifier votre bulletin. Pour voter, allez au bouton pour déposer votre bulletin et appuyez sur Entrée. L'identifiant de votre bulletin se trouve en haut de la page. Vous pouvez le copier pour retrouver votre bulletin plus tard.",
                "confirmation":
                    "Votre vote a été déposé. Cette page affiche l'identifiant de votre bulletin, qui vous permet de vérifier qu'il a été enregistré. Vous pouvez le copier ou imprimer cette page. Quand vous avez terminé, utilisez le bouton à la fin de la page pour terminer.",
                "audit":
                    "Cette page vous permet d'auditer votre bulletin au lieu de le déposer. Elle affiche les informations que vous pouvez contrôler avec le vérificateur de bulletins. Un bulletin audité n'est pas déposé : revenez ensuite à votre bulletin pour voter.",
                "ballot-locator":
                    "Cette page vous permet de vérifier qu'un bulletin a été enregistré. Saisissez ou collez un identifiant de bulletin dans le champ de texte et appuyez sur Entrée. Le résultat s'affiche sous le champ.",
                "support-materials":
                    "Cette page présente des documents qui vous aident à voter. Utilisez la touche Tabulation pour passer de l'un à l'autre et appuyez sur Entrée sur le bouton d'un document pour l'ouvrir. Utilisez le bouton de retour pour revenir à la liste des élections.",
            },
        },
        captureProtection: {
            notice: {
                title: "Votre bulletin est secret",
                text: "Ne faites ni captures d'écran, ni enregistrements d'écran, ni photos, ni impressions de votre bulletin, et ne le montrez à personne.",
            },
            reminders: {
                screenshot:
                    "Merci de ne pas faire de captures d'écran de votre bulletin. Il est secret : ne le capturez pas et ne le montrez à personne.",
                print: "L'impression de votre bulletin n'est pas autorisée. Il est secret : ne le capturez pas et ne le montrez à personne.",
                return: "Bon retour. Rappelez-vous que votre bulletin est secret : ne le capturez pas, ne le photographiez pas et ne le montrez à personne.",
            },
            close: "Fermer",
            watermark: "Vote secret · ne pas capturer",
            cover: {
                title: "Votre bulletin est masqué",
                text: "Il reste masqué tant que cette fenêtre n'est pas utilisée, et réapparaît à votre retour.",
            },
            printBlocked: "L'impression du bulletin n'est pas autorisée.",
        },
        a11y: {
            loading: "Chargement…",
            skipToContent: "Aller au contenu principal",
            helpAbout: "Aide à propos de {{topic}}",
            previewMaterial: "Aperçu de {{title}}",
            ballotsTable: "Bulletins",
            ballotLocatorTabs: "Sections du localisateur de bulletin",
            ballotIdLabel: "Identifiant de vote",
            votingProgress: "Progression du vote",
            stepOf: "Étape {{current}} sur {{total}}",
            selectUpTo_one: "Sélectionnez jusqu'à {{count}} option",
            selectUpTo_many: "Sélectionnez jusqu'à {{count}} options",
            selectUpTo_other: "Sélectionnez jusqu'à {{count}} options",
            selectExactly_one: "Sélectionnez {{count}} option",
            selectExactly_many: "Sélectionnez {{count}} options",
            selectExactly_other: "Sélectionnez {{count}} options",
            selectBetween: "Sélectionnez entre {{min}} et {{max}} options",
        },
        candidatesList: {
            collapseToggle: "Masquer la liste {{listTitle}}",
            showCandidates: "Afficher les candidats",
            hideCandidates: "Masquer les candidats",
            selectedCandidates_one: "{{count}} candidat sélectionné",
            selectedCandidates_many: "{{count}} candidats sélectionnés",
            selectedCandidates_other: "{{count}} candidats sélectionnés",
            expandAll: "Tout afficher",
            collapseAll: "Tout réduire",
        },
        breadcrumbSteps: {
            electionList: "Liste des élections",
            ballot: "Bulletin de vote",
            review: "Révision",
            confirmation: "Confirmer",
            audit: "Auditer",
        },
        footer: {
            poweredBy: "Développé par <1></1>",
        },
        contest: {
            acclamation: {
                description:
                    "Ce scrutin a été tranché par acclamation. Ses candidat(e)s sont élu(e)s sans vote : aucune option ne peut être sélectionnée et aucune voix n'est enregistrée.",
            },
            paperBallot: {
                voteForNoMoreThan_one: "Votez pour {{count}} au maximum",
                voteForNoMoreThan_many: "Votez pour {{count}} au maximum",
                voteForNoMoreThan_other: "Votez pour {{count}} au maximum",
            },
        },
        votingScreen: {
            backButton: "Retour",
            reviewButton: "Suivant",
            clearButton: "Effacer la sélection",
            ballotHelpDialog: {
                title: "À propos de l'écran de vote",
                content:
                    "Cet écran affiche les scrutins auxquels vous êtes éligible. Cochez la case à droite pour sélectionner un(e) Candidat(e). Pour réinitialiser, cliquez sur “<b>Effacer la sélection</b>”, pour continuer, cliquez sur “<b>Suivant</b>”.",
                ok: "OK",
            },
            nonVotedDialog: {
                title: "Vote invalide ou blanc",
                content:
                    "Certaines de vos réponses pourraient rendre le bulletin invalide ou blanc dans un ou plusieurs scrutins.",
                ok: "Réviser mes réponses",
                continue: "Continuer",
                cancel: "Annuler",
            },
            warningDialog: {
                title: "Vérifiez votre bulletin",
                content:
                    "Votre bulletin contient des sélections à vérifier (par exemple, si vous avez sélectionné moins d'options que le nombre autorisé). Votre bulletin est valide et sera comptabilisé tel qu'il a été soumis.",
                ok: "Réviser mes réponses",
                continue: "Continuer",
                cancel: "Annuler",
            },
            blankBallotDialog: {
                title: "Vous n'avez sélectionné aucun candidat",
                content:
                    "Vous n'avez fait aucune sélection. Votre bulletin sera déposé comme bulletin blanc, un choix valide et délibéré qui sera comptabilisé comme tel.",
                continue: "Continuer",
                cancel: "Annuler",
            },
        },
        startScreen: {
            startButton: "Commencer à voter",
            declineToVoteButton: "S’abstenir de voter",
            declineToVoteDialog: {
                title: "Confirmer l’abstention de vote",
                content:
                    "Êtes-vous certain de vouloir vous abstenir de voter ?<br />Vous accéderez directement à l'étape de vérification et votre statut de participation sera enregistré comme <b>S’est abstenu de voter</b>.",
                continue: "S’abstenir de voter",
                cancel: "Annuler",
            },
            instructionsTitle: "Comment voter",
            instructionsDescription: "Suivez les étapes suivantes pour voter:",
            step1Title: "1. Sélectionnez votre option de vote",
            step1Description:
                "Sélectionnez vos candidats et faites vos choix dans chaque scrutin. Vous pourrez modifier votre bulletin jusqu'au moment de le soumettre.",
            step2Title: "2. Révisez votre bulletin",
            step2Description:
                "Votre bulletin sera chiffré, puis une dernière vérification vous sera présentée. Vous recevrez un identifiant de suivi unique.",
            step3Title: "3. Envoyez votre vote",
            step3Description:
                "Soumettez votre bulletin pour qu'il soit enregistré, ou lancez un audit afin de vérifier qu'il a été correctement chiffré.",
        },
        reviewScreen: {
            castRecovery: {
                uncertain:
                    "Le résultat du vote n’a pas été confirmé. Vous pouvez réessayer la même demande ou vérifier votre identifiant de bulletin avant de recommencer.",
                checkBallot: "Vérifier le bulletin",
            },
            acclamation: {
                title: "Acquis par acclamation",
                helpDialog: {
                    title: "Information : Acclamation",
                    content:
                        "Cet écran présente ce qui a été acquis par acclamation. Aucune option ne pouvant être sélectionnée, aucun bulletin n'est déposé et il n'y a rien à vérifier ensuite.",
                    ok: "OK",
                },
                description:
                    "Vérifiez ce qui a été acquis par acclamation lors de cette élection. Aucun bulletin ne sera déposé.",
                finishButton: "Terminer",
            },
            title: "Révisez votre vote",
            description:
                "Cliquez sur “<b>Modifier votre vote</b>” pour changer vos sélections, “<b>Envoyer le vote</b>” pour confirmer, ou “<b>Vérifier le bulletin</b>” pour l'auditer.",
            descriptionNoAudit:
                "Cliquez sur “<b>Modifier votre vote</b>” pour changer vos sélections, ou “<b>Envoyer le vote</b>” pour confirmer.",
            backButton: "Modifier votre vote",
            castBallotButton: "Envoyer le vote",
            auditButton: "Vérifier le bulletin",
            copyBallotId: "Copier l’identifiant du bulletin",
            ballotIdCopied: "Identifiant du bulletin copié",
            ballotIdCopyError: "Impossible de copier l’identifiant du bulletin",
            copyBallotIdShort: "Copier",
            ballotIdCopiedShort: "Copié",
            reviewScreenHelpDialog: {
                title: "À propos de l'écran de révision",
                content: "Cet écran vous permet de réviser vos sélections avant de voter.",
                ok: "OK",
            },
            ballotIdHelpDialog: {
                title: "Vote non émis",
                content:
                    "<p>Vous êtes sur le point de copier le Localisateur de vote, mais <b>votre vote n'a pas encore été soumis</b>. Si vous essayez de rechercher le Localisateur de vote, vous ne le trouverez pas.</p><p>Nous affichons le Localisateur de vote à cette étape afin que vous puissiez vérifier, au moyen d'un audit, que votre bulletin a été correctement chiffré avant de le soumettre. Si c'est la raison pour laquelle vous souhaitez copier le Localisateur de vote, copiez-le d'abord, ensuite effectuez un audit de votre vote.</p>",
                ok: "Je comprends que mon vote n'a pas été émis",
                cancel: "Annuler",
            },
            auditBallotHelpDialog: {
                title: "Voulez-vous vraiment Auditer votre bulletin ?",
                content:
                    "<p>L'audit du bulletin l'invalidera et vous devrez recommencer le processus de vote si vous souhaitez soumettre votre vote. L'audit du bulletin permet de vérifier que celui-ci a été correctement chiffré. Cette procédure requiert des connaissances techniques approfondies et n'est pas recommandée si vous ne maîtrisez pas son fonctionnement.</p><p><b>Si vous souhaitez soumettre votre vote, cliquez sur <u>Annuler</u> pour revenir à l'écran de vérification de votre bulletin.</b></p>",
                ok: "Oui, je veux invalider mon bulletin pour l'auditer",
                cancel: "Annuler",
            },
            confirmCastVoteDialog: {
                title: "Êtes-vous sûr de vouloir voter?",
                content: "Après confirmation, votre vote sera émis.",
                ok: "Oui, je veux voter",
                cancel: "Annuler",
            },
            confirmCastBlankBallotDialog: {
                title: "Êtes-vous sûr de vouloir déposer un bulletin blanc ?",
                content:
                    "Vous n'avez sélectionné aucun candidat. Après confirmation, votre bulletin sera déposé blanc.",
                ok: "Oui, je veux déposer mon bulletin blanc",
                cancel: "Annuler",
            },
            unfilledContestsDialog: {
                title: "Certaines sélections sont incomplètes",
                content:
                    "Vous pouvez laisser une sélection vide ou choisir moins d'options que le maximum autorisé. Vérifiez les éléments suivants avant de continuer.",
                selected: "{{selected}} sur {{max}} sélectionnées",
                nothingSelected: "Aucune sélection",
                ok: "Continuer avec ces sélections",
                cancel: "Revoir les sélections",
            },
            error: {
                NETWORK_ERROR:
                    "Un problème de réseau est survenu. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                UNABLE_TO_FETCH_DATA:
                    "Un problème est survenu lors de la récupération des données. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                LOAD_ELECTION_EVENT:
                    "Impossible de charger l'événement électoral. Veuillez réessayer plus tard.",
                CAST_VOTE:
                    "Une erreur inconnue est survenue lors du vote. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_CheckStatusFailed:
                    "L'élection ne permet pas de voter. L'élection peut être clôturée, archivée ou vous essayez peut-être de voter en dehors de la période de grâce.",
                CAST_VOTE_AreaNotFound:
                    "Une erreur est survenue lors du vote : Zone introuvable. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_InternalServerError:
                    "Une erreur interne est survenue lors du vote. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_QueueError:
                    "Un problème est survenu lors du traitement de votre vote. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_Unauthorized:
                    "Vous n'êtes pas autorisé à voter. Veuillez contacter le support pour obtenir de l'aide.",
                CAST_VOTE_ElectionEventNotFound:
                    "L'événement électoral n'a pas pu être trouvé. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_ElectoralLogNotFound:
                    "Votre enregistrement de vote n'a pas pu être trouvé. Veuillez contacter le support pour obtenir de l'aide.",
                CAST_VOTE_CheckPreviousVotesFailed:
                    "Une erreur est survenue lors de la vérification du statut du vote. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_GetClientCredentialsFailed:
                    "Échec de la vérification de vos informations d'identification. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_GetAreaIdFailed:
                    "Une erreur est survenue lors de la vérification de votre zone de vote. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_GetTransactionFailed:
                    "Une erreur est survenue lors du traitement de votre vote. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_DeserializeBallotFailed:
                    "Une erreur est survenue lors de la lecture de votre bulletin de vote. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_DeserializeContestsFailed:
                    "Une erreur est survenue lors de la lecture de vos sélections. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_PokValidationFailed:
                    "Échec de la validation de votre vote. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_UuidParseFailed:
                    "Une erreur est survenue lors du traitement de votre demande. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_unexpected:
                    "Une erreur inconnue est survenue lors du vote. Veuillez réessayer plus tard ou contacter le support pour obtenir de l'aide.",
                CAST_VOTE_timeout:
                    "Erreur de délai pour voter. Veuillez réessayer ultérieurement ou contacter l'assistance pour obtenir de l'aide.",
                CAST_VOTE_InsertFailedExceedsAllowedRevotes:
                    "Vous avez dépassé la limite de votes. Veuillez réessayer ultérieurement ou contacter l'assistance pour obtenir de l'aide.",
                CAST_VOTE_CheckRevotesFailed:
                    "Vous avez dépassé le nombre autorisé de votes. Veuillez réessayer ultérieurement ou contacter l'assistance pour obtenir de l'aide.",
                CAST_VOTE_CheckVotesInOtherAreasFailed:
                    "Vous avez déjà voté dans une autre zone. Veuillez réessayer ultérieurement ou contacter l'assistance pour obtenir de l'aide.",
                CAST_VOTE_UnknownError:
                    "Une erreur inconnue est survenue lors du vote. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                NO_BALLOT_SELECTION:
                    "L'état de sélection pour cette élection est introuvable. Veuillez vous assurer que vous avez sélectionné correctement vos choix ou contactez le support.",
                NO_BALLOT_STYLE:
                    "Le style du bulletin de vote n'est pas disponible. Veuillez contacter le support.",
                NO_AUDITABLE_BALLOT:
                    "Aucun bulletin de vote vérifiable n'est disponible. Veuillez contacter le support.",
                INCONSISTENT_HASH:
                    "Une erreur est survenue lors du calcul du hachage du bulletin. L'identifiant du bulletin ({{ballotId}}) ne correspond pas au hachage du bulletin vérifiable ({{auditableBallotHash}}). Veuillez signaler ce problème au service d'aide.",
                ELECTION_EVENT_NOT_OPEN:
                    "L'événement électoral est fermé. Veuillez contacter le support.",
                PARSE_ERROR:
                    "Une erreur est survenue lors de l'analyse du bulletin de vote. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                DESERIALIZE_AUDITABLE_ERROR:
                    "Une erreur est survenue lors de la désérialisation du bulletin vérifiable. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                DESERIALIZE_HASHABLE_ERROR:
                    "Une erreur est survenue lors de la désérialisation du bulletin haché. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                CONVERT_ERROR:
                    "Une erreur est survenue lors de la conversion du bulletin de vote. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                SERIALIZE_ERROR:
                    "Une erreur est survenue lors de la sérialisation du bulletin de vote. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                UNKNOWN_ERROR:
                    "Une erreur est survenue. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                REAUTH_FAILED:
                    "L'authentification a échoué. Veuillez réessayer ou contacter le support pour obtenir de l'aide.",
                SESSION_EXPIRED: "Votre session a expiré. Veuillez recommencer depuis le début.",
                CAST_VOTE_BallotIdMismatch:
                    "L'identifiant du bulletin ne correspond pas à celui du vote exprimé.",
                SESSION_STORAGE_ERROR:
                    "Le stockage de session n'est pas disponible. Veuillez réessayer ou contacter le support.",
                PARSE_BALLOT_DATA_ERROR:
                    "Une erreur s'est produite lors de l'analyse des données du bulletin de vote. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                NOT_VALID_BALLOT_DATA_ERROR:
                    "Les données du bulletin de vote ne sont pas valides. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                FETCH_DATA_TIMEOUT_ERROR:
                    "Erreur de délai d'attente pour récupérer les données. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                TO_HASHABLE_BALLOT_ERROR:
                    "Erreur lors de la conversion en bulletin de vote hashable. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                INTERNAL_ERROR:
                    "Une erreur interne s'est produite lors du vote. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
            },
            declineToVote: "S’abstenir de voter",
            blankBallot: "Bulletin blanc",
        },
        confirmationScreen: {
            acclamation: {
                title: "Acquis par acclamation",
                description:
                    "Tous les scrutins de cette élection ont été tranchés par acclamation : aucun bulletin n'a été déposé et il n'y a pas d'identifiant de bulletin à suivre.",
                helpDialog: {
                    title: "Information : Acclamation",
                    content:
                        "Tous les scrutins de cette élection ont été tranchés par acclamation : leurs candidat(e)s sont élu(e)s sans vote. Comme aucun bulletin n'a été déposé, il n'y a ni identifiant de bulletin, ni reçu, ni code QR à vérifier.",
                    ok: "OK",
                },
            },
            title: "Votre vote a été émis",
            description:
                "Le code de confirmation ci-dessous vérifie que <b>votre vote a été émis correctement</b>. Vous pouvez utiliser ce code pour vérifier que votre vote a été comptabilisé.",
            blankBallot: {
                description: "Votre bulletin a été déposé blanc, un choix valide et délibéré.",
            },
            ballotId: "Localisateur de Vote",
            printButton: "Imprimer",
            finishButton: "Terminer",
            remainingElectionsError:
                "Nous n’avons pas pu vérifier s’il vous reste des élections auxquelles voter. Veuillez réessayer.",
            retryButton: "Réessayer",
            verifyCastTitle: "Vérifiez que votre vote a été émis",
            verifyCastDescription:
                "Vous pouvez vérifier à tout moment que votre bulletin a été émis correctement en utilisant le code QR ci-dessous:",
            confirmationHelpDialog: {
                title: "À propos de l'écran de confirmation",
                content:
                    "Cet écran montre que votre vote a été émis correctement. Vous pouvez vérifier que le bulletin a été stocké dans l'urne.",
                ok: "OK",
            },
            demoPrintDialog: {
                title: "Impression du bulletin de vote",
                content: "L'impression est désactivée en mode démo",
                ok: "OK",
            },
            demoBallotUrlDialog: {
                title: "Suivi du Bulletin",
                content: "Impossible d'utiliser le code, celui-ci est désactivé en mode démo.",
                ok: "OK",
            },
            ballotIdHelpDialog: {
                title: "À propos du Localisateur de Bulletin",
                content:
                    "Le Localisateur de Bulletin est un code qui vous permet de retrouver votre bulletin dans l'urne, ce Localisateur est unique et ne contient aucune information sur vos choix.",
                ok: "OK",
            },
            ballotIdDemoHelpDialog: {
                title: "À propos de l'identifiant de bulletin",
                content:
                    "L'identifiant de bulletin de vote est un code qui vous permet de retrouver votre bulletin dans l'urne. Cet identifiant est unique et ne contient aucune information sur vos choix.",
                ok: "OK",
            },
            errorDialogPrintBallotReceipt: {
                title: "Erreur",
                content: "Une erreur s'est produite, veuillez réessayer",
                ok: "Accepter",
            },
            demoQRText: "Le suivi des bulletins est désactivé en mode démo",
        },
        auditScreen: {
            confirmingAudit: "Confirmation que ce bulletin ne peut plus être déposé…",
            auditUnavailable:
                "Le bulletin n’a pas pu être audité. Son contenu n’a pas été révélé. Veuillez réessayer.",
            printButton: "Imprimer",
            restartButton: "Démarrer le vote",
            title: "Vérifiez votre Bulletin",
            description: "Pour vérifier votre bulletin, suivez les étapes suivantes:",
            step1Title: "1. Téléchargez ou copiez les informations suivantes",
            step1Description:
                "Votre <b>Localisateur de Vote</b> apparaît en haut de l'écran et votre bulletin chiffré ci-dessous:",
            step1HelpDialog: {
                title: "Copier le Vote Chiffré",
                content:
                    "Vous pouvez télécharger ou copier votre Vote Chiffré pour l'auditer et vérifier que le contenu chiffré contient vos sélections.",
                ok: "OK",
            },
            downloadButton: "Télécharger",
            step2Title: "2. Vérifiez votre bulletin",
            step2Description:
                "<VerifierLink>Accédez au vérificateur de vote</VerifierLink>, qui s'ouvrira dans un nouvel onglet de votre navigateur.",
            step2HelpDialog: {
                title: "Tutoriel sur l'Audit du Vote",
                content:
                    "Pour auditer votre vote, vous devez suivre les étapes décrites dans le tutoriel, notamment télécharger une application de bureau permettant de vérifier le bulletin chiffré de manière indépendante, sans passer par le site Web.",
                ok: "OK",
            },
            bottomWarning:
                "Pour des raisons de sécurité, lorsque vous auditez votre bulletin, vous devrez l'invalider. Pour continuer avec le processus de vote, cliquez sur ‘<b>Démarrer le vote</b>’.",
        },
        electionSelectionScreen: {
            title: "Élections",
            description: "Sélectionnez l'élection à laquelle vous souhaitez voter",
            chooserHelpDialog: {
                title: "À propos de la liste des élections",
                content:
                    "Cet écran montre la liste des élections auxquelles vous pouvez voter. Vous pouvez y accéder uniquement si la période de vote est ouverte.",
                ok: "OK",
            },
            noResults: "Il n'y a pas d'élections pour le moment.",
            resultsButton: "Voir les résultats",
            demoDialog: {
                title: "Bureau de vote de démonstration",
                content:
                    "Vous entrez dans un bureau de vote de démonstration. <strong>Votre vote ne sera pas comptabilisé.</strong> Uniquement à des fins de démonstration.",
                ok: "Je comprends que mon vote ne sera pas comptabilisé",
            },
            errors: {
                noVotingArea:
                    "Vous n'êtes pas inscrit comme votant pour cette élection. Veuillez contacter le support.",
                networkError:
                    "Il y a eu un problème de réseau. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                unableToFetchData:
                    "Il y a eu un problème pour récupérer les données. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                noElectionEvent:
                    "L'événement électoral n'existe pas. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                ballotStylesEmlError:
                    "Il y a eu une erreur avec la publication du style de bulletin. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                obtainingElectionFromID:
                    "Il y a eu une erreur pour obtenir les élections associées aux identifiants d'élection suivants : {{electionIds}}. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
            },
            alerts: {
                noElections:
                    "Il n'y a pas encore d'élections pour lesquelles vous pouvez voter. Vos élections n'ont pas encore de bulletin publié. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
                electionEventNotPublished:
                    "L'événement électoral n'a pas encore été publié. Veuillez réessayer ultérieurement ou contacter le support pour obtenir de l'aide.",
            },
            materialsGate: {
                instructions:
                    "Vous devez lire <MaterialsLink>{{materialsTitle}}</MaterialsLink> avant de pouvoir voter.",
            },
            votingClosedAt: "Le vote a été clôturé le {{close}} ({{localClose}}).",
            votingClosedOn: "Le vote a été clôturé le {{close}}.",
            votingNotOpen: "Le vote n’est pas ouvert pour ce bulletin pour le moment.",
        },
        errors: {
            encoding: {
                notEnoughChoices: "Nombre d'options insuffisant pour le déchiffrement",
                writeInChoiceOutOfRange: "Entrée de saisie libre hors limites : {{index}}",
                writeInNotEndInZero: "Le texte saisi ne se termine pas par 0",
                bytesToUtf8Conversion:
                    "Erreur lors de la conversion du texte de bytes en chaîne UTF-8 : {{errorMessage}}",
                ballotTooLarge: "La taille du bulletin dépasse la limite prévue",
                duplicatedSelection: "La même option a été sélectionnée plus d'une fois",
                blankBallotWithSelections:
                    "Bulletin marqué comme blanc, mais ce scrutin contient des sélections",
            },
            explicit: {
                notAllowed: "Bulletin marqué comme invalide, mais ce scrutin ne l'autorise pas",
                alert: "Cette sélection sera comptée comme un vote invalide",
            },
            page: {
                oopsWithStatus: "Oups ! {{status}}",
                oopsWithoutStatus: "Oups ! Une erreur inattendue est survenue.",
                somethingWrong: "Une erreur est survenue.",
                invalidLoginHintParametersTitle: "Lien de vote non valide",
                invalidLoginHintParametersMessage:
                    "Ce lien de vote contient des informations de connexion non valides. Demandez un nouveau lien et réessayez.",
                certAuthFailedTitle: "Échec de l'authentification par certificat",
                certAuthFailedMessage:
                    "Votre certificat n'a pas pu être vérifié. Veuillez vous assurer que vous utilisez un certificat d'électeur valide, puis réessayez.",
            },
        },
        materials: {
            common: {
                label: "Documentation et support",
                back: "Retour à la liste des élections",
                close: "Fermer",
                preview: "Aperçu",
                download: "Télécharger",
            },
            mandatory: {
                checkboxLabel: "J'ai lu la documentation et le support",
                continueButton: "Continuer",
                error: "Un problème est survenu lors de l'enregistrement de votre confirmation. Veuillez réessayer.",
            },
        },
        slates: {
            title: "Listes",
            description:
                "Une liste est un groupe de candidats qui se présentent ensemble. Chaque candidat indique la liste à laquelle il appartient.",
            independent: "Indépendant",
            contestMembers: "Candidats de {{slate}} pour {{contest}}",
            noCandidate: "Aucun candidat",
            coverage: {
                full: "Liste complète",
                singleContest: "{{contest}} uniquement",
                partial: "Liste partielle",
                candidates_one: "{{count}} candidat",
                candidates_other: "{{count}} candidats",
                offices_one: "{{count}} poste",
                offices_other: "{{count}} postes",
            },
            candidateList: {
                show: "Afficher les candidatures",
                hide: "Masquer les candidatures",
            },
            tabs: {
                label: "Façons de remplir votre bulletin",
                slates: "Choisir une liste",
                candidates: "Candidatures individuelles",
            },
            review: {
                title: "Vos sélections",
                total: "Candidatures sélectionnées : {{selected}} sur {{seats}}",
                slate: "{{slate}} : {{status}}",
                independent: "Candidatures indépendantes sélectionnées : {{count}}",
                note: "Votre vote est enregistré pour chaque candidature sélectionnée. Une liste n'est pas un vote en soi.",
                contestCount: "{{selected}} sur {{max}} sélectionnées",
                edit: "Modifier",
                editLabel: "Modifier {{contest}}",
            },
            selection: {
                all: "Les {{total}} sélectionnées",
                mixed: "Mixte · {{selected}} sur {{total}} sélectionnées",
                partly: "Sélection partielle · {{selected}} sur {{total}}",
                selected: "Sélectionnée",
                edit: "Modifier la sélection",
            },
            apply: {
                button: "Choisir cette liste",
                buttonLabel: "Choisir la liste {{slate}}",
                chosen: "{{slate}} choisie. Candidats sélectionnés : {{candidates}}. Scrutins : {{contests}}.",
                overMaximum:
                    "{{slate}} ne peut pas être choisie : elle compte {{candidates}} candidats pour {{contest}}, qui en autorise {{max}}. Vous pouvez toujours choisir des candidats individuellement.",
                unavailable:
                    "{{slate}} ne peut pas être choisie sur ce bulletin. Vous pouvez toujours choisir des candidats individuellement.",
                replaceDialog: {
                    title: "Remplacer vos choix actuels ?",
                    content:
                        "Choisir {{slate}} remplace vos choix dans les scrutins ci-dessous. Vos autres choix ne changent pas.",
                    removed: "Retiré :",
                    added: "Sélectionné à la place :",
                    ok: "Remplacer les choix",
                    cancel: "Conserver mes choix",
                },
            },
        },
        ballotLocator: {
            title: "Localisez votre bulletin de vote",
            titleResult: "Résultat de la recherche de votre Bulletin",
            description: "Vérifiez que votre bulletin a été émis correctement",
            locate: "Trouvez votre bulletin",
            locateAgain: "Trouvez un autre bulletin",
            found: "Votre numéro d'identification de bulletin {{ballotId}} a été trouvé",
            notFound: "Votre numéro d'identification de bulletin {{ballotId}} n'a pas été trouvé",
            ambiguous:
                "Plusieurs de vos bulletins correspondent à {{ballotId}}. Utilisez le numéro d'identification complet du bulletin.",
            contentDesc: "Voici le contenu de votre bulletin : ",
            contentSealed:
                "Votre bulletin est conservé scellé ; son contenu n'est donc pas affiché ici.",
            wrongFormatBallotId: "Format incorrect pour le numéro d'identification du bulletin",
            ballotIdNotFoundAtFilter:
                "Non trouvé, veuillez vérifier que le numéro d'identification du bulletin soit correct et appartenir à cet utilisateur.",
            filterByBallotId: "Filtrez par numéro d'identification du bulletin",
            totalBallots: "Total: {{total}}",
            checksAvailableUntil: "Vous pouvez vérifier votre bulletin jusqu'au {{date}}.",
            checksEnded: "Les vérifications ont pris fin le {{date}}.",
            castAt: "Déposé le {{date}}",
            steps: {
                lookup: "Trouvez votre bulletin de vote",
                result: "Résultat",
            },
            titleHelpDialog: {
                title: "À propos du localisateur de bulletin",
                content:
                    "Le localisateur de bulletin vous permet de saisir le numéro d'identification du bulletin pour trouver votre vote et confirmer qu'il a été enregistré correctement.",
                ok: "OK",
            },
            tabs: {
                logs: "Journaux",
                ballotLocator: "Recherche de bulletin",
            },
            column: {
                statement_kind: "Type",
                statement_timestamp: "Marque de temps",
                ballot_id: "Numéro d'identification du bulletin",
            },
        },
    },
}

export default frenchTranslation
