// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.node.ObjectNode;
import jakarta.ws.rs.core.MultivaluedMap;
import java.io.IOException;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.text.Normalizer;
import java.time.LocalDate;
import java.util.ArrayList;
import java.util.Collection;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.BiFunction;
import java.util.function.Function;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.Authenticator;
import org.keycloak.events.EventBuilder;
import org.keycloak.headers.SecurityHeadersProvider;
import org.keycloak.models.AuthenticationExecutionModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.representations.userprofile.config.UPAttribute;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.keycloak.userprofile.UserProfileProvider;
import sequent.keycloak.authenticator.EnrollmentDocumentPolicy;
import sequent.keycloak.authenticator.StepBack;
import sequent.keycloak.authenticator.diagnostics.ScanovateDiagnostics;
import sequent.keycloak.authenticator.diagnostics.ScanovateDiagnostics.ConfigComponent;
import sequent.keycloak.scanovate_authenticator.DocumentLivenessClient.DocumentLivenessOutcome;
import sequent.keycloak.scanovate_authenticator.DocumentLivenessClient.DocumentLivenessResult;
import sequent.keycloak.scanovate_authenticator.FaceMatchClient.FaceComparison;
import sequent.keycloak.scanovate_authenticator.FaceMatchClient.FaceMatchOutcome;
import sequent.keycloak.scanovate_authenticator.OnPremSessions.SessionResult;
import sequent.keycloak.voter_enrollment.IdentityMethod;
import sequent.keycloak.voter_enrollment.LookupAndUpdateUser;
import sequent.keycloak.voter_enrollment.Utils;

/**
 * Verifies the voter's identity with the Scanovate services hosted on premise, integrated as
 * Scanovate documents them. Nothing is sent to any third party.
 *
 * <p>The voter goes through the services' own capture pages, which Keycloak's page embeds one after
 * the other: OCR scans their document, and Liveness Plus checks that they are a live person in
 * front of the camera. Each service starts its session with a one-time token issued by Keycloak and
 * posts its result to Keycloak server to server, see {@link OnPremSessions}: the voter's browser
 * never carries a verdict.
 *
 * <p>Unless its {@link HoldingPhotoPolicy} is {@link HoldingPhotoPolicy#NONE}, the voter then takes
 * a photo of themselves holding their document on Keycloak's page, which uploads it with a one-time
 * token, see {@link HoldingPhotos}.
 *
 * <p>Keycloak checks the photo of the document OCR read with Document Liveness, which tells a
 * physical document from one shown on a screen or, with its other checks, printed or edited. It
 * then compares the portrait OCR read from the document, and the photo holding it, with the live
 * face, using Face Match, validates what OCR read against the configured rules, and stores the
 * extracted attributes as auth notes for the voter to confirm.
 *
 * <p>Only a verification this step completed, and the voter confirmed when there was something to
 * confirm, sets the {@link LookupAndUpdateUser#IDENTITY_METHOD} note to {@link
 * IdentityMethod#VERIFIED}. Starting over, a retry, a failure or an error removes it.
 */
@JBossLog
public class ScanovateAuthenticator implements Authenticator {
  static final String CASE_ID_NOTE = "scanovate-case-id";
  static final String LIVENESS_TOKEN_NOTE = "scanovate-liveness-token";
  static final String OCR_TOKEN_NOTE = "scanovate-ocr-token";
  static final String HOLDING_TOKEN_NOTE = "scanovate-holding-token";
  static final String ATTEMPTS_NOTE = "scanovate-attempts";

  /**
   * The case whose read attributes await the voter's confirmation. Unlike the status note, a form
   * can't set it.
   */
  static final String CONFIRMATION_CASE_NOTE = "scanovate-confirmation-case";

  static final String FORM_ACTION_PARAM = "action";
  static final String USER_STATUS_VERIFIED = "VERIFIED";
  static final String CONFIRMATION_FORM = "scanovate-confirmation.ftl";
  static final String ERROR_FORM = "scanovate-error.ftl";
  static final String CAPTURE_FORM = "scanovate-capture.ftl";
  static final String FTL_ERROR = "error";
  static final String FTL_CODE_ID = "code_id";
  static final String FTL_CAN_RETRY = "canRetry";
  static final String FTL_STORED_ATTRIBUTES = "storedAttributes";
  static final String FTL_DOCUMENT_TYPE = "documentType";
  static final String FTL_ATTEMPTS_LEFT = "attemptsLeft";
  static final String FTL_MAX_ATTEMPTS = "maxAttempts";
  static final String FTL_SCANOVATE = "scanovate";
  static final String FTL_OCR = "ocr";
  static final String FTL_LIVENESS = "liveness";
  static final String FTL_HOLDING = "holding";
  static final String FTL_DOCUMENT_CAMERA = "documentCamera";
  static final String FTL_PAGE_URL = "url";
  static final String FTL_UPLOAD_TOKEN = "token";
  static final String FTL_HOLDING_SECONDS = "seconds";
  static final String FTL_LIVENESS_RESULT = "livenessResult";
  static final String EVENT_ERROR = "scanovate_verification_failed";
  static final String EVENT_DETAIL_ERROR = "scanovate_error";
  static final String EVENT_DETAIL_CASE_ID = "scanovate_case_id";
  static final String EVENT_DETAIL_FACE_MATCH_DOCUMENT = "scanovate_face_match_document";
  static final String EVENT_DETAIL_FACE_MATCH_HOLDING = "scanovate_face_match_holding";
  static final String EVENT_DETAIL_DOCUMENT_LIVENESS = "scanovate_document_liveness";
  static final String OCR_TYPE_PARAM = "ocr_type";

  /** Attributes of the confirmation page the voter must check: read with less certainty. */
  static final String FTL_REVIEW_ATTRIBUTES = "reviewAttributes";

  /** Attributes of the confirmation page the document confirms it doesn't have. */
  static final String FTL_NONE_ATTRIBUTES = "noneAttributes";

  /** Tier of the viz-ocr reading of the middle name ({@code A}, {@code B} or {@code C}). */
  static final String MIDDLE_NAME_OCR_TIER_NOTE = "middleNameOcrTier";

  /** Whether viz-ocr read a middle name: {@code true}, {@code false} or {@code unknown}. */
  static final String MIDDLE_NAME_OCR_PRESENT_NOTE = "middleNameOcrPresent";

  /** Where the middle name comes from: {@code ocr} or {@code voter_typed}. */
  static final String MIDDLE_NAME_SOURCE_NOTE = "middleNameSource";

  static final String SOURCE_OCR = "ocr";
  static final String SOURCE_VOTER_TYPED = "voter_typed";

  /** How a voter or a registry writes that there is no middle name. */
  static final Set<String> NO_MIDDLE_NAME = Set.of("", "_", "-", "N/A", "NA");

  /** The attribute the middle name is stored as when no viz-ocr rule names another. */
  static final String MIDDLE_NAME_ATTRIBUTE = "middleName";

