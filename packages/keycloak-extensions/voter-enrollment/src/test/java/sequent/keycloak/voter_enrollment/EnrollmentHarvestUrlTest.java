// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

package sequent.keycloak.voter_enrollment;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;

import java.io.IOException;
import java.util.Map;
import org.junit.jupiter.api.Test;

/** The enrollment steps reach harvest at the shared address, under its TLS policy. */
class EnrollmentHarvestUrlTest {

  private static final String PATH = LookupAndUpdateUser.VERIFY_APPLICATION_PATH;

  @Test
  void usesHarvestsInternalUrlOrItsDomain() throws Exception {
    Map<String, String> https =
        Map.of("HARVEST_INTERNAL_URL", "https://harvest:8400", "HARVEST_TLS_POLICY", "REQUIRE_TLS");
    Map<String, String> domain = Map.of("HARVEST_DOMAIN", "harvest:8400");

    assertEquals(
        "https://harvest:8400/verify-application",
        LookupAndUpdateUser.harvestUrl(https::get, PATH));
    assertEquals(
        "http://harvest:8400/verify-application",
        LookupAndUpdateUser.harvestUrl(domain::get, PATH));
  }

  @Test
  void refusesPlainHttpWhenTlsIsRequiredAndAMissingAddress() {
    Map<String, String> http =
        Map.of("HARVEST_DOMAIN", "harvest:8400", "HARVEST_TLS_POLICY", "REQUIRE_TLS");

    assertThrows(IOException.class, () -> LookupAndUpdateUser.harvestUrl(http::get, PATH));
    assertThrows(
        IOException.class,
        () -> LookupAndUpdateUser.harvestUrl(Map.<String, String>of()::get, PATH));
  }
}
