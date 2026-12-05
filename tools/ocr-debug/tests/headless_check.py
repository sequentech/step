# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Optional end-to-end check with a fake camera fed by a synthetic page (needs `pip install playwright`).

Usage: python tests/headless_check.py <workdir-with-fake.mjpeg-and-synth.jpg>  (server running on 8443/8080).
Set CHROME=/path/to/chrome to pick the browser binary; default is Playwright's own.
"""
import os
import sys
from playwright.sync_api import sync_playwright
S = sys.argv[1]
exe = os.environ.get("CHROME") or None
with sync_playwright() as p:
    b = p.chromium.launch(executable_path=exe, args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream",
        f"--use-file-for-fake-video-capture={S}/fake.mjpeg", "--ignore-certificate-errors"])
    ctx = b.new_context(ignore_https_errors=True, permissions=["camera"], viewport={"width": 412, "height": 915})
    pg = ctx.new_page()
    logs = []
    pg.on("console", lambda m: logs.append(m.text))
    pg.on("pageerror", lambda e: logs.append("PAGEERROR " + str(e)))
    pg.goto("https://localhost:8443/")
    pg.wait_for_selector(".qr svg", timeout=10000)
    print("home qr ok, url:", pg.inner_text("#qrs"))
    pg.goto("https://localhost:8443/capture")
    pg.fill("#label", "headless-chromium")
    pg.click("#start")
    pg.wait_for_function("document.getElementById('v').videoWidth > 0", timeout=10000)
    print("camInfo:", pg.inner_text("#camInfo"))
    pg.screenshot(path=f"{S}/capture.png")
    pg.click("#shutter")
    pg.wait_for_selector("#res h3", timeout=60000)
    print("status:", pg.inner_text("#status"))
    print("res:", pg.inner_text("#res")[:400])
    pg.screenshot(path=f"{S}/capture_res.png", full_page=True)
    href = pg.get_attribute("#status a", "href")
    pg.goto("https://localhost:8443" + href)
    pg.wait_for_selector("#body .card", timeout=10000)
    pg.select_option("#pipe", "inline")
    pg.click("#rerun")
    pg.wait_for_function("document.getElementById('rstat').textContent.startsWith('done')", timeout=60000)
    print("rerun:", pg.inner_text("#rstat"), "|", pg.inner_text("#title"))
    # front camera toggle
    pg.goto("https://localhost:8443/capture"); pg.click("#facing"); pg.click("#start")
    pg.wait_for_function("document.getElementById('v').videoWidth > 0", timeout=10000)
    print("front camInfo:", pg.inner_text("#camInfo"))
    # HTTP fallback page: camera disabled message, file input present
    pg.goto("http://localhost:8080/capture"); pg.click("#start")
    print("http camInfo:", pg.inner_text("#camInfo"))
    pg.click("#tabFile"); pg.set_input_files("#file", f"{S}/synth.jpg")
    pg.wait_for_selector("#res h3", timeout=60000)
    print("http file:", pg.inner_text("#res h3"))
    print("logs:", logs)
    b.close()
