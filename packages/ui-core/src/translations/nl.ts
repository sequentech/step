// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import {TranslationType} from "./en"

const dutchTranslation: TranslationType = {
    translations: {
        language: "Nederlands",
        breadcrumbSteps: {
            select: "Selecteer een verificateur",
            import: "Gegevens importeren",
            verify: "Verifiëren",
            finish: "Voltooien",
        },
        electionEventBreadcrumbSteps: {
            created: "Aangemaakt",
            keys: "Sleutels",
            publish: "Publiceren",
            started: "Gestart",
            ended: "Beëindigd",
            results: "Resultaten",
        },
        a11y: {
            closeDialog: "Dialoogvenster sluiten",
            languageSelector: "Taal: {{language}}",
            dismissMessage: "Bericht sluiten",
            ballotIdHelp: "Over uw stembiljet-ID",
            loading: "Laden",
            severity: {
                error: "Fout",
                warning: "Waarschuwing",
                success: "Gelukt",
                info: "Informatie",
            },
            selectList: "De hele lijst selecteren",
            preferenceLabel: "Voorkeur",
            writeInFor: "Naam van de geschreven kandidaat",
        },
        accessibility: {
            button: "Toegankelijkheid",
            title: "Toegankelijkheidsinstellingen",
            description: "Pas aan hoe deze site er op dit apparaat uitziet.",
            textSize: {
                label: "Tekstgrootte",
                default: "Standaard",
                large: "Groot",
                larger: "Groter",
            },
            contrast: {
                label: "Contrast",
                default: "Standaard",
                high: "Hoog contrast",
            },
            textSpacing: {
                label: "Tekstafstand",
                default: "Standaard",
                wide: "Ruim",
            },
            motion: {
                label: "Beweging",
                default: "Standaard",
                reduced: "Verminderd",
            },
            reset: "Instellingen herstellen",
            close: "Sluiten",
            applied: "{{setting}}: {{value}}",
            resetDone: "Instellingen hersteld",
        },
        audioInstructions: {
            label: "Gesproken instructies",
            play: "Instructies beluisteren",
            pause: "Instructies pauzeren",
            resume: "Instructies hervatten",
            stop: "Instructies stoppen",
            showTranscript: "Instructies lezen",
            hideTranscript: "Instructies verbergen",
            playing: "Instructies worden afgespeeld",
            paused: "Instructies gepauzeerd",
            stopped: "Instructies gestopt",
        },
        candidate: {
            moreInformationLink: "Meer informatie",
            writeInsPlaceholder: "Typ hier de naam van de kandidaat",
            blankVote: "Blanco stem",
            preferential: {
                position: "Positie",
                none: "Geen",
                ordinals: {
                    first: "e",
                    second: "e",
                    third: "e",
                    other: "e",
                },
            },
        },
        homeScreen: {
            title: "Sequent Stembiljetverificateur",
            description1:
                "De stembiljetverificateur wordt gebruikt wanneer de kiezer ervoor kiest het stembiljet in het stemhokje te controleren. De verificatie duurt 1 tot 2 minuten.",
            description2:
                "Met de stembiljetverificateur kan de kiezer controleren of het versleutelde stembiljet de in het stemhokje gemaakte keuzes correct weergeeft. Deze controle mogelijk maken heet cast-as-intended-verifieerbaarheid en voorkomt fouten en kwaadwillig handelen tijdens het versleutelen van het stembiljet.",
            descriptionMore: "Meer informatie",
            startButton: "Bestand kiezen",
            dragDropOption: "Of sleep het bestand hierheen",
            importErrorDescription:
                "Er is een probleem opgetreden bij het importeren van het controleerbare stembiljet. Heeft u het juiste bestand gekozen?",
            importErrorMoreInfo: "Meer informatie",
            importErrorTitle: "Fout",
            useSampleText: "Heeft u geen controleerbaar stembiljet?",
            useSampleLink: "Gebruik een voorbeeld van een controleerbaar stembiljet",
        },
        confirmationScreen: {
            title: "Sequent Stembiljetverificateur",
            topDescription1:
                "Op basis van de informatie in het geïmporteerde controleerbare stembiljet hebben wij berekend dat:",
            topDescription2: "Als dit de stembiljet-ID is die in het stemhokje wordt weergegeven:",
            bottomDescription1:
                "Uw stembiljet is correct versleuteld. U kunt dit venster nu sluiten en terugkeren naar het stemhokje.",
            bottomDescription2:
                "Als ze niet overeenkomen, klik hier voor meer informatie over de mogelijke oorzaken en wat u kunt doen.",
            ballotChoicesDescription: "En uw keuzes op het stembiljet zijn:",
            helpAndFaq: "Help en veelgestelde vragen",
            backButton: "Terug",
            markedInvalid: "Stembiljet expliciet als ongeldig gemarkeerd",
        },
        ballotSelectionsScreen: {
            statusModal: {
                title: "Status",
                content: "Het statuspaneel geeft u informatie over de uitgevoerde verificaties.",
                ok: "OK",
            },
        },
        footer: {
            poweredBy: "Aangedreven door <sequent />",
        },
        errors: {
            encoding: {
                notEnoughChoices: "Niet genoeg keuzes om te decoderen",
                writeInChoiceOutOfRange: "In te vullen keuze buiten bereik: {{index}}",
                writeInNotEndInZero: "In te vullen tekst eindigt niet op 0",
                writeInCharsExceeded_one: "Maak de ingevulde tekst {{count}} teken korter.",
                writeInCharsExceeded_many: "Maak de ingevulde tekst {{count}} tekens korter.",
                writeInCharsExceeded_other: "Maak de ingevulde tekst {{count}} tekens korter.",
                bytesToUtf8Conversion:
                    "Fout bij het converteren van in te vullen tekst van bytes naar UTF-8 string: {{errorMessage}}",
                ballotTooLarge: "Stembiljet groter dan verwacht",
                duplicatedSelection: "Dezelfde keuze is meer dan eens geselecteerd",
                blankBallotWithSelections:
                    "Stembiljet als blanco gemarkeerd maar vraag heeft selecties",
            },
            implicit: {
                selectedMax_one: "Deselecteer {{count}} kandidaat.",
                selectedMax_many: "Deselecteer {{count}} kandidaten.",
                selectedMax_other: "Deselecteer {{count}} kandidaten.",
                selectedMin_one: "Selecteer nog {{count}} kandidaat.",
                selectedMin_many: "Selecteer nog {{count}} kandidaten.",
                selectedMin_other: "Selecteer nog {{count}} kandidaten.",
                maxSelectionsPerType_one: "Deselecteer {{count}} kandidaat uit {{type}}.",
                maxSelectionsPerType_many: "Deselecteer {{count}} kandidaten uit {{type}}.",
                maxSelectionsPerType_other: "Deselecteer {{count}} kandidaten uit {{type}}.",
                underVote_one: "Selecteer nog maximaal {{count}} kandidaat.",
                underVote_many: "Selecteer nog maximaal {{count}} kandidaten.",
                underVote_other: "Selecteer nog maximaal {{count}} kandidaten.",
                overVoteDisabled_one:
                    "U heeft het maximum van {{count}} kandidaat geselecteerd. Deselecteer deze om een andere te kiezen.",
                overVoteDisabled_many:
                    "U heeft het maximum van {{count}} kandidaten geselecteerd. Deselecteer er een om een andere te kiezen.",
                overVoteDisabled_other:
                    "U heeft het maximum van {{count}} kandidaten geselecteerd. Deselecteer er een om een andere te kiezen.",
                blankVote: "U heeft geen kandidaat geselecteerd.",
                preferenceOrderWithGaps:
                    "Ongeldige stem! De voorkeursvolgorde heeft een of meer hiaten.",
                duplicatedPosition:
                    "Ongeldige stem! Dezelfde positie is geselecteerd voor twee of meer kandidaten.",
                selectedDisabledCandidate:
                    "Ongeldige stem! Er is een uitgeschakelde kandidaat geselecteerd.",
            },
            explicit: {
                notAllowed:
                    "Stembiljet expliciet ongeldig gemarkeerd maar de stemming staat dit niet toe",
                alert: "Gemarkeerde selectie wordt als ongeldige stem beschouwd.",
            },
            configuration: {
                multipleExplicitInvalidCandidates:
                    "Ongeldige stemconfiguratie: de stemming definieert {{count}} expliciet ongeldige kandidaten, maar er is er maar één toegestaan.",
                multipleExplicitBlankCandidates:
                    "Ongeldige stemconfiguratie: de stemming definieert {{count}} expliciete blanco kandidaten, maar er is er maar één toegestaan.",
                invalidSlateConfiguration:
                    "Ongeldige stemconfiguratie: de lijsten zijn niet geldig ({{reason}}).",
            },
        },
        ballotHash: "Uw stembiljet-ID: {{ballotId}}",
        version: {
            header: "Versie:",
        },
        hash: {
            header: "Hash:",
            copy: "Hash kopiëren",
            copied: "Hash gekopieerd",
            copyUnavailable:
                "Kopiëren is hier niet beschikbaar. De hash is geselecteerd: kopieer deze met het toetsenbord.",
        },
        logout: {
            buttonText: "Afmelden",
            modal: {
                title: "Weet u zeker dat u zich wilt afmelden?",
                content:
                    "U staat op het punt deze applicatie te sluiten. Deze actie kan niet ongedaan worden gemaakt. ",
                ok: "OK",
                close: "Sluiten",
            },
        },
        stories: {
            openDialog: "Dialoogvenster openen",
        },
        dragNDrop: {
            firstLine: "Sleep bestanden hierheen of",
            browse: "Bestand kiezen",
            format: "Ondersteund formaat: txt",
            importError: "Dit bestand kon niet worden geïmporteerd. Probeer het opnieuw.",
        },
        selectElection: {
            electionWebsite: "Verkiezingswebsite",
            countdown:
                "De verkiezing begint over {{years}} jaar, {{months}} maanden, {{weeks}} weken, {{days}} dagen, {{hours}} uur, {{minutes}} minuten, {{seconds}} seconden",
            openElection: "Geopend",
            closedElection: "Gesloten",
            pausedElection: "Gepauzeerd",
            notStartedElection: "Niet gestart",
            voted: "Gestemd",
            notVoted: "Niet gestemd",
            resultsButton: "Verkiezingsuitslag",
            voteButton: "Klik om te stemmen",
            openDate: "Geopend: ",
            closeDate: "Gesloten: ",
            ballotLocator: "Vind uw stembiljet",
        },
        header: {
            profile: "Profiel",
            welcome: "Welkom,<br><span>{{name}}</span>",
            session: {
                title: "Uw sessie verloopt binnenkort.",
                timeLeft: "U heeft nog {{time}} om uw stem uit te brengen.",
                timeLeftMinutesAndSeconds: "{{timeLeftInMinutes}} minuten en {{time}} seconden",
                timeLeftSeconds: "{{timeLeft}} seconden",
            },
        },
        problems: {
            noProblems: "Niets te melden. Dit zou worden geïmporteerd.",
            errors_one: "{{count}} fout",
            errors_other: "{{count}} fouten",
            errorsExplained: "Dit wordt pas geïmporteerd als elk van deze fouten is opgelost.",
            warnings_one: "{{count}} waarschuwing",
            warnings_other: "{{count}} waarschuwingen",
            warningsExplained:
                "Dit wordt geïmporteerd. Elk van deze punten is waarschijnlijk niet wat bedoeld was.",
            warningsStrict: "De strikte modus staat aan, dus deze houden de build tegen.",
            messages: {
                "area": {
                    "cycle": {
                        lead: "Gebieden binnen elkaar",
                        text: "Gebieden binnen elkaar — gebied '{{area}}' maakt deel uit van een kring van bovenliggende gebieden, waardoor het Beheerportaal zou vastlopen.",
                    },
                    "duplicate-name": {
                        lead: "Twee gebieden met dezelfde naam",
                        text: "Twee gebieden met dezelfde naam — '{{name}}' is zowel '{{first}}' als '{{second}}'. De kiezers-CSV bepaalt een gebied op naam, dus kiezers komen terecht in het gebied dat de importeur het eerst vindt.",
                    },
                    "early-voting-unknown": {
                        lead: "Onbekende instelling voor vervroegd stemmen",
                        text: "Onbekende instelling voor vervroegd stemmen — '{{value}}' is niet geldig voor een gebied. Het platform accepteert {{allowed}}.",
                    },
                    "empty-ballot": {
                        lead: "Gebied met een leeg stembiljet",
                        text: "Gebied met een leeg stembiljet — gebied '{{area}}' stemt over geen enkele stemming, noch een eigen noch een geërfde van een gebied waarbinnen het ligt, dus de kiezers zouden een leeg stembiljet zien.",
                    },
                    "inside-itself": {
                        lead: "Gebied binnen zichzelf",
                        text: "Gebied binnen zichzelf — een gebied kan niet zijn eigen bovenliggende gebied zijn.",
                    },
                    "no-identifier": {
                        lead: "Gebied zonder identificatie",
                        text: "Gebied zonder identificatie — elk gebied heeft er een nodig.",
                    },
                    "no-name": {
                        lead: "Gebied zonder naam",
                        text: "Gebied zonder naam — de kiezers-CSV bepaalt het gebied van een kiezer op naam, niet op id, dus in een gebied zonder naam kan geen enkele kiezer worden geplaatst.",
                    },
                    "parent-missing": {
                        lead: "Bovenliggend gebied ontbreekt",
                        text: "Bovenliggend gebied ontbreekt — het gebied ligt binnen een bovenliggend gebied dat niet in dit bestand staat.",
                    },
                    "parent-unknown": {
                        lead: "Bovenliggend gebied onbekend",
                        text: "Bovenliggend gebied onbekend — niets heeft de identificatie '{{parent}}'.",
                    },
                },
                "ballot": {
                    "no-elections": {
                        lead: "Geen verkiezingen",
                        text: "Geen verkiezingen — een verkiezingsevenement heeft er minstens één nodig.",
                    },
                },
                "bundle": {
                    "duplicate-id": {
                        lead: "Identificatie twee keer gebruikt",
                        text: "Identificatie twee keer gebruikt — {{id}} in {{kind}} wordt ook gebruikt door {{previous}}.",
                    },
                    "event-no-encryption": {
                        lead: "Geen versleutelingsprotocol",
                        text: "Geen versleutelingsprotocol — het verkiezingsevenement zegt niet hoe stembiljetten worden versleuteld.",
                    },
                    "event-no-id": {
                        lead: "Evenement zonder id",
                        text: "Evenement zonder id — het verkiezingsevenement in dit bestand heeft geen identificatie.",
                    },
                    "no-areas": {
                        lead: "Geen gebieden",
                        text: "Geen gebieden — geen enkele kiezer kan een stembiljet krijgen zolang het evenement geen gebied heeft.",
                    },
                    "no-elections": {
                        lead: "Geen verkiezingen",
                        text: "Geen verkiezingen — een verkiezingsevenement heeft minstens één verkiezing nodig.",
                    },
                    "no-tenant": {
                        lead: "Geen tenant",
                        text: "Geen tenant — het bestand zegt niet bij welke tenant het hoort.",
                    },
                    "tenant-not-uuid": {
                        lead: "Tenant is geen identificatie",
                        text: "Tenant is geen identificatie — '{{value}}' is geen geldige tenant-id.",
                    },
                },
                "candidate": {
                    "inline-photo": {
                        lead: "Ongeldige kandidatenfoto",
                        text: "Ongeldige kandidatenfoto — Gebruik één statische PNG of JPEG per kandidaat, behalve bij een invulkeuze. Controleer de limieten van het bestand en de werkmap.",
                    },
                    "sql-photo": {
                        lead: "Ongeldige SQL-foto",
                        text: "Ongeldige SQL-foto — PICTURE moet een BLOB zijn met een statische PNG, JPEG, WebP of AVIF die aan de importlimieten voldoet. Exporteer de afbeelding zonder EXIF-rotatie of AVIF-weergavetransformaties.",
                    },
                    "photo-source-conflict": {
                        lead: "Twee bronnen voor de kandidatenfoto",
                        text: "Twee bronnen voor de kandidatenfoto — Bewaar de foto in SQL PICTURE of Excel image_data_url, niet in beide.",
                    },
                    "contest-missing": {
                        lead: "Stemming van de kandidaat ontbreekt",
                        text: "Stemming van de kandidaat ontbreekt — de kandidaat hoort bij een stemming die niet in dit bestand staat.",
                    },
                    "no-contest": {
                        lead: "Kandidaat zonder stemming",
                        text: "Kandidaat zonder stemming — elke kandidaat moet bij een stemming horen.",
                    },
                    "picture-mismatch": {
                        lead: "Foto verwijst ergens anders naar",
                        text: "Foto verwijst ergens anders naar — het stembiljet toont '{{url}}', wat niet verwijst naar het document '{{document}}' ernaast. Na de import zouden de twee naar verschillende bestanden verwijzen.",
                    },
                    "picture-not-shown": {
                        lead: "Foto nooit getoond",
                        text: "Foto nooit getoond — een kandidaat noemt een foto waarnaar geen enkel onderdeel van het stembiljet verwijst, dus hij zou worden geüpload en nooit getoond.",
                    },
                    "picture-unrecorded": {
                        lead: "Foto niet vastgelegd",
                        text: "Foto niet vastgelegd — de foto van een kandidaat staat op het stembiljet en nergens is vastgelegd welk document het is, dus hij kan achteraf niet op het platform worden gewijzigd of verwijderd.",
                    },
                },
                "census": {
                    "column-not-declared": {
                        lead: "Registerkolom niet gedeclareerd",
                        text: "Registerkolom niet gedeclareerd — {{message}}",
                    },
                    "no-area-column": {
                        lead: "Kiezersregister noemt geen gebieden",
                        text: "Kiezersregister noemt geen gebieden — deze verkiezing heeft gebieden, maar elke kiezer zou het standaardstembiljet krijgen. Als de indeling moet gelden, heeft het register een gebiedskolom nodig.",
                    },
                    "note": {
                        lead: "Over het kiezersregister",
                        text: "Over het kiezersregister — {{message}}",
                    },
                    "unreadable": {
                        lead: "Kiezersregister onleesbaar",
                        text: "Kiezersregister onleesbaar — {{message}}",
                    },
                    "unreadable-member": {
                        lead: "Kiezersregister in de zip onleesbaar",
                        text: "Kiezersregister in de zip onleesbaar — {{message}}",
                    },
                },
                "channels": {
                    "early-voting-closed": {
                        lead: "Vervroegd stemmen uitgeschakeld",
                        text: "Vervroegd stemmen uitgeschakeld — {{areas}} staan vervroegd stemmen toe en het evenement opent dat kanaal niet, dus de instelling doet niets.",
                    },
                    "early-voting-no-area": {
                        lead: "Vervroegd stemmen zonder gebied",
                        text: "Vervroegd stemmen zonder gebied — vervroegd stemmen staat open en geen enkel gebied staat het toe, dus de vervroegde periode zou geen kiezers hebben.",
                    },
                    "kiosk-client": {
                        lead: "Kiosk heeft een eigen client nodig",
                        text: "Kiosk heeft een eigen client nodig — stemmen via de kiosk vereist een authenticatieclient met de naam van de gewone client gevolgd door '-kiosk', en die maakt dit bestand niet aan.",
                    },
                    "none-open": {
                        lead: "Geen manier van stemmen",
                        text: "Geen manier van stemmen — elk stemkanaal staat uit, dus niemand kan stemmen.",
                    },
                    "telephone-elsewhere": {
                        lead: "Telefonisch stemmen later ingesteld",
                        text: "Telefonisch stemmen later ingesteld — telefonisch stemmen wordt na de import ingesteld op het IVR-tabblad van het evenement; niets daarvan staat in dit bestand.",
                    },
                    "unknown": {
                        lead: "Onbekende manier van stemmen",
                        text: "Onbekende manier van stemmen — niets leest '{{name}}'. De manieren van stemmen waarop het platform reageert zijn {{allowed}}.",
                    },
                },
                "contacts": {
                    none: {
                        lead: "Geen contactpersonen",
                        text: "Geen contactpersonen — op de verkiezingsdag zijn dit de mensen die worden gebeld.",
                    },
                },
                "contest": {
                    "algorithm-unknown": {
                        lead: "Onbekende telmethode",
                        text: "Onbekende telmethode — '{{value}}' is geen telalgoritme. Het platform accepteert {{allowed}}.",
                    },
                    "area-unknown": {
                        lead: "Gebied van de stemming onbekend",
                        text: "Gebied van de stemming onbekend — niets heeft de identificatie '{{area}}'.",
                    },
                    "cap-invalid": {
                        lead: "Onmogelijke selectielimiet",
                        text: "Onmogelijke selectielimiet — {{cap}} is geen aantal selecties.",
                    },
                    "cap-never-applies": {
                        lead: "Selectielimiet geldt nooit",
                        text: "Selectielimiet geldt nooit — een limiet van {{cap}} per type geldt nooit in een stemming waarin een kiezer er in totaal {{max}} mag kiezen.",
                    },
                    "chooses-more-than-available": {
                        lead: "Meer keuzes dan kandidaten",
                        text: "Meer keuzes dan kandidaten — een kiezer mag er {{max}} kiezen uit {{available}} kandidaten.",
                    },
                    "chooses-more-than-offered": {
                        lead: "Meer keuzes dan opties",
                        text: "Meer keuzes dan opties — een kiezer mag er tot {{chosen}} kiezen, maar er zijn er maar {{offered}} om uit te kiezen.",
                    },
                    "columns-invalid": {
                        lead: "Onmogelijke indeling",
                        text: "Onmogelijke indeling — {{columns}} kolommen is geen indeling.",
                    },
                    "columns-too-many": {
                        lead: "Te veel kolommen",
                        text: "Te veel kolommen — {{columns}} kolommen zijn onleesbaar op een telefoon, en daarmee stemmen de meeste kiezers.",
                    },
                    "count-missing": {
                        lead: "Stemming mist een getal",
                        text: "Stemming mist een getal — de stemming heeft {{field}} nodig.",
                    },
                    "count-negative": {
                        lead: "Negatief aantal",
                        text: "Negatief aantal — {{field}} is {{value}}, en een aantal kan niet onder nul liggen.",
                    },
                    "election-missing": {
                        lead: "Verkiezing van de stemming ontbreekt",
                        text: "Verkiezing van de stemming ontbreekt — de stemming hoort bij een verkiezing die niet in dit bestand staat.",
                    },
                    "elects-more-than-available": {
                        lead: "Meer zetels dan kandidaten",
                        text: "Meer zetels dan kandidaten — de stemming kiest {{winners}} uit {{available}} kandidaten.",
                    },
                    "elects-more-than-chosen": {
                        lead: "Kiest meer dan toegestaan",
                        text: "Kiest meer dan toegestaan — de stemming kiest {{winners}}, maar een kiezer mag er maar {{chosen}} kiezen.",
                    },
                    "elects-more-than-standing": {
                        lead: "Meer zetels dan kandidaten",
                        text: "Meer zetels dan kandidaten — de stemming kiest {{winners}} uit {{standing}} kandidaten.",
                    },
                    "elects-nobody": {
                        lead: "Kiest niemand",
                        text: "Kiest niemand — de stemming heeft geen winnaars.",
                    },
                    "max-votes-below-one": {
                        lead: "Niets om op te stemmen",
                        text: "Niets om op te stemmen — een kiezer mag minder dan één kandidaat kiezen.",
                    },
                    "min-above-max": {
                        lead: "Minimum boven maximum",
                        text: "Minimum boven maximum — een kiezer moet er minstens {{min}} kiezen maar mag er hoogstens {{max}} kiezen.",
                    },
                    "no-candidates": {
                        lead: "Geen kandidaten",
                        text: "Geen kandidaten — er is nog niemand kandidaat in deze stemming.",
                    },
                    "no-candidates-in-bundle": {
                        lead: "Geen kandidaten",
                        text: "Geen kandidaten — de stemming heeft geen kandidaten, dus niemand kan erin stemmen.",
                    },
                    "on-no-ballot": {
                        lead: "Stemming op geen enkel stembiljet",
                        text: "Stemming op geen enkel stembiljet — geen enkel gebied heeft deze stemming op zijn stembiljet, dus niemand kan erin stemmen.",
                    },
                    "policy-not-text": {
                        lead: "Stembiljetregel is geen tekst",
                        text: "Stembiljetregel is geen tekst — {{key}} moet tekst zijn, en is {{value}}.",
                    },
                    "policy-unknown": {
                        lead: "Onbekende stembiljetregel",
                        text: "Onbekende stembiljetregel — '{{value}}' is geen geldige {{key}}. Het platform accepteert {{allowed}}.",
                    },
                    "ranked-counted-unranked": {
                        lead: "Rangschikkend stembiljet geteld zonder rangorde",
                        text: "Rangschikkend stembiljet geteld zonder rangorde — een preferentiële stemming wordt geteld met '{{algorithm}}', dat de rangorde van de kiezers negeert.",
                    },
                    "tie-breaking-unknown": {
                        lead: "Onbekende regel bij gelijke stand",
                        text: "Onbekende regel bij gelijke stand — '{{value}}' is geen beleid voor gelijke stand. Het platform accepteert {{allowed}}.",
                    },
                    "unranked-counted-ranked": {
                        lead: "Gewoon stembiljet geteld op rangorde",
                        text: "Gewoon stembiljet geteld op rangorde — een niet-preferentiële stemming wordt geteld met '{{algorithm}}', dat gerangschikte stembiljetten nodig heeft.",
                    },
                    "voting-type-unknown": {
                        lead: "Onbekend stemtype",
                        text: "Onbekend stemtype — '{{value}}' is geen stemtype. Het platform accepteert {{allowed}}.",
                    },
                    "write-in-slots-not-allowed": {
                        lead: "Invulvakken niet toegestaan",
                        text: "Invulvakken niet toegestaan — {{count}} invulvakken staan op een stemming die zelf invullen niet toestaat, waardoor er naamloze opties op het stembiljet komen.",
                    },
                    "write-ins-no-slot": {
                        lead: "Zelf invullen zonder invulvak",
                        text: "Zelf invullen zonder invulvak — zelf een naam invullen is toegestaan en de stemming heeft geen invulvak, dus een kiezer kan nergens een naam typen.",
                    },
                },
                "delivery": {
                    "no-importable": {
                        lead: "Geen importeerbaar archief",
                        text: "Geen importeerbaar archief — deze zip bevat een plan maar niet het archief dat het Beheerportaal importeert, dus het kiezersregister en de bestanden die het noemt zitten er niet in.",
                    },
                },
                "design": {
                    "no-stable-key": {
                        lead: "Stembiljetontwerp zonder sleutel",
                        text: "Stembiljetontwerp zonder sleutel — {{kind}} {{id}} heeft geen naam of externe id, dus de stembiljetontwerpen ervan zijn na een import niet te herkennen.",
                    },
                    "unreadable-style": {
                        lead: "Stembiljetstijl onleesbaar",
                        text: "Stembiljetstijl onleesbaar — de stembiljetstijl van het platform kon niet worden gelezen om de digest van het ontwerp te berekenen: {{reason}}",
                    },
                },
                "election": {
                    "channels-differ": {
                        lead: "Verkiezing en evenement verschillen",
                        text: "Verkiezing en evenement verschillen — {{channels}} wijkt af van die van het evenement, dus de startknoppen voor deze verkiezing zouden niet overeenkomen.",
                    },
                    "grace-disallowed": {
                        lead: "Uitlooptijd uitgeschakeld",
                        text: "Uitlooptijd uitgeschakeld — er is {{seconds}} seconden uitlooptijd ingesteld maar uitlooptijd is niet toegestaan, dus het stemmen sluit op de deadline.",
                    },
                    "grace-negative": {
                        lead: "Negatieve uitlooptijd",
                        text: "Negatieve uitlooptijd — {{value}} seconden is geen tijdsduur.",
                    },
                    "grace-zero": {
                        lead: "Uitlooptijd van nul",
                        text: "Uitlooptijd van nul — een uitlooptijd is toegestaan en duurt nul seconden, dus die is er niet.",
                    },
                    "no-contests": {
                        lead: "Geen stemmingen",
                        text: "Geen stemmingen — niemand stemt in deze verkiezing.",
                    },
                    "revotes-negative": {
                        lead: "Onmogelijk aantal stemmen",
                        text: "Onmogelijk aantal stemmen — {{value}} is geen aantal keren dat een kiezer mag stemmen.",
                    },
                    "setting-unknown": {
                        lead: "Onbekende verkiezingsinstelling",
                        text: "Onbekende verkiezingsinstelling — '{{value}}' is geen geldige {{key}}. Het platform accepteert {{allowed}}.",
                    },
                    "spoil-without-revote": {
                        lead: "Ongeldig maken zonder tweede kans",
                        text: "Ongeldig maken zonder tweede kans — een kiezer mag een uitgebracht stembiljet weggooien en heeft geen tweede poging om het te vervangen.",
                    },
                },
                "event": {
                    "ballot-identity-unknown": {
                        lead: "Onbekende stembiljetidentiteit",
                        text: "Onbekende stembiljetidentiteit — '{{value}}' wordt niet ondersteund. Gebruik voter-id of pseudonym.",
                    },
                    "pseudonym-incompatible": {
                        lead: "Onverenigbare pseudonieminstellingen",
                        text: "Onverenigbare pseudonieminstellingen — {{reason}}. Het platform weigert deze configuratie te importeren.",
                    },
                    "checks-period-invalid": {
                        lead: "Controleperiode niet geldig",
                        text: "Controleperiode niet geldig — de periode waarin kiezers hun uitgebrachte stem kunnen controleren kon niet worden gelezen: {{reason}}",
                    },
                    "no-identifier": {
                        lead: "Geen identificatie",
                        text: "Geen identificatie — elke gegenereerde id wordt ervan afgeleid, dus zonder identificatie kan niets twee keer op dezelfde manier worden opgebouwd.",
                    },
                    "no-name": {
                        lead: "Geen naam",
                        text: "Geen naam — kiezers zien de naam boven het stembiljet, en hij wordt de titel van de inlogpagina.",
                    },
                    "setting-unknown": {
                        lead: "Onbekende evenementinstelling",
                        text: "Onbekende evenementinstelling — '{{value}}' is geen geldige {{key}}. Het platform accepteert {{allowed}}.",
                    },
                },
                "file": {
                    "shared-scanovate-config": {
                        lead: "Gedeelde Scanovate-configuratie",
                        text: "Gedeelde Scanovate-configuratie — een configuratie van de Scanovate-authenticator wordt gedeeld met een andere provider. Geef Scanovate een eigen configuratie voordat u deze exporteert of importeert.",
                    },
                    "cannot-decrypt": {
                        lead: "Kon niet ontsleutelen",
                        text: "Kon niet ontsleutelen — het bestand is versleuteld en ging niet open. Controleer het wachtwoord.",
                    },
                    "checksum-mismatch": {
                        lead: "Niet het verwachte bestand",
                        text: "Niet het verwachte bestand — de SHA-256 komt niet overeen met de opgegeven waarde, dus het is niet het bedoelde bestand. Controleer de checksum of upload het bestand opnieuw.",
                    },
                    "duplicate-name": {
                        lead: "Bestandsnaam twee keer gebruikt",
                        text: "Bestandsnaam twee keer gebruikt — '{{file}}' verwijst naar twee verschillende dingen. Bestanden worden op naam meegestuurd, dus het ene zou stilzwijgend het andere worden.",
                    },
                    "missing": {
                        lead: "Bestand ontbreekt",
                        text: "Bestand ontbreekt — '{{file}}' wordt genoemd en niets hier bevat het. Een lege archiefvermelding laat de import mislukken in plaats van een bestand kwijt te raken.",
                    },
                    "masked-integration-secret": {
                        lead: "Gemaskeerd integratiegeheim",
                        text: "Gemaskeerd integratiegeheim — de Scanovate-configuratie '{{config}}' bevat de plaatshouder van Keycloak (**********) in plaats van het liveness-geheim, dus importeren zou de plaatshouder installeren. Exporteer het evenement opnieuw met integratiegeheimen; een configuratie die Scanovate met een andere authenticator deelt, heeft eerst een eigen configuratie nodig.",
                    },
                    "masked-scanovate-settings": {
                        lead: "Scanovate-instellingen weggelaten",
                        text: "Scanovate-instellingen weggelaten — de Scanovate-configuratie '{{config}}' bevat de plaatshouder van Keycloak (**********) in plaats van deze instellingen: {{settings}}. De server die het evenement exporteerde gebruikt ze niet, dus hun waarden zijn niet meegekomen; ze worden weggelaten en de standaardwaarden van deze server gelden. Controleer de configuratie na het importeren.",
                    },
                    "not-a-bundle": {
                        lead: "Geen export van een verkiezingsevenement",
                        text: "Geen export van een verkiezingsevenement — het bestand is gelezen maar heeft niet de vorm van een export: {{reason}}",
                    },
                    "not-json": {
                        lead: "Geen leesbaar bestand",
                        text: "Geen leesbaar bestand — dit is geen export van een verkiezingsevenement die het platform kan lezen: {{reason}}",
                    },
                    "unreadable-archive": {
                        lead: "Archief onleesbaar",
                        text: "Archief onleesbaar — {{reason}}",
                    },
                    "unused": {
                        lead: "Bestand niet gebruikt",
                        text: "Bestand niet gebruikt — '{{file}}' is aangeleverd en niets noemt het, dus het zou met de levering meegaan en aan niemand worden getoond.",
                    },
                    "version-incompatible": {
                        lead: "Geëxporteerd door een andere versie",
                        text: "Geëxporteerd door een andere versie — het bestand komt van versie {{found}}, die versie {{current}} niet kan importeren.",
                    },
                    "version-major-mismatch": {
                        lead: "Andere hoofdversie",
                        text: "Andere hoofdversie — het bestand komt van versie {{found}}, een andere hoofdversie dan {{current}} van dit platform. Dat verschil blokkeert de import niet en de andere controles van het bestand blijven gelden; instellingen die deze versie niet ondersteunt, worden mogelijk niet geïmporteerd.",
                    },
                },
                "historical": {
                    "sql-column-credentials-required": {
                        lead: "Wachtwoord voor SQL-kolommen ontbreekt",
                        text: "Wachtwoord voor SQL-kolommen ontbreekt — het blad EncryptedSqlColumns noemt versleutelde SQL-kolommen, en om die te lezen zijn het wachtwoord voor SQL-kolommen en de gedeelde IV nodig. Vul beide in.",
                    },
                },
                "identifier": {
                    duplicate: {
                        lead: "Identificatie twee keer gebruikt",
                        text: "Identificatie twee keer gebruikt — '{{identifier}}' wordt al gebruikt door {{first}}. Identificaties zijn uniek binnen het hele verkiezingsevenement, dus de tweede vervangt de eerste in plaats van te worden toegevoegd.",
                    },
                },
                "ivr": {
                    "language-not-spoken": {
                        lead: "Taal niet beschikbaar per telefoon",
                        text: "Taal niet beschikbaar per telefoon — het gesprek spreekt alleen Engels, Frans en Spaans, dus bellers krijgen {{languages}} niet aangeboden.",
                    },
                    "missing-prompts": {
                        lead: "Gespreksteksten ontbreken",
                        text: "Gespreksteksten ontbreken — {{prompts}} hebben geen tekst in '{{language}}', en het telefoonsysteem weigert elk gesprek tot die er is.",
                        lead_one: "Gesprekstekst ontbreekt",
                        text_one:
                            "Gesprekstekst ontbreekt — {{prompts}} heeft geen tekst in '{{language}}', en het telefoonsysteem weigert elk gesprek tot die er is.",
                    },
                },
                "labels": {
                    "in-use": {
                        lead: "Rechtenlabels in gebruik",
                        text: "Rechtenlabels in gebruik — {{labels}}. Alles met een label is verborgen voor elke beheerder zonder dat label, dus wie dit importeert heeft er een op het eigen account nodig, anders toont het Beheerportaal een lege lijst.",
                    },
                },
                "languages": {
                    "default-not-offered": {
                        lead: "Standaardtaal niet aangeboden",
                        text: "Standaardtaal niet aangeboden — '{{chosen}}' staat niet tussen {{offered}}, dus kiezers zouden in plaats daarvan de eerste krijgen.",
                    },
                    "detection-unknown": {
                        lead: "Onbekende taaldetectie",
                        text: "Onbekende taaldetectie — '{{policy}}' is geen beleid dat het platform kent.",
                    },
                    "none": {
                        lead: "Geen talen",
                        text: "Geen talen — het stembiljet valt terug op Engels, wat een vangnet is en geen keuze.",
                    },
                },
                "link": {
                    "area-missing": {
                        lead: "Stembiljetkoppeling naar een ontbrekend gebied",
                        text: "Stembiljetkoppeling naar een ontbrekend gebied — een stemming staat op het stembiljet van een gebied dat niet in dit bestand staat.",
                    },
                    "contest-missing": {
                        lead: "Stembiljetkoppeling naar een ontbrekende stemming",
                        text: "Stembiljetkoppeling naar een ontbrekende stemming — het stembiljet van een gebied noemt een stemming die niet in dit bestand staat.",
                    },
                },
                "logo": {
                    "file-and-link": {
                        lead: "Twee logo's",
                        text: "Twee logo's — dit plan bevat zowel een geüpload logo ('{{file}}') als een link ('{{url}}'). Het bestand wordt meegeleverd; de link wordt genegeerd.",
                    },
                    "file-missing": {
                        lead: "Logobestand ontbreekt",
                        text: "Logobestand ontbreekt — '{{file}}' is als logo opgegeven en niet aangeleverd. Zet het bestand naast de werkmap onder precies die naam.",
                    },
                    "no-bytes": {
                        lead: "Logobestand leeg",
                        text: "Logobestand leeg — '{{file}}' is als logo opgegeven en bevat geen bytes. Een lege archiefvermelding laat de import mislukken in plaats van een afbeelding kwijt te raken.",
                    },
                },
                "material": {
                    "empty-document": {
                        lead: "Materiaal met een leeg document",
                        text: "Materiaal met een leeg document — het zou worden geïmporteerd als een link naar niets. Laat het document helemaal weg voor materiaal zonder bestand.",
                    },
                    "file-missing": {
                        lead: "Materiaalbestand ontbreekt",
                        text: "Materiaalbestand ontbreekt — '{{file}}' wordt hier genoemd en is niet aangeleverd. Zet het bestand naast de werkmap onder precies die naam.",
                    },
                    "file-unused": {
                        lead: "Materiaalbestand niet gebruikt",
                        text: "Materiaalbestand niet gebruikt — '{{file}}' is aangeleverd en geen enkele rij noemt het, dus het zou worden geüpload en aan niemand worden getoond.",
                    },
                    "no-identifier": {
                        lead: "Materiaal zonder identificatie",
                        text: "Materiaal zonder identificatie — de id van het document wordt ervan afgeleid, dus zonder identificatie kan het bestand niet aan de rij worden gekoppeld.",
                    },
                    "tab-off": {
                        lead: "Tabblad Materiaal uitgeschakeld",
                        text: "Tabblad Materiaal uitgeschakeld — dit bestand bevat {{count}} ondersteunende materialen en het tabblad dat ze toont staat uit, dus kiezers zouden ze nooit zien.",
                    },
                    "wrong-event": {
                        lead: "Materiaal van een ander evenement",
                        text: "Materiaal van een ander evenement — dit ondersteunend materiaal hoort bij een ander verkiezingsevenement.",
                    },
                },
                "messages": {
                    "weekly-no-time": {
                        lead: "Een herhaling zonder uur",
                        text: "Een herhaling zonder uur — een bericht wordt elke week herhaald maar zegt niet op welk tijdstip, dus wie het verstuurt moet een uur kiezen dat niemand heeft opgeschreven.",
                    },
                },
                "passwords": {
                    "column-already-there": {
                        lead: "Wachtwoorden twee keer opgegeven",
                        text: "Wachtwoorden twee keer opgegeven — het kiezersregister heeft al een wachtwoordkolom, dus gegenereerde wachtwoorden zouden een tweede antwoord op dezelfde vraag zijn. Verwijder de kolom, of zet het genereren uit.",
                    },
                    "no-characters": {
                        lead: "Wachtwoorden zonder tekens",
                        text: "Wachtwoorden zonder tekens — gegenereerde wachtwoorden hebben minstens één soort teken nodig om uit te bestaan.",
                    },
                    "no-seed": {
                        lead: "Wachtwoorden zonder seed",
                        text: "Wachtwoorden zonder seed — de seed zorgt ervoor dat een nieuwe build dezelfde wachtwoorden oplevert in plaats van nieuwe.",
                    },
                },
                "package": {
                    "companion-of-companion": {
                        lead: "Een eindtest met een begeleidend evenement",
                        text: "Een eindtest met een begeleidend evenement — {{external_id}} heeft de naam van een eindtest en kan dus geen begeleidend evenement declareren.",
                    },
                    "companion-duplicate-role": {
                        lead: "Begeleidend evenement dubbel opgegeven",
                        text: "Begeleidend evenement dubbel opgegeven — de configuratie geeft meer dan één begeleidend {{role}}-evenement op.",
                    },
                    "companion-external-id": {
                        lead: "Onjuiste externe ID van begeleidend evenement",
                        text: "Onjuiste externe ID van begeleidend evenement — het begeleidende evenement moet {{expected}} zijn, en de configuratie zegt {{actual}}.",
                    },
                    "ambiguous-signature-member": {
                        lead: "Onduidelijk ondertekeningsbestand",
                        text: "Onduidelijk ondertekeningsbestand — {{file}} moet de exacte naam van het ondertekeningsbestand hebben en in de hoofdmap van het pakket staan.",
                    },
                    "webauthn-not-enabled": {
                        lead: "Beveiligingssleutelhandtekeningen uitgeschakeld",
                        text: "Beveiligingssleutelhandtekeningen uitgeschakeld — Deze importfunctie is niet ingesteld om de beveiligingssleutels van bevoegde personen te verifiëren. Er is niets geïmporteerd.",
                    },
                    "webauthn-refused": {
                        lead: "Beveiligingssleutelhandtekeningen afgewezen",
                        text: "Beveiligingssleutelhandtekeningen afgewezen — De handtekeningen of goedkeuringen konden niet worden geverifieerd: {{reason}}",
                    },
                    "content-mismatch": {
                        lead: "Pakketinhoud komt niet overeen",
                        text: "Pakketinhoud komt niet overeen — De inhoudshash in het manifest komt niet overeen met de pakketinhoud. Er is niets geïmporteerd.",
                    },
                    "webauthn-not-next": {
                        lead: "Het pakket is niet de volgende revisie",
                        text: "Het pakket is niet de volgende revisie — Dit pakket sluit niet aan op de laatst geïmporteerde revisie van deze configuratie.",
                    },
                    "already-imported": {
                        lead: "Al geïmporteerd",
                        text: "Al geïmporteerd — revisie {{revision}} van deze configuratie is al eerder geïmporteerd; importeer een nieuwere revisie.",
                    },
                    "approval-invalid": {
                        lead: "Goedkeuring telt niet",
                        text: "Goedkeuring telt niet — de goedkeuring van {{name}} kon niet worden geverifieerd: {{reason}}",
                    },
                    "approval-repeated": {
                        lead: "Dezelfde persoon keurde twee keer goed",
                        text: "Dezelfde persoon keurde twee keer goed — {{name}} keurde meer dan eens goed, en telt één keer.",
                    },
                    "approver-key-usage": {
                        lead: "Goedkeurder kan niet ondertekenen",
                        text: "Goedkeurder kan niet ondertekenen — het certificaat van een goedkeurder is niet bedoeld om mee te ondertekenen.",
                    },
                    "bad-signature": {
                        lead: "Handtekening klopt niet",
                        text: "Handtekening klopt niet — de handtekening van het pakket verifieert niet, dus het is na ondertekening gewijzigd of met een andere sleutel ondertekend: {{reason}}",
                    },
                    "content-digest": {
                        lead: "Inhoudsdigest klopt niet",
                        text: "Inhoudsdigest klopt niet — het manifest zegt {{expected}} en de inhoud hasht naar {{actual}}.",
                    },
                    "duplicate-member": {
                        lead: "Bestandsnaam twee keer gebruikt",
                        text: "Bestandsnaam twee keer gebruikt — '{{file}}' komt twee keer voor in {{archive}}, dus twee lezers zouden verschillende bestanden kunnen nemen.",
                    },
                    "file-changed": {
                        lead: "Gewijzigd na ondertekening",
                        text: "Gewijzigd na ondertekening — {{file}} heeft SHA-256 {{actual}}, en het manifest zegt {{expected}}. Er is niets uit het pakket gelezen.",
                    },
                    "file-extra": {
                        lead: "Bestand niet in het manifest",
                        text: "Bestand niet in het manifest — {{file}} zit in het pakket maar is niet ondertekend. Er is niets uit het pakket gelezen.",
                    },
                    "file-missing": {
                        lead: "Ondertekend bestand ontbreekt",
                        text: "Ondertekend bestand ontbreekt — {{file}} staat in het manifest en niet in het pakket. Er is niets uit het pakket gelezen.",
                    },
                    "invalid-time": {
                        lead: "Geen tijdstip",
                        text: "Geen tijdstip — '{{value}}' in het manifest is geen datum en tijd.",
                    },
                    "member-too-large": {
                        lead: "Bestand te groot",
                        text: "Bestand te groot — '{{file}}' in {{archive}} is uitgepakt groter dan de {{limit}} bytes die een bestand mag zijn.",
                    },
                    "nested-too-deep": {
                        lead: "Te diep genest",
                        text: "Te diep genest — '{{file}}' zit in meer zips dan de {{limit}} waarin een bestand genest mag zijn.",
                    },
                    "no-importable": {
                        lead: "Niets te importeren",
                        text: "Niets te importeren — het pakket bevat geen official_election_setup.zip, het archief dat bij het importeren wordt gelezen.",
                    },
                    "report-template-changed": {
                        lead: "Rapportsjabloon gewijzigd",
                        text: "Rapportsjabloon gewijzigd — het sjabloon van het rapport {{report}} is niet het goedgekeurde: de digest is {{actual}}, en de ondertekende configuratie zegt {{expected}}.",
                    },
                    "report-template-missing": {
                        lead: "Rapportsjabloon ontbreekt",
                        text: "Rapportsjabloon ontbreekt — het rapport {{report}} wordt opgemaakt met sjabloon '{{template}}', dat niet in de configuratie staat, dus het ontwerp kan niet worden ondertekend.",
                    },
                    "report-unreadable": {
                        lead: "Rapport kan niet worden ondertekend",
                        text: "Rapport kan niet worden ondertekend — {{message}}",
                    },
                    "revoked-approver": {
                        lead: "Certificaat van goedkeurder ingetrokken",
                        text: "Certificaat van goedkeurder ingetrokken — het certificaat van een goedkeurder is ingetrokken, dus de goedkeuring telt niet.",
                    },
                    "revoked-signer": {
                        lead: "Ondertekeningssleutel ingetrokken",
                        text: "Ondertekeningssleutel ingetrokken — de sleutel die dit pakket ondertekende is ingetrokken, en de pakketten ervan worden geweigerd.",
                    },
                    "rollback": {
                        lead: "Geen nieuwere revisie",
                        text: "Geen nieuwere revisie — revisie {{revision}} is niet nieuwer dan revisie {{last}}, de laatst geïmporteerde.",
                    },
                    "signed-in-the-future": {
                        lead: "In de toekomst ondertekend",
                        text: "In de toekomst ondertekend — volgens het pakket is het ondertekend op {{at}}, en het is nu {{now}}.",
                    },
                    "signer-key-usage": {
                        lead: "Ondertekeningssleutel kan niet ondertekenen",
                        text: "Ondertekeningssleutel kan niet ondertekenen — het certificaat van de sleutel die dit pakket ondertekende is niet bedoeld om mee te ondertekenen.",
                    },
                    "too-few-approvals": {
                        lead: "Te weinig goedkeuringen",
                        text: "Te weinig goedkeuringen — {{count}} geldige goedkeuringen van verschillende personen, en er zijn er {{required}} nodig.",
                    },
                    "too-large": {
                        lead: "Pakket te groot",
                        text: "Pakket te groot — uitgepakt is het groter dan de {{limit}} bytes die een pakket mag zijn: '{{file}}' in {{archive}} gaat eroverheen.",
                    },
                    "too-many-members": {
                        lead: "Te veel bestanden",
                        text: "Te veel bestanden — {{archive}} bevat meer bestanden dan de {{limit}} die een pakket mag bevatten.",
                    },
                    "unhashable-content": {
                        lead: "Inhoud kan niet worden gehasht",
                        text: "Inhoud kan niet worden gehasht — de inhoud van de configuratie kon niet worden weggeschreven om te hashen: {{reason}}",
                    },
                    "unknown-format": {
                        lead: "Onbekend manifestformaat",
                        text: "Onbekend manifestformaat — het manifest heeft formaat '{{format}}', dat deze versie niet kan lezen.",
                    },
                    "unreadable-chain": {
                        lead: "Certificaten van ondertekenaar onleesbaar",
                        text: "Certificaten van ondertekenaar onleesbaar — de certificaatketen van het pakket kon niet worden gelezen: {{reason}}",
                    },
                    "unreadable-manifest": {
                        lead: "Manifest onleesbaar",
                        text: "Manifest onleesbaar — het manifest van het pakket kon niet worden gelezen: {{reason}}",
                    },
                    "unreadable-revocation-list": {
                        lead: "Intrekkingslijst onleesbaar",
                        text: "Intrekkingslijst onleesbaar — een intrekkingslijst kon niet worden gelezen, dus die kan niet worden toegepast: {{reason}}",
                    },
                    "unreadable-trust": {
                        lead: "Vertrouwde certificaten onleesbaar",
                        text: "Vertrouwde certificaten onleesbaar — de instelling {{setting}} kon niet worden gelezen: {{reason}}",
                    },
                    "unreadable-zip": {
                        lead: "Archief onleesbaar",
                        text: "Archief onleesbaar — {{archive}} kon niet als zip worden gelezen: {{reason}}",
                    },
                    "unsigned": {
                        lead: "Pakket niet ondertekend",
                        text: "Pakket niet ondertekend — het heeft geen {{missing}}, en deze installatie importeert alleen ondertekende pakketten.",
                    },
                    "untrusted-approver": {
                        lead: "Goedkeurder niet vertrouwd",
                        text: "Goedkeurder niet vertrouwd — het certificaat van een goedkeurder wordt niet vertrouwd: {{reason}}",
                    },
                    "untrusted-signer": {
                        lead: "Ondertekenaar niet vertrouwd",
                        text: "Ondertekenaar niet vertrouwd — de sleutel die dit pakket ondertekende is er geen die deze installatie vertrouwt: {{reason}}",
                    },
                    "unwritable-manifest": {
                        lead: "Manifest kan niet worden geschreven",
                        text: "Manifest kan niet worden geschreven — het manifest kon niet worden geschreven: {{reason}}",
                    },
                    "needs-clock": {
                        lead: "Geen vertrouwde tijd",
                        text: "Geen vertrouwde tijd — deze controle heeft de eigen klok van het platform nodig, en die is niet meegegeven.",
                    },
                    "no-signing-policy": {
                        lead: "Geen ondertekeningsbeleid",
                        text: "Geen ondertekeningsbeleid — pakketten in formaat 2 hebben het geïnstalleerde ondertekeningsbeleid van de tenant nodig, en deze tenant heeft er geen.",
                    },
                    "mixed-format": {
                        lead: "Gemengd pakketformaat",
                        text: "Gemengd pakketformaat — het formaat van het manifest en de ondertekeningsgegevens komen niet overeen: een manifest in formaat 2 zegt voor wie het ondertekend is, een in formaat 1 niet.",
                    },
                    "wrong-tenant": {
                        lead: "Pakket voor een andere tenant",
                        text: "Pakket voor een andere tenant — het pakket is goedgekeurd en ondertekend voor een andere tenant.",
                    },
                    "policy-changed": {
                        lead: "Ondertekeningsbeleid gewijzigd",
                        text: "Ondertekeningsbeleid gewijzigd — het pakket is goedgekeurd en ondertekend onder een ondertekeningsbeleid dat niet het huidige van deze tenant is.",
                    },
                    "final-signer-role": {
                        lead: "Verkeerde rol voor eindhandtekening",
                        text: "Verkeerde rol voor eindhandtekening — de rol van de eindhandtekening moet final-signer zijn.",
                    },
                    "final-signer-not-enrolled": {
                        lead: "Eindondertekenaar niet ingeschreven",
                        text: "Eindondertekenaar niet ingeschreven — de sleutel die de eindhandtekening zette, is niet ingeschreven voor deze tenant.",
                    },
                    "final-signer-id-mismatch": {
                        lead: "Verkeerde eindondertekenaar genoemd",
                        text: "Verkeerde eindondertekenaar genoemd — het pakket noemt één eindondertekenaar, en de sleutel hoort bij een ander.",
                    },
                    "final-signer-approved": {
                        lead: "Eindondertekenaar keurde ook goed",
                        text: "Eindondertekenaar keurde ook goed — de eindondertekenaar heeft dit pakket ook goedgekeurd, en deze tenant houdt die rollen gescheiden.",
                    },
                    "approval-algorithm": {
                        lead: "Goedkeuringsalgoritme geweigerd",
                        text: "Goedkeuringsalgoritme geweigerd — formaat 2 aanvaardt alleen goedkeuringen gemaakt met RSA-PSS of ECDSA P-256.",
                    },
                    "approval-role-label": {
                        lead: "Goedkeuringsrol is niet approver",
                        text: "Goedkeuringsrol is niet approver — elke goedkeuring in formaat 2 moet de rol approver dragen.",
                    },
                    "approver-id-mismatch": {
                        lead: "Goedkeurderssleutel niet ingeschreven",
                        text: "Goedkeurderssleutel niet ingeschreven — de sleutel van een goedkeuring is niet ingeschreven voor de genoemde ondertekenaar, of voor deze tenant.",
                    },
                    "approver-role": {
                        lead: "Ondertekenaar mag niet goedkeuren",
                        text: "Ondertekenaar mag niet goedkeuren — een goedkeuring komt van iemand die niet als goedkeurder is ingeschreven.",
                    },
                    "duplicate-signer": {
                        lead: "Dezelfde persoon keurde twee keer goed",
                        text: "Dezelfde persoon keurde twee keer goed — één ingeschreven persoon keurde meer dan eens goed, met verschillende certificaten; iedereen keurt één keer goed.",
                    },
                    "downgrade-refused": {
                        lead: "Pakket in formaat 1 geweigerd",
                        text: "Pakket in formaat 1 geweigerd — deze tenant importeert alleen pakketten in formaat 2.",
                    },
                    "companion-display-name": {
                        lead: "Naamachtervoegsel onjuist",
                        text: "Naamachtervoegsel onjuist — de naam van een ERT-evenement eindigt op ERT, die van een eindtest heeft geen achtervoegsel.",
                    },
                    "companion-census-missing": {
                        lead: "ERT-evenement zonder kiezerslijst",
                        text: "ERT-evenement zonder kiezerslijst — het ERT-evenement heeft een eigen synthetische kiezerslijst in het pakket nodig; het wordt nooit met de officiële kiezers geïmporteerd.",
                    },
                    "companion-census-unexpected": {
                        lead: "Eindtest noemt een kiezerslijst",
                        text: "Eindtest noemt een kiezerslijst — een eindtestevenement gebruikt de officiële kiezerslijst en kan dus geen eigen lijst noemen.",
                    },
                    "companion-census-member": {
                        lead: "Pad van ERT-kiezerslijst ongeldig",
                        text: "Pad van ERT-kiezerslijst ongeldig — de ERT-kiezerslijst moet een relatief pad naar een bestand in het pakket zijn.",
                    },
                    "companion-census-digest": {
                        lead: "Hash van ERT-kiezerslijst ongeldig",
                        text: "Hash van ERT-kiezerslijst ongeldig — de hash van de ERT-kiezerslijst moet uit 64 hexadecimale tekens in kleine letters bestaan.",
                    },
                    "companion-census-digest-mismatch": {
                        lead: "Hash van ERT-kiezerslijst wijkt af",
                        text: "Hash van ERT-kiezerslijst wijkt af — de ERT-kiezerslijst in het pakket heeft een andere hash dan voor het ERT-evenement is ondertekend.",
                    },
                    "companion-census-absent": {
                        lead: "ERT-kiezerslijst ontbreekt",
                        text: "ERT-kiezerslijst ontbreekt — de kiezerslijst van het ERT-evenement is geen ondertekend bestand van het pakket.",
                    },
                    "companion-census-ambiguous": {
                        lead: "ERT-kiezerslijst dubbel genoemd",
                        text: "ERT-kiezerslijst dubbel genoemd — de kiezerslijst van het ERT-evenement komt overeen met meer dan één ondertekend bestand van het pakket.",
                    },
                },
                "ert": {
                    "roster-missing": {
                        lead: "Geen synthetische ERT-kiezers",
                        text: "Geen synthetische ERT-kiezers — het ERT-evenement heeft testkiezers nodig: Voters-rijen met ert = TRUE, area_name en authorized-election-ids. Echte kiezers zijn nooit de lijst ervan.",
                    },
                    "roster-without-event": {
                        lead: "ERT-kiezers zonder ERT-evenement",
                        text: "ERT-kiezers zonder ERT-evenement — het plan bevat synthetische ERT-kiezers maar declareert geen ERT-evenement; ze worden geweigerd in plaats van met het officiële evenement geïmporteerd.",
                    },
                },
                "plan": {
                    "not-a-plan": {
                        lead: "Geen verkiezingsplan",
                        text: "Geen verkiezingsplan — het bestand kon niet als plan worden gelezen: {{error}}",
                    },
                    "saved-by-newer-version": {
                        lead: "Opgeslagen door een nieuwere versie",
                        text: "Opgeslagen door een nieuwere versie — {{saved}} tegenover {{supported}}. Als je het hier opent, gaat stilzwijgend verloren wat die versie heeft toegevoegd.",
                    },
                    "unreadable": {
                        lead: "Plan onleesbaar",
                        text: "Plan onleesbaar — {{error}}",
                    },
                },
                "project-tasks": {
                    "bad-kind": {
                        lead: "Onbekend taaktype",
                        text: "Onbekend taaktype — het type is task of milestone.",
                    },
                    "member-invalid": {
                        lead: "Bestand met projecttaken geweigerd",
                        text: "Bestand met projecttaken geweigerd — de projecttaken van het pakket doorstonden hun controles niet: {{message}}",
                    },
                    "required-column": {
                        lead: "Takenkolom ontbreekt of komt dubbel voor",
                        text: "Takenkolom ontbreekt of komt dubbel voor — het tabblad ProjectTasks heeft elk van id, kind, title, start, end precies één keer nodig.",
                    },
                    "text-required": {
                        lead: "Taakwaarde is geen tekst",
                        text: "Taakwaarde is geen tekst — cellen in ProjectTasks moeten tekst zijn. Schrijf datums als ISO 8601-tijdstempels met een offset, zoals 2027-03-01T09:00:00+01:00, zodat het rekenblad ze niet in datums omzet.",
                    },
                    "too-many": {
                        lead: "Te veel projecttaken",
                        text: "Te veel projecttaken — {{message}}. Verdeel het werk over minder taken.",
                    },
                    "unheaded-data": {
                        lead: "Taakgegevens zonder kop",
                        text: "Taakgegevens zonder kop — {{message}}. Geef die kolom een kop of maak hem leeg.",
                    },
                    "unknown-column": {
                        lead: "Onbekende ProjectTasks-kolom",
                        text: "Onbekende ProjectTasks-kolom — het tabblad ProjectTasks heeft alleen de kolommen id, kind, title, start, end. Hernoem of verwijder deze.",
                    },
                    "unreadable": {
                        lead: "Projecttaken onleesbaar",
                        text: "Projecttaken onleesbaar — {{message}}",
                    },
                },
                "reports": {
                    "duplicate": {
                        lead: "Rapport twee keer ingesteld",
                        text: "Rapport twee keer ingesteld — het rapport {{report}} is meer dan eens ingesteld voor dezelfde verkiezing.",
                    },
                    "no-copies": {
                        lead: "Geen exemplaren",
                        text: "Geen exemplaren — het rapport {{report}} is ingesteld om geen exemplaren af te drukken. Stel er minstens één in.",
                    },
                    "template-type-mismatch": {
                        lead: "Sjabloon van een ander type",
                        text: "Sjabloon van een ander type — het rapport {{report}} gebruikt sjabloon '{{template}}', dat een sjabloon van type {{template_type}} is.",
                    },
                    "unknown-election": {
                        lead: "Onbekende verkiezing",
                        text: "Onbekende verkiezing — het rapport {{report}} gaat over verkiezing '{{election}}', die dit plan niet heeft.",
                    },
                    "unknown-template": {
                        lead: "Onbekend sjabloon",
                        text: "Onbekend sjabloon — het rapport {{report}} gebruikt sjabloon '{{template}}', dat het tabblad Templates van de werkmap niet heeft.",
                    },
                    "unsupported-format": {
                        lead: "Formaat niet beschikbaar",
                        text: "Formaat niet beschikbaar — het rapport {{report}} kan niet als {{format}} worden gemaakt.",
                    },
                },
                "schedule": {
                    "closes-before-opens": {
                        lead: "Sluit voordat het opent",
                        text: "Sluit voordat het opent — het stemmen zou nooit open zijn.",
                    },
                    "crosses-daylight-saving": {
                        lead: "Valt over een klokwisseling",
                        text: "Valt over een klokwisseling — de periode is een uur langer of korter dan de tijden doen vermoeden.",
                    },
                    "key-ceremony-not-first": {
                        lead: "Sleutelceremonie te laat",
                        text: "Sleutelceremonie te laat — de verkiezingssleutel moet bestaan voordat er een stem mee kan worden versleuteld.",
                    },
                    "tally-ceremony-too-early": {
                        lead: "Telceremonie te vroeg",
                        text: "Telceremonie te vroeg — ze zou stemmen tellen die nog niet zijn uitgebracht.",
                    },
                    "window-incomplete": {
                        lead: "Stemperiode onvolledig",
                        text: "Stemperiode onvolledig — de periode moet handmatig worden geopend of gesloten in het Beheerportaal.",
                    },
                },
                "scanovate": {
                    "credentials-included": {
                        lead: "Bestanden bevatten inloggegevens",
                        text: "Bestanden bevatten inloggegevens — de werkmap en de afgeleide plan-/importbestanden bevatten inloggegevens uit de realm, inclusief het echte Scanovate-geheim. Houd deze bestanden privé en versleuteld tijdens opslag en overdracht; deel ze alleen met beheerders die deze dienst mogen configureren.",
                    },
                },
                "signing": {
                    "duplicate-action": {
                        lead: "Twee regels voor één actie",
                        text: "Twee regels voor één actie — '{{action}}' heeft meer dan één ondertekeningsregel. Houd er één.",
                    },
                    "signatures-out-of-range": {
                        lead: "Handtekeningen buiten bereik",
                        text: "Handtekeningen buiten bereik — de regel voor '{{action}}' moet tussen {{min}} en {{max}} handtekeningen vragen.",
                    },
                    "expiry-out-of-range": {
                        lead: "Vervaltijd buiten bereik",
                        text: "Vervaltijd buiten bereik — een '{{action}}'-verzoek moet na 1 tot 525.600 minuten (een jaar) vervallen, of nooit.",
                    },
                    "export-unreadable": {
                        lead: "Onleesbare ondertekeningsinstellingen",
                        text: "Onleesbare ondertekeningsinstellingen — de ondertekeningsregels of certificaatcontroles van de export zijn onleesbaar, dus de import zou ze weigeren.",
                    },
                    "unknown-column": {
                        lead: "Onbekende ondertekeningskolom",
                        text: "Onbekende ondertekeningskolom — een ondertekeningsblad heeft een kolom die het niet definieert. Hernoem of verwijder die, zodat geen instelling ongemerkt terugvalt op de standaardwaarde.",
                    },
                    "checks-not-one-row": {
                        lead: "Controles niet in één rij",
                        text: "Controles niet in één rij — het blad SigningChecks moet precies één rij bevatten.",
                    },
                    "matrix-unreadable": {
                        lead: "Onleesbare goedkeuringsmatrix",
                        text: "Onleesbare goedkeuringsmatrix — de ApprovalMatrix-cel is geen geldige JSON.",
                    },
                    "matrix-not-one-cell": {
                        lead: "Matrix niet in één cel",
                        text: "Matrix niet in één cel — het blad ApprovalMatrix moet één rij met één matrix-cel bevatten.",
                    },
                    "not-a-number": {
                        lead: "Geen geheel getal",
                        text: "Geen geheel getal — een ondertekeningsinstelling die handtekeningen, minuten of revisies telt, moet een geheel getal zijn.",
                    },
                    "row-unreadable": {
                        lead: "Onleesbare ondertekeningsrij",
                        text: "Onleesbare ondertekeningsrij — een ondertekeningsrij heeft een waarde die het platform niet accepteert, zoals een onbekende actie.",
                    },
                    "trust-not-carried": {
                        lead: "Certificaatvertrouwen niet meegenomen",
                        text: "Certificaatvertrouwen niet meegenomen — het geopende archief bevatte '{{member}}', dat de Architect niet meeneemt. Handtekeningen die ervan afhangen kunnen mislukken tot het via de geautoriseerde certificaatconfiguratie van het platform is hersteld.",
                    },
                    "manual-verification-profile-conflict": {
                        lead: "Conflicterend ondertekeningsprofiel",
                        text: "Conflicterend ondertekeningsprofiel — dit profiel zou ‘{{action}}’ vervangen. De regel is niet gewijzigd. Open het plan zonder het conflicterende profiel om verder te bewerken.",
                    },
                    "manual-verification-receiver-required": {
                        lead: "Compatibele ontvanger vereist",
                        text: "Compatibele ontvanger vereist — deze ontvanger kan ‘{{action}}’ niet afdwingen. De regel blijft in de werkmap en het plan staan. Gebruik een Architect en ontvanger die ondertekening van handmatige verificatie ondersteunen om een levering te maken.",
                    },
                },
                "threshold": {
                    "above-trustees": {
                        lead: "Drempel te hoog",
                        text: "Drempel te hoog — {{threshold}} van de {{trustees}} sleutelhouders zijn vereist, wat niet haalbaar is. De sleutel zou worden gegenereerd en de uitslag zou nooit kunnen worden ontsleuteld.",
                    },
                    "one": {
                        lead: "Drempel van één",
                        text: "Drempel van één — elke sleutelhouder kan de telling in zijn eentje openen, wat de lijst ook zegt — dezelfde garantie als één sleutelhouder, en helemaal geen tegen die persoon.",
                    },
                    "zero": {
                        lead: "Drempel van nul",
                        text: "Drempel van nul — de telling kan zonder enige sleutelhouder worden geopend.",
                    },
                },
                "trustee": {
                    "email-malformed": {
                        lead: "Geen e-mailadres",
                        text: "Geen e-mailadres — '{{email}}' ziet er niet uit als een e-mailadres.",
                    },
                    "no-email": {
                        lead: "Sleutelhouder zonder adres",
                        text: "Sleutelhouder zonder adres — zo wordt die uitgenodigd voor de sleutelceremonie.",
                    },
                    "no-name": {
                        lead: "Sleutelhouder zonder naam",
                        text: "Sleutelhouder zonder naam — de importeur koppelt de leden van de sleutelceremonie op naam aan de sleutelhouders die al in de tenant zijn ingericht, en een lege naam wordt stilzwijgend een lid dat niet bestaat.",
                    },
                },
                "trustees": {
                    "none": {
                        lead: "Geen sleutelhouders",
                        text: "Geen sleutelhouders — een verkiezingssleutel moet door minstens twee mensen worden beheerd. Met één kan die persoon elk stembiljet in zijn eentje ontsleutelen, en dat is juist wat de versleuteling moet voorkomen.",
                    },
                    "only-one": {
                        lead: "Slechts één sleutelhouder",
                        text: "Slechts één sleutelhouder — een verkiezingssleutel moet door minstens twee mensen worden beheerd. Met één kan die persoon elk stembiljet in zijn eentje ontsleutelen, en dat is juist wat de versleuteling moet voorkomen.",
                    },
                },
                "voter": {
                    "area-unknown": {
                        lead: "Gebied van kiezer onbekend",
                        text: "Gebied van kiezer onbekend — niets heet '{{area}}'. Kiezers worden op naam aan hun gebied gekoppeld, dus deze kiezer zou geen stembiljet krijgen. Kopieer de naam van het gebied in plaats van hem opnieuw te typen.",
                    },
                    "duplicate-username": {
                        lead: "Gebruikersnaam twee keer gebruikt",
                        text: "Gebruikersnaam twee keer gebruikt — '{{username}}' staat ook op rij {{first}}. Twee kiezers met dezelfde gebruikersnaam worden één account, en deze zou de andere zonder melding vervangen.",
                    },
                    "no-area": {
                        lead: "Kiezer zonder gebied",
                        text: "Kiezer zonder gebied — het gebied bepaalt welk stembiljet een kiezer krijgt, en de build weigert een registerrij zonder gebied.",
                    },
                    "no-username": {
                        lead: "Kiezer zonder gebruikersnaam",
                        text: "Kiezer zonder gebruikersnaam — daarmee logt de kiezer in en daarvan wordt het account afgeleid.",
                    },
                },
                "voters": {
                    "duplicate-column": {
                        lead: "Kolom twee keer opgegeven",
                        text: "Kolom twee keer opgegeven — twee kolommen stellen allebei '{{column}}' in. Houd er maar één.",
                    },
                    "unreadable-row": {
                        lead: "Rij onleesbaar",
                        text: "Rij onleesbaar — rij {{row}} kon niet worden gelezen: {{reason}}",
                    },
                    "vote-weight-misspelled": {
                        lead: "Kolom stemgewicht verkeerd gespeld",
                        text: "Kolom stemgewicht verkeerd gespeld — '{{column}}' wordt niet herkend. De kolom heet precies '{{expected}}', anders telt elke kiezer met gewicht 1.",
                    },
                    "vote-weight-not-a-number": {
                        lead: "Stemgewicht is geen getal",
                        text: "Stemgewicht is geen getal — '{{value}}' op rij {{row}} moet een geheel getal tussen 1 en {{max}} zijn.",
                    },
                    "vote-weight-out-of-range": {
                        lead: "Stemgewicht buiten bereik",
                        text: "Stemgewicht buiten bereik — {{value}} op rij {{row}} moet tussen {{min}} en {{max}} liggen.",
                    },
                },
                "configuration-signing": {
                    "invalid-stored-policy": {
                        lead: "Onleesbaar ondertekeningsbeleid",
                        text: "Onleesbaar ondertekeningsbeleid — het opgeslagen ondertekeningsbeleid van deze tenant is ongeldig, dus er wordt niets geïmporteerd tot een beheerder een geldig beleid opslaat.",
                    },
                    "no-package-roots": {
                        lead: "Geen hoofdcertificaten voor pakketten",
                        text: "Geen hoofdcertificaten voor pakketten — handtekeningen zijn verplicht, maar er is geen certificaatautoriteit ingesteld voor de ondertekeningssleutel van de organisatie.",
                    },
                    "no-staff-roots": {
                        lead: "Geen hoofdcertificaten voor goedkeurders",
                        text: "Geen hoofdcertificaten voor goedkeurders — goedkeuringen zijn verplicht, maar er is geen certificaatautoriteit ingesteld voor de certificaten van goedkeurders.",
                    },
                    "too-many-approvals": {
                        lead: "Te veel goedkeuringen vereist",
                        text: "Te veel goedkeuringen vereist — een tenant kan hoogstens 16 goedkeuringen vereisen.",
                    },
                    "no-approvals": {
                        lead: "Geen goedkeuringen vereist",
                        text: "Geen goedkeuringen vereist — handtekeningen zijn verplicht, maar goedkeuringen niet, dus een pakket heeft alleen de eindhandtekening nodig.",
                    },
                    "not-only-certificates": {
                        lead: "Niet alleen certificaten",
                        text: "Niet alleen certificaten — de vertrouwde hoofdcertificaten mogen alleen PEM-certificaten bevatten; al het andere, vooral een privésleutel, wordt geweigerd.",
                    },
                    "not-a-ca": {
                        lead: "Hoofdcertificaat is geen CA",
                        text: "Hoofdcertificaat is geen CA — een vertrouwd hoofdcertificaat moet een certificaatautoriteit zijn.",
                    },
                    "root-expired": {
                        lead: "Hoofdcertificaat verlopen",
                        text: "Hoofdcertificaat verlopen — een vertrouwd hoofdcertificaat is verlopen en kan geen handtekening meer staven.",
                    },
                    "root-not-yet-valid": {
                        lead: "Hoofdcertificaat nog niet geldig",
                        text: "Hoofdcertificaat nog niet geldig — de geldigheid van een vertrouwd hoofdcertificaat is nog niet begonnen.",
                    },
                },
                "signing-policy": {
                    "unreadable": {
                        lead: "Onleesbaar beleidsbestand",
                        text: "Onleesbaar beleidsbestand — het bestand met het ondertekeningsbeleid kan niet worden gelezen als het ondertekeningsbeleid van een tenant.",
                    },
                    "no-tenant": {
                        lead: "Beleid zonder tenant",
                        text: "Beleid zonder tenant — het bestand met het ondertekeningsbeleid moet zijn tenant vermelden.",
                    },
                    "not-v2": {
                        lead: "Beleid is niet formaat 2",
                        text: "Beleid is niet formaat 2 — deze pagina heeft een ondertekeningsbeleid nodig dat pakketten in formaat 2 vereist.",
                    },
                },
                "request": {
                    "unreadable": {
                        lead: "Onleesbaar goedkeuringsverzoek",
                        text: "Onleesbaar goedkeuringsverzoek — het bestand met het goedkeuringsverzoek kan niet worden gelezen.",
                    },
                    "unreadable-approvals": {
                        lead: "Onleesbare goedkeuringen",
                        text: "Onleesbare goedkeuringen — een of meer goedkeuringsbestanden kunnen niet worden gelezen.",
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
            optionPrimary: "{{option}} · primair",
            optionDetail: "{{countries}} · {{name}}",
            dateTimeZone: "{{dateTime}} {{zone}}",
            myTime: "{{dateTime}} {{zone}} · mijn tijd",
            placeTime: "{{dateTime}} {{zone}} · {{place}}",
            voterDateTimeZone: "{{dateTime}} {{zoneName}}",
            onThisDevice: "Op dit apparaat: {{dateTime}}",
            gap: "{{dateTime}} bestaat niet in {{city}} omdat de klok vooruit gaat. Het wordt uitgevoerd op de getoonde tijd.",
            overlap: "{{dateTime}} komt twee keer voor in {{city}}. De eerste wordt gebruikt.",
        },
    },
}

export default dutchTranslation
