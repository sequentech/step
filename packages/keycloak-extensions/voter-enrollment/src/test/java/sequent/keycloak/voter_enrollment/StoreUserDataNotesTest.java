// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.voter_enrollment;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.ArgumentMatchers.anyMap;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.ArgumentMatchers.eq;
import static org.mockito.ArgumentMatchers.startsWith;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import jakarta.ws.rs.core.MultivaluedHashMap;
import jakarta.ws.rs.core.MultivaluedMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.stream.Stream;
import org.junit.jupiter.api.Test;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.FormContext;
import org.keycloak.authentication.forms.RegistrationPage;
import org.keycloak.events.EventBuilder;
import org.keycloak.http.HttpRequest;
import org.keycloak.models.AuthenticatorConfigModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;
import org.keycloak.models.UserProvider;
import org.keycloak.representations.userprofile.config.UPConfig;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.keycloak.userprofile.UserProfileProvider;
import org.mockito.ArgumentCaptor;
import sequent.keycloak.authenticator.messaging.MessagingAttributes;

class StoreUserDataNotesTest {

  private static final List<String> AUTHENTICATOR_NOTES =
      List.of(
          "code",
          "ttl",
          "one-time-link.visited",
          "code-paced",
          "Email verified",
          "verificationCompleted",
          "verificationStatus",
          "verificationRejectionReason",
          "verificationMismatchedFields",
          "emailInUseRejection",
          "fields_match");

  @Test
  void legacyFourKeyLoginUsesLookupOnlyNamesWithoutChangingOtherForms() {
    var config = new java.util.HashMap<String, String>();
    config.put(DeferredRegistrationUserCreation.FORM_MODE, "LOGIN");
    config.put(
        DeferredRegistrationUserCreation.SEARCH_ATTRIBUTES, "ssn4,dateOfBirth,lastName,firstName");
    assertTrue(DeferredRegistrationUserCreation.loginNameLookupEnabled(config));
    config.put(DeferredRegistrationUserCreation.LOGIN_NAME_LOOKUP_INPUTS, "false");
    assertFalse(DeferredRegistrationUserCreation.loginNameLookupEnabled(config));
    config.put(DeferredRegistrationUserCreation.LOGIN_NAME_LOOKUP_INPUTS, "auto");
    config.put(DeferredRegistrationUserCreation.SEARCH_ATTRIBUTES, "dateOfBirth,ssn4");
    assertFalse(DeferredRegistrationUserCreation.loginNameLookupEnabled(config));
    config.put(DeferredRegistrationUserCreation.FORM_MODE, "REGISTRATION");
    config.put(DeferredRegistrationUserCreation.LOGIN_NAME_LOOKUP_INPUTS, "true");
    assertFalse(DeferredRegistrationUserCreation.loginNameLookupEnabled(config));
  }

  /**
   * Profile attributes and other form fields such as the password and terms acceptance must still
   * reach the notes the later authenticators read, while the notes those authenticators own keep
   * only the values they set themselves. Neither those names nor names containing the list
   * separator may appear in the list of stored form fields.
   */
  @Test
  void formFieldsBecomeNotesExceptAuthenticatorNotes() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.add(UserModel.FIRST_NAME, "Ana");
    formData.add(UserModel.EMAIL, "voter@example.com");
    formData.add(RegistrationPage.FIELD_PASSWORD, "secret");
    formData.add("termsAccepted", "on");
    AUTHENTICATOR_NOTES.forEach(note -> formData.add(note, "99999999999999"));
    formData.add("keyUserdata", "code");
    formData.add("lastName;code", "Ana");
    formData.add("userId", "other-voter-id");

    AuthenticationSessionModel authSession = storeNotes(formData);

