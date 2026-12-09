// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.authenticator.messaging;

import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;
import lombok.experimental.UtilityClass;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;

/**
 * Which voters of a realm already hold a contact, and how many may: the realm's {@code
 * max-receiver-reuse}. An enrollment checks it once the voter has proved the contact with its code,
 * so only who controls a contact learns that it is taken.
 */
@JBossLog
@UtilityClass
public class ContactHolders {
  /** What a realm saved before the setting existed gets, and the setting's own default. */
  public final int DEFAULT_LIMIT = 1;

  /** The value of {@code max-receiver-reuse} that sets no limit. */
  public final int NO_LIMIT = 0;

  /**
   * How many voters may hold one contact. A missing, blank, negative or unreadable value is {@link
   * #DEFAULT_LIMIT}; {@link #NO_LIMIT} lets any number of voters share one.
   */
  public int limit(String configured) {
    if (configured == null || configured.isBlank()) {
      return DEFAULT_LIMIT;
    }
    try {
      int limit = Integer.parseInt(configured.trim());
      if (limit >= NO_LIMIT) {
        return limit;
      }
    } catch (NumberFormatException unreadable) {
      // Falls through to the default.
    }
    log.warnv("limit(): max-receiver-reuse is not a whole number; {0} applies", DEFAULT_LIMIT);
    return DEFAULT_LIMIT;
  }

  /**
   * The ids of the realm's voters that hold {@code contact} on {@code channel}. WhatsApp, Viber and
   * SMS share the voter's number, kept as {@code message-number} and as the realm's phone attribute
   * ({@code telAttribute}): a voter found under both is one voter.
   */
  public Set<String> holders(
      KeycloakSession session,
      RealmModel realm,
      MessageChannel channel,
      String contact,
      String telAttribute) {
    Set<String> holders = new HashSet<>();
    if (contact == null || contact.isBlank()) {
      return holders;
    }
    if (channel == MessageChannel.EMAIL) {
      // The search also returns addresses that contain this one.
      Map<String, String> search = new HashMap<>();
      search.put(UserModel.SEARCH, contact);
      session
          .users()
          .searchForUserStream(realm, search, null, null)
          .filter(voter -> contact.equalsIgnoreCase(voter.getEmail()))
          .forEach(voter -> holders.add(voter.getId()));
      return holders;
    }
    Set<String> attributes = new LinkedHashSet<>();
    if (channel == MessageChannel.MESSENGER) {
      attributes.add(MessagingAttributes.MESSENGER_ID);
    } else {
      attributes.add(MessagingAttributes.MESSAGE_NUMBER);
      if (telAttribute != null && !telAttribute.isBlank()) {
        attributes.add(telAttribute);
      }
    }
    for (String attribute : attributes) {
      session
          .users()
          .searchForUserByUserAttributeStream(realm, attribute, contact)
          .forEach(voter -> holders.add(voter.getId()));
    }
    return holders;
  }

  /** Whether one more voter with {@code contact} would be over the realm's limit. */
  public boolean atLimit(
      KeycloakSession session,
      RealmModel realm,
      MessageChannel channel,
      String contact,
      String telAttribute,
      String configuredLimit) {
    int limit = limit(configuredLimit);
    return limit != NO_LIMIT
        && holders(session, realm, channel, contact, telAttribute).size() >= limit;
  }
}
