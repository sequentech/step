# SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
# SPDX-License-Identifier: AGPL-3.0-only
"""Optional: camera enumeration/cycling with two fake devices + file-fed capture meta. Usage like headless_check.py."""
import os, sys, json
from playwright.sync_api import sync_playwright
S = sys.argv[1]; exe = os.environ.get("CHROME") or None; BASE = "https://localhost:8443"
def wait_cam(pg): pg.wait_for_function("document.getElementById('v').videoWidth > 0 && !document.getElementById('camPill').classList.contains('hidden')", timeout=15000)
with sync_playwright() as p:
    # A) two fake devices: enumerate, select, cycle, remember
    b = p.chromium.launch(executable_path=exe, args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream=device-count=2", "--ignore-certificate-errors"])
    ctx = b.new_context(ignore_https_errors=True, permissions=["camera"], viewport={"width": 390, "height": 844}, is_mobile=True, has_touch=True)
    pg = ctx.new_page(); errs = []; pg.on("pageerror", lambda e: errs.append(str(e)))
    pg.goto(BASE + "/capture"); wait_cam(pg)
    opts = pg.eval_on_selector_all("#camSel option", "os => os.map(o => o.textContent)")
    print("A cams in select:", opts)
    print("A pill:", pg.inner_text("#camPill"), "| info:", pg.inner_text("#camInfo"))
    labels = []
    for _ in range(3):
        pg.click("#switch"); pg.wait_for_timeout(800); wait_cam(pg); labels.append(pg.inner_text("#camPill"))
    print("A switch cycle:", labels)
    pg.reload(); wait_cam(pg); print("A after reload (remembered):", pg.inner_text("#camPill"))
    pg.click("#gear"); pg.select_option("#camSel", index=1); pg.click("#closeSheet"); pg.wait_for_timeout(800); wait_cam(pg)
    print("A select index1 ->", pg.inner_text("#camPill"))
    pg.screenshot(path=f"{S}/ui-cams-phone.png")
    ov = pg.evaluate("document.documentElement.scrollWidth > innerWidth"); print("A overflow-x:", ov, "errors:", errs)
    ctx.close(); b.close()
    # B) file-fed fake camera: max mode default, capture -> meta -> result/home
    b = p.chromium.launch(executable_path=exe, args=["--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream", f"--use-file-for-fake-video-capture={S}/fake.mjpeg", "--ignore-certificate-errors"])
    ctx = b.new_context(ignore_https_errors=True, permissions=["camera"], viewport={"width": 820, "height": 1180}, has_touch=True)
    pg = ctx.new_page(); errs = []; pg.on("pageerror", lambda e: errs.append(str(e)))
    pg.add_init_script("try{localStorage.clear()}catch(e){}")
    pg.goto(BASE + "/capture"); wait_cam(pg)
    print("B mode:", pg.eval_on_selector("#modes button.on", "b => b.dataset.mode"), "| pill:", pg.inner_text("#camPill"), "| info:", pg.inner_text("#camInfo"))
    pg.click("#shutter"); pg.wait_for_selector("#result:not(.hidden) .badge", timeout=60000)
    print("B result:", pg.inner_text("#result .card")[:90].replace("\n", " | "))
    href = pg.get_attribute("#result a.btn", "href"); cid = href.split("/")[-1]
    meta = pg.evaluate(f"fetch('/api/captures/{cid}').then(r => r.json()).then(d => d.meta)")
    print("B meta:", {k: meta.get(k) for k in ("camera_label", "camera_id_hash", "facing_mode", "capture_mode", "track_w", "track_h", "cameras_available")}, "constraints:", json.dumps(meta["camera"]["constraints"]))
    pg.goto(BASE + href); pg.wait_for_selector("#body .card"); print("B results banner:", pg.inner_text("#body .card")[:260].replace("\n", " | "))
    pg.goto(BASE + "/"); pg.wait_for_timeout(1500); print("B home row:", pg.inner_text("#rows tr")[:220].replace("\n", " | ").replace("\t", " | "))
    # scanovate mode A/B
    pg.goto(BASE + "/capture"); wait_cam(pg); pg.click("#gear"); pg.click("[data-mode=scanovate]"); pg.click("#closeSheet"); pg.wait_for_timeout(800); wait_cam(pg)
    print("B scanovate info:", pg.inner_text("#camInfo"))
    print("B errors:", errs)
    b.close()
