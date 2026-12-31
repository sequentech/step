// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Optional;
import java.util.function.Function;
import java.util.stream.Collectors;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.common.util.Time;
import org.keycloak.connections.jpa.JpaConnectionProvider;
import org.keycloak.credential.hash.PasswordHashProvider;
import org.keycloak.models.KeycloakContext;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.PasswordPolicy;
import org.keycloak.models.RealmModel;
import org.keycloak.models.SingleUseObjectProvider;
import org.keycloak.models.UserCredentialModel;
import org.keycloak.models.UserLoginFailureModel;
import org.keycloak.models.UserModel;
import org.keycloak.models.credential.PasswordCredentialModel;
import org.keycloak.models.utils.LoginFailureUtils;
import org.keycloak.services.managers.BruteForceProtector;
import org.keycloak.services.managers.DefaultBlockingBruteForceProtector;
import org.keycloak.services.managers.DefaultBruteForceProtector;
import org.keycloak.services.managers.DefaultLockingBruteForceProtector;

/**
 * Resolves a user from one or more configured attributes plus a password, without a username.
 * Shared by every transport that needs this: the browser form ({@link
 * MultiAttributePasswordAuthenticator}) and the IVR Direct Grant flow
 * (MultiAttributePasswordDirectGrantAuthenticator) - same rules, same failure semantics, regardless
 * of how the values arrived.
 *
 * <p>Resolution: every configured attribute except {@code username} is ANDed together into a single
 * user-store query (see the {@code maxAttributeLookupResults} mitigation below), so the store
 * itself computes the candidates matching every attribute at once; {@code username}, always unique,
 * is resolved separately via its own dedicated lookup and intersected with that result. Candidates
 * who are disabled or currently locked out by brute-force protection are excluded before any
 * password is checked. If exactly one candidate remains, its password is checked directly - this is
 * the only case where a failure can be attributed to one account (see {@link
 * Resolution#attributableUser()}), so callers should {@code setUser()} it before signaling failure,
 * letting Keycloak's normal brute-force accounting engage the same way it does for the standard
 * username/password form. If more than one candidate remains, {@link MatchPolicy} governs how the
 * password disambiguates among them; either way a failure there can't be attributed to a single
 * account, and {@link SharedCandidateFailurePolicy} decides whether it is charged to every viable
 * candidate instead. Any early-return path performs an equivalent-cost dummy password hash first,
 * so "no viable candidate" doesn't respond measurably faster than "wrong password" - see {@link
 * #performDummyHash}.
 *
 * <p>Three DoS mitigations bound the cost an attacker can force per request, since - unlike a
 * standard username/password form - a common attribute value (e.g. a shared date of birth) can
 * legitimately resolve to many candidates:
 *
 * <ul>
 *   <li>{@code maxAttributeLookupResults} ({@link ThrottleConfig#maxAttributeLookupResults()}):
 *       bounds the rows the user-store query itself may return, regardless of how many accounts
 *       happen to share the submitted attribute value(s) - see that field's javadoc.
 *   <li>{@code maxCandidates} ({@link ThrottleConfig#maxCandidates()}): once attribute matching
 *       narrows to more enabled candidates than this, resolution fails generically without checking
 *       any of their passwords or their brute-force lockout state - bounding both the worst-case
 *       number of password hashes and the worst-case number of {@code BruteForceProtector} lookups
 *       per request.
 *   <li>Per-tuple failure throttle ({@link ThrottleConfig#tupleMaxFailures()} / {@link
 *       ThrottleConfig#tupleFailureWindowSeconds()}): failures are counted per distinct combination
 *       of submitted attribute values (a "tuple"), independent of any single account, using {@link
 *       SingleUseObjectProvider} (replicated across Keycloak nodes) so the same tuple can't be
 *       hammered past the limit across a cluster. Once a tuple's failures reach the configured
 *       maximum within the window, further attempts against it short-circuit before any user lookup
 *       - closing the accounting gap that lets an attacker repeat a common,
 *       never-uniquely-attributable attribute value indefinitely at full amplification cost. A
 *       failure attributed to one account counts here only when the realm has no Brute Force
 *       Detection - see {@link #recordAttributedFailure}.
 * </ul>
 */
@JBossLog
public final class MultiAttributeCredentialResolver {

  private MultiAttributeCredentialResolver() {}

  private static final String TUPLE_THROTTLE_KEY_PREFIX =
      "multi-attribute-password:tuple-throttle:";
  private static final String SOURCE_THROTTLE_KEY_PREFIX =
      "multi-attribute-identify:source-throttle:";
  private static final String FAILURE_COUNT_NOTE = "failures";

  /** Brute-force lockout state of a resolved candidate. */
  public enum LockoutState {
    NONE,
    TEMPORARY,
    PERMANENT
  }

