// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.anyInt;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.Mockito.lenient;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.times;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import java.util.List;
import java.util.Map;
import java.util.stream.Stream;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.extension.ExtendWith;
import org.keycloak.credential.hash.PasswordHashProvider;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserLoginFailureModel;
import org.keycloak.models.UserLoginFailureProvider;
import org.keycloak.models.UserModel;
import org.keycloak.models.UserProvider;
import org.keycloak.services.managers.BruteForceProtector;
import org.mockito.Mock;
import org.mockito.junit.jupiter.MockitoExtension;

@ExtendWith(MockitoExtension.class)
class MultiAttributeCredentialResolverIdentifyTest {

  private static final int LOOKUP_LIMIT =
      Integer.parseInt(Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT);
  private static final MultiAttributeCredentialResolver.ThrottleConfig THROTTLE =
      new MultiAttributeCredentialResolver.ThrottleConfig(10, 3, 900);
  private static final MultiAttributeCredentialResolver.SourceThrottleConfig NO_SOURCE_THROTTLE =
      new MultiAttributeCredentialResolver.SourceThrottleConfig(0, 900);
  private static final List<String> DOB_AND_ID = List.of("dateOfBirth", "nationalId");

  @Mock private KeycloakSession session;
  @Mock private RealmModel realm;
  @Mock private UserProvider userProvider;
  @Mock private PasswordHashProvider passwordHashProvider;
  @Mock private UserLoginFailureProvider loginFailures;
  @Mock private BruteForceProtector bruteForceProtector;
  private final FakeSingleUseObjectProvider singleUseObjects = new FakeSingleUseObjectProvider();

  @BeforeEach
  void setUp() {
    lenient().when(session.users()).thenReturn(userProvider);
    lenient().when(session.singleUseObjects()).thenReturn(singleUseObjects);
    lenient()
        .when(session.getProvider(PasswordHashProvider.class))
        .thenReturn(passwordHashProvider);
    lenient().when(session.loginFailures()).thenReturn(loginFailures);
    lenient().when(session.getProvider(BruteForceProtector.class)).thenReturn(bruteForceProtector);
    lenient().when(realm.getId()).thenReturn("test-realm");
    lenient().when(realm.getName()).thenReturn("test-realm");
  }

  private static UserModel user(String id, boolean enabled) {
    UserModel user = mock(UserModel.class);
    lenient().when(user.getId()).thenReturn(id);
    lenient().when(user.isEnabled()).thenReturn(enabled);
    return user;
  }

  private void storeReturns(String dateOfBirth, String nationalId, UserModel... users) {
    lenient()
        .when(
            userProvider.searchForUserStream(
                realm,
                Map.of(
                    "dateOfBirth", dateOfBirth, "nationalId", nationalId, UserModel.EXACT, "true"),
                0,
                LOOKUP_LIMIT))
        .thenAnswer(invocation -> Stream.of(users));
  }

  private MultiAttributeCredentialResolver.Resolution identify(
      String dateOfBirth,
      String nationalId,
      MultiAttributeCredentialResolver.SourceThrottleConfig sourceThrottle,
      String sourceAddress) {
    return MultiAttributeCredentialResolver.resolveIdentifiedUser(
        session,
        realm,
        DOB_AND_ID,
        Map.of("dateOfBirth", dateOfBirth, "nationalId", nationalId),
        THROTTLE,
        sourceThrottle,
        sourceAddress);
  }

  private MultiAttributeCredentialResolver.Resolution identify(
      String dateOfBirth, String nationalId) {
    return identify(dateOfBirth, nationalId, NO_SOURCE_THROTTLE, null);
  }