  private final BiFunction<OnPremService, KeycloakSession, OnPremSessions> sessionsFactory;
  private final Function<FaceMatchSettings, FaceMatchClient> faceMatchFactory;
  private final Function<DocumentLivenessSettings, DocumentLivenessClient> documentLivenessFactory;
  private final Function<KeycloakSession, HoldingPhotos> holdingFactory;
  private final VizOcrClient vizOcr;
  private final EarlyVizReads earlyReads;

  /** The realms and document types already warned about a missing viz-ocr store rule. */
  private final Set<String> missingVizRuleWarnings = ConcurrentHashMap.newKeySet();

  public ScanovateAuthenticator() {
    this(
        ScanovateAuthenticator::defaultSessions,
        ScanovateAuthenticator::defaultFaceMatch,
        ScanovateAuthenticator::defaultDocumentLiveness,
        ScanovateAuthenticator::defaultHolding,
        VizOcrClient.fromEnv(System::getenv));
  }

  ScanovateAuthenticator(
      BiFunction<OnPremService, KeycloakSession, OnPremSessions> sessionsFactory,
      Function<FaceMatchSettings, FaceMatchClient> faceMatchFactory,
      Function<DocumentLivenessSettings, DocumentLivenessClient> documentLivenessFactory,
      Function<KeycloakSession, HoldingPhotos> holdingFactory) {
    this(
        sessionsFactory,
        faceMatchFactory,
        documentLivenessFactory,
        holdingFactory,
        VizOcrClient.disabled());
  }

  ScanovateAuthenticator(
      BiFunction<OnPremService, KeycloakSession, OnPremSessions> sessionsFactory,
      Function<FaceMatchSettings, FaceMatchClient> faceMatchFactory,
      Function<DocumentLivenessSettings, DocumentLivenessClient> documentLivenessFactory,
      Function<KeycloakSession, HoldingPhotos> holdingFactory,
      VizOcrClient vizOcr) {
    this(
        sessionsFactory,
        faceMatchFactory,
        documentLivenessFactory,
        holdingFactory,
        vizOcr,
        EarlyVizReads.SHARED);
  }

  ScanovateAuthenticator(
      BiFunction<OnPremService, KeycloakSession, OnPremSessions> sessionsFactory,
      Function<FaceMatchSettings, FaceMatchClient> faceMatchFactory,
      Function<DocumentLivenessSettings, DocumentLivenessClient> documentLivenessFactory,
      Function<KeycloakSession, HoldingPhotos> holdingFactory,
      VizOcrClient vizOcr,
      EarlyVizReads earlyReads) {
    this.earlyReads = earlyReads;
    this.sessionsFactory = sessionsFactory;
    this.faceMatchFactory = faceMatchFactory;
    this.documentLivenessFactory = documentLivenessFactory;
    this.holdingFactory = holdingFactory;
    this.vizOcr = vizOcr;
  }

  static FaceMatchClient defaultFaceMatch(FaceMatchSettings settings) {
    return new FaceMatchClient(
        new JdkHttpTransport(),
        settings.url(),
        ScanovateAuthenticatorFactory.DEFAULT_MAX_RETRIES,
        Thread::sleep);
  }

  static DocumentLivenessClient defaultDocumentLiveness(DocumentLivenessSettings settings) {
    return new DocumentLivenessClient(
        new JdkHttpTransport(),
        settings.url(),
        ScanovateAuthenticatorFactory.DEFAULT_MAX_RETRIES,
        Thread::sleep);
  }

  static OnPremSessions defaultSessions(OnPremService service, KeycloakSession session) {
    return new OnPremSessions(service, new SingleUseSessionStore(session), Thread::sleep);
  }

  static HoldingPhotos defaultHolding(KeycloakSession session) {
    return new HoldingPhotos(new SingleUseSessionStore(session));
  }

  /** The settings of the services for the voter's document type. */
  record Services(
      OnPremSettings onPrem,
      OcrSettings ocr,
      FaceMatchSettings faceMatch,
      DocumentLivenessSettings documentLiveness,
      HoldingPhotoPolicy holding,
      int holdingSeconds,
      DocumentCamera documentCamera,
      PageLanguages pageLanguages) {}

  @Override
  public void authenticate(AuthenticationFlowContext context) {
    Map<String, String> config = config(context);
    buildEventDetails(context);

    UserModel user = context.getUser();
    String statusAttribute = userStatusNote(config);
    if (user != null
        && statusAttribute != null
        && USER_STATUS_VERIFIED.equals(user.getFirstAttribute(statusAttribute))) {
      // The attribute isn't proof of a verification in this session: no identity method.
      log.info("authenticate: user already verified");
      context.getAuthenticationSession().removeAuthNote(LookupAndUpdateUser.IDENTITY_METHOD);
      context.success();
      return;
    }
    showCaptureOrStart(context);
  }

  @Override
  public void action(AuthenticationFlowContext context) {
    buildEventDetails(context);
    MultivaluedMap<String, String> formData = context.getHttpRequest().getDecodedFormParameters();
    if (StepBack.requested(formData) && StepBack.toPreviousStep(context)) {
      return;
    }
    Optional<FormAction> formAction = FormAction.fromValue(formData.getFirst(FORM_ACTION_PARAM));

    if (formAction.isEmpty()) {
      showCaptureOrStart(context);
      return;
    }
    switch (formAction.get()) {
      case CONFIRM -> confirm(context);
      case RETRY -> {
        log.infov(
            "record: start over of case {0}: {1}",
            ScanovateDiagnostics.caseId(
                context.getAuthenticationSession().getAuthNote(CASE_ID_NOTE)),
            ScanCamera.device(formData));
        startVerification(context);
      }
      case CAPTURE -> capture(context);
    }
  }

  /** Shows the pending capture again, such as on a page refresh, or starts a new one. */
  private void showCaptureOrStart(AuthenticationFlowContext context) {
    if (context.getAuthenticationSession().getAuthNote(CASE_ID_NOTE) == null) {
      startVerification(context);
      return;
    }
    settings(context).ifPresent(settings -> showCapture(context, settings));
  }

  private void startVerification(AuthenticationFlowContext context) {
    Map<String, String> config = config(context);
    if (attempts(context) >= maxAttempts(config)) {
      log.warn("startVerification: maximum attempts reached, not starting a new capture");
      showError(context, ScanovateError.MAX_RETRIES, false);
      return;
    }
    clearVerification(context);
    context
        .getAuthenticationSession()
        .setAuthNote(ScanovateDiagnostics.ATTEMPT_NOTE, UUID.randomUUID().toString());
    buildEventDetails(context);
    Optional<Services> settings = settings(context);
    if (settings.isEmpty()) {
      return;
    }
    String caseId = UUID.randomUUID().toString();
    context.getAuthenticationSession().setAuthNote(CASE_ID_NOTE, caseId);
    log.infov("startVerification: started capture {0}", caseId);
    showCapture(context, settings.get());
  }