  /**
   * DoS-mitigation configuration, read from each caller's own {@code AuthenticatorConfigModel} via
   * {@link Utils#getThrottleConfig}, so the browser form and the IVR Direct Grant flow can be tuned
   * independently even though they share this resolution logic.
   *
   * @param maxCandidates per-request cap on enabled candidates, checked before any brute-force
   *     lockout lookup or password disambiguation (see the class-level DoS-mitigation note).
   * @param tupleMaxFailures failures allowed for a single submitted-attribute-value combination
   *     within {@code tupleFailureWindowSeconds} before further attempts against it short-circuit.
   *     With Brute Force Detection on, failures attributed to one account don't count.
   * @param tupleFailureWindowSeconds rolling window, in seconds, that {@code tupleMaxFailures}
   *     applies over; each new failure resets the window for that tuple.
   * @param maxAttributeLookupResults hard ceiling on rows the user store may return for the
   *     combined, ANDed query {@link #resolveAuthenticatedUser} issues across every non-username
   *     match attribute at once (see the class-level DoS-mitigation note on unbounded retrieval) -
   *     passed straight through as that query's {@code maxResults}, so the store itself applies the
   *     bound (a real SQL {@code LIMIT} under the default JPA provider). Deliberately much larger
   *     than {@code maxCandidates}: it exists only to stop a truly pathological match (e.g. a value
   *     shared by most of the realm) from returning unbounded rows, not to replace {@code
   *     maxCandidates}'s much tighter bound on password-hash cost. Because every attribute is ANDed
   *     together in the same query before this limit is applied, the rows returned are always the
   *     true multi-attribute intersection, so this ceiling can only ever discard results in a
   *     genuinely pathological case (more true combined matches than the ceiling) - it can never
   *     exclude a legitimate candidate that a less-common attribute would otherwise have uniquely
   *     matched.
   * @param sharedCandidateFailurePolicy how a failed attempt is recorded when more than one viable
   *     candidate remains - see {@link SharedCandidateFailurePolicy}.
   */
  public record ThrottleConfig(
      int maxCandidates,
      int tupleMaxFailures,
      int tupleFailureWindowSeconds,
      int maxAttributeLookupResults,
      SharedCandidateFailurePolicy sharedCandidateFailurePolicy) {

    /**
     * Convenience overload defaulting {@code maxAttributeLookupResults} to {@link
     * Utils#MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT}.
     */
    public ThrottleConfig(int maxCandidates, int tupleMaxFailures, int tupleFailureWindowSeconds) {
      this(
          maxCandidates,
          tupleMaxFailures,
          tupleFailureWindowSeconds,
          Integer.parseInt(Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT));
    }

    /**
     * Convenience overload defaulting {@code sharedCandidateFailurePolicy} to {@link
     * SharedCandidateFailurePolicy#CHARGE_VIABLE_CANDIDATES}.
     */
    public ThrottleConfig(
        int maxCandidates,
        int tupleMaxFailures,
        int tupleFailureWindowSeconds,
        int maxAttributeLookupResults) {
      this(
          maxCandidates,
          tupleMaxFailures,
          tupleFailureWindowSeconds,
          maxAttributeLookupResults,
          SharedCandidateFailurePolicy.CHARGE_VIABLE_CANDIDATES);
    }

    public static ThrottleConfig defaults() {
      return new ThrottleConfig(
          Integer.parseInt(Utils.MAX_CANDIDATES_DEFAULT),
          Integer.parseInt(Utils.TUPLE_MAX_FAILURES_DEFAULT),
          Integer.parseInt(Utils.TUPLE_FAILURE_WINDOW_SECONDS_DEFAULT),
          Integer.parseInt(Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT));
    }
  }

  /**
   * Governs how a failed attempt is recorded when the submitted attributes still match more than
   * one viable candidate, so the failure can't be attributed to a single account.
   */
  public enum SharedCandidateFailurePolicy {
    /**
     * Default: record the failure through {@link BruteForceProtector} against every viable
     * candidate, so each of them follows the realm's Brute Force Detection settings just like an
     * account behind the standard username/password form.
     */
    CHARGE_VIABLE_CANDIDATES,
    /** Count the failure only against the per-tuple throttle, without charging any account. */
    TUPLE_ONLY;

    /** Same convention as {@link MatchPolicy#fromString}. */
    public static SharedCandidateFailurePolicy fromString(String value) {
      if (value == null || value.isBlank()) {
        return CHARGE_VIABLE_CANDIDATES;
      }
      for (SharedCandidateFailurePolicy policy : values()) {
        if (policy.name().equalsIgnoreCase(value)) {
          return policy;
        }
      }
      throw new IllegalArgumentException("No constant with text " + value + " found");
    }
  }

  /**
   * Governs what happens when more than one viable candidate remains after attribute matching - see
   * the multi-candidate branch of {@link #resolveAuthenticatedUser}.
   */
  public enum MatchPolicy {
    /**
     * Default, safe for any deployment: password-check every viable candidate, and only succeed
     * when the submitted password matches <em>exactly one</em> of them. If it matches more than
     * one, that's an ambiguous outcome and the request fails generically, the same as if none had
     * matched.
     */
    REJECT_AMBIGUOUS,
    /**
     * Succeed as soon as any viable candidate's password matches, without checking whether another
     * candidate would also have matched. Cheaper (stops at the first hit instead of hashing every
     * candidate) but <strong>only safe when passwords are guaranteed unique across every candidate
     * this could ever match against</strong> - if two candidates in a matched set share the same
     * password, which one gets authenticated is unspecified, letting one voter authenticate as
     * another's account. See {@link Utils#MATCH_POLICY} for where this is surfaced as authenticator
     * config, including the required warning.
     */
    FIRST_MATCH;

    /**
     * Mirrors {@code Utils.MessageCourier#fromString} - the convention used elsewhere in this
     * module.
     */
    public static MatchPolicy fromString(String value) {
      if (value == null || value.isBlank()) {
        return REJECT_AMBIGUOUS;
      }
      for (MatchPolicy policy : values()) {
        if (policy.name().equalsIgnoreCase(value)) {
          return policy;
        }
      }
      throw new IllegalArgumentException("No constant with text " + value + " found");
    }
  }

