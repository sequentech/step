// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.ArgumentMatchers.eq;
import static org.mockito.ArgumentMatchers.isNull;
import static org.mockito.Mockito.inOrder;
import static org.mockito.Mockito.lenient;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import jakarta.ws.rs.core.MultivaluedHashMap;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicReference;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.extension.ExtendWith;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.authenticators.browser.AbstractUsernameFormAuthenticator;
import org.keycloak.common.ClientConnection;
import org.keycloak.events.Errors;
import org.keycloak.events.EventBuilder;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.http.HttpRequest;
import org.keycloak.models.AuthenticationExecutionModel.Requirement;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakContext;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.provider.ProviderConfigProperty;
import org.keycloak.representations.userprofile.config.UPConfig;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.keycloak.userprofile.Attributes;
import org.keycloak.userprofile.UserProfile;
import org.keycloak.userprofile.UserProfileContext;
import org.keycloak.userprofile.UserProfileProvider;
import org.mockito.InOrder;
import org.mockito.Mock;
import org.mockito.junit.jupiter.MockitoExtension;
import sequent.keycloak.authenticator.forgot_password.MultiAttributeCredentialResolver.LockoutState;
import sequent.keycloak.authenticator.forgot_password.MultiAttributeCredentialResolver.Resolution;

@ExtendWith(MockitoExtension.class)
class MultiAttributeIdentifyAuthenticatorTest {

  @Mock private AuthenticationFlowContext context;
  @Mock private KeycloakSession session;
  @Mock private RealmModel realm;
  @Mock private HttpRequest httpRequest;
  @Mock private AuthenticatorConfigModel authConfig;
  @Mock private EventBuilder event;
  @Mock private KeycloakContext keycloakContext;
  @Mock private ClientConnection clientConnection;
  @Mock private AuthenticationSessionModel authenticationSession;

  private final Map<String, String> config = new HashMap<>();
  private final MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();

  /** What the stubbed resolver was called with, and what it returns. */
  private Resolution resolution;

  private List<String> resolvedAttributes;
  private Map<String, String> resolvedValues;
  private MultiAttributeCredentialResolver.ThrottleConfig resolvedThrottle;
  private MultiAttributeCredentialResolver.SourceThrottleConfig resolvedSourceThrottle;
  private String resolvedSourceAddress;
  private Set<String> optional = Set.of();
  private final Response challengeResponse = mock(Response.class);
  private final AtomicReference<String> renderedError = new AtomicReference<>();

  private final MultiAttributeIdentifyAuthenticator authenticator =
      new MultiAttributeIdentifyAuthenticator() {
        @Override
        protected Map<String, String> collectSubmittedValues(
            KeycloakSession session,
            List<String> matchAttributes,
            MultivaluedMap<String, String> formData) {
          Map<String, String> values = new HashMap<>();
          matchAttributes.forEach(attribute -> values.put(attribute, formData.getFirst(attribute)));
          return values;
        }

        @Override
        protected Set<String> optionalAttributes(
            AuthenticationFlowContext context, List<String> matchAttributes) {
          return optional;
        }

        @Override
        protected Resolution resolveIdentifiedUser(
            KeycloakSession session,
            RealmModel realm,
            List<String> matchAttributes,
            Map<String, String> submittedValues,
            MultiAttributeCredentialResolver.ThrottleConfig throttleConfig,
            MultiAttributeCredentialResolver.SourceThrottleConfig sourceThrottleConfig,
            String sourceAddress) {
          resolvedAttributes = matchAttributes;
          resolvedValues = submittedValues;
          resolvedThrottle = throttleConfig;
          resolvedSourceThrottle = sourceThrottleConfig;
          resolvedSourceAddress = sourceAddress;
          return resolution;
        }

        @Override
        protected Response challenge(
            AuthenticationFlowContext context,
            MultivaluedMap<String, String> formData,
            String error) {
          renderedError.set(error);
          return challengeResponse;
        }
      };

  @BeforeEach
  void setUp() {
    config.put(Utils.MATCH_ATTRIBUTES, "dateOfBirth##nationalId");
    formData.add("dateOfBirth", "1990-01-01");
    formData.add("nationalId", "X123");
    lenient().when(context.getHttpRequest()).thenReturn(httpRequest);
    lenient().when(httpRequest.getDecodedFormParameters()).thenReturn(formData);
    lenient().when(context.getAuthenticatorConfig()).thenReturn(authConfig);
    lenient().when(authConfig.getConfig()).thenReturn(config);
    lenient().when(context.getSession()).thenReturn(session);
    lenient().when(context.getRealm()).thenReturn(realm);
    lenient().when(context.getEvent()).thenReturn(event);
    lenient().when(context.getAuthenticationSession()).thenReturn(authenticationSession);
    lenient().when(session.getContext()).thenReturn(keycloakContext);
    lenient().when(keycloakContext.getConnection()).thenReturn(clientConnection);
    lenient().when(clientConnection.getRemoteAddr()).thenReturn("203.0.113.7");
  }

