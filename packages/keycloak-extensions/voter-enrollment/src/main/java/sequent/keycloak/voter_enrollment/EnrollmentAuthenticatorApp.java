// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.voter_enrollment;

import com.google.zxing.BarcodeFormat;
import com.google.zxing.WriterException;
import com.google.zxing.client.j2se.MatrixToImageWriter;
import com.google.zxing.qrcode.QRCodeWriter;
import jakarta.ws.rs.core.Response;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.Base64;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import lombok.experimental.UtilityClass;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.authentication.AuthenticationFlowContext;
import org.keycloak.authentication.AuthenticationFlowError;
import org.keycloak.credential.CredentialModel;
import org.keycloak.forms.login.LoginFormsProvider;
import org.keycloak.models.OTPPolicy;
import org.keycloak.models.RealmModel;
import org.keycloak.models.credential.OTPCredentialModel;
import org.keycloak.models.utils.FormMessage;
import org.keycloak.models.utils.HmacOTP;
import org.keycloak.models.utils.TimeBasedOTP;
import org.keycloak.services.messages.Messages;
import org.keycloak.sessions.AuthenticationSessionModel;
import org.keycloak.utils.TotpUtils;
import sequent.keycloak.authenticator.messaging.MessageChannel;
import sequent.keycloak.authenticator.messaging.MessagingAttributes;

/**
 * Sets up the authenticator app a voter chose on the enrollment form, before {@link
 * LookupAndUpdateUser} sends the application: the page shows the QR code and the key for the email
 * address the enrollment code verified, and a code the app shows confirms it. The voter's
 * credential is created with the voter, or when an election officer accepts the application.
 */
@JBossLog
@UtilityClass
public class EnrollmentAuthenticatorApp {

  static final String TEMPLATE = "enrollment-authenticator-app.ftl";
  static final String PAGE_ATTRIBUTE = "enrollmentAuthenticatorApp";
  static final String FIELD_CODE = "totp";

  /** The app's secret, kept until the voter's credential is created. */
  public static final String NOTE_SECRET = "sequent.enrollment-totp-secret";

  /** Set once a code generated from the secret confirmed the app. */
  public static final String NOTE_CONFIRMED = "sequent.enrollment-totp-confirmed";

  private static final int SECRET_LENGTH = 20;
  private static final int QR_SIZE = 246;

  /** The apps the page names, as Keycloak's message keys; any TOTP app works. */
  static final List<String> APPLICATIONS =
      List.of("totpAppGoogleName", "totpAppMicrosoftAuthenticatorName");

  /** Whether the voter chose the app on the form and no code from it has confirmed it yet. */
  static boolean pending(AuthenticationSessionModel authSession) {
    return SecondFactor.chosen(authSession) == SecondFactor.AUTHENTICATOR_APP
        && !Boolean.TRUE.toString().equals(authSession.getAuthNote(NOTE_CONFIRMED));
  }

  /**
   * Shows the set-up page, keeping the secret of an earlier showing. Without an email address a
   * code verified, which the app's entry is named after, nothing is set up.
   */
  static void challenge(AuthenticationFlowContext context) {
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    Optional<String> account = verifiedEmail(authSession);
    if (account.isEmpty()) {
      log.error("challenge(): the authenticator app needs an email address a code verified");
      context.failure(
          AuthenticationFlowError.INTERNAL_ERROR,
          context
              .form()
              .setError(Messages.INTERNAL_SERVER_ERROR)
              .createErrorPage(Response.Status.INTERNAL_SERVER_ERROR));
      return;
    }
    if (authSession.getAuthNote(NOTE_SECRET) == null) {
      authSession.setAuthNote(NOTE_SECRET, HmacOTP.generateSecret(SECRET_LENGTH));
      authSession.removeAuthNote(NOTE_CONFIRMED);
    }
    context.challenge(page(context, account.get(), null));
  }

  /**
   * Checks the code the voter typed on the set-up page. Returns whether it confirmed the app;
   * otherwise the page is shown again, with the reason.
   */
  static boolean confirm(AuthenticationFlowContext context) {
    AuthenticationSessionModel authSession = context.getAuthenticationSession();
    String secret = authSession.getAuthNote(NOTE_SECRET);
    Optional<String> account = verifiedEmail(authSession);
    if (secret == null || account.isEmpty()) {
      challenge(context);
      return false;
    }
    String code = context.getHttpRequest().getDecodedFormParameters().getFirst(FIELD_CODE);
    if (code == null || code.isBlank()) {
      context.challenge(page(context, account.get(), Messages.MISSING_TOTP));
      return false;
    }
    if (!validCode(context.getRealm(), secret, code.trim())) {
      context.challenge(page(context, account.get(), Messages.INVALID_TOTP));
      return false;
    }
    authSession.setAuthNote(NOTE_CONFIRMED, Boolean.TRUE.toString());
    return true;
  }

