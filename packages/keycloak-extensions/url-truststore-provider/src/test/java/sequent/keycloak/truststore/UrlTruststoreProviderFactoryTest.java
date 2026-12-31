// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.truststore;

import static org.junit.jupiter.api.Assertions.*;
import static org.mockito.Mockito.*;

import com.sun.net.httpserver.HttpServer;
import java.io.InputStream;
import java.net.InetSocketAddress;
import java.net.URI;
import java.net.URL;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.cert.X509Certificate;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import javax.security.auth.x500.X500Principal;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.keycloak.Config;
import org.keycloak.common.enums.HostnameVerificationPolicy;
import org.keycloak.models.KeycloakContext;
import org.keycloak.models.KeycloakSession;
import org.keycloak.models.RealmModel;
import org.keycloak.truststore.TruststoreProvider;
import sequent.keycloak.harvest.HarvestEndpoint;
import sequent.keycloak.harvest.HarvestTlsPolicy;

class UrlTruststoreProviderFactoryTest {

  @Test
  void invalidHostnamePolicyPreservesItsCause() {
    Config.Scope config = mock(Config.Scope.class);
    when(config.get("hostname-verification-policy", "DEFAULT")).thenReturn("invalid-policy");
    UrlTruststoreProviderFactory factory = new UrlTruststoreProviderFactory();

    // An operator needs both the rejected setting and the original enum parsing
    // failure. Replacing it with a generic, cause-free exception loses context.
    IllegalArgumentException error =
        assertThrows(IllegalArgumentException.class, () -> factory.init(config));

    assertTrue(error.getMessage().contains("invalid-policy"));
    assertInstanceOf(IllegalArgumentException.class, error.getCause());
  }

  @Test
  void unexpectedRefreshFailureDoesNotCancelLaterRefreshes() throws Exception {
    // scheduleAtFixedRate cancels a task after its first exception and keeps that
    // exception in a future nobody reads. The refresh worker must run again.
    AtomicInteger runs = new AtomicInteger();
    CountDownLatch retried = new CountDownLatch(1);
    Runnable failingOnce =
        () -> {
          if (runs.incrementAndGet() == 1) {
            throw new IllegalStateException("synthetic refresh defect");
          }
          retried.countDown();
        };
    ScheduledExecutorService scheduler = Executors.newSingleThreadScheduledExecutor();
    try {
      scheduler.scheduleAtFixedRate(
          UrlTruststoreProviderFactory.reportingUnexpectedFailures(failingOnce),
          0,
          10,
          TimeUnit.MILLISECONDS);
      assertTrue(retried.await(5, TimeUnit.SECONDS), "refresh stopped after an unexpected failure");
    } finally {
      scheduler.shutdownNow();
    }
  }

  private static String certUrl(String filename) {
    URL resource =
        UrlTruststoreProviderFactoryTest.class.getClassLoader().getResource("certs/" + filename);
    assertNotNull(resource, "Test resource not found: certs/" + filename);
    return resource.toString();
  }

  /** Returns the base URL for the test certs directory (with trailing slash). */
  private static String certsBaseUrl() {
    String url = certUrl("root-ca.pem");
    return url.substring(0, url.lastIndexOf('/') + 1);
  }

  private static final Map<String, String> TEST_HARVEST_ENVIRONMENT =
      Map.of(HarvestEndpoint.ENV_HARVEST_DOMAIN, "test-harvest");

  /**
   * Creates and initialises a factory using the given PEM URL as the global truststore and the
   * given environment variables.
   */
  private static UrlTruststoreProviderFactory initFactory(
      String globalUrl, Map<String, String> environment) {
    Config.Scope config = mock(Config.Scope.class);
    when(config.get("url")).thenReturn(globalUrl);
    when(config.get("hostname-verification-policy", "DEFAULT")).thenReturn("DEFAULT");
    when(config.getLong("refresh-interval-seconds", 0L)).thenReturn(0L);
    UrlTruststoreProviderFactory factory = new UrlTruststoreProviderFactory();
    factory.environment = environment::get;
    factory.init(config);
    return factory;
  }

  /** Creates and initialises a factory using the given PEM URL as the global truststore. */
  private static UrlTruststoreProviderFactory initFactory(String globalUrl) {
    return initFactory(globalUrl, TEST_HARVEST_ENVIRONMENT);
  }

  /** Creates and initialises a factory with no global URL (falls back to JVM truststore). */
  private static UrlTruststoreProviderFactory initFactoryNoGlobalUrl() {
    return initFactory(null, TEST_HARVEST_ENVIRONMENT);
  }

