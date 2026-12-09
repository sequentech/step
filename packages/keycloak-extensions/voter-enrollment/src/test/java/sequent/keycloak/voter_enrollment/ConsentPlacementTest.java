// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.voter_enrollment;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import jakarta.ws.rs.core.PathSegment;
import java.io.IOException;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Optional;
import java.util.stream.Stream;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.ValueSource;
import org.keycloak.authentication.FormContext;
import org.keycloak.models.AuthenticationExecutionModel;
import org.keycloak.models.KeycloakContext;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.KeycloakUriInfo;
import org.keycloak.models.RealmModel;
import org.keycloak.models.ThemeManager;
import org.keycloak.provider.ProviderConfigProperty;
import org.keycloak.representations.userprofile.config.UPAttribute;
import org.keycloak.representations.userprofile.config.UPConfig;
import org.keycloak.theme.Theme;
import org.keycloak.userprofile.UserProfileProvider;
import sequent.keycloak.authenticator.messaging.MessagingAttributes;

class ConsentPlacementTest {

  // Synthetic text only: no real notice or legal wording.
  private static final String APPROVED =
      "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\","
          + "\"notice\":{\"en\":\"Synthetic notice.\",\"tl\":\"Synthetic TL notice.\"},"
          + "\"consentLabel\":{\"en\":\"Synthetic label.\",\"tl\":\"Synthetic TL label.\"}}";
  private static final String FORM_FLOW = "synthetic-registration-form";

  private static Map<String, String> optedIn() {
    Map<String, String> config = new HashMap<>();
    config.put(DeferredRegistrationUserCreation.FORM_MODE, "REGISTRATION");
    config.put(
        DeferredRegistrationUserCreation.CHANNEL_CHOICE_POLICY,
        EnrollmentChannels.ChannelChoicePolicy.OTP_CHANNELS.name());
    config.put(
        DeferredRegistrationUserCreation.MESSAGING_CONSENT_PLACEMENT,
        ConsentPlacement.Placement.BEFORE_SUBMIT.name());
    return config;
  }

  /** A registration form with no terms, whose realm approved the synthetic text. */
  private static final class Page {
    final FormContext context = mock(FormContext.class);
    final RealmModel realm = mock(RealmModel.class);
    final KeycloakContext keycloakContext = mock(KeycloakContext.class);
    final Theme theme = mock(Theme.class);
    final UPConfig profile = new UPConfig();
    final List<AuthenticationExecutionModel> steps = new ArrayList<>();

    Page() {
      KeycloakSession session = mock(KeycloakSession.class);
      UserProfileProvider profiles = mock(UserProfileProvider.class);
      AuthenticationExecutionModel execution = new AuthenticationExecutionModel();
      execution.setParentFlow(FORM_FLOW);
      execution.setAuthenticator(DeferredRegistrationUserCreation.PROVIDER_ID);
      execution.setRequirement(AuthenticationExecutionModel.Requirement.REQUIRED);
      steps.add(execution);
      profile.setAttributes(List.of(new UPAttribute("email")));
      // Built before stubbing: uriAt stubs mocks of its own.
      KeycloakUriInfo route = uriAt("realms", "test", "login-actions", "registration");

      when(context.getRealm()).thenReturn(realm);
      when(context.getSession()).thenReturn(session);
      when(session.getContext()).thenReturn(keycloakContext);
      ThemeManager themeManager = mock(ThemeManager.class);
      when(session.theme()).thenReturn(themeManager);
      try {
        when(themeManager.getTheme(Theme.Type.LOGIN)).thenReturn(theme);
      } catch (IOException e) {
        throw new AssertionError(e);
      }
      when(theme.getName()).thenReturn(ConsentPlacement.VOTING_THEME);

      when(keycloakContext.resolveLocale(null)).thenReturn(Locale.ENGLISH);
      when(context.getExecution()).thenReturn(execution);
      when(context.getUriInfo()).thenReturn(route);
      when(session.getProvider(UserProfileProvider.class)).thenReturn(profiles);
      when(profiles.getConfiguration()).thenReturn(profile);
      when(realm.getAuthenticationExecutionsStream(FORM_FLOW))
          .thenAnswer(invocation -> steps.stream());
      when(realm.getAttribute(ConsentPlacement.REALM_ATTRIBUTE)).thenReturn(APPROVED);
    }

