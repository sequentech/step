// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.forgot_password;

import com.google.common.base.Strings;
import com.google.common.collect.ImmutableList;
import com.google.common.collect.Maps;
import jakarta.ws.rs.core.MultivaluedMap;
import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.net.URLEncoder;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedList;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.StringJoiner;
import lombok.experimental.UtilityClass;
import lombok.extern.jbosslog.JBossLog;
import org.apache.http.HttpResponse;
import org.apache.http.NameValuePair;
import org.apache.http.client.HttpClient;
import org.apache.http.client.entity.UrlEncodedFormEntity;
import org.apache.http.client.methods.HttpPost;
import org.apache.http.message.BasicNameValuePair;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.connections.httpclient.HttpClientProvider;
import org.keycloak.email.EmailException;
import org.keycloak.email.EmailTemplateProvider;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.provider.ProviderConfigProperty;
import org.keycloak.representations.userprofile.config.UPAttribute;
import org.keycloak.userprofile.UserProfileProvider;
import org.keycloak.util.JsonSerialization;
import sequent.keycloak.authenticator.MessageOTPAuthenticator;
import sequent.keycloak.authenticator.gateway.SmsSenderProvider;
import sequent.keycloak.authenticator.messaging.MessageReason;
import sequent.keycloak.authenticator.messaging.NoticeRecipient;

@UtilityClass
@JBossLog
public class Utils {
  public static final String USERNAME_ATTRIBUTES = "usernameAttributes";
  public static final List<String> USERNAME_ATTRIBUTES_DEFAULT =
      Collections.unmodifiableList(Arrays.asList("username"));
  public static final String MATCH_ATTRIBUTES = "matchAttributes";
  public static final List<String> MATCH_ATTRIBUTES_DEFAULT = Collections.emptyList();
  public static final String MAX_CANDIDATES = "maxCandidates";
  public static final String MAX_CANDIDATES_DEFAULT = "10";
  public static final String TUPLE_MAX_FAILURES = "tupleMaxFailures";
  public static final String TUPLE_MAX_FAILURES_DEFAULT = "10";
  public static final String TUPLE_FAILURE_WINDOW_SECONDS = "tupleFailureWindowSeconds";
  public static final String TUPLE_FAILURE_WINDOW_SECONDS_DEFAULT = "60";

  /**
   * Hard ceiling on rows pulled from the user store per configured attribute - see {@link
   * MultiAttributeCredentialResolver.ThrottleConfig#maxAttributeLookupResults}. Deliberately much
   * larger than {@link #MAX_CANDIDATES_DEFAULT}: a safety ceiling against pathological matches, not
   * a replacement for the tighter password-hash cost bound.
   */
  public static final String MAX_ATTRIBUTE_LOOKUP_RESULTS = "maxAttributeLookupResults";

  public static final String MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT = "5000";

  /**
   * Passwordless identification only: failures allowed from one client address within {@link
   * #SOURCE_FAILURE_WINDOW_SECONDS} - see {@link
   * MultiAttributeCredentialResolver#resolveIdentifiedUser}. Set high, because many legitimate
   * voters can share one address behind a campus or office NAT. {@code 0} disables it.
   */
  public static final String SOURCE_MAX_FAILURES = "sourceMaxFailures";

  public static final String SOURCE_MAX_FAILURES_DEFAULT = "50";

  /**
   * Direct Grant default: off, because a gateway such as the IVR service sends every caller's
   * attempt from its own few addresses, so a per-address limit would lock out every caller at once.
   */
  public static final String DIRECT_GRANT_SOURCE_MAX_FAILURES_DEFAULT = "0";

  public static final String SOURCE_FAILURE_WINDOW_SECONDS = "sourceFailureWindowSeconds";
  public static final String SOURCE_FAILURE_WINDOW_SECONDS_DEFAULT = "900";

  /**
   * Selects {@link MultiAttributeCredentialResolver.MatchPolicy}. Defaults to the safe {@code
   * REJECT_AMBIGUOUS} - {@code FIRST_MATCH} must only be enabled when passwords are guaranteed
   * unique across every candidate a request could match, since it authenticates as the first
   * candidate whose password matches without checking for other matches.
   */
  public static final String MATCH_POLICY = "matchPolicy";

  public static final String MATCH_POLICY_DEFAULT =
      MultiAttributeCredentialResolver.MatchPolicy.REJECT_AMBIGUOUS.name();

