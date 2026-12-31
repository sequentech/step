// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.anyInt;
import static org.mockito.ArgumentMatchers.anyMap;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.Mockito.RETURNS_SELF;
import static org.mockito.Mockito.doAnswer;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.when;

import jakarta.ws.rs.core.MultivaluedHashMap;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import jakarta.ws.rs.core.UriBuilder;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.stream.Stream;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.keycloak.authentication.AuthenticationFlow;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.authentication.AuthenticationFlowException;
import org.keycloak.authentication.AuthenticationProcessor;
import org.keycloak.authentication.Authenticator;
import org.keycloak.authentication.AuthenticatorFactory;
import org.keycloak.authentication.authenticators.browser.AbstractUsernameFormAuthenticator;
import org.keycloak.credential.CredentialInput;
import org.keycloak.credential.hash.PasswordHashProvider;
import org.keycloak.events.EventBuilder;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.http.HttpRequest;
import org.keycloak.models.AuthenticationExecutionModel;
import org.keycloak.models.AuthenticationExecutionModel.Requirement;
import org.keycloak.models.AuthenticationFlowModel;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.ClientModel;
import org.keycloak.models.KeycloakContext;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.KeycloakSessionFactory;
import org.keycloak.models.KeycloakTransactionManager;
import org.keycloak.models.KeycloakUriInfo;
import org.keycloak.models.RealmModel;
import org.keycloak.models.SubjectCredentialManager;
import org.keycloak.models.UserCredentialModel;
import org.keycloak.models.UserLoginFailureProvider;
import org.keycloak.models.UserModel;
import org.keycloak.models.UserProvider;
import org.keycloak.models.UserSessionModel;
import org.keycloak.models.UserSessionProvider;
import org.keycloak.protocol.ClientData;
import org.keycloak.protocol.LoginProtocol;
import org.keycloak.representations.userprofile.config.UPConfig;
import org.keycloak.services.managers.BruteForceProtector;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.keycloak.sessions.CommonClientSessionModel.ExecutionStatus;
import org.keycloak.sessions.RootAuthenticationSessionModel;
import org.keycloak.userprofile.Attributes;
import org.keycloak.userprofile.UserProfile;
import org.keycloak.userprofile.UserProfileProvider;

/**
 * Runs the password form in Keycloak's real flow engine, after the SSO cookie step. When a voter is
 * signed in but has to log in again ({@code prompt=login} or a step-up), the cookie step has
 * already selected them. The engine then charges them for any failure the form signals and refuses
 * every other voter, which a mocked {@link AuthenticationFlowContext} doesn't show.
 */
class MultiAttributePasswordFlowTest {

  private static final String FLOW = "browser";
  private static final String FORMS = "forms";
  private static final String COOKIE_STEP = "cookie-step";
  private static final String FORMS_STEP = "forms-step";
  private static final String PASSWORD_STEP = "password-step";
  private static final String NEXT_STEP = "next-step";
  private static final String BROWSER_SESSION = "browser-session";
  private static final String FORM = MultiAttributePasswordAuthenticator.FORM_FTL;
  private static final String FORM_WITH_ERROR =
      FORM + " " + MultiAttributePasswordAuthenticator.INVALID_CREDENTIALS_MESSAGE;

  private final KeycloakSession session = mock(KeycloakSession.class);
  private final KeycloakSessionFactory sessionFactory = mock(KeycloakSessionFactory.class);
  private final RealmModel realm = mock(RealmModel.class);
  private final UserProvider users = mock(UserProvider.class);
  private final KeycloakUriInfo uriInfo = mock(KeycloakUriInfo.class);
  private final Map<String, String> passwordConfig = new HashMap<>();
  private final UserModel alice = user("alice");
  private final UserModel bob = user("bob");

  /** The voter signed in on this browser, if any. */
  private UserModel ssoVoter;

  /** The voters charged with a failed login, one entry per charge. */
  private final List<String> charged = new ArrayList<>();

  private final AuthenticationSessionModel authSession = mock(AuthenticationSessionModel.class);
  private final Map<String, String> authNotes = new HashMap<>();
  private final Map<String, ExecutionStatus> executions = new HashMap<>();
  private UserModel selectedUser;

