// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.conditional_authenticators;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.Mockito.*;

import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.extension.ExtendWith;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.models.RealmModel;
import org.keycloak.models.RequiredActionProviderModel;
import org.keycloak.models.UserModel;
import org.mockito.junit.jupiter.MockitoExtension;

@ExtendWith(MockitoExtension.class)
public class RequirePasskeyRegistrationTest {
  private RequirePasskeyRegistration step;
  private AuthenticationFlowContext context;
  private RealmModel realm;
  private UserModel user;

  @BeforeEach
  public void setup() {
    step = new RequirePasskeyRegistration();
    context = mock(AuthenticationFlowContext.class);
    realm = mock(RealmModel.class);
    user = mock(UserModel.class);
  }

  private void registration(boolean enabled) {
    RequiredActionProviderModel action = new RequiredActionProviderModel();
    action.setAlias(RequirePasskeyRegistration.REQUIRED_ACTION);
    action.setEnabled(enabled);
    when(context.getRealm()).thenReturn(realm);
    when(realm.getRequiredActionProviderByAlias(RequirePasskeyRegistration.REQUIRED_ACTION))
        .thenReturn(action);
  }

  @Test
  public void addsThePasskeyRegistrationAndGoesOn() {
    when(context.getUser()).thenReturn(user);
    registration(true);
    step.authenticate(context);
    verify(user).addRequiredAction("webauthn-register-passwordless");
    verify(context).success();
    verify(context, never()).failure(any());
  }

  @Test
  public void refusesWhenTheRegistrationIsOff() {
    when(context.getUser()).thenReturn(user);
    registration(false);
    step.authenticate(context);
    verify(user, never()).addRequiredAction(anyString());
    verify(context).failure(AuthenticationFlowError.CREDENTIAL_SETUP_REQUIRED);
    verify(context, never()).success();
  }

  @Test
  public void refusesWhenTheRealmHasNoRegistration() {
    when(context.getUser()).thenReturn(user);
    when(context.getRealm()).thenReturn(realm);
    step.authenticate(context);
    verify(user, never()).addRequiredAction(anyString());
    verify(context).failure(AuthenticationFlowError.CREDENTIAL_SETUP_REQUIRED);
  }

  @Test
  public void refusesWithoutAUser() {
    step.authenticate(context);
    verify(context).failure(AuthenticationFlowError.UNKNOWN_USER);
    verify(context, never()).success();
  }

  @Test
  public void needsAUserAndIsCalledRequirePasskeyRegistration() {
    assertEquals("require-passkey-registration", step.getId());
    assertEquals(true, step.requiresUser());
  }
}