  /**
   * Selects {@link MultiAttributeCredentialResolver.SharedCandidateFailurePolicy}. Defaults to
   * {@code CHARGE_VIABLE_CANDIDATES}.
   */
  public static final String SHARED_CANDIDATE_FAILURE_POLICY = "sharedCandidateFailurePolicy";

  public static final String SHARED_CANDIDATE_FAILURE_POLICY_DEFAULT =
      MultiAttributeCredentialResolver.SharedCandidateFailurePolicy.CHARGE_VIABLE_CANDIDATES.name();

  /**
   * Opt-in: makes each configured {@code matchAttributes} entry's required-ness - both for the
   * rendered form and for matching itself - come from the realm's User Profile {@code required}
   * setting for that attribute, instead of every configured attribute being unconditionally
   * mandatory.
   *
   * <p>Client-side: an attribute User Profile marks required gets the HTML5 {@code required}
   * attribute (blocking submission before it reaches the server) and the register.ftl-style "*
   * Required fields" note.
   *
   * <p>Server-side: an attribute User Profile does <em>not</em> mark required becomes optional for
   * matching - handled entirely as a form-level concern in {@code
   * MultiAttributePasswordAuthenticator} (see {@code optionalAttributes}/{@code
   * effectiveMatchAttributes}), which simply omits a blank optional attribute from the list it
   * hands to {@link MultiAttributeCredentialResolver#resolveAuthenticatedUser} - the resolver
   * itself has no notion of "optional" and is unchanged. A voter may leave an optional attribute
   * blank and still match on the remaining attributes, as long as at least one configured attribute
   * has a value (an all-blank submission still fails generically, the same as today).
   *
   * <p>Disabled by default: every configured attribute stays unconditionally mandatory, exactly as
   * before this setting existed.
   */
  public static final String HONOR_USER_PROFILE_REQUIRED = "honorUserProfileRequired";

  public static final String HONOR_USER_PROFILE_REQUIRED_DEFAULT = "false";

  public final String ATTEMPTED_EMAIL = "ATTEMPTED_EMAIL";
  public final String DISABLE_PASSWORD_ATTRIBUTE = "disablePassword";
  public final String HIDE_USER_NOT_FOUND = "hideUserNotFound";
  public final String PASSWORD_CHARS = "passwordChars";
  public final String PASSWORD_CHARS_DEFAULT =
      "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789.-!¡?¿*:;&()=@#$%";
  public final String PASSWORD_LENGTH = "passwordLength";
  public final String PASSWORD_LENGTH_DEFAULT = "12";
  public final String PASSWORD_EXPIRATION_SECONDS = "passwordExpiration";
  public final String PASSWORD_EXPIRATION_SECONDS_DEFAULT = "7200";
  public final String PASSWORD_EXPIRATION_USER_ATTRIBUTE = "passwordExpirationUserAttribute";
  public final String PASSWORD_EXPIRATION_USER_ATTRIBUTE_DEFAULT =
      "sequent.read-only.expirationDate";
  public final String NEW_PASSWORD_MESSAGE_KEY = "newPassword.message.text";
  public final String NEW_PASSWORD_EMAIL_SUBJECT = "newPassword.email.subject";
  public final String NEW_PASSWORD_EMAIL_FTL = "forgot-password-send-new-password.ftl";

  public final String RECAPTCHA_G_RESPONSE = "g-recaptcha-response";
  public final String RECAPTCHA_API_JS_URL = "https://www.google.com/recaptcha/api.js";
  public final String RECAPTCHA_SITE_VERIFY_URL = "https://www.google.com/recaptcha/api/siteverify";

  public final String RECAPTCHA_ACTION_NAME_ATTRIBUTE = "recaptchaActionName";
  public final String RECAPTCHA_ACTION_NAME_ATTRIBUTE_DEFAULT = "login";
  public final String RECAPTCHA_ACTION_NAME_FORGOT_ATTRIBUTE_DEFAULT = "login";

  public final String RECAPTCHA_SITE_KEY_ATTRIBUTE = "recaptchaSiteKey";
  public final String RECAPTCHA_SITE_SECRET_ATTRIBUTE = "siteSecret";
  public final String RECAPTCHA_ENABLED_ATTRIBUTE = "recaptchaEnabled";
  public final String RECAPTCHA_MIN_SCORE_ATTRIBUTE = "recaptchaMinScore";