  /**
   * Outcome of a resolution attempt.
   *
   * @param authenticatedUser populated only on full success (matching attributes AND password).
   * @param attributableUser populated whenever resolution narrowed to exactly one viable candidate,
   *     regardless of whether their password matched - callers should {@code context.setUser()}
   *     this before signaling failure so Keycloak's brute-force accounting can attribute the
   *     attempt.
   * @param lockoutState non-{@code NONE} when the sole viable-by-attributes candidate is currently
   *     locked out by brute-force protection, so no password check was even attempted.
   */
  public record Resolution(
      Optional<UserModel> authenticatedUser,
      Optional<UserModel> attributableUser,
      LockoutState lockoutState) {

    static Resolution success(UserModel user) {
      return new Resolution(Optional.of(user), Optional.of(user), LockoutState.NONE);
    }

    static Resolution failure() {
      return new Resolution(Optional.empty(), Optional.empty(), LockoutState.NONE);
    }

    static Resolution failureAttributedTo(UserModel user) {
      return new Resolution(Optional.empty(), Optional.of(user), LockoutState.NONE);
    }

    static Resolution lockedOut(UserModel user, LockoutState state) {
      return new Resolution(Optional.empty(), Optional.of(user), state);
    }
  }

  /** Convenience overload for callers that don't need a non-default {@link ThrottleConfig}. */
  public static Resolution resolveAuthenticatedUser(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> submittedValues,
      String password) {
    return resolveAuthenticatedUser(
        session, realm, matchAttributes, submittedValues, password, ThrottleConfig.defaults());
  }

  /** Overload for callers that don't need a non-default {@link MatchPolicy}. */
  public static Resolution resolveAuthenticatedUser(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> submittedValues,
      String password,
      ThrottleConfig throttleConfig) {
    return resolveAuthenticatedUser(
        session,
        realm,
        matchAttributes,
        submittedValues,
        password,
        throttleConfig,
        MatchPolicy.REJECT_AMBIGUOUS);
  }

  public static Resolution resolveAuthenticatedUser(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> submittedValues,
      String password,
      ThrottleConfig throttleConfig,
      MatchPolicy matchPolicy) {
    return resolveAuthenticatedUser(
        session,
        realm,
        matchAttributes,
        submittedValues,
        password,
        throttleConfig,
        matchPolicy,
        null);
  }

