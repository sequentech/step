// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.conditional_authenticators;

import jakarta.ws.rs.BadRequestException;
import jakarta.ws.rs.ForbiddenException;
import jakarta.ws.rs.GET;
import jakarta.ws.rs.HeaderParam;
import jakarta.ws.rs.InternalServerErrorException;
import jakarta.ws.rs.Path;
import jakarta.ws.rs.Produces;
import jakarta.ws.rs.QueryParam;
import jakarta.ws.rs.core.MediaType;
import jakarta.ws.rs.core.Response;
import jakarta.ws.rs.core.UriBuilder;
import jakarta.ws.rs.ext.Provider;
import java.util.HashMap;
import java.util.Map;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.common.util.Time;
import org.keycloak.models.ClientModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.KeycloakUriInfo;
import org.keycloak.models.UserModel;
import org.keycloak.protocol.oidc.utils.RedirectUtils;
import org.keycloak.services.resource.RealmResourceProvider;
import org.keycloak.services.resources.LoginActionsService;
import org.keycloak.urls.UrlType;
import sequent.keycloak.authenticator.smart_link.AbstractAdminResource;

@JBossLog
@Provider
public class ManualVerificationProvider extends AbstractAdminResource
    implements RealmResourceProvider {
  static final String CLIENT_ID = "voting-portal";

  public ManualVerificationProvider(KeycloakSession session) {
    this(session, ManualVerificationAuthority::call);
  }

  private final ManualVerificationAuthority.Check authority;

  ManualVerificationProvider(KeycloakSession session, ManualVerificationAuthority.Check authority) {
    super(session);
    this.authority = authority;
  }

  @GET
  @Path("/ping")
  public Object ping() {
    log.info("ping");
    Map<String, String> response = new HashMap<>();
    response.put("answer", "pong");
    return Response.ok(response).build();
  }

  @GET
  @Path("/generate-link")
  @Produces(MediaType.APPLICATION_JSON)
  public Response generateLink(
      @QueryParam("userId") String userId,
      @QueryParam("redirectUri") String redirectUri,
      @HeaderParam(ManualVerificationAuthority.INITIATION) String initiation,
      @HeaderParam(ManualVerificationAuthority.PROOF) String proof) {
    log.info("generateLink");
    checkPermissions();

    String tokenLink = generateTokenLink(userId, redirectUri, initiation, proof);
    if (tokenLink != null) {
      Map<String, String> response = new HashMap<>();
      response.put("link", tokenLink);
      return Response.ok(response).header("Cache-Control", "no-store").build();
    }
    return Response.status(Response.Status.NOT_FOUND).build();
  }

  private String generateTokenLink(
      String userId, String redirectUri, String initiation, String proof) {
    log.info("generateTokenLink(): start");
    ClientModel client = session.clients().getClientByClientId(realm, CLIENT_ID);
    if (client == null || !client.isEnabled()) {
      throw new InternalServerErrorException("Voting portal client is unavailable");
    }
    if (redirectUri != null) {
      redirectUri = RedirectUtils.verifyRedirectUri(session, redirectUri, client);
      if (redirectUri == null) {
        throw new BadRequestException("Invalid redirect URI");
      }
    }
    int lifespan = realm.getActionTokenGeneratedByAdminLifespan();
    int expiration = Time.currentTime() + lifespan;
    UserModel user = session.users().getUserById(realm, userId);

    if (user != null) {
      ManualVerificationAuthority.require(
          realm.getName(), user.getId(), "issue", initiation, proof, authority);
      // Generate the token
      ManualVerificationToken mvToken =
          new ManualVerificationToken(user.getId(), expiration, redirectUri);
      mvToken.bindAuthorization(initiation, proof);
      mvToken.issuedFor(client.getClientId());
      // The link is opened by a scanning device, never by this backchannel
      // caller: both the link and the token issuer use the configured
      // browser-facing frontend (hostname / realm frontend URL), not the
      // internal address the request arrived on.
      KeycloakUriInfo frontend = session.getContext().getUri(UrlType.FRONTEND);
      UriBuilder builder = LoginActionsService.actionTokenProcessor(frontend);
      builder.queryParam("key", mvToken.serialize(session, realm, frontend));
      return builder.build(realm.getName()).toString();
    } else {
    }
    return null;
  }

  /*
   * Throws unless the caller is authenticated and may manage users in this realm.
   */
  private void checkPermissions() {
    // Authenticate the issuer realm, then evaluate permissions on this target realm.
    // setup() temporarily switches the context for bearer verification.
    try {
      setup();
    } finally {
      session.getContext().setRealm(realm);
    }
    if (!permissions.users().canManage()) {
      throw new ForbiddenException("Manual verification requires manage-users");
    }
  }

  @Override
  public Object getResource() {
    log.info("getResource");
    return this;
  }

  @Override
  public void close() {
    log.info("close");
  }
}