  public String getString(AuthenticatorConfigModel config, String configKey) {
    return getString(config, configKey, "");
  }

  public String getString(AuthenticatorConfigModel config, String configKey, String defaultValue) {
    log.debugv("getString(configKey={0}, defaultValue={1})", configKey, defaultValue);
    if (config == null) {
      log.debugv("getString(): NULL config={0}", config);
      return defaultValue;
    }

    Map<String, String> mapConfig = config.getConfig();
    if (mapConfig == null
        || !mapConfig.containsKey(configKey)
        || mapConfig.get(configKey).strip().length() == 0) {
      log.debugv("getString(): missing configuration for {0}", configKey);
      return defaultValue;
    }
    return mapConfig.get(configKey);
  }

  public List<String> getMultivalueString(
      AuthenticatorConfigModel config, String configKey, List<String> defaultValue) {
    log.debugv("getMultivalueString(configKey={0}, defaultValue={1})", configKey, defaultValue);
    if (config == null) {
      log.debugv("getMultivalueString(): NULL config={0}", config);
      return defaultValue;
    }

    Map<String, String> mapConfig = config.getConfig();
    if (mapConfig == null
        || !mapConfig.containsKey(configKey)
        || mapConfig.get(configKey).strip().length() == 0) {
      log.debugv("getMultivalueString(): missing configuration for {0}", configKey);
      return defaultValue;
    }

    log.debugv("getMultivalueString(): value={0}", mapConfig.get(configKey));

    return Arrays.asList(mapConfig.get(configKey).split("##"));
  }

  public int getInt(AuthenticatorConfigModel config, String configKey, String defaultValue) {
    log.debugv("getInt(configKey={0}, defaultValue={1})", configKey, defaultValue);
    if (config == null) {
      log.debugv("getInt(): NULL config={0}", config);
      return Integer.parseInt(defaultValue);
    }

    Map<String, String> mapConfig = config.getConfig();
    if (mapConfig == null
        || !mapConfig.containsKey(configKey)
        || mapConfig.get(configKey).strip().length() == 0) {
      log.debugv("getInt(): missing configuration for {0}", configKey);
      return Integer.parseInt(defaultValue);
    }
    return Integer.parseInt(mapConfig.get(configKey));
  }

  public boolean getBoolean(
      AuthenticatorConfigModel config, String configKey, boolean defaultValue) {
    log.debugv("getBoolean(configKey={0}, defaultValue={1})", configKey, defaultValue);
    if (config == null) {
      log.debugv("getBoolean(): NULL config={0}", config);
      return defaultValue;
    }

    Map<String, String> mapConfig = config.getConfig();
    if (mapConfig == null
        || !mapConfig.containsKey(configKey)
        || mapConfig.get(configKey).strip().length() == 0) {
      log.debugv("getBoolean(): missing configuration for {0}", configKey);
      return defaultValue;
    }
    return Boolean.parseBoolean(mapConfig.get(configKey));
  }

  /**
   * Reads the DoS-mitigation config shared by {@link MultiAttributePasswordAuthenticator} and
   * {@link MultiAttributePasswordDirectGrantAuthenticator} - see {@link
   * MultiAttributeCredentialResolver.ThrottleConfig}.
   */
  public MultiAttributeCredentialResolver.ThrottleConfig getThrottleConfig(
      AuthenticatorConfigModel config) {
    return new MultiAttributeCredentialResolver.ThrottleConfig(
        getInt(config, MAX_CANDIDATES, MAX_CANDIDATES_DEFAULT),
        getInt(config, TUPLE_MAX_FAILURES, TUPLE_MAX_FAILURES_DEFAULT),
        getInt(config, TUPLE_FAILURE_WINDOW_SECONDS, TUPLE_FAILURE_WINDOW_SECONDS_DEFAULT),
        getInt(config, MAX_ATTRIBUTE_LOOKUP_RESULTS, MAX_ATTRIBUTE_LOOKUP_RESULTS_DEFAULT),
        MultiAttributeCredentialResolver.SharedCandidateFailurePolicy.fromString(
            getString(
                config, SHARED_CANDIDATE_FAILURE_POLICY, SHARED_CANDIDATE_FAILURE_POLICY_DEFAULT)));
  }

