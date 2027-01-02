// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.conditional_authenticators;

import java.util.Arrays;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.authenticators.conditional.ConditionalAuthenticator;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.ClientModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.sessions.AuthenticationSessionModel;

/**
 * Conditional Client Authenticator allows you to create conditional flows that only execute when a
 * specific client is performing the authentication
 */
@JBossLog
public class ConditionalClientAuthenticator implements ConditionalAuthenticator {
  public static final ConditionalClientAuthenticator SINGLETON =
      new ConditionalClientAuthenticator();

  static boolean matchesConfiguredClient(String configuredClientIds, String clientId) {
    return configuredClientIds != null
        && clientId != null
        && Arrays.stream(configuredClientIds.split(","))
            .map(String::trim)
            .anyMatch(clientId::equals);
  }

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

    String requiredClientId =
        authConfig.getConfig().get(ConditionalClientAuthenticatorFactory.CONDITIONAL_CLIENT_ID);
    boolean negateOutput =
        Boolean.parseBoolean(
            authConfig.getConfig().get(ConditionalClientAuthenticatorFactory.CONF_NEGATE));

    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    if (authSession == null) {
      return false;
    }
    ClientModel client = authSession.getClient();
    if (client == null) {
      return false;
    }
    boolean clientIdMatch = matchesConfiguredClient(requiredClientId, client.getClientId());
    log.infov(
        "matchCondition(): negateOutput[{0}] != clientIdMatch[{1}]", negateOutput, clientIdMatch);
    return negateOutput != clientIdMatch;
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