    void addStep(String authenticator, AuthenticationExecutionModel.Requirement requirement) {
      AuthenticationExecutionModel step = new AuthenticationExecutionModel();
      step.setParentFlow(FORM_FLOW);
      step.setAuthenticator(authenticator);
      step.setRequirement(requirement);
      steps.add(step);
    }

    Optional<String> placement(Map<String, String> config) {
      return ConsentPlacement.forPage(context, config);
    }
  }

  @Test
  void isOffByDefault() {
    ProviderConfigProperty property =
        new DeferredRegistrationUserCreation()
            .getConfigProperties().stream()
                .filter(
                    p ->
                        DeferredRegistrationUserCreation.MESSAGING_CONSENT_PLACEMENT.equals(
                            p.getName()))
                .findFirst()
                .orElseThrow();
    assertEquals(ProviderConfigProperty.LIST_TYPE, property.getType());
    assertEquals(ConsentPlacement.Placement.INLINE.name(), property.getDefaultValue());
    assertEquals(List.of("INLINE", "BEFORE_SUBMIT"), property.getOptions());

    // Without the setting the realm's text isn't even read.
    Page page = new Page();
    Map<String, String> config = optedIn();
    config.remove(DeferredRegistrationUserCreation.MESSAGING_CONSENT_PLACEMENT);
    assertEquals(Optional.empty(), page.placement(config));
    config.put(DeferredRegistrationUserCreation.MESSAGING_CONSENT_PLACEMENT, "INLINE");
    assertEquals(Optional.empty(), page.placement(config));
    config.put(DeferredRegistrationUserCreation.MESSAGING_CONSENT_PLACEMENT, "before_submit");
    assertEquals(Optional.empty(), page.placement(config));
    verify(page.realm, never()).getAttribute(anyString());
  }

  @Test
  void sendsThePagesShapeWhenEveryConditionHolds() throws Exception {
    JsonNode sent = new ObjectMapper().readTree(new Page().placement(optedIn()).orElseThrow());
    assertEquals(
        new ObjectMapper()
            .readTree(
                "{\"beforeSubmit\":true,\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\","
                    + "\"notice\":{\"en\":\"Synthetic notice.\",\"tl\":\"Synthetic TL notice.\"},"
                    + "\"consentLabel\":{\"en\":\"Synthetic label.\","
                    + "\"tl\":\"Synthetic TL label.\"}}"),
        sent);
  }

  @Test
  void onlyForTheEnrollmentsChannelChoice() {
    Page page = new Page();
    Map<String, String> login = optedIn();
    login.put(DeferredRegistrationUserCreation.FORM_MODE, "LOGIN");
    assertEquals(Optional.empty(), page.placement(login));

    Map<String, String> noChoice = optedIn();
    noChoice.remove(DeferredRegistrationUserCreation.CHANNEL_CHOICE_POLICY);
    assertEquals(Optional.empty(), page.placement(noChoice));

    KeycloakUriInfo reset = uriAt("realms", "test", "login-actions", "reset-credentials");
    when(page.context.getUriInfo()).thenReturn(reset);
    assertEquals(Optional.empty(), page.placement(optedIn()));
  }

  @Test
  void failsClosedForOptedInLanguagesWithoutNotice() {
    Page page = new Page();
    when(page.realm.isInternationalizationEnabled()).thenReturn(true);
    when(page.realm.getSupportedLocalesStream()).thenAnswer(invocation -> Stream.of("en", "tl"));
    assertTrue(page.placement(optedIn()).isPresent());
    assertFalse(ConsentPlacement.missingRequiredNotice(page.context, optedIn()));
    when(page.realm.getSupportedLocalesStream())
        .thenAnswer(invocation -> Stream.of("en", "es", "tl"));
    assertTrue(page.placement(optedIn()).isEmpty());
    assertTrue(ConsentPlacement.missingRequiredNotice(page.context, optedIn()));
    assertFalse(ConsentPlacement.missingRequiredNotice(page.context, Map.of()));
    page.addStep(
        ConsentPlacement.TERMS_FORM_ACTION, AuthenticationExecutionModel.Requirement.REQUIRED);
    assertFalse(ConsentPlacement.missingRequiredNotice(page.context, optedIn()));
  }

  @Test
  void failsClosedForCurrentLocaleOutsideTheApprovedSet() {
    Page page = new Page();
    when(page.keycloakContext.resolveLocale(null)).thenReturn(Locale.forLanguageTag("es"));
    assertTrue(page.placement(optedIn()).isEmpty());
    assertTrue(ConsentPlacement.missingRequiredNotice(page.context, optedIn()));
  }

