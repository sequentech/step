// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import com.google.auto.service.AutoService;
import jakarta.ws.rs.core.MultivaluedMap;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticatorFactory;
import org.keycloak.events.Errors;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.provider.ProviderConfigProperty;

/**
 * Direct Grant (e.g. IVR) counterpart of {@link MultiAttributeIdentifyAuthenticator}: identifies a
 * caller from one or more attributes, with no username and no secret. Every configured field must
 * be of kind {@code identifier}. It only sets the user, so the Direct Grant flow needs a later step
 * that checks a credential (for example Keycloak's {@code direct-grant-validate-password} or {@code
 * direct-grant-validate-otp}); without one, a token is issued on these values alone.
 */
@JBossLog
@AutoService(AuthenticatorFactory.class)
public class MultiAttributeIdentifyDirectGrantAuthenticator
    extends AbstractMultiAttributeDirectGrantAuthenticator {
  /** At most 36 characters - see {@link MultiAttributePasswordDirectGrantAuthenticator}. */
  public static final String PROVIDER_ID = "multi-attribute-identify-direct";

  @Override
  public void authenticate(AuthenticationFlowContext context) {
    context.clearUser();

    AuthenticatorConfigModel authConfig = context.getAuthenticatorConfig();
    List<String> mapsTos = Utils.getMultivalueString(authConfig, CONFIG_MAPS_TO, List.of());
    List<String> kinds = Utils.getMultivalueString(authConfig, CONFIG_KIND, List.of());

    boolean onlyIdentifiers =
        kinds.stream().allMatch(kind -> KIND_IDENTIFIER.equalsIgnoreCase(kind.trim()));
    if (mapsTos.isEmpty() || mapsTos.size() != kinds.size() || !onlyIdentifiers) {
      log.errorv(
          "authenticate(): misconfigured - maps_to/kind missing, count mismatch or a kind other"
              + " than ''identifier'', realm={0}, authenticatorConfig={1}",
          context.getRealm().getName(), configAlias(authConfig));
      fail(context);
      return;
    }

    MultivaluedMap<String, String> formData = context.getHttpRequest().getDecodedFormParameters();
    Map<String, String> submittedValues = collectSubmittedValues(authConfig, mapsTos, formData);

    MultiAttributeCredentialResolver.Resolution result =
        resolveIdentifiedUser(
            context.getSession(),
            context.getRealm(),
            mapsTos,
            submittedValues,
            Utils.getThrottleConfig(authConfig),
            Utils.getSourceThrottleConfig(
                authConfig, Utils.DIRECT_GRANT_SOURCE_MAX_FAILURES_DEFAULT),
            MultiAttributeIdentifyAuthenticator.sourceAddress(context.getSession()));

    if (result.authenticatedUser().isPresent()) {
      context.setUser(result.authenticatedUser().get());
      context.success();
      return;
    }
    // A lockout gets the same response as any other failure: reporting it would confirm that these
    // values identify an account.
    fail(
        context,
        switch (result.lockoutState()) {
          case PERMANENT -> Errors.USER_DISABLED;
          case TEMPORARY -> Errors.USER_TEMPORARILY_DISABLED;
          case NONE -> Errors.INVALID_USER_CREDENTIALS;
        });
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
    return "Multi-Attribute User Identification (Direct Grant)";
  }

  @Override
  public String getHelpText() {
    return "Identifies a caller (e.g. via IVR) by matching one or more configured user attributes"
        + " (all must match the same user), without a username or secret. It does not"
        + " authenticate: add a Direct Grant step that checks a credential after it, or tokens are"
        + " issued on these values alone.";
  }

  @Override
  public List<ProviderConfigProperty> getConfigProperties() {
    List<ProviderConfigProperty> properties = new ArrayList<>();
    properties.add(fieldProperty());
    properties.add(maxDigitsProperty());
    properties.add(
        new ProviderConfigProperty(
            CONFIG_KIND,
            "Kind per field",
            "\"identifier\" for every field, same order: together they must match a single"
                + " account. Secrets are collected by the credential step that follows.",
            ProviderConfigProperty.MULTIVALUED_STRING_TYPE,
            null));
    properties.add(
        new ProviderConfigProperty(
            CONFIG_MAPS_TO,
            "Direct Grant parameter per field",
            "The grant_type=password POST parameter name each field's value arrives under, same"
                + " order. This is also the Keycloak user attribute matched against.",
            ProviderConfigProperty.MULTIVALUED_STRING_TYPE,
            null));
    properties.add(promptKeyProperty());
    properties.add(dateFormatProperty());
    properties.add(AbstractMultiAttributeFormAuthenticator.tupleMaxFailuresProperty());
    properties.add(AbstractMultiAttributeFormAuthenticator.tupleFailureWindowProperty());
    properties.addAll(
        Utils.sourceThrottleProperties(Utils.DIRECT_GRANT_SOURCE_MAX_FAILURES_DEFAULT));
    properties.add(MultiAttributeIdentifyAuthenticator.maxAttributeLookupResultsProperty());
    return properties;
  }
}