  /** The email address the enrollment code verified, which names the voter's entry in the app. */
  static Optional<String> verifiedEmail(AuthenticationSessionModel authSession) {
    String destination = authSession.getAuthNote(MessagingAttributes.NOTE_VERIFIED_DESTINATION);
    return MessageChannel.EMAIL
                .name()
                .equals(authSession.getAuthNote(MessagingAttributes.NOTE_VERIFIED_CHANNEL))
            && destination != null
            && !destination.isBlank()
        ? Optional.of(destination.trim())
        : Optional.empty();
  }

  static boolean validCode(RealmModel realm, String secret, String code) {
    OTPPolicy policy = realm.getOTPPolicy();
    return new TimeBasedOTP(
            policy.getAlgorithm(),
            policy.getDigits(),
            policy.getPeriod(),
            policy.getLookAheadWindow())
        .validateTOTP(code, secret.getBytes(StandardCharsets.UTF_8));
  }

  /**
   * The app's credential, when this enrollment chose the app and a code confirmed it: plain
   * credential fields, as they are kept for an application an election officer reviews.
   */
  static Optional<CredentialModel> confirmedCredential(
      RealmModel realm, AuthenticationSessionModel authSession) {
    String secret = authSession.getAuthNote(NOTE_SECRET);
    if (SecondFactor.chosen(authSession) != SecondFactor.AUTHENTICATOR_APP
        || secret == null
        || !Boolean.TRUE.toString().equals(authSession.getAuthNote(NOTE_CONFIRMED))) {
      return Optional.empty();
    }
    OTPCredentialModel otp = OTPCredentialModel.createFromPolicy(realm, secret);
    CredentialModel credential = new CredentialModel();
    credential.setType(otp.getType());
    credential.setSecretData(otp.getSecretData());
    credential.setCredentialData(otp.getCredentialData());
    return Optional.of(credential);
  }

  /** Drops an app set up for an earlier form. */
  static void forget(AuthenticationSessionModel authSession) {
    authSession.removeAuthNote(NOTE_SECRET);
    authSession.removeAuthNote(NOTE_CONFIRMED);
  }

  private static Response page(AuthenticationFlowContext context, String account, String error) {
    LoginFormsProvider form =
        context
            .form()
            .setAttribute(
                PAGE_ATTRIBUTE,
                pageData(
                    context.getRealm(),
                    account,
                    context.getAuthenticationSession().getAuthNote(NOTE_SECRET)));
    if (error != null) {
      form.addError(new FormMessage(FIELD_CODE, error));
    }
    return form.createForm(TEMPLATE);
  }

  /** What the set-up page shows: the QR code and the key, for the voter's email address. */
  static Map<String, Object> pageData(RealmModel realm, String account, String secret) {
    OTPPolicy policy = realm.getOTPPolicy();
    String issuer =
        realm.getDisplayName() == null || realm.getDisplayName().isBlank()
            ? realm.getName()
            : realm.getDisplayName();
    Map<String, Object> data = new LinkedHashMap<>();
    data.put("secret", TotpUtils.encode(secret));
    data.put("qrCode", qrCode(policy.getKeyURI(issuer, account, secret)));
    data.put("account", account);
    data.put("issuer", issuer);
    data.put("digits", policy.getDigits());
    data.put("period", policy.getPeriod());
    data.put("algorithm", policy.getAlgorithmKey());
    data.put("applications", APPLICATIONS);
    return data;
  }

  /** The key URI as a PNG QR code, base64-encoded, as Keycloak draws it for its own set-up. */
  static String qrCode(String keyUri) {
    try {
      ByteArrayOutputStream png = new ByteArrayOutputStream();
      MatrixToImageWriter.writeToStream(
          new QRCodeWriter().encode(keyUri, BarcodeFormat.QR_CODE, QR_SIZE, QR_SIZE), "png", png);
      return Base64.getEncoder().encodeToString(png.toByteArray());
    } catch (WriterException | IOException e) {
      throw new IllegalStateException("Could not draw the authenticator app's QR code", e);
    }
  }
}
