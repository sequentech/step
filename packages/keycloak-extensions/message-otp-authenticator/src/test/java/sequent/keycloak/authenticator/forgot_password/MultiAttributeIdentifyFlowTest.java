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
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.times;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.verifyNoInteractions;
import static org.mockito.Mockito.when;

import jakarta.ws.rs.core.MultivaluedHashMap;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import jakarta.ws.rs.core.UriBuilder;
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
import org.keycloak.models.UserLoginFailureProvider;
import org.keycloak.models.UserModel;
import org.keycloak.models.UserProvider;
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
 * The identify steps, each followed by a credential step, in Keycloak's real flow engine. Since
 * 26.8.3 the selected user can't be changed, and clearing it restarts the flow: a mocked {@link
 * AuthenticationFlowContext} shows neither.
 */
class MultiAttributeIdentifyFlowTest {

  private static final String FLOW = "flow";
  private static final String IDENTIFY = "identify-execution";
  private static final String CREDENTIAL = "credential-execution";
  private static final String FORM = AbstractMultiAttributeFormAuthenticator.FORM_FTL;
  private static final String FORM_WITH_ERROR =
      FORM + " " + AbstractMultiAttributeFormAuthenticator.INVALID_CREDENTIALS_MESSAGE;

  private final KeycloakSession session = mock(KeycloakSession.class);
  private final KeycloakSessionFactory sessionFactory = mock(KeycloakSessionFactory.class);
  private final RealmModel realm = mock(RealmModel.class);
  private final UserProvider users = mock(UserProvider.class);
  private final BruteForceProtector protector = mock(BruteForceProtector.class);
  private final KeycloakUriInfo uriInfo = mock(KeycloakUriInfo.class);
  private final Authenticator credentialStep = mock(Authenticator.class);
  private final UserModel alice = user("alice");
  private final UserModel bob = user("bob");

  private final AuthenticationSessionModel authSession = mock(AuthenticationSessionModel.class);
  private final Map<String, String> authNotes = new HashMap<>();
  private final Map<String, ExecutionStatus> executions = new HashMap<>();
  private UserModel selectedUser;