  public static Resolution resolveAuthenticatedUser(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> submittedValues,
      String password,
      ThrottleConfig throttleConfig,
      MatchPolicy matchPolicy,
      org.keycloak.models.AuthenticatorConfigModel credentialConfig) {
    var verifier =
        EncryptedAttributeCredential.verifier(
            session, realm, credentialConfig, matchAttributes, matchPolicy);
    if (verifier.isEmpty()) {
      return dummyFailure(session, realm);
    }
    if (matchAttributes == null || matchAttributes.isEmpty()) {
      // Logged at ERROR: a static misconfiguration, not a one-off bad request - every login
      // attempt through this authenticator config fails until an admin fixes it, so it needs to
      // stand out clearly in production monitoring.
      log.errorv(
          "resolveAuthenticatedUser(): misconfigured - no matchAttributes configured, realm={0}",
          realm.getName());
      return dummyFailure(session, realm);
    }
    if (password == null || password.isBlank()) {
      return dummyFailure(session, realm);
    }

    Map<String, String> trimmedValues = new LinkedHashMap<>();
    for (String attribute : matchAttributes) {
      String value = submittedValues.get(attribute);
      if (value == null || value.isBlank()) {
        return dummyFailure(session, realm);
      }
      trimmedValues.put(attribute, value.trim());
    }

    // Computed once every attribute has a validated value, and checked before any user lookup -
    // see the class-level DoS-mitigation note. Values that never reach this point (missing/blank)
    // don't correspond to a specific tuple worth throttling: the loop above already bails out at
    // the same cost as any other invalid-input request, without searching for or hashing anything.
    String tupleKey = tupleThrottleKey(realm, matchAttributes, trimmedValues);
    if (isTupleThrottled(session, tupleKey, throttleConfig.tupleMaxFailures())) {
      log.warnv(
          "resolveAuthenticatedUser(): tuple throttled, realm={0}, key={1}",
          realm.getName(), tupleKey);
      return dummyFailure(session, realm);
    }

    Map<String, UserModel> candidatesById =
        findCandidates(
            session,
            realm,
            matchAttributes,
            trimmedValues,
            throttleConfig.maxAttributeLookupResults());

    if (candidatesById.isEmpty()) {
      recordTupleFailure(session, tupleKey, throttleConfig.tupleFailureWindowSeconds());
      return dummyFailure(session, realm);
    }

    List<UserModel> enabledCandidates =
        candidatesById.values().stream().filter(UserModel::isEnabled).collect(Collectors.toList());

    if (enabledCandidates.size() > throttleConfig.maxCandidates()) {
      // Cap checked here, before the lockout lookups below run for each candidate - bounds not
      // just the worst-case number of password hashes per request (see the class-level
      // DoS-mitigation note) but also the K brute-force-lockout lookups that would otherwise run
      // first. Never log the candidate values themselves, only the count.
      log.warnv(
          "resolveAuthenticatedUser(): candidate cap exceeded, realm={0}, {1} enabled candidates"
              + " (max {2})",
          realm.getName(), enabledCandidates.size(), throttleConfig.maxCandidates());
      recordTupleFailure(session, tupleKey, throttleConfig.tupleFailureWindowSeconds());
      return dummyFailure(session, realm);
    }

    // Keycloak's default brute-force protector holds every account a request asks it about until
    // that request ends, and other requests for that account wait meanwhile. Asking it about each
    // candidate would make voters who share these attributes queue behind each other, and two
    // requests holding one account each while waiting for the other's would never finish.
    // With more than one candidate, screen them against the stored lockout state instead and
    // consult the protector only for the account that authenticates, or the only one still
    // unlocked - see resolved() and isLostRaceForSoleViable().
    // src/test/integration/concurrent-shared-dob-login.py checks this against a running Keycloak.
    boolean shared = enabledCandidates.size() > 1;
    Map<UserModel, LockoutState> lockoutStates =
        enabledCandidates.stream()
            .collect(
                Collectors.toMap(
                    Function.identity(),
                    candidate ->
                        shared
                            ? storedLockoutStateOf(session, realm, candidate)
                            : lockoutStateOf(session, realm, candidate)));
    List<UserModel> lockedOutCandidates =
        enabledCandidates.stream()
            .filter(candidate -> lockoutStates.get(candidate) != LockoutState.NONE)
            .collect(Collectors.toList());
    // Bounded by the cap above (<= maxCandidates), since it's a subset of enabledCandidates.
    List<UserModel> viableCandidates =
        enabledCandidates.stream()
            .filter(candidate -> lockoutStates.get(candidate) == LockoutState.NONE)
            .collect(Collectors.toList());

    if (!EncryptedAttributeCredential.usesPassword(credentialConfig)) {
      // Preserve the dummy password-hash work used for nonexistent users/tuples.
      // Constant-time equality alone does not hide the existence of a candidate.
      performDummyHash(session, realm);
      if (isLostRaceForSoleViable(session, realm, shared, viableCandidates)) {
        return Resolution.failure();
      }
      // Include locked accounts in ambiguity detection: locking one account must not
      // make a credential shared by two accounts authenticate as the other one.
      List<UserModel> matches =
          enabledCandidates.stream()
              .filter(candidate -> verifier.get().test(candidate, password))
              .toList();
      if (matches.size() == 1 && lockoutStates.get(matches.get(0)) == LockoutState.NONE) {
        return resolved(session, realm, tupleKey, matches.get(0), shared);
      }
      if (enabledCandidates.size() == 1) {
        UserModel candidate = enabledCandidates.get(0);
        recordAttributedFailure(session, realm, tupleKey, throttleConfig);
        return lockoutStates.get(candidate) == LockoutState.NONE
            ? Resolution.failureAttributedTo(candidate)
            : Resolution.lockedOut(candidate, lockoutStates.get(candidate));
      }
      // As in resolved(), a lockout among several candidates stays a generic failure.
      if (viableCandidates.size() == 1) {
        recordAttributedFailure(session, realm, tupleKey, throttleConfig);
        return Resolution.failureAttributedTo(viableCandidates.get(0));
      }
      recordTupleFailure(session, tupleKey, throttleConfig.tupleFailureWindowSeconds());
      return sharedFailure(session, realm, viableCandidates, throttleConfig);
    }

    if (viableCandidates.isEmpty()) {
      // Every enabled candidate for these attributes is currently locked out: only report the
      // specific lockout when there is exactly one such account to attribute it to - an ambiguous
      // set of locked accounts must stay as generic a failure as any other ambiguous outcome.
      if (lockedOutCandidates.size() == 1) {
        UserModel locked = lockedOutCandidates.get(0);
        recordAttributedFailure(session, realm, tupleKey, throttleConfig);
        return Resolution.lockedOut(locked, lockoutStates.get(locked));
      }
      recordTupleFailure(session, tupleKey, throttleConfig.tupleFailureWindowSeconds());
      return dummyFailure(session, realm);
    }

    if (viableCandidates.size() == 1) {
      UserModel candidate = viableCandidates.get(0);
      if (isLostRaceForSoleViable(session, realm, shared, viableCandidates)) {
        return dummyFailure(session, realm);
      }
      if (verifier.get().test(candidate, password)) {
        return resolved(session, realm, tupleKey, candidate, shared);
      }
      recordAttributedFailure(session, realm, tupleKey, throttleConfig);
      return Resolution.failureAttributedTo(candidate);
    }

    if (matchPolicy == MatchPolicy.FIRST_MATCH) {
      // Stops at the first match rather than checking every candidate - see MatchPolicy's
      // javadoc for why this is only safe when passwords are unique across the candidate set.
      for (UserModel candidate : viableCandidates) {
        if (verifier.get().test(candidate, password)) {
          return resolved(session, realm, tupleKey, candidate, shared);
        }
      }
      recordTupleFailure(session, tupleKey, throttleConfig.tupleFailureWindowSeconds());
      return sharedFailure(session, realm, viableCandidates, throttleConfig);
    }

    List<UserModel> passwordMatches =
        viableCandidates.stream()
            .filter(candidate -> verifier.get().test(candidate, password))
            .collect(Collectors.toList());

    if (passwordMatches.size() == 1) {
      return resolved(session, realm, tupleKey, passwordMatches.get(0), shared);
    }
    if (passwordMatches.size() > 1) {
      log.warnv(
          "resolveAuthenticatedUser(): ambiguous match, realm={0}, {1} candidates matched the"
              + " submitted password",
          realm.getName(), passwordMatches.size());
    }
    recordTupleFailure(session, tupleKey, throttleConfig.tupleFailureWindowSeconds());
    return sharedFailure(session, realm, viableCandidates, throttleConfig);
  }

