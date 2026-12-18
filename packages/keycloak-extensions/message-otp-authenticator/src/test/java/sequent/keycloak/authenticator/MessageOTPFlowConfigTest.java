// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.authenticator;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import jakarta.ws.rs.core.MultivaluedHashMap;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.stream.Stream;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.keycloak.authentication.AuthenticationProcessor;
import org.keycloak.authentication.RequiredActionContext;
import org.keycloak.credential.CredentialModel;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.http.HttpRequest;
import org.keycloak.models.AuthenticationExecutionModel;
import org.keycloak.models.AuthenticationExecutionModel.Requirement;
import org.keycloak.models.AuthenticationFlowBindings;
import org.keycloak.models.AuthenticationFlowModel;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.ClientModel;
import org.keycloak.models.KeycloakContext;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.SubjectCredentialManager;
import org.keycloak.models.UserModel;
import org.keycloak.models.UserProvider;
import org.keycloak.services.resources.LoginActionsService;
import org.keycloak.sessions.AuthenticationSessionModel;
import sequent.keycloak.authenticator.credential.MessageOTPCredentialModel;

/**
 * A realm can hold several message OTP steps. Their settings must come from the ones in the login
 * flow the voter is going through, not from whichever step the realm lists first.
 */
class MessageOTPFlowConfigTest {

  private static final String PHONE_ATTRIBUTE = MessageOTPAuthenticator.MOBILE_NUMBER_FIELD;
  private static final String PHONE_NUMBER = "+34600000000";
  private static final String SENT_CODE = "987654";
  private static final String TEST_CODE = "123456";

  private final KeycloakSession session = mock(KeycloakSession.class);
  private final RealmModel realm = mock(RealmModel.class);
  private final ClientModel client = mock(ClientModel.class);
  private final AuthenticationSessionModel authSession = mock(AuthenticationSessionModel.class);
  private final SubjectCredentialManager credentials = mock(SubjectCredentialManager.class);
  private final UserModel user = mock(UserModel.class);

  private final Map<String, AuthenticationFlowModel> flows = new LinkedHashMap<>();
  private final Map<String, List<AuthenticationExecutionModel>> executions = new HashMap<>();

  @BeforeEach
  void setUp() {
    KeycloakContext context = mock(KeycloakContext.class);
    when(session.getContext()).thenReturn(context);
    when(context.getAuthenticationSession()).thenReturn(authSession);
    when(authSession.getRealm()).thenReturn(realm);
    when(authSession.getClient()).thenReturn(client);
    when(client.getRealm()).thenReturn(realm);
    when(realm.getAuthenticationFlowsStream()).thenAnswer(call -> flows.values().stream());
    when(realm.getAuthenticationFlowById(anyString()))
        .thenAnswer(call -> flows.get(call.<String>getArgument(0)));
    when(realm.getAuthenticationExecutionsStream(anyString()))
        .thenAnswer(
            call -> executions.getOrDefault(call.<String>getArgument(0), List.of()).stream());

    when(user.getFirstAttribute(PHONE_ATTRIBUTE)).thenReturn(PHONE_NUMBER);
    when(user.credentialManager()).thenReturn(credentials);
    when(credentials.getStoredCredentialsByTypeStream(MessageOTPCredentialModel.TYPE))
        .thenAnswer(call -> Stream.empty());
    when(credentials.createStoredCredential(any(CredentialModel.class)))
        .thenAnswer(call -> call.getArgument(0));
  }

  private AuthenticationFlowModel flow(String id) {
    AuthenticationFlowModel flow = new AuthenticationFlowModel();
    flow.setId(id);
    flows.put(id, flow);
    return flow;
  }

  private AuthenticationExecutionModel execution(String flowId, Requirement requirement) {
    AuthenticationExecutionModel execution = new AuthenticationExecutionModel();
    execution.setRequirement(requirement);
    executions.computeIfAbsent(flowId, id -> new ArrayList<>()).add(execution);
    return execution;
  }

