// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.harvest;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.List;
import java.util.Map;
import java.util.Optional;
import org.junit.jupiter.api.Test;

class HarvestEndpointTest {

  private static final String PATH = "/verify-application";

  private static Optional<HarvestEndpoint> resolve(Map<String, String> environment) {
    return HarvestEndpoint.fromEnvironment(environment::get);
  }

  @Test
  void usesHarvestUrlWhenSet() {
    Optional<HarvestEndpoint> endpoint =
        resolve(
            Map.of(
                HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "https://harvest.internal:8443/",
                HarvestEndpoint.ENV_HARVEST_DOMAIN, "harvest:8400"));

    assertEquals("https://harvest.internal:8443" + PATH, endpoint.orElseThrow().url(PATH));
  }

  @Test
  void fallsBackToPlainHttpHarvestDomain() {
    Optional<HarvestEndpoint> endpoint =
        resolve(Map.of(HarvestEndpoint.ENV_HARVEST_DOMAIN, "harvest:8400"));

    assertEquals("http://harvest:8400" + PATH, endpoint.orElseThrow().url(PATH));
  }

  @Test
  void isEmptyWhenNeitherUrlNorDomainIsSet() {
    assertTrue(resolve(Map.of()).isEmpty());
    assertTrue(
        resolve(
                Map.of(
                    HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, " ",
                    HarvestEndpoint.ENV_HARVEST_DOMAIN, ""))
            .isEmpty());
  }

  @Test
  void requireTlsRejectsMissingOrBlankAddress() {
    Map<String, String> strict =
        Map.of(HarvestEndpoint.ENV_HARVEST_TLS_POLICY, HarvestTlsPolicy.REQUIRE_TLS.name());
    IllegalStateException error = assertThrows(IllegalStateException.class, () -> resolve(strict));
    assertTrue(error.getMessage().contains(HarvestTlsPolicy.REQUIRE_TLS.name()));
    assertThrows(
        IllegalStateException.class,
        () ->
            resolve(
                Map.of(
                    HarvestEndpoint.ENV_HARVEST_TLS_POLICY, HarvestTlsPolicy.REQUIRE_TLS.name(),
                    HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, " ",
                    HarvestEndpoint.ENV_HARVEST_DOMAIN, "")));
  }

  @Test
  void requireTlsAcceptsHttpsHarvestUrl() {
    Optional<HarvestEndpoint> endpoint =
        resolve(
            Map.of(
                HarvestEndpoint.ENV_HARVEST_INTERNAL_URL,
                "https://harvest:8400",
                HarvestEndpoint.ENV_HARVEST_TLS_POLICY,
                HarvestTlsPolicy.REQUIRE_TLS.name()));

    assertEquals("https://harvest:8400" + PATH, endpoint.orElseThrow().url(PATH));
  }

  @Test
  void requireTlsRejectsPlainHttpHarvestUrl() {
    assertThrows(
        IllegalStateException.class,
        () ->
            resolve(
                Map.of(
                    HarvestEndpoint.ENV_HARVEST_INTERNAL_URL,
                    "http://harvest:8400",
                    HarvestEndpoint.ENV_HARVEST_TLS_POLICY,
                    HarvestTlsPolicy.REQUIRE_TLS.name())));
  }

  @Test
  void requireTlsRejectsHarvestDomainFallback() {
    assertThrows(
        IllegalStateException.class,
        () ->
            resolve(
                Map.of(
                    HarvestEndpoint.ENV_HARVEST_DOMAIN,
                    "harvest:8400",
                    HarvestEndpoint.ENV_HARVEST_TLS_POLICY,
                    HarvestTlsPolicy.REQUIRE_TLS.name())));
  }

  @Test
  void plaintextAllowedAcceptsPlainHttpHarvestUrl() {
    Optional<HarvestEndpoint> endpoint =
        resolve(
            Map.of(
                HarvestEndpoint.ENV_HARVEST_INTERNAL_URL,
                "http://harvest:8400",
                HarvestEndpoint.ENV_HARVEST_TLS_POLICY,
                HarvestTlsPolicy.PLAINTEXT_ALLOWED.name()));

    assertEquals("http://harvest:8400" + PATH, endpoint.orElseThrow().url(PATH));
  }

  @Test
  void rejectsUnknownTlsPolicy() {
    assertThrows(
        IllegalStateException.class,
        () ->
            resolve(
                Map.of(
                    HarvestEndpoint.ENV_HARVEST_DOMAIN, "harvest:8400",
                    HarvestEndpoint.ENV_HARVEST_TLS_POLICY, "require-tls")));
  }

