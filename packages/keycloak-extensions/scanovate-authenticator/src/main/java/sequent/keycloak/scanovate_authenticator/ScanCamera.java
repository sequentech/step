// SPDX-FileCopyrightText: 2026 Sequent Tech <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
package sequent.keycloak.scanovate_authenticator;

import jakarta.ws.rs.core.MultivaluedMap;
import java.util.Set;

/**
 * Which camera the document scan used, as the capture page posts it: the side asked for and the
 * side opened (front, back or unknown), the browser's name for the camera, whether it was zoomed to
 * a normal field, and the size, zoom and focus it opened with and could have. With it, what the
 * page's checks of the browser's settings found, the kind of device and browser, its touch points,
 * whether it is an iPad, how the screen is turned, and the face check's camera where the page saw
 * it. Technical data about the device, nothing of the voter. Whatever the browser sends is checked
 * here, so only these values reach the log.
 */
final class ScanCamera {
  static final String REQUESTED_PARAM = "camera_requested";
  static final String FACING_PARAM = "camera_facing";
  static final String LABEL_PARAM = "camera_label";
  static final String ZOOM_PARAM = "camera_zoom";
  static final String DETAIL_PARAM = "camera_detail";
  static final String DESKTOP_SITE_PARAM = "device_desktop_site";
  static final String IPAD_BROWSER_PARAM = "device_ipad_browser";
  static final String USER_AGENT_PARAM = "device_ua";
  static final String TOUCH_PARAM = "device_touch";
  static final String IPAD_PARAM = "device_ipad";
  static final String ORIENTATION_PARAM = "device_orientation";
  static final String FACE_LABEL_PARAM = "face_camera_label";
  static final String FACE_DETAIL_PARAM = "face_camera_detail";
  static final int LABEL_MAX = 100;
  static final int DETAIL_MAX = 160;
  static final int TOUCH_MAX = 255;

  private static final String UNKNOWN = "unknown";
  private static final Set<String> SIDES = Set.of("front", "back", UNKNOWN);
  // The capture page's DesktopSite and IPadBrowser values (device.ts).
  private static final Set<String> SETTING_CHECKS = Set.of("no", "found", "continued");
  // The two halves of the capture page's userAgentClass (device.ts), such as ipad-safari.
  private static final Set<String> SYSTEMS =
      Set.of("ipad", "iphone", "android", "chromeos", "windows", "mac", "linux", "other");
  private static final Set<String> BROWSERS =
      Set.of("samsung", "edge", "firefox", "opera", "webview", "chrome", "safari", "other");
  // The capture page's orientationOf (device.ts).
  private static final Set<String> ORIENTATIONS =
      Set.of(
          "portrait-primary",
          "portrait-secondary",
          "landscape-primary",
          "landscape-secondary",
          "portrait",
          "landscape",
          UNKNOWN);

  private ScanCamera() {}

  /**
   * The audit line's text, such as {@code requested=front, facing=front, zoom=true, label="...",
   * desktop_site=no, ipad_browser=no, device=ipad-chrome, touch=5, ipad=true,
   * orientation=portrait-primary, face_label="..."}.
   */
  static String describe(MultivaluedMap<String, String> form) {
    return describe(
            form.getFirst(REQUESTED_PARAM),
            form.getFirst(FACING_PARAM),
            form.getFirst(LABEL_PARAM),
            form.getFirst(ZOOM_PARAM),
            form.getFirst(DETAIL_PARAM))
        + ", "
        + device(form)
        + faceCamera(form);
  }

  /**
   * What the page tells of the device and found of its settings, such as {@code desktop_site=no,
   * ipad_browser=no, device=ipad-chrome, touch=5, ipad=true, orientation=portrait-primary}.
   */
  static String device(MultivaluedMap<String, String> form) {
    return "desktop_site="
        + desktopSite(form.getFirst(DESKTOP_SITE_PARAM))
        + ", ipad_browser="
        + iPadBrowser(form.getFirst(IPAD_BROWSER_PARAM))
        + ", device="
        + userAgent(form.getFirst(USER_AGENT_PARAM))
        + ", touch="
        + touchPoints(form.getFirst(TOUCH_PARAM))
        + ", ipad="
        + iPad(form.getFirst(IPAD_PARAM))
        + ", orientation="
        + orientation(form.getFirst(ORIENTATION_PARAM));
  }

  /** The face check's camera, where the page saw it: its name and its size, zoom and focus. */
  private static String faceCamera(MultivaluedMap<String, String> form) {
    String label = label(form.getFirst(FACE_LABEL_PARAM));
    String detail = detail(form.getFirst(FACE_DETAIL_PARAM));
    return (label.isEmpty() ? "" : ", face_label=\"" + label + "\"")
        + (detail.isEmpty() ? "" : ", face_detail=\"" + detail + "\"");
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
    return known(value, SETTING_CHECKS);
  }

  /**
   * What the page's iPad browser check found: {@code no}, {@code found} (the voter, in Chrome on an
   * iPad, was asked to turn on Request Desktop Site in Chrome) or {@code continued} (and went on
   * anyway); anything else is {@code unknown}.
   */
  static String iPadBrowser(String value) {
    return known(value, SETTING_CHECKS);
  }

  /**
   * The kind of device and browser, such as {@code ipad-safari}; anything else is {@code unknown}.
   */
  static String userAgent(String value) {
    if (value == null) return UNKNOWN;
    int dash = value.indexOf('-');
    if (dash < 0) return UNKNOWN;
    return SYSTEMS.contains(value.substring(0, dash))
            && BROWSERS.contains(value.substring(dash + 1))
        ? value
        : UNKNOWN;
  }

  /** The device's touch points, from 0 to {@link #TOUCH_MAX}; anything else is {@code unknown}. */
  static String touchPoints(String value) {
    if (value == null || value.isEmpty() || value.length() > 3) return UNKNOWN;
    for (char c : value.toCharArray()) {
      if (c < '0' || c > '9') return UNKNOWN;
    }
    int points = Integer.parseInt(value);
    return points <= TOUCH_MAX ? String.valueOf(points) : UNKNOWN;
  }

  /** How the screen is turned, in the page's words; anything else is {@code unknown}. */
  static String orientation(String value) {
    return known(value, ORIENTATIONS);
  }

  /**
   * Whether the page took the device for an iPad: {@code true}, {@code false} or {@code unknown}.
   */
  static String iPad(String value) {
    return "true".equals(value) || "false".equals(value) ? value : UNKNOWN;
  }

  static String side(String value) {
    return known(value, SIDES);
  }

  private static String known(String value, Set<String> words) {
    return value != null && words.contains(value) ? value : UNKNOWN;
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