  /**
   * Reads the settings of the services for the voter's document type. Otherwise, shows a non
   * retryable error and returns empty.
   */
  private Optional<Services> settings(AuthenticationFlowContext context) {
    diagnostic(context, "stage", "configuration");
    Map<String, String> config = config(context);
    String docType = documentType(config, context.getAuthenticationSession());
    ConfigComponent component = ConfigComponent.LIVENESS;
    try {
      OnPremSettings onPrem = OnPremSettings.fromConfig(config);
      component = ConfigComponent.FACE_MATCH;
      FaceMatchSettings faceMatch = FaceMatchSettings.fromConfig(config, docType);
      component = ConfigComponent.DOCUMENT_LIVENESS;
      DocumentLivenessSettings documentLiveness = DocumentLivenessSettings.fromConfig(config);
      component = ConfigComponent.OCR;
      OcrSettings ocr = OcrSettings.fromConfig(config, docType);
      component = ConfigComponent.CAPTURE;
      HoldingPhotoPolicy holding = HoldingPhotoPolicy.fromConfig(config);
      int holdingSeconds =
          OnPremSettings.positiveInt(
              config,
              ScanovateAuthenticatorFactory.HOLDING_SECONDS,
              ScanovateAuthenticatorFactory.DEFAULT_HOLDING_SECONDS);
      return Optional.of(
          new Services(
              onPrem,
              ocr,
              faceMatch,
              documentLiveness,
              holding,
              holdingSeconds,
              DocumentCamera.fromConfig(config),
              PageLanguages.fromConfig(config)));
    } catch (ScanovateException e) {
      configurationFailure(context, component);
      showError(context, ScanovateError.INTERNAL, false);
      return Optional.empty();
    }
  }

  /**
   * Shows the capture page, which embeds the capture pages of OCR and then of Liveness Plus, and
   * then takes the holding photo if the policy asks for it. Issues a new token for each, replacing
   * any earlier one.
   */
  private void showCapture(AuthenticationFlowContext context, Services services) {
    Map<String, String> config = config(context);
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    String caseId = authSession.getAuthNote(CASE_ID_NOTE);
    int maxAttempts = maxAttempts(config);
    Map<String, String> ocrParameters = new LinkedHashMap<>();
    ocrParameters.put(OCR_TYPE_PARAM, services.ocr().ocrType());
    Map<String, String> livenessParameters = new LinkedHashMap<>();
    pageLanguage(context, services.pageLanguages())
        .ifPresent(
            language -> {
              ocrParameters.put(PageLanguages.PARAMETER, language);
              livenessParameters.put(PageLanguages.PARAMETER, language);
            });
    Map<String, Object> capture = new LinkedHashMap<>();
    capture.put(FTL_DOCUMENT_TYPE, documentTypeName(documentType(config, authSession)));
    capture.put(FTL_ATTEMPTS_LEFT, attemptsLeft(context, maxAttempts));
    capture.put(FTL_MAX_ATTEMPTS, maxAttempts);
    capture.put(FTL_DOCUMENT_CAMERA, services.documentCamera().pageValue());
    earlyReads.discard(authSession.getAuthNote(OCR_TOKEN_NOTE));
    capture.put(
        FTL_OCR,
        page(context, services.onPrem(), OnPremService.OCR, OCR_TOKEN_NOTE, caseId, ocrParameters));
    // The OCR result callback starts the middle name read, see EarlyVizReads.
    earlyReads.expect(
        authSession.getAuthNote(OCR_TOKEN_NOTE),
        owner(authSession),
        documentType(config, authSession),
        vizOcr);
    capture.put(
        FTL_LIVENESS,
        page(
            context,
            services.onPrem(),
            OnPremService.LIVENESS,
            LIVENESS_TOKEN_NOTE,
            caseId,
            livenessParameters));
    HoldingPhotos photos = holdingFactory.apply(context.getSession());
    photos.discard(authSession.getAuthNote(HOLDING_TOKEN_NOTE));
    authSession.removeAuthNote(HOLDING_TOKEN_NOTE);
    if (services.holding() == HoldingPhotoPolicy.REQUIRED) {
      String token = photos.create();
      authSession.setAuthNote(HOLDING_TOKEN_NOTE, token);
      capture.put(
          FTL_HOLDING,
          Map.of(
              FTL_PAGE_URL,
              holdingUrl(context),
              FTL_UPLOAD_TOKEN,
              token,
              FTL_HOLDING_SECONDS,
              services.holdingSeconds(),
              FTL_LIVENESS_RESULT,
              Map.of(
                  FTL_PAGE_URL,
                  resourceUrl(context, IdentityVerificationResource.LIVENESS_RESULT_PATH),
                  FTL_UPLOAD_TOKEN,
                  authSession.getAuthNote(LIVENESS_TOKEN_NOTE))));
    }

    // Keycloak only lets its pages embed its own origin: the services' pages may be on another
    SecurityHeadersProvider headers =
        context.getSession().getProvider(SecurityHeadersProvider.class);
    if (headers != null) {
      headers.options().allowFrameSrc(services.onPrem().origin());
    }
    context.challenge(
        EnrollmentDocumentPolicy.forRegistrationRoute(
            context,
            context
                .form()
                .setAttribute(FTL_SCANOVATE, capture)
                .setAttribute(StepBack.ATTRIBUTE, StepBack.available(context))
                .createForm(CAPTURE_FORM)));
  }

  /**
   * Root-relative URL of the holding photo upload, so that the page uploads to its own origin,
   * whatever reverse proxy serves it.
   */
  private static String holdingUrl(AuthenticationFlowContext context) {
    return resourceUrl(context, IdentityVerificationResource.HOLDING_PATH);
  }

  /** Root-relative URL of an endpoint of {@link IdentityVerificationResource}. */
  private static String resourceUrl(AuthenticationFlowContext context, String path) {
    String base = context.getUriInfo().getBaseUri().getRawPath();
    return (base.endsWith("/") ? base : base + "/")
        + "realms/"
        + URLEncoder.encode(context.getRealm().getName(), StandardCharsets.UTF_8)
            .replace("+", "%20")
        + "/"
        + IdentityVerificationResourceFactory.PROVIDER_ID
        + "/"
        + path;
  }

  /** The capture page of a service, with a new token for the case. */
  /** The language of the services' pages for this voter, when the pages have it. */
  private Optional<String> pageLanguage(AuthenticationFlowContext context, PageLanguages pages) {
    if (pages.isEmpty()) {
      return Optional.empty();
    }
    return pages.of(context.getSession().getContext().resolveLocale(context.getUser()));
  }

  private Map<String, Object> page(
      AuthenticationFlowContext context,
      OnPremSettings settings,
      OnPremService service,
      String tokenNote,
      String caseId,
      Map<String, String> parameters) {
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    OnPremSessions sessions = sessionsFactory.apply(service, context.getSession());
    sessions.discard(authSession.getAuthNote(tokenNote));
    String token =
        sessions.create(caseId, settings.secret(), InjectionCheckPolicy.of(context.getRealm()));
    authSession.setAuthNote(tokenNote, token);
    return Map.of(FTL_PAGE_URL, settings.pageUrl(service, caseId, token, parameters));
  }