  private void subFlow(String parentId, String id, Requirement requirement) {
    flow(id);
    AuthenticationExecutionModel execution = execution(parentId, requirement);
    execution.setAuthenticatorFlow(true);
    execution.setFlowId(id);
  }

  private void otpStep(String flowId, Requirement requirement, Map<String, String> settings) {
    String configId = flowId + "-otp-" + executions.getOrDefault(flowId, List.of()).size();
    Map<String, String> values = new HashMap<>(settings);
    values.put(Utils.TEL_USER_ATTRIBUTE, PHONE_ATTRIBUTE);
    AuthenticatorConfigModel config = new AuthenticatorConfigModel();
    config.setId(configId);
    config.setConfig(values);
    when(realm.getAuthenticatorConfigById(configId)).thenReturn(config);
    AuthenticationExecutionModel execution = execution(flowId, requirement);
    execution.setAuthenticator(MessageOTPAuthenticatorFactory.PROVIDER_ID);
    execution.setAuthenticatorConfig(configId);
  }

  private static Map<String, String> autoCreate(boolean enabled) {
    return Map.of(Utils.AUTO_CREATE_CREDENTIAL_ATTRIBUTE, String.valueOf(enabled));
  }

  private static Map<String, String> testMode(String code) {
    return Map.of(
        Utils.TEST_MODE_ATTRIBUTE,
        "true",
        Utils.TEST_MODE_CODE_ATTRIBUTE,
        code,
        Utils.MESSAGE_COURIER_ATTRIBUTE,
        "SMS");
  }

  private boolean configuredFor() {
    return new MessageOTPAuthenticator().configuredFor(session, realm, user);
  }

  // Which step decides whether the voter is asked for a code

  @Test
  void autoCreateIsReadFromTheBrowserFlowAndNotFromAnEarlierOne() {
    flow("registration");
    otpStep("registration", Requirement.REQUIRED, autoCreate(false));
    AuthenticationFlowModel browser = flow("browser");
    subFlow("browser", "otp", Requirement.CONDITIONAL);
    otpStep("otp", Requirement.REQUIRED, autoCreate(true));
    when(realm.getBrowserFlow()).thenReturn(browser);

    assertTrue(configuredFor());
    verify(credentials).createStoredCredential(any(CredentialModel.class));
  }

  @Test
  void autoCreateInAnotherFlowDoesNotApply() {
    flow("registration");
    otpStep("registration", Requirement.REQUIRED, autoCreate(true));
    AuthenticationFlowModel browser = flow("browser");
    otpStep("browser", Requirement.REQUIRED, autoCreate(false));
    when(realm.getBrowserFlow()).thenReturn(browser);

    assertFalse(configuredFor());
    verify(credentials, never()).createStoredCredential(any(CredentialModel.class));
  }

  @Test
  void theFlowSetOnTheClientIsUsed() {
    AuthenticationFlowModel browser = flow("browser");
    otpStep("browser", Requirement.REQUIRED, autoCreate(true));
    when(realm.getBrowserFlow()).thenReturn(browser);
    flow("kiosk");
    otpStep("kiosk", Requirement.REQUIRED, autoCreate(false));
    when(client.getAuthenticationFlowBindingOverride(AuthenticationFlowBindings.BROWSER_BINDING))
        .thenReturn("kiosk");

    assertFalse(configuredFor());
  }

  @Test
  void theRegistrationFlowIsUsedWhileRegistering() {
    AuthenticationFlowModel browser = flow("browser");
    otpStep("browser", Requirement.REQUIRED, autoCreate(false));
    when(realm.getBrowserFlow()).thenReturn(browser);
    AuthenticationFlowModel registration = flow("registration");
    otpStep("registration", Requirement.REQUIRED, Map.of(Utils.DEFERRED_USER_ATTRIBUTE, "true"));
    when(realm.getRegistrationFlow()).thenReturn(registration);
    when(authSession.getAuthNote(AuthenticationProcessor.CURRENT_FLOW_PATH))
        .thenReturn(LoginActionsService.REGISTRATION_PATH);
    when(authSession.getAuthNote(PHONE_ATTRIBUTE)).thenReturn(PHONE_NUMBER);

    assertTrue(configuredFor());
    verify(credentials, never()).createStoredCredential(any(CredentialModel.class));
  }