  /**
   * Identifies, without any credential, the single user matching every configured attribute - for
   * the passwordless authenticators, which leave authentication to later steps in the flow.
   *
   * <p>Succeeds only when exactly one enabled candidate matches and it is not locked out by Brute
   * Force Detection. Any other outcome fails with nothing attributed to an account, since no secret
   * was checked: charging the candidates would let anyone who knows a voter's attribute values lock
   * that voter out. A locked-out sole candidate is reported through {@link
   * Resolution#lockoutState()} for the event log only; callers show it the same generic error.
   *
   * <p>Every failure on a complete submission counts against the per-tuple throttle and, when
   * {@code sourceAddress} is known, against the per-source throttle, which bounds how many
   * different combinations one client can try. Neither is cleared on success: a combination that
   * identifies someone would otherwise reset the counters an enumeration attempt has built up.
   * Every failure performs the same dummy hash, so its outcome doesn't show in response time.
   */
  public static Resolution resolveIdentifiedUser(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> submittedValues,
      ThrottleConfig throttleConfig,
      SourceThrottleConfig sourceThrottleConfig,
      String sourceAddress) {
    if (matchAttributes == null || matchAttributes.isEmpty()) {
      log.errorv(
          "resolveIdentifiedUser(): misconfigured - no matchAttributes configured, realm={0}",
          realm.getName());
      return dummyFailure(session, realm);
    }

    Map<String, String> trimmedValues = new LinkedHashMap<>();
    for (String attribute : matchAttributes) {
      String value = submittedValues.get(attribute);
      if (value == null || value.isBlank()) {
        return dummyFailure(session, realm);
      }
      trimmedValues.put(attribute, value.trim());
    }

    Optional<String> sourceKey =
        sourceThrottleConfig.enabled() ? sourceThrottleKey(realm, sourceAddress) : Optional.empty();
    if (sourceKey.isPresent()
        && isThrottled(session, sourceKey.get(), sourceThrottleConfig.maxFailures())) {
      // Never log the address itself.
      log.warnv("resolveIdentifiedUser(): source throttled, realm={0}", realm.getName());
      return dummyFailure(session, realm);
    }
    String tupleKey = tupleThrottleKey(realm, matchAttributes, trimmedValues);
    if (isTupleThrottled(session, tupleKey, throttleConfig.tupleMaxFailures())) {
      log.warnv(
          "resolveIdentifiedUser(): tuple throttled, realm={0}, key={1}",
          realm.getName(), tupleKey);
      return dummyFailure(session, realm);
    }

    List<UserModel> enabledCandidates =
        findCandidates(
                session,
                realm,
                matchAttributes,
                trimmedValues,
                throttleConfig.maxAttributeLookupResults())
            .values()
            .stream()
            .filter(UserModel::isEnabled)
            .toList();

    if (enabledCandidates.size() != 1) {
      if (enabledCandidates.size() > 1) {
        log.warnv(
            "resolveIdentifiedUser(): ambiguous match, realm={0}, {1} enabled candidates",
            realm.getName(), enabledCandidates.size());
      }
      recordTupleFailure(session, tupleKey, throttleConfig.tupleFailureWindowSeconds());
      sourceKey.ifPresent(
          key -> recordFailure(session, key, sourceThrottleConfig.failureWindowSeconds()));
      return dummyFailure(session, realm);
    }

    UserModel candidate = enabledCandidates.get(0);
    // The stored state, not the protector: nothing is verified here, so there is no concurrent
    // guessing to serialize, and the protector would hold the account for this whole request.
    LockoutState lockoutState = storedLockoutStateOf(session, realm, candidate);
    if (lockoutState != LockoutState.NONE) {
      recordTupleFailure(session, tupleKey, throttleConfig.tupleFailureWindowSeconds());
      sourceKey.ifPresent(
          key -> recordFailure(session, key, sourceThrottleConfig.failureWindowSeconds()));
      performDummyHash(session, realm);
      return new Resolution(Optional.empty(), Optional.empty(), lockoutState);
    }
    return Resolution.success(candidate);
  }

  /**
   * Per-source failure throttle for the passwordless authenticators, read from each caller's own
   * {@code AuthenticatorConfigModel} via {@link Utils#getSourceThrottleConfig}.
   *
   * @param maxFailures failures allowed from one client address within {@code
   *     failureWindowSeconds}; {@code 0} or less disables the throttle.
   * @param failureWindowSeconds rolling window, in seconds; each new failure resets it.
   */
  public record SourceThrottleConfig(int maxFailures, int failureWindowSeconds) {
    public static SourceThrottleConfig defaults() {
      return new SourceThrottleConfig(
          Integer.parseInt(Utils.SOURCE_MAX_FAILURES_DEFAULT),
          Integer.parseInt(Utils.SOURCE_FAILURE_WINDOW_SECONDS_DEFAULT));
    }

    boolean enabled() {
      return maxFailures > 0 && failureWindowSeconds > 0;
    }
  }

