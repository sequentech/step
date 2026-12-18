// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.authenticator.forgot_password;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.anyBoolean;
import static org.mockito.ArgumentMatchers.eq;
import static org.mockito.Mockito.RETURNS_SELF;
import static org.mockito.Mockito.doReturn;
import static org.mockito.Mockito.inOrder;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.spy;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import jakarta.ws.rs.core.MultivaluedHashMap;
import java.util.Map;
import java.util.stream.Stream;
import org.junit.jupiter.api.Test;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.authentication.authenticators.browser.AbstractUsernameFormAuthenticator;
import org.keycloak.events.EventBuilder;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.http.HttpRequest;
import org.keycloak.models.AuthenticationExecutionModel;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.models.UserProvider;
import org.keycloak.models.credential.PasswordCredentialModel;
import org.keycloak.services.managers.BruteForceProtector;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.mockito.InOrder;

class UsernamePasswordFormWithExpiryTest {

  @Test
  void action_validForm_recordsThePasswordCredential() {
    // Keycloak 26.7 clears a user's brute-force failures after a login only when the login
    // recorded a counted credential type.
    AuthenticationFlowContext context = mock(AuthenticationFlowContext.class);
    HttpRequest request = mock(HttpRequest.class);
    when(context.getHttpRequest()).thenReturn(request);
    when(request.getDecodedFormParameters()).thenReturn(new MultivaluedHashMap<>());
    UsernamePasswordFormWithExpiry form = spy(new UsernamePasswordFormWithExpiry());
    doReturn(true).when(form).validateForm(eq(context), any());
    doReturn(false).when(form).getDisablePassword(context);

    form.action(context);

    verify(context).success(PasswordCredentialModel.TYPE);
    verify(context, never()).success();
  }

  @Test
  void action_validFormWithPasswordDisabled_recordsNoPasswordCredential() {
    // With password validation disabled the form checks no password, so it must not claim one:
    // conditional-credential steps and brute-force accounting read the recorded credential type.
    AuthenticationFlowContext context = mock(AuthenticationFlowContext.class);
    HttpRequest request = mock(HttpRequest.class);
    when(context.getHttpRequest()).thenReturn(request);
    when(request.getDecodedFormParameters()).thenReturn(new MultivaluedHashMap<>());
    UsernamePasswordFormWithExpiry form = spy(new UsernamePasswordFormWithExpiry());
    doReturn(true).when(form).validateForm(eq(context), any());
    doReturn(true).when(form).getDisablePassword(context);

    form.action(context);

    verify(context).success();
    verify(context, never()).success(any());
  }

  /**
   * Since Keycloak 26.8.3 the selected user can't be changed without restarting the flow, so it
   * must not be selected before its password is accepted: the voter may have mistyped the username.
   */
  @Test
  void validateUserAndPassword_wrongPassword_selectsNobody() {
    AuthenticationFlowContext context = loginContext();
    UsernamePasswordFormWithExpiry form = spy(new UsernamePasswordFormWithExpiry());
    doReturn(false).when(form).validatePassword(eq(context), any(), any(), anyBoolean());

    assertFalse(form.validateUserAndPassword(context, credentials()));

    verify(context, never()).setUser(any());
    verify(context, never()).clearUser();
  }

  @Test
  void validateUserAndPassword_rightPassword_selectsTheUser() {
    AuthenticationFlowContext context = loginContext();
    UsernamePasswordFormWithExpiry form = spy(new UsernamePasswordFormWithExpiry());
    doReturn(true).when(form).validatePassword(eq(context), any(), any(), anyBoolean());

    assertTrue(form.validateUserAndPassword(context, credentials()));

    verify(context).setUser(voter);
  }

