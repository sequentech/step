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
import static org.mockito.Mockito.inOrder;
import static org.mockito.Mockito.lenient;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import jakarta.ws.rs.core.MultivaluedHashMap;
import jakarta.ws.rs.core.MultivaluedMap;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.stream.Stream;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.extension.ExtendWith;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.common.ClientConnection;
import org.keycloak.credential.hash.PasswordHashProvider;
import org.keycloak.events.Errors;
import org.keycloak.events.EventBuilder;
import org.keycloak.http.HttpRequest;
import org.keycloak.models.AuthenticationExecutionModel.Requirement;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakContext;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserLoginFailureModel;
import org.keycloak.models.UserLoginFailureProvider;
import org.keycloak.models.UserModel;
import org.keycloak.models.UserProvider;
import org.keycloak.provider.ProviderConfigProperty;
import org.mockito.InOrder;
import org.mockito.Mock;
import org.mockito.junit.jupiter.MockitoExtension;

@ExtendWith(MockitoExtension.class)
class MultiAttributeIdentifyDirectGrantAuthenticatorTest {

  private static final int LOOKUP_LIMIT =
      Integer.parseInt(Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT);

  private final MultiAttributeIdentifyDirectGrantAuthenticator authenticator =
      new MultiAttributeIdentifyDirectGrantAuthenticator();

  @Mock private AuthenticationFlowContext context;
  @Mock private KeycloakSession session;
  @Mock private RealmModel realm;
  @Mock private UserProvider userProvider;
  @Mock private AuthenticatorConfigModel authConfig;
  @Mock private HttpRequest httpRequest;
  @Mock private EventBuilder event;
  @Mock private PasswordHashProvider passwordHashProvider;
  @Mock private KeycloakContext keycloakContext;
  @Mock private ClientConnection clientConnection;
  private final FakeSingleUseObjectProvider singleUseObjects = new FakeSingleUseObjectProvider();
  private final Map<String, String> config = new HashMap<>();

  @BeforeEach
  void setUp() {
    lenient().when(session.users()).thenReturn(userProvider);
    lenient().when(context.getSession()).thenReturn(session);
    lenient().when(context.getRealm()).thenReturn(realm);
    lenient().when(context.getHttpRequest()).thenReturn(httpRequest);
    lenient().when(context.getAuthenticatorConfig()).thenReturn(authConfig);
    lenient().when(context.getEvent()).thenReturn(event);
    lenient().when(authConfig.getConfig()).thenReturn(config);
    lenient().when(realm.getId()).thenReturn("test-realm");
    lenient()
        .when(session.getProvider(PasswordHashProvider.class))
        .thenReturn(passwordHashProvider);
    lenient().when(session.singleUseObjects()).thenReturn(singleUseObjects);
    lenient().when(session.getContext()).thenReturn(keycloakContext);
    lenient().when(keycloakContext.getConnection()).thenReturn(clientConnection);
    lenient().when(clientConnection.getRemoteAddr()).thenReturn("203.0.113.7");
  }

  private void ivrConfig(String field, String kind, String mapsTo) {
    config.put("field", field);
    config.put("max_digits", "8##10");
    config.put("kind", kind);
    config.put("maps_to", mapsTo);
  }

  private void formParams(String... keyValuePairs) {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    for (int i = 0; i < keyValuePairs.length; i += 2) {
      formData.add(keyValuePairs[i], keyValuePairs[i + 1]);
    }
    lenient().when(httpRequest.getDecodedFormParameters()).thenReturn(formData);
  }

  private UserModel storeReturns(String dob, String memberId, UserModel... users) {
    lenient()
        .when(
            userProvider.searchForUserStream(
                realm,
                Map.of("dob", dob, "memberId", memberId, UserModel.EXACT, "true"),
                0,
                LOOKUP_LIMIT))
        .thenAnswer(invocation -> Stream.of(users));
    return users.length == 0 ? null : users[0];
  }

  private static UserModel user(String id) {
    UserModel user = mock(UserModel.class);
    lenient().when(user.getId()).thenReturn(id);
    lenient().when(user.isEnabled()).thenReturn(true);
    return user;
  }

