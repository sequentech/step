// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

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
  void keepsTheIPadBrowserCheckToItsWords() {
    assertEquals("no", ScanCamera.iPadBrowser("no"));
    assertEquals("found", ScanCamera.iPadBrowser("found"));
    assertEquals("continued", ScanCamera.iPadBrowser("continued"));
    assertEquals("unknown", ScanCamera.iPadBrowser(null));
    assertEquals("unknown", ScanCamera.iPadBrowser("found\nrecord: forged"));
    assertEquals("unknown", ScanCamera.iPadBrowser("Continued"));
  }

  @Test
  void keepsTheKindOfDeviceToTheWordsOfThePage() {
    assertEquals("ipad-safari", ScanCamera.userAgent("ipad-safari"));
    assertEquals("android-samsung", ScanCamera.userAgent("android-samsung"));
    assertEquals("other-other", ScanCamera.userAgent("other-other"));
    assertEquals("unknown", ScanCamera.userAgent(null));
    assertEquals("unknown", ScanCamera.userAgent(""));
    assertEquals("unknown", ScanCamera.userAgent("ipad"));
    assertEquals("unknown", ScanCamera.userAgent("ipad-"));
    assertEquals("unknown", ScanCamera.userAgent("-safari"));
    assertEquals("unknown", ScanCamera.userAgent("ipad-safari-chrome"));
    assertEquals("unknown", ScanCamera.userAgent("IPAD-SAFARI"));
    assertEquals("unknown", ScanCamera.userAgent("ipad-safari\nrecord: forged"));
    assertEquals(
        "unknown",
        ScanCamera.userAgent("Mozilla/5.0 (iPad; CPU OS 18_2 like Mac OS X) Safari/604.1"));
  }

  @Test
  void keepsTouchPointsToSmallNumbers() {
    assertEquals("0", ScanCamera.touchPoints("0"));
    assertEquals("5", ScanCamera.touchPoints("5"));
    assertEquals("255", ScanCamera.touchPoints("255"));
    assertEquals("5", ScanCamera.touchPoints("005"));
    assertEquals("unknown", ScanCamera.touchPoints("256"));
    assertEquals("unknown", ScanCamera.touchPoints("1000"));
    assertEquals("unknown", ScanCamera.touchPoints("-1"));
    assertEquals("unknown", ScanCamera.touchPoints("5.0"));
    assertEquals("unknown", ScanCamera.touchPoints("5\n"));
    assertEquals("unknown", ScanCamera.touchPoints(""));
    assertEquals("unknown", ScanCamera.touchPoints(null));
    assertEquals("unknown", ScanCamera.touchPoints("9".repeat(500)));
  }

  @Test
  void keepsTheIPadAndOrientationToTheirWords() {
    assertEquals("true", ScanCamera.iPad("true"));
    assertEquals("false", ScanCamera.iPad("false"));
    assertEquals("unknown", ScanCamera.iPad("yes"));
    assertEquals("unknown", ScanCamera.iPad(null));
    assertEquals("portrait-primary", ScanCamera.orientation("portrait-primary"));
    assertEquals("landscape-secondary", ScanCamera.orientation("landscape-secondary"));
    assertEquals("landscape", ScanCamera.orientation("landscape"));
    assertEquals("unknown", ScanCamera.orientation("unknown"));
    assertEquals("unknown", ScanCamera.orientation("upside-down"));
    assertEquals("unknown", ScanCamera.orientation("portrait\nrecord: forged"));
    assertEquals("unknown", ScanCamera.orientation(null));
  }

  @Test
  void describesTheFormWithTheDevice() {
    MultivaluedHashMap<String, String> form = new MultivaluedHashMap<>();
    form.putSingle(ScanCamera.REQUESTED_PARAM, "back");
    form.putSingle(ScanCamera.DESKTOP_SITE_PARAM, "no");
    form.putSingle(ScanCamera.IPAD_BROWSER_PARAM, "continued");
    form.putSingle(ScanCamera.USER_AGENT_PARAM, "ipad-safari");
    form.putSingle(ScanCamera.TOUCH_PARAM, "5");
    form.putSingle(ScanCamera.IPAD_PARAM, "true");
    form.putSingle(ScanCamera.ORIENTATION_PARAM, "portrait-primary");
    form.putSingle(ScanCamera.FACE_LABEL_PARAM, "Front Camera");
    form.putSingle(ScanCamera.FACE_DETAIL_PARAM, "1280x720 zoom=1");
    assertEquals(
        "requested=back, facing=unknown, zoom=false, label=\"\", desktop_site=no,"
            + " ipad_browser=continued, device=ipad-safari, touch=5, ipad=true,"
            + " orientation=portrait-primary, face_label=\"Front Camera\","
            + " face_detail=\"1280x720 zoom=1\"",
        ScanCamera.describe(form));
  }

  @Test
  void cleansTheFaceCamera() {
    MultivaluedHashMap<String, String> form = new MultivaluedHashMap<>();
    form.putSingle(ScanCamera.FACE_LABEL_PARAM, "Front\nrecord: \"forged\"");
    form.putSingle(ScanCamera.FACE_DETAIL_PARAM, "x".repeat(500));
    String line = ScanCamera.describe(form);
    assertTrue(line.contains(", face_label=\"Front?record: ?forged?\""), line);
    assertTrue(line.endsWith(", face_detail=\"" + "x".repeat(ScanCamera.DETAIL_MAX) + "\""), line);
    assertFalse(line.contains("\n"), line);
  }

  @Test
  void describesTheDeviceOfAStartOver() {
    MultivaluedHashMap<String, String> form = new MultivaluedHashMap<>();
    form.putSingle(ScanCamera.IPAD_BROWSER_PARAM, "found");
    form.putSingle(ScanCamera.USER_AGENT_PARAM, "ipad-chrome");
    assertEquals(
        "desktop_site=unknown, ipad_browser=found, device=ipad-chrome, touch=unknown,"
            + " ipad=unknown, orientation=unknown",
        ScanCamera.device(form));
  }

  @Test
  void describesAFormFromAnOlderPage() {
    assertEquals(
        "requested=unknown, facing=unknown, zoom=false, label=\"\", desktop_site=unknown,"
            + " ipad_browser=unknown, device=unknown, touch=unknown, ipad=unknown,"
            + " orientation=unknown",
        ScanCamera.describe(new MultivaluedHashMap<>()));
  }
}