  @BeforeEach
  void setUp() {
    AuthenticationFlowModel flow = new AuthenticationFlowModel();
    flow.setId(FLOW);
    flow.setAlias(FLOW);
    flow.setTopLevel(true);
    flow.setProviderId(AuthenticationFlow.BASIC_FLOW);
    when(realm.getName()).thenReturn("realm");
    when(realm.getAuthenticationFlowById(FLOW)).thenReturn(flow);
    when(realm.getAccessCodeLifespanLogin()).thenReturn(1800);
    when(realm.isBruteForceProtected()).thenReturn(true);

    UserLoginFailureProvider loginFailures = mock(UserLoginFailureProvider.class);
    PasswordHashProvider passwordHash = mock(PasswordHashProvider.class);
    when(session.getContext()).thenReturn(mock(KeycloakContext.class));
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
              return Stream.of(alice, bob).filter(user -> user.getId().equals(member));
            });

    ClientModel client = mock(ClientModel.class);
    RootAuthenticationSessionModel rootSession = mock(RootAuthenticationSessionModel.class);
    when(client.getClientId()).thenReturn("voting-portal");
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
    UserModel user = mock(UserModel.class);
    when(user.getId()).thenReturn(id);
    when(user.isEnabled()).thenReturn(true);
    SubjectCredentialManager credentials = mock(SubjectCredentialManager.class);
    when(user.credentialManager()).thenReturn(credentials);
    return user;
  }

  private AuthenticationExecutionModel step(String id, AuthenticatorFactory factory) {
    AuthenticationExecutionModel execution = new AuthenticationExecutionModel();
    execution.setId(id);
    execution.setAuthenticator(id);
    execution.setAuthenticatorConfig(id);
    execution.setParentFlow(FLOW);
    execution.setRequirement(Requirement.REQUIRED);
    when(realm.getAuthenticationExecutionById(id)).thenReturn(execution);
    when(sessionFactory.getProviderFactory(Authenticator.class, id)).thenReturn(factory);
    return execution;
  }

  private void flowWith(AuthenticatorFactory identifyFactory, Map<String, String> identifyConfig) {
    AuthenticatorFactory credentialFactory = mock(AuthenticatorFactory.class);
    when(credentialFactory.create(session)).thenReturn(credentialStep);
    AuthenticationExecutionModel identify = step(IDENTIFY, identifyFactory);
    AuthenticationExecutionModel credential = step(CREDENTIAL, credentialFactory);
    when(realm.getAuthenticationExecutionsStream(FLOW))
        .thenAnswer(invocation -> Stream.of(identify, credential));
    AuthenticatorConfigModel config = new AuthenticatorConfigModel();
    config.setConfig(identifyConfig);
    when(realm.getAuthenticatorConfigById(IDENTIFY)).thenReturn(config);
  }

  private AuthenticationProcessor request(String member) {
    MultivaluedMap<String, String> form = new MultivaluedHashMap<>();
    form.add("member", member);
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

  private void browserFlow() {
    flowWith(new MultiAttributeIdentifyAuthenticator(), Map.of(Utils.MATCH_ATTRIBUTES, "member"));
    doAnswer(
            i -> {
              i.<AuthenticationFlowContext>getArgument(0).challenge(page("credential step"));
              return null;
            })
        .when(credentialStep)
        .authenticate(any());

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
    flowWith(
        new MultiAttributeIdentifyDirectGrantAuthenticator(),
        Map.of("field", "member", "kind", "identifier", "maps_to", "member"));
    doAnswer(
            i -> {
              i.<AuthenticationFlowContext>getArgument(0).success("password");
              return null;
            })
        .when(credentialStep)
        .authenticate(any());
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
    doAnswer(i -> page("page expired")).when(forms).createLoginExpiredPage();
    return forms;
  }

  private static Response page(String name) {
    return Response.ok(name).build();
  }

  /** Posts the identification form, as the voter's browser does, and returns the page it gets. */
  private Object submit(String member) {
    return request(member).authenticationAction(IDENTIFY).getEntity();
  }

  @Test
  void form_afterAFailure_theVoterCanRetryAsSomebodyElse() {
    browserFlow();
    assertEquals(FORM, request("").authenticate().getEntity());

    assertEquals(FORM_WITH_ERROR, submit("nobody"));
    assertNull(selectedUser);

    assertEquals("credential step", submit("bob"));
    assertEquals(bob, selectedUser);
    verifyNoInteractions(protector);
  }

  /** Browser back once identified: Keycloak refuses the old form until the login is restarted. */
  @Test
  void form_submittedAgainAfterSuccess_keepsTheIdentifiedVoter() {
    browserFlow();
    request("").authenticate();
    assertEquals("credential step", submit("alice"));

    assertEquals("page expired", submit("bob"));
    assertEquals(alice, selectedUser);
    verify(users, times(1)).searchForUserStream(any(), anyMap(), anyInt(), anyInt());

    AuthenticationProcessor.resetFlow(authSession, "authenticate");
    request("").authenticate();
    assertEquals("credential step", submit("bob"));
    assertEquals(bob, selectedUser);
  }

  /** As when the SSO cookie names the voter but Keycloak asks for a new login. */
  @Test
  void form_withAVoterAlreadySelected_acceptsOnlyThatVoter() {
    browserFlow();
    selectedUser = alice;
    request("").authenticate();

    assertEquals(FORM_WITH_ERROR, submit("nobody"));
    AuthenticationFlowException conflict =
        assertThrows(AuthenticationFlowException.class, () -> submit("bob"));
    assertEquals(AuthenticationFlowError.USER_CONFLICT, conflict.getError());
    assertEquals(alice, selectedUser);

    assertEquals("credential step", submit("alice"));
    verifyNoInteractions(protector);
  }

  @Test
  void directGrant_success_selectsTheCallerForTheCredentialStep() {
    directGrantFlow();

    assertNull(request("alice").authenticateOnly());

    assertEquals(alice, selectedUser);
    verify(credentialStep).authenticate(any());
  }

  @Test
  void directGrant_failure_selectsAndChargesNobody() {
    directGrantFlow();

    assertEquals(400, request("nobody").authenticateOnly().getStatus());

    assertNull(selectedUser);
    verify(credentialStep, never()).authenticate(any());
    verifyNoInteractions(protector);
  }
}