  /**
   * Admin-console property for {@link #SHARED_CANDIDATE_FAILURE_POLICY}, shared by {@link
   * MultiAttributePasswordAuthenticator} and {@link
   * MultiAttributePasswordDirectGrantAuthenticator}.
   */
  public ProviderConfigProperty sharedCandidateFailurePolicyProperty() {
    ProviderConfigProperty property =
        new ProviderConfigProperty(
            SHARED_CANDIDATE_FAILURE_POLICY,
            "Shared-candidate failure policy",
            "How a failed attempt is recorded when the submitted values still match more than one"
                + " enabled, non-locked-out account. CHARGE_VIABLE_CANDIDATES (default): the"
                + " failure counts toward Brute Force Detection for each of those accounts, so they"
                + " follow the realm's lockout settings like a username/password login; a mistyped"
                + " credential can then also delay other voters who share the same values."
                + " TUPLE_ONLY: only the per-combination failure limit counts the failure, and no"
                + " account is charged.",
            ProviderConfigProperty.LIST_TYPE,
            SHARED_CANDIDATE_FAILURE_POLICY_DEFAULT);
    property.setOptions(
        List.of(
            MultiAttributeCredentialResolver.SharedCandidateFailurePolicy.CHARGE_VIABLE_CANDIDATES
                .name(),
            MultiAttributeCredentialResolver.SharedCandidateFailurePolicy.TUPLE_ONLY.name()));
    return property;
  }

  /** Reads {@link #SOURCE_MAX_FAILURES} and {@link #SOURCE_FAILURE_WINDOW_SECONDS}. */
  public MultiAttributeCredentialResolver.SourceThrottleConfig getSourceThrottleConfig(
      AuthenticatorConfigModel config) {
    return getSourceThrottleConfig(config, SOURCE_MAX_FAILURES_DEFAULT);
  }

  public MultiAttributeCredentialResolver.SourceThrottleConfig getSourceThrottleConfig(
      AuthenticatorConfigModel config, String maxFailuresDefault) {
    return new MultiAttributeCredentialResolver.SourceThrottleConfig(
        getInt(config, SOURCE_MAX_FAILURES, maxFailuresDefault),
        getInt(config, SOURCE_FAILURE_WINDOW_SECONDS, SOURCE_FAILURE_WINDOW_SECONDS_DEFAULT));
  }

  /**
   * Admin-console properties for the passwordless authenticators' per-source throttle, shared by
   * the browser and Direct Grant variants.
   */
  public List<ProviderConfigProperty> sourceThrottleProperties() {
    return sourceThrottleProperties(SOURCE_MAX_FAILURES_DEFAULT);
  }

  public List<ProviderConfigProperty> sourceThrottleProperties(String maxFailuresDefault) {
    return List.of(
        new ProviderConfigProperty(
            SOURCE_MAX_FAILURES,
            "Max failures per client address",
            "Enumeration guard: failed identifications allowed from one client address within the"
                + " window below, before further attempts from it are rejected without any user"
                + " lookup. Bounds how many different value combinations one client can try."
                + " Keep it well above what many voters behind one shared network address would"
                + " produce, and leave it at 0 (disabled) when requests arrive through a gateway"
                + " that sends them all from its own addresses, such as the IVR service. Default: "
                + maxFailuresDefault
                + ".",
            ProviderConfigProperty.STRING_TYPE,
            maxFailuresDefault),
        new ProviderConfigProperty(
            SOURCE_FAILURE_WINDOW_SECONDS,
            "Client address failure window (seconds)",
            "Rolling window the failure count above applies over; each new failure from the same"
                + " address resets the window. Default: "
                + SOURCE_FAILURE_WINDOW_SECONDS_DEFAULT
                + ".",
            ProviderConfigProperty.STRING_TYPE,
            SOURCE_FAILURE_WINDOW_SECONDS_DEFAULT));
  }

  /** Reads {@link #MATCH_POLICY}, defaulting to the safe {@code REJECT_AMBIGUOUS}. */
  public MultiAttributeCredentialResolver.MatchPolicy getMatchPolicy(
      AuthenticatorConfigModel config) {
    return MultiAttributeCredentialResolver.MatchPolicy.fromString(
        getString(config, MATCH_POLICY, MATCH_POLICY_DEFAULT));
  }

  int getPasswordLength(AuthenticatorConfigModel config) {
    return getInt(config, Utils.PASSWORD_LENGTH, Utils.PASSWORD_LENGTH_DEFAULT);
  }

