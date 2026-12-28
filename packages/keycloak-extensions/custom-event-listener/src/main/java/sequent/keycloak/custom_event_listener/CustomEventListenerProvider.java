// SPDX-FileCopyrightText: 2024 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.custom_event_listener;

import static sequent.keycloak.authenticator.Utils.AUTH_NOTE_DENY_TYPE;
import static sequent.keycloak.authenticator.Utils.CA_CERT_ISSUER_CN;
import static sequent.keycloak.authenticator.Utils.VOTER_CERT_SUBJECT_DN;
import static sequent.keycloak.authenticator.Utils.sendErrorNotificationToUser;

import com.fasterxml.jackson.core.JsonProcessingException;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.rabbitmq.client.AMQP;
import java.util.ArrayList;
import java.util.Collections;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.UUID;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.events.Details;
import org.keycloak.events.Event;
import org.keycloak.events.EventListenerProvider;
import org.keycloak.events.EventType;
import org.keycloak.events.admin.AdminEvent;
import org.keycloak.events.admin.AuthDetails;
import org.keycloak.models.AbstractKeycloakTransaction;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserModel;

@JBossLog
public class CustomEventListenerProvider implements EventListenerProvider {

  private final KeycloakSession session;
  private final RabbitMqEventPublisher rabbitMqEventPublisher;

  // Environment variables (read once for performance)
  private static final String TASK_NAME =
      Optional.ofNullable(System.getenv("ELECTORAL_LOG_TASK"))
          .orElse("enqueue_electoral_log_event")
          .trim();

  private static final String ADMIN_EVENT_PREFIX = "ADMIN_EVENT: ";

  private final ObjectMapper om = new ObjectMapper();

  CustomEventListenerProvider(
      KeycloakSession session, RabbitMqEventPublisher rabbitMqEventPublisher) {
    this.session = session;
    this.rabbitMqEventPublisher = rabbitMqEventPublisher;
  }

  /**
   * Parses the realm name (from the realm ID) to extract tenant_id and election_event_id. Expected
   * format: "tenant-<tenant_uuid>-event-<election_event_uuid>"
   *
   * @param realmId the realm identifier
   * @return a String array where index 0 is tenant_id and index 1 is election_event_id.
   */
  private String[] parseRealm(String realmId) {
    return parseRealmName(session.realms().getRealm(realmId).getName());
  }

  private static String[] parseRealmName(String realmName) {
    if (realmName != null && realmName.startsWith("tenant-") && realmName.contains("-event-")) {
      int eventIndex = realmName.indexOf("-event-");
      String tenantId = realmName.substring("tenant-".length(), eventIndex);
      String electionEventId = realmName.substring(eventIndex + "-event-".length());
      return new String[] {tenantId, electionEventId};
    }
    return new String[] {"", ""};
  }

