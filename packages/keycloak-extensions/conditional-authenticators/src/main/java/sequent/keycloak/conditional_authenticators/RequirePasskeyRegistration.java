// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.conditional_authenticators;

import com.google.auto.service.AutoService;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.authentication.AuthenticatorFactory;
import org.keycloak.authentication.authenticators.resetcred.AbstractSetRequiredActionAuthenticator;
import org.keycloak.models.RequiredActionProviderModel;
import org.keycloak.models.UserModel;

/**
 * Makes an account without a passkey register one before its session completes (meta#15664).
 *
 * <p>Keycloak's passwordless WebAuthn authenticator doesn't allow user setup: as a REQUIRED step it
 * refuses an account with no passkey, and never asks it to register one. Put this step where that
 * account lands (a branch the passkey sign-in didn't run): it adds the {@code
 * webauthn-register-passwordless} required action to the account and lets the flow go on, so
 * Keycloak asks for the passkey's registration before it issues a code or an SSO session. If that
 * required action is off in the realm, the account can't register, and the step refuses it instead
 * of letting the password alone through.
 */
@JBossLog
@AutoService(AuthenticatorFactory.class)
public class RequirePasskeyRegistration extends AbstractSetRequiredActionAuthenticator {
  public static final String PROVIDER_ID = "require-passkey-registration";
  public static final String REQUIRED_ACTION = "webauthn-register-passwordless";

  @Override
  public void authenticate(AuthenticationFlowContext context) {
    UserModel user = context.getUser();
    if (user == null) {
      context.failure(AuthenticationFlowError.UNKNOWN_USER);
      return;
    }
    RequiredActionProviderModel action =
        context.getRealm().getRequiredActionProviderByAlias(REQUIRED_ACTION);
    if (action == null || !action.isEnabled()) {
      log.warnv("{0} is not enabled: {1} cannot register a passkey", REQUIRED_ACTION, user.getId());
      context.failure(AuthenticationFlowError.CREDENTIAL_SETUP_REQUIRED);
      return;
    }
    user.addRequiredAction(REQUIRED_ACTION);
    context.success();
  }

  @Override
  public String getDisplayType() {
    return "Require passkey registration";
  }

  @Override
  public String getHelpText() {
    return "Adds the webauthn-register-passwordless required action, so an account without a"
        + " passkey registers one before its session completes.";
  }

  @Override
  public String getId() {
    return PROVIDER_ID;
  }
}