  @Test
  void theResetCredentialsFlowIsUsedWhileResetting() {
    AuthenticationFlowModel browser = flow("browser");
    otpStep("browser", Requirement.REQUIRED, autoCreate(false));
    when(realm.getBrowserFlow()).thenReturn(browser);
    AuthenticationFlowModel reset = flow("reset");
    otpStep("reset", Requirement.REQUIRED, autoCreate(true));
    when(realm.getResetCredentialsFlow()).thenReturn(reset);
    when(authSession.getAuthNote(AuthenticationProcessor.CURRENT_FLOW_PATH))
        .thenReturn(LoginActionsService.RESET_CREDENTIALS_PATH);

    assertTrue(configuredFor());
  }

  @Test
  void disabledStepsAndSubFlowsAreIgnored() {
    AuthenticationFlowModel browser = flow("browser");
    otpStep("browser", Requirement.DISABLED, autoCreate(true));
    subFlow("browser", "unused", Requirement.DISABLED);
    otpStep("unused", Requirement.REQUIRED, autoCreate(true));
    otpStep("browser", Requirement.REQUIRED, autoCreate(false));
    when(realm.getBrowserFlow()).thenReturn(browser);

    assertFalse(configuredFor());
  }

  @Test
  void anyStepOfTheFlowCanCreateTheCredential() {
    AuthenticationFlowModel browser = flow("browser");
    otpStep("browser", Requirement.ALTERNATIVE, autoCreate(false));
    otpStep("browser", Requirement.ALTERNATIVE, autoCreate(true));
    when(realm.getBrowserFlow()).thenReturn(browser);

    assertTrue(configuredFor());
  }

  // Test mode in the steps that register a phone or an email

  /** Submits a code in the phone registration step and returns the context to check the result. */
  private RequiredActionContext registerPhoneWith(String enteredCode) {
    when(authSession.getAuthNote(AuthenticationProcessor.CURRENT_FLOW_PATH))
        .thenReturn(LoginActionsService.REQUIRED_ACTION);
    when(authSession.getAuthNote(PHONE_ATTRIBUTE)).thenReturn(PHONE_NUMBER);
    when(authSession.getAuthNote(Utils.CODE)).thenReturn(SENT_CODE);
    when(authSession.getAuthNote(Utils.CODE_TTL))
        .thenReturn(String.valueOf(System.currentTimeMillis() + 60_000));
    UserProvider users = mock(UserProvider.class);
    when(session.users()).thenReturn(users);
    when(users.searchForUserByUserAttributeStream(any(), anyString(), anyString()))
        .thenAnswer(call -> Stream.empty());

    MultivaluedHashMap<String, String> form = new MultivaluedHashMap<>();
    form.putSingle(Utils.CODE, enteredCode);
    HttpRequest request = mock(HttpRequest.class);
    when(request.getDecodedFormParameters()).thenReturn(form);
    LoginFormsProvider page = mock(LoginFormsProvider.class);
    when(page.setAttribute(anyString(), any())).thenReturn(page);

    RequiredActionContext context = mock(RequiredActionContext.class);
    when(context.getAuthenticationSession()).thenReturn(authSession);
    when(context.getSession()).thenReturn(session);
    when(context.getRealm()).thenReturn(realm);
    when(context.getUser()).thenReturn(user);
    when(context.getHttpRequest()).thenReturn(request);
    when(context.form()).thenReturn(page);

    new ResetMobileOTPRequiredAction().processAction(context);
    return context;
  }