  @BeforeEach
  void setUp() {
    when(realm.getName()).thenReturn("realm");
    when(realm.getAccessCodeLifespanLogin()).thenReturn(1800);
    when(realm.isBruteForceProtected()).thenReturn(true);

    BruteForceProtector protector = mock(BruteForceProtector.class);
    doAnswer(i -> charged.add(i.<UserModel>getArgument(1).getId()))
        .when(protector)
        .failedLogin(any(), any(), any(), any(), any());
    UserLoginFailureProvider loginFailures = mock(UserLoginFailureProvider.class);
    PasswordHashProvider passwordHash = mock(PasswordHashProvider.class);
    KeycloakContext keycloakContext = mock(KeycloakContext.class);
    HttpRequest httpRequest = mock(HttpRequest.class);
    when(keycloakContext.getHttpRequest()).thenReturn(httpRequest);
    when(session.getContext()).thenReturn(keycloakContext);
    when(session.getKeycloakSessionFactory()).thenReturn(sessionFactory);
    when(session.getTransactionManager()).thenReturn(mock(KeycloakTransactionManager.class));
    when(session.singleUseObjects()).thenReturn(new FakeSingleUseObjectProvider());
    when(session.loginFailures()).thenReturn(loginFailures);
    when(session.getProvider(PasswordHashProvider.class)).thenReturn(passwordHash);
    when(session.getProvider(BruteForceProtector.class)).thenReturn(protector);
    when(session.users()).thenReturn(users);
    when(users.searchForUserStream(any(), anyMap(), anyInt(), anyInt()))
        .thenAnswer(
            i -> {
              String member = i.<Map<String, String>>getArgument(1).get("member");
              return Stream.of(alice, bob)
                  .filter(user -> member.equals("shared") || member.equals(user.getId()));
            });
    when(users.getUserByUsername(realm, "alice")).thenReturn(alice);
    when(users.getUserByUsername(realm, "bob")).thenReturn(bob);

    UserSessionProvider userSessions = mock(UserSessionProvider.class);
    UserSessionModel userSession = mock(UserSessionModel.class);
    when(session.sessions()).thenReturn(userSessions);
    when(userSessions.getUserSession(realm, BROWSER_SESSION))
        .thenAnswer(i -> ssoVoter == null ? null : userSession);
    doAnswer(i -> ssoVoter = null).when(userSessions).removeUserSession(realm, userSession);

    ClientModel client = mock(ClientModel.class);
    RootAuthenticationSessionModel rootSession = mock(RootAuthenticationSessionModel.class);
    when(client.getClientId()).thenReturn("voting-portal");
    when(rootSession.getId()).thenReturn(BROWSER_SESSION);
    when(rootSession.getTimestamp()).thenReturn(Integer.MAX_VALUE);
    when(authSession.getClient()).thenReturn(client);
    when(authSession.getParentSession()).thenReturn(rootSession);
    when(authSession.getAction()).thenReturn(AuthenticationSessionModel.Action.AUTHENTICATE.name());
    when(authSession.getExecutionStatus()).thenReturn(executions);
    doAnswer(i -> executions.put(i.getArgument(0), i.getArgument(1)))
        .when(authSession)
        .setExecutionStatus(anyString(), any());
    when(authSession.getAuthNote(anyString()))
        .thenAnswer(i -> authNotes.get(i.<String>getArgument(0)));
    doAnswer(i -> authNotes.put(i.getArgument(0), i.getArgument(1)))
        .when(authSession)
        .setAuthNote(anyString(), any());
    doAnswer(i -> authNotes.remove(i.<String>getArgument(0)))
        .when(authSession)
        .removeAuthNote(anyString());
    when(authSession.getAuthenticatedUser()).thenAnswer(i -> selectedUser);
    doAnswer(i -> selectedUser = i.getArgument(0)).when(authSession).setAuthenticatedUser(any());
    doAnswer(
            i -> {
              selectedUser = null;
              authNotes.clear();
              executions.clear();
              return null;
            })
        .when(authSession)
        .resetAuthentication();
  }

  private static UserModel user(String id) {
    UserModel user = mock(UserModel.class, id);
    when(user.getId()).thenReturn(id);
    when(user.isEnabled()).thenReturn(true);
    SubjectCredentialManager credentials = mock(SubjectCredentialManager.class);
    when(user.credentialManager()).thenReturn(credentials);
    when(credentials.isValid(any(CredentialInput.class)))
        .thenAnswer(i -> id.equals(i.<UserCredentialModel>getArgument(0).getValue()));
    return user;
  }

  private void flow(String id, boolean topLevel, AuthenticationExecutionModel... steps) {
    AuthenticationFlowModel flow = new AuthenticationFlowModel();
    flow.setId(id);
    flow.setAlias(id);
    flow.setTopLevel(topLevel);
    flow.setProviderId(AuthenticationFlow.BASIC_FLOW);
    when(realm.getAuthenticationFlowById(id)).thenReturn(flow);
    for (AuthenticationExecutionModel step : steps) {
      step.setParentFlow(id);
    }
    when(realm.getAuthenticationExecutionsStream(id)).thenAnswer(i -> Stream.of(steps));
  }

