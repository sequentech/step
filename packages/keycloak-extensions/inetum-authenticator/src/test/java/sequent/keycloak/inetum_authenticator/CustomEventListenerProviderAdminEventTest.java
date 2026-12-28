// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.inetum_authenticator;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.mockito.ArgumentMatchers.any;
import static org.mockito.ArgumentMatchers.eq;
import static org.mockito.Mockito.RETURNS_DEEP_STUBS;
import static org.mockito.Mockito.doNothing;
import static org.mockito.Mockito.mock;
import static org.mockito.Mockito.never;
import static org.mockito.Mockito.spy;
import static org.mockito.Mockito.verify;
import static org.mockito.Mockito.when;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import java.util.Map;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.keycloak.events.Event;
import org.keycloak.events.EventType;
import org.keycloak.events.admin.AdminEvent;
import org.keycloak.events.admin.AuthDetails;
import org.keycloak.events.admin.OperationType;
import org.keycloak.events.admin.ResourceType;
import org.keycloak.models.AbstractKeycloakTransaction;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.KeycloakTransaction;
import org.mockito.ArgumentCaptor;

class CustomEventListenerProviderAdminEventTest {

  private static final String EVENT_REALM = "tenant-tenant-id-event-event-id";

  private KeycloakSession session;
  private CustomEventListenerProvider provider;

  @BeforeEach
  void setUp() {
    session = mock(KeycloakSession.class, RETURNS_DEEP_STUBS);
    when(session.realms().getRealm("realm-id").getName()).thenReturn(EVENT_REALM);
    when(session.users().getUserById(any(), any()).getUsername()).thenReturn("voter");
    provider = spy(new CustomEventListenerProvider(session));
    doNothing().when(provider).logEvent(any(), any(), any(), any(), any(), any());
  }

  private static AdminEvent adminEvent(String resourcePath) {
    AuthDetails actor = new AuthDetails();
    actor.setRealmId("master");
    actor.setClientId("admin-cli");
    actor.setUserId("operator");
    AdminEvent event = new AdminEvent();
    event.setRealmId("realm-id");
    event.setOperationType(OperationType.UPDATE);
    event.setResourceType(ResourceType.USER);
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

  private JsonNode published(String messageType) throws Exception {
    ArgumentCaptor<String> body = ArgumentCaptor.forClass(String.class);
    verify(provider)
        .logEvent(
            eq("event-id"),
            eq(messageType),
            body.capture(),
            eq("voter-id"),
            eq("tenant-id"),
            eq("voter"));
    return new ObjectMapper().readTree(body.getValue());
  }

  @Test
  void publishesAVoterChangeOnceItCommits() throws Exception {
    provider.onEvent(adminEvent("users/voter-id/reset-password"), true);
    KeycloakTransaction transaction = enlisted();
    verify(provider, never()).logEvent(any(), any(), any(), any(), any(), any());

    transaction.begin();
    transaction.commit();

    JsonNode body = published("ADMIN_EVENT: UPDATE");
    assertEquals("users/voter-id/reset-password", body.get("resource_path").asText());
    assertEquals("operator", body.get("actor_user_id").asText());
    assertFalse(body.toString().contains("secret"));
  }

  @Test
  void anImpersonationNamesTheImpersonatorOnceItCommits() throws Exception {
    Event event = new Event();
    event.setType(EventType.IMPERSONATE);
    event.setRealmId("realm-id");
    event.setUserId("voter-id");
    event.setDetails(Map.of("impersonator_realm", "master", "impersonator", "operator"));

    provider.onEvent(event);
    KeycloakTransaction transaction = enlisted();
    transaction.begin();
    transaction.commit();

    JsonNode body = published("IMPERSONATE");
    assertEquals("master", body.get("actor_realm").asText());
    assertEquals("operator", body.get("actor_username").asText());
  }

  @Test
  void publishesNothingWhenTheChangeRollsBack() {
    provider.onEvent(adminEvent("users/voter-id"), false);
    KeycloakTransaction transaction = enlisted();

    transaction.begin();
    transaction.rollback();

    verify(provider, never()).logEvent(any(), any(), any(), any(), any(), any());
  }

  @Test
  void ignoresEventsThatAreNotAboutAUser() {
    for (String path : new String[] {"groups/group-id", "users", null}) {
      provider.onEvent(adminEvent(path), false);
    }

    verify(session.getTransactionManager(), never()).enlistAfterCompletion(any());
  }
}
