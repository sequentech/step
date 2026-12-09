// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
const englishTranslation = {
    translations: {
        404: {
            title: "Page not found",
            subtitle: "The page you are looking for does not exist",
        },
        homeScreen: {
            step1: "Step 1: Import your ballot",
            description1:
                "To continue, please import the encrypted ballot data  provided in the Voting Portal:",
            importBallotHelpDialog: {
                title: "Information: Import your ballot",
                ok: "OK",
                content:
                    "To continue, please import the encrypted ballot data  provided in the Voting Portal.",
            },
            step2: "Step 2: Insert your ballot ID",
            description2: "Please type in the ballot ID provided in the Voting Portal:",
            ballotIdHelpDialog: {
                title: "Information: Your ballot ID",
                ok: "OK",
                content:
                    "Please type in the Ballot ID the Voting Portal showed you, eight characters such as QR9T-1M51. Upper or lower case and the dash do not matter.",
            },
            startButton: "Browse file",
            dragDropOption: "Or drag and drop it here",
            importErrorDescription:
                "There was a problem importing the auditable ballot. Did you choose  the right file?",
            importErrorMoreInfo: "More info",
            importErrorTitle: "Error",
            ciphertextErrorTitle: "Ballot verification failed",
            ciphertextErrorDescription:
                "The ciphertext in this auditable ballot is not the encryption of the plaintext and randomness it contains. The ballot cannot be trusted.",
            verificationErrorTitle: "Ballot verification failed",
            unpublishedStyleErrorDescription:
                "This auditable ballot does not match any ballot published for this election event, so it cannot be verified.",
            unavailableStyleErrorDescription:
                "The ballots published for this election event could not be loaded, so this auditable ballot cannot be verified yet. Please try again.",
            styleErrorDescription:
                "The ballot style in this auditable ballot is not the one published for the election: its public key or its contests and candidates differ, or it is not published. The ballot cannot be trusted.",
            voterSignatureErrorDescription:
                "This election event requires every ballot to carry its voter's signature and voter credential, and this auditable ballot lacks one of them. The ballot cannot be trusted.",
            legacyBallotWarning:
                "This auditable ballot uses an older ballot format whose Ballot ID does not cover the ballot style. Its Ballot ID cannot confirm that the ballot was encrypted with the published election key.",
            useSampleLink: "Use a sample ballot",
            nextButton: "Next",
            ballotIdLabel: "Ballot ID",
            ballotIdPlaceholder: "Type in your Ballot ID, e.g. QR9T-1M51",
            fileUploaded: "Uploaded",
        },
        confirmationScreen: {
            ballotIdTitle: "Ballot ID",
            ballotIdDescription:
                "Below, the verifier shows the Ballot ID of the decoded ballot and the one you provided.",
            ballotIdError: "Doesn’t match the decoded Ballot ID",
            decodedBallotId: "Decoded Ballot ID",
            decodedBallotIdHelpDialog: {
                title: "Information: Decoded Ballot ID",
                ok: "OK",
                content:
                    "This is the Ballot ID of the Auditable Ballot file you provided, the same one the Voting Portal showed for this ballot.",
            },
            yourBallotId: "The Ballot ID you provided",
            userBallotIdHelpDialog: {
                title: "Information: The Ballot ID you provided",
                ok: "OK",
                content:
                    "This is the Ballot ID you typed in the previous step and that you collected from the Voting Portal.",
            },
            backButton: "Back",
            printButton: "Print",
            finishButton: "Verified",
            verifySelectionsTitle: "Verify your ballot selections",
            verifySelectionsDescription:
                "The following ballot selections have been decoded from the ballot you imported. Please review them and ensure that they match the selections you made in the Voting Portal.  If your selections don't match, please contact the election authorities...",
            verifySelectionsHelpDialog: {
                title: "Information: Verify your ballot selections",
                ok: "OK",
                content:
                    "The following ballot selections have been decoded from the ballot you imported. Please review them and ensure that they match the selections you made in the Voting Portal.  If your selections don't match, please contact the election authorities...",
            },
            markedInvalid: "Ballot explicitly marked invalid",
            points_one: "({{count}} Point)",
            // `_many` is selected only in es/cat/fr, for exact multiples of a million. English never
            // selects it, but the other bundles are typed `TranslationType = typeof englishTranslation`,
            // so the key has to be declared here before they can carry it.
            points_many: "({{count}} Points)",
            points_other: "({{count}} Points)",
            contestNotFound: "Contest not found: {{contestId}}",
            declineToVote: "Declined to vote",
            blankBallot: "Blank ballot",
            acclamationDescription:
                "This contest was decided by acclamation. Its candidates are elected without a vote, so no option can be selected and no vote is recorded for it.",
            voterSignatureValid: "Voter signature: valid",
            voterCredentialValid:
                "Voter credential: valid, issued by the event's published credential issuer",
            voterCredentialDescription:
                "In this election event, the Voting Portal signs each ballot with a non-exportable browser key, and the credential binds that key to a voter of the event. The credential names the voter only by an event-scoped hash, so it does not show who the voter is.",
        },
        footer: {
            poweredBy: "Powered by <1></1>",
        },
        errors: {
            encoding: {
                notEnoughChoices: "Not enough choices to decode",
                writeInChoiceOutOfRange: "Write-in choice out of range: {{index}}",
                writeInNotEndInZero: "Write in doesn't end on 0",
                bytesToUtf8Conversion:
                    "Error converting write-in from bytes to UTF-8 string: {{errorMessage}}",
                ballotTooLarge: "Ballot larger than expected",
                duplicatedSelection: "The same choice was selected more than once",
                blankBallotWithSelections: "Ballot marked as blank but the contest has selections",
            },
            explicit: {
                notAllowed: "Ballot marked explicitly invalid but the contest doesn't allow it",
            },
        },
    },
}

export type TranslationType = typeof englishTranslation

export default englishTranslation
