// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// Only the browser interaction lives here. Rust owns the election lifecycle and proof.
import { strict as assert } from "node:assert";
import { readFile, writeFile } from "node:fs/promises";
import { chromium } from "playwright-core";
import { castThroughExpectedDialog } from "./cast-dialog-controls.mjs";

const portal = "http://localhost:3000";
const issuer = "http://keycloak:8090";
const deadline = 90000;
const candidate = ".voting-screen .contest .candidate-item";
const title = ".candidate-title";
const input = "input.candidate-input";
const review = ".review-screen";
const help = ".review-ballot-id-help-dialog";
const id = text => {
    const ids = text.toLowerCase().match(/\b[0-9a-f]{16,}\b/g);
    assert.equal(ids?.length, 1);
    return ids[0];
};

async function journey(path) {
    const { tenant, event, user, case: name, dialog, custom, help: inHelp } = JSON.parse(await readFile(path + "/browser-input.json"));
    assert(/^PC-0(?:[1-8]|8[ab]|[47]c)$/.test(name) && typeof custom === "boolean" && typeof inHelp === "boolean");
    assert(["none", "confirm", "unfilled"].includes(dialog));
    const capture = name === "PC-08";
    const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
    assert(uuid.test(tenant) && uuid.test(event) && /^e2e-[0-9a-f]{12}-a1$/.test(user));
    assert.equal(process.env.STEP_E2E_NATIVE_PLURALITY, "true");
    assert.equal(process.env.VOTING_PORTAL_URL, portal);
    const endpoint = "ws://voting-portal:3333/";
    assert.equal(process.env.PORTAL_BROWSER_WS_ENDPOINT, endpoint);
    const browser = await chromium.connect(endpoint, {
        timeout: 30000,
        headers: { "x-playwright-launch-options": JSON.stringify({headless: true}) },
    });
    try {
        const context = await browser.newContext({
            viewport: { width: 1280, height: 900 }, locale: "en-US", acceptDownloads: true,
        });
        const page = await context.newPage();
        page.setDefaultTimeout(30000);
        const loc = selector => page.locator(selector);
        const wait = target => target.waitFor({ timeout: deadline });
        const names = async selector => (await loc(selector).allInnerTexts()).map(s => s.trim());
        const chooser = loc(".election-item .click-to-vote-button").first();
        const login = loc("#kc-login");
        checkpoint = "Sign in to the synthetic election";
        await page.goto(portal + "/tenant/" + tenant + "/event/" + event + "/login?lang=en");
        // Never fill fields if the browser was redirected outside the disposable issuer.
        await wait(login.or(chooser).first());
        const realmPath = "/realms/tenant-" + tenant + "-event-" + event + "/";
        const identityUrl = new URL(page.url());
        assert.equal(identityUrl.origin, issuer);
        assert(identityUrl.pathname.startsWith(realmPath));
        const action = new URL(await loc("#kc-form-login").getAttribute("action"), identityUrl);
        assert.equal(action.origin, issuer);
        assert.equal(action.pathname, realmPath + "login-actions/authenticate");
        await loc('input[name="username"]').fill(user);
        await loc('input[name="password"]').fill(user);
        await login.click();
        await wait(chooser);
        assert(await page.evaluate(() => window.isSecureContext));
        await chooser.click();

        const start = async () => {
            const startButton = loc(".start-voting-button");
            await wait(startButton.or(loc(".demo-dialog")).first());
            assert(!(await loc(".demo-dialog").isVisible()));
            const eligibility = loc(".security-confirmation-checkbox input[type=checkbox]");
            if (await eligibility.isVisible()) await eligibility.check();
            await startButton.click();
            await wait(loc(".voting-screen .next-button"));
            await wait(loc(candidate).first());
            assert.deepEqual(await names(candidate + " " + title), custom ? ["Carol", "Alice", "Bob"] : ["Alice", "Bob", "Carol"]);
        };
        checkpoint = "Check the published ballot and capture its unmarked body";
        await start();
        if (capture) {
            const screen = loc(".voting-screen.screen");
            const captureUrl = new URL(page.url());
            assert.equal(captureUrl.origin, portal);
            assert(!/code=|state=|token|session_state|password/i.test(captureUrl.search + captureUrl.hash));
            assert.equal(await loc('input[type="password"]').count(), 0);
            assert.equal((await screen.locator(".contest-description").innerText()).trim(), "Vote for no more than 2");
            assert.equal(await screen.locator(input + ":checked").count(), 0);
            await screen.screenshot({path: path + "/ballot-screen.png", animations: "disabled"});
        }

        const reviewAlice = async () => {
            await loc(candidate).filter({hasText: "Alice"}).locator(title).click();
            assert.equal(await loc(candidate + " " + input + ":checked").count(), 1);
            await loc(".voting-screen .next-button").click();
            const cast = loc(review + " .cast-ballot-button");
            const warning = loc(".ballot-validation-dialog .dialog-paper");
            await wait(cast.or(warning).first());
            assert(!(await warning.isVisible()));
            assert.deepEqual(await names(review + " .contest .candidate-item " + title), ["Alice"]);
            return id(await loc(review + " .hash-text").innerText());
        };
        checkpoint = "Review Alice only and check the configured Audit location";
        const challenged = await reviewAlice();
        const direct = loc(".review-actions .actions-container .audit-button");
        assert.equal(await direct.count(), inHelp ? 0 : 1);
        if (inHelp) {
            await loc(review + " .hash-help-button").click();
            await loc(help + " .audit-button").click();
        } else {
            await direct.click();
        }
        await loc(".audit-ballot-dialog .ok-button").click();
        checkpoint = "Download the challenge privately";
        const downloadButton = loc(".audit-screen .download-auditable-ballot-button");
        await wait(downloadButton);
        const [download] = await Promise.all([page.waitForEvent("download"), downloadButton.click()]);
        await download.saveAs(path + "/challenged-ballot.json");

        // The Rust process checks the challenge and confirms nothing was cast.
        // Both browser phases share this same fresh context and in-memory session.
        await writeFile(path + "/challenge-ready.json", JSON.stringify({challenged}), {flag: "wx", mode: 0o600});
        checkpoint = "Wait for the Rust challenge checkpoint";
        const until = Date.now() + 300000;
        while (true) {
            try {
                assert.equal(await readFile(path + "/continue", "utf8"), "verified");
                break;
            } catch (err) {
                if (err.code !== "ENOENT" || Date.now() >= until) throw err;
            }
            await new Promise(resolve => setTimeout(resolve, 100));
        }

        checkpoint = "Cast after exactly the configured dialog";
        await loc(".audit-screen .restart-voting-button").click();
        await start();
        const fresh = await reviewAlice();
        assert.notEqual(fresh, challenged);
        const result = await castThroughExpectedDialog(page, dialog, wait);
        const received = id(await result.innerText());
        assert.equal(received, fresh);
        await writeFile(path + "/receipt.json", JSON.stringify({received}), {flag: "wx", mode: 0o600});
    } finally {
        await browser.close();
    }
}

let checkpoint = "Connect to the private Playwright service";
journey(process.argv[2]).catch(() => {
    // Browser traces, URLs, credentials, ballot IDs, and openings stay out of logs.
    process.stderr.write(checkpoint + "\n");
    process.exitCode = 1;
});
