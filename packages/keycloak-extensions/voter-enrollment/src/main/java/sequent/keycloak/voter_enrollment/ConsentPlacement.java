// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.voter_enrollment;

import com.fasterxml.jackson.core.JsonProcessingException;
import com.fasterxml.jackson.core.StreamReadFeature;
import com.fasterxml.jackson.databind.DeserializationFeature;
import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.json.JsonMapper;
import com.fasterxml.jackson.databind.node.ObjectNode;
import java.io.IOException;
import java.util.HashSet;
import java.util.Iterator;
import java.util.Locale;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.TreeMap;
import java.util.regex.Pattern;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.FormContext;
import org.keycloak.models.AuthenticationExecutionModel;
import org.keycloak.models.RealmModel;
import org.keycloak.theme.Theme;
import org.keycloak.userprofile.UserProfileProvider;
import sequent.keycloak.authenticator.EnrollmentDocumentPolicy;

/**
 * The opt-in that shows the Email channel's enrollment consent, with an approved notice, just
 * before the registration form's submit button instead of under the channel choice.
 *
 * <p>Off unless every condition holds: the authenticator's {@link
 * DeferredRegistrationUserCreation#MESSAGING_CONSENT_PLACEMENT} is {@link Placement#BEFORE_SUBMIT};
 * the form is an enrollment (REGISTRATION mode with the channel choice, on a registration route);
 * the form carries no terms of service in any form; and the realm attribute {@link
 * #REALM_ATTRIBUTE} holds approved text, in the exact shape {@link #approved} reads, for the
 * current enrollment consent version, in every configured language. Non-Email channels keep their
 * consent in place.
 *
 * <p>Only the presentation changes. The consent keeps its field, value and version, the server
 * still requires it, and it is recorded as before. Nothing here checks it for the voter.
 */
@JBossLog
public final class ConsentPlacement {

  private ConsentPlacement() {}

  /** Where the authenticator shows Email's consent. */
  public enum Placement {
    INLINE,
    BEFORE_SUBMIT
  }

  /**
   * Admin-only realm attribute with the approved text, for example: {@code {"scope":
   * "TRANSACTIONAL", "consentVersion": "1", "notice": {"en": "..."}, "consentLabel": {"en":
   * "..."}}}. Each language needs both texts.
   */
  public static final String REALM_ATTRIBUTE = "sequent.message-consent-placement";

  /** The form attribute context.ftl bridges to the page's messagingConsentPlacement. */
  public static final String FORM_ATTRIBUTE = "messagingConsentPlacementJson";

  /** What the approved consent covers: the only scope that may move. */
  public static final String TRANSACTIONAL = "TRANSACTIONAL";

  // Keycloak's terms acceptance on the registration form, and the profile field some realms use.
  static final String TERMS_FORM_ACTION = "registration-terms-and-conditions";
  private static final Set<String> LEGACY_CAPTCHA_ACTIONS =
      Set.of("registration-recaptcha-action", "registration-recaptcha-enterprise");
  static final String VOTING_THEME = "sequent-ui-voting";
  static final String TERMS_PROFILE_ATTRIBUTE = "termsOfService";

  static final int MAX_ATTRIBUTE_LENGTH = 16_384;
  static final int MAX_LANGUAGES = 16;
  static final int MAX_TEXT_LENGTH = 2_000;

  private static final Set<String> KEYS =
      Set.of("scope", "consentVersion", "notice", "consentLabel");
  private static final Pattern LANGUAGE_TAG = Pattern.compile("[a-z]{2,3}(-[A-Za-z0-9]{2,8}){0,2}");

  private static final JsonMapper MAPPER =
      JsonMapper.builder()
          .enable(StreamReadFeature.STRICT_DUPLICATE_DETECTION)
          .enable(DeserializationFeature.FAIL_ON_TRAILING_TOKENS)
          .build();

  /** Approved text for one consent version, by language tag. */
  record Approved(
      String consentVersion, Map<String, String> notice, Map<String, String> consentLabel) {}

  /**
   * The page's opt-in as JSON, or empty to keep the consent where it is.
   *
   * @param context the registration form being built
   * @param configMap the authenticator's configuration
   */
  static Optional<String> forPage(FormContext context, Map<String, String> configMap) {
    return expresslyOptedIn(context, configMap) && termsAvailability(context) == Terms.ABSENT
        ? approvedForPage(context).flatMap(ConsentPlacement::toJson)
        : Optional.empty();
  }

