// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import com.google.auto.service.AutoService;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticatorFactory;
import org.keycloak.events.Errors;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.credential.PasswordCredentialModel;
import org.keycloak.provider.ProviderConfigProperty;

/**
 * IVR-facing Direct Grant analog of {@link MultiAttributePasswordAuthenticator}: resolves a voter
 * from one or more configured attributes (e.g. date of birth) plus a PIN submitted together in a
 * single {@code grant_type=password} request, without a username. Shares its resolution rules with
 * the browser authenticator via {@link MultiAttributeCredentialResolver}.
 *
 * <p>Unlike the browser authenticator, there is no {@code matchAttributes} config property here.
 * The {@code field}/{@code max_digits}/{@code kind}/{@code maps_to}/{@code prompt_key} properties
 * this authenticator declares are read generically by the {@code ivr-config-provider} module's
 * {@code IvrConfigResourceProvider} to describe each DTMF collection step to the IVR Lambda - see
 * that module for the full contract. Rather than duplicate that same field list in a second,
 * parallel config property (risking the two drifting out of sync), this authenticator derives its
 * own resolution inputs directly from {@code maps_to}/{@code kind}: every entry whose {@code kind}
 * is {@code identifier} is a Keycloak user attribute to match (also the Direct Grant POST parameter
 * name its value arrives under); exactly one entry must be {@code secret} - the password/PIN
 * parameter name.
 */