  @Test
  void uniqueMatch_setsTheUserAndSucceedsWithoutACredentialType() {
    UserModel alice = mock(UserModel.class);
    resolution = Resolution.success(alice);

    authenticator.action(context);

    InOrder inOrder = inOrder(context);
    inOrder.verify(context).setUser(alice);
    inOrder.verify(context).success();
    verify(context, never()).clearUser();
    verify(context, never()).success(anyString());
    verify(context, never()).forceChallenge(any());
    verify(context, never()).failureChallenge(any(), any());
  }

  @Test
  void passesTheSubmittedValuesThrottlesAndClientAddress() {
    config.put(Utils.TUPLE_MAX_FAILURES, "7");
    config.put(Utils.SOURCE_MAX_FAILURES, "11");
    config.put(Utils.SOURCE_FAILURE_WINDOW_SECONDS, "120");
    resolution = Resolution.failure();

    authenticator.action(context);

    assertEquals(List.of("dateOfBirth", "nationalId"), resolvedAttributes);
    assertEquals(Map.of("dateOfBirth", "1990-01-01", "nationalId", "X123"), resolvedValues);
    assertEquals(7, resolvedThrottle.tupleMaxFailures());
    assertEquals(11, resolvedSourceThrottle.maxFailures());
    assertEquals(120, resolvedSourceThrottle.failureWindowSeconds());
    assertEquals("203.0.113.7", resolvedSourceAddress);
  }

  @Test
  void sourceThrottleDefaultsApplyWithoutConfig() {
    resolution = Resolution.failure();

    authenticator.action(context);

    assertEquals(
        MultiAttributeCredentialResolver.SourceThrottleConfig.defaults(), resolvedSourceThrottle);
  }

  @Test
  void missingConnection_passesNoAddress() {
    when(keycloakContext.getConnection()).thenReturn(null);
    resolution = Resolution.failure();

    authenticator.action(context);

    assertNull(resolvedSourceAddress);
  }

  @Test
  void blankOptionalAttributeIsLeftOutOfTheMatch() {
    optional = Set.of("nationalId");
    formData.putSingle("nationalId", "");
    resolution = Resolution.failure();

    authenticator.action(context);

    assertEquals(List.of("dateOfBirth"), resolvedAttributes);
  }

  @Test
  void noMatch_showsTheGenericErrorAndChargesNobody() {
    resolution = Resolution.failure();

    authenticator.action(context);

    assertEquals(
        AbstractMultiAttributeFormAuthenticator.INVALID_CREDENTIALS_MESSAGE, renderedError.get());
    verify(event).error(Errors.USER_NOT_FOUND);
    InOrder inOrder = inOrder(context, authenticationSession);
    inOrder.verify(context).forceChallenge(challengeResponse);
    inOrder
        .verify(authenticationSession)
        .removeAuthNote(AbstractUsernameFormAuthenticator.ATTEMPTED_USERNAME);
    verify(context, never()).setUser(any());
    verify(context, never()).clearUser();
    verify(context, never()).failureChallenge(any(), any());
    verify(context, never()).success();
  }

  @Test
  void lockedOutMatch_showsTheSameGenericErrorAndChargesNobody() {
    for (LockoutState state : List.of(LockoutState.TEMPORARY, LockoutState.PERMANENT)) {
      AuthenticationFlowContext lockedContext = mock(AuthenticationFlowContext.class);
      EventBuilder lockedEvent = mock(EventBuilder.class);
      when(lockedContext.getHttpRequest()).thenReturn(httpRequest);
      when(lockedContext.getAuthenticatorConfig()).thenReturn(authConfig);
      when(lockedContext.getSession()).thenReturn(session);
      when(lockedContext.getRealm()).thenReturn(realm);
      when(lockedContext.getEvent()).thenReturn(lockedEvent);
      resolution = new Resolution(java.util.Optional.empty(), java.util.Optional.empty(), state);
      renderedError.set(null);

      authenticator.action(lockedContext);

      assertEquals(
          AbstractMultiAttributeFormAuthenticator.INVALID_CREDENTIALS_MESSAGE, renderedError.get());
      verify(lockedEvent)
          .error(
              state == LockoutState.PERMANENT
                  ? Errors.USER_DISABLED
                  : Errors.USER_TEMPORARILY_DISABLED);
      verify(lockedContext).forceChallenge(challengeResponse);
      verify(lockedContext, never()).setUser(any());
      verify(lockedContext, never()).clearUser();
      verify(lockedContext, never()).failureChallenge(any(), any());
    }
  }