  /** An explicitly opted-in registration cannot proceed without its replacement disclosure. */
  static boolean missingRequiredNotice(FormContext context, Map<String, String> configMap) {
    if (!expresslyOptedIn(context, configMap)) {
      return false;
    }
    return switch (termsAvailability(context)) {
      case PRESENT -> false;
      case ABSENT -> approvedForPage(context).isEmpty();
      case UNKNOWN -> true;
    };
  }

  private static boolean expresslyOptedIn(FormContext context, Map<String, String> configMap) {
    return Placement.BEFORE_SUBMIT
            .name()
            .equals(configMap.get(DeferredRegistrationUserCreation.MESSAGING_CONSENT_PLACEMENT))
        && DeferredRegistrationUserCreation.FormMode.REGISTRATION
            .getValue()
            .equals(configMap.get(DeferredRegistrationUserCreation.FORM_MODE))
        && DeferredRegistrationUserCreation.formChannelChoice(configMap)
            == EnrollmentChannels.ChannelChoicePolicy.OTP_CHANNELS
        && EnrollmentDocumentPolicy.isRegistrationRoute(context.getUriInfo());
  }

  private static Optional<Approved> approvedForPage(FormContext context) {
    RealmModel realm = context.getRealm();
    Optional<Approved> approved =
        approved(realm.getAttribute(REALM_ATTRIBUTE), EnrollmentChannels.consentVersion(realm));
    if (approved.isEmpty()
        || !supportsNoticeRenderer(context)
        || context.getSession().getContext() == null) {
      return Optional.empty();
    }
    Locale current = context.getSession().getContext().resolveLocale(context.getUser());
    Set<String> available = approved.get().notice().keySet();
    if (current == null || !available.contains(current.toLanguageTag())) {
      return Optional.empty();
    }
    String defaultLocale = realm.getDefaultLocale();
    if (!available.contains(defaultLocale == null || defaultLocale.isBlank() ? "en" : defaultLocale)
        || (realm.isInternationalizationEnabled()
            && !realm.getSupportedLocalesStream().allMatch(available::contains))) {
      return Optional.empty();
    }
    return approved;
  }

  // The React registration renderer alone displays this notice. It falls back to the old theme
  // on CAPTCHA, so an explicit notice-only opt-in must refuse that unsupported configuration.
  private static boolean supportsNoticeRenderer(FormContext context) {
    var session = context.getSession();
    if (session == null || session.theme() == null) {
      return false;
    }
    try {
      var theme = session.theme().getTheme(Theme.Type.LOGIN);
      if (theme == null || !VOTING_THEME.equals(theme.getName())) {
        return false;
      }
    } catch (IOException e) {
      return false;
    }
    String flow = context.getExecution().getParentFlow();
    return context
        .getRealm()
        .getAuthenticationExecutionsStream(flow)
        .noneMatch(
            step ->
                step.getAuthenticator() != null
                    && LEGACY_CAPTCHA_ACTIONS.contains(step.getAuthenticator())
                    && step.getRequirement() != AuthenticationExecutionModel.Requirement.DISABLED);
  }

  /**
   * Whether the form may carry terms of service: Keycloak's terms acceptance in the same form flow
   * (unless disabled) or a termsOfService profile field. Those terms stay as they are, checked by
   * the server, and the consent stays beside the channel choice so the form never shows two
   * competing statements before its submit button. When it cannot tell, an explicitly opted-in form
   * must fail closed.
   */
  private enum Terms {
    PRESENT,
    ABSENT,
    UNKNOWN
  }

  private static Terms termsAvailability(FormContext context) {
    RealmModel realm = context.getRealm();
    AuthenticationExecutionModel execution = context.getExecution();
    if (realm == null || execution == null || execution.getParentFlow() == null) {
      return Terms.UNKNOWN;
    }
    boolean termsAction =
        realm
            .getAuthenticationExecutionsStream(execution.getParentFlow())
            .anyMatch(
                step ->
                    TERMS_FORM_ACTION.equals(step.getAuthenticator())
                        && step.getRequirement()
                            != AuthenticationExecutionModel.Requirement.DISABLED);
    if (termsAction) {
      return Terms.PRESENT;
    }
    UserProfileProvider profiles =
        context.getSession() == null
            ? null
            : context.getSession().getProvider(UserProfileProvider.class);
    var profileConfig = profiles == null ? null : profiles.getConfiguration();
    if (profileConfig == null || profileConfig.getAttributes() == null) {
      return Terms.UNKNOWN;
    }
    var fields = profileConfig.getAttributes();
    if (fields.stream()
        .anyMatch(field -> field != null && TERMS_PROFILE_ATTRIBUTE.equals(field.getName()))) {
      return Terms.PRESENT;
    }
    return fields.stream().anyMatch(field -> field == null) ? Terms.UNKNOWN : Terms.ABSENT;
  }

