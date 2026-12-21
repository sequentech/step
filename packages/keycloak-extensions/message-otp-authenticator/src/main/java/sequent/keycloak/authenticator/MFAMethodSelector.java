// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator;

import com.google.auto.service.AutoService;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import java.util.Map;
import java.util.stream.Collectors;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.Config;
import org.keycloak.authentication.InitiatedActionSupport;
import org.keycloak.authentication.RequiredActionContext;
import org.keycloak.authentication.RequiredActionFactory;
import org.keycloak.authentication.RequiredActionProvider;
import org.keycloak.authentication.requiredactions.WebAuthnPasswordlessRegisterFactory;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.KeycloakSessionFactory;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.models.credential.OTPCredentialModel;
import org.keycloak.models.credential.WebAuthnCredentialModel;
import org.keycloak.sessions.AuthenticationSessionModel;
import sequent.keycloak.authenticator.credential.MessageOTPCredentialModel;

/**
 * Required Action that requires users to choose at least one 2nd auth factor method, thus
 * implementing MFA enforment.
 */
@AutoService(RequiredActionFactory.class)
@JBossLog
public class MFAMethodSelector implements RequiredActionFactory, RequiredActionProvider {
  public static final String PROVIDER_ID = "mfa-method-selector";
  private static final String TPL_SELECTOR = "selector-2fa.ftl";
  static final String REQUIRED_ACTION_NAME = "requiredActionName";
  static final String INVALID_CHOICE = "selector2FAInvalidChoice";

  // map of key-value pairs:
  // - key = credential type
  // - value = list of associated required action ids
  // {
  //  	"otp": ["CONFIGURE_TOTP"],
  // 		"message-otp": ["message-otp-ra", "email-otp-ra", "mobile-otp-ra"]
  // }
  private static final Map<String, java.util.List<String>> credentialTypes =
      Map.of(
          // Normal OTP
          OTPCredentialModel.TYPE,
          java.util.List.of(UserModel.RequiredAction.CONFIGURE_TOTP.name()),

          // Message OTP (SMS and Email)
          MessageOTPCredentialModel.TYPE,
          java.util.List.of(
              ResetMessageOTPRequiredAction.PROVIDER_ID,
              ResetEmailOTPRequiredAction.PROVIDER_ID,
              ResetMobileOTPRequiredAction.PROVIDER_ID),

          // Passkeys
          WebAuthnCredentialModel.TYPE_PASSWORDLESS,
          java.util.List.of(WebAuthnPasswordlessRegisterFactory.PROVIDER_ID));

  @Override
  public InitiatedActionSupport initiatedActionSupport() {
    return InitiatedActionSupport.SUPPORTED;
  }

  @Override
  public void evaluateTriggers(RequiredActionContext context) {
    log.info("evaluateTriggers()");
    // self registering if user doesn't have already one out of the
    // configured credential types
    UserModel user = context.getUser();
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    if (TrusteeRunnerPassword.verifiedMachineSession(context.getRealm(), authSession, user)) {
      // The dedicated password execution verified this service identity in this session.
      // Do not remove existing actions, exempt browser login, or relax other clients.
      return;
    }

    // Only add the MFA method selector required action if:
    if (
    // 1. The selector itself is not already in the session's required actions
    authSession.getRequiredActions().stream().noneMatch(PROVIDER_ID::equals)
        &&
        // 2. The user does not have any credential of the supported types (OTP,
        //    message-otp, passkey)
        credentialTypes.keySet().stream()
            .noneMatch(
                type -> {
                  boolean ret =
                      user.credentialManager()
                          .getStoredCredentialsByTypeStream(type)
                          .findAny()
                          .isPresent();
                  log.info(
                      "evaluateTriggers(): credentialTypes: type=" + type + ", userHasAny=" + ret);
                  return ret;
                })
        &&
        // 3. The user does not already have any of the required actions for the
        //    supported credential types
        user.getRequiredActionsStream()
            .noneMatch(
                ra -> {
                  boolean match =
                      credentialTypes.values().stream()
                          .flatMap(java.util.List::stream)
                          .anyMatch(ra::equals);
                  log.info(
                      "evaluateTriggers(): user requiredAction="
                          + ra
                          + ", isSupportedType="
                          + match);
                  return match;
                })
        &&
        // 4. The session does not already have any of the required actions for
        //    the supported credential types
        authSession.getRequiredActions().stream()
            .noneMatch(
                ra -> {
                  boolean match =
                      credentialTypes.values().stream()
                          .flatMap(java.util.List::stream)
                          .anyMatch(ra::equals);
                  log.info(
                      "evaluateTriggers(): session requiredAction="
                          + ra
                          + ", isSupportedType="
                          + match);
                  return match;
                })) {
      log.info("evaluateTriggers(): adding required action");
      authSession.addRequiredAction(PROVIDER_ID);
    }
  }