  private void verifyGenericFailure() {
    verify(context).failure(any(AuthenticationFlowError.class), any());
    verify(context, never()).setUser(any());
    verify(context, never()).clearUser();
    verify(context, never()).success();
  }

  @Test
  void uniqueMatch_setsTheUserAndSucceedsWithoutACredentialType() {
    ivrConfig("dob##member", "identifier##identifier", "dob##memberId");
    formParams("dob", "1990-01-01", "memberId", "M42");
    UserModel alice = storeReturns("1990-01-01", "M42", user("alice"));

    authenticator.authenticate(context);

    InOrder inOrder = inOrder(context);
    inOrder.verify(context).setUser(alice);
    inOrder.verify(context).success();
    // Since Keycloak 26.8.3 clearUser() restarts the flow, whose first step is this one: endlessly.
    verify(context, never()).clearUser();
    verify(context, never()).success(anyString());
    verify(context, never()).failure(any(), any());
  }

  @Test
  void kindIsMatchedCaseInsensitively() {
    ivrConfig("dob##member", "Identifier## IDENTIFIER", "dob##memberId");
    formParams("dob", "1990-01-01", "memberId", "M42");
    UserModel alice = storeReturns("1990-01-01", "M42", user("alice"));

    authenticator.authenticate(context);

    verify(context).setUser(alice);
  }

  @Test
  void dateFormatNormalizesTheCollectedDigits() {
    ivrConfig("dob##member", "identifier##identifier", "dob##memberId");
    config.put("date_format", "MMDDYYYY##");
    formParams("dob", "01311990", "memberId", "M42");
    UserModel alice = storeReturns("1990-01-31", "M42", user("alice"));

    authenticator.authenticate(context);

    verify(context).setUser(alice);
    verify(context).success();
  }

  @Test
  void noMatch_failsGenerically() {
    ivrConfig("dob##member", "identifier##identifier", "dob##memberId");
    formParams("dob", "1990-01-01", "memberId", "M42");
    storeReturns("1990-01-01", "M42");

    authenticator.authenticate(context);

    verifyGenericFailure();
    verify(event).error(Errors.INVALID_USER_CREDENTIALS);
  }

  @Test
  void severalMatches_failGenerically() {
    ivrConfig("dob##member", "identifier##identifier", "dob##memberId");
    formParams("dob", "1990-01-01", "memberId", "M42");
    storeReturns("1990-01-01", "M42", user("alice"), user("bob"));

    authenticator.authenticate(context);

    verifyGenericFailure();
  }

  @Test
  void missingParameter_failsWithoutALookup() {
    ivrConfig("dob##member", "identifier##identifier", "dob##memberId");
    formParams("dob", "1990-01-01");

    authenticator.authenticate(context);

    verifyGenericFailure();
    verify(userProvider, never()).searchForUserStream(any(), any(Map.class), any(), any());
  }

  @Test
  void lockedOutMatch_failsWithTheSameResponse() {
    ivrConfig("dob##member", "identifier##identifier", "dob##memberId");
    formParams("dob", "1990-01-01", "memberId", "M42");
    UserModel alice = storeReturns("1990-01-01", "M42", user("alice"));
    when(realm.isBruteForceProtected()).thenReturn(true);
    UserLoginFailureProvider loginFailures = mock(UserLoginFailureProvider.class);
    UserLoginFailureModel failure = mock(UserLoginFailureModel.class);
    when(session.loginFailures()).thenReturn(loginFailures);
    when(loginFailures.getUserLoginFailure(realm, alice.getId())).thenReturn(failure);
    when(failure.getFailedLoginNotBefore())
        .thenReturn((int) (System.currentTimeMillis() / 1000) + 600);

    authenticator.authenticate(context);

    verifyGenericFailure();
    verify(event).error(Errors.USER_TEMPORARILY_DISABLED);
    verify(event, never()).error(Errors.INVALID_USER_CREDENTIALS);
  }

  @Test
  void secretKind_isRejectedAsMisconfigured() {
    ivrConfig("dob##pin", "identifier##secret", "dob##password");
    formParams("dob", "1990-01-01", "password", "1234");

    authenticator.authenticate(context);

    verifyGenericFailure();
    verify(userProvider, never()).searchForUserStream(any(), any(Map.class), any(), any());
  }

