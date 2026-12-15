// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.ArgumentMatchers.*;
import static org.mockito.Mockito.*;

import jakarta.ws.rs.core.MultivaluedHashMap;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import java.net.URI;
import java.util.HashMap;
import java.util.Map;
import java.util.stream.Stream;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.events.EventBuilder;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.http.HttpRequest;
import org.keycloak.models.AuthenticationExecutionModel;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.SubjectCredentialManager;
import org.keycloak.models.UserModel;
import org.keycloak.representations.userprofile.config.UPConfig;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.keycloak.sessions.RootAuthenticationSessionModel;
import org.keycloak.userprofile.UserProfileProvider;
import sequent.keycloak.authenticator.credential.MessageOTPCredentialModel;
import sequent.keycloak.authenticator.gateway.SmsSenderProvider;

class MessageOTPSecretLoggingTest {
  private static final String CODE = "482619";
  private static final String PHONE = "+15550123456";
  private final MessageOTPAuthenticator authenticator = new MessageOTPAuthenticator();
  private final AuthenticationFlowContext context = mock(AuthenticationFlowContext.class);
  private final AuthenticationSessionModel authSession = mock(AuthenticationSessionModel.class);
  private final KeycloakSession session = mock(KeycloakSession.class);
  private final UserModel user = mock(UserModel.class);
  private final RealmModel realm = mock(RealmModel.class);
  private final EventBuilder event = mock(EventBuilder.class, RETURNS_SELF);
  private final LoginFormsProvider form = mock(LoginFormsProvider.class, RETURNS_SELF);
  private final Response response = mock(Response.class);
  private final SmsSenderProvider sms = mock(SmsSenderProvider.class);
  private final Map<String, String> notes = new HashMap<>();
  private final Map<String, String> configMap = new HashMap<>();
  private final MultivaluedMap<String, String> parameters = new MultivaluedHashMap<>();

  @BeforeEach
  void setup() {
    RootAuthenticationSessionModel rootSession = mock(RootAuthenticationSessionModel.class);
    when(rootSession.getId()).thenReturn("synthetic-session");
    when(authSession.getParentSession()).thenReturn(rootSession);
    when(authSession.getRealm()).thenReturn(realm);
    when(realm.getName()).thenReturn("synthetic-realm");
    when(authSession.getAuthNote(anyString())).thenAnswer(i -> notes.get(i.getArgument(0)));
    doAnswer(i -> notes.put(i.getArgument(0), i.getArgument(1)))
        .when(authSession)
        .setAuthNote(anyString(), anyString());
    doAnswer(i -> notes.remove(i.getArgument(0))).when(authSession).removeAuthNote(anyString());
    when(context.getAuthenticationSession()).thenReturn(authSession);
    when(context.getSession()).thenReturn(session);
    when(context.getRealm()).thenReturn(realm);
    when(context.getUser()).thenReturn(user);
    when(context.getEvent()).thenReturn(event);
    when(context.form()).thenReturn(form);
    when(form.createForm(anyString())).thenReturn(response);
    when(form.createErrorPage(any())).thenReturn(response);
    HttpRequest request = mock(HttpRequest.class);
    when(context.getHttpRequest()).thenReturn(request);
    when(request.getDecodedFormParameters()).thenReturn(parameters);
    AuthenticationExecutionModel execution = new AuthenticationExecutionModel();
    execution.setRequirement(AuthenticationExecutionModel.Requirement.REQUIRED);
    when(context.getExecution()).thenReturn(execution);
    UserProfileProvider profiles = mock(UserProfileProvider.class);
    when(session.getProvider(UserProfileProvider.class)).thenReturn(profiles);
    UPConfig profileConfig = new UPConfig();
    profileConfig.setAttributes(java.util.List.of());
    when(profiles.getConfiguration()).thenReturn(profileConfig);
    when(user.getAttributes()).thenReturn(Map.of());
    when(user.getFirstAttribute(MessageOTPAuthenticator.MOBILE_NUMBER_FIELD)).thenReturn(PHONE);
    SubjectCredentialManager credentials = mock(SubjectCredentialManager.class);
    when(user.credentialManager()).thenReturn(credentials);
    when(credentials.getStoredCredentialsByTypeStream(MessageOTPCredentialModel.TYPE))
        .thenAnswer(i -> Stream.of(MessageOTPCredentialModel.create(true)));
    when(session.getProvider(SmsSenderProvider.class)).thenReturn(sms);
    configMap.put(Utils.ONE_TIME_LINK, "false");
    configMap.put(Utils.DEFERRED_USER_ATTRIBUTE, "false");
    configMap.put(Utils.CODE_LENGTH, "6");
    configMap.put(Utils.CODE_TTL, "300");
    configMap.put(Utils.RESEND_ACTIVATION_TIMER, "60");
    configMap.put(Utils.MESSAGE_COURIER_ATTRIBUTE, "SMS");
    configMap.put(Utils.TEL_USER_ATTRIBUTE, MessageOTPAuthenticator.MOBILE_NUMBER_FIELD);
    AuthenticatorConfigModel config = new AuthenticatorConfigModel();
    config.setConfig(configMap);
    when(context.getAuthenticatorConfig()).thenReturn(config);
    notes.put(Utils.CODE, CODE);
    notes.put(Utils.CODE_TTL, Long.toString(System.currentTimeMillis() + 300_000));
  }