  /**
   * Reads the realm attribute. Absent, too long, malformed, with any other key or scope, for
   * another consent version, or with a language lacking either text: empty.
   */
  static Optional<Approved> approved(String raw, String currentConsentVersion) {
    if (raw == null || raw.isBlank()) {
      return Optional.empty();
    }
    if (raw.length() > MAX_ATTRIBUTE_LENGTH) {
      log.warnv(
          "{0} is longer than {1} characters; ignored", REALM_ATTRIBUTE, MAX_ATTRIBUTE_LENGTH);
      return Optional.empty();
    }
    JsonNode root;
    try {
      root = MAPPER.readTree(raw);
    } catch (JsonProcessingException e) {
      // Never log the text itself.
      log.warnv("{0} is not valid JSON; ignored", REALM_ATTRIBUTE);
      return Optional.empty();
    }
    if (!(root instanceof ObjectNode object) || !keys(object).equals(KEYS)) {
      log.warnv("{0} must have exactly the keys {1}; ignored", REALM_ATTRIBUTE, KEYS);
      return Optional.empty();
    }
    JsonNode scope = object.get("scope");
    JsonNode version = object.get("consentVersion");
    if (!scope.isTextual() || !TRANSACTIONAL.equals(scope.textValue())) {
      log.warnv("{0} must declare scope {1}; ignored", REALM_ATTRIBUTE, TRANSACTIONAL);
      return Optional.empty();
    }
    if (!version.isTextual()
        || currentConsentVersion == null
        || currentConsentVersion.isBlank()
        || !currentConsentVersion.equals(version.textValue())) {
      log.warnv(
          "{0} was approved for another consent version than the current one; ignored",
          REALM_ATTRIBUTE);
      return Optional.empty();
    }
    Optional<Map<String, String>> notice = texts(object.get("notice"));
    Optional<Map<String, String>> label = texts(object.get("consentLabel"));
    if (notice.isEmpty()
        || label.isEmpty()
        || !notice.get().keySet().equals(label.get().keySet())) {
      log.warnv(
          "{0} needs a notice and a consent label for each language, each nonblank text of at"
              + " most {1} characters, in at most {2} languages; ignored",
          REALM_ATTRIBUTE, MAX_TEXT_LENGTH, MAX_LANGUAGES);
      return Optional.empty();
    }
    return Optional.of(new Approved(version.textValue(), notice.get(), label.get()));
  }

  private static Set<String> keys(ObjectNode object) {
    Set<String> keys = new HashSet<>();
    object.fieldNames().forEachRemaining(keys::add);
    return keys;
  }

  private static Optional<Map<String, String>> texts(JsonNode node) {
    if (!(node instanceof ObjectNode object) || object.isEmpty() || object.size() > MAX_LANGUAGES) {
      return Optional.empty();
    }
    Map<String, String> texts = new TreeMap<>();
    Iterator<Map.Entry<String, JsonNode>> fields = object.fields();
    while (fields.hasNext()) {
      Map.Entry<String, JsonNode> field = fields.next();
      JsonNode value = field.getValue();
      if (!LANGUAGE_TAG.matcher(field.getKey()).matches()
          || !value.isTextual()
          || !isText(value.textValue())) {
        return Optional.empty();
      }
      texts.put(field.getKey(), value.textValue());
    }
    return Optional.of(Map.copyOf(texts));
  }

  // Nonblank, bounded, and no control characters but line breaks.
  private static boolean isText(String text) {
    return !text.isBlank()
        && text.length() <= MAX_TEXT_LENGTH
        && text.codePoints().noneMatch(c -> Character.isISOControl(c) && c != '\n');
  }

  /** The page's shape of the opt-in (KcContext's MessagingConsentPlacement). */
  static Optional<String> toJson(Approved approved) {
    ObjectNode placement = MAPPER.createObjectNode();
    placement.put("beforeSubmit", true);
    placement.put("scope", TRANSACTIONAL);
    placement.put("consentVersion", approved.consentVersion());
    ObjectNode notice = placement.putObject("notice");
    new TreeMap<>(approved.notice()).forEach(notice::put);
    ObjectNode label = placement.putObject("consentLabel");
    new TreeMap<>(approved.consentLabel()).forEach(label::put);
    try {
      return Optional.of(MAPPER.writeValueAsString(placement));
    } catch (JsonProcessingException e) {
      return Optional.empty();
    }
  }
}
