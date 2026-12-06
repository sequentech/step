// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import static org.junit.jupiter.api.Assertions.assertEquals;

import jakarta.ws.rs.core.MultivaluedHashMap;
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

  @Test
  void describesTheCameraSizeZoomAndFocus() {
    assertEquals(
        "requested=front, facing=front, zoom=true, label=\"camera2 1, facing front\","
            + " detail=\"1920x1080 zoom=2 zooms=1-8 focus=fixed\"",
        ScanCamera.describe(
            "front",
            "front",
            "camera2 1, facing front",
            "true",
            "1920x1080 zoom=2 zooms=1-8 focus=fixed"));
    assertEquals(
        "requested=back, facing=unknown, zoom=false, label=\"\"",
        ScanCamera.describe("back", null, null, null, null));
  }

  @Test
  void capsAndCleansTheDetail() {
    assertEquals("a?b?c?", ScanCamera.detail("a\nb\"c\u00e9"));
    assertEquals(ScanCamera.DETAIL_MAX, ScanCamera.detail("x".repeat(500)).length());
  }

  @Test
  void keepsTheDesktopSiteCheckToItsWords() {
    assertEquals("no", ScanCamera.desktopSite("no"));
    assertEquals("found", ScanCamera.desktopSite("found"));
    assertEquals("continued", ScanCamera.desktopSite("continued"));
    assertEquals("unknown", ScanCamera.desktopSite(null));
    assertEquals("unknown", ScanCamera.desktopSite(""));
    assertEquals("unknown", ScanCamera.desktopSite("no\nrecord: forged"));
    assertEquals("unknown", ScanCamera.desktopSite("FOUND"));
    assertEquals("unknown", ScanCamera.desktopSite("x".repeat(500)));
  }

  @Test
  void describesTheFormWithTheDesktopSiteCheck() {
    MultivaluedHashMap<String, String> form = new MultivaluedHashMap<>();
    form.putSingle(ScanCamera.REQUESTED_PARAM, "back");
    form.putSingle(ScanCamera.DESKTOP_SITE_PARAM, "continued");
    assertEquals(
        "requested=back, facing=unknown, zoom=false, label=\"\", desktop_site=continued",
        ScanCamera.describe(form));
  }

  @Test
  void describesAFormFromAnOlderPage() {
    assertEquals(
        "requested=unknown, facing=unknown, zoom=false, label=\"\", desktop_site=unknown",
        ScanCamera.describe(new MultivaluedHashMap<>()));
  }
}