  String getPasswordChars(AuthenticatorConfigModel config) {
    return getString(config, Utils.PASSWORD_CHARS, Utils.PASSWORD_CHARS_DEFAULT);
  }

  int getPasswordExpirationSeconds(AuthenticatorConfigModel config) {
    return getInt(
        config, Utils.PASSWORD_EXPIRATION_SECONDS, Utils.PASSWORD_EXPIRATION_SECONDS_DEFAULT);
  }

  String getPasswordExpirationUserAttribute(AuthenticatorConfigModel config) {
    return getString(
        config,
        Utils.PASSWORD_EXPIRATION_USER_ATTRIBUTE,
        Utils.PASSWORD_EXPIRATION_USER_ATTRIBUTE_DEFAULT);
  }

  /**
   * Fetches the realm's User Profile attribute declarations, tolerating a missing {@link
   * UserProfileProvider}, a missing configuration, or a missing attribute list - any of which
   * yields an empty list rather than throwing, so callers never need their own null checks.
   */
  public List<UPAttribute> getRealmUserProfileAttributes(KeycloakSession session) {
    UserProfileProvider userProfileProvider = session.getProvider(UserProfileProvider.class);
    if (userProfileProvider == null || userProfileProvider.getConfiguration() == null) {
      return Collections.emptyList();
    }
    List<UPAttribute> attributes = userProfileProvider.getConfiguration().getAttributes();
    return attributes == null ? Collections.emptyList() : attributes;
  }

  /**
   * Looks up the HTML5 input type ({@code date}, {@code email}, ...) that {@code attributeName}
   * declares via its {@code inputType} annotation (e.g. {@code html5-date}) among the given User
   * Profile attributes - the same source registration/profile forms (user-profile-commons.ftl)
   * already render from; see {@link #getRealmUserProfileAttributes}. Falls back to {@code text}
   * when the attribute has no User Profile entry, or its declared input type isn't an {@code
   * html5-*} one (e.g. {@code select}, {@code textarea} - not meaningful for a single login lookup
   * field).
   */
  public String resolveHtml5InputType(List<UPAttribute> attributes, String attributeName) {
    String inputType = resolveAnnotation(attributes, attributeName, "inputType");
    if (inputType == null || !inputType.startsWith("html5-")) {
      return "text";
    }
    return inputType.substring("html5-".length());
  }

  private String resolveAnnotation(
      List<UPAttribute> attributes, String attributeName, String annotationKey) {
    Object value =
        attributes.stream()
            .filter(attribute -> attributeName.equals(attribute.getName()))
            .findFirst()
            .map(UPAttribute::getAnnotations)
            .map(annotations -> annotations.get(annotationKey))
            .orElse(null);
    return value instanceof String ? (String) value : null;
  }

  /**
   * Reformats a date-like value into the canonical {@code YYYY-MM-DD} form user attributes are
   * stored/searched in (the same format an HTML5 date input always submits), given the digit order
   * it arrived in (e.g. {@code "YYYY-MM-DD"} for an HTML5 date input - a no-op reformat - or {@code
   * "MMDDYYYY"} for 8 raw IVR DTMF digits). Non-digit characters in {@code rawValue} (separators)
   * are stripped before reordering, so callers don't need to pre-clean input. Returns {@code
   * rawValue} unchanged if its digit count doesn't match {@code sourceFormat}'s, rather than
   * guessing.
   */
  public String normalizeDate(String rawValue, String sourceFormat) {
    if (rawValue == null) {
      return null;
    }
    String digits = rawValue.replaceAll("[^0-9]", "");
    String formatLetters = sourceFormat.replaceAll("[^YMDymd]", "").toUpperCase();
    if (digits.length() != formatLetters.length()) {
      return rawValue;
    }

    StringBuilder year = new StringBuilder();
    StringBuilder month = new StringBuilder();
    StringBuilder day = new StringBuilder();
    for (int i = 0; i < formatLetters.length(); i++) {
      switch (formatLetters.charAt(i)) {
        case 'Y' -> year.append(digits.charAt(i));
        case 'M' -> month.append(digits.charAt(i));
        case 'D' -> day.append(digits.charAt(i));
        default -> {
          // unrecognized letter in sourceFormat; ignore this position
        }
      }
    }
    return year + "-" + month + "-" + day;
  }

