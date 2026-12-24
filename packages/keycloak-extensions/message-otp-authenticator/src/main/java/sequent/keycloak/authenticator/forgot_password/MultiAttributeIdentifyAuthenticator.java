// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import com.google.auto.service.AutoService;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.Authenticator;
import org.keycloak.authentication.AuthenticatorFactory;
import org.keycloak.common.ClientConnection;
import org.keycloak.events.Errors;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.provider.ProviderConfigProperty;

/**
 * Identifies a user by matching one or more configured user attributes against submitted form
 * values, all against the same user, with no username and no password. Like Keycloak's own Username
 * Form, it only sets the user: authentication is left to the steps that follow it in the flow (an
 * OTP, a security question, a password). Without one, a user is logged in on the attribute values
 * alone.
 *
 * <p>Succeeds only when exactly one enabled, non-locked-out user matches. Every other outcome shows
 * the same generic error, and no failure is charged to any account - see {@link
 * MultiAttributeCredentialResolver#resolveIdentifiedUser}.
 */
@AutoService(AuthenticatorFactory.class)
public class MultiAttributeIdentifyAuthenticator extends AbstractMultiAttributeFormAuthenticator {
  public static final String PROVIDER_ID = "multi-attribute-identify-form";
  public static final MultiAttributeIdentifyAuthenticator SINGLETON =
      new MultiAttributeIdentifyAuthenticator();

  @Override
  public void action(AuthenticationFlowContext context) {
    MultivaluedMap<String, String> formData = context.getHttpRequest().getDecodedFormParameters();
    if (formData.containsKey("cancel")) {
      context.cancelLogin();
      return;
    }

    List<String> matchAttributes = configuredMatchAttributes(context);
    Map<String, String> submittedValues =
        collectSubmittedValues(context.getSession(), matchAttributes, formData);
    Set<String> optionalAttributes = optionalAttributes(context, matchAttributes);
    List<String> attributesToMatch =
        effectiveMatchAttributes(matchAttributes, submittedValues, optionalAttributes);

    MultiAttributeCredentialResolver.Resolution result =
        resolveIdentifiedUser(
            context.getSession(),
            context.getRealm(),
            attributesToMatch,
            submittedValues,
            Utils.getThrottleConfig(context.getAuthenticatorConfig()),
            Utils.getSourceThrottleConfig(context.getAuthenticatorConfig()),
            sourceAddress(context.getSession()));

    if (result.authenticatedUser().isPresent()) {
      // Selected only on a match: since 26.8.3 Keycloak doesn't let the session's user be changed
      // or cleared without restarting the flow. If an earlier step selected somebody else, this
      // fails as a USER_CONFLICT, as Keycloak's Username Form does.
      context.setUser(result.authenticatedUser().get());
      // No credential type: nothing was verified, so this must not clear the user's brute-force
      // failures the way a password login does.
      context.success();
      return;
    }

    context
        .getEvent()
        .error(
            switch (result.lockoutState()) {
              case PERMANENT -> Errors.USER_DISABLED;
              case TEMPORARY -> Errors.USER_TEMPORARILY_DISABLED;
              case NONE -> Errors.USER_NOT_FOUND;
            });
    Response challengeResponse = challenge(context, formData, INVALID_CREDENTIALS_MESSAGE);
    // forceChallenge: no failure is logged against anyone, because none can be attributed - see
    // MultiAttributeCredentialResolver#resolveIdentifiedUser.
    context.forceChallenge(challengeResponse);
    forgetAttemptedUsername(context);
  }

  protected MultiAttributeCredentialResolver.Resolution resolveIdentifiedUser(
      KeycloakSession session,
      RealmModel realm,
      List<String> matchAttributes,
      Map<String, String> submittedValues,
      MultiAttributeCredentialResolver.ThrottleConfig throttleConfig,
      MultiAttributeCredentialResolver.SourceThrottleConfig sourceThrottleConfig,
      String sourceAddress) {
    return MultiAttributeCredentialResolver.resolveIdentifiedUser(
        session,
        realm,
        matchAttributes,
        submittedValues,
        throttleConfig,
        sourceThrottleConfig,
        sourceAddress);
  }

  /**
   * The client's address as Keycloak sees it, which follows the forwarding headers when Keycloak
   * runs behind a proxy configured with {@code proxy-headers}.
   */
  static String sourceAddress(KeycloakSession session) {
    if (session.getContext() == null) {
      return null;
    }
    ClientConnection connection = session.getContext().getConnection();
    return connection == null ? null : connection.getRemoteAddr();
  }

  @Override
  protected boolean hidesCredential() {
    return true;
  }

  @Override
  public Authenticator create(KeycloakSession session) {
    return SINGLETON;
  }

  @Override
  public String getId() {
    return PROVIDER_ID;
  }

  @Override
  public String getReferenceCategory() {
    return null;
  }

  @Override
  public String getDisplayType() {
    return "Multi-Attribute User Identification Form";
  }

  @Override
  public String getHelpText() {
    return "Identifies a user by matching one or more configured user attributes (all must match"
        + " the same user), without a username or password. It does not authenticate: add a step"
        + " that checks a credential after it, or users are logged in on these values alone.";
  }

  @Override
  public List<ProviderConfigProperty> getConfigProperties() {
    List<ProviderConfigProperty> properties = new ArrayList<>();
    properties.add(matchAttributesProperty());
    properties.add(tupleMaxFailuresProperty());
    properties.add(tupleFailureWindowProperty());
    properties.addAll(Utils.sourceThrottleProperties());
    properties.add(maxAttributeLookupResultsProperty());
    properties.add(existingUserSessionPolicyProperty());
    properties.add(honorUserProfileRequiredProperty());
    return properties;
  }

  static ProviderConfigProperty maxAttributeLookupResultsProperty() {
    return new ProviderConfigProperty(
        Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS,
        "Max user-store rows per attribute lookup",
        "DoS guard: hard ceiling on rows the user store may return for the combined query across"
            + " every configured attribute. Any match other than exactly one user fails, so this"
            + " only bounds the database and memory cost of a value shared by very many accounts."
            + " Default: "
            + Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT
            + ".",
        ProviderConfigProperty.STRING_TYPE,
        Utils.MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT);
  }
}