  private static Map<String, UserModel> findCandidates(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> trimmedValues,
      int maxAttributeLookupResults) {
    // username is always resolved by its own dedicated, always-at-most-one-result lookup - it
    // never needs the DoS-bounding below, since a username match can never be more than one row.
    // Every other attribute (including email) is ANDed together into a single store query, so the
    // store computes the true multi-attribute intersection itself - see
    // ThrottleConfig#maxAttributeLookupResults. Because the rows returned are already the true
    // intersection, bounding the query's result count can only ever discard results in the
    // genuinely pathological case (more true combined matches than the ceiling); it can never
    // exclude a legitimate candidate, since attributes are never queried independently.
    Map<String, UserModel> candidatesById = null;

    List<String> nonUsernameAttributes =
        matchAttributes.stream()
            .filter(attribute -> !"username".equalsIgnoreCase(attribute))
            .toList();
    if (!nonUsernameAttributes.isEmpty()) {
      Map<String, String> queryParams = new LinkedHashMap<>();
      for (String attribute : nonUsernameAttributes) {
        String key = "email".equalsIgnoreCase(attribute) ? UserModel.EMAIL : attribute;
        queryParams.put(key, trimmedValues.get(attribute));
      }
      // Exact match, not the store's default partial/LIKE behavior for some fields - see
      // UserQueryMethodsProvider#searchForUserStream's javadoc on UserModel#EXACT. Custom
      // attributes still match case-insensitively, since the store lower-cases both sides of the
      // comparison before comparing.
      queryParams.put(UserModel.EXACT, Boolean.TRUE.toString());

      candidatesById =
          session
              .users()
              .searchForUserStream(realm, queryParams, 0, maxAttributeLookupResults)
              .collect(Collectors.toMap(UserModel::getId, Function.identity(), (a, b) -> a));
    }

    Optional<String> usernameAttribute =
        matchAttributes.stream()
            .filter(attribute -> "username".equalsIgnoreCase(attribute))
            .findFirst();
    if (usernameAttribute.isPresent()) {
      UserModel user =
          session.users().getUserByUsername(realm, trimmedValues.get(usernameAttribute.get()));
      Map<String, UserModel> usernameMatch = user == null ? Map.of() : Map.of(user.getId(), user);
      if (candidatesById == null) {
        candidatesById = usernameMatch;
      } else {
        candidatesById.keySet().retainAll(usernameMatch.keySet());
      }
    }

    return candidatesById;
  }

  /**
   * With several candidates, only one of which is not locked out, any failure is attributed to that
   * account, and nothing screened it through the protector. Reserving it before its credential is
   * tested keeps concurrent guesses against it serialized, as they are for a single candidate. A
   * request that finds it locked once its turn comes fails generically with nothing recorded: the
   * attempt was never tested, so it is no evidence against the tuple or the account.
   */
  private static boolean isLostRaceForSoleViable(
      KeycloakSession session, RealmModel realm, boolean shared, List<UserModel> viableCandidates) {
    return shared
        && viableCandidates.size() == 1
        && lockoutStateOf(session, realm, viableCandidates.get(0)) != LockoutState.NONE;
  }

  /**
   * Fails a request whose submitted attributes still matched more than one viable candidate. Under
   * {@link SharedCandidateFailurePolicy#CHARGE_VIABLE_CANDIDATES} each of them is charged with the
   * same {@link BruteForceProtector#failedLogin} call Keycloak makes for a single attributed user,
   * made through {@link #chargeUnreservedFailedLogin} since none of them was reserved; that call
   * only records the failure and doesn't hold the account, so candidates who share these attributes
   * still don't block each other's concurrent logins.
   */
  private static Resolution sharedFailure(
      KeycloakSession session,
      RealmModel realm,
      List<UserModel> viableCandidates,
      ThrottleConfig throttleConfig) {
    if (throttleConfig.sharedCandidateFailurePolicy()
        == SharedCandidateFailurePolicy.CHARGE_VIABLE_CANDIDATES) {
      viableCandidates.forEach(candidate -> chargeUnreservedFailedLogin(session, realm, candidate));
    }
    return Resolution.failure();
  }

  /**
   * Records a failed login against an account this request reserved through the protector, if Brute
   * Force Detection is on. Every account a failure is attributed to is one: a single candidate was
   * checked through the protector, and several were narrowed to one that is checked before its
   * credential is tested. The browser form charges it here, and the Direct Grant flow engine
   * charges the user the authenticator sets, through the configured protector either way.
   */
  static void chargeFailedLogin(KeycloakSession session, RealmModel realm, UserModel user) {
    if (!realm.isBruteForceProtected()) {
      return;
    }
    charge(session, realm, user, session.getProvider(BruteForceProtector.class));
  }

  /**
   * Records a failed login against an account this request did NOT reserve through the protector.
   *
   * <p>Keycloak's default {@code DefaultLockingBruteForceProtector} holds an account from its first
   * use until the request ends. Charging several candidates through it would hold them all, and two
   * requests taking the same accounts in a different order would wait for each other forever. So
   * the failure is recorded through a plain {@code DefaultBruteForceProtector} on the session
   * factory, which does it in a transaction of its own per account and holds nothing. The same goes
   * for {@code DefaultBlockingBruteForceProtector} ({@code login-failures:v1}), whose {@code
   * failure()} would corrupt the reservation of another request holding the account. Other
   * providers get the same call as a reserved account.
   *
   * <p>This depends on Keycloak's class layout: {@code DefaultBruteForceProtectorFactory} builds
   * one of those two classes by default, and {@code DefaultBruteForceProtector} has a public
   * constructor over the session factory. Checked in 26.8.3. Recheck on every Keycloak upgrade.
   */
  static void chargeUnreservedFailedLogin(
      KeycloakSession session, RealmModel realm, UserModel user) {
    if (!realm.isBruteForceProtected()) {
      return;
    }
    BruteForceProtector protector = session.getProvider(BruteForceProtector.class);
    if (protector instanceof DefaultLockingBruteForceProtector
        || protector instanceof DefaultBlockingBruteForceProtector) {
      protector = new DefaultBruteForceProtector(session.getKeycloakSessionFactory());
    }
    charge(session, realm, user, protector);
  }