  /**
   * Creates a session mock whose realm returns the given realm name via {@code realm.getName()}.
   * The factory constructs the truststore URL via {@code realmUrlBuilder}.
   */
  private static KeycloakSession sessionWithRealm(String realmId, String realmName) {
    KeycloakSession session = mock(KeycloakSession.class);
    KeycloakContext ctx = mock(KeycloakContext.class);
    RealmModel realm = mock(RealmModel.class);
    when(session.getContext()).thenReturn(ctx);
    when(ctx.getRealm()).thenReturn(realm);
    when(realm.getId()).thenReturn(realmId);
    when(realm.getName()).thenReturn(realmName);
    return session;
  }

  /** Creates a session mock with no active realm (outbound HTTPS context). */
  private static KeycloakSession sessionWithNoRealm() {
    KeycloakSession session = mock(KeycloakSession.class);
    KeycloakContext ctx = mock(KeycloakContext.class);
    when(session.getContext()).thenReturn(ctx);
    when(ctx.getRealm()).thenReturn(null);
    return session;
  }

  @Test
  void rootCertIsClassifiedAsRoot() {
    UrlTruststoreProvider provider =
        UrlTruststoreProviderFactory.fetchAndBuild(
            certUrl("root-ca.pem"), HostnameVerificationPolicy.DEFAULT);

    Map<X500Principal, List<X509Certificate>> roots = provider.getRootCertificates();
    Map<X500Principal, List<X509Certificate>> intermediates =
        provider.getIntermediateCertificates();

    assertFalse(roots.isEmpty(), "Expected at least one root CA");
    assertTrue(intermediates.isEmpty(), "Expected no intermediate CAs for a self-signed cert");
    assertTrue(provider.getTruststore() != null);
  }

  @Test
  void intermediateCertIsClassifiedAsIntermediate() {
    UrlTruststoreProvider provider =
        UrlTruststoreProviderFactory.fetchAndBuild(
            certUrl("intermediate-ca.pem"), HostnameVerificationPolicy.DEFAULT);

    Map<X500Principal, List<X509Certificate>> roots = provider.getRootCertificates();
    Map<X500Principal, List<X509Certificate>> intermediates =
        provider.getIntermediateCertificates();

    assertTrue(roots.isEmpty(), "Expected no root CAs for a CA-signed cert");
    assertFalse(intermediates.isEmpty(), "Expected at least one intermediate CA");
  }

  @Test
  void chainPemClassifiesBothRootAndIntermediate() {
    UrlTruststoreProvider provider =
        UrlTruststoreProviderFactory.fetchAndBuild(
            certUrl("chain.pem"), HostnameVerificationPolicy.DEFAULT);

    Map<X500Principal, List<X509Certificate>> roots = provider.getRootCertificates();
    Map<X500Principal, List<X509Certificate>> intermediates =
        provider.getIntermediateCertificates();

    assertFalse(roots.isEmpty(), "Expected root CA from chain.pem");
    assertFalse(intermediates.isEmpty(), "Expected intermediate CA from chain.pem");
  }

  @Test
  void noGlobalUrlFallsBackToJvmTruststore() {
    UrlTruststoreProviderFactory factory = initFactoryNoGlobalUrl();

    // JVM cacerts contains well-known public CAs — should not be empty.
    TruststoreProvider globalProvider = factory.create(sessionWithNoRealm());

    assertNotNull(globalProvider);
    assertFalse(
        globalProvider.getRootCertificates().isEmpty(),
        "JVM truststore should contain public root CAs");
  }

  @Test
  void noGlobalUrlRealmCertNotFoundFallsBackToJvmTruststore() {
    UrlTruststoreProviderFactory factory = initFactoryNoGlobalUrl();
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";
    // "master" exits early — should fall back to JVM truststore.
    KeycloakSession masterSession = sessionWithRealm("master-id", "master");

    TruststoreProvider result = factory.create(masterSession);

    assertNotNull(result);
    assertFalse(
        result.getRootCertificates().isEmpty(),
        "Fallback to JVM truststore should contain public root CAs");
  }

  @Test
  void missingUrlThrows() {
    RuntimeException ex =
        assertThrows(
            RuntimeException.class,
            () ->
                UrlTruststoreProviderFactory.fetchAndBuild(
                    null, HostnameVerificationPolicy.DEFAULT));
    assertNotNull(ex);
  }

