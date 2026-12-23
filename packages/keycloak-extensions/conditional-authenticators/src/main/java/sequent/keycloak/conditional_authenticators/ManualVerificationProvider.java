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
import jakarta.ws.rs.core.UriInfo;
import jakarta.ws.rs.ext.Provider;
import java.lang.reflect.Proxy;
import java.net.URI;
import java.net.URISyntaxException;
import java.util.HashMap;
import java.util.Map;
import lombok.extern.jbosslog.JBossLog;
import org.keycloak.common.util.Time;
import org.keycloak.models.ClientModel;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.UserModel;
import org.keycloak.protocol.oidc.utils.RedirectUtils;
import org.keycloak.services.resource.RealmResourceProvider;
import org.keycloak.services.resources.LoginActionsService;
import sequent.keycloak.authenticator.smart_link.AbstractAdminResource;

@JBossLog
@Provider
public class ManualVerificationProvider extends AbstractAdminResource
    implements RealmResourceProvider {
  static final String CLIENT_ID = "voting-portal";

  /*
   * Optional, operator-set (Keycloak server environment, never the request)
   * browser-facing Keycloak base URL for manual verification links only, for
   * deployments whose issuer is reached on an internal URL while Keycloak's
   * hostname is dynamic. It must equal the caller's KEYCLOAK_PUBLIC_URL,
   * including any path prefix. Unset: Keycloak's own frontend URL is used.
   */
  static final String PUBLIC_URL_ENV = "MANUAL_VERIFICATION_KEYCLOAK_PUBLIC_URL";

  public ManualVerificationProvider(KeycloakSession session) {
    this(session, ManualVerificationAuthority::call, System.getenv(PUBLIC_URL_ENV));
  }

  private final ManualVerificationAuthority.Check authority;
  private final String publicUrl;

  ManualVerificationProvider(KeycloakSession session, ManualVerificationAuthority.Check authority) {
    this(session, authority, null);
  }

  ManualVerificationProvider(
      KeycloakSession session, ManualVerificationAuthority.Check authority, String publicUrl) {
    super(session);
    this.authority = authority;
    this.publicUrl = publicUrl;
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
    // Resolved before any lookup or token: an invalid setting fails closed.
    UriInfo frontend = frontend();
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
      // The same frontend base builds both the token issuer/audience and the
      // link, so the token verifies when redeemed on that browser origin. The
      // caller checks the link against its expected public route.
      UriBuilder builder = LoginActionsService.actionTokenProcessor(frontend);
      builder.queryParam("key", mvToken.serialize(session, realm, frontend));
      return builder.build(realm.getName()).toString();
    } else {
    }
    return null;
  }

  /*
   * Keycloak's FRONTEND URL info (configured hostname or realm frontend URL;
   * request-derived only when neither is set), or the configured public URL.
   */
  private UriInfo frontend() {
    if (publicUrl == null || publicUrl.isBlank()) {
      return session.getContext().getUri();
    }
    return browserBase(publicBaseUri(publicUrl));
  }

  /*
   * Mirrors the caller's KEYCLOAK_PUBLIC_URL rules: an absolute HTTP(S) URL
   * with a host and no credentials, query, fragment or dot segments.
   * Returns it with a trailing slash, like a JAX-RS base URI.
   */
  static URI publicBaseUri(String configured) {
    URI uri;
    try {
      uri = new URI(configured.trim());
    } catch (URISyntaxException invalid) {
      throw invalidPublicUrl();
    }
    String scheme = uri.getScheme();
    if (!("https".equalsIgnoreCase(scheme) || "http".equalsIgnoreCase(scheme))
        || uri.isOpaque()
        || uri.getHost() == null
        || uri.getRawUserInfo() != null
        || uri.getRawQuery() != null
        || uri.getRawFragment() != null
        || !uri.normalize().equals(uri)) {
      throw invalidPublicUrl();
    }
    // Like Keycloak's hostname provider (and the caller's URL parser), drop an
    // explicit default port so the issuer and link match Keycloak's own.
    int port = uri.getPort();
    if (port == ("https".equalsIgnoreCase(scheme) ? 443 : 80)) {
      uri = URI.create(scheme + "://" + uri.getHost() + uri.getRawPath());
    }
    return uri.getRawPath().endsWith("/") ? uri : URI.create(uri + "/");
  }

  private static InternalServerErrorException invalidPublicUrl() {
    // The value is deployment configuration; do not echo it.
    return new InternalServerErrorException(PUBLIC_URL_ENV + " is invalid");
  }

  /*
   * A UriInfo exposing only a base URI. Token serialization and the
   * action-token route read nothing else; any other use fails loudly rather
   * than mixing in the internal request.
   */
  static UriInfo browserBase(URI base) {
    return (UriInfo)
        Proxy.newProxyInstance(
            UriInfo.class.getClassLoader(),
            new Class<?>[] {UriInfo.class},
            (proxy, method, args) ->
                switch (method.getName()) {
                  case "getBaseUri" -> base;
                  case "getBaseUriBuilder" -> UriBuilder.fromUri(base);
                  case "toString" -> base.toString();
                  case "hashCode" -> System.identityHashCode(proxy);
                  case "equals" -> proxy == args[0];
                  default -> throw new UnsupportedOperationException(method.getName());
                });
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