  private void lockedOut(UserModel user, boolean permanently) {
    when(realm.isBruteForceProtected()).thenReturn(true);
    UserLoginFailureModel failure = mock(UserLoginFailureModel.class);
    when(loginFailures.getUserLoginFailure(realm, user.getId())).thenReturn(failure);
    if (permanently) {
      when(realm.isPermanentLockout()).thenReturn(true);
      when(realm.getMaxTemporaryLockouts()).thenReturn(0);
      when(failure.getNumTemporaryLockouts()).thenReturn(1);
    } else {
      when(failure.getFailedLoginNotBefore())
          .thenReturn((int) (System.currentTimeMillis() / 1000) + 600);
    }
  }

  @Test
  void uniqueEnabledMatch_identifiesTheUser() {
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);

    MultiAttributeCredentialResolver.Resolution result = identify("1990-01-01", "X123");

    assertEquals(alice, result.authenticatedUser().orElseThrow());
    assertEquals(MultiAttributeCredentialResolver.LockoutState.NONE, result.lockoutState());
  }

  @Test
  void submittedValuesAreTrimmedBeforeTheLookup() {
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);

    assertTrue(identify(" 1990-01-01 ", "X123\t").authenticatedUser().isPresent());
  }

  @Test
  void noMatch_failsWithNothingAttributedAndADummyHash() {
    storeReturns("1990-01-01", "X123");

    MultiAttributeCredentialResolver.Resolution result = identify("1990-01-01", "X123");

    assertTrue(result.authenticatedUser().isEmpty());
    assertTrue(result.attributableUser().isEmpty());
    assertEquals(MultiAttributeCredentialResolver.LockoutState.NONE, result.lockoutState());
    verify(passwordHashProvider).encodedCredential(anyString(), anyInt());
  }

  @Test
  void severalEnabledMatches_failWithoutPickingOne() {
    storeReturns("1990-01-01", "X123", user("alice", true), user("bob", true));

    MultiAttributeCredentialResolver.Resolution result = identify("1990-01-01", "X123");

    assertTrue(result.authenticatedUser().isEmpty());
    assertTrue(result.attributableUser().isEmpty());
    verify(passwordHashProvider).encodedCredential(anyString(), anyInt());
  }

  @Test
  void aDisabledMatchIsIgnored() {
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice, user("disabled", false));
    assertEquals(alice, identify("1990-01-01", "X123").authenticatedUser().orElseThrow());

    storeReturns("1990-01-01", "X999", user("disabled", false));
    MultiAttributeCredentialResolver.Resolution result = identify("1990-01-01", "X999");
    assertTrue(result.authenticatedUser().isEmpty());
    assertEquals(MultiAttributeCredentialResolver.LockoutState.NONE, result.lockoutState());
  }

  @Test
  void temporarilyLockedOutMatch_failsAndReportsTheLockoutOnly() {
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);
    lockedOut(alice, false);

    MultiAttributeCredentialResolver.Resolution result = identify("1990-01-01", "X123");

    assertTrue(result.authenticatedUser().isEmpty());
    assertTrue(result.attributableUser().isEmpty());
    assertEquals(MultiAttributeCredentialResolver.LockoutState.TEMPORARY, result.lockoutState());
    verify(passwordHashProvider).encodedCredential(anyString(), anyInt());
  }

  @Test
  void permanentlyLockedOutMatch_failsAndReportsTheLockoutOnly() {
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);
    lockedOut(alice, true);

    MultiAttributeCredentialResolver.Resolution result = identify("1990-01-01", "X123");

    assertTrue(result.authenticatedUser().isEmpty());
    assertEquals(MultiAttributeCredentialResolver.LockoutState.PERMANENT, result.lockoutState());
  }

  @Test
  void lockoutIsReadFromTheStoreWithoutReservingTheAccount() {
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);
    when(realm.isBruteForceProtected()).thenReturn(true);

    assertTrue(identify("1990-01-01", "X123").authenticatedUser().isPresent());

    verify(bruteForceProtector, never()).isTemporarilyDisabled(any(), any(), any());
    verify(bruteForceProtector, never()).isPermanentlyLockedOut(any(), any(), any());
    verify(bruteForceProtector, never()).failedLogin(any(), any(), any(), any(), any());
  }

  @Test
  void neverChargesAnAccount() {
    UserModel alice = user("alice", true);
    UserModel bob = user("bob", true);
    storeReturns("1990-01-01", "X123", alice, bob);
    lenient().when(realm.isBruteForceProtected()).thenReturn(true);

    identify("1990-01-01", "X123");

    verify(bruteForceProtector, never()).failedLogin(any(), any(), any(), any(), any());
    verify(loginFailures, never()).addUserLoginFailure(any(), any());
  }

  @Test
  void blankValue_failsWithoutALookup() {
    MultiAttributeCredentialResolver.Resolution result = identify("1990-01-01", "  ");

    assertTrue(result.authenticatedUser().isEmpty());
    verify(userProvider, never()).searchForUserStream(any(), any(Map.class), any(), any());
    verify(passwordHashProvider).encodedCredential(anyString(), anyInt());
  }

  @Test
  void missingValue_failsWithoutALookup() {
    MultiAttributeCredentialResolver.Resolution result =
        MultiAttributeCredentialResolver.resolveIdentifiedUser(
            session,
            realm,
            DOB_AND_ID,
            Map.of("dateOfBirth", "1990-01-01"),
            THROTTLE,
            NO_SOURCE_THROTTLE,
            null);

    assertTrue(result.authenticatedUser().isEmpty());
    verify(userProvider, never()).searchForUserStream(any(), any(Map.class), any(), any());
  }

  @Test
  void noConfiguredAttributes_failsWithoutALookup() {
    MultiAttributeCredentialResolver.Resolution result =
        MultiAttributeCredentialResolver.resolveIdentifiedUser(
            session, realm, List.of(), Map.of(), THROTTLE, NO_SOURCE_THROTTLE, null);

    assertTrue(result.authenticatedUser().isEmpty());
    verify(userProvider, never()).searchForUserStream(any(), any(Map.class), any(), any());
    verify(passwordHashProvider).encodedCredential(anyString(), anyInt());
  }

  @Test
  void usernameIsMatchedByItsOwnLookup() {
    UserModel alice = user("alice", true);
    when(userProvider.getUserByUsername(realm, "alice")).thenReturn(alice);
    when(userProvider.searchForUserStream(
            realm, Map.of("dateOfBirth", "1990-01-01", UserModel.EXACT, "true"), 0, LOOKUP_LIMIT))
        .thenAnswer(invocation -> Stream.of(alice, user("other", true)));

    MultiAttributeCredentialResolver.Resolution result =
        MultiAttributeCredentialResolver.resolveIdentifiedUser(
            session,
            realm,
            List.of("username", "dateOfBirth"),
            Map.of("username", "alice", "dateOfBirth", "1990-01-01"),
            THROTTLE,
            NO_SOURCE_THROTTLE,
            null);

    assertEquals(alice, result.authenticatedUser().orElseThrow());
  }

  @Test
  void tupleThrottle_blocksTheTupleAfterMaxFailures() {
    storeReturns("1990-01-01", "X123");
    for (int i = 0; i < THROTTLE.tupleMaxFailures(); i++) {
      identify("1990-01-01", "X123");
    }
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);

    MultiAttributeCredentialResolver.Resolution result = identify("1990-01-01", "X123");

    assertTrue(result.authenticatedUser().isEmpty());
    verify(userProvider, times(THROTTLE.tupleMaxFailures()))
        .searchForUserStream(any(), any(Map.class), any(), any());
  }

  @Test
  void tupleThrottle_countsLockedOutMatches() {
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);
    lockedOut(alice, false);
    for (int i = 0; i < THROTTLE.tupleMaxFailures(); i++) {
      identify("1990-01-01", "X123");
    }

    identify("1990-01-01", "X123");

    verify(userProvider, times(THROTTLE.tupleMaxFailures()))
        .searchForUserStream(any(), any(Map.class), any(), any());
  }

  @Test
  void success_doesNotClearTheTupleCounter() {
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123");
    identify("1990-01-01", "X123");
    identify("1990-01-01", "X123");
    storeReturns("1990-01-01", "X123", alice);
    assertTrue(identify("1990-01-01", "X123").authenticatedUser().isPresent());
    storeReturns("1990-01-01", "X123");
    identify("1990-01-01", "X123");
    storeReturns("1990-01-01", "X123", alice);

    assertTrue(identify("1990-01-01", "X123").authenticatedUser().isEmpty());
  }

  @Test
  void sourceThrottle_blocksAnAddressAcrossDifferentTuples() {
    MultiAttributeCredentialResolver.SourceThrottleConfig sourceThrottle =
        new MultiAttributeCredentialResolver.SourceThrottleConfig(2, 900);
    storeReturns("1990-01-01", "A1");
    storeReturns("1990-01-01", "A2");
    identify("1990-01-01", "A1", sourceThrottle, "203.0.113.7");
    identify("1990-01-01", "A2", sourceThrottle, "203.0.113.7");
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);

    assertTrue(
        identify("1990-01-01", "X123", sourceThrottle, "203.0.113.7")
            .authenticatedUser()
            .isEmpty());
    assertTrue(
        identify("1990-01-01", "X123", sourceThrottle, "198.51.100.9")
            .authenticatedUser()
            .isPresent());
  }

  @Test
  void sourceThrottle_expiresAfterItsWindow() {
    MultiAttributeCredentialResolver.SourceThrottleConfig sourceThrottle =
        new MultiAttributeCredentialResolver.SourceThrottleConfig(1, 60);
    storeReturns("1990-01-01", "A1");
    identify("1990-01-01", "A1", sourceThrottle, "203.0.113.7");
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);
    assertTrue(
        identify("1990-01-01", "X123", sourceThrottle, "203.0.113.7")
            .authenticatedUser()
            .isEmpty());

    singleUseObjects.advanceTimeSeconds(61);

    assertTrue(
        identify("1990-01-01", "X123", sourceThrottle, "203.0.113.7")
            .authenticatedUser()
            .isPresent());
  }

  @Test
  void sourceThrottle_disabledByZero() {
    MultiAttributeCredentialResolver.SourceThrottleConfig disabled =
        new MultiAttributeCredentialResolver.SourceThrottleConfig(0, 900);
    for (String id : List.of("A1", "A2", "A3")) {
      storeReturns("1990-01-01", id);
      identify("1990-01-01", id, disabled, "203.0.113.7");
    }
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);

    assertTrue(
        identify("1990-01-01", "X123", disabled, "203.0.113.7").authenticatedUser().isPresent());
  }

  @Test
  void sourceThrottle_skippedWithoutAnAddress() {
    MultiAttributeCredentialResolver.SourceThrottleConfig sourceThrottle =
        new MultiAttributeCredentialResolver.SourceThrottleConfig(1, 900);
    storeReturns("1990-01-01", "A1");
    identify("1990-01-01", "A1", sourceThrottle, null);
    identify("1990-01-01", "A1", sourceThrottle, " ");
    UserModel alice = user("alice", true);
    storeReturns("1990-01-01", "X123", alice);

    assertTrue(
        identify("1990-01-01", "X123", sourceThrottle, null).authenticatedUser().isPresent());
  }

  @Test
  void sourceThrottle_storesNoRawAddress() {
    MultiAttributeCredentialResolver.SourceThrottleConfig sourceThrottle =
        new MultiAttributeCredentialResolver.SourceThrottleConfig(5, 900);
    storeReturns("1990-01-01", "A1");

    identify("1990-01-01", "A1", sourceThrottle, "203.0.113.7");

    assertFalse(singleUseObjects.keys().stream().anyMatch(key -> key.contains("203.0.113.7")));
    assertTrue(
        singleUseObjects.keys().stream()
            .anyMatch(key -> key.startsWith("multi-attribute-identify:source-throttle:")));
  }
}
