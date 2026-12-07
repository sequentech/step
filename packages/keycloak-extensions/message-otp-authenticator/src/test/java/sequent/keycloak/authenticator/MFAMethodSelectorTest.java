// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.ArgumentMatchers.eq;
import static org.mockito.Mockito.*;

import jakarta.ws.rs.core.MultivaluedHashMap;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import java.util.Arrays;
import java.util.List;
import java.util.Set;
import org.junit.jupiter.api.Test;
import org.keycloak.authentication.RequiredActionContext;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.models.RealmModel;
import org.keycloak.models.RequiredActionProviderModel;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.mockito.ArgumentCaptor;

/**
 * The second-factor chooser completes only with a set-up the realm offers (meta#15536). Keycloak
 * drops a required action that is unknown or disabled, so any other choice would finish the sign-in
 * with the password alone: it must leave the chooser pending instead.
 */
class MFAMethodSelectorTest {
  private static final String TOTP = "CONFIGURE_TOTP";
  private static final String PASSKEY = "webauthn-register-passwordless";

  /** One sign-in at the chooser, on a realm with the given required actions. */
  private static final class Chooser {
    final RequiredActionContext context = mock(RequiredActionContext.class, RETURNS_DEEP_STUBS);
    final AuthenticationSessionModel authSession = mock(AuthenticationSessionModel.class);
    final LoginFormsProvider form = mock(LoginFormsProvider.class, RETURNS_SELF);
    final Response response = mock(Response.class);
    final MultivaluedMap<String, String> parameters = new MultivaluedHashMap<>();

    Chooser(RequiredActionProviderModel... actions) {
      RealmModel realm = mock(RealmModel.class);
      when(realm.getRequiredActionProvidersStream()).thenAnswer(i -> Arrays.stream(actions));
      when(context.getRealm()).thenReturn(realm);
      when(context.getAuthenticationSession()).thenReturn(authSession);
      when(context.getHttpRequest().getDecodedFormParameters()).thenReturn(parameters);
      when(context.form()).thenReturn(form);
      when(form.createForm(anyString())).thenReturn(response);
    }

    Chooser choose(String requiredActionName) {
      if (requiredActionName != null) {
        parameters.putSingle(MFAMethodSelector.REQUIRED_ACTION_NAME, requiredActionName);
      }
      new MFAMethodSelector().processAction(context);
      return this;
    }

    void assertRefused(String why) {
      verify(context, never().description(why)).success();
      verify(authSession, never().description(why)).addRequiredAction(anyString());
      verify(authSession, never().description(why)).removeRequiredAction(anyString());
      verify(form, description(why)).setError(MFAMethodSelector.INVALID_CHOICE);
      verify(context, description(why)).challenge(response);
    }
  }

  private static RequiredActionProviderModel action(String alias, boolean enabled) {
    RequiredActionProviderModel model = new RequiredActionProviderModel();
    model.setAlias(alias);
    model.setProviderId(alias);
    model.setEnabled(enabled);
    return model;
  }

  /** The offline tenant realm: the authenticator and a passkey; no email or SMS code. */
  private static RequiredActionProviderModel[] tenantRealm() {
    return new RequiredActionProviderModel[] {
      action(TOTP, true),
      action(PASSKEY, true),
      action("email-otp-ra", false),
      action("mobile-otp-ra", false),
      action("message-otp-ra", false),
      action("UPDATE_PASSWORD", true),
      action("TERMS_AND_CONDITIONS", false),
      action(MFAMethodSelector.PROVIDER_ID, true),
    };
  }

  @Test
  void anAccountWithASecondFactorIsNotAskedAgain() {
    // meta#15664: the EMS's flow made it register its passkey before the selector ran.
    Chooser chooser = new Chooser(tenantRealm());
    org.keycloak.models.UserModel user = chooser.context.getUser();
    when(user.credentialManager().getStoredCredentialsByTypeStream(anyString()))
        .thenAnswer(
            i ->
                "webauthn-passwordless".equals(i.getArgument(0))
                    ? java.util.stream.Stream.of(new org.keycloak.credential.CredentialModel())
                    : java.util.stream.Stream.empty());
    new MFAMethodSelector().requiredActionChallenge(chooser.context);
    verify(chooser.context).success();
    verify(user).removeRequiredAction(MFAMethodSelector.PROVIDER_ID);
    verify(chooser.authSession).removeRequiredAction(MFAMethodSelector.PROVIDER_ID);
    verify(chooser.context, never()).challenge(any());
  }

  @Test
  void theFormOffersTheEnabledSetUpsOnly() {
    Chooser chooser = new Chooser(tenantRealm());
    new MFAMethodSelector().requiredActionChallenge(chooser.context);
    ArgumentCaptor<Object> offered = ArgumentCaptor.forClass(Object.class);
    verify(chooser.form).setAttribute(eq("requiredActions"), offered.capture());
    assertEquals(Set.of(TOTP, PASSKEY), Set.copyOf((List<?>) offered.getValue()));
    verify(chooser.context).challenge(chooser.response);
    assertEquals(
        Set.of(TOTP, PASSKEY),
        Set.copyOf(MFAMethodSelector.offeredSetups(chooser.context.getRealm())));
  }

  @Test
  void anOfferedSetUpCompletesTheChoice() {
    for (String offered : List.of(TOTP, PASSKEY)) {
      Chooser chooser = new Chooser(tenantRealm()).choose(offered);
      verify(chooser.authSession).addRequiredAction(offered);
      verify(chooser.authSession).removeRequiredAction(MFAMethodSelector.PROVIDER_ID);
      verify(chooser.context).success();
    }
  }

  @Test
  void aChoiceTheRealmDoesNotOfferNeverCompletesTheSecondFactor() {
    for (String forged :
        Arrays.asList(
            null, // no choice posted
            "",
            "not-an-action",
            "email-otp-ra", // a factor this realm turned off
            "mobile-otp-ra",
            "UPDATE_PASSWORD", // enabled, but not a second factor
            "TERMS_AND_CONDITIONS",
            MFAMethodSelector.PROVIDER_ID,
            "configure_totp")) { // aliases are exact
      new Chooser(tenantRealm()).choose(forged).assertRefused(String.valueOf(forged));
    }
  }

  @Test
  void aSetUpTheRealmTurnedOffIsRefused() {
    // The EMS offers the authenticator alone: a posted passkey set-up is refused there.
    Chooser chooser = new Chooser(action(TOTP, true), action(PASSKEY, false)).choose(PASSKEY);
    chooser.assertRefused("passkey set-up turned off");
  }

  @Test
  void aRealmThatOffersNothingNeverCompletesTheChoice() {
    new Chooser(action(TOTP, false), action(PASSKEY, false))
        .choose(TOTP)
        .assertRefused("no set-up on");
    new Chooser().choose(TOTP).assertRefused("no required actions");
  }
}