  @Override
  public void onEvent(Event event) {
    log.info("onEvent: start");
    // For REGISTER_ERROR events with "userNotFound", send error notifications.
    if (event.getType() == EventType.REGISTER_ERROR && "userNotFound".equals(event.getError())) {
      try {
        sendErrorNotificationToUser(session, event.getRealmId(), event);
      } catch (Exception e) {
        log.error("Failed to send error notification", e);
      }
    }

    // Extract tenant_id and election_event_id from the realm.
    String[] tenantAndEvent = parseRealm(event.getRealmId());
    String tenantId = tenantAndEvent[0];
    String electionEventId = tenantAndEvent[1];

    // Extract username from event details (default to "unknown" if absent)
    String username =
        Optional.ofNullable(event.getDetails())
            .map(details -> details.get("username"))
            .orElse("unknown");

    String userId = event.getUserId();

    if (userId != null) {
      var user = session.users().getUserById(session.realms().getRealm(event.getRealmId()), userId);
      if (user != null && user.getUsername() != null) {
        // Override with the actual username from session if available
        username = user.getUsername();
      }
    }
    // Prepare message body based on event type.
    Map<String, String> details =
        event.getDetails() != null ? event.getDetails() : Collections.emptyMap();
    boolean isLoginWithCertificate =
        details.containsKey(VOTER_CERT_SUBJECT_DN) && details.containsKey(CA_CERT_ISSUER_CN);
    String body;
    if (Utils.EVENT_TYPE_COMMUNICATIONS.equals(details.isEmpty() ? null : details.get("type"))) {
      String msgBody = Optional.ofNullable(details.get("msgBody")).orElse("");
      body = String.format("%s %s", Utils.EVENT_TYPE_COMMUNICATIONS, msgBody);
    } else if (event.getType() == EventType.LOGIN && isLoginWithCertificate) {
      String certInfo =
          VOTER_CERT_SUBJECT_DN
              + "="
              + details.get(VOTER_CERT_SUBJECT_DN)
              + " "
              + CA_CERT_ISSUER_CN
              + "="
              + details.get(CA_CERT_ISSUER_CN);
      body = certInfo;
    } else if (event.getType() == EventType.LOGIN_ERROR && isLoginWithCertificate) {
      String denyType = details.getOrDefault(AUTH_NOTE_DENY_TYPE, "none");
      if (userId == null) {
        log.warn(
            "Login error event with certificate details but no userId. Cannot retrieve username.");
      }
      String certInfo =
          AUTH_NOTE_DENY_TYPE
              + "="
              + denyType
              + " "
              + VOTER_CERT_SUBJECT_DN
              + "="
              + details.getOrDefault(VOTER_CERT_SUBJECT_DN, "unknown")
              + " "
              + CA_CERT_ISSUER_CN
              + "="
              + details.getOrDefault(CA_CERT_ISSUER_CN, "unknown");
      body = event.getError() + " " + certInfo;
    } else if (event.getType() == EventType.IMPERSONATE) {
      body = impersonationBody(details);
    } else {
      // Use the event error (or another appropriate field) as body for
      // non-communications events.
      body = event.getError();
    }

    // Publish the event to RabbitMQ with the complete JSON structure.
    if (event.getType() == EventType.IMPERSONATE) {
      // An admin's action on the voter: like the admin events, only once it commits.
      logEventAfterCommit(
          electionEventId, event.getType().toString(), body, userId, tenantId, username);
      return;
    }
    logEvent(
        electionEventId, event.getType().toString(), body, event.getUserId(), tenantId, username);
  }

  /**
   * Who impersonated the voter. Keycloak reports an impersonation as a user event of the voter and
   * sends no admin event for it.
   */
  private String impersonationBody(Map<String, String> details) {
    Map<String, String> body = new LinkedHashMap<>();
    body.put("operation", EventType.IMPERSONATE.toString());
    body.put("actor_realm", details.get(Details.IMPERSONATOR_REALM));
    body.put("actor_username", details.get(Details.IMPERSONATOR));
    return toJson(body);
  }

  /** Publishes once the transaction commits: a rolled back change leaves no entry. */
  private void logEventAfterCommit(
      String electionEventId,
      String messageType,
      String body,
      String userId,
      String tenantId,
      String username) {
    session
        .getTransactionManager()
        .enlistAfterCompletion(
            new AbstractKeycloakTransaction() {
              @Override
              protected void commitImpl() {
                logEvent(electionEventId, messageType, body, userId, tenantId, username);
              }

              @Override
              protected void rollbackImpl() {}
            });
  }

  /**
   * Publishes an admin API change to a voter of an election event to the electoral log. Keycloak
   * calls listeners whether or not the realm stores admin events.
   *
   * <p>Only events about a user of an election event realm are published. The entry names what was
   * done and who did it, never the representation, which carries the user's personal data and
   * credentials.
   */
  @Override
  public void onEvent(AdminEvent event, boolean includeRepresentation) {
    String[] tenantAndEvent = parseRealmName(event.getRealmName());
    String tenantId = tenantAndEvent[0];
    String electionEventId = tenantAndEvent[1];
    String userId = userIdOfResource(event.getResourcePath());
    if (tenantId.isEmpty() || userId == null) {
      return;
    }

    RealmModel realm = session.realms().getRealm(event.getRealmId());
    UserModel user = session.users().getUserById(realm, userId);
    // A deleted user can no longer be looked up.
    String username = user == null ? null : user.getUsername();
    String messageType = ADMIN_EVENT_PREFIX + event.getOperationType();
    String body = adminEventBody(event);

    logEventAfterCommit(electionEventId, messageType, body, userId, tenantId, username);
  }