  @Test
  void unreachableUrlThrows() {
    RuntimeException ex =
        assertThrows(
            RuntimeException.class,
            () ->
                UrlTruststoreProviderFactory.fetchAndBuild(
                    "https://127.0.0.1:19999/nonexistent.pem", HostnameVerificationPolicy.DEFAULT));
    assertTrue(
        ex.getMessage().contains("Failed to connect to certificate URL")
            || ex.getMessage().contains("Failed to fetch certificates"),
        "Expected fetch error message, got: " + ex.getMessage());
  }

  // --- Realm-aware create() tests ---

  @Test
  void createReturnsRealmSpecificProviderForRealm() {
    UrlTruststoreProviderFactory factory = initFactory(certUrl("root-ca.pem"));
    // election event id "realm-chain" resolves to client-ca-realm-chain.pem (root + intermediate).
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";
    KeycloakSession session = sessionWithRealm("realm-1", "tenant-test-event-realm-chain");

    TruststoreProvider realmProvider = factory.create(session);

    assertNotNull(realmProvider);
    assertFalse(
        realmProvider.getRootCertificates().isEmpty(), "Expected root CA from realm truststore");
    assertFalse(
        realmProvider.getIntermediateCertificates().isEmpty(),
        "Expected intermediate CA from realm truststore");
  }

  /** Voter certificates are checked against {@code eventCas} only, outgoing TLS against global. */
  private static void assertEventRealmTrust(
      TruststoreProvider eventRealm, TruststoreProvider global, UrlTruststoreProvider eventCas) {
    assertEquals(eventCas.getRootCertificates(), eventRealm.getHttpsRootCertificates());
    assertEquals(eventCas.getRootCertificates(), eventRealm.getRootCertificates());
    assertEquals(
        eventCas.getIntermediateCertificates(), eventRealm.getHttpsIntermediateCertificates());
    assertEquals(eventCas.getIntermediateCertificates(), eventRealm.getIntermediateCertificates());
    assertSame(global.getTruststore(), eventRealm.getTruststore());
    assertSame(global.getSSLSocketFactory(), eventRealm.getSSLSocketFactory());
    assertSame(global.getPolicy(), eventRealm.getPolicy());
  }

  private static void assertNoVoterCertificateTrusted(
      TruststoreProvider eventRealm, TruststoreProvider global) throws Exception {
    assertTrue(eventRealm.getHttpsRootCertificates().isEmpty());
    assertTrue(eventRealm.getHttpsIntermediateCertificates().isEmpty());
    assertTrue(eventRealm.getRootCertificates().isEmpty());
    assertTrue(eventRealm.getIntermediateCertificates().isEmpty());
    // Keycloak refuses the login when the store is empty, and also when it is missing.
    assertEquals(0, eventRealm.getHttpsTruststore().size());
    assertSame(global.getTruststore(), eventRealm.getTruststore());
    assertSame(global.getSSLSocketFactory(), eventRealm.getSSLSocketFactory());
    assertTrue(eventRealm.getTruststore().size() > 0, "Outgoing TLS needs trusted CAs");
  }

  @Test
  void eventCasAreUsedForVoterCertificatesAndNotForOutgoingTls() {
    UrlTruststoreProviderFactory factory = initFactoryNoGlobalUrl();
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";

    TruststoreProvider eventRealm =
        factory.create(sessionWithRealm("realm-1", "tenant-test-event-realm-chain"));

    assertEventRealmTrust(
        eventRealm,
        factory.create(sessionWithNoRealm()),
        UrlTruststoreProviderFactory.fetchAndBuild(
            certUrl("client-ca-realm-chain.pem"), HostnameVerificationPolicy.DEFAULT));
    assertFalse(eventRealm.getHttpsRootCertificates().isEmpty());
    assertFalse(eventRealm.getHttpsIntermediateCertificates().isEmpty());
  }

  @Test
  void eventWithEmptyBundleTrustsNoVoterCertificateAndKeepsOutgoingTls(@TempDir Path dir)
      throws Exception {
    // Harvest answers 200 with an empty body for an event without certificate authorities.
    Path bundle = Files.createFile(dir.resolve("empty.pem"));
    UrlTruststoreProviderFactory factory = initFactoryNoGlobalUrl();
    factory.realmUrlBuilder = (harvest, electionEventId) -> bundle.toUri().toString();

    assertNoVoterCertificateTrusted(
        factory.create(sessionWithRealm("realm-1", "tenant-test-event-empty")),
        factory.create(sessionWithNoRealm()));
  }

