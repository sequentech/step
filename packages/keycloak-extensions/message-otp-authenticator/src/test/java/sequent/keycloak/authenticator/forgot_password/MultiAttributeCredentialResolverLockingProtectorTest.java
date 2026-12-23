// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTimeoutPreemptively;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.anyInt;
import static org.mockito.ArgumentMatchers.anyMap;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.ArgumentMatchers.eq;
import static org.mockito.Mockito.lenient;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.verify;

import jakarta.persistence.EntityManager;
import jakarta.persistence.TypedQuery;
import java.time.Duration;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.stream.Stream;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.keycloak.common.ClientConnection;
import org.keycloak.common.util.Time;
import org.keycloak.connections.jpa.JpaConnectionProvider;
import org.keycloak.credential.CredentialInput;
import org.keycloak.credential.hash.PasswordHashProvider;
import org.keycloak.executors.ExecutorsProvider;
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
import org.keycloak.services.managers.BruteForceProtector;
import org.keycloak.services.managers.DefaultLockingBruteForceProtector;
import org.keycloak.sessions.AuthenticationSessionModel;
import sequent.keycloak.authenticator.forgot_password.MultiAttributeCredentialResolver.LockoutState;
import sequent.keycloak.authenticator.forgot_password.MultiAttributeCredentialResolver.MatchPolicy;
import sequent.keycloak.authenticator.forgot_password.MultiAttributeCredentialResolver.Resolution;

/**
 * Voters who share their attributes, against the real default protector since Keycloak 26.8. It
 * holds an account from its first use until the request ends, and other requests wait for it.
 */
class MultiAttributeCredentialResolverLockingProtectorTest {

  private static final Map<String, String> DOB = Map.of("dateOfBirth", "19900101");

  private final RealmModel realm = mock(RealmModel.class);
  private final KeycloakSessionFactory sessionFactory = mock(KeycloakSessionFactory.class);
  // The database rows: {numTemporaryLockouts, failedLoginNotBefore} by user id.
  private final Map<String, Object[]> rows = new HashMap<>();
  private final UserModel alice = user("alice");
  private final UserModel bob = user("bob");

  @SuppressWarnings({"rawtypes", "unchecked"})
  private final ConcurrentHashMap<?, ?> userLocks = new ConcurrentHashMap();

  @BeforeEach
  void setUp() {
    lenient().when(realm.getId()).thenReturn("realm");
    lenient().when(realm.isBruteForceProtected()).thenReturn(true);
    KeycloakSession job = mock(KeycloakSession.class);
    ExecutorsProvider executors = mock(ExecutorsProvider.class);
    lenient().when(executors.getExecutor("bruteforce")).thenReturn(mock(ExecutorService.class));
    lenient().when(job.getProvider(ExecutorsProvider.class)).thenReturn(executors);
    lenient().when(job.getTransactionManager()).thenReturn(mock(KeycloakTransactionManager.class));
    lenient().when(job.getContext()).thenReturn(mock(KeycloakContext.class));
    lenient().when(sessionFactory.create()).thenReturn(job);
  }

  private static UserModel user(String id) {
    UserModel user = mock(UserModel.class);
    lenient().when(user.getId()).thenReturn(id);
    lenient().when(user.isEnabled()).thenReturn(true);
    SubjectCredentialManager credentials = mock(SubjectCredentialManager.class);
    lenient().when(user.credentialManager()).thenReturn(credentials);
    lenient()
        .when(credentials.isValid(any(CredentialInput.class)))
        .thenAnswer(
            invocation -> id.equals(((UserCredentialModel) invocation.getArgument(0)).getValue()));
    return user;
  }

  /** A login request that never ends, so it keeps every account it holds. */
  @SuppressWarnings({"rawtypes", "unchecked"})
  private KeycloakSession request(UserModel... candidates) {
    KeycloakSession session = mock(KeycloakSession.class);
    KeycloakContext context = mock(KeycloakContext.class);
    lenient()
        .when(context.getAuthenticationSession())
        .thenReturn(mock(AuthenticationSessionModel.class));
    lenient().when(context.getConnection()).thenReturn(mock(ClientConnection.class));
    lenient().when(context.getUri()).thenReturn(mock(KeycloakUriInfo.class));
    lenient().when(session.getContext()).thenReturn(context);
    lenient()
        .when(session.getTransactionManager())
        .thenReturn(mock(KeycloakTransactionManager.class));
    lenient().when(session.getKeycloakSessionFactory()).thenReturn(sessionFactory);
    lenient().when(session.singleUseObjects()).thenReturn(new FakeSingleUseObjectProvider());
    lenient()
        .when(session.getProvider(PasswordHashProvider.class))
        .thenReturn(mock(PasswordHashProvider.class));
    lenient().when(session.loginFailures()).thenReturn(mock(UserLoginFailureProvider.class));
    lenient()
        .when(session.getProvider(BruteForceProtector.class))
        .thenReturn(
            new DefaultLockingBruteForceProtector(
                sessionFactory, session, (ConcurrentHashMap) userLocks));
    UserProvider users = mock(UserProvider.class);
    lenient()
        .when(users.searchForUserStream(eq(realm), anyMap(), eq(0), anyInt()))
        .thenAnswer(invocation -> Stream.of(candidates));
    lenient().when(session.users()).thenReturn(users);

    EntityManager entityManager = mock(EntityManager.class);
    lenient()
        .when(entityManager.createQuery(anyString(), eq(Object[].class)))
        .thenAnswer(invocation -> lockoutQuery());
    JpaConnectionProvider jpa = mock(JpaConnectionProvider.class);
    lenient().when(jpa.getEntityManager()).thenReturn(entityManager);
    lenient().when(session.getProvider(JpaConnectionProvider.class)).thenReturn(jpa);
    return session;
  }

