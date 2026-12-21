<#--
 SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
 SPDX-License-Identifier: AGPL-3.0-only
-->
<script>
// The UI receives only the presentation policies it implements, never the realm attribute map.
window.kcContext.sequent = {
    loginValidationPolicy: "${(realm.attributes['login-validation-policy']!'BROWSER')?js_string}",
    loginHintUsernamePolicy: "${(realm.attributes['loginHintUsernamePolicy']!'EDITABLE')?js_string}",
    voterAccessibilitySettingsPolicy: "${(realm.attributes['voter-accessibility-settings-policy']!'disabled')?js_string}",
    audioInstructionsPolicy: "${(realm.attributes['audio-instructions-policy']!'disabled')?js_string}"<#if msg("loginCustomCss") != "loginCustomCss">,
    loginCustomCss: decodeHtmlEntities("${msg("loginCustomCss")?js_string}")</#if>
};
<#if courier??>
window.kcContext.courier = "${courier?string?js_string}";
</#if>
<#-- The registration form's settings, which Keycloakify can't read from the data model. -->
<#if profile??>
window.kcContext.sequentRegistration = {
    <#if formMode?? && formMode?is_string>formMode: "${formMode?js_string}",</#if>
    credentialFieldPosition: "${(realm.attributes['credential-field-position']!'LAST')?js_string}",
    hiddenAttributes: [<#list hiddenProfileAttributes![] as name>decodeHtmlEntities("${name?js_string}")<#sep>, </#list>],
    lockedAttributes: [<#list loginHintReadOnlyAttributes![] as name>decodeHtmlEntities("${name?js_string}")<#sep>, </#list>]
};
</#if>
<#-- What the voter submitted in the channel choice, when the form comes back with errors. -->
<#if register?? && register.formData??>
window.kcContext.messagingFormData = {
<#list ["sequent.otp-channel", "sequent.second-factor", "sequent.whatsapp-number", "sequent.viber-number", "sequent.message-consent"] as field>
<#if (register.formData[field])?? && register.formData[field]?is_string>
    "${field}": decodeHtmlEntities("${register.formData[field]?js_string}"),
</#if>
</#list>
};
</#if>
<#-- The approved opt-in to show Email's consent before the submit button. deferred-registration-
     user-creation sends it only when every server-side condition holds; anything unreadable leaves
     it out, so the consent stays with the channel choice. -->
<#if messagingConsentPlacementJson?? && messagingConsentPlacementJson?is_string>
try {
    window.kcContext.messagingConsentPlacement = JSON.parse(decodeHtmlEntities("${messagingConsentPlacementJson?js_string}"));
} catch (error) {
    delete window.kcContext.messagingConsentPlacement;
}
</#if>
<#-- Fields without a value are listed too. -->
<#if (rejectReason?? && rejectReason?is_string) || mismatchedFields??>
window.kcContext.enrollmentOutcome = {
    <#if rejectReason?? && rejectReason?is_string>reason: decodeHtmlEntities("${rejectReason?js_string}"),</#if>
    mismatchedFields: [<#if mismatchedFields??><#list mismatchedFields?keys as name>{name: decodeHtmlEntities("${name?js_string}"), value: <#if mismatchedFields[name]??>decodeHtmlEntities("${mismatchedFields[name]?js_string}")<#else>null</#if>}<#sep>, </#list></#if>]
};
</#if>
<#-- Where the client starts, for the public enrollment link of the iPad notice. -->
<#if (scanovate?? || code_id??) && client?? && client.baseUrl?? && client.baseUrl?is_string>
window.kcContext.clientBaseUrl = decodeHtmlEntities("${client.baseUrl?js_string}");
</#if>
<#-- Keys only known at run time: the voter's document type and the attributes read from it. -->
<#assign scanovateKeys = []>
<#if scanovate?? && scanovate.documentType??>
<#assign scanovateKeys = scanovateKeys + ["scanovateDocumentType." + scanovate.documentType]>
</#if>
<#if documentType?? && documentType?is_string>
<#assign scanovateKeys = scanovateKeys + ["scanovateDocumentType." + documentType]>
</#if>
<#if error?? && error?is_string>
<#assign scanovateKeys = scanovateKeys + [error]>
</#if>
<#if rejectReason?? && rejectReason?is_string>
<#assign scanovateKeys = scanovateKeys + [rejectReason]>
</#if>
<#if storedAttributes??>
<#list storedAttributes as attribute>
<#if attribute.key??>
<#assign scanovateKeys = scanovateKeys + [attribute.key]>
</#if>
</#list>
</#if>
<#-- The names of the authenticator apps the set-up page lists, as Keycloak's bundles have them. -->
<#assign authenticatorAppKeys = []>
<#if enrollmentAuthenticatorApp?? && enrollmentAuthenticatorApp.applications??>
<#list enrollmentAuthenticatorApp.applications as application>
<#if application?is_string>
<#assign authenticatorAppKeys = authenticatorAppKeys + [application]>
</#if>
</#list>
</#if>
<#list [
    "loginAccountTitle", "doLogIn", "username", "usernameOrEmail", "email", "password",
    "rememberMe", "doForgotPassword", "noAccount", "doRegister", "doSubmit", "languages",
    "doContinue", "identity-provider-login-label",
    "system.version", "system.hash",
    "otpDigit", "otpCodeLabel",
    "invalidCredentialsMessage", "messageOtp.auth.title", "messageOtp.otl.title",
    "messageOtp.auth.address", "messageOtp.auth.instructionBoth",
    "messageOtp.auth.codeProgress", "messageOtp.auth.codeNext", "messageOtp.auth.codeLast",
    "messageOtp.auth.instructionSms", "messageOtp.auth.instructionEmail", "messageOtp.auth.ttlTime",
    "messageOtp.auth.resend.button", "messageOtp.auth.resend.timer", "messageOtp.otl.address",
    "messageOtp.otl.instructionBoth", "messageOtp.otl.instructionSms", "messageOtp.otl.instructionEmail",
    "messageOtp.otl.ttlTime", "messageOtp.otl.resend.button", "messageOtp.otl.resend.timer",
    "messageChannel.EMAIL", "messageChannel.SMS", "messageChannel.WHATSAPP",
    "messageChannel.VIBER", "messageChannel.MESSENGER",
    "messageOtp.auth.sentTo", "messageOtp.auth.sentToChannel", "messageOtp.auth.openApp",
    "messageOtp.auth.tooManyAttempts", "messageOtp.auth.restart", "messageOtp.auth.neutralSent",
    "messageOtp.delivery.unknown", "messageOtp.delivery.failed",
    "messageOtp.delivery.failedCode", "messageOtp.delivery.retry",
    "messageOtp.messenger.title", "messageOtp.messenger.ifMessenger",
    "messageOtp.messenger.intro", "messageOtp.messenger.introPage",
    "messageOtp.messenger.connect",
    "messageOtp.messenger.connectHelp", "messageOtp.messenger.open",
    "messageOtp.messenger.step1", "messageOtp.messenger.step2", "messageOtp.messenger.step3",
    "messageOtp.messenger.scanStep1", "messageOtp.messenger.scanStep2",
    "messageOtp.messenger.scanStep3", "messageOtp.messenger.getStarted",
    "messageOtp.messenger.scan", "messageOtp.messenger.check",
    "messageOtp.messenger.pending", "messageOtp.messenger.codeSent", "messageOtp.messenger.expired",
    "messageOtp.messenger.reconnect",
    "messageOtp.pending.channel", "messageOtp.pending.channelAddress",
    "messageOtp.pending.reference", "messageOtp.pending.copyReference",
    "messageOtp.pending.referenceCopied",
    "messaging.channelChoice.label", "messaging.channelChoice.help",
    "messaging.number.WHATSAPP", "messaging.number.VIBER", "messaging.number.help",
    "messaging.consent",
    "forgotPassword.success.contact.message",
    "resetAppOtp.auth.enterContactTitle", "resetAppOtp.auth.sendCodeButton",
    "resetAppOtp.auth.enterOtpTitle", "resetAppOtp.auth.sentToContact",
    "resetAppOtp.auth.changeContact", "resetAppOtp.auth.verifyButton",
    "resetAppOtp.auth.resendTextPrefix.question", "resetAppOtp.auth.ttlTime",
    "resetAppOtp.auth.resend.timer", "resetAppOtp.auth.resend.button.link",
    "resetAppOtp.auth.error.invalidInput", "resetAppOtp.auth.error.sendError",
    "resetAppOtp.auth.error.resendTimer", "resetAppOtp.auth.error.codeExpired",
    "resetAppOtp.auth.error.codeInvalid", "resetAppOtp.auth.error.maxReceiverReuse",
    "resetAppOtp.auth.error.invalidCountry",
    "scanovateStepEyebrow", "scanovateStepVerifyIdentity", "scanovateStepConfirm",
    "scanovateProgressLabel", "scanovateDocumentGeneric",
    "scanovateDocumentType.philippinePassport", "scanovateDocumentType.driversLicense",
    "scanovateDocumentType.philSysID", "scanovateDocumentType.iBP",
    "scanovateDocumentType.seamanBook", "scanovateIntroTitle", "scanovateIntroLead",
    "scanovateIntroDocumentBothSides", "scanovateIntroDocumentFrontSide",
    "scanovateIntroDocumentHint", "scanovateIntroFace", "scanovateIntroFaceHint",
    "scanovateIntroVideo", "scanovateIntroVideoHint", "scanovateIntroBeforeTitle",
    "scanovateIntroTipLight", "scanovateIntroTipCoverings", "scanovateIntroTipDocument",
    "scanovateIntroPrivacy", "scanovateIntroStart", "scanovateCameraStarting",
    "scanovateCameraDeniedTitle", "scanovateCameraDeniedText", "scanovateCameraNotFoundTitle",
    "scanovateCameraNotFoundText", "scanovateCameraInUseTitle", "scanovateCameraInUseText",
    "scanovateInsecureContextTitle", "scanovateInsecureContextText", "scanovateCameraFailedTitle",
    "scanovateCameraFailedText", "scanovateAnalyzerFailedTitle", "scanovateAnalyzerFailedText",
    "scanovateTryAgain",
    "scanovateBackToStart", "scanovateCaptureFrontTitle", "scanovateCaptureBackTitle",
    "scanovateCaptureFaceTitle", "scanovateCaptureVideoTitle", "scanovateCaptureCounter",
    "scanovateCaptureFrontHeading", "scanovateCaptureFrontText", "scanovateCaptureBackHeading",
    "scanovateCaptureBackText", "scanovateCaptureFaceHeading", "scanovateCaptureFaceText",
    "scanovateCaptureVideoHeading", "scanovateCaptureVideoText", "scanovateChipFront",
    "scanovateChipBack", "scanovateChipFace", "scanovateCaptureSecure", "scanovateTakePhoto",
    "scanovateStop", "scanovateHelp", "scanovateCaptured", "scanovateRecording",
    "scanovateRecordingStatus", "scanovateStepDone", "scanovateStepCurrent",
    "scanovateGuideLoading", "scanovateGuidePlaceDocument", "scanovateGuideTurnDocument",
    "scanovateGuideDocumentTooFar", "scanovateGuideDocumentTooClose",
    "scanovateGuideDocumentNotAligned", "scanovateGuideDocumentTilted", "scanovateGuideTooDark",
    "scanovateGuideDocumentTooBright",
    "scanovateGuideSunglasses", "scanovateGuideFaceCovered",
    "scanovateGuideGlare", "scanovateGuideDocumentBlurry", "scanovateGuideDocumentHoldStill",
    "scanovateGuidePlaceFace", "scanovateGuideMultipleFaces", "scanovateGuideFaceTooFar",
    "scanovateGuideFaceTooClose", "scanovateGuideFaceOffCenter", "scanovateGuideTurnToCamera",
    "scanovateGuideFaceTooBright", "scanovateGuideFaceBlurry", "scanovateGuideFaceHoldStill",
    "scanovateGuideHoldDocument", "scanovateGuideRecording", "scanovateGuideKeepInView",
    "scanovateGuideCaptured", "scanovateHelpTitle", "scanovateHelpDocumentSurface",
    "scanovateHelpDocumentCorners", "scanovateHelpDocumentGlare", "scanovateHelpDocumentLight",
    "scanovateHelpShutter", "scanovateHelpFaceLevel", "scanovateHelpFaceCoverings",
    "scanovateHelpFaceLight", "scanovateHelpFaceAlone", "scanovateHelpVideoDocument",
    "scanovateHelpVideoFace", "scanovateHelpVideoStill", "scanovateHelpClose",
    "scanovateStopTitle", "scanovateStopText", "scanovateStopConfirm", "scanovateStopCancel",
    "scanovateDocumentStepTitle", "scanovateDocumentStepLead", "scanovateDocumentFrameTitle",
    "scanovateUseFrontCamera", "scanovateUseRearCamera",
    "scanovateFaceStepTitle", "scanovateFaceStepLead", "scanovateFaceFrameTitle",
    "scanovateIPadTip", "scanovateIPadTipClose", "scanovateIPadOtherDevice", "scanovateIPadLead", "scanovateIPadQrLabel",
    "scanovateDesktopSiteTitle", "scanovateDesktopSiteText", "scanovateDesktopSiteMenu",
    "scanovateDesktopSiteSettings", "scanovateDesktopSitePortrait", "scanovateDesktopSiteCheck",
    "scanovateDesktopSiteContinue", "scanovateIPadChromeTitle", "scanovateIPadChromeText",
    "scanovateIPadChromeMenu", "scanovateIPadChromeCheck", "scanovateIPadChromeTip",
    "scanovateFaceRetryTitle", "scanovateFaceRetryText",
    "scanovateCameraDismissedTitle", "scanovateCameraDismissedText",
    "scanovateHoldingStepTitle", "scanovateHoldingStepLead", "scanovateHoldingCameraLabel",
    "scanovateHoldingPhotoLabel", "scanovateHoldingKeepStill", "scanovateHoldingCountdown",
    "scanovateHoldingProgress", "scanovateHoldingRetake", "scanovateHoldingUse",
    "scanovateHoldingClose", "scanovateHoldingSwitchCamera", "scanovateHoldingSwitchFailed",
    "scanovateHoldingSwitching",
    "scanovateUploadProblemTitle", "scanovateUploadProblemText",
    "scanovateCameraProblemTitle", "scanovateCameraProblemText", "scanovateSessionExpiredTitle",
    "scanovateSessionExpiredText", "scanovateStartAgainTitle", "scanovateStartAgainText",
    "scanovateClosedTitle", "scanovateClosedText", "scanovateProblemTitle", "scanovateProblemText",
    "scanovateCheckingScanned",
    "scanovateCheckingTitle", "scanovateCheckingLead",
    "scanovateCheckingVerifying", "scanovateCheckingReading", "scanovateErrorHeading",
    "scanovateErrorFinalHeading", "scanovateErrorTipsTitle", "scanovateTipLight",
    "scanovateTipCorners", "scanovateTipSteady", "scanovateTipValidDocument",
    "scanovateTipFaceUncovered", "scanovateTipLookAtCamera", "scanovateTipSameDocument",
    "scanovateTipCheckDetails", "scanovateTipConnection", "scanovateTipWait",
    "scanovateAttemptsLeft", "scanovateAttemptsLeftOne", "scanovateSupportReferenceLabel",
    "scanovateCopy", "scanovateCopyReference", "scanovateCopied", "scanovateCopyFailed",
    "scanovateInternalError", "scanovateVerificationFailedError",
    "scanovateDocumentAuthenticationError", "scanovateDocumentUnreadableError",
    "scanovateAttributesError",
    "scanovateScoringError", "scanovateMaxRetriesError", "scanovateCaptureInvalidError",
    "scanovateLivenessError", "scanovateLivenessFailedTitle", "scanovateLivenessFailedText",
    "scanovateLivenessExpiredTitle", "scanovateLivenessExpiredText", "scanovateStartOver",
    "scanovateUploadFailedTitle", "scanovateUploadFailedText", "scanovateCaptureExpiredTitle",
    "scanovateCaptureExpiredText",
    "scanovateCheckingReceivedLiveness", "scanovateLivenessChecking",
    "scanovateFaceMismatchError", "scanovateFaceNotFoundError",
    "scanovateConfirmTitle", "scanovateConfirmLead", "scanovateConfirmDocument",
    "scanovateConfirmSubmit", "scanovateConfirmRetry", "scanovateConfirmNone",
    "scanovateConfirmReviewHint", "scanovateConfirmReviewed", "dateOfBirth",
    "sequent.read-only.id-card-number",
    "registerTitle", "backToLogin", "passwordConfirm", "showPassword", "hidePassword",
    "requiredFields", "enrollmentStepDetails", "enrollmentPasswordStrength",
    "enrollmentOutcomeEnrolled", "enrollmentOutcomeUnderReview", "enrollmentOutcomeRejected",
    "enrollmentOutcomeValidated", "registerFinishTitle", "registerFinishMessage",
    "registerFinishManualTitle", "registerFinishManualMessage", "registerFinishRejectedTitle",
    "registerFinishRejectedMessage", "rejectReasonListItems", "messageFinishTitle",
    "messageFinish", "pageExpiredMsg2", "doClickHere", "empty",
    "loginTotpType", "loginTotp.totp", "loginTotpAlgorithm", "loginTotpDigits", "loginTotpInterval"
] + scanovateKeys + authenticatorAppKeys as key>
<#if msg(key) != key>
window.kcContext["x-keycloakify"].messages["${key}"] = decodeHtmlEntities("${msg(key)?js_string}");
</#if>
</#list>
</script>