  @Test
  void kindCountMismatch_isRejectedAsMisconfigured() {
    ivrConfig("dob##member", "identifier", "dob##memberId");
    formParams("dob", "1990-01-01", "memberId", "M42");

    authenticator.authenticate(context);

    verifyGenericFailure();
    verify(userProvider, never()).searchForUserStream(any(), any(Map.class), any(), any());
  }

  @Test
  void emptyConfig_isRejectedAsMisconfigured() {
    formParams("dob", "1990-01-01");

    authenticator.authenticate(context);

    verifyGenericFailure();
    verify(userProvider, never()).searchForUserStream(any(), any(Map.class), any(), any());
  }

  @Test
  void sourceThrottle_blocksTheCallerAfterMaxFailures() {
    ivrConfig("dob##member", "identifier##identifier", "dob##memberId");
    config.put(Utils.SOURCE_MAX_FAILURES, "2");
    storeReturns("1990-01-01", "A1");
    storeReturns("1990-01-01", "A2");
    UserModel alice = storeReturns("1990-01-01", "M42", user("alice"));
    formParams("dob", "1990-01-01", "memberId", "A1");
    authenticator.authenticate(context);
    formParams("dob", "1990-01-01", "memberId", "A2");
    authenticator.authenticate(context);

    formParams("dob", "1990-01-01", "memberId", "M42");
    authenticator.authenticate(context);

    verify(context, never()).setUser(alice);

    when(clientConnection.getRemoteAddr()).thenReturn("198.51.100.9");
    authenticator.authenticate(context);

    verify(context).setUser(alice);
  }

  @Test
  void sourceThrottle_isOffByDefault() {
    ivrConfig("dob##member", "identifier##identifier", "dob##memberId");
    UserModel alice = storeReturns("1990-01-01", "M42", user("alice"));
    int defaultBrowserLimit = Integer.parseInt(Utils.SOURCE_MAX_FAILURES_DEFAULT);
    for (int i = 0; i <= defaultBrowserLimit; i++) {
      String memberId = "A" + i;
      storeReturns("1990-01-01", memberId);
      formParams("dob", "1990-01-01", "memberId", memberId);
      authenticator.authenticate(context);
    }

    formParams("dob", "1990-01-01", "memberId", "M42");
    authenticator.authenticate(context);

    verify(context).setUser(alice);
  }

  @Test
  void sourceThrottle_propertyDefaultsToOff() {
    ProviderConfigProperty property =
        authenticator.getConfigProperties().stream()
            .filter(p -> Utils.SOURCE_MAX_FAILURES.equals(p.getName()))
            .findFirst()
            .orElseThrow();

    assertEquals("0", property.getDefaultValue());
  }

  @Test
  void factory_describesAnIdentifyOnlyStep() {
    assertEquals("multi-attribute-identify-direct", authenticator.getId());
    assertTrue(authenticator.getId().length() <= 36);
    assertNull(authenticator.getReferenceCategory());
    assertFalse(authenticator.requiresUser());
    assertEquals(List.of(Requirement.REQUIRED), List.of(authenticator.getRequirementChoices()));
    assertTrue(authenticator.getHelpText().contains("add a Direct Grant step that checks"));
  }

  @Test
  void factory_configCoversTheIvrContractAndThrottles() {
    List<String> names =
        authenticator.getConfigProperties().stream().map(ProviderConfigProperty::getName).toList();

    assertEquals(
        List.of(
            "field",
            "max_digits",
            "kind",
            "maps_to",
            "prompt_key",
            "date_format",
            Utils.TUPLE_MAX_FAILURES,
            Utils.TUPLE_FAILURE_WINDOW_SECONDS,
            Utils.SOURCE_MAX_FAILURES,
            Utils.SOURCE_FAILURE_WINDOW_SECONDS,
            Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS),
        names);
  }

  @Test
  void passwordVariantStillOffersItsCredentialConfig() {
    List<String> names =
        new MultiAttributePasswordDirectGrantAuthenticator()
            .getConfigProperties().stream().map(ProviderConfigProperty::getName).toList();

    assertTrue(names.containsAll(List.of("field", "max_digits", "kind", "maps_to", "prompt_key")));
  }
}