  /** The user a resource path such as "users/{id}/reset-password" is about, or null. */
  private static String userIdOfResource(String resourcePath) {
    if (resourcePath == null) {
      return null;
    }
    String[] segments = resourcePath.split("/");
    if (segments.length < 2 || !"users".equals(segments[0]) || segments[1].isEmpty()) {
      return null;
    }
    return segments[1];
  }

  private String adminEventBody(AdminEvent event) {
    AuthDetails actor = event.getAuthDetails();
    Map<String, String> body = new LinkedHashMap<>();
    body.put("operation", String.valueOf(event.getOperationType()));
    body.put("resource_type", event.getResourceTypeAsString());
    body.put("resource_path", event.getResourcePath());
    body.put("actor_realm_id", actor.getRealmId());
    body.put("actor_client_id", actor.getClientId());
    body.put("actor_user_id", actor.getUserId());
    return toJson(body);
  }

  private String toJson(Map<String, String> body) {
    try {
      return om.writeValueAsString(body);
    } catch (JsonProcessingException e) {
      throw new IllegalStateException("Failed to serialize an electoral log entry", e);
    }
  }

  /**
   * Publishes the event message to the RabbitMQ queue. The JSON message includes:
   * election_event_id, message_type, body, user_id, tenant_id, and username.
   */
  private void logEvent(
      String electionEventId,
      String messageType,
      String body,
      String userId,
      String tenantId,
      String username) {
    log.info("logEvent: start");
    log.infov(
        "logEvent: details electionEventId: {0} messageType: {1} body: {2} userId: {3} tenantId: {4} username: {5}",
        electionEventId, messageType, body, userId, tenantId, username);

    // We make sure variables are not null otherwise log reporting will give an
    // error when
    // deserializing
    electionEventId = Optional.ofNullable(electionEventId).orElse("null");
    messageType = Optional.ofNullable(messageType).orElse("null");
    body = Optional.ofNullable(body).orElse("null");
    userId = Optional.ofNullable(userId).orElse("null");
    tenantId = Optional.ofNullable(tenantId).orElse("null");
    username = Optional.ofNullable(username).orElse("null");

    // Build message object
    List<Object> message = new ArrayList<>();

    Map<String, Object> inputObject = new HashMap<>();

    Map<String, String> input = new HashMap<>();
    input.put("election_event_id", electionEventId);
    input.put("message_type", messageType);
    input.put("body", body);
    input.put("user_id", userId);
    input.put("tenant_id", tenantId);
    input.put("username", username);

    inputObject.put("input", input);

    Map<String, String> annotations = new HashMap<>();
    annotations.put("callbacks", null);
    annotations.put("errbacks", null);
    annotations.put("chain", null);
    annotations.put("chord", null);

    message.add(Collections.emptyList());
    message.add(inputObject);
    message.add(annotations);

    // Generate a correlation ID.
    String correlationId = UUID.randomUUID().toString();

    try {
      // Build headers map.
      Map<String, Object> headers = new HashMap<>();
      headers.put("id", correlationId);
      headers.put("task", TASK_NAME);
      headers.put("timelimit", "undefined");

      // Build properties.
      AMQP.BasicProperties props =
          new AMQP.BasicProperties.Builder()
              .correlationId(correlationId)
              .priority(0)
              .deliveryMode(2)
              .contentEncoding("utf-8")
              .contentType("application/json")
              .headers(headers)
              .build();

      rabbitMqEventPublisher.publish(props, om.writeValueAsBytes(message));
      log.infov("Audit event published to RabbitMQ: correlationId={0}", correlationId);
    } catch (Exception e) {
      log.errorv(
          e,
          "Audit event was not delivered to RabbitMQ: correlationId={0}, tenantId={1}, electionEventId={2}, messageType={3}, userId={4}, username={5}, body={6}",
          correlationId,
          tenantId,
          electionEventId,
          messageType,
          userId,
          username,
          body);
    }
  }

  @Override
  public void close() {}
}