  @Test
  void cancel_cancelsTheLoginWithoutResolving() {
    formData.add("cancel", "");

    authenticator.action(context);

    verify(context).cancelLogin();
    assertNull(resolvedAttributes);
  }

  @Test
  void challenge_hidesTheCredentialField() {
    LoginFormsProvider form = mock(LoginFormsProvider.class);
    when(context.form()).thenReturn(form);
    when(form.createForm(AbstractMultiAttributeFormAuthenticator.FORM_FTL))
        .thenReturn(challengeResponse);
    mockEmptyUserProfile();

    Response response =
        new MultiAttributeIdentifyAuthenticator()
            .challenge(context, new MultivaluedHashMap<>(), null);

    assertEquals(challengeResponse, response);
    verify(form).setAttribute("matchAttributes", List.of("dateOfBirth", "nationalId"));
    verify(form)
        .setAttribute(AbstractMultiAttributeFormAuthenticator.CREDENTIAL_HIDDEN_ATTRIBUTE, true);
  }

  @Test
  void passwordFormChallenge_keepsTheCredentialField() {
    LoginFormsProvider form = mock(LoginFormsProvider.class);
    when(context.form()).thenReturn(form);
    when(form.createForm(AbstractMultiAttributeFormAuthenticator.FORM_FTL))
        .thenReturn(challengeResponse);
    mockEmptyUserProfile();

    new MultiAttributePasswordAuthenticator().challenge(context, new MultivaluedHashMap<>(), null);

    verify(form, never())
        .setAttribute(
            eq(AbstractMultiAttributeFormAuthenticator.CREDENTIAL_HIDDEN_ATTRIBUTE), any());
  }

  @Test
  void factory_describesAnIdentifyOnlyStep() {
    MultiAttributeIdentifyAuthenticator factory = new MultiAttributeIdentifyAuthenticator();

    assertEquals("multi-attribute-identify-form", factory.getId());
    assertNull(factory.getReferenceCategory());
    assertFalse(factory.requiresUser());
    assertFalse(factory.isUserSetupAllowed());
    assertTrue(factory.isConfigurable());
    assertEquals(
        List.of(Requirement.REQUIRED, Requirement.ALTERNATIVE, Requirement.DISABLED),
        List.of(factory.getRequirementChoices()));
    assertTrue(factory.getHelpText().contains("add a step that checks a credential"));
  }

  @Test
  void factory_sourceThrottleIsOnByDefault() {
    ProviderConfigProperty property =
        new MultiAttributeIdentifyAuthenticator()
            .getConfigProperties().stream()
                .filter(p -> Utils.SOURCE_MAX_FAILURES.equals(p.getName()))
                .findFirst()
                .orElseThrow();

    assertEquals(Utils.SOURCE_MAX_FAILURES_DEFAULT, property.getDefaultValue());
  }

  @Test
  void factory_configHasNoCredentialSettings() {
    List<String> names =
        new MultiAttributeIdentifyAuthenticator()
            .getConfigProperties().stream().map(ProviderConfigProperty::getName).toList();

    assertTrue(names.contains(Utils.MATCH_ATTRIBUTES));
    assertTrue(names.contains(Utils.TUPLE_MAX_FAILURES));
    assertTrue(names.contains(Utils.TUPLE_FAILURE_WINDOW_SECONDS));
    assertTrue(names.contains(Utils.SOURCE_MAX_FAILURES));
    assertTrue(names.contains(Utils.SOURCE_FAILURE_WINDOW_SECONDS));
    assertTrue(names.contains(Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS));
    assertTrue(
        names.contains(AbstractMultiAttributeFormAuthenticator.EXISTING_USER_SESSION_POLICY));
    assertTrue(names.contains(Utils.HONOR_USER_PROFILE_REQUIRED));
    assertFalse(names.contains(EncryptedAttributeCredential.POLICY));
    assertFalse(names.contains(EncryptedAttributeCredential.ATTRIBUTE));
    assertFalse(names.contains(Utils.MAX_CANDIDATES));
    assertEquals(names.size(), Set.copyOf(names).size());
  }

  private void mockEmptyUserProfile() {
    UserProfileProvider userProfileProvider = mock(UserProfileProvider.class);
    UserProfile userProfile = mock(UserProfile.class);
    Attributes attributes = mock(Attributes.class);
    UPConfig configuration = new UPConfig();
    configuration.setAttributes(List.of());
    lenient().when(userProfile.getAttributes()).thenReturn(attributes);
    lenient().when(userProfileProvider.getConfiguration()).thenReturn(configuration);
    lenient()
        .when(userProfileProvider.create(eq(UserProfileContext.REGISTRATION), isNull(), isNull()))
        .thenReturn(userProfile);
    lenient().when(session.getProvider(UserProfileProvider.class)).thenReturn(userProfileProvider);
  }
}
