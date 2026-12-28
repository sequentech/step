// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.voter_enrollment;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.anyString;
import static org.mockito.ArgumentMatchers.eq;
import static org.mockito.Mockito.doAnswer;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import com.google.zxing.BinaryBitmap;
import com.google.zxing.DecodeHintType;
import com.google.zxing.client.j2se.BufferedImageLuminanceSource;
import com.google.zxing.common.HybridBinarizer;
import com.google.zxing.qrcode.QRCodeReader;
import jakarta.ws.rs.core.MultivaluedHashMap;
import jakarta.ws.rs.core.MultivaluedMap;
import jakarta.ws.rs.core.Response;
import java.io.ByteArrayInputStream;
import java.nio.charset.StandardCharsets;
import java.util.Base64;
import java.util.HashMap;
import java.util.Map;
import javax.imageio.ImageIO;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.credential.CredentialModel;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.http.HttpRequest;
import org.keycloak.models.OTPPolicy;
import org.keycloak.models.RealmModel;
import org.keycloak.models.credential.OTPCredentialModel;
import org.keycloak.models.utils.Base32;
import org.keycloak.models.utils.FormMessage;
import org.keycloak.models.utils.TimeBasedOTP;
import org.keycloak.services.messages.Messages;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.mockito.ArgumentCaptor;
import org.mockito.Mockito;
import sequent.keycloak.authenticator.messaging.MessageChannel;
import sequent.keycloak.authenticator.messaging.MessagingAttributes;

class EnrollmentAuthenticatorAppTest {

  private static final String EMAIL = "maria.santos@example.com";

  private final Map<String, String> notes = new HashMap<>();
  private final MultivaluedMap<String, String> formData = new MultivaluedHashMap<>();
  private AuthenticationFlowContext context;
  private AuthenticationSessionModel authSession;
  private LoginFormsProvider form;
  private RealmModel realm;

  @BeforeEach
  void setUp() {
    authSession = mock(AuthenticationSessionModel.class);
    when(authSession.getAuthNote(anyString())).thenAnswer(call -> notes.get(call.getArgument(0)));
    doAnswer(call -> notes.put(call.getArgument(0), call.getArgument(1)))
        .when(authSession)
        .setAuthNote(anyString(), anyString());
    doAnswer(call -> notes.remove(call.getArgument(0)))
        .when(authSession)
        .removeAuthNote(anyString());

    realm = mock(RealmModel.class);
    when(realm.getName()).thenReturn("event-realm");
    when(realm.getDisplayName()).thenReturn("Synthetic Election");
    when(realm.getOTPPolicy()).thenReturn(OTPPolicy.DEFAULT_POLICY);

    form = mock(LoginFormsProvider.class, Mockito.RETURNS_SELF);
    when(form.createForm(anyString())).thenReturn(mock(Response.class));
    when(form.createErrorPage(any())).thenReturn(mock(Response.class));

    HttpRequest request = mock(HttpRequest.class);
    when(request.getDecodedFormParameters()).thenReturn(formData);

    context = mock(AuthenticationFlowContext.class);
    when(context.getAuthenticationSession()).thenReturn(authSession);
    when(context.getRealm()).thenReturn(realm);
    when(context.form()).thenReturn(form);
    when(context.getHttpRequest()).thenReturn(request);
  }

  private void chooseTheAppWithAVerifiedEmail() {
    notes.put(SecondFactor.FORM_FIELD, SecondFactor.AUTHENTICATOR_APP.name());
    notes.put(MessagingAttributes.NOTE_VERIFIED_CHANNEL, MessageChannel.EMAIL.name());
    notes.put(MessagingAttributes.NOTE_VERIFIED_DESTINATION, EMAIL);
  }