@JBossLog
@AutoService(AuthenticatorFactory.class)
public class MultiAttributePasswordDirectGrantAuthenticator
    extends AbstractMultiAttributeDirectGrantAuthenticator {
  /**
   * Must stay at or under 36 characters: Keycloak persists a flow step's authenticator in {@code
   * AUTHENTICATION_EXECUTION.AUTHENTICATOR}, which is {@code varchar(36)}. A longer id registers
   * fine and shows up in {@code /admin/serverinfo}, but adding the step to any flow fails with
   * SQLSTATE 22001 (surfacing as an opaque HTTP 500), via the console, the Admin API and realm
   * import alike.
   */
  public static final String PROVIDER_ID = "multi-attribute-password-direct";

  @Override
  public void authenticate(AuthenticationFlowContext context) {
    // Direct Grant currently gets a fresh authentication session per request, but clearing here
    // keeps the resolver lifecycle consistent and prevents a future session-reuse path from
    // inheriting an attributed user.
    context.clearUser();

    AuthenticatorConfigModel authConfig = context.getAuthenticatorConfig();
    List<String> mapsTos = Utils.getMultivalueString(authConfig, CONFIG_MAPS_TO, List.of());
    List<String> kinds = Utils.getMultivalueString(authConfig, CONFIG_KIND, List.of());

    if (mapsTos.isEmpty() || mapsTos.size() != kinds.size()) {
      // Logged at ERROR: a static misconfiguration, not a one-off bad request - every Direct
      // Grant attempt through this authenticator config fails until an admin fixes it, so it
      // needs to stand out clearly in production monitoring. IVR callers have no client-side way
      // to report the actual cause, so the config alias here is the only lead an operator has.
      log.errorv(
          "authenticate(): misconfigured - maps_to/kind missing or count mismatch, realm={0},"
              + " authenticatorConfig={1}",
          context.getRealm().getName(), configAlias(authConfig));
      fail(context);
      return;
    }

    List<String> matchAttributes = new ArrayList<>();
    String passwordField = null;
    int secretCount = 0;
    for (int i = 0; i < mapsTos.size(); i++) {
      if (KIND_SECRET.equalsIgnoreCase(kinds.get(i))) {
        secretCount++;
        passwordField = mapsTos.get(i);
      } else {
        matchAttributes.add(mapsTos.get(i));
      }
    }
    if (secretCount != 1 || matchAttributes.isEmpty()) {
      log.errorv(
          "authenticate(): misconfigured - config must declare exactly one 'secret' kind entry"
              + " ({0} found) and at least one 'identifier' entry, realm={1},"
              + " authenticatorConfig={2}",
          secretCount, context.getRealm().getName(), configAlias(authConfig));
      fail(context);
      return;
    }

    MultivaluedMap<String, String> formData = context.getHttpRequest().getDecodedFormParameters();
    Map<String, String> submittedValues =
        collectSubmittedValues(authConfig, matchAttributes, formData);
    String password = formData.getFirst(passwordField);

    MultiAttributeCredentialResolver.ThrottleConfig throttleConfig =
        Utils.getThrottleConfig(authConfig);
    MultiAttributeCredentialResolver.MatchPolicy matchPolicy = Utils.getMatchPolicy(authConfig);
    MultiAttributeCredentialResolver.Resolution result =
        MultiAttributeCredentialResolver.resolveAuthenticatedUser(
            context.getSession(),
            context.getRealm(),
            matchAttributes,
            submittedValues,
            password,
            throttleConfig,
            matchPolicy,
            authConfig);

    // Set even on failure/lockout, before signaling the outcome - Keycloak's brute-force
    // accounting (DefaultAuthenticationFlow -> AuthenticationProcessor.logFailure()) only fires
    // for a user set on the authentication session, same as the standard ValidateUsername.
    result.attributableUser().ifPresent(context::setUser);

    if (result.authenticatedUser().isPresent()) {
      // Keycloak 26.7 clears a user's brute-force failures after a login only when the login
      // recorded a counted credential type, so name the password, as ValidatePassword does.
      context.success(PasswordCredentialModel.TYPE);
    } else if (result.lockoutState() != MultiAttributeCredentialResolver.LockoutState.NONE) {
      lockedOut(context, result.lockoutState());
    } else {
      fail(context);
    }
  }

  /**
   * Mirrors the stock {@code ValidateUsername} Direct Grant authenticator's brute-force handling:
   * uses {@code forceChallenge} rather than {@code failure} so the flow engine doesn't log yet
   * another failure against an account that's already locked out.
   */
  private void lockedOut(
      AuthenticationFlowContext context, MultiAttributeCredentialResolver.LockoutState state) {
    boolean permanent = state == MultiAttributeCredentialResolver.LockoutState.PERMANENT;
    context.getEvent().error(permanent ? Errors.USER_DISABLED : Errors.USER_TEMPORARILY_DISABLED);
    Response challengeResponse =
        errorResponse(
            Response.Status.BAD_REQUEST.getStatusCode(),
            "invalid_grant",
            permanent ? "Account permanently disabled" : "Account temporarily disabled");
    context.forceChallenge(challengeResponse);
  }

  @Override
  public String getDisplayType() {
    return "Multi-Attribute + Password (Direct Grant)";
  }

  @Override
  public String getReferenceCategory() {
    return PasswordCredentialModel.TYPE;
  }

  @Override
  public String getHelpText() {
    return "Authenticates a caller (e.g. via IVR) by matching one or more configured user"
        + " attributes (all must match the same user) plus a password/PIN submitted together in"
        + " a single Direct Grant request. Does not require a username.";
  }

  @Override
  public List<ProviderConfigProperty> getConfigProperties() {
    ProviderConfigProperty matchPolicy =
        new ProviderConfigProperty(
            Utils.MATCH_POLICY,
            "Multiple-candidate match policy",
            "How to resolve when more than one candidate shares the identifying attribute"
                + " value(s). REJECT_AMBIGUOUS (default, safe): only succeed if the submitted PIN"
                + " matches exactly one candidate; if it matches more than one, fail generically."
                + " FIRST_MATCH: succeed as soon as any candidate's PIN matches, without checking"
                + " the rest. WARNING: FIRST_MATCH is only secure if PINs are guaranteed unique"
                + " across every candidate this could ever match - if two candidates share a PIN,"
                + " which one authenticates is unspecified, letting one voter authenticate as"
                + " another's account. Do not enable it unless PIN uniqueness across candidates is"
                + " guaranteed.",
            ProviderConfigProperty.LIST_TYPE,
            Utils.MATCH_POLICY_DEFAULT);
    matchPolicy.setOptions(
        List.of(
            MultiAttributeCredentialResolver.MatchPolicy.REJECT_AMBIGUOUS.name(),
            MultiAttributeCredentialResolver.MatchPolicy.FIRST_MATCH.name()));

    return List.of(
        EncryptedAttributeCredential.policyProperty(),
        EncryptedAttributeCredential.attributeProperty(),
        fieldProperty(),
        maxDigitsProperty(),
        new ProviderConfigProperty(
            CONFIG_KIND,
            "Kind per field",
            "\"identifier\" or \"secret\" per field, same order. Exactly one field must be"
                + " \"secret\" (the password/PIN); the rest identify the voter and must jointly"
                + " match a single account.",
            ProviderConfigProperty.MULTIVALUED_STRING_TYPE,
            null),
        new ProviderConfigProperty(
            CONFIG_MAPS_TO,
            "Direct Grant parameter per field",
            "The grant_type=password POST parameter name each field's value arrives under, same"
                + " order. For \"identifier\" fields this is also the Keycloak user attribute"
                + " matched against; the \"secret\" field's value should normally be \"password\".",
            ProviderConfigProperty.MULTIVALUED_STRING_TYPE,
            null),
        promptKeyProperty(),
        dateFormatProperty(),
        new ProviderConfigProperty(
            Utils.MAX_CANDIDATES,
            "Max candidates per request",
            "DoS guard: once the identifier fields match more than this many enabled,"
                + " non-locked-out candidates, the request fails generically without checking any"
                + " of their PINs. Bounds the worst-case number of password hashes per request."
                + " Default: "
                + Utils.MAX_CANDIDATES_DEFAULT
                + ".",
            ProviderConfigProperty.STRING_TYPE,
            Utils.MAX_CANDIDATES_DEFAULT),
        new ProviderConfigProperty(
            Utils.TUPLE_MAX_FAILURES,
            "Max failures per identifier-value combination",
            "DoS guard: failures allowed for a single submitted combination of identifier values"
                + " (e.g. one date of birth) within the failure window below, before further"
                + " attempts against it are rejected without any user lookup. Default: "
                + Utils.TUPLE_MAX_FAILURES_DEFAULT
                + ".",
            ProviderConfigProperty.STRING_TYPE,
            Utils.TUPLE_MAX_FAILURES_DEFAULT),
        new ProviderConfigProperty(
            Utils.TUPLE_FAILURE_WINDOW_SECONDS,
            "Failure window (seconds)",
            "Rolling window the failure count above applies over; each new failure against the"
                + " same identifier-value combination resets the window. Default: "
                + Utils.TUPLE_FAILURE_WINDOW_SECONDS_DEFAULT
                + ".",
            ProviderConfigProperty.STRING_TYPE,
            Utils.TUPLE_FAILURE_WINDOW_SECONDS_DEFAULT),
        new ProviderConfigProperty(
            Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS,
            "Max user-store rows per identifier lookup",
            "DoS guard: hard ceiling on rows the user store may return for the combined query"
                + " across every identifier field - bounds worst-case database/memory cost,"
                + " separately from the (much tighter) max candidates guard above, which bounds"
                + " PIN-hash cost. Since all identifier fields are ANDed together in one query, the"
                + " rows returned are always the true multi-field match, so this ceiling can only"
                + " ever discard results in a genuinely pathological case (more true combined"
                + " matches than the ceiling) - keep it well above the largest realistic combined"
                + " match count you'd expect a legitimate voter lookup to produce. Default: "
                + Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT
                + ".",
            ProviderConfigProperty.STRING_TYPE,
            Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT),
        Utils.sharedCandidateFailurePolicyProperty(),
        matchPolicy);
  }

  @Override
  public String getId() {
    return PROVIDER_ID;
  }
}