  @Test
  void incorrectCodeProducesOnlyTheStableErrorAndAllowsRetry() throws Exception {
    parameters.putSingle(Utils.CODE, "190283\nforged-log-entry");
    authenticator.action(context);
    verify(event).error(MessageOTPAuthenticator.INVALID_CODE);
    verify(context).failureChallenge(AuthenticationFlowError.INVALID_CREDENTIALS, response);
    verify(context, never()).success();
    verify(sms).sendFeedback(PHONE, false, realm, user, session);
    assertEquals(CODE, notes.get(Utils.CODE));
  }

  @Test
  void initialAndThrottledResendFormsDoNotLogTheStoredCode() throws Exception {
    // Long enough for the resend to stay throttled however slowly the test runs.
    configMap.put(Utils.RESEND_ACTIVATION_TIMER, "3600000");
    try (CapturedLogs logs = new CapturedLogs(MessageOTPAuthenticator.class)) {
      authenticator.authenticate(context);
      parameters.putSingle("resend", "true");
      authenticator.action(context);
      assertFalse(logs.text().isEmpty());
      assertFalse(logs.text().contains(CODE));
    }
    verify(context, times(2)).challenge(response);
    verifyNoInteractions(sms);
    assertEquals(CODE, notes.get(Utils.CODE));
  }

  @Test
  void allowedResendDeliversANewCodeAndKeepsItOutOfEventsAndLogs() throws Exception {
    notes.put(Utils.CODE_TTL, "1");
    parameters.putSingle("resend", "true");
    when(sms.send(eq(PHONE), anyString(), anyList(), eq(realm), eq(user), eq(session)))
        .thenAnswer(i -> "Your code is " + ((java.util.List<?>) i.getArgument(2)).get(1));
    try (CapturedLogs logs = new CapturedLogs(MessageOTPAuthenticator.class)) {
      authenticator.action(context);
      String generatedCode = notes.get(Utils.CODE);
      assertNotNull(generatedCode);
      assertTrue(generatedCode.matches("[0-9]{6}"));
      assertFalse(logs.text().contains(CODE));
      assertFalse(logs.text().contains(generatedCode));
      verify(event).detail("msgBody", "Your code is ******");
    }
    verify(context).challenge(response);
    verify(sms)
        .send(
            eq(PHONE),
            eq(Utils.SEND_CODE_SMS_I18N_KEY),
            anyList(),
            eq(realm),
            eq(user),
            eq(session));
    parameters.clear();
    parameters.putSingle(Utils.CODE, notes.get(Utils.CODE));
    authenticator.action(context);
    verify(context).success();
    assertNull(notes.get(Utils.CODE));
  }

  @Test
  void actionLinkIsBuiltWithoutLoggingItsToken() {
    String token = "synthetic-action-token";
    try (CapturedLogs logs = new CapturedLogs(Utils.class)) {
      assertEquals(
          "https://auth.example/realms/test/login-actions/action-token?key="
              + token
              + "&client_id=portal",
          Utils.actionTokenBuilder(URI.create("https://auth.example/"), token, "portal")
              .build("test")
              .toString());
      assertTrue(logs.text().contains("actionTokenBuilder()"));
      assertFalse(logs.text().contains(token));
    }
  }
}
