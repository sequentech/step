// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator;

import static java.util.Arrays.asList;

import com.google.auto.service.AutoService;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import org.keycloak.Config;
import org.keycloak.authentication.Authenticator;
import org.keycloak.authentication.AuthenticatorFactory;
import org.keycloak.models.AuthenticationExecutionModel;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.KeycloakSessionFactory;
import org.keycloak.provider.ProviderConfigProperty;
import org.keycloak.provider.ServerInfoAwareProviderFactory;

@AutoService(AuthenticatorFactory.class)
public class MessageOTPAuthenticatorFactory
    implements AuthenticatorFactory, ServerInfoAwareProviderFactory {
  public static final String PROVIDER_ID = "message-otp-authenticator";

  private static volatile Map<String, String> defaultConfig;

  private static Map<String, String> getDefaultConfig() {
    if (defaultConfig == null) {
      Map<String, String> defaults = new HashMap<>();
      for (ProviderConfigProperty prop :
          new MessageOTPAuthenticatorFactory().getConfigProperties()) {
        Object defaultValue = prop.getDefaultValue();
        defaults.put(prop.getName(), defaultValue != null ? defaultValue.toString() : "");
      }
      defaultConfig = Collections.unmodifiableMap(defaults);
    }
    return defaultConfig;
  }

  /** Returns the config map from the model, falling back to defaults if config is null. */
  public static Map<String, String> getConfigMap(AuthenticatorConfigModel config) {
    if (config == null || config.getConfig() == null) {
      return getDefaultConfig();
    }
    return config.getConfig();
  }

  private static AuthenticationExecutionModel.Requirement[] REQUIREMENT_CHOICES = {
    AuthenticationExecutionModel.Requirement.REQUIRED,
    AuthenticationExecutionModel.Requirement.ALTERNATIVE,
    AuthenticationExecutionModel.Requirement.DISABLED
  };

  private static final MessageOTPAuthenticator SINGLETON = new MessageOTPAuthenticator();

  @Override
  public String getId() {
    return PROVIDER_ID;
  }

  @Override
  public String getDisplayType() {
    return "OTP - Message via Email/SMS";
  }

  @Override
  public String getHelpText() {
    return "Validates an OTP sent via SMS and/or SMS to the users mobile phone and/or email address.";
  }

  @Override
  public String getReferenceCategory() {
    return "otp";
  }

  @Override
  public boolean isConfigurable() {
    return true;
  }

  @Override
  public boolean isUserSetupAllowed() {
    return true;
  }

  @Override
  public AuthenticationExecutionModel.Requirement[] getRequirementChoices() {
    return REQUIREMENT_CHOICES;
  }

  @Override
  public List<ProviderConfigProperty> getConfigProperties() {
    ProviderConfigProperty messageCourier =
        new ProviderConfigProperty(
            Utils.MESSAGE_COURIER_ATTRIBUTE,
            "Message Courier",
            "CHOSEN: the code goes to the voter's one channel. EMAIL, SMS or BOTH apply only to"
                + " voters without a messaging channel; a voter with one always gets the code on"
                + " that channel, or none (logged with the reason). The contact change is offered"
                + " only while every code step that can run is CHOSEN or NONE (NONE sends nothing).",
            ProviderConfigProperty.LIST_TYPE,
            Utils.MessageCourier.BOTH.name());
    messageCourier.setOptions(
        asList(
            Utils.MessageCourier.BOTH.name(),
            Utils.MessageCourier.SMS.name(),
            Utils.MessageCourier.EMAIL.name(),
            Utils.MessageCourier.CHOSEN.name()));
    ProviderConfigProperty codeProgress =
        new ProviderConfigProperty(
            CodeProgress.POLICY,
            "Code progress",
            "SHOW tells the user which of the flow's codes the page asks for (\"Code 1 of 2\")"
                + " when the flow asks for more than one; NONE doesn't.",
            ProviderConfigProperty.LIST_TYPE,
            CodeProgressPolicy.NONE.name());
    codeProgress.setOptions(
        java.util.Arrays.stream(CodeProgressPolicy.values()).map(Enum::name).toList());
    ProviderConfigProperty codePageDisclosure =
        new ProviderConfigProperty(
            Utils.CODE_PAGE_DISCLOSURE,
            "Code page disclosure",
            "NEUTRAL (default): the code page says only \"If an account exists, we sent a code to"
                + " its contact\"; an unknown account gets the same page and no code, and when the"
                + " event offers Messenger for codes every page shows the Messenger box (a live link"
                + " for a Messenger account, one that binds to nothing otherwise). For flows anyone"
                + " can start with an identifier (reset). NAMED: the page names the channel and the"
                + " masked destination; for sign-in steps after the password. Enrollment always"
                + " names the channel the voter entered.",
            ProviderConfigProperty.LIST_TYPE,
            Utils.CodePageDisclosure.NEUTRAL.name());
    codePageDisclosure.setOptions(
        java.util.Arrays.stream(Utils.CodePageDisclosure.values()).map(Enum::name).toList());
    return List.of(
        codeProgress,
        NeutralPace.configProperty(),
        new ProviderConfigProperty(
            Utils.ONE_TIME_LINK,
            "Use OTL instead of OTP",
            "Send One Time Link instead of One Time Password.",
            ProviderConfigProperty.BOOLEAN_TYPE,
            false),
        new ProviderConfigProperty(
            Utils.CODE_LENGTH,
            "Code length",
            "The number of digits of the generated code.",
            ProviderConfigProperty.STRING_TYPE,
            Utils.CODE_LENGTH_DEFAULT),
        new ProviderConfigProperty(
            Utils.CODE_TTL,
            "Time-to-live",
            "The time to live in seconds for the code to be valid.",
            ProviderConfigProperty.STRING_TYPE,
            Utils.CODE_TTL_DEFAULT),
        new ProviderConfigProperty(
            Utils.SENDER_ID,
            "SenderId",
            "The SMS sender ID is displayed as the message sender on the receiving device.",
            ProviderConfigProperty.STRING_TYPE,
            "Keycloak"),
        new ProviderConfigProperty(
            Utils.TEL_USER_ATTRIBUTE,
            "Telephone User Attribute",
            "Name of the user attribute used to retrieve the mobile telephone number of the user. Please make sure this is a read-only attribute for security reasons.",
            ProviderConfigProperty.STRING_TYPE,
            MessageOTPAuthenticator.MOBILE_NUMBER_FIELD),
        new ProviderConfigProperty(
            Utils.DEFERRED_USER_ATTRIBUTE,
            "Use Deferred User",
            "If enabled, there won't be a need to have a valid user when using this authenticator",
            ProviderConfigProperty.BOOLEAN_TYPE,
            "false"),
        new ProviderConfigProperty(
            Utils.AUTO_CREATE_CREDENTIAL_ATTRIBUTE,
            "Auto-create OTP credential",
            "If enabled, the message-otp credential is automatically created during login for"
                + " non-deferred users that have a mobile phone number or email address configured,"
                + " so that no credential enrollment required action is needed.",
            ProviderConfigProperty.BOOLEAN_TYPE,
            "false"),
        new ProviderConfigProperty(
            Utils.OTL_RESTORED_AUTH_NOTES_ATTRIBUTE,
            "Comma Separated Names of the Auth Notes to Restore",
            "When loading an OTL, these are the Auth Notes that will be restored from the previous session",
            ProviderConfigProperty.STRING_TYPE,
            ""),
        new ProviderConfigProperty(
            Utils.RESEND_ACTIVATION_TIMER,
            "Seconds to activate resend",
            "Time in seconds the resend code gets re activated",
            ProviderConfigProperty.STRING_TYPE,
            Utils.RESEND_ACTIVATION_TIMER_DEFAULT),
        new ProviderConfigProperty(
            Utils.MAX_CODE_ATTEMPTS,
            "Maximum wrong codes",
            "Wrong codes this step takes before it stops: the voter must start the login again."
                + " Asking for a new code never resets the count; each code step (and the contact"
                + " change) counts its own.",
            ProviderConfigProperty.STRING_TYPE,
            Utils.MAX_CODE_ATTEMPTS_DEFAULT),
        codePageDisclosure,
        new ProviderConfigProperty(
            Utils.TEST_MODE_ATTRIBUTE,
            "Test Mode",
            "If true, the otp will accept specific code that recive from Test Mode Code field",
            ProviderConfigProperty.BOOLEAN_TYPE,
            "false"),
        new ProviderConfigProperty(
            Utils.TEST_MODE_CODE_ATTRIBUTE,
            "Test Mode Code",
            "Will be used for test mode. code will contain only digit and with the same number of digits as Code length specify",
            ProviderConfigProperty.STRING_TYPE,
            "123456"),
        new ProviderConfigProperty(
            Utils.MAX_RECEIVER_REUSE,
            "Maximum users with the same Phone/Email",
            "Maximum number of users using the same Phone Number/Email. Applied when a voter enrolls and when a voter changes their contact. 0 sets no limit.",
            ProviderConfigProperty.STRING_TYPE,
            "1"),
        new ProviderConfigProperty(
            Utils.VALID_COUNTRY_CODES,
            "Valid country codes, separated by comma",
            "List of prefixes/country codes that are valid, separated by comma. For example '+1,+44'. If empty, all will be valid. User won't be able to send OTP messages to phone numbers from other countries.",
            ProviderConfigProperty.STRING_TYPE,
            ""),
        messageCourier);
  }

  @Override
  public Authenticator create(KeycloakSession session) {
    return SINGLETON;
  }

  @Override
  public void init(Config.Scope config) {}

  @Override
  public void postInit(KeycloakSessionFactory factory) {}

  @Override
  public void close() {}

  @Override
  public Map<String, String> getOperationalInfo() {
    Map<String, String> ret = new LinkedHashMap<>();
    ret.put("provider-id", getId());
    ret.put("reference-category", getReferenceCategory());
    return ret;
  }
}
