// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.custom_event_listener;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.Mockito.RETURNS_DEEP_STUBS;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.verifyNoInteractions;
import static org.mockito.Mockito.when;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.rabbitmq.client.AMQP;
import java.util.Map;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.keycloak.events.Event;
import org.keycloak.events.EventType;
import org.keycloak.events.admin.AdminEvent;
import org.keycloak.events.admin.AuthDetails;
import org.keycloak.events.admin.OperationType;
import org.keycloak.models.AbstractKeycloakTransaction;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.KeycloakTransaction;
import org.mockito.ArgumentCaptor;

class CustomEventListenerProviderAdminEventTest {

  private static final String EVENT_REALM = "tenant-tenant-id-event-event-id";

  private final RabbitMqEventPublisher publisher = mock(RabbitMqEventPublisher.class);
  private KeycloakSession session;
  private CustomEventListenerProvider provider;

  @BeforeEach
  void setUp() {
    session = mock(KeycloakSession.class, RETURNS_DEEP_STUBS);
    when(session.users().getUserById(any(), any()).getUsername()).thenReturn("voter");
    provider = new CustomEventListenerProvider(session, publisher);
  }

  private static AdminEvent adminEvent(String realmName, String resourcePath) {
    AuthDetails actor = new AuthDetails();
    actor.setRealmId("master");
    actor.setClientId("admin-cli");
    actor.setUserId("operator");
    AdminEvent event = new AdminEvent();
    event.setRealmId("realm-id");
    event.setRealmName(realmName);
    event.setOperationType(OperationType.UPDATE);
    event.setResourceType(org.keycloak.events.admin.ResourceType.USER);
    event.setResourcePath(resourcePath);
    event.setAuthDetails(actor);
    event.setRepresentation("{\"credentials\":\"secret\"}");
    return event;
  }

  private KeycloakTransaction enlisted() {
    ArgumentCaptor<KeycloakTransaction> transaction =
        ArgumentCaptor.forClass(AbstractKeycloakTransaction.class);
    verify(session.getTransactionManager()).enlistAfterCompletion(transaction.capture());
    return transaction.getValue();
  }

  @Test
  void publishesAVoterChangeOnceItCommits() throws Exception {
    provider.onEvent(adminEvent(EVENT_REALM, "users/voter-id/reset-password"), true);
    KeycloakTransaction transaction = enlisted();
    verifyNoInteractions(publisher);

    transaction.begin();
    transaction.commit();

    ArgumentCaptor<byte[]> message = ArgumentCaptor.forClass(byte[].class);
    verify(publisher).publish(any(AMQP.BasicProperties.class), message.capture());
    JsonNode input = new ObjectMapper().readTree(message.getValue()).get(1).get("input");
    assertEquals("event-id", input.get("election_event_id").asText());
    assertEquals("tenant-id", input.get("tenant_id").asText());
    assertEquals("voter-id", input.get("user_id").asText());
    assertEquals("voter", input.get("username").asText());
    assertEquals("ADMIN_EVENT: UPDATE", input.get("message_type").asText());
    JsonNode body = new ObjectMapper().readTree(input.get("body").asText());
    assertEquals("users/voter-id/reset-password", body.get("resource_path").asText());
    assertEquals("operator", body.get("actor_user_id").asText());
    assertFalse(input.get("body").asText().contains("secret"));
  }

  @Test
  void anImpersonationNamesTheImpersonatorOnceItCommits() throws Exception {
    when(session.realms().getRealm("realm-id").getName()).thenReturn(EVENT_REALM);
    Event event = new Event();
    event.setType(EventType.IMPERSONATE);
    event.setRealmId("realm-id");
    event.setUserId("voter-id");
    event.setDetails(Map.of("impersonator_realm", "master", "impersonator", "operator"));

    provider.onEvent(event);
    KeycloakTransaction transaction = enlisted();
    verifyNoInteractions(publisher);
    transaction.begin();
    transaction.commit();

    ArgumentCaptor<byte[]> message = ArgumentCaptor.forClass(byte[].class);
    verify(publisher).publish(any(AMQP.BasicProperties.class), message.capture());
    JsonNode input = new ObjectMapper().readTree(message.getValue()).get(1).get("input");
    assertEquals("IMPERSONATE", input.get("message_type").asText());
    assertEquals("voter-id", input.get("user_id").asText());
    JsonNode body = new ObjectMapper().readTree(input.get("body").asText());
    assertEquals("master", body.get("actor_realm").asText());
    assertEquals("operator", body.get("actor_username").asText());
  }

  @Test
  void publishesNothingWhenTheChangeRollsBack() throws Exception {
    provider.onEvent(adminEvent(EVENT_REALM, "users/voter-id"), false);
    KeycloakTransaction transaction = enlisted();

    transaction.begin();
    transaction.rollback();

    verify(publisher, never()).publish(any(), any());
  }

  @Test
  void ignoresEventsThatAreNotAboutAnElectionEventUser() {
    String[][] events = {
      {"tenant-tenant-id", "users/user-id"},
      {"master", "users/user-id"},
      {EVENT_REALM, "groups/group-id"},
      {EVENT_REALM, "users"},
    };
    for (String[] event : events) {
      KeycloakSession untouched = mock(KeycloakSession.class);

      new CustomEventListenerProvider(untouched, publisher)
          .onEvent(adminEvent(event[0], event[1]), false);

      verifyNoInteractions(untouched, publisher);
    }
  }
}
