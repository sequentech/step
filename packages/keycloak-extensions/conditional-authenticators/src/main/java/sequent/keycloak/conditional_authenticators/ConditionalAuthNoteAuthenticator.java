// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.conditional_authenticators;

import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.authenticators.conditional.ConditionalAuthenticator;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.sessions.AuthenticationSessionModel;

/**
 * Conditional Client Authenticator allows you to create conditional flows that only execute when a
 * specific authNote is present in the AuthSession with a given value.
 */
@JBossLog
public class ConditionalAuthNoteAuthenticator implements ConditionalAuthenticator {
  public static final ConditionalAuthNoteAuthenticator SINGLETON =
      new ConditionalAuthNoteAuthenticator();

  @Override
  public boolean matchCondition(AuthenticationFlowContext context) {
    log.info("matchCondition()");
    AuthenticatorConfigModel authConfig = context.getAuthenticatorConfig();
    if (authConfig == null) {
      return false;
    }
    if (authConfig.getConfig() == null) {
      return false;
    }

    String requiredAuthNoteKey =
        authConfig
            .getConfig()
            .get(ConditionalAuthNoteAuthenticatorFactory.CONDITIONAL_AUTH_NOTE_KEY);
    String requiredAuthNoteValue =
        authConfig
            .getConfig()
            .get(ConditionalAuthNoteAuthenticatorFactory.CONDITIONAL_AUTH_NOTE_VALUE);
    boolean valueIsRegex =
        Boolean.parseBoolean(
            authConfig
                .getConfig()
                .get(ConditionalAuthNoteAuthenticatorFactory.CONF_VALUE_IS_REGEX));
    boolean negateOutput =
        Boolean.parseBoolean(
            authConfig.getConfig().get(ConditionalAuthNoteAuthenticatorFactory.CONF_NEGATE));

    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    if (authSession == null) {
      return false;
    }
    String authNoteValue = authSession.getAuthNote(requiredAuthNoteKey);
    if (authNoteValue == null) {
      return false;
    }
    boolean authNoteMatch;
    if (requiredAuthNoteValue == null) {
      authNoteMatch = authNoteValue.isBlank() || authNoteValue.isEmpty();
    } else if (valueIsRegex) {
      try {
        authNoteMatch = authNoteValue.matches(requiredAuthNoteValue);
      } catch (java.util.regex.PatternSyntaxException e) {
        log.warn("matchCondition(): invalid regex pattern in configuration");
        authNoteMatch = false;
      }
    } else {
      authNoteMatch = requiredAuthNoteValue.equals(authNoteValue);
    }
    log.infov(
        "matchCondition(): regex={0}, negate[{1}] != match[{2}]",
        valueIsRegex, negateOutput, authNoteMatch);
    return negateOutput != authNoteMatch;
  }

  @Override
  public void action(AuthenticationFlowContext context) {
    // Not used
  }

  @Override
  public boolean requiresUser() {
    return true;
  }

  @Override
  public void setRequiredActions(KeycloakSession session, RealmModel realm, UserModel user) {
    // Not used
  }

  @Override
  public void close() {
    // Does nothing
  }
}
