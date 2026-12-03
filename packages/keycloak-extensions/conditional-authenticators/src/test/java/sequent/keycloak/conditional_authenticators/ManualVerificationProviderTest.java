// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.conditional_authenticators;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;

import jakarta.ws.rs.BadRequestException;
import jakarta.ws.rs.ForbiddenException;
import jakarta.ws.rs.InternalServerErrorException;
import jakarta.ws.rs.NotAuthorizedException;
import jakarta.ws.rs.core.HttpHeaders;
import jakarta.ws.rs.core.MultivaluedHashMap;
import java.net.URI;
import java.util.Set;
import org.junit.jupiter.api.BeforeEach;
import org.junit.jupiter.api.Test;
import org.keycloak.models.ClientModel;
import org.keycloak.models.ClientProvider;
import org.keycloak.models.KeycloakContext;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.KeycloakUriInfo;
import org.keycloak.models.RealmModel;
import org.keycloak.models.UserProvider;
import org.keycloak.services.resources.admin.fgap.AdminPermissionEvaluator;
import org.keycloak.services.resources.admin.fgap.UserPermissionEvaluator;

class ManualVerificationProviderTest {
  private static final String EVENT_REALM =
      "tenant-00000000-0000-4000-8000-000000000001-event-00000000-0000-4000-8000-000000000002";
  private KeycloakSession session;
  private KeycloakContext context;
  private RealmModel realm;
  private UserProvider users;
  private ClientModel client;

  @BeforeEach
  void setUp() {
    session = mock(KeycloakSession.class);
    context = mock(KeycloakContext.class);
    realm = mock(RealmModel.class);
    users = mock(UserProvider.class);
    client = mock(ClientModel.class);
    ClientProvider clients = mock(ClientProvider.class);
    HttpHeaders headers = mock(HttpHeaders.class);
    KeycloakUriInfo uri = mock(KeycloakUriInfo.class);
    when(session.getContext()).thenReturn(context);
    when(context.getRealm()).thenReturn(realm);
    when(realm.getName()).thenReturn(EVENT_REALM);
    when(context.getRequestHeaders()).thenReturn(headers);
    when(headers.getRequestHeaders()).thenReturn(new MultivaluedHashMap<>());
    when(session.users()).thenReturn(users);
    when(session.clients()).thenReturn(clients);
    when(clients.getClientByClientId(realm, "voting-portal")).thenReturn(client);
    when(client.isEnabled()).thenReturn(true);
    when(client.getRedirectUris()).thenReturn(Set.of("https://vote.example/*"));
    // In Keycloak, getUri() is the FRONTEND URL info (hostname / realm
    // frontend URL), including any path prefix.
    when(context.getUri()).thenReturn(uri);
    when(uri.getBaseUri()).thenReturn(URI.create("https://id.example/auth/"));
    when(uri.getBaseUriBuilder())
        .thenAnswer(unused -> jakarta.ws.rs.core.UriBuilder.fromUri("https://id.example/auth/"));
  }

  @Test
  void anonymousRequestCannotLookUpVoters() {
    assertThrows(
        NotAuthorizedException.class,
        () ->
            new ManualVerificationProvider(session)
                .generateLink("voter", "https://vote.example/login", null, null));
    verifyNoInteractions(users);
    verify(context).setRealm(realm);
  }

  @Test
  void voterWithoutManageUsersCannotLookUpVoters() {
    assertThrows(
        ForbiddenException.class,
        () -> authorized(false).generateLink("voter", "https://vote.example/login", null, null));
    verifyNoInteractions(users);
  }

  @Test
  void authorizedAdminRejectsExternalRedirectBeforeLookingUpVoter() {
    assertThrows(
        BadRequestException.class,
        () ->
            authorized(true).generateLink("voter", "https://untrusted.example/login", null, null));
    verifyNoInteractions(users);
  }

  @Test
  void authorizedAdminRejectsJavascriptRedirectBeforeLookingUpVoter() {
    assertThrows(
        BadRequestException.class,
        () -> authorized(true).generateLink("voter", "javascript:alert(1)", null, null));
    verifyNoInteractions(users);
  }

