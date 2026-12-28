// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.voter_enrollment;

import java.util.Arrays;
import java.util.Optional;
import org.keycloak.sessions.AuthenticationSessionModel;

/**
 * How an enrolled voter proves the second factor when signing in: a code sent on the chosen
 * channel, or a code from an authenticator app set up during the enrollment.
 */
public enum SecondFactor {
  MESSAGE_CODE,
  AUTHENTICATOR_APP;

  /** The enrollment form's field, and the note it becomes once the form is validated. */
  public static final String FORM_FIELD = "sequent.second-factor";

  public static Optional<SecondFactor> parse(String value) {
    return Arrays.stream(values()).filter(factor -> factor.name().equals(value)).findFirst();
  }

  /** The second factor the validated enrollment form chose; a form without one chose a code. */
  public static SecondFactor chosen(AuthenticationSessionModel authSession) {
    return parse(authSession.getAuthNote(FORM_FIELD)).orElse(MESSAGE_CODE);
  }
}