  private String currentCode() {
    String secret = notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET);
    OTPPolicy policy = OTPPolicy.DEFAULT_POLICY;
    return new TimeBasedOTP(
            policy.getAlgorithm(),
            policy.getDigits(),
            policy.getPeriod(),
            policy.getLookAheadWindow())
        .generateTOTP(secret.getBytes(StandardCharsets.UTF_8));
  }

  @SuppressWarnings("unchecked")
  private Map<String, Object> shownPage() {
    ArgumentCaptor<Object> page = ArgumentCaptor.forClass(Object.class);
    verify(form, Mockito.atLeastOnce())
        .setAttribute(eq(EnrollmentAuthenticatorApp.PAGE_ATTRIBUTE), page.capture());
    return (Map<String, Object>) page.getValue();
  }

  @Test
  void onlyAVoterWhoChoseTheAppHasOneToSetUp() {
    notes.put(MessagingAttributes.NOTE_VERIFIED_CHANNEL, MessageChannel.SMS.name());
    notes.put(MessagingAttributes.NOTE_VERIFIED_DESTINATION, "+15550123456");
    assertFalse(EnrollmentAuthenticatorApp.pending(authSession));

    notes.put(SecondFactor.FORM_FIELD, SecondFactor.MESSAGE_CODE.name());
    assertFalse(EnrollmentAuthenticatorApp.pending(authSession));

    notes.put(SecondFactor.FORM_FIELD, SecondFactor.AUTHENTICATOR_APP.name());
    assertTrue(EnrollmentAuthenticatorApp.pending(authSession));

    notes.put(EnrollmentAuthenticatorApp.NOTE_CONFIRMED, "true");
    assertFalse(EnrollmentAuthenticatorApp.pending(authSession));
  }

  @Test
  void theAppIsSetUpForTheVerifiedEmail() throws Exception {
    chooseTheAppWithAVerifiedEmail();

    EnrollmentAuthenticatorApp.challenge(context);

    verify(context).challenge(any());
    verify(form).createForm(EnrollmentAuthenticatorApp.TEMPLATE);
    String secret = notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET);
    assertNotNull(secret);
    Map<String, Object> page = shownPage();
    assertEquals(EMAIL, page.get("account"));
    assertEquals("Synthetic Election", page.get("issuer"));
    String key = (String) page.get("secret");
    assertEquals(Base32.encode(secret.getBytes(StandardCharsets.UTF_8)), key.replace(" ", ""));
    assertTrue(key.contains(" "), "the key is shown in groups");
    // The code is drawn, not photographed: read it as such. Without this hint the
    // reader misses about 1 code in 140, depending on the random secret.
    String uri =
        new QRCodeReader()
            .decode(
                new BinaryBitmap(
                    new HybridBinarizer(
                        new BufferedImageLuminanceSource(
                            ImageIO.read(
                                new ByteArrayInputStream(
                                    Base64.getDecoder().decode((String) page.get("qrCode"))))))),
                Map.of(DecodeHintType.PURE_BARCODE, Boolean.TRUE))
            .getText();
    assertTrue(uri.startsWith("otpauth://totp/"), uri);
    assertTrue(uri.contains("maria.santos%40example.com"), uri);
    assertTrue(uri.contains("secret=" + key.replace(" ", "")), uri);
  }

  @Test
  void showingThePageAgainKeepsTheSecret() {
    chooseTheAppWithAVerifiedEmail();
    EnrollmentAuthenticatorApp.challenge(context);
    String secret = notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET);

    EnrollmentAuthenticatorApp.challenge(context);

    assertEquals(secret, notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET));
  }

  @Test
  void theRightCodeConfirmsTheApp() {
    chooseTheAppWithAVerifiedEmail();
    EnrollmentAuthenticatorApp.challenge(context);
    formData.putSingle(EnrollmentAuthenticatorApp.FIELD_CODE, currentCode());

    assertTrue(EnrollmentAuthenticatorApp.confirm(context));

    assertEquals("true", notes.get(EnrollmentAuthenticatorApp.NOTE_CONFIRMED));
    assertFalse(EnrollmentAuthenticatorApp.pending(authSession));
    CredentialModel credential =
        EnrollmentAuthenticatorApp.confirmedCredential(realm, authSession).orElseThrow();
    assertEquals(OTPCredentialModel.TYPE, credential.getType());
    assertTrue(
        credential.getSecretData().contains(notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET)));
  }

  @Test
  void aWrongCodeAsksAgainForTheSameApp() {
    chooseTheAppWithAVerifiedEmail();
    EnrollmentAuthenticatorApp.challenge(context);
    String secret = notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET);
    String wrong = currentCode().equals("000000") ? "111111" : "000000";
    formData.putSingle(EnrollmentAuthenticatorApp.FIELD_CODE, wrong);

    assertFalse(EnrollmentAuthenticatorApp.confirm(context));

    ArgumentCaptor<FormMessage> error = ArgumentCaptor.forClass(FormMessage.class);
    verify(form).addError(error.capture());
    assertEquals(EnrollmentAuthenticatorApp.FIELD_CODE, error.getValue().getField());
    assertEquals(Messages.INVALID_TOTP, error.getValue().getMessage());
    assertEquals(secret, notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET));
    assertNull(notes.get(EnrollmentAuthenticatorApp.NOTE_CONFIRMED));
    assertTrue(EnrollmentAuthenticatorApp.confirmedCredential(realm, authSession).isEmpty());
  }

  @Test
  void aMissingCodeAsksForIt() {
    chooseTheAppWithAVerifiedEmail();
    EnrollmentAuthenticatorApp.challenge(context);
    formData.putSingle(EnrollmentAuthenticatorApp.FIELD_CODE, " ");

    assertFalse(EnrollmentAuthenticatorApp.confirm(context));

    ArgumentCaptor<FormMessage> error = ArgumentCaptor.forClass(FormMessage.class);
    verify(form).addError(error.capture());
    assertEquals(Messages.MISSING_TOTP, error.getValue().getMessage());
  }

  /** The app names the voter by the email a code verified; without one, nothing is set up. */
  @Test
  void anEmailNoCodeVerifiedSetsUpNoApp() {
    notes.put(SecondFactor.FORM_FIELD, SecondFactor.AUTHENTICATOR_APP.name());
    notes.put(MessagingAttributes.NOTE_VERIFIED_CHANNEL, MessageChannel.SMS.name());
    notes.put(MessagingAttributes.NOTE_VERIFIED_DESTINATION, "+15550123456");

    EnrollmentAuthenticatorApp.challenge(context);

    verify(context).failure(eq(AuthenticationFlowError.INTERNAL_ERROR), any());
    verify(context, never()).challenge(any());
    assertNull(notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET));
    notes.remove(MessagingAttributes.NOTE_VERIFIED_CHANNEL);
    assertTrue(EnrollmentAuthenticatorApp.verifiedEmail(authSession).isEmpty());
  }

  @Test
  void onlyACodeFromTheSecretIsValid() {
    String secret = "synthetic-secret-1234";
    OTPPolicy policy = OTPPolicy.DEFAULT_POLICY;
    String code =
        new TimeBasedOTP(
                policy.getAlgorithm(),
                policy.getDigits(),
                policy.getPeriod(),
                policy.getLookAheadWindow())
            .generateTOTP(secret.getBytes(StandardCharsets.UTF_8));

    assertTrue(EnrollmentAuthenticatorApp.validCode(realm, secret, code));
    assertFalse(EnrollmentAuthenticatorApp.validCode(realm, secret, "abcdef"));
    assertFalse(EnrollmentAuthenticatorApp.validCode(realm, secret, code + "0"));
  }

  /** Going back to a code on a channel after confirming the app leaves no app credential. */
  @Test
  void switchingBackToACodeLeavesNoAppCredential() {
    chooseTheAppWithAVerifiedEmail();
    EnrollmentAuthenticatorApp.challenge(context);
    formData.putSingle(EnrollmentAuthenticatorApp.FIELD_CODE, currentCode());
    assertTrue(EnrollmentAuthenticatorApp.confirm(context));
    assertTrue(EnrollmentAuthenticatorApp.confirmedCredential(realm, authSession).isPresent());

    notes.put(SecondFactor.FORM_FIELD, SecondFactor.MESSAGE_CODE.name());

    assertTrue(EnrollmentAuthenticatorApp.confirmedCredential(realm, authSession).isEmpty());
    EnrollmentAuthenticatorApp.forget(authSession);
    assertNull(notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET));
    assertNull(notes.get(EnrollmentAuthenticatorApp.NOTE_CONFIRMED));
  }

  /** The lookup step sets the app up before it sends anything for the application. */
  @Test
  void theLookupStepSetsTheAppUpBeforeSendingTheApplication() {
    chooseTheAppWithAVerifiedEmail();
    LookupAndUpdateUser lookup = new LookupAndUpdateUser();

    lookup.authenticate(context);

    verify(form).createForm(EnrollmentAuthenticatorApp.TEMPLATE);
    verify(context).challenge(any());
    verify(context, never()).getAuthenticatorConfig();
    verify(context, never()).getSession();

    formData.putSingle(EnrollmentAuthenticatorApp.FIELD_CODE, "abcdef");
    lookup.action(context);

    verify(context, never()).getAuthenticatorConfig();
    verify(context, never()).success();
    assertTrue(EnrollmentAuthenticatorApp.pending(authSession));
  }

  @Test
  void anActionWithoutASecretShowsThePageInstead() {
    chooseTheAppWithAVerifiedEmail();
    formData.putSingle(EnrollmentAuthenticatorApp.FIELD_CODE, "123456");

    assertFalse(EnrollmentAuthenticatorApp.confirm(context));

    verify(context).challenge(any());
    assertNotNull(notes.get(EnrollmentAuthenticatorApp.NOTE_SECRET));
    assertNull(notes.get(EnrollmentAuthenticatorApp.NOTE_CONFIRMED));
  }
}
