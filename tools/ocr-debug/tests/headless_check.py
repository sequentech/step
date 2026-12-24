# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Optional UI check: phone/tablet viewports, fake camera fed by <workdir>/fake.mjpeg (an MJPEG of synth.py output).

Usage: CHROME=/path/to/chrome python tests/headless_check.py <workdir>   (server running on 8443; needs playwright).
Screenshots go to <workdir>/ui-*.png.
"""
import os, sys
from playwright.sync_api import sync_playwright
S = sys.argv[1]
exe = os.environ.get("CHROME") or None
BASE = "https://localhost:8443"
with sync_playwright() as p:
    b = p.chromium.launch(executable_path=exe, args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream",
        f"--use-file-for-fake-video-capture={S}/fake.mjpeg", "--ignore-certificate-errors"])
    for name, vp in (("phone", (390, 844)), ("tablet", (820, 1180)), ("phone-landscape", (844, 390))):
        ctx = b.new_context(ignore_https_errors=True, permissions=["camera"], viewport={"width": vp[0], "height": vp[1]},
                            is_mobile=name.startswith("phone"), has_touch=True, device_scale_factor=2)
        pg = ctx.new_page(); logs = []
        pg.on("console", lambda m: logs.append(m.text) if m.type in ("error", "warning") else None)
        pg.on("pageerror", lambda e: logs.append("PAGEERROR " + str(e)))
        pg.goto(BASE + "/capture")
        pg.wait_for_function("document.getElementById('v').videoWidth > 0", timeout=15000)
        pg.wait_for_timeout(300)
        ov = pg.evaluate("[document.documentElement.scrollWidth, innerWidth, document.documentElement.scrollHeight, innerHeight]")
        sh = pg.locator("#shutter").bounding_box()
        vis = sh["x"] >= 0 and sh["y"] >= 0 and sh["x"] + sh["width"] <= vp[0] and sh["y"] + sh["height"] <= vp[1]
        mir = pg.evaluate("document.getElementById('frame').classList.contains('mirror')")
        print(f"[{name}] overflow-x={ov[0] > ov[1]} overflow-y={ov[2] > ov[3]} shutter={sh['width']:.0f}px visible={vis} mirrored={mir} info={pg.inner_text('#camInfo')!r}")
        pg.screenshot(path=f"{S}/ui-{name}-camera.png")
        if name == "phone":
            pg.click("#mirror"); m2 = pg.evaluate("document.getElementById('frame').classList.contains('mirror')")
            pg.reload(); pg.wait_for_function("document.getElementById('v').videoWidth > 0", timeout=15000)
            m3 = pg.evaluate("document.getElementById('frame').classList.contains('mirror')")
            print(f"  mirror toggle -> {m2}, after reload -> {m3} (remembered)")
            pg.click("#mirror")
            pg.click("#gear"); pg.wait_for_timeout(200); pg.screenshot(path=f"{S}/ui-{name}-settings.png")
            pg.click("#closeSheet")
        pg.click("#shutter")
        pg.wait_for_selector("#busy:not(.hidden)", timeout=5000)
        pg.screenshot(path=f"{S}/ui-{name}-busy.png")
        pg.wait_for_selector("#result:not(.hidden) .badge", timeout=60000)
        ov = pg.evaluate("[document.getElementById('result').scrollWidth, innerWidth]")
        print(f"  result: {pg.inner_text('#result .card')[:220]!r} overflow-x={ov[0] > ov[1]}")
        pg.screenshot(path=f"{S}/ui-{name}-result.png", full_page=True)
        pg.click("#retake"); pg.wait_for_selector("#result.hidden", state="attached", timeout=5000)
        if name == "tablet":
            with pg.expect_navigation():
                pg.click("#shutter"); pg.wait_for_selector("#result:not(.hidden) .badge", timeout=60000); pg.click("text=View details")
            pg.wait_for_selector("#body .card", timeout=10000)
            print("  details:", pg.inner_text("#body .card")[:160].replace("\n", " | "))
        print("  logs:", logs)
        ctx.close()
    b.close()