  @Test
  void eventWithoutBundleTrustsNoVoterCertificate() throws Exception {
    UrlTruststoreProviderFactory factory = initFactoryNoGlobalUrl();
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";

    assertNoVoterCertificateTrusted(
        factory.create(sessionWithRealm("realm-1", "tenant-test-event-nonexistent")),
        factory.create(sessionWithNoRealm()));
  }

  @Test
  void failedFetchTrustsNoVoterCertificateUntilItSucceeds() throws Exception {
    byte[] bundle;
    try (InputStream pem = URI.create(certUrl("client-ca-realm-root.pem")).toURL().openStream()) {
      bundle = pem.readAllBytes();
    }
    AtomicInteger status = new AtomicInteger(503);
    HttpServer harvest = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
    harvest.createContext(
        "/",
        exchange -> {
          try (exchange) {
            exchange.sendResponseHeaders(status.get(), bundle.length);
            exchange.getResponseBody().write(bundle);
          }
        });
    harvest.start();
    try {
      // The URL stays the same: only a failure that is not cached can recover.
      String url = "http://127.0.0.1:" + harvest.getAddress().getPort() + "/pem";
      UrlTruststoreProviderFactory factory = initFactoryNoGlobalUrl();
      factory.realmUrlBuilder = (harvestUrl, electionEventId) -> url;
      KeycloakSession session = sessionWithRealm("realm-1", "tenant-test-event-1");

      assertNoVoterCertificateTrusted(
          factory.create(session), factory.create(sessionWithNoRealm()));

      status.set(200);
      assertFalse(factory.create(session).getHttpsRootCertificates().isEmpty());
    } finally {
      harvest.stop(0);
    }
  }

  @Test
  void eventRealmTrustsNoVoterCertificateWithoutHarvestDomainAndGlobalUrl() throws Exception {
    UrlTruststoreProviderFactory factory = initFactory(null, Map.of());

    assertNoVoterCertificateTrusted(
        factory.create(sessionWithRealm("realm-1", "tenant-test-event-1")),
        factory.create(sessionWithNoRealm()));
  }

  @Test
  void createFallsBackToConfiguredGlobalWhenEnvVarNotSet() {
    UrlTruststoreProviderFactory factory = initFactory(certUrl("root-ca.pem"), Map.of());
    KeycloakSession sessionWithRealm = sessionWithRealm("realm-1", "tenant-test-event-realm-root");
    KeycloakSession sessionNoRealm = sessionWithNoRealm();

    TruststoreProvider p1 = factory.create(sessionWithRealm);
    TruststoreProvider p2 = factory.create(sessionNoRealm);

    assertSame(p1, p2, "Both should be the global provider when env var is not set");
  }

  @Test
  void createFallsBackToGlobalForNonEventRealm() {
    UrlTruststoreProviderFactory factory = initFactory(certUrl("root-ca.pem"));
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";
    // Tenant-only realm names (no "-event-" infix) should fall back to global.
    KeycloakSession tenantSession = sessionWithRealm("tenant-id", "tenant-test");

    TruststoreProvider result = factory.create(tenantSession);

    assertNotNull(result);
    assertFalse(result.getRootCertificates().isEmpty(), "Should have global root CAs");
    assertTrue(
        result.getIntermediateCertificates().isEmpty(), "Global provider has no intermediates");
  }

  @Test
  void createFallsBackToGlobalWhenNoRealmContext() {
    UrlTruststoreProviderFactory factory = initFactory(certUrl("root-ca.pem"));
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";

    TruststoreProvider provider = factory.create(sessionWithNoRealm());

    assertNotNull(provider);
    assertFalse(provider.getRootCertificates().isEmpty(), "Global provider should have root CAs");
  }

  @Test
  void createCachesRealmProvider() {
    UrlTruststoreProviderFactory factory = initFactory(certUrl("root-ca.pem"));
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";

    TruststoreProvider p1 =
        factory.create(sessionWithRealm("realm-1", "tenant-test-event-realm-root"));
    TruststoreProvider p2 =
        factory.create(sessionWithRealm("realm-1", "tenant-test-event-realm-root"));

    assertSame(p1, p2, "Same realm should return the cached provider instance");
  }

  @Test
  void createFallsBackToGlobalWhenRealmCertNotFound() {
    UrlTruststoreProviderFactory factory = initFactory(certUrl("root-ca.pem"));
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";
    // "master" exits early — should silently use global provider.
    KeycloakSession masterSession = sessionWithRealm("master-id", "master");

    TruststoreProvider result = factory.create(masterSession);

    assertNotNull(result);
    // Should be the global provider (built from root-ca.pem), not an error.
    assertFalse(result.getRootCertificates().isEmpty(), "Should have global root CAs");
    assertTrue(
        result.getIntermediateCertificates().isEmpty(), "Global provider has no intermediates");
  }