  private void capture(AuthenticationFlowContext context) {
    String ocrToken = context.getAuthenticationSession().getAuthNote(OCR_TOKEN_NOTE);
    try {
      capture(context, ocrToken);
    } finally {
      earlyReads.discard(ocrToken);
    }
  }

  /** The auth session and tab an early read belongs to. */
  private static String owner(AuthenticationSessionModel authSession) {
    return authSession.getParentSession().getId() + "/" + authSession.getTabId();
  }

  private void capture(AuthenticationFlowContext context, String ocrToken) {
    Map<String, String> config = config(context);
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    String caseId = authSession.getAuthNote(CASE_ID_NOTE);
    if (caseId == null) {
      log.warn("capture: no capture in progress, starting a new one");
      startVerification(context);
      return;
    }
    context.getEvent().detail(EVENT_DETAIL_CASE_ID, caseId);
    Optional<Services> services = settings(context);
    if (services.isEmpty()) {
      return;
    }

    diagnostic(context, "stage", "ocr");
    Optional<SessionResult> document =
        result(context, services.get().onPrem(), OnPremService.OCR, OCR_TOKEN_NOTE);
    if (document.isEmpty()) {
      return;
    }
    recordOcrStatus(context, document.get());
    log.infov(
        "record: ocr camera of case {0}: {1}",
        ScanovateDiagnostics.caseId(caseId),
        ScanCamera.describe(context.getHttpRequest().getDecodedFormParameters()));
    if (!document.get().passed()) {
      log.warnv(
          "capture: the document of {0} could not be read, status={1}",
          ScanovateDiagnostics.caseId(caseId),
          ScanovateDiagnostics.status(document.get().status()));
      failAttempt(context, ScanovateError.DOCUMENT_UNREADABLE.messageKey());
      return;
    }
    if (!documentIsPhysical(
        context, services.get().documentLiveness(), document.get().document().orElseThrow())) {
      return;
    }

    diagnostic(context, "stage", "liveness");
    Optional<SessionResult> liveness =
        result(context, services.get().onPrem(), OnPremService.LIVENESS, LIVENESS_TOKEN_NOTE);
    if (liveness.isEmpty()) {
      return;
    }
    diagnostic(context, "liveness_status", ScanovateDiagnostics.status(liveness.get().status()));
    diagnostic(context, "liveness_passed", Boolean.toString(liveness.get().passed()));
    if (!liveness.get().injectionPassed()) {
      diagnostic(context, "liveness_injection", liveness.get().injection());
      diagnostic(context, "liveness_injection_score", liveness.get().injectionScore());
      diagnostic(context, "injection_policy", liveness.get().injectionPolicy().value());
    }
    if (!liveness.get().passed()) {
      log.warnv(
          "capture: liveness of {0} did not pass, status={1}",
          ScanovateDiagnostics.caseId(caseId),
          ScanovateDiagnostics.status(liveness.get().status()));
      failAttempt(context, ScanovateError.LIVENESS_FAILED.messageKey());
      return;
    }

    FaceMatchClient client = faceMatchFactory.apply(services.get().faceMatch());
    byte[] face = liveness.get().face().orElseThrow();
    if (!facesMatch(
        context,
        client,
        services.get().faceMatch(),
        document.get().face().orElseThrow(),
        face,
        EVENT_DETAIL_FACE_MATCH_DOCUMENT)) {
      return;
    }
    if (services.get().holding() == HoldingPhotoPolicy.REQUIRED
        && !holdingPhotoMatches(context, client, services.get().faceMatch(), face)) {
      return;
    }
    readDocument(
        context,
        document.get().reading().orElseThrow(),
        document.get().document().orElseThrow(),
        ocrToken);
  }

  /**
   * Checks with Document Liveness that the photo OCR read the document from shows a physical
   * document, recording the lowest probability of its checks in the event. Otherwise, shows the
   * error and returns false.
   */
  private boolean documentIsPhysical(
      AuthenticationFlowContext context, DocumentLivenessSettings settings, byte[] photo) {
    diagnostic(context, "stage", "document_liveness");
    String caseId = context.getAuthenticationSession().getAuthNote(CASE_ID_NOTE);
    DocumentLivenessResult result;
    try {
      result =
          documentLivenessFactory
              .apply(settings)
              .check(photo, settings.pipelines(), settings.calibration());
    } catch (IOException e) {
      serviceFailure(context, e);
      showError(context, ScanovateError.INTERNAL, true);
      return false;
    }
    DocumentLivenessOutcome outcome = result.outcome(settings.minProbability());
    if (outcome != DocumentLivenessOutcome.NOT_CHECKED) {
      context
          .getEvent()
          .detail(
              EVENT_DETAIL_DOCUMENT_LIVENESS,
              ScanovateDiagnostics.score(result.lowestProbability()));
    }
    log.infov("capture: document liveness of {0}: {1}, {2}", caseId, outcome, result.checks());
    switch (outcome) {
      case GENUINE -> {
        return true;
      }
      case NOT_GENUINE -> failAttempt(context, ScanovateError.DOCUMENT_AUTHENTICATION.messageKey());
      case NOT_CHECKED -> failAttempt(context, ScanovateError.DOCUMENT_UNREADABLE.messageKey());
    }
    return false;
  }

  /**
   * Compares the photo of the voter holding their document with their live face. Without a photo,
   * shows a retryable error and returns false.
   */
  private boolean holdingPhotoMatches(
      AuthenticationFlowContext context,
      FaceMatchClient client,
      FaceMatchSettings settings,
      byte[] face) {
    diagnostic(context, "stage", "face_holding");
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    String token = authSession.getAuthNote(HOLDING_TOKEN_NOTE);
    HoldingPhotos photos = holdingFactory.apply(context.getSession());
    Optional<byte[]> photo = photos.photo(token);
    photos.discard(token);
    authSession.removeAuthNote(HOLDING_TOKEN_NOTE);
    if (photo.isEmpty()) {
      log.warnv(
          "capture: no holding photo for {0}",
          ScanovateDiagnostics.caseId(authSession.getAuthNote(CASE_ID_NOTE)));
      showError(context, ScanovateError.CAPTURE_INVALID, true);
      return false;
    }
    return facesMatch(
        context, client, settings, photo.get(), face, EVENT_DETAIL_FACE_MATCH_HOLDING);
  }