  Optional<AuthenticatorConfigModel> getConfig(RealmModel realm) {
    // Using streams to find the first matching configuration
    // TODO: We're assuming there's only one instance in this realm of this
    // authenticator
    Optional<AuthenticatorConfigModel> configOptional =
        realm
            .getAuthenticationFlowsStream()
            .flatMap(flow -> realm.getAuthenticationExecutionsStream(flow.getId()))
            .filter(
                model -> {
                  boolean ret =
                      (model.getAuthenticator() != null
                          && model.getAuthenticator().equals(ChooseUser.PROVIDER_ID));
                  return ret;
                })
            .map(model -> realm.getAuthenticatorConfigById(model.getAuthenticatorConfig()))
            .findFirst();
    return configOptional;
  }

  public static String getRealmName(RealmModel realm) {
    return Strings.isNullOrEmpty(realm.getDisplayName()) ? realm.getName() : realm.getDisplayName();
  }

  /**
   * Sends a temporary password on the voter's one channel. A failure is recorded and the password
   * is never sent elsewhere.
   *
   * @return empty when the password was handed over (harvest took it or may have sent it: ACCEPTED,
   *     QUEUED, DELIVERED, UNKNOWN; or Keycloak's provider sent it); otherwise the reason it
   *     wasn't, and the caller must not set it
   */
  public static Optional<String> sendNewPasswordNotification(
      KeycloakSession session, UserModel user, String temporaryPassword)
      throws EmailException, IOException {
    log.info("sendNewPasswordNotification(): start");
    RealmModel realm = session.getContext().getRealm();
    String realmName = getRealmName(realm);
    sequent.keycloak.authenticator.Utils.TemplatedEmail newPassword =
        new sequent.keycloak.authenticator.Utils.TemplatedEmail(
            NEW_PASSWORD_EMAIL_SUBJECT,
            List.of(realmName),
            NEW_PASSWORD_EMAIL_FTL,
            () -> {
              Map<String, Object> body = Maps.newHashMap();
              body.put("realmName", realmName);
              body.put("temporaryPassword", temporaryPassword);
              return body;
            });
    sequent.keycloak.authenticator.Utils.NoticeOutcome outcome =
        sequent.keycloak.authenticator.Utils.sendNotice(
            session,
            realm,
            user,
            NoticeRecipient.fromUser(user, MessageOTPAuthenticator.MOBILE_NUMBER_FIELD),
            sequent.keycloak.authenticator.Utils.MessageCourier.CHOSEN,
            user.getEmail(),
            user.getFirstAttribute(MessageOTPAuthenticator.MOBILE_NUMBER_FIELD),
            NEW_PASSWORD_MESSAGE_KEY,
            () -> List.of(realmName, temporaryPassword),
            null,
            null,
            newPassword);
    if (outcome.keycloak().isEmpty()) {
      return outcome.handedOver() ? Optional.empty() : Optional.of(outcome.failureReason());
    }
    sequent.keycloak.authenticator.Utils.KeycloakNotice notice = outcome.keycloak().get();
    switch (notice.courier()) {
      case EMAIL -> {
        EmailTemplateProvider emailTemplateProvider =
            session.getProvider(EmailTemplateProvider.class);
        List<Object> subjAttr = ImmutableList.of(realmName);
        Map<String, Object> bodyAttr = Maps.newHashMap();
        bodyAttr.put("realmName", realmName);
        bodyAttr.put("temporaryPassword", temporaryPassword);
        emailTemplateProvider
            .setRealm(realm)
            .setUser(user)
            .setAttribute("realmName", realmName)
            .send(
                Utils.NEW_PASSWORD_EMAIL_SUBJECT, subjAttr, Utils.NEW_PASSWORD_EMAIL_FTL, bodyAttr);
        return Optional.empty();
      }
      case SMS -> {
        SmsSenderProvider sms = session.getProvider(SmsSenderProvider.class);
        if (sms.sendsOnlyCodes()) {
          log.warnv(
              "sendNewPasswordNotification(): not sent: {0}",
              MessageReason.SMS_PROVIDER_SENDS_ONLY_CODES.reason());
          return Optional.of(MessageReason.SMS_PROVIDER_SENDS_ONLY_CODES.reason());
        }
        sms.send(
            notice.mobileNumber(),
            NEW_PASSWORD_MESSAGE_KEY,
            List.of(realmName, temporaryPassword),
            realm,
            user,
            session);
        return Optional.empty();
      }
      default -> {
        log.warn("sendNewPasswordNotification(): no channel; not sent");
        return Optional.of(MessageReason.NO_CONTACT_CHANNEL.reason());
      }
    }
  }