  @Test
  void authorizedAdminCannotIssueLinkWithoutVotingPortalClient() {
    when(session.clients().getClientByClientId(realm, "voting-portal")).thenReturn(null);
    assertThrows(
        InternalServerErrorException.class,
        () -> authorized(true).generateLink("voter", "https://vote.example/login", null, null));
    verifyNoInteractions(users);
  }

  @Test
  void authorizedAdminCannotIssueLinkWithDisabledVotingPortalClient() {
    when(client.isEnabled()).thenReturn(false);
    assertThrows(
        InternalServerErrorException.class,
        () -> authorized(true).generateLink("voter", "https://vote.example/login", null, null));
    verifyNoInteractions(users);
  }

  @Test
  void authorizedAdminPreservesNotFoundForValidVotingPortalRedirect() {
    assertEquals(
        404,
        authorized(true)
            .generateLink("missing", "https://vote.example/tenant/t/event/e/login", null, null)
            .getStatus());
    verify(users).getUserById(realm, "missing");
    verify(context).setRealm(realm);
  }

  @Test
  void authorizedAdminPreservesOptionalRedirect() {
    assertEquals(404, authorized(true).generateLink("missing", null, null, null).getStatus());
    verify(users).getUserById(realm, "missing");
  }

  @Test
  void authorizedAdminIssuesClientBoundTokenForTargetRealm() {
    org.keycloak.models.UserModel voter = mock(org.keycloak.models.UserModel.class);
    org.keycloak.models.TokenManager tokens = mock(org.keycloak.models.TokenManager.class);
    when(users.getUserById(realm, "voter")).thenReturn(voter);
    when(voter.getId()).thenReturn("voter");
    when(realm.getName()).thenReturn(EVENT_REALM);
    when(client.getClientId()).thenReturn("voting-portal");
    when(session.tokens()).thenReturn(tokens);
    when(tokens.encode(any())).thenReturn("signed-action-token");
    var response = authorized(true).generateLink("voter", "https://vote.example/login", null, null);
    assertEquals(200, response.getStatus());
    var captured = org.mockito.ArgumentCaptor.forClass(ManualVerificationToken.class);
    verify(tokens).encode(captured.capture());
    assertEquals("voting-portal", captured.getValue().getIssuedFor());
    assertEquals("https://vote.example/login", captured.getValue().getRedirectUri());
    assertEquals("https://id.example/auth/realms/" + EVENT_REALM, captured.getValue().getIssuer());
    @SuppressWarnings("unchecked")
    var link = ((java.util.Map<String, String>) response.getEntity()).get("link");
    assertEquals(
        "https://id.example/auth/realms/"
            + EVENT_REALM
            + "/login-actions/action-token?key=signed-action-token",
        link);
  }

  @Test
  void configuredPublicUrlBindsTokenAndLinkWhenIssuerIsReachedInternally() {
    // Synthetic split topology: the caller reaches Keycloak on an internal
    // URL and Keycloak's hostname is dynamic, so its frontend is internal.
    KeycloakUriInfo internal = mock(KeycloakUriInfo.class);
    when(context.getUri()).thenReturn(internal);
    when(internal.getBaseUri()).thenReturn(URI.create("http://keycloak.internal:8080/"));
    when(internal.getBaseUriBuilder())
        .thenAnswer(
            unused -> jakarta.ws.rs.core.UriBuilder.fromUri("http://keycloak.internal:8080/"));
    org.keycloak.models.UserModel voter = mock(org.keycloak.models.UserModel.class);
    org.keycloak.models.TokenManager tokens = mock(org.keycloak.models.TokenManager.class);
    when(users.getUserById(realm, "voter")).thenReturn(voter);
    when(voter.getId()).thenReturn("voter");
    when(client.getClientId()).thenReturn("voting-portal");
    when(session.tokens()).thenReturn(tokens);
    when(tokens.encode(any())).thenReturn("signed-action-token");

    var response =
        authorized(true, (t, b) -> true, " https://id.example/auth ")
            .generateLink("voter", "https://vote.example/login", null, null);

    assertEquals(200, response.getStatus());
    var captured = org.mockito.ArgumentCaptor.forClass(ManualVerificationToken.class);
    verify(tokens).encode(captured.capture());
    assertEquals("https://id.example/auth/realms/" + EVENT_REALM, captured.getValue().getIssuer());
    @SuppressWarnings("unchecked")
    var link = ((java.util.Map<String, String>) response.getEntity()).get("link");
    assertEquals(
        "https://id.example/auth/realms/"
            + EVENT_REALM
            + "/login-actions/action-token?key=signed-action-token",
        link);
  }