  /**
   * Waits for the final result of the voter's last session of the service, and invalidates its
   * token. Without a result, shows a retryable error and returns empty.
   */
  private Optional<SessionResult> result(
      AuthenticationFlowContext context,
      OnPremSettings settings,
      OnPremService service,
      String tokenNote) {
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    String token = authSession.getAuthNote(tokenNote);
    OnPremSessions sessions = sessionsFactory.apply(service, context.getSession());
    Optional<SessionResult> result =
        token == null
            ? Optional.empty()
            : sessions.awaitResult(token, settings.resultWaitSeconds());
    if (result.isEmpty()) {
      if (service == OnPremService.LIVENESS) {
        diagnostic(context, "liveness_status", "unknown");
      }
      log.errorv(
          "capture: no {0} result for {1}",
          service.path(), ScanovateDiagnostics.caseId(authSession.getAuthNote(CASE_ID_NOTE)));
      showError(context, ScanovateError.INTERNAL, true);
      return Optional.empty();
    }
    sessions.discard(token);
    authSession.removeAuthNote(tokenNote);
    return result;
  }

  /**
   * Compares the voter's live face with a captured photo, recording the similarity in the event.
   * Otherwise, shows the error and returns false.
   */
  private boolean facesMatch(
      AuthenticationFlowContext context,
      FaceMatchClient client,
      FaceMatchSettings settings,
      byte[] photo,
      byte[] face,
      String eventDetail) {
    diagnostic(
        context,
        "stage",
        EVENT_DETAIL_FACE_MATCH_HOLDING.equals(eventDetail) ? "face_holding" : "face_document");
    String caseId = context.getAuthenticationSession().getAuthNote(CASE_ID_NOTE);
    FaceComparison comparison;
    try {
      // Only the holding photo shows a second face, the portrait of the document held.
      comparison = client.compare(photo, face, EVENT_DETAIL_FACE_MATCH_HOLDING.equals(eventDetail));
    } catch (IOException e) {
      serviceFailure(context, e);
      showError(context, ScanovateError.INTERNAL, true);
      return false;
    }
    String similarity = ScanovateDiagnostics.score(comparison.similarity());
    context.getEvent().detail(eventDetail, similarity);
    FaceMatchOutcome outcome = comparison.outcome(settings.minSimilarity());
    log.infov(
        "capture: {0} of {1}: {2}, similarity={3}, statuses={4}/{5}",
        eventDetail,
        caseId,
        outcome,
        similarity,
        comparison.image1Status(),
        comparison.image2Status());
    switch (outcome) {
      case MATCH -> {
        return true;
      }
      case MISMATCH -> failAttempt(context, ScanovateError.FACE_MISMATCH.messageKey());
      case FACE_NOT_FOUND -> failAttempt(context, ScanovateError.FACE_NOT_FOUND.messageKey());
    }
    return false;
  }

  /**
   * Validates what OCR read from the document against the rules and stores the attributes for the
   * voter to confirm.
   */
  private void readDocument(
      AuthenticationFlowContext context, JsonNode reading, byte[] photo, String ocrToken) {
    Map<String, String> config = config(context);
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    String caseId = authSession.getAuthNote(CASE_ID_NOTE);
    String docType = documentType(config, authSession);

    recordReading(context, reading);
    log.infov("capture: ocr fields of {0}: {1}", caseId, OcrResults.fieldSummary(reading));
    diagnostic(context, "stage", "validation");
    List<StoredAttribute> storedAttributes;
    MiddleName middleName = MiddleName.NOT_READ;
    String middleNameAttribute = MIDDLE_NAME_ATTRIBUTE;
    ConfigComponent component = ConfigComponent.VALIDATION_RULES;
    try {
      Optional<JsonNode> validationRules =
          AttributeRules.rulesFor(
              config.get(ScanovateAuthenticatorFactory.ATTRIBUTES_TO_VALIDATE), docType);
      if (validationRules.isEmpty()) {
        configurationFailure(context, ConfigComponent.VALIDATION_RULES);
        showError(context, ScanovateError.INTERNAL, false);
        return;
      }
      Optional<String> validationError =
          AttributeRules.validate(
              reading, validationRules.get(), authSession::getAuthNote, LocalDate.now());
      if (validationError.isPresent()) {
        failAttempt(context, validationError.get());
        return;
      }
      component = ConfigComponent.STORAGE_RULES;
      Optional<JsonNode> storeRules =
          AttributeRules.rulesFor(
              config.get(ScanovateAuthenticatorFactory.ATTRIBUTES_TO_STORE), docType);
      if (storeRules.isPresent()) {
        Optional<String> vizAttribute = AttributeRules.vizAttribute(storeRules.get());
        if (vizAttribute.isPresent()) {
          middleNameAttribute = vizAttribute.get();
          middleName =
              readMiddleName(context, reading, photo, docType, middleNameAttribute, ocrToken);
          reading = middleName.merged(reading);
        } else if (vizOcr.enabled()) {
          warnMissingVizRule(context.getRealm().getName(), docType);
        }
      }
      storedAttributes =
          storeRules.isPresent() ? AttributeRules.extract(reading, storeRules.get()) : List.of();
    } catch (ScanovateException e) {
      configurationFailure(context, component);
      showError(context, ScanovateError.INTERNAL, false);
      return;
    }

    authSession.removeAuthNote(CASE_ID_NOTE);
    storedAttributes.forEach(
        attribute -> authSession.setAuthNote(attribute.key(), attribute.value()));
    authSession.setAuthNote(userStatusNote(config), USER_STATUS_VERIFIED);
    middleName.store(authSession);

    if (storedAttributes.isEmpty()) {
      succeed(context);
      return;
    }
    authSession.setAuthNote(CONFIRMATION_CASE_NOTE, caseId);
    context.challenge(
        EnrollmentDocumentPolicy.forRegistrationRoute(
            context,
            context
                .form()
                .setAttribute(
                    FTL_STORED_ATTRIBUTES,
                    withMiddleName(storedAttributes, middleNameAttribute, authSession::getAuthNote)
                        .stream()
                        .map(StoredAttribute::toTemplateModel)
                        .toList())
                .setAttribute(FTL_DOCUMENT_TYPE, documentTypeName(docType))
                .setAttribute(FTL_REVIEW_ATTRIBUTES, middleName.reviewAttributes())
                .setAttribute(FTL_NONE_ATTRIBUTES, middleName.noneAttributes())
                .createForm(CONFIRMATION_FORM)));
  }

  /**
   * What the voter confirms, with the middle name always right after the first name: approvals
   * compare it on its own, so it is listed even when nothing read it from the document. Then it is
   * the one the voter typed, empty when they typed none.
   */
  static List<StoredAttribute> withMiddleName(
      List<StoredAttribute> storedAttributes,
      String attribute,
      Function<String, String> authNotes) {
    List<StoredAttribute> rows = new ArrayList<>(storedAttributes);
    Optional<StoredAttribute> read =
        rows.stream().filter(row -> row.key().equals(attribute)).findFirst();
    read.ifPresent(rows::remove);
    String typed = authNotes.apply(attribute);
    StoredAttribute middleName =
        read.orElseGet(
            () ->
                new StoredAttribute(
                    attribute,
                    foldName(typed).isEmpty() ? "" : typed,
                    AttributeRules.StoreType.TEXT.value()));
    List<String> keys = rows.stream().map(StoredAttribute::key).toList();
    int firstName = keys.indexOf(UserModel.FIRST_NAME);
    int lastName = keys.indexOf(UserModel.LAST_NAME);
    rows.add(firstName >= 0 ? firstName + 1 : lastName >= 0 ? lastName : rows.size(), middleName);
    return rows;
  }