  public boolean validateRecaptcha(
      AuthenticationFlowContext context,
      boolean success,
      String captcha,
      String secret,
      Double minScore) {
    log.info("validateRecaptcha()");
    success = false;
    HttpClient httpClient =
        context.getSession().getProvider(HttpClientProvider.class).getHttpClient();
    HttpPost post = new HttpPost(Utils.RECAPTCHA_SITE_VERIFY_URL);
    List<NameValuePair> formparams = new LinkedList<>();
    formparams.add(new BasicNameValuePair("secret", secret));
    formparams.add(new BasicNameValuePair("response", captcha));
    formparams.add(new BasicNameValuePair("remoteip", context.getConnection().getRemoteAddr()));
    try {
      UrlEncodedFormEntity form = new UrlEncodedFormEntity(formparams, "UTF-8");
      post.setEntity(form);
      HttpResponse response = httpClient.execute(post);
      try (BufferedReader br =
          new BufferedReader(
              new InputStreamReader(response.getEntity().getContent(), StandardCharsets.UTF_8))) {
        StringBuilder result = new StringBuilder();
        String line;
        while ((line = br.readLine()) != null) {
          result.append(line);
        }
        Map<?, ?> verification = JsonSerialization.readValue(result.toString(), Map.class);
        Object scoreObj = verification.get("score");
        Double userScore = Double.parseDouble((scoreObj != null) ? scoreObj.toString() : "0");
        log.infov(
            "validateRecaptcha() userScore[{0}] > minScore[{1}] = [{2}]",
            userScore, minScore, (userScore > minScore));
        success = Boolean.TRUE.equals(verification.get("success")) && userScore > minScore;
      }
    } catch (Exception error) {
      success = false;
      log.error("reCAPTCHA verification failed");
    }
    return success;
  }

  public String buildURLWithParams(String baseURL, Map<String, String> params) {
    StringJoiner query = new StringJoiner("&");

    for (Map.Entry<String, String> entry : params.entrySet()) {
      String encodedKey = URLEncoder.encode(entry.getKey(), StandardCharsets.UTF_8);
      String encodedValue = URLEncoder.encode(entry.getValue(), StandardCharsets.UTF_8);
      query.add(encodedKey + "=" + encodedValue);
    }

    return baseURL + "?" + query.toString();
  }

  public void addRecaptchaChallenge(
      AuthenticationFlowContext context, MultivaluedMap<String, String> formData) {
    AuthenticatorConfigModel authConfig = context.getAuthenticatorConfig();
    boolean recaptchaEnabled =
        Utils.getBoolean(authConfig, Utils.RECAPTCHA_ENABLED_ATTRIBUTE, false);

    LoginFormsProvider forms = context.form();
    if (recaptchaEnabled) {
      String recaptchaSiteKey =
          Utils.getString(authConfig, Utils.RECAPTCHA_SITE_KEY_ATTRIBUTE).strip();
      String recaptchaActionName =
          Utils.getString(authConfig, Utils.RECAPTCHA_ACTION_NAME_ATTRIBUTE).strip();
      forms.setAttribute(Utils.RECAPTCHA_ENABLED_ATTRIBUTE, true);
      forms.setAttribute(Utils.RECAPTCHA_ACTION_NAME_ATTRIBUTE, recaptchaActionName);
      forms.setAttribute(Utils.RECAPTCHA_SITE_KEY_ATTRIBUTE, recaptchaSiteKey);
      String userLanguageTag =
          context.getSession().getContext().resolveLocale(context.getUser()).toLanguageTag();
      Map<String, String> params = new HashMap<>();
      params.put("hl", userLanguageTag);
      params.put("render", recaptchaSiteKey);
      params.put("onload", "onRecaptchaLoaded");

      String apiJsUrl = buildURLWithParams(RECAPTCHA_API_JS_URL, params);
      forms.addScript(apiJsUrl);
    }
  }

  /** We use constant time comparison for security reasons, to avoid timing attacks */
  boolean constantTimeIsEqual(byte[] digesta, byte[] digestb) {
    if (digesta.length != digestb.length) {
      return false;
    }

    int result = 0;
    // time-constant comparison
    for (int i = 0; i < digesta.length; i++) {
      result |= digesta[i] ^ digestb[i];
    }
    return result == 0;
  }
}
