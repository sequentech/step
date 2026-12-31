// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import com.google.auto.service.AutoService;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.authentication.Authenticator;
import org.keycloak.authentication.AuthenticatorFactory;
import org.keycloak.events.Errors;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.models.credential.PasswordCredentialModel;
import org.keycloak.provider.ProviderConfigProperty;

/**
 * Authenticates a user by matching one or more configured user attributes against submitted form
 * values, all against the same user, plus a password. Does not require a username.
 *
 * <p>Resolution: for each configured {@code matchAttributes} entry, find every user whose attribute
 * equals the submitted value, then intersect those candidate sets across all attributes. If exactly
 * one candidate's password matches the submitted password, that user authenticates. Any other
 * outcome (no candidates, no password match, more than one password match) fails with a generic
 * error to avoid revealing which part of the submission was wrong.
 */
@JBossLog
@AutoService(AuthenticatorFactory.class)
public class MultiAttributePasswordAuthenticator extends AbstractMultiAttributeFormAuthenticator {
  public static final String PROVIDER_ID = "multi-attribute-password-form";
  public static final MultiAttributePasswordAuthenticator SINGLETON =
      new MultiAttributePasswordAuthenticator();

  @Override
  public void action(AuthenticationFlowContext context) {
    MultivaluedMap<String, String> formData = context.getHttpRequest().getDecodedFormParameters();
    if (formData.containsKey("cancel")) {
      context.cancelLogin();
      return;
    }

    // A browser authentication session survives failureChallenge(), so a retry may still carry
    // the user attributed by the previous attempt. Clear it before resolving the new submission;
    // otherwise setUser() rejects a different unique candidate as USER_CONFLICT, and failures
    // without an attributable candidate can be charged to the stale account.
    context.clearUser();

    List<String> matchAttributes = configuredMatchAttributes(context);
    Map<String, String> submittedValues =
        collectSubmittedValues(context.getSession(), matchAttributes, formData);
    String password = formData.getFirst(FIELD_PASSWORD);

    MultiAttributeCredentialResolver.ThrottleConfig throttleConfig =
        Utils.getThrottleConfig(context.getAuthenticatorConfig());
    MultiAttributeCredentialResolver.MatchPolicy matchPolicy =
        Utils.getMatchPolicy(context.getAuthenticatorConfig());
    Set<String> optionalAttributes = optionalAttributes(context, matchAttributes);
    List<String> attributesToMatch =
        effectiveMatchAttributes(matchAttributes, submittedValues, optionalAttributes);
    MultiAttributeCredentialResolver.Resolution result =
        EncryptedAttributeCredential.usesPassword(context.getAuthenticatorConfig())
            ? resolveAuthenticatedUser(
                context.getSession(),
                context.getRealm(),
                attributesToMatch,
                submittedValues,
                password,
                throttleConfig,
                matchPolicy)
            : MultiAttributeCredentialResolver.resolveAuthenticatedUser(
                context.getSession(),
                context.getRealm(),
                attributesToMatch,
                submittedValues,
                password,
                throttleConfig,
                matchPolicy,
                context.getAuthenticatorConfig());

    // Set even on failure/lockout, before signaling the outcome, as the standard username/password
    // form does. fail() charges the failure itself: see there.
    result.attributableUser().ifPresent(context::setUser);

    if (result.authenticatedUser().isPresent()) {
      // Keycloak 26.7 clears a user's brute-force failures after a login only when the login
      // recorded a counted credential type, so name the password, as UsernamePasswordForm does.
      context.success(PasswordCredentialModel.TYPE);
    } else if (result.lockoutState() != MultiAttributeCredentialResolver.LockoutState.NONE) {
      lockedOut(context, formData, result.lockoutState());
    } else {
      fail(context, formData, result.attributableUser());
    }
  }

  /**
   * Keycloak's flow engine logs a failure after this authenticator returns, against the user still
   * on the authentication session or its attempted-username note. This form clears the user, so an
   * account that hasn't authenticated doesn't stay on the session between requests, and drops any
   * username an earlier step noted, which would charge that account too or instead. The engine then
   * finds nobody to charge, so a failure attributed to one account is charged here. A failure
   * shared by several candidates was charged during resolution.
   */
  private void fail(
      AuthenticationFlowContext context,
      MultivaluedMap<String, String> formData,
      Optional<UserModel> attributedUser) {
    context.getEvent().error(Errors.INVALID_USER_CREDENTIALS);
    Response challengeResponse = challenge(context, formData, INVALID_CREDENTIALS_MESSAGE);
    context.failureChallenge(AuthenticationFlowError.INVALID_CREDENTIALS, challengeResponse);
    attributedUser.ifPresent(
        user ->
            MultiAttributeCredentialResolver.chargeFailedLogin(
                context.getSession(), context.getRealm(), user));
    forgetAttemptedUser(context);
  }

  /**
   * Mirrors {@code AbstractUsernameFormAuthenticator.isDisabledByBruteForce}: uses {@code
   * forceChallenge} rather than {@code failureChallenge} so the flow engine doesn't log yet another
   * failure against an account that's already locked out.
   */
  private void lockedOut(
      AuthenticationFlowContext context,
      MultivaluedMap<String, String> formData,
      MultiAttributeCredentialResolver.LockoutState state) {
    boolean permanent = state == MultiAttributeCredentialResolver.LockoutState.PERMANENT;
    context.getEvent().error(permanent ? Errors.USER_DISABLED : Errors.USER_TEMPORARILY_DISABLED);
    Response challengeResponse = challenge(context, formData, INVALID_CREDENTIALS_MESSAGE);
    context.forceChallenge(challengeResponse);
    context.clearUser();
  }