  private static void charge(
      KeycloakSession session, RealmModel realm, UserModel user, BruteForceProtector protector) {
    KeycloakContext context = session.getContext();
    protector.failedLogin(
        realm,
        user,
        context.getConnection(),
        context.getUri(),
        Collections.singleton(PasswordCredentialModel.TYPE));
  }

  /**
   * Completes a successful resolution. When the submitted attributes matched more than one
   * candidate, their lockout state was read without engaging {@code BruteForceProtector} (see
   * resolveAuthenticatedUser), so the account being authenticated is checked through the protector
   * here: that keeps the protection this account is entitled to, including the serialization of
   * concurrent attempts against it that CVE-2024-4629 introduced, while leaving the other
   * candidates untouched. A concurrent attempt losing that race stays a generic failure rather than
   * a lockout, since reporting the lockout would confirm that the submitted password was correct.
   */
  private static Resolution resolved(
      KeycloakSession session, RealmModel realm, String tupleKey, UserModel user, boolean shared) {
    if (shared && lockoutStateOf(session, realm, user) != LockoutState.NONE) {
      return Resolution.failure();
    }
    clearTupleThrottle(session, tupleKey);
    return Resolution.success(user);
  }

  private static Resolution dummyFailure(KeycloakSession session, RealmModel realm) {
    performDummyHash(session, realm);
    return Resolution.failure();
  }

  /**
   * Builds the per-tuple throttle key: {@code SHA-256(realmId + '|' + attr1=value1 + '|' +
   * attr2=value2 ...)}, sorted by attribute name so the key is independent of {@code
   * matchAttributes}' configured order. Values are lowercased before hashing to match the
   * case-insensitive attribute matching the combined user-store query performs, so submitting the
   * same value with different casing always lands in the same throttle bucket rather than each
   * casing getting its own fresh allowance of failures.
   */
  private static String tupleThrottleKey(
      RealmModel realm, List<String> matchAttributes, Map<String, String> trimmedValues) {
    List<String> sortedAttributes = new ArrayList<>(matchAttributes);
    Collections.sort(sortedAttributes);
    StringBuilder raw = new StringBuilder(String.valueOf(realm.getId()));
    for (String attribute : sortedAttributes) {
      raw.append('|')
          .append(attribute)
          .append('=')
          .append(trimmedValues.get(attribute).toLowerCase(Locale.ROOT));
    }
    return sha256Hex(raw.toString());
  }

  /**
   * Same hashing as {@link #tupleThrottleKey}, under its own prefix so a client address can never
   * collide with an attribute-value combination. Empty when the address is unknown.
   */
  private static Optional<String> sourceThrottleKey(RealmModel realm, String sourceAddress) {
    if (sourceAddress == null || sourceAddress.isBlank()) {
      return Optional.empty();
    }
    return Optional.of(
        SOURCE_THROTTLE_KEY_PREFIX + sha256Hex(realm.getId() + "|" + sourceAddress.trim()));
  }

  private static String sha256Hex(String input) {
    try {
      MessageDigest digest = MessageDigest.getInstance("SHA-256");
      byte[] hash = digest.digest(input.getBytes(StandardCharsets.UTF_8));
      StringBuilder hex = new StringBuilder(hash.length * 2);
      for (byte b : hash) {
        hex.append(String.format("%02x", b));
      }
      return hex.toString();
    } catch (NoSuchAlgorithmException e) {
      throw new IllegalStateException("SHA-256 not available", e);
    }
  }

  private static String tupleThrottleStoreKey(String tupleKey) {
    return TUPLE_THROTTLE_KEY_PREFIX + tupleKey;
  }

  private static int failureCount(Map<String, String> notes) {
    if (notes == null) {
      return 0;
    }
    String count = notes.get(FAILURE_COUNT_NOTE);
    return count == null ? 0 : Integer.parseInt(count);
  }

  private static boolean isTupleThrottled(
      KeycloakSession session, String tupleKey, int tupleMaxFailures) {
    return isThrottled(session, tupleThrottleStoreKey(tupleKey), tupleMaxFailures);
  }

  private static boolean isThrottled(KeycloakSession session, String storeKey, int maxFailures) {
    return failureCount(session.singleUseObjects().get(storeKey)) >= maxFailures;
  }

  /**
   * Records a failure against this tuple, resetting its TTL to a fresh {@code windowSeconds} window
   * - a rolling window, not a fixed one, so sustained hammering of the same tuple keeps it
   * throttled rather than getting a clean slate mid-attack.
   *
   * <p>Read-then-write, not atomic: {@link SingleUseObjectProvider} exposes no compare-and-swap, so
   * concurrent requests against the same tuple can race both ways - two failures can collapse into
   * one increment (undercount, delaying engagement), or a failure can read stale data and overwrite
   * a concurrent {@link #clearTupleThrottle} (spuriously reviving a counter a success just
   * cleared). Acceptable here since this throttle only bounds CPU cost rather than enforcing a hard
   * security limit: every write resets the TTL to at most {@code windowSeconds}, so either race
   * self-clears within that window - never a stuck lockout, for attacker or legitimate voter alike.
   */
  private static void recordTupleFailure(
      KeycloakSession session, String tupleKey, int windowSeconds) {
    recordFailure(session, tupleThrottleStoreKey(tupleKey), windowSeconds);
  }

  /** The counter behind {@link #recordTupleFailure}, also used for the per-source throttle. */
  private static void recordFailure(KeycloakSession session, String storeKey, int windowSeconds) {
    SingleUseObjectProvider store = session.singleUseObjects();
    int nextCount = failureCount(store.get(storeKey)) + 1;
    store.put(storeKey, windowSeconds, Map.of(FAILURE_COUNT_NOTE, String.valueOf(nextCount)));
  }