  @Test
  void createCachesMissingBundleToAvoidRetry() {
    UrlTruststoreProviderFactory factory = initFactory(certUrl("root-ca.pem"));
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";
    // Use an event realm whose cert file does not exist.
    KeycloakSession masterSession1 =
        sessionWithRealm("missing-id", "tenant-test-event-nonexistent");
    KeycloakSession masterSession2 =
        sessionWithRealm("missing-id", "tenant-test-event-nonexistent");

    TruststoreProvider p1 = factory.create(masterSession1);
    TruststoreProvider p2 = factory.create(masterSession2);

    assertSame(p1, p2, "A missing bundle should be cached");
  }

  @Test
  void differentRealmsGetIndependentProviders() {
    UrlTruststoreProviderFactory factory = initFactory(certUrl("root-ca.pem"));
    factory.realmUrlBuilder =
        (harvest, electionEventId) -> certsBaseUrl() + "client-ca-" + electionEventId + ".pem";

    // realm-a → client-ca-realm-root.pem (root only)
    // realm-b → client-ca-realm-chain.pem (root + intermediate)
    TruststoreProvider pA =
        factory.create(sessionWithRealm("realm-a", "tenant-test-event-realm-root"));
    TruststoreProvider pB =
        factory.create(sessionWithRealm("realm-b", "tenant-test-event-realm-chain"));

    assertNotSame(pA, pB, "Different realms should get independent provider instances");
    assertFalse(
        pB.getIntermediateCertificates().isEmpty(),
        "realm-b uses realm-chain so should have intermediate CAs");
    assertTrue(
        pA.getIntermediateCertificates().isEmpty(),
        "realm-a uses realm-root so should have no intermediate CAs");
  }

  // --- Harvest endpoint resolution ---

  /**
   * Initialises a factory with the given environment and returns the per-realm CA URLs that the
   * default URL builder constructs for an event realm.
   */
  private static List<String> realmCaUrlsFor(Map<String, String> environment) {
    UrlTruststoreProviderFactory factory = initFactory(certUrl("root-ca.pem"), environment);
    List<String> builtUrls = new ArrayList<>();
    factory.realmUrlBuilder =
        factory.realmUrlBuilder.andThen(
            url -> {
              builtUrls.add(url);
              return certsBaseUrl() + "client-ca-realm-root.pem";
            });

    factory.create(sessionWithRealm("realm-1", "tenant-t1-event-e1"));
    return builtUrls;
  }

  @Test
  void realmCaUrlUsesHarvestUrlUnderRequireTls() {
    List<String> urls =
        realmCaUrlsFor(
            Map.of(
                HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "https://harvest.internal:8443",
                HarvestEndpoint.ENV_HARVEST_DOMAIN, "harvest:8400",
                HarvestEndpoint.ENV_HARVEST_TLS_POLICY, HarvestTlsPolicy.REQUIRE_TLS.name()));

    assertEquals(
        List.of("https://harvest.internal:8443/election-event/e1/certificate-authorities/pem"),
        urls);
  }

  @Test
  void realmCaUrlFallsBackToPlainHttpHarvestDomain() {
    List<String> urls = realmCaUrlsFor(Map.of(HarvestEndpoint.ENV_HARVEST_DOMAIN, "harvest:8400"));

    assertEquals(
        List.of("http://harvest:8400/election-event/e1/certificate-authorities/pem"), urls);
  }

  @Test
  void strictModeRejectsMissingHarvestEvenWithAGlobalBundle() {
    Map<String, String> strict =
        Map.of(HarvestEndpoint.ENV_HARVEST_TLS_POLICY, HarvestTlsPolicy.REQUIRE_TLS.name());
    assertThrows(IllegalStateException.class, () -> initFactory(certUrl("root-ca.pem"), strict));
    assertThrows(IllegalStateException.class, () -> initFactory(null, strict));
  }

  @Test
  void initRejectsPlainHttpHarvestWhenTlsIsRequired() {
    assertThrows(
        IllegalStateException.class,
        () ->
            initFactory(
                certUrl("root-ca.pem"),
                Map.of(
                    HarvestEndpoint.ENV_HARVEST_DOMAIN,
                    "harvest:8400",
                    HarvestEndpoint.ENV_HARVEST_TLS_POLICY,
                    HarvestTlsPolicy.REQUIRE_TLS.name())));
  }
}