  private void browserFlowWith(Map<String, String> settings) {
    AuthenticationFlowModel browser = flow("browser");
    otpStep("browser", Requirement.REQUIRED, settings);
    when(realm.getBrowserFlow()).thenReturn(browser);
  }

  @Test
  void theTestCodeRegistersAPhoneWhenTheLoginFlowIsInTestMode() {
    flow("registration");
    otpStep("registration", Requirement.REQUIRED, autoCreate(false));
    browserFlowWith(testMode(TEST_CODE));

    verify(registerPhoneWith(TEST_CODE)).success();
    verify(user).setAttribute(PHONE_ATTRIBUTE, List.of(PHONE_NUMBER));
  }

  @Test
  void theSentCodeStillRegistersAPhoneInTestMode() {
    browserFlowWith(testMode(TEST_CODE));

    verify(registerPhoneWith(SENT_CODE)).success();
  }

  @Test
  void aWrongCodeIsRejectedInTestMode() {
    browserFlowWith(testMode(TEST_CODE));

    verify(registerPhoneWith("000000"), never()).success();
  }

  @Test
  void theTestCodeIsRejectedWithoutTestMode() {
    browserFlowWith(Map.of(Utils.TEST_MODE_CODE_ATTRIBUTE, TEST_CODE));

    verify(registerPhoneWith(TEST_CODE), never()).success();
  }

  @Test
  void testModeInAnotherFlowDoesNotApply() {
    flow("registration");
    otpStep("registration", Requirement.REQUIRED, testMode(TEST_CODE));
    browserFlowWith(autoCreate(false));

    verify(registerPhoneWith(TEST_CODE), never()).success();
  }

  @Test
  void testModeInAnotherFlowDoesNotApplyWhenTheLoginFlowHasNoOtpStep() {
    flow("registration");
    otpStep("registration", Requirement.REQUIRED, testMode(TEST_CODE));
    AuthenticationFlowModel browser = flow("browser");
    when(realm.getBrowserFlow()).thenReturn(browser);

    verify(registerPhoneWith(TEST_CODE), never()).success();
  }

  @Test
  void anyStepForTheSameChannelCanTurnOnTestMode() {
    AuthenticationFlowModel browser = flow("browser");
    otpStep("browser", Requirement.ALTERNATIVE, Map.of(Utils.MESSAGE_COURIER_ATTRIBUTE, "SMS"));
    otpStep("browser", Requirement.ALTERNATIVE, testMode(TEST_CODE));
    when(realm.getBrowserFlow()).thenReturn(browser);

    verify(registerPhoneWith(TEST_CODE)).success();
  }

  @Test
  void testModeOfAnotherChannelDoesNotApply() {
    Map<String, String> emailStep = new HashMap<>(testMode(TEST_CODE));
    emailStep.put(Utils.MESSAGE_COURIER_ATTRIBUTE, "EMAIL");
    browserFlowWith(emailStep);

    verify(registerPhoneWith(TEST_CODE), never()).success();
  }

  @Test
  void theStepForTheSameChannelIsPreferred() {
    AuthenticationFlowModel browser = flow("browser");
    otpStep("browser", Requirement.ALTERNATIVE, Map.of(Utils.MESSAGE_COURIER_ATTRIBUTE, "EMAIL"));
    otpStep("browser", Requirement.ALTERNATIVE, testMode(TEST_CODE));
    when(realm.getBrowserFlow()).thenReturn(browser);

    assertEquals(
        "SMS",
        Utils.getFlowConfig(authSession, Utils.MessageCourier.SMS)
            .orElseThrow()
            .getConfig()
            .get(Utils.MESSAGE_COURIER_ATTRIBUTE));
  }

  @Test
  void anEmptyTestCodeIsNeverAccepted() {
    AuthenticatorConfigModel config = new AuthenticatorConfigModel();
    config.setConfig(new HashMap<>(testMode("")));

    assertFalse(Utils.isTestCode(config, ""));
    assertFalse(Utils.isTestCode(config, null));
  }
}
