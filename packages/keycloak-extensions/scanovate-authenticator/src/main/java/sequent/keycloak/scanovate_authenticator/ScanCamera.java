// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import jakarta.ws.rs.core.MultivaluedMap;
import java.util.Set;

/**
 * Which camera the document scan used, as the capture page posts it: the side asked for and the
 * side opened (front, back or unknown), the browser's name for the camera, whether it was zoomed to
 * a normal field, and the size, zoom and focus it opened with and could have. Technical data about
 * the device, nothing of the voter. With it, what the page's desktop site check found. Whatever the
 * browser sends is checked here, so only these values reach the log.
 */
final class ScanCamera {
  static final String REQUESTED_PARAM = "camera_requested";
  static final String FACING_PARAM = "camera_facing";
  static final String LABEL_PARAM = "camera_label";
  static final String ZOOM_PARAM = "camera_zoom";
  static final String DETAIL_PARAM = "camera_detail";
  static final String DESKTOP_SITE_PARAM = "device_desktop_site";
  static final int LABEL_MAX = 100;
  static final int DETAIL_MAX = 160;

  private static final Set<String> SIDES = Set.of("front", "back", "unknown");
  // The capture page's DesktopSite values (device.ts).
  private static final Set<String> DESKTOP_SITE = Set.of("no", "found", "continued");

  private ScanCamera() {}

  /**
   * The audit line's text, such as {@code requested=front, facing=front, zoom=true, label="...",
   * desktop_site=no}.
   */
  static String describe(MultivaluedMap<String, String> form) {
    return describe(
            form.getFirst(REQUESTED_PARAM),
            form.getFirst(FACING_PARAM),
            form.getFirst(LABEL_PARAM),
            form.getFirst(ZOOM_PARAM),
            form.getFirst(DETAIL_PARAM))
        + ", desktop_site="
        + desktopSite(form.getFirst(DESKTOP_SITE_PARAM));
  }

  /** The audit line's text, with the camera's size, zoom and focus where the page told them. */
  static String describe(
      String requested, String facing, String label, String zoom, String detail) {
    String text = describe(requested, facing, label, zoom);
    String safe = detail(detail);
    return safe.isEmpty() ? text : text + ", detail=\"" + safe + "\"";
  }

  static String describe(String requested, String facing, String label, String zoom) {
    return "requested="
        + side(requested)
        + ", facing="
        + side(facing)
        + ", zoom="
        + "true".equals(zoom)
        + ", label=\""
        + label(label)
        + "\"";
  }

  /**
   * What the page's desktop site check found: {@code no}, {@code found} (the voter was asked to
   * turn the desktop site off) or {@code continued} (and went on anyway); anything else is {@code
   * unknown}.
   */
  static String desktopSite(String value) {
    return value != null && DESKTOP_SITE.contains(value) ? value : "unknown";
  }

  static String side(String value) {
    return value != null && SIDES.contains(value) ? value : "unknown";
  }

  /** The camera's name with anything but plain printable ASCII replaced, and capped. */
  static String label(String value) {
    if (value == null) return "";
    String capped = value.length() > LABEL_MAX ? value.substring(0, LABEL_MAX) : value;
    StringBuilder safe = new StringBuilder(capped.length());
    for (char c : capped.toCharArray()) {
      safe.append(c >= 0x20 && c < 0x7f && c != '"' && c != '\\' ? c : '?');
    }
    return safe.toString();
  }

  /**
   * The camera's size, zoom and focus, such as {@code 1280x720 zoom=1 focus=continuous}: only
   * letters, digits and {@code " .,=:-_"} are kept, the rest replaced, and capped.
   */
  static String detail(String value) {
    if (value == null) return "";
    String capped = value.length() > DETAIL_MAX ? value.substring(0, DETAIL_MAX) : value;
    StringBuilder safe = new StringBuilder(capped.length());
    for (char c : capped.toCharArray()) {
      boolean plain =
          (c >= 'a' && c <= 'z')
              || (c >= 'A' && c <= 'Z')
              || (c >= '0' && c <= '9')
              || " .,=:-_".indexOf(c) >= 0;
      safe.append(plain ? c : '?');
    }
    return safe.toString();
  }
}
