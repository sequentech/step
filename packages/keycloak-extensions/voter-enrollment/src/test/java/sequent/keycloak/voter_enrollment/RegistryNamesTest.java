// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.voter_enrollment;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Test;

/** The registry voter's names an enrollment keeps. */
class RegistryNamesTest {
  /** The passport's given names never replace the registry voter's first and middle names. */
  @Test
  void enrollingWithAPassportKeepsTheRegistryNames() {
    assertTrue(LookupAndUpdateUser.keepsRegistryName("firstName", "philippinePassport"));
    assertTrue(LookupAndUpdateUser.keepsRegistryName("middleName", "philippinePassport"));
    assertFalse(LookupAndUpdateUser.keepsRegistryName("lastName", "philippinePassport"));
    assertFalse(LookupAndUpdateUser.keepsRegistryName("email", "philippinePassport"));
    assertFalse(LookupAndUpdateUser.keepsRegistryName("middleName", "philSysID"));
    assertFalse(LookupAndUpdateUser.keepsRegistryName("middleName", null));
  }
}