  private AuthenticationExecutionModel step(String id, Requirement requirement) {
    AuthenticationExecutionModel step = new AuthenticationExecutionModel();
    step.setId(id);
    step.setRequirement(requirement);
    when(realm.getAuthenticationExecutionById(id)).thenReturn(step);
    return step;
  }

  private AuthenticationExecutionModel step(
      String id, Requirement requirement, AuthenticatorFactory factory) {
    AuthenticationExecutionModel step = step(id, requirement);
    step.setAuthenticator(id);
    step.setAuthenticatorConfig(id);
    AuthenticatorConfigModel config = new AuthenticatorConfigModel();
    config.setConfig(passwordConfig);
    when(realm.getAuthenticatorConfigById(id)).thenReturn(config);
    when(sessionFactory.getProviderFactory(Authenticator.class, id)).thenReturn(factory);
    return step;
  }

  private interface Step {
    void authenticate(AuthenticationFlowContext context);
  }

  private AuthenticatorFactory factory(Step step) {
    Authenticator authenticator = mock(Authenticator.class);
    doAnswer(
            i -> {
              step.authenticate(i.getArgument(0));
              return null;
            })
        .when(authenticator)
        .authenticate(any());
    AuthenticatorFactory factory = mock(AuthenticatorFactory.class);
    when(factory.create(session)).thenReturn(authenticator);
    return factory;
  }

  private void browserFlow() {
    passwordConfig.put(Utils.MATCH_ATTRIBUTES, "member");
    AuthenticationExecutionModel forms = step(FORMS_STEP, Requirement.ALTERNATIVE);
    forms.setAuthenticatorFlow(true);
    forms.setFlowId(FORMS);
    when(realm.getAuthenticationExecutionByFlowId(FORMS)).thenReturn(forms);
    flow(
        FLOW,
        true,
        // What CookieAuthenticator does when a signed-in voter has to log in again.
        step(
            COOKIE_STEP,
            Requirement.ALTERNATIVE,
            factory(
                context -> {
                  if (ssoVoter != null) {
                    context.setUser(ssoVoter);
                  }
                  context.attempted();
                })),
        forms);
    flow(
        FORMS,
        false,
        step(PASSWORD_STEP, Requirement.REQUIRED, new MultiAttributePasswordAuthenticator()),
        step(
            NEXT_STEP,
            Requirement.REQUIRED,
            factory(context -> context.challenge(page("next step")))));

    when(uriInfo.getBaseUriBuilder()).thenAnswer(i -> UriBuilder.fromUri("https://login.example/"));
    when(uriInfo.getQueryParameters()).thenReturn(new MultivaluedHashMap<>());
    LoginProtocol protocol = mock(LoginProtocol.class);
    when(protocol.getClientData(authSession)).thenReturn(new ClientData());
    when(authSession.getTabId()).thenReturn("tab");
    when(authSession.getProtocol()).thenReturn("openid-connect");
    when(session.getProvider(LoginProtocol.class, "openid-connect")).thenReturn(protocol);
    UserProfileProvider profiles = mock(UserProfileProvider.class);
    UserProfile profile = mock(UserProfile.class);
    UPConfig profileConfig = new UPConfig();
    profileConfig.setAttributes(List.of());
    when(profile.getAttributes()).thenReturn(mock(Attributes.class));
    when(profiles.getConfiguration()).thenReturn(profileConfig);
    when(profiles.create(any(), any(), any())).thenReturn(profile);
    when(session.getProvider(UserProfileProvider.class)).thenReturn(profiles);
    when(session.getProvider(LoginFormsProvider.class)).thenAnswer(i -> forms());
  }

  private void directGrantFlow() {
    passwordConfig.putAll(
        Map.of(
            "field", "member##pin",
            "kind", "identifier##secret",
            "maps_to", "member##password"));
    flow(
        FLOW,
        true,
        step(
            PASSWORD_STEP,
            Requirement.REQUIRED,
            new MultiAttributePasswordDirectGrantAuthenticator()));
  }

  /** Renders a page as its name, followed by the error it shows, if any. */
  private static LoginFormsProvider forms() {
    LoginFormsProvider forms = mock(LoginFormsProvider.class, RETURNS_SELF);
    StringBuilder error = new StringBuilder();
    doAnswer(
            i -> {
              error.append(' ').append(i.<String>getArgument(0));
              return forms;
            })
        .when(forms)
        .setError(anyString());
    doAnswer(i -> page(i.getArgument(0) + error.toString())).when(forms).createForm(anyString());
    return forms;
  }