  @Test
  void unsupportedLoginRendererCannotCollectNoticeOnlyEnrollment() {
    Page theme = new Page();
    when(theme.theme.getName()).thenReturn("sequent.legacy");
    assertTrue(theme.placement(optedIn()).isEmpty());
    assertTrue(ConsentPlacement.missingRequiredNotice(theme.context, optedIn()));
    assertFalse(ConsentPlacement.missingRequiredNotice(theme.context, Map.of()));

    for (String captcha :
        List.of("registration-recaptcha-action", "registration-recaptcha-enterprise")) {
      Page page = new Page();
      page.addStep(captcha, AuthenticationExecutionModel.Requirement.DISABLED);
      assertTrue(page.placement(optedIn()).isPresent());
      page.addStep(captcha, AuthenticationExecutionModel.Requirement.REQUIRED);
      assertTrue(page.placement(optedIn()).isEmpty());
      assertTrue(ConsentPlacement.missingRequiredNotice(page.context, optedIn()));
    }
  }

  @Test
  void indeterminateProfileCannotOptIn() {
    Page page = new Page();
    page.profile.setAttributes(null);
    assertTrue(page.placement(optedIn()).isEmpty());
    assertTrue(ConsentPlacement.missingRequiredNotice(page.context, optedIn()));
    assertFalse(ConsentPlacement.missingRequiredNotice(page.context, Map.of()));
  }

  @Test
  void neverWithTermsOfServiceOnTheForm() {
    Page disabled = new Page();
    disabled.addStep(
        ConsentPlacement.TERMS_FORM_ACTION, AuthenticationExecutionModel.Requirement.DISABLED);
    assertTrue(disabled.placement(optedIn()).isPresent());

    for (var requirement :
        List.of(
            AuthenticationExecutionModel.Requirement.REQUIRED,
            AuthenticationExecutionModel.Requirement.CONDITIONAL,
            AuthenticationExecutionModel.Requirement.ALTERNATIVE)) {
      Page terms = new Page();
      terms.addStep(ConsentPlacement.TERMS_FORM_ACTION, requirement);
      assertEquals(Optional.empty(), terms.placement(optedIn()));
    }

    Page field = new Page();
    field.profile.setAttributes(
        List.of(
            new UPAttribute("email"), new UPAttribute(ConsentPlacement.TERMS_PROFILE_ATTRIBUTE)));
    assertEquals(Optional.empty(), field.placement(optedIn()));
  }

  @Test
  void assumesTermsWhenItCantTell() {
    Page noExecution = new Page();
    when(noExecution.context.getExecution()).thenReturn(null);
    assertEquals(Optional.empty(), noExecution.placement(optedIn()));

    Page noProfile = new Page();
    when(noProfile.context.getSession().getProvider(UserProfileProvider.class)).thenReturn(null);
    assertEquals(Optional.empty(), noProfile.placement(optedIn()));
  }

  @Test
  void needsTheCurrentConsentVersion() {
    Page page = new Page();
    // The realm's version defaults to 1, as the consent the form records.
    assertTrue(page.placement(optedIn()).isPresent());
    when(page.realm.getAttribute(MessagingAttributes.CONSENT_VERSION_REALM_ATTRIBUTE))
        .thenReturn("2");
    assertEquals(Optional.empty(), page.placement(optedIn()));
    when(page.realm.getAttribute(ConsentPlacement.REALM_ATTRIBUTE))
        .thenReturn(APPROVED.replace("\"consentVersion\":\"1\"", "\"consentVersion\":\"2\""));
    assertTrue(page.placement(optedIn()).isPresent());
  }

  @Test
  void readsTheApprovedText() {
    var approved = ConsentPlacement.approved(APPROVED, "1").orElseThrow();
    assertEquals("1", approved.consentVersion());
    assertEquals(
        Map.of("en", "Synthetic notice.", "tl", "Synthetic TL notice."), approved.notice());
    assertEquals(
        Map.of("en", "Synthetic label.", "tl", "Synthetic TL label."), approved.consentLabel());
    assertTrue(
        ConsentPlacement.approved(APPROVED.replace("Synthetic notice.", "a\\nb"), "1").isPresent());
  }