    verify(authSession).setAuthNote(UserModel.FIRST_NAME, "Ana");
    verify(authSession).setAuthNote(UserModel.EMAIL, "voter@example.com");
    verify(authSession).setAuthNote(RegistrationPage.FIELD_PASSWORD, "secret");
    verify(authSession).setAuthNote("termsAccepted", "on");
    verify(authSession).setAuthNote("userId", "voter-id");
    AUTHENTICATOR_NOTES.forEach(
        note -> verify(authSession, never()).setAuthNote(eq(note), anyString()));
    verify(authSession, never()).setAuthNote(eq("lastName;code"), anyString());
    verify(authSession, never()).setAuthNote("userId", "other-voter-id");
    ArgumentCaptor<String> storedFields = ArgumentCaptor.forClass(String.class);
    verify(authSession).setAuthNote(eq("keyUserdata"), storedFields.capture());
    assertEquals(
        Set.of(
            UserModel.FIRST_NAME,
            UserModel.EMAIL,
            RegistrationPage.FIELD_PASSWORD,
            "termsAccepted"),
        Set.of(storedFields.getValue().split(";")));
  }

  /** A submission made only of reserved names stores an empty field list instead of failing. */
  @Test
  void onlyAuthenticatorNotesStoreAnEmptyFieldList() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    AUTHENTICATOR_NOTES.forEach(note -> formData.add(note, "99999999999999"));

    AuthenticationSessionModel authSession = storeNotes(formData);

    verify(authSession).setAuthNote("keyUserdata", "");
    verify(authSession).removeAuthNote("userId");
    AUTHENTICATOR_NOTES.forEach(
        note -> verify(authSession, never()).setAuthNote(eq(note), anyString()));
  }

  /**
   * Only an identity verification step sets how the identity was established: the browser can't
   * claim it, and data typed again drops what an earlier verification established.
   */
  @Test
  void theFormCanNotSetTheIdentityMethodAndDropsAnEarlierOne() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.add(UserModel.FIRST_NAME, "Ana");
    formData.add(LookupAndUpdateUser.IDENTITY_METHOD, "VERIFIED");

    AuthenticationSessionModel authSession = storeNotes(formData);

    verify(authSession, never()).setAuthNote(eq(LookupAndUpdateUser.IDENTITY_METHOD), anyString());
    verify(authSession).removeAuthNote(LookupAndUpdateUser.IDENTITY_METHOD);
    verify(authSession).setAuthNote("keyUserdata", UserModel.FIRST_NAME);
    assertFalse(
        Utils.isFormNote(
            LookupAndUpdateUser.IDENTITY_METHOD, Set.of(LookupAndUpdateUser.IDENTITY_METHOD)));
  }

  /**
   * The form submitted again (after Back) may carry another email, number or channel: what a code
   * verified for the earlier contact, and the code or link itself, no longer holds. The resend
   * timer and the wrong-code count are kept, so a new submit neither sends at once nor resets the
   * limit.
   */
  @Test
  void aNewFormForgetsWhatAnEarlierCodeVerified() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.add(UserModel.EMAIL, "other@example.test");

    AuthenticationSessionModel authSession = storeNotes(formData);

    for (String note :
        List.of(
            sequent.keycloak.authenticator.Utils.CODE,
            sequent.keycloak.authenticator.Utils.OTL_VISITED,
            sequent.keycloak.authenticator.Utils.EMAIL_VERIFIED,
            MessagingAttributes.NOTE_VERIFIED_CHANNEL,
            MessagingAttributes.NOTE_VERIFIED_DESTINATION,
            MessagingAttributes.NOTE_VERIFIED_MESSENGER_ID,
            MessagingAttributes.NOTE_VERIFIED_MESSENGER_PAGE,
            MessagingAttributes.NOTE_CODE_CHANNEL,
            MessagingAttributes.NOTE_CODE_DESTINATION,
            MessagingAttributes.NOTE_MESSENGER_REFERENCE)) {
      verify(authSession).removeAuthNote(note);
    }
    verify(authSession, never()).removeAuthNote(sequent.keycloak.authenticator.Utils.CODE_TTL);
    verify(authSession, never())
        .removeAuthNote(startsWith(sequent.keycloak.authenticator.Utils.CODE_ATTEMPTS));
  }

  @Test
  void aNewFormResetsEnteredDiagnosticsAndCannotForgeTheSnapshot() {
    String snapshot = "scanovate-diagnostic-entered";
    String field = snapshot + ".entered_document_type";
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.add(UserModel.FIRST_NAME, "Synthetic");
    formData.add(field, "passport");
    formData.add(snapshot, "v1");
    AuthenticationSessionModel session = storeNotes(formData);
    verify(session).removeAuthNote(snapshot);
    verify(session).removeAuthNote(field);
    verify(session).removeAuthNote("scanovate-diagnostic-attempt");
    verify(session, never()).setAuthNote(eq(field), anyString());
    verify(session, never()).setAuthNote(eq(snapshot), anyString());
    assertFalse(Utils.isFormNote(field, Set.of(field)));
  }

  /**
   * Only the form chooses the second factor: a new form drops the factor an earlier one chose and
   * the authenticator app set up for it, so choosing the app and going back to a code on a channel
   * leaves no app behind.
   */
  @Test
  void aNewFormForgetsTheSecondFactorAndTheAppAnEarlierFormChose() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.add(UserModel.EMAIL, "maria.santos@example.com");

    AuthenticationSessionModel authSession =
        storeNotes(
            formData, EnrollmentChannels.ChannelChoicePolicy.OTP_CHANNELS_AND_AUTHENTICATOR_APP);

    verify(authSession).removeAuthNote(SecondFactor.FORM_FIELD);
    verify(authSession).removeAuthNote(EnrollmentAuthenticatorApp.NOTE_SECRET);
    verify(authSession).removeAuthNote(EnrollmentAuthenticatorApp.NOTE_CONFIRMED);
    verify(authSession, never()).setAuthNote(eq(SecondFactor.FORM_FIELD), anyString());
  }

  /** The browser can't set the app's secret or claim the app was confirmed. */
  @Test
  void theFormCanChooseTheAppButNotSetItUp() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.add(SecondFactor.FORM_FIELD, SecondFactor.AUTHENTICATOR_APP.name());
    formData.add(EnrollmentAuthenticatorApp.NOTE_SECRET, "known-secret");
    formData.add(EnrollmentAuthenticatorApp.NOTE_CONFIRMED, "true");

    AuthenticationSessionModel authSession =
        storeNotes(
            formData, EnrollmentChannels.ChannelChoicePolicy.OTP_CHANNELS_AND_AUTHENTICATOR_APP);

    verify(authSession).setAuthNote(SecondFactor.FORM_FIELD, SecondFactor.AUTHENTICATOR_APP.name());
    verify(authSession, never())
        .setAuthNote(eq(EnrollmentAuthenticatorApp.NOTE_SECRET), anyString());
    verify(authSession, never())
        .setAuthNote(eq(EnrollmentAuthenticatorApp.NOTE_CONFIRMED), anyString());
    verify(authSession).setAuthNote("keyUserdata", SecondFactor.FORM_FIELD);
  }

  /** A form that offers no choice can't choose the app either. */
  @Test
  void aFormWithoutAChoiceCanNotChooseTheApp() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.add(SecondFactor.FORM_FIELD, SecondFactor.AUTHENTICATOR_APP.name());

    AuthenticationSessionModel authSession = storeNotes(formData);

    verify(authSession, never()).setAuthNote(eq(SecondFactor.FORM_FIELD), anyString());
    verify(authSession).setAuthNote("keyUserdata", "");
  }

  /** An empty stored field list reads back as no fields, not as one field with an empty name. */
  @Test
  void emptyFieldListReadsBackAsNoFields() {
    AuthenticationFlowContext context = mock(AuthenticationFlowContext.class);
    AuthenticationSessionModel authSession = mock(AuthenticationSessionModel.class);
    when(context.getAuthenticationSession()).thenReturn(authSession);
    when(authSession.getAuthNote("keyUserdata")).thenReturn("");

    assertTrue(Utils.getAttributeValuesFromAuthNote(context, "keyUserdata").isEmpty());
  }

  @Test
  void lookupOnlyLoginUsesMatchedEmailForDeferredOtpAndNeverCopiesSubmittedEmail() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.putSingle(UserModel.FIRST_NAME, "Ana");
    UserModel voter = mock(UserModel.class);
    when(voter.getEmail()).thenReturn("roster@example.com");

    for (boolean emailSubmitted : List.of(false, true)) {
      if (emailSubmitted) {
        formData.putSingle(UserModel.EMAIL, "form@example.com");
      }
      AuthenticationSessionModel notes = storeNotes(formData, voter, "LOGIN", true, "locale,email");
      verify(notes).setAuthNote(UserModel.EMAIL, "roster@example.com");
      verify(notes, never()).setAuthNote(UserModel.EMAIL, "form@example.com");
      verify(notes).setAuthNote("keyUserdata", UserModel.FIRST_NAME);
      verify(notes).setAuthNote("userId", "voter-id");
    }
    verify(voter, never()).setFirstName(anyString());
    verify(voter, never()).setLastName(anyString());
    verify(voter, never()).setEmail(anyString());
  }

  @Test
  void missingRosterEmailOrNoMatchClearsDeferredOtpRecipient() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.putSingle(UserModel.FIRST_NAME, "Ana");
    formData.putSingle(UserModel.EMAIL, "form@example.com");
    UserModel voter = mock(UserModel.class);
    when(voter.getEmail()).thenReturn(" ");

    for (AuthenticationSessionModel notes :
        List.of(
            storeNotes(formData, voter, "LOGIN", true, "email"),
            storeNotes(formData, null, "LOGIN", true, "email"))) {
      verify(notes).removeAuthNote(UserModel.EMAIL);
      verify(notes, never()).setAuthNote(eq(UserModel.EMAIL), anyString());
    }
  }

  @Test
  void otherExecutionsDoNotDeriveAnOtpRecipientFromTheRoster() {
    MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
    formData.putSingle(UserModel.FIRST_NAME, "Ana");
    UserModel voter = mock(UserModel.class);
    when(voter.getEmail()).thenReturn("roster@example.com");

    for (AuthenticationSessionModel notes :
        List.of(
            storeNotes(formData, voter, "REGISTRATION", true, "email"),
            storeNotes(formData, voter, "LOGIN", false, "email"),
            storeNotes(formData, voter, "LOGIN", true, "locale"))) {
      verify(notes, never()).setAuthNote(eq(UserModel.EMAIL), anyString());
      verify(notes, never()).removeAuthNote(UserModel.EMAIL);
    }
  }

  @Test
  void matchedNameDoesNotReachTheProfileDraft() {
    var values = new MultivaluedHashMap<String, String>();
    values.add(UserModel.FIRST_NAME, "Example");
    var notes = storeNotes(values, mock(UserModel.class), "LOGIN", true, "locale");
    verify(notes).setAuthNote("userId", "voter-id");
    verify(notes).removeAuthNote(UserModel.FIRST_NAME);
    verify(notes, never()).setAuthNote(eq(UserModel.FIRST_NAME), anyString());
    verify(notes).setAuthNote("keyUserdata", "");
  }

  private static AuthenticationSessionModel storeNotes(MultivaluedMap<String, String> formData) {
    return storeNotes(formData, EnrollmentChannels.ChannelChoicePolicy.NONE);
  }

  private static AuthenticationSessionModel storeNotes(
      MultivaluedMap<String, String> formData,
      EnrollmentChannels.ChannelChoicePolicy channelChoice) {
    return storeNotes(formData, mock(UserModel.class), channelChoice, null);
  }

  private static AuthenticationSessionModel storeNotes(
      MultivaluedMap<String, String> formData,
      UserModel user,
      String mode,
      boolean lookupNameInputs,
      String hidden) {
    AuthenticatorConfigModel config = new AuthenticatorConfigModel();
    config.setConfig(
        Map.of(
            DeferredRegistrationUserCreation.FORM_MODE,
            mode,
            DeferredRegistrationUserCreation.LOGIN_NAME_LOOKUP_INPUTS,
            Boolean.toString(lookupNameInputs),
            DeferredRegistrationUserCreation.HIDDEN_PROFILE_ATTRIBUTES,
            hidden,
            DeferredRegistrationUserCreation.SEARCH_ATTRIBUTES,
            UserModel.FIRST_NAME));
    return storeNotes(formData, user, EnrollmentChannels.ChannelChoicePolicy.NONE, config);
  }

  private static AuthenticationSessionModel storeNotes(
      MultivaluedMap<String, String> formData,
      UserModel user,
      EnrollmentChannels.ChannelChoicePolicy channelChoice,
      AuthenticatorConfigModel execution) {
    FormContext context = mock(FormContext.class);
    HttpRequest request = mock(HttpRequest.class);
    AuthenticationSessionModel authSession = mock(AuthenticationSessionModel.class);
    KeycloakSession session = mock(KeycloakSession.class);
    RealmModel realm = mock(RealmModel.class);
    UserProvider users = mock(UserProvider.class);
    when(context.getHttpRequest()).thenReturn(request);
    when(request.getDecodedFormParameters()).thenReturn(formData);
    when(context.getAuthenticationSession()).thenReturn(authSession);
    when(context.getSession()).thenReturn(session);
    when(context.getRealm()).thenReturn(realm);
    when(session.users()).thenReturn(users);
    when(users.searchForUserStream(eq(realm), anyMap())).thenReturn(Stream.ofNullable(user));
    if (user != null) {
      when(user.getId()).thenReturn("voter-id");
    }

    UserProfileProvider profile = mock(UserProfileProvider.class);
    UPConfig config = new UPConfig();
    config.setAttributes(List.of());
    when(session.getProvider(UserProfileProvider.class)).thenReturn(profile);
    when(profile.getConfiguration()).thenReturn(config);
    if (execution == null) {
      Utils.storeUserDataInAuthSessionNotes(context, List.of(UserModel.FIRST_NAME), channelChoice);
    } else {
      when(context.getAuthenticatorConfig()).thenReturn(execution);
      when(context.getEvent()).thenReturn(mock(EventBuilder.class));
      new DeferredRegistrationUserCreation().success(context);
    }
    return authSession;
  }
}