  @Test
  void rejectsHarvestUrlWithUnsupportedScheme() {
    assertThrows(
        IllegalStateException.class,
        () -> resolve(Map.of(HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "ftp://harvest:8400")));
  }

  /** Paths are appended to the base URL, so a query or fragment there would swallow them. */
  @Test
  void rejectsHarvestUrlWithQueryOrFragment() {
    assertThrows(
        IllegalStateException.class,
        () ->
            resolve(
                Map.of(HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "https://harvest:8400?target=x")));
    assertThrows(
        IllegalStateException.class,
        () ->
            resolve(
                Map.of(HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "https://harvest:8400#section")));
    assertThrows(
        IllegalStateException.class,
        () ->
            resolve(Map.of(HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "https://harvest:8400/api?")));
  }

  /** A base URL with a path prefix keeps it, without a trailing slash, before the appended path. */
  @Test
  void keepsHarvestUrlBasePath() {
    Optional<HarvestEndpoint> endpoint =
        resolve(Map.of(HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "https://gateway:8443/harvest/"));

    assertEquals("https://gateway:8443/harvest" + PATH, endpoint.orElseThrow().url(PATH));
  }

  @Test
  void acceptsAnAtSignInTheBasePath() {
    Optional<HarvestEndpoint> endpoint =
        resolve(
            Map.of(
                HarvestEndpoint.ENV_HARVEST_INTERNAL_URL,
                "https://gateway:8443/team@district/harvest"));

    assertEquals(
        "https://gateway:8443/team@district/harvest" + PATH, endpoint.orElseThrow().url(PATH));
  }

  @Test
  void rejectsHarvestUrlWithoutHost() {
    assertThrows(
        IllegalStateException.class,
        () -> resolve(Map.of(HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "harvest:8400")));
    assertThrows(
        IllegalStateException.class,
        () -> resolve(Map.of(HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "https:///election-event")));
  }

  @Test
  void harvestDomainMayHaveAScheme() {
    assertEquals(
        "https://harvest.internal/path",
        HarvestEndpoint.fromEnvironment(
                Map.of(
                        HarvestEndpoint.ENV_HARVEST_DOMAIN,
                        "https://harvest.internal/",
                        HarvestEndpoint.ENV_HARVEST_TLS_POLICY,
                        "REQUIRE_TLS")
                    ::get)
            .orElseThrow()
            .url("/path"));
  }

  @Test
  void aProvidersOwnUrlTakesPrecedenceAndFollowsTheTlsPolicy() {
    Map<String, String> environment =
        Map.of(HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, "https://harvest:8400");
    assertEquals(
        "http://other:1/path",
        HarvestEndpoint.fromEnvironment(environment::get, "other:1").orElseThrow().url("/path"));
    assertEquals(
        "https://harvest:8400/path",
        HarvestEndpoint.fromEnvironment(environment::get, " ").orElseThrow().url("/path"));

    Map<String, String> requireTls =
        Map.of(
            HarvestEndpoint.ENV_HARVEST_INTERNAL_URL,
            "https://harvest:8400",
            HarvestEndpoint.ENV_HARVEST_TLS_POLICY,
            "REQUIRE_TLS");
    assertThrows(
        IllegalStateException.class,
        () -> HarvestEndpoint.fromEnvironment(requireTls::get, "http://other:1"));
  }

  @Test
  void refusesCredentialsWithoutRepeatingThem() {
    for (String url :
        List.of(
            "https://user:synthetic@harvest:8400",
            "https://user:synthetic%ZZ@harvest:8400",
            "https://user:synthetic%40harvest:8400",
            "https://harvest:8400?token=synthetic",
            "https://user:synthetic@harvest:bad",
            "https://user:synthetic/more@harvest:8400",
            "https://user:8400/synthetic@harvest:8400?",
            "user:synthetic@harvest:8400")) {
      IllegalStateException error =
          assertThrows(
              IllegalStateException.class,
              () -> resolve(Map.of(HarvestEndpoint.ENV_HARVEST_INTERNAL_URL, url)));
      assertFalse(error.getMessage().contains("synthetic"), url);
      assertNull(error.getCause(), url);
    }
  }

  @Test
  void rejectsCredentialsInTheLegacyDomainWithoutRepeatingThem() {
    for (String domain : List.of("user:synthetic@harvest:8400", "https://user:synthetic@harvest")) {
      IllegalStateException error =
          assertThrows(
              IllegalStateException.class,
              () -> resolve(Map.of(HarvestEndpoint.ENV_HARVEST_DOMAIN, domain)));
      assertFalse(error.getMessage().contains("synthetic"));
      assertNull(error.getCause());
    }
  }
}