  @Test
  void ignoresAnAbsentAttribute() {
    assertEquals(Optional.empty(), ConsentPlacement.approved(null, "1"));
    assertEquals(Optional.empty(), ConsentPlacement.approved(" ", "1"));
    assertEquals(Optional.empty(), ConsentPlacement.approved(APPROVED, null));
    assertEquals(Optional.empty(), ConsentPlacement.approved(APPROVED, " "));
  }

  @ParameterizedTest
  @ValueSource(
      strings = {
        // Malformed.
        "{",
        "[]",
        "\"TRANSACTIONAL\"",
        "{} {}",
        // Another shape.
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{\"en\":\"N\"}}",
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{\"en\":\"N\"},"
            + "\"consentLabel\":{\"en\":\"L\"},\"beforeSubmit\":true}",
        "{\"scope\":\"TRANSACTIONAL\",\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\","
            + "\"notice\":{\"en\":\"N\"},\"consentLabel\":{\"en\":\"L\"}}",
        // Another scope.
        "{\"scope\":\"MARKETING\",\"consentVersion\":\"1\",\"notice\":{\"en\":\"N\"},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        "{\"scope\":\"transactional\",\"consentVersion\":\"1\",\"notice\":{\"en\":\"N\"},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        "{\"scope\":null,\"consentVersion\":\"1\",\"notice\":{\"en\":\"N\"},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        // Another consent version.
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"2\",\"notice\":{\"en\":\"N\"},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":1,\"notice\":{\"en\":\"N\"},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\" 1\",\"notice\":{\"en\":\"N\"},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        // A language without both texts.
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{\"en\":\"N\"},"
            + "\"consentLabel\":{\"en\":\"L\",\"tl\":\"L\"}}",
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{},"
            + "\"consentLabel\":{}}",
        // Texts that aren't approved text.
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{\"en\":\" \"},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{\"en\":1},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{\"en\":[\"N\"]},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{\"en\":\"N\\u0007\"},"
            + "\"consentLabel\":{\"en\":\"L\"}}",
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":\"N\","
            + "\"consentLabel\":{\"en\":\"L\"}}",
        // Keys that aren't language tags.
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{\"__proto__\":\"N\"},"
            + "\"consentLabel\":{\"__proto__\":\"L\"}}",
        "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{\"EN\":\"N\"},"
            + "\"consentLabel\":{\"EN\":\"L\"}}",
      })
  void failsClosed(String raw) {
    assertEquals(Optional.empty(), ConsentPlacement.approved(raw, "1"));
  }

  @Test
  void isBoundedInSize() {
    String longText = "x".repeat(ConsentPlacement.MAX_TEXT_LENGTH + 1);
    assertEquals(
        Optional.empty(),
        ConsentPlacement.approved(APPROVED.replace("Synthetic notice.", longText), "1"));
    assertTrue(
        ConsentPlacement.approved(
                APPROVED.replace("Synthetic notice.", "x".repeat(ConsentPlacement.MAX_TEXT_LENGTH)),
                "1")
            .isPresent());

    StringBuilder notice = new StringBuilder();
    StringBuilder label = new StringBuilder();
    for (int i = 0; i <= ConsentPlacement.MAX_LANGUAGES; i++) {
      String tag = "l" + (char) ('a' + i / 26) + (char) ('a' + i % 26);
      notice.append(i == 0 ? "" : ",").append('"').append(tag).append("\":\"N\"");
      label.append(i == 0 ? "" : ",").append('"').append(tag).append("\":\"L\"");
    }
    assertEquals(
        Optional.empty(),
        ConsentPlacement.approved(
            "{\"scope\":\"TRANSACTIONAL\",\"consentVersion\":\"1\",\"notice\":{"
                + notice
                + "},\"consentLabel\":{"
                + label
                + "}}",
            "1"));

    String padded = APPROVED + " ".repeat(ConsentPlacement.MAX_ATTRIBUTE_LENGTH);
    assertEquals(Optional.empty(), ConsentPlacement.approved(padded, "1"));
  }

  private static KeycloakUriInfo uriAt(String... paths) {
    KeycloakUriInfo uri = mock(KeycloakUriInfo.class);
    List<PathSegment> segments =
        Stream.of(paths)
            .map(
                path -> {
                  PathSegment segment = mock(PathSegment.class);
                  when(segment.getPath()).thenReturn(path);
                  return segment;
                })
            .toList();
    when(uri.getPathSegments()).thenReturn(segments);
    return uri;
  }
}
