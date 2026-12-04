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
import java.util.Collection;
import java.util.HashSet;
import java.util.Iterator;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.TreeMap;
import java.util.regex.Pattern;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.FormContext;
import org.keycloak.models.AuthenticationExecutionModel;
import org.keycloak.models.RealmModel;
import org.keycloak.userprofile.UserProfileProvider;
import sequent.keycloak.authenticator.EnrollmentDocumentPolicy;
import sequent.keycloak.authenticator.messaging.MessageChannel;

/**
 * The opt-in that shows the Email channel's enrollment consent, with an approved notice, just
 * before the registration form's submit button instead of under the channel choice.
 *
 * <p>Off unless every condition holds: the authenticator's {@link
 * DeferredRegistrationUserCreation#MESSAGING_CONSENT_PLACEMENT} is {@link Placement#BEFORE_SUBMIT};
 * the form is an enrollment (REGISTRATION mode with the channel choice, on a registration route);
 * some Post offers Email; the form carries no terms of service in any form; and the realm attribute
 * {@link #REALM_ATTRIBUTE} holds approved text, in the exact shape {@link #approved} reads, for the
 * current enrollment consent version. Anything else keeps the consent where it is.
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
   * @param eventChannels every channel some Post offers for codes
   */
  static Optional<String> forPage(
      FormContext context, Map<String, String> configMap, Collection<String> eventChannels) {
    if (!Placement.BEFORE_SUBMIT
            .name()
            .equals(configMap.get(DeferredRegistrationUserCreation.MESSAGING_CONSENT_PLACEMENT))
        || !DeferredRegistrationUserCreation.FormMode.REGISTRATION
            .getValue()
            .equals(configMap.get(DeferredRegistrationUserCreation.FORM_MODE))
        || DeferredRegistrationUserCreation.formChannelChoice(configMap)
            != EnrollmentChannels.ChannelChoicePolicy.OTP_CHANNELS
        || eventChannels == null
        || !eventChannels.contains(MessageChannel.EMAIL.name())
        || !EnrollmentDocumentPolicy.isRegistrationRoute(context.getUriInfo())
        || termsMayBeOnForm(context)) {
      return Optional.empty();
    }
    RealmModel realm = context.getRealm();
    return approved(realm.getAttribute(REALM_ATTRIBUTE), EnrollmentChannels.consentVersion(realm))
        .flatMap(ConsentPlacement::toJson);
  }

  /**
   * Whether the form may carry terms of service: Keycloak's terms acceptance in the same form flow
   * (unless disabled) or a termsOfService profile field. Those terms stay as they are, checked by
   * the server, and the consent stays beside the channel choice so the form never shows two
   * competing statements before its submit button. When it can't tell, it assumes they are there.
   */
  static boolean termsMayBeOnForm(FormContext context) {
    RealmModel realm = context.getRealm();
    AuthenticationExecutionModel execution = context.getExecution();
    if (realm == null || execution == null || execution.getParentFlow() == null) {
      return true;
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
      return true;
    }
    UserProfileProvider profiles =
        context.getSession() == null
            ? null
            : context.getSession().getProvider(UserProfileProvider.class);
    var profileConfig = profiles == null ? null : profiles.getConfiguration();
    return profileConfig == null || profileConfig.getAttribute(TERMS_PROFILE_ATTRIBUTE) != null;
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