  @Test
  void blankPublicUrlKeepsKeycloakFrontend() {
    assertEquals(
        404,
        authorized(true, (t, b) -> true, "  ")
            .generateLink("missing", null, null, null)
            .getStatus());
  }

  @Test
  void publicUrlIsNormalizedToABaseUri() {
    assertEquals(
        URI.create("https://id.example/auth/"),
        ManualVerificationProvider.publicBaseUri("https://id.example/auth/"));
    assertEquals(
        URI.create("https://id.example/"),
        ManualVerificationProvider.publicBaseUri("https://id.example"));
  }

  @Test
  void publicUrlDropsOnlyTheSchemeDefaultPort() {
    assertEquals(
        URI.create("https://id.example/auth/"),
        ManualVerificationProvider.publicBaseUri("https://id.example:443/auth"));
    assertEquals(
        URI.create("http://id.example/"),
        ManualVerificationProvider.publicBaseUri("http://id.example:80"));
    assertEquals(
        URI.create("https://id.example:8443/auth/"),
        ManualVerificationProvider.publicBaseUri("https://id.example:8443/auth"));
    assertEquals(
        URI.create("http://id.example:443/"),
        ManualVerificationProvider.publicBaseUri("http://id.example:443"));
    assertEquals(
        URI.create("https://id.example:80/"),
        ManualVerificationProvider.publicBaseUri("https://id.example:80"));
  }

  @Test
  void invalidPublicUrlFailsClosedBeforeLookupOrMint() {
    for (String invalid :
        Set.of(
            "id.example/auth",
            "/auth",
            "ftp://id.example/",
            "https://user:secret@id.example/",
            "https://id.example/?next=x",
            "https://id.example/#x",
            "https://id.example/auth/../admin",
            "https:///auth",
            "https://id.example/a b")) {
      assertThrows(
          InternalServerErrorException.class,
          () ->
              authorized(true, (t, b) -> true, invalid)
                  .generateLink("voter", "https://vote.example/login", null, null),
          invalid);
    }
    verifyNoInteractions(users);
    verify(session, never()).tokens();
  }

  @Test
  void manageUsersAloneCannotMintWhenAuthorityRequiresSignatures() {
    org.keycloak.models.UserModel voter = mock(org.keycloak.models.UserModel.class);
    when(users.getUserById(realm, "voter")).thenReturn(voter);
    when(voter.getId()).thenReturn("voter");
    assertThrows(
        ForbiddenException.class,
        () -> authorized(true, (t, b) -> false).generateLink("voter", null, null, null));
    verify(session, never()).tokens();
  }

  private ManualVerificationProvider authorized(boolean canManage) {
    return authorized(canManage, (tenant, body) -> true);
  }

  private ManualVerificationProvider authorized(
      boolean canManage, ManualVerificationAuthority.Check authority) {
    return authorized(canManage, authority, null);
  }

  private ManualVerificationProvider authorized(
      boolean canManage, ManualVerificationAuthority.Check authority, String publicUrl) {
    return new ManualVerificationProvider(session, authority, publicUrl) {
      @Override
      public void setup() {
        permissions = mock(AdminPermissionEvaluator.class);
        UserPermissionEvaluator userPermissions = mock(UserPermissionEvaluator.class);
        when(permissions.users()).thenReturn(userPermissions);
        when(userPermissions.canManage()).thenReturn(canManage);
      }
    };
  }
}