  @SuppressWarnings("unchecked")
  private TypedQuery<Object[]> lockoutQuery() {
    TypedQuery<Object[]> query = mock(TypedQuery.class);
    Map<String, Object> parameters = new HashMap<>();
    lenient()
        .when(query.setParameter(anyString(), any()))
        .thenAnswer(
            invocation -> {
              parameters.put(invocation.getArgument(0), invocation.getArgument(1));
              return query;
            });
    lenient()
        .when(query.getResultStream())
        .thenAnswer(
            invocation -> {
              Object[] row = rows.get(parameters.get("userId"));
              return row == null ? Stream.empty() : Stream.<Object[]>of(row);
            });
    return query;
  }

  private Resolution logIn(KeycloakSession session, String pin) {
    return MultiAttributeCredentialResolver.resolveAuthenticatedUser(
        session,
        realm,
        List.of("dateOfBirth"),
        DOB,
        pin,
        new MultiAttributeCredentialResolver.ThrottleConfig(10, 10, 60),
        MatchPolicy.REJECT_AMBIGUOUS);
  }

  /** Holding several accounts at once would let two such requests wait for each other forever. */
  @Test
  void sharedFailure_holdsNoAccount() {
    assertTrue(logIn(request(alice, bob), "wrong").authenticatedUser().isEmpty());

    assertTrue(userLocks.isEmpty());
  }

  @Test
  void sharedLogin_holdsOnlyTheAccountThatAuthenticates() {
    assertEquals(alice, logIn(request(alice, bob), "alice").authenticatedUser().orElse(null));

    assertEquals(1, userLocks.size());
    assertTimeoutPreemptively(
        Duration.ofSeconds(10),
        () ->
            assertEquals(bob, logIn(request(bob, alice), "bob").authenticatedUser().orElse(null)));
  }

  /**
   * The login-failure provider remembers its first answer for the whole request. If the screening
   * asked it, the check made once the account is held would miss a lockout recorded meanwhile.
   */
  @Test
  void sharedCandidates_areScreenedWithoutTheProviderThatRemembersItsAnswer() {
    KeycloakSession session = request(alice, bob);
    UserLoginFailureProvider loginFailures = session.loginFailures();

    logIn(session, "wrong");

    verify(loginFailures, never()).getUserLoginFailure(any(), any());
  }

  @Test
  void sharedCandidates_lockedInTheDatabase_areNotTested() {
    rows.put("alice", new Object[] {1, Time.currentTimeMillis() / 1000 + 60});

    assertTrue(logIn(request(alice, bob), "alice").authenticatedUser().isEmpty());

    verify(alice, never()).credentialManager();
  }

  @Test
  void sharedCandidates_pastTheirLockout_canLogIn() {
    rows.put("alice", new Object[] {1, Time.currentTimeMillis() / 1000 - 1});

    assertEquals(alice, logIn(request(alice, bob), "alice").authenticatedUser().orElse(null));
  }

  private Resolution identify(KeycloakSession session) {
    return MultiAttributeCredentialResolver.resolveIdentifiedUser(
        session,
        realm,
        List.of("dateOfBirth"),
        DOB,
        new MultiAttributeCredentialResolver.ThrottleConfig(10, 10, 60),
        new MultiAttributeCredentialResolver.SourceThrottleConfig(0, 0),
        null);
  }

  /** The credential may be checked later in the same request, which must see the current state. */
  @Test
  void identification_holdsNoAccountAndAsksNoProviderThatRemembersItsAnswer() {
    KeycloakSession session = request(alice);
    UserLoginFailureProvider loginFailures = session.loginFailures();

    assertEquals(alice, identify(session).authenticatedUser().orElse(null));

    assertTrue(userLocks.isEmpty());
    verify(loginFailures, never()).getUserLoginFailure(any(), any());
  }

  @Test
  void identification_lockedInTheDatabase_fails() {
    rows.put("alice", new Object[] {1, Time.currentTimeMillis() / 1000 + 60});

    Resolution result = identify(request(alice));

    assertTrue(result.authenticatedUser().isEmpty());
    assertEquals(LockoutState.TEMPORARY, result.lockoutState());
  }
}