  /**
   * Records a failure the result attributes to one account. With Brute Force Detection on, that
   * account is charged after resolution (by the browser form itself, and in the Direct Grant flow
   * by Keycloak, once the caller sets it as the flow's user), so the failure stays out of the tuple
   * counter: that counter is keyed only on the submitted values, and filling it would let anyone
   * who knows them keep the voter out even with the right password. Without Brute Force Detection
   * the tuple counter is the only limit, so it still counts the failure.
   */
  private static void recordAttributedFailure(
      KeycloakSession session, RealmModel realm, String tupleKey, ThrottleConfig throttleConfig) {
    if (!realm.isBruteForceProtected()) {
      recordTupleFailure(session, tupleKey, throttleConfig.tupleFailureWindowSeconds());
    }
  }

  private static void clearTupleThrottle(KeycloakSession session, String tupleKey) {
    session.singleUseObjects().remove(tupleThrottleStoreKey(tupleKey));
  }

  /**
   * Performs a password-hash computation of realistic cost against fixed dummy data, matching
   * {@code org.keycloak.authentication.authenticators.util.AuthenticatorUtils#dummyHash} (used by
   * Keycloak's own {@code ValidateUsername} when no user is found), so that "no viable candidate"
   * doesn't resolve measurably faster than "found a candidate, wrong password" - both perform
   * exactly one hash comparison.
   */
  private static void performDummyHash(KeycloakSession session, RealmModel realm) {
    PasswordPolicy passwordPolicy = realm.getPasswordPolicy();
    PasswordHashProvider provider;
    if (passwordPolicy != null && passwordPolicy.getHashAlgorithm() != null) {
      provider = session.getProvider(PasswordHashProvider.class, passwordPolicy.getHashAlgorithm());
    } else {
      provider = session.getProvider(PasswordHashProvider.class);
    }
    int iterations = passwordPolicy != null ? passwordPolicy.getHashIterations() : -1;
    provider.encodedCredential("SlightlyLongerDummyPassword", iterations);
  }

  /**
   * Lockout state as recorded in the store, without the side effects of {@link #lockoutStateOf}:
   * Keycloak's default protector holds every account it is asked about until the request ends. This
   * mirrors {@code DefaultBruteForceProtector}'s own checks so candidates that are genuinely locked
   * are still never hashed.
   */
  private static LockoutState storedLockoutStateOf(
      KeycloakSession session, RealmModel realm, UserModel user) {
    if (!realm.isBruteForceProtected()) {
      return LockoutState.NONE;
    }
    if (session.getProvider(BruteForceProtector.class)
        instanceof DefaultLockingBruteForceProtector) {
      return databaseLockoutStateOf(session, realm, user);
    }
    UserLoginFailureModel failure =
        session.loginFailures().getUserLoginFailure(realm, user.getId());
    if (failure == null) {
      return LockoutState.NONE;
    }
    return lockoutState(
        realm, failure.getNumTemporaryLockouts(), failure.getFailedLoginNotBefore());
  }

  /**
   * {@link #storedLockoutStateOf} for failures kept in the database, the default since 26.8. {@code
   * session.loginFailures()} remembers its first answer for an account, even "no failures", for the
   * rest of the request. Asking it here would make the later check through the protector, once the
   * account is held, miss failures recorded while waiting for it, so parallel guesses would get
   * past the lockout. A query for plain values leaves nothing behind.
   */
  private static LockoutState databaseLockoutStateOf(
      KeycloakSession session, RealmModel realm, UserModel user) {
    long now = Time.currentTimeMillis();
    long expired = LoginFailureUtils.computeExpirationCutOffTimestampMillis(realm, now);
    return session
        .getProvider(JpaConnectionProvider.class)
        .getEntityManager()
        .createQuery(
            "select e.numTemporaryLockouts, e.failedLoginNotBefore from LoginFailureEntity e"
                + " where e.realmId = :realmId and e.userId = :userId"
                + " and e.lastFailure > 0 and e.lastFailure >= :expired",
            Object[].class)
        .setParameter("realmId", realm.getId())
        .setParameter("userId", user.getId())
        .setParameter("expired", expired)
        .getResultStream()
        .findFirst()
        .map(row -> lockoutState(realm, (int) row[0], (long) row[1]))
        .orElse(LockoutState.NONE);
  }

  private static LockoutState lockoutState(
      RealmModel realm, int numTemporaryLockouts, long failedLoginNotBefore) {
    if (realm.isPermanentLockout() && numTemporaryLockouts > realm.getMaxTemporaryLockouts()) {
      return LockoutState.PERMANENT;
    }
    return Time.currentTimeMillis() / 1000 < failedLoginNotBefore
        ? LockoutState.TEMPORARY
        : LockoutState.NONE;
  }

  private static LockoutState lockoutStateOf(
      KeycloakSession session, RealmModel realm, UserModel user) {
    if (!realm.isBruteForceProtected()) {
      return LockoutState.NONE;
    }
    BruteForceProtector protector = session.getProvider(BruteForceProtector.class);
    if (protector.isPermanentlyLockedOut(session, realm, user)) {
      return LockoutState.PERMANENT;
    }
    if (protector.isTemporarilyDisabled(session, realm, user)) {
      return LockoutState.TEMPORARY;
    }
    return LockoutState.NONE;
  }

  public static boolean isPasswordValid(UserModel user, String password) {
    return user.credentialManager().isValid(UserCredentialModel.password(password));
  }
}
