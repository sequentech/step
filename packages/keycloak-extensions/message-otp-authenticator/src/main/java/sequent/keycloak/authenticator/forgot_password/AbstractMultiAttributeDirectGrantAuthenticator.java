// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.authentication.authenticators.directgrant.AbstractDirectGrantAuthenticator;
import org.keycloak.events.Errors;
import org.keycloak.models.AuthenticationExecutionModel.Requirement;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.provider.ProviderConfigProperty;

/**
 * Direct Grant (e.g. IVR) counterpart of {@link AbstractMultiAttributeFormAuthenticator}: the
 * values arrive as {@code grant_type=password} parameters, described by the {@code field}/{@code
 * max_digits}/{@code kind}/{@code maps_to}/{@code prompt_key} properties that the {@code
 * ivr-config-provider} module's {@code IvrConfigResourceProvider} reads generically to describe
 * each DTMF collection step to the IVR Lambda - see that module for the full contract. Every entry
 * whose {@code kind} is {@code identifier} is a Keycloak user attribute to match, and also the
 * parameter name its value arrives under.
 */
public abstract class AbstractMultiAttributeDirectGrantAuthenticator
    extends AbstractDirectGrantAuthenticator {
  /**
   * Config keys read by {@code ivr-config-provider}'s {@code Constants} - kept in sync manually
   * since the two modules intentionally don't share a compile-time dependency.
   */
  public static final String CONFIG_FIELD = "field";

  public static final String CONFIG_MAX_DIGITS = "max_digits";
  public static final String CONFIG_KIND = "kind";
  public static final String CONFIG_MAPS_TO = "maps_to";
  public static final String CONFIG_PROMPT_KEY = "prompt_key";

  /**
   * Authenticator-internal only - not part of the {@code ivr-config-provider} contract, so it's not
   * subject to that module's strict field-count validation. Optional, {@code ##}-separated, aligned
   * by index with the {@code identifier}-kind fields in the order they appear (i.e. with {@code
   * matchAttributes}, not the full field list) - e.g. {@code "MMDDYYYY"} for the raw digit order
   * IVR DTMF collection uses for a date. Missing/blank entries mean "no normalization" for that
   * field.
   */
  public static final String CONFIG_DATE_FORMAT = "date_format";

  public static final String KIND_IDENTIFIER = "identifier";
  public static final String KIND_SECRET = "secret";

  public static final Requirement[] REQUIREMENT_CHOICES = {Requirement.REQUIRED};

  /**
   * Normalizes date-typed identifier values from the raw digit order the IVR Lambda collects (per
   * the optional {@link #CONFIG_DATE_FORMAT} config, aligned by index with {@code matchAttributes})
   * into the canonical {@code YYYY-MM-DD} storage format - see {@link Utils#normalizeDate}. Without
   * this, IVR-collected digits in any order other than YYYY-MM-DD never match a stored value.
   */
  protected Map<String, String> collectSubmittedValues(
      AuthenticatorConfigModel authConfig,
      List<String> matchAttributes,
      MultivaluedMap<String, String> formData) {
    List<String> dateFormats = Utils.getMultivalueString(authConfig, CONFIG_DATE_FORMAT, List.of());
    Map<String, String> submittedValues = new HashMap<>();
    for (int i = 0; i < matchAttributes.size(); i++) {
      String attribute = matchAttributes.get(i);
      String rawValue = formData.getFirst(attribute);
      String format = i < dateFormats.size() ? dateFormats.get(i) : "";
      if (format != null && !format.isBlank()) {
        rawValue = Utils.normalizeDate(rawValue, format);
      }
      submittedValues.put(attribute, rawValue);
    }
    return submittedValues;
  }

  /**
   * The admin-visible config alias (e.g. as shown next to the flow step in the Admin Console), or a
   * placeholder when no config is attached - the only way a log line can point an operator at which
   * specific authenticator config to fix, since a realm can have more than one.
   */
  protected static String configAlias(AuthenticatorConfigModel authConfig) {
    return authConfig == null || authConfig.getAlias() == null ? "(none)" : authConfig.getAlias();
  }

  protected void fail(AuthenticationFlowContext context) {
    fail(context, Errors.INVALID_USER_CREDENTIALS);
  }

  /**
   * The same response as {@link #fail(AuthenticationFlowContext)}, logged as {@code eventError}.
   */
  protected void fail(AuthenticationFlowContext context, String eventError) {
    context.getEvent().error(eventError);
    Response challengeResponse =
        errorResponse(
            Response.Status.BAD_REQUEST.getStatusCode(),
            "invalid_grant",
            "Invalid user credentials");
    context.failure(AuthenticationFlowError.INVALID_USER, challengeResponse);
  }

  protected static ProviderConfigProperty fieldProperty() {
    return new ProviderConfigProperty(
        CONFIG_FIELD,
        "IVR field labels",
        "One label per collected field, in order (e.g. dob, pin). Shown to the IVR Lambda"
            + " only, not used for resolution.",
        ProviderConfigProperty.MULTIVALUED_STRING_TYPE,
        null);
  }

  protected static ProviderConfigProperty maxDigitsProperty() {
    return new ProviderConfigProperty(
        CONFIG_MAX_DIGITS,
        "Max digits per field",
        "Maximum DTMF digits per field, same order as the other field lists (e.g. 8).",
        ProviderConfigProperty.MULTIVALUED_STRING_TYPE,
        null);
  }

  protected static ProviderConfigProperty promptKeyProperty() {
    return new ProviderConfigProperty(
        CONFIG_PROMPT_KEY,
        "IVR prompt key per field (optional)",
        "Overrides the IVR Lambda's default prompt key per field, same order. Leave empty to"
            + " use the Lambda's well-known defaults.",
        ProviderConfigProperty.MULTIVALUED_STRING_TYPE,
        null);
  }

  protected static ProviderConfigProperty dateFormatProperty() {
    return new ProviderConfigProperty(
        CONFIG_DATE_FORMAT,
        "Date format per identifier field (optional)",
        "For date-valued identifier fields only (e.g. a date of birth collected as raw DTMF"
            + " digits): the digit order the IVR Lambda collects it in, e.g. \"MMDDYYYY\"."
            + " Aligned by index with the identifier fields only (not the secret field) -"
            + " leave an entry empty for identifier fields that aren't dates. Normalizes into"
            + " the canonical YYYY-MM-DD storage format before matching.",
        ProviderConfigProperty.MULTIVALUED_STRING_TYPE,
        null);
  }

  @Override
  public boolean requiresUser() {
    return false;
  }

  @Override
  public boolean configuredFor(KeycloakSession session, RealmModel realm, UserModel user) {
    return true;
  }

  @Override
  public void setRequiredActions(KeycloakSession session, RealmModel realm, UserModel user) {}

  @Override
  public boolean isUserSetupAllowed() {
    return false;
  }

  @Override
  public boolean isConfigurable() {
    return true;
  }

  @Override
  public Requirement[] getRequirementChoices() {
    return REQUIREMENT_CHOICES;
  }
}