  /**
   * Keycloak refuses to select another user later in the same login, so an expired password must
   * leave no voter selected: the next attempt may use another username.
   */
  @Test
  void validateForm_expiredPassword_leavesNoVoterSelected() {
    AuthenticationFlowContext context = loginContext();
    when(voter.getFirstAttribute(Utils.PASSWORD_EXPIRATION_USER_ATTRIBUTE_DEFAULT)).thenReturn("1");
    UsernamePasswordFormWithExpiry form = spy(new UsernamePasswordFormWithExpiry());
    doReturn(true).when(form).validatePassword(eq(context), any(), any(), anyBoolean());

    assertFalse(form.validateForm(context, credentials()));

    InOrder order = inOrder(context);
    order.verify(context).setUser(voter);
    order.verify(context).clearUser();
    order.verify(context).failureChallenge(eq(AuthenticationFlowError.INVALID_CREDENTIALS), any());
  }

  /** A voter chosen by an earlier step of the flow stays selected: the form can't change it. */
  @Test
  void validateForm_expiredPasswordOfAVoterChosenEarlier_keepsTheVoter() {
    AuthenticationFlowContext context = loginContext();
    when(context.getUser()).thenReturn(voter);
    when(context
            .getAuthenticationSession()
            .getAuthNote(AbstractUsernameFormAuthenticator.USER_SET_BEFORE_USERNAME_PASSWORD_AUTH))
        .thenReturn("true");
    when(voter.getFirstAttribute(Utils.PASSWORD_EXPIRATION_USER_ATTRIBUTE_DEFAULT)).thenReturn("1");
    UsernamePasswordFormWithExpiry form = spy(new UsernamePasswordFormWithExpiry());
    doReturn(true).when(form).validatePassword(eq(context), any(), any(), anyBoolean());

    assertFalse(form.validateForm(context, credentials()));

    verify(context, never()).clearUser();
    verify(context).failureChallenge(eq(AuthenticationFlowError.INVALID_CREDENTIALS), any());
  }

  @Test
  void validateForm_passwordNotExpired_keepsTheVoter() {
    AuthenticationFlowContext context = loginContext();
    when(voter.getFirstAttribute(Utils.PASSWORD_EXPIRATION_USER_ATTRIBUTE_DEFAULT))
        .thenReturn(String.valueOf(Integer.MAX_VALUE));
    UsernamePasswordFormWithExpiry form = spy(new UsernamePasswordFormWithExpiry());
    doReturn(true).when(form).validatePassword(eq(context), any(), any(), anyBoolean());

    assertTrue(form.validateForm(context, credentials()));

    verify(context).setUser(voter);
    verify(context, never()).clearUser();
  }

  private final UserModel voter = mock(UserModel.class);

  private static MultivaluedHashMap<String, String> credentials() {
    MultivaluedHashMap<String, String> formData = new MultivaluedHashMap<>();
    formData.add("username", "voter");
    formData.add("password", "secret");
    return formData;
  }

  private AuthenticationFlowContext loginContext() {
    AuthenticationFlowContext context = mock(AuthenticationFlowContext.class);
    KeycloakSession session = mock(KeycloakSession.class);
    UserProvider users = mock(UserProvider.class);
    when(voter.isEnabled()).thenReturn(true);
    when(users.getUserByUsername(any(), eq("voter"))).thenReturn(voter);
    when(users.searchForUserByUserAttributeStream(any(), any(), any()))
        .thenAnswer(invocation -> Stream.of(voter));
    when(session.users()).thenReturn(users);
    AuthenticatorConfigModel config = new AuthenticatorConfigModel();
    config.setConfig(Map.of());
    when(context.getAuthenticatorConfig()).thenReturn(config);
    when(context.getSession()).thenReturn(session);
    when(context.getRealm()).thenReturn(mock(RealmModel.class));
    when(context.getEvent()).thenReturn(mock(EventBuilder.class));
    when(context.getAuthenticationSession()).thenReturn(mock(AuthenticationSessionModel.class));
    when(context.getExecution()).thenReturn(mock(AuthenticationExecutionModel.class));
    when(context.form()).thenReturn(mock(LoginFormsProvider.class, RETURNS_SELF));
    when(session.getProvider(BruteForceProtector.class))
        .thenReturn(mock(BruteForceProtector.class));
    return context;
  }
}
