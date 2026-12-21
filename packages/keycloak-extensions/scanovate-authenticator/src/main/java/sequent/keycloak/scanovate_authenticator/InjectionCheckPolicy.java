// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import java.util.Locale;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.models.RealmModel;

/**
 * Whether the face check needs Liveness Plus's injection attack check to pass. Each election event
 * sets it with the realm attribute {@value #REALM_ATTRIBUTE}.
 */
@JBossLog
public enum InjectionCheckPolicy {
  /** The injection attack check must pass, like every other check of the session. */
  REQUIRED,
  /**
   * An injection attack check that failed or didn't run is logged and recorded with the attempt,
   * but doesn't fail the face check on its own: the session must still complete, pass the
   * presentation attack check and have the frame that Face Match compares.
   */
  ADVISORY;

  public static final String REALM_ATTRIBUTE = "scanovate-injection-check-policy";

  /** The realm's policy: {@link #REQUIRED} unless the realm sets another. */
  public static InjectionCheckPolicy of(RealmModel realm) {
    return parse(realm == null ? null : realm.getAttribute(REALM_ATTRIBUTE));
  }

  /** Reads a policy name in any case: a blank or unknown one is {@link #REQUIRED}. */
  public static InjectionCheckPolicy parse(String value) {
    if (value == null || value.isBlank()) {
      return REQUIRED;
    }
    try {
      return valueOf(value.trim().toUpperCase(Locale.ROOT));
    } catch (IllegalArgumentException e) {
      log.warnv("{0} names no policy, so the injection check is required", REALM_ATTRIBUTE);
      return REQUIRED;
    }
  }

  /** The policy as recorded in the event of an attempt. */
  public String value() {
    return name().toLowerCase(Locale.ROOT);
  }
}
