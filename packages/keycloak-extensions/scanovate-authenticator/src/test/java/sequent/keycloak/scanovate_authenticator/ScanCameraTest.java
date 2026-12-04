// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import static org.junit.jupiter.api.Assertions.assertEquals;

import org.junit.jupiter.api.Test;

class ScanCameraTest {
  @Test
  void describesTheCameraTheScanUsed() {
    assertEquals(
        "requested=front, facing=front, zoom=true, label=\"Front Ultra Wide Camera\"",
        ScanCamera.describe("front", "front", "Front Ultra Wide Camera", "true"));
  }

  @Test
  void keepsOnlyKnownValues() {
    assertEquals(
        "requested=unknown, facing=unknown, zoom=false, label=\"\"",
        ScanCamera.describe("side\nx", null, null, "yes"));
  }

  @Test
  void capsAndCleansTheLabel() {
    assertEquals("a?b?c?", ScanCamera.label("a\nb\"cé"));
    assertEquals(ScanCamera.LABEL_MAX, ScanCamera.label("x".repeat(500)).length());
  }
}