  /**
   * The middle name viz-ocr read for the confirmation, if any.
   *
   * @param attribute the attribute the middle name is stored as, such as {@code middleName}
   * @param result what viz-ocr answered
   * @param value the value to store, the voter's own when it agrees with the document
   */
  record MiddleName(String attribute, VizOcrClient.Result result, Optional<String> value) {
    static final MiddleName NOT_READ = new MiddleName(null, null, Optional.empty());

    /** The results with the middle name under {@value AttributeRules#VIZ_PROCESS}. */
    JsonNode merged(JsonNode reading) {
      if (value.isEmpty() || !(reading instanceof ObjectNode object)) {
        return reading;
      }
      ObjectNode copy = object.deepCopy();
      copy.putObject(AttributeRules.VIZ_PROCESS).put(VizOcrClient.MIDDLE_NAME, value.get());
      return copy;
    }

    String tier() {
      return value.isPresent() ? result.tier().name() : VizOcrClient.Tier.C.name();
    }

    String source() {
      return value.isPresent() ? SOURCE_OCR : SOURCE_VOTER_TYPED;
    }

    String present() {
      return value.isPresent()
          ? result.present().map(String::valueOf).orElse("unknown")
          : "unknown";
    }

    /** Stores the tier, presence and source for the verification matrix. */
    void store(AuthenticationSessionModel authSession) {
      if (attribute == null) {
        return;
      }
      authSession.setAuthNote(MIDDLE_NAME_OCR_TIER_NOTE, tier());
      authSession.setAuthNote(MIDDLE_NAME_OCR_PRESENT_NOTE, present());
      authSession.setAuthNote(MIDDLE_NAME_SOURCE_NOTE, source());
    }

    /** viz-ocr reads are no longer flagged for review: tier B shows like A (tier C is discarded). */
    List<String> reviewAttributes() {
      return List.of();
    }

    List<String> noneAttributes() {
      return value.isPresent() && result.present().equals(Optional.of(false))
          ? List.of(attribute)
          : List.of();
    }
  }

  /**
   * Warns, once per realm and document type, that viz-ocr is enabled but no store rule takes the
   * middle name it reads, so the service is never called and the voter's own value stays.
   */
  void warnMissingVizRule(String realm, String docType) {
    if (missingVizRuleWarnings.add(realm + "/" + docType)) {
      log.warnv(
          "capture: viz-ocr is enabled but the {0} store rules of realm {1} have no {2} rule for"
              + " /{3}: the middle name is not read",
          docType,
          realm,
          AttributeRules.VIZ_PROCESS,
          VizOcrClient.MIDDLE_NAME);
    }
  }

  /**
   * Reads the printed middle name with viz-ocr, once the document, the voter's liveness and their
   * face passed. Records what it did without any value read. Never fails the verification: without
   * a confident reading the voter's own middle name stays, as without the service.
   */
  private MiddleName readMiddleName(
      AuthenticationFlowContext context,
      JsonNode reading,
      byte[] photo,
      String docType,
      String attribute,
      String ocrToken) {
    diagnostic(context, "stage", "viz_ocr");
    Optional<VizOcrClient.Result> early =
        vizOcr.enabled()
            ? earlyReads.take(
                ocrToken,
                owner(context.getAuthenticationSession()),
                photo,
                reading,
                docType,
                vizOcr.timeoutMs())
            : Optional.empty();
    diagnostic(context, "viz_early", Boolean.toString(early.isPresent()));
    VizOcrClient.Result result = early.orElseGet(() -> vizOcr.read(photo, reading, docType));
    String typed = context.getAuthenticationSession().getAuthNote(attribute);
    Optional<String> value = Optional.empty();
    String agreement = "not_compared";
    if (result.usable()) {
      boolean agrees =
          result.present().get()
              ? foldName(typed).equals(foldName(result.folded().orElse(result.value().get())))
              : foldName(typed).isEmpty();
      agreement = typed == null ? "none_typed" : agrees ? "agrees" : "differs";
      // The voter's own spelling of the same name, or of no middle name, stays.
      value = Optional.of(agrees && typed != null ? typed : result.value().get());
    }
    MiddleName middleName = new MiddleName(attribute, result, value);
    diagnostic(context, "viz_outcome", result.outcome().value());
    diagnostic(context, "viz_tier", middleName.tier());
    diagnostic(context, "viz_source", middleName.source());
    diagnostic(context, "viz_present", middleName.present());
    diagnostic(context, "viz_typed", agreement);
    result.reason().ifPresent(reason -> diagnostic(context, "viz_reason", reason));
    result
        .distances()
        .forEach(
            (name, distance) -> diagnostic(context, "viz_distance_" + name, distance.toString()));
    diagnostic(context, "viz_ms", Long.toString(result.elapsedMs()));
    result.serviceMs().ifPresent(ms -> diagnostic(context, "viz_service_ms", ms.toString()));
    log.infov(
        "capture: viz-ocr of {0}: outcome={1}, tier={2}, source={3}, present={4}, typed={5},"
            + " distances={6}, ms={7}",
        ScanovateDiagnostics.caseId(context.getAuthenticationSession().getAuthNote(CASE_ID_NOTE)),
        result.outcome().value(),
        middleName.tier(),
        middleName.source(),
        middleName.present(),
        agreement,
        result.distances(),
        result.elapsedMs());
    return middleName;
  }

  /**
   * A name as the verification matrix compares it: ASCII, uppercase, single spaces, and the ways of
   * writing that there is no middle name as empty.
   */
  static String foldName(String name) {
    if (name == null) {
      return "";
    }
    String folded =
        Normalizer.normalize(name, Normalizer.Form.NFKD)
            .replaceAll("\\p{M}+", "")
            .toUpperCase(Locale.ROOT)
            .trim()
            .replaceAll("\\s+", " ");
    return NO_MIDDLE_NAME.contains(folded) ? "" : folded;
  }

  private void confirm(AuthenticationFlowContext context) {
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    String statusNote = userStatusNote(config(context));
    if (authSession.getAuthNote(CONFIRMATION_CASE_NOTE) == null
        || !USER_STATUS_VERIFIED.equals(authSession.getAuthNote(statusNote))) {
      log.warn("confirm: received a confirmation without a successful verification");
      startVerification(context);
      return;
    }
    succeed(context);
  }

  /** Completes the step: the identity was verified, and confirmed if there was anything to. */
  private void succeed(AuthenticationFlowContext context) {
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    authSession.removeAuthNote(ATTEMPTS_NOTE);
    authSession.removeAuthNote(CONFIRMATION_CASE_NOTE);
    authSession.setAuthNote(LookupAndUpdateUser.IDENTITY_METHOD, IdentityMethod.VERIFIED.name());
    context.getEvent().detail("action", "ScanovateAuthenticator: user verified").success();
    context.success();
  }