  static boolean hasSecondFactor(UserModel user) {
    return credentialTypes.keySet().stream()
        .anyMatch(
            type ->
                user.credentialManager()
                    .getStoredCredentialsByTypeStream(type)
                    .findAny()
                    .isPresent());
  }

  /**
   * The second-factor set-ups this realm offers: those of a supported credential type whose
   * required action is registered and enabled. The form lists them, and only they complete the
   * choice.
   */
  static java.util.List<String> offeredSetups(RealmModel realm) {
    return credentialTypes.values().stream()
        .flatMap(java.util.List::stream)
        .filter(
            requiredActionId ->
                realm
                    .getRequiredActionProvidersStream()
                    .anyMatch(
                        action -> action.isEnabled() && requiredActionId.equals(action.getAlias())))
        .distinct()
        .collect(Collectors.toList());
  }

  private Response selectorForm(RequiredActionContext context, String error) {
    LoginFormsProvider form = context.form();
    form.setAttribute("realm", context.getRealm());
    form.setAttribute("user", context.getUser());
    form.setAttribute("requiredActions", offeredSetups(context.getRealm()));
    if (error != null) {
      form.setError(error);
    }
    return form.createForm(TPL_SELECTOR);
  }

  @Override
  public void requiredActionChallenge(RequiredActionContext context) {
    // An account that has set up a second factor has nothing to choose: one whose flow made it
    // register a passkey before this ran (the EMS, meta#15664), or one given this action at its
    // creation that set one up since. Asking it again would register a second one.
    UserModel user = context.getUser();
    if (user != null && hasSecondFactor(user)) {
      log.info("requiredActionChallenge(): the user has a second factor already");
      user.removeRequiredAction(PROVIDER_ID);
      context.getAuthenticationSession().removeRequiredAction(PROVIDER_ID);
      context.success();
      return;
    }
    context.challenge(selectorForm(context, null));
  }

  @Override
  public void processAction(RequiredActionContext context) {
    // submitted form
    MultivaluedMap<String, String> formData = context.getHttpRequest().getDecodedFormParameters();
    String requiredActionName = formData == null ? null : formData.getFirst(REQUIRED_ACTION_NAME);

    // Keycloak drops a required action that is unknown or disabled, so accepting any other
    // value would finish the sign-in with the password alone: the choice stays pending
    // (fail closed) unless it is a set-up this realm offers.
    if (requiredActionName == null
        || !offeredSetups(context.getRealm()).contains(requiredActionName)) {
      log.warnv("Refused a second-factor choice that is not offered: {0}", requiredActionName);
      context.challenge(selectorForm(context, INVALID_CHOICE));
      return;
    }

    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    authSession.addRequiredAction(requiredActionName);

    authSession.removeRequiredAction(PROVIDER_ID);
    context.success();
  }

  @Override
  public String getDisplayText() {
    return "Configure MFA method to use";
  }

  @Override
  public RequiredActionProvider create(KeycloakSession session) {
    return this;
  }

  @Override
  public void init(Config.Scope config) {}

  @Override
  public void postInit(KeycloakSessionFactory factory) {}

  @Override
  public void close() {}

  @Override
  public String getId() {
    return PROVIDER_ID;
  }
}