  /**
   * Resolves the single user matching every configured attribute AND the submitted password. See
   * {@link MultiAttributeCredentialResolver} for the resolution rules (shared with the IVR Direct
   * Grant authenticator).
   */
  protected MultiAttributeCredentialResolver.Resolution resolveAuthenticatedUser(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> submittedValues,
      String password) {
    return MultiAttributeCredentialResolver.resolveAuthenticatedUser(
        session, realm, matchAttributes, submittedValues, password);
  }

  /** Overload used by {@link #action} once the DoS-mitigation config has been read. */
  protected MultiAttributeCredentialResolver.Resolution resolveAuthenticatedUser(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> submittedValues,
      String password,
      MultiAttributeCredentialResolver.ThrottleConfig throttleConfig) {
    return MultiAttributeCredentialResolver.resolveAuthenticatedUser(
        session, realm, matchAttributes, submittedValues, password, throttleConfig);
  }

  /**
   * Overload used by {@link #action} once the DoS-mitigation and match-policy config has been read.
   */
  protected MultiAttributeCredentialResolver.Resolution resolveAuthenticatedUser(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> submittedValues,
      String password,
      MultiAttributeCredentialResolver.ThrottleConfig throttleConfig,
      MultiAttributeCredentialResolver.MatchPolicy matchPolicy) {
    return MultiAttributeCredentialResolver.resolveAuthenticatedUser(
        session, realm, matchAttributes, submittedValues, password, throttleConfig, matchPolicy);
  }

  @Override
  public Authenticator create(KeycloakSession session) {
    return SINGLETON;
  }

  @Override
  protected boolean hidesCredential() {
    return false;
  }

  @Override
  public String getId() {
    return PROVIDER_ID;
  }

  @Override
  public String getReferenceCategory() {
    return PasswordCredentialModel.TYPE;
  }

  @Override
  public String getDisplayType() {
    return "Multi-Attribute + Password Form";
  }

  @Override
  public String getHelpText() {
    return "Authenticates a user by matching one or more configured user attributes (all must"
        + " match the same user) plus a password. Does not require a username.";
  }

  @Override
  public List<ProviderConfigProperty> getConfigProperties() {
    ProviderConfigProperty matchPolicy =
        new ProviderConfigProperty(
            Utils.MATCH_POLICY,
            "Multiple-candidate match policy",
            "How to resolve when more than one candidate shares the configured attribute"
                + " value(s). REJECT_AMBIGUOUS (default, safe): only succeed if the submitted"
                + " password matches exactly one candidate; if it matches more than one, fail"
                + " generically. FIRST_MATCH: succeed as soon as any candidate's password"
                + " matches, without checking the rest. WARNING: FIRST_MATCH is only secure if"
                + " passwords are guaranteed unique across every candidate this could ever match"
                + " - if two candidates share a password, which one authenticates is unspecified,"
                + " letting one voter log in as another's account. Do not enable it unless"
                + " password uniqueness across candidates is guaranteed.",
            ProviderConfigProperty.LIST_TYPE,
            Utils.MATCH_POLICY_DEFAULT);
    matchPolicy.setOptions(
        List.of(
            MultiAttributeCredentialResolver.MatchPolicy.REJECT_AMBIGUOUS.name(),
            MultiAttributeCredentialResolver.MatchPolicy.FIRST_MATCH.name()));

    return List.of(
        EncryptedAttributeCredential.policyProperty(),
        EncryptedAttributeCredential.attributeProperty(),
        matchAttributesProperty(),
        new ProviderConfigProperty(
            Utils.MAX_CANDIDATES,
            "Max candidates per request",
            "DoS guard: once the configured attributes match more than this many enabled,"
                + " non-locked-out candidates, the request fails generically without checking any"
                + " of their passwords. Bounds the worst-case number of password hashes per"
                + " request. Default: "
                + Utils.MAX_CANDIDATES_DEFAULT
                + ".",
            ProviderConfigProperty.STRING_TYPE,
            Utils.MAX_CANDIDATES_DEFAULT),
        tupleMaxFailuresProperty(),
        tupleFailureWindowProperty(),
        new ProviderConfigProperty(
            Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS,
            "Max user-store rows per attribute lookup",
            "DoS guard: hard ceiling on rows the user store may return for the combined query"
                + " across every configured attribute - bounds worst-case database/memory cost,"
                + " separately from the (much tighter) max candidates guard above, which bounds"
                + " password-hash cost. Since all configured attributes are ANDed together in one"
                + " query, the rows returned are always the true multi-attribute match, so this"
                + " ceiling can only ever discard results in a genuinely pathological case (more"
                + " true combined matches than the ceiling) - keep it well above the largest"
                + " realistic combined match count you'd expect a legitimate voter lookup to"
                + " produce. Default: "
                + Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT
                + ".",
            ProviderConfigProperty.STRING_TYPE,
            Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT),
        Utils.sharedCandidateFailurePolicyProperty(),
        matchPolicy,
        existingUserSessionPolicyProperty(),
        honorUserProfileRequiredProperty());
  }
}