  private void failAttempt(AuthenticationFlowContext context, String messageKey) {
    int attempts = attempts(context) + 1;
    context.getAuthenticationSession().setAuthNote(ATTEMPTS_NOTE, String.valueOf(attempts));
    boolean canRetry = attempts < maxAttempts(config(context));
    diagnostic(context, "failure_reason", ScanovateDiagnostics.failure(messageKey));
    showError(context, canRetry ? messageKey : ScanovateError.MAX_RETRIES.messageKey(), canRetry);
  }

  private void showError(
      AuthenticationFlowContext context, ScanovateError error, boolean canRetry) {
    showError(context, error.messageKey(), canRetry);
  }

  private void showError(AuthenticationFlowContext context, String messageKey, boolean canRetry) {
    recordFailure(context, messageKey, canRetry);
    clearVerification(context);
    emitFailure(context);

    AuthenticationExecutionModel execution = context.getExecution();
    if (execution != null && (execution.isAlternative() || execution.isConditional())) {
      context.attempted();
      return;
    }
    context.challenge(
        EnrollmentDocumentPolicy.forRegistrationRoute(
            context,
            context
                .form()
                .setAttribute(FTL_ERROR, messageKey)
                .setAttribute(FTL_CAN_RETRY, canRetry)
                .setAttribute(StepBack.ATTRIBUTE, StepBack.available(context))
                .setAttribute(
                    FTL_ATTEMPTS_LEFT, attemptsLeft(context, maxAttempts(config(context))))
                .setAttribute(
                    FTL_CODE_ID,
                    context
                        .getAuthenticationSession()
                        .getAuthNote(ScanovateDiagnostics.ATTEMPT_NOTE))
                .createForm(ERROR_FORM)));
  }

  private void clearVerification(AuthenticationFlowContext context) {
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    String livenessToken = authSession.getAuthNote(LIVENESS_TOKEN_NOTE);
    if (livenessToken != null) {
      sessionsFactory.apply(OnPremService.LIVENESS, context.getSession()).discard(livenessToken);
      authSession.removeAuthNote(LIVENESS_TOKEN_NOTE);
    }
    String ocrToken = authSession.getAuthNote(OCR_TOKEN_NOTE);
    earlyReads.discard(ocrToken);
    if (ocrToken != null) {
      sessionsFactory.apply(OnPremService.OCR, context.getSession()).discard(ocrToken);
      authSession.removeAuthNote(OCR_TOKEN_NOTE);
    }
    String holdingToken = authSession.getAuthNote(HOLDING_TOKEN_NOTE);
    if (holdingToken != null) {
      holdingFactory.apply(context.getSession()).discard(holdingToken);
      authSession.removeAuthNote(HOLDING_TOKEN_NOTE);
    }
    authSession.removeAuthNote(CASE_ID_NOTE);
    authSession.removeAuthNote(CONFIRMATION_CASE_NOTE);
    authSession.removeAuthNote(MIDDLE_NAME_OCR_TIER_NOTE);
    authSession.removeAuthNote(MIDDLE_NAME_OCR_PRESENT_NOTE);
    authSession.removeAuthNote(MIDDLE_NAME_SOURCE_NOTE);
    authSession.removeAuthNote(userStatusNote(config(context)));
    authSession.removeAuthNote(LookupAndUpdateUser.IDENTITY_METHOD);
  }

  private int attempts(AuthenticationFlowContext context) {
    return parseInt(context.getAuthenticationSession().getAuthNote(ATTEMPTS_NOTE), 0);
  }

  private int attemptsLeft(AuthenticationFlowContext context, int maxAttempts) {
    return Math.max(0, maxAttempts - attempts(context));
  }

  /** The document type chosen by the voter, or null if the flow did not ask for it. */
  private static String documentType(
      Map<String, String> config, AuthenticationSessionModel authSession) {
    return authSession.getAuthNote(
        config.getOrDefault(
            ScanovateAuthenticatorFactory.DOC_ID_TYPE,
            ScanovateAuthenticatorFactory.DEFAULT_DOC_ID_TYPE));
  }

  private static String documentTypeName(String docType) {
    return docType == null ? AttributeRules.DEFAULT_DOC_TYPE : docType;
  }

  private static int maxAttempts(Map<String, String> config) {
    return parseInt(
        config.get(ScanovateAuthenticatorFactory.MAX_ATTEMPTS),
        ScanovateAuthenticatorFactory.DEFAULT_MAX_ATTEMPTS);
  }

  private void buildEventDetails(AuthenticationFlowContext context) {
    // Clear this attempt's diagnostics without deleting unrelated success/pass-through metadata.
    Map<String, String> details = context.getEvent().getEvent().getDetails();
    Map<String, String> fresh =
        details == null ? new LinkedHashMap<>() : new LinkedHashMap<>(details);
    fresh.keySet().removeIf(key -> key != null && key.startsWith(ScanovateDiagnostics.PREFIX));
    context.getEvent().getEvent().setDetails(fresh);
    AuthenticationSessionModel notes = context.getAuthenticationSession();
    String attempt = notes.getAuthNote(ScanovateDiagnostics.ATTEMPT_NOTE);
    if (!ScanovateDiagnostics.caseId(attempt).equals(attempt)) {
      notes.setAuthNote(ScanovateDiagnostics.ATTEMPT_NOTE, UUID.randomUUID().toString());
    }
    diagnostic(context, "attempt_id", notes.getAuthNote(ScanovateDiagnostics.ATTEMPT_NOTE));
    diagnostic(context, "stage", "capture");
    enteredSnapshot(context);
    if (context.getUser() != null) context.getEvent().user(context.getUser());
    else context.getEvent().user(notes.getAuthNote(Utils.USER_ID));
  }

  private void enteredSnapshot(AuthenticationFlowContext context) {
    AuthenticationSessionModel notes = context.getAuthenticationSession();
    if (notes.getAuthNote(ScanovateDiagnostics.ENTERED_NOTE) == null) {
      Map<String, String> values = new LinkedHashMap<>();
      // A pre-upgrade confirmation has already overwritten notes: do not label OCR as entered.
      if (notes.getAuthNote(CONFIRMATION_CASE_NOTE) == null) {
        values.put(
            "entered_email_state", ScanovateDiagnostics.presence(notes.getAuthNote("email")));
        values.put(
            "entered_phone_state",
            ScanovateDiagnostics.presence(notes.getAuthNote(Utils.PHONE_NUMBER_ATTRIBUTE)));
        values.put(
            "entered_document_number_state",
            ScanovateDiagnostics.presence(notes.getAuthNote("sequent.read-only.id-card-number")));
        String attribute =
            config(context)
                .getOrDefault(
                    ScanovateAuthenticatorFactory.DOC_ID_TYPE,
                    ScanovateAuthenticatorFactory.DEFAULT_DOC_ID_TYPE);
        values.put("entered_document_type", enteredChoice(context, attribute));
        values.put("entered_embassy", enteredChoice(context, "embassy"));
        values.put("entered_country", enteredChoice(context, "country"));
      }
      for (String field : ScanovateDiagnostics.ENTERED_FIELDS) {
        notes.setAuthNote(
            ScanovateDiagnostics.ENTERED_NOTE + "." + field,
            values.getOrDefault(field, unknownEntered(field)));
      }
      notes.setAuthNote(ScanovateDiagnostics.ENTERED_NOTE, "v1");
    }
    for (String field : ScanovateDiagnostics.ENTERED_FIELDS) {
      String value = notes.getAuthNote(ScanovateDiagnostics.ENTERED_NOTE + "." + field);
      String key = ScanovateDiagnostics.PREFIX + field;
      String safe = value == null ? null : ScanovateDiagnostics.filter(Map.of(key, value)).get(key);
      diagnostic(context, field, safe == null ? unknownEntered(field) : safe);
    }
  }