  private static Response page(String name) {
    return Response.ok(name).build();
  }

  private AuthenticationProcessor request(String member, String password) {
    MultivaluedMap<String, String> form = new MultivaluedHashMap<>();
    form.add("member", member);
    form.add("password", password);
    HttpRequest request = mock(HttpRequest.class);
    when(request.getHttpMethod()).thenReturn("POST");
    when(request.getDecodedFormParameters()).thenReturn(form);
    return new AuthenticationProcessor()
        .setAuthenticationSession(authSession)
        .setFlowId(FLOW)
        .setFlowPath("authenticate")
        .setEventBuilder(mock(EventBuilder.class, RETURNS_SELF))
        .setRealm(realm)
        .setSession(session)
        .setUriInfo(uriInfo)
        .setRequest(request);
  }

  private void openLoginPage() {
    assertEquals(FORM, request("", "").authenticate().getEntity());
  }

  /** Posts the login form, as the voter's browser does, and returns the page it gets. */
  private Object submit(String member, String password) {
    return request(member, password).authenticationAction(PASSWORD_STEP).getEntity();
  }

  @Test
  void wrongPassword_withNobodySelected_chargesTheVoterOnce() {
    browserFlow();
    openLoginPage();

    assertEquals(FORM_WITH_ERROR, submit("alice", "wrong"));

    assertEquals(List.of("alice"), charged);
  }

  @Test
  void wrongPassword_ofTheSelectedVoter_chargesThemOnce() {
    browserFlow();
    ssoVoter = alice;
    openLoginPage();
    assertEquals(alice, selectedUser);

    assertEquals(FORM_WITH_ERROR, submit("alice", "wrong"));

    assertEquals(List.of("alice"), charged);
    assertEquals("next step", submit("alice", "alice"));
  }

  @Test
  void wrongPassword_ofAnotherVoter_doesNotChargeTheSelectedOne() {
    browserFlow();
    ssoVoter = alice;
    openLoginPage();

    assertEquals(FORM_WITH_ERROR, submit("bob", "wrong"));

    assertEquals(List.of("bob"), charged);
  }

  @Test
  void noMatchingVoter_chargesNobody() {
    browserFlow();
    ssoVoter = alice;
    openLoginPage();

    assertEquals(FORM_WITH_ERROR, submit("nobody", "wrong"));

    assertEquals(List.of(), charged);
  }

  @Test
  void sharedAttributes_chargeEachVoterOnce() {
    browserFlow();
    ssoVoter = alice;
    openLoginPage();

    assertEquals(FORM_WITH_ERROR, submit("shared", "wrong"));

    assertEquals(List.of("alice", "bob"), charged.stream().sorted().toList());
  }

  /** As when a voter starts on a username form and switches to this one. */
  @Test
  void usernameNotedByAnEarlierStep_isNotCharged() {
    browserFlow();
    openLoginPage();
    authNotes.put(AbstractUsernameFormAuthenticator.ATTEMPTED_USERNAME, "bob");

    assertEquals(FORM_WITH_ERROR, submit("alice", "wrong"));

    assertEquals(List.of("alice"), charged);
  }

  @Test
  void terminateBeforeLogin_letsAnotherVoterLogIn() {
    browserFlow();
    passwordConfig.put(
        MultiAttributePasswordAuthenticator.EXISTING_USER_SESSION_POLICY, "TERMINATE_BEFORE_LOGIN");
    ssoVoter = alice;
    openLoginPage();
    assertNull(selectedUser);

    assertEquals("next step", submit("bob", "bob"));

    assertEquals(bob, selectedUser);
  }

  @Test
  void keep_refusesAnotherVoterWhileOneIsSignedIn() {
    browserFlow();
    ssoVoter = alice;
    openLoginPage();

    AuthenticationFlowException refusal =
        assertThrows(AuthenticationFlowException.class, () -> submit("bob", "bob"));

    assertEquals(AuthenticationFlowError.USER_CONFLICT, refusal.getError());
  }

  @Test
  void directGrant_wrongPin_chargesTheCallerOnce() {
    directGrantFlow();

    assertEquals(400, request("alice", "wrong").authenticateOnly().getStatus());

    assertEquals(List.of("alice"), charged);
  }

  @Test
  void directGrant_sharedAttributes_chargeEachCallerOnce() {
    directGrantFlow();

    assertEquals(400, request("shared", "wrong").authenticateOnly().getStatus());

    assertEquals(List.of("alice", "bob"), charged.stream().sorted().toList());
  }
}