  private static String unknownEntered(String field) {
    return field.endsWith("_state") ? "unknown" : ScanovateDiagnostics.REDACTED;
  }

  private static void diagnostic(AuthenticationFlowContext context, String key, String value) {
    context.getEvent().detail(ScanovateDiagnostics.PREFIX + key, value);
  }

  private static String enteredChoice(AuthenticationFlowContext context, String attribute) {
    Set<String> options = new HashSet<>();
    // Diagnostic metadata is best effort: an absent/unreadable profile must not change
    // verification.
    try {
      UserProfileProvider provider = context.getSession().getProvider(UserProfileProvider.class);
      UPAttribute profile =
          provider == null || provider.getConfiguration() == null
              ? null
              : provider.getConfiguration().getAttribute(attribute);
      Map<String, Object> validation =
          profile == null || profile.getValidations() == null
              ? null
              : profile.getValidations().get("options");
      Object values = validation == null ? null : validation.get("options");
      if (values instanceof Collection<?> choices) {
        for (Object choice : choices) if (choice instanceof String text) options.add(text);
      }
    } catch (RuntimeException ignored) {
      log.warn("diagnostics: profile options unavailable");
    }
    return ScanovateDiagnostics.selection(
        context.getAuthenticationSession().getAuthNote(attribute), options);
  }

  /** Records the status of the OCR session, and the result of each side it processed. */
  private static void recordOcrStatus(AuthenticationFlowContext context, SessionResult result) {
    String status = ScanovateDiagnostics.status(result.status());
    result
        .sides()
        .forEach(
            (side, sideResult) -> {
              diagnostic(context, "ocr_" + side + "_status", status);
              diagnostic(
                  context, "ocr_" + side + "_result", ScanovateDiagnostics.status(sideResult));
            });
    if (result.sides().isEmpty()) {
      diagnostic(context, "ocr_front_status", status);
    }
  }

  private static void recordReading(AuthenticationFlowContext context, JsonNode result) {
    JsonNode fields = result.path(OcrResults.OCR_PROCESS);
    diagnostic(
        context,
        "extracted_document_type",
        ScanovateDiagnostics.documentType(readingText(fields, "document_type")));
    diagnostic(
        context,
        "extracted_issuing_country",
        ScanovateDiagnostics.country(readingText(fields, "issuing_country_code")));
    diagnostic(
        context,
        "extracted_nationality",
        ScanovateDiagnostics.country(readingText(fields, "nationality_code")));
    diagnostic(
        context,
        "extracted_document_number_state",
        ScanovateDiagnostics.presence(readingText(fields, "document_number")));
    for (String check : ScanovateDiagnostics.CHECKS) {
      JsonNode value = result.path(OcrResults.AUTHENTICATIONS_PROCESS).path(check);
      String safe =
          value.isMissingNode() || value.isNull()
              ? "missing"
              : value.isBoolean() ? Boolean.toString(value.asBoolean()) : "invalid";
      diagnostic(context, "check_" + check, safe);
    }
  }

  private static String readingText(JsonNode fields, String name) {
    JsonNode value = fields.path(name);
    if (value.isMissingNode() || value.isNull()) return null;
    return value.isTextual() ? value.asText() : ScanovateDiagnostics.REDACTED;
  }

  private void recordFailure(
      AuthenticationFlowContext context, String messageKey, boolean canRetry) {
    String caseId = context.getAuthenticationSession().getAuthNote(CASE_ID_NOTE);
    if (caseId != null) diagnostic(context, "case_id", ScanovateDiagnostics.caseId(caseId));
    diagnostic(context, "error", ScanovateDiagnostics.failure(messageKey));
    Map<String, String> details = context.getEvent().getEvent().getDetails();
    if (details == null || !details.containsKey("scanovate_failure_reason")) {
      diagnostic(context, "failure_reason", ScanovateDiagnostics.failure(messageKey));
    }
    diagnostic(context, "can_retry", Boolean.toString(canRetry));
    diagnostic(
        context,
        "failed_attempts",
        Integer.toString(Math.max(0, Math.min(9999, attempts(context)))));
  }

  private static void emitFailure(AuthenticationFlowContext context) {
    EventBuilder failure = context.getEvent().clone();
    failure
        .getEvent()
        .setDetails(ScanovateDiagnostics.filter(context.getEvent().getEvent().getDetails()));
    failure.error(EVENT_ERROR);
  }

  private static void configurationFailure(
      AuthenticationFlowContext context, ConfigComponent component) {
    diagnostic(context, "stage", "configuration");
    diagnostic(context, "config_component", component.value());
    log.errorv("Scanovate configuration invalid: component={0}", component.value());
  }

  private static void serviceFailure(AuthenticationFlowContext context, IOException error) {
    ServiceFailure failure = ServiceFailure.from(error);
    diagnostic(context, "service_error", failure.category().value());
    if (failure.status() != null) diagnostic(context, "http_status", failure.status().toString());
    log.errorv(
        "Scanovate service failed: category={0}, http_status={1}",
        failure.category().value(), failure.status());
  }

  private static String userStatusNote(Map<String, String> config) {
    return config.getOrDefault(
        ScanovateAuthenticatorFactory.USER_STATUS,
        ScanovateAuthenticatorFactory.DEFAULT_USER_STATUS);
  }

  private static Map<String, String> config(AuthenticationFlowContext context) {
    return context.getAuthenticatorConfig() == null
        ? Map.of()
        : context.getAuthenticatorConfig().getConfig();
  }

  static int parseInt(String value, int defaultValue) {
    if (value == null) {
      return defaultValue;
    }
    try {
      return Integer.parseInt(value.trim());
    } catch (NumberFormatException e) {
      return defaultValue;
    }
  }

  @Override
  public boolean requiresUser() {
    return false;
  }

  @Override
  public boolean configuredFor(KeycloakSession session, RealmModel realm, UserModel user) {
    return true;
  }

  @Override
  public void setRequiredActions(KeycloakSession session, RealmModel realm, UserModel user) {}

  @Override
  public void close() {}
}
