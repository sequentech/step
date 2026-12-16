// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import type {Page} from "@playwright/test"
import {test, expect, eventPath, type Portal} from "./fixtures"
import {review} from "./flow"

const NOTICE = "Your ballot is secret"
const WATERMARK = "Secret ballot · do not capture"
const COVER = "Your ballot is hidden"
const PRINT_LINE = "Printing the ballot isn't allowed."
const RETURN_REMINDER = /^Welcome back\. Remember that your ballot is secret/
const SCREENSHOT_REMINDER = /^Please don't take screenshots of your ballot/
const PRINT_REMINDER = /^Printing your ballot isn't allowed/

type ScreenCapturePolicy = "disabled" | "warn" | "warn-and-mask"

/** Publishes the election with the event's screen-capture policy, or without one. */
function publishWithPolicy(portal: Portal, policy?: ScreenCapturePolicy) {
    if (policy) Object.assign(portal.data.event.presentation, {screen_capture_policy: policy})
    portal.data.style.ballot_eml = JSON.stringify(portal.data.ballot)
    portal.publish()
}

async function openBallot(page: Page, portal: Portal) {
    await page.goto(`${portal.origin}${eventPath}?lang=en`)
    await page.getByRole("button", {name: /click to vote/i}).click()
    await expect(page.getByRole("button", {name: "Start Voting", exact: true})).toBeVisible()
}

/** What a switch to another tab or app does to the page, and the way back. */
const setVisibility = (page: Page, state: "hidden" | "visible") =>
    page.evaluate((visibilityState) => {
        Object.defineProperty(document, "visibilityState", {
            configurable: true,
            get: () => visibilityState,
        })
        Object.defineProperty(document, "hidden", {
            configurable: true,
            get: () => visibilityState === "hidden",
        })
        document.dispatchEvent(new Event("visibilitychange"))
    }, state)

const dispatchOnWindow = (page: Page, type: "blur" | "focus") =>
    page.evaluate((eventType) => window.dispatchEvent(new FocusEvent(eventType)), type)

/** Whether the cover is what the middle of the window shows. */
const coverIsOnTop = (page: Page) =>
    page.evaluate(() =>
        Boolean(
            document
                .elementFromPoint(window.innerWidth / 2, window.innerHeight / 2)
                ?.closest(".capture-cover")
        )
    )

const reminder = (page: Page, text: RegExp) =>
    page.locator(".capture-reminder-alert").filter({hasText: text})

async function closeReminder(page: Page, text: RegExp) {
    await reminder(page, text).getByRole("button", {name: "Close"}).click()
    await expect(reminder(page, text)).toHaveCount(0)
}

test("warn-and-mask: the voter is told, the ballot is marked, covered and kept off paper", async ({
    page,
    portal,
}) => {
    publishWithPolicy(portal, "warn-and-mask")
    await openBallot(page, portal)
    await expect(page.getByRole("note")).toContainText(NOTICE)

    await page.getByRole("button", {name: "Start Voting", exact: true}).click()
    await expect(page.getByRole("checkbox", {name: /Alice Example/})).toBeVisible()
    await expect(page.getByRole("note")).toHaveCount(0)
    const watermark = page.locator(".capture-watermark")
    await expect(watermark).toHaveAttribute("aria-hidden", "true")
    await expect(watermark).toHaveCSS("pointer-events", "none")
    await expect(watermark.locator("text").first()).toHaveText(WATERMARK)
    // The watermark lies over the ballot without taking the voter's clicks.
    await page.getByRole("checkbox", {name: /Alice Example/}).check()
    await expect(page.getByRole("checkbox", {name: /Alice Example/})).toBeChecked()

    await setVisibility(page, "hidden")
    await expect(page.getByText(COVER)).toBeVisible()
    expect(await coverIsOnTop(page)).toBe(true)
    await setVisibility(page, "visible")
    await expect(page.getByText(COVER)).toHaveCount(0)
    await expect(reminder(page, RETURN_REMINDER)).toBeVisible()
    await expect(reminder(page, RETURN_REMINDER)).toHaveCount(0)

    await dispatchOnWindow(page, "blur")
    await expect(page.getByText(COVER)).toBeVisible()
    await dispatchOnWindow(page, "focus")
    await expect(page.getByText(COVER)).toHaveCount(0)
    await expect(reminder(page, RETURN_REMINDER)).toBeVisible()
    await expect(reminder(page, RETURN_REMINDER)).toHaveCount(0)

    await page.keyboard.press("PrintScreen")
    await expect(reminder(page, SCREENSHOT_REMINDER)).toBeVisible()
    await closeReminder(page, SCREENSHOT_REMINDER)

    await page.evaluate(() =>
        window.addEventListener("keydown", (event) => {
            document.body.dataset.printShortcutRefused = String(event.defaultPrevented)
        })
    )
    await page.keyboard.press("Control+KeyP")
    await expect(reminder(page, PRINT_REMINDER)).toBeVisible()
    await expect(page.locator("body")).toHaveAttribute("data-print-shortcut-refused", "true")
    await closeReminder(page, PRINT_REMINDER)

    await page.emulateMedia({media: "print"})
    await expect(page.locator(".voting-screen")).toBeHidden()
    await expect(page.getByText(PRINT_LINE)).toBeVisible()
    await page.emulateMedia({media: "screen"})
    await expect(page.getByText(PRINT_LINE)).toBeHidden()

    await page.getByRole("button", {name: "Next", exact: true}).click()
    await expect(page.getByRole("heading", {name: /^Review your ballot/})).toBeVisible()
    await expect(page.getByRole("note")).toHaveCount(0)
    await expect(page.locator(".capture-watermark")).toHaveCount(1)
    await setVisibility(page, "hidden")
    await expect(page.getByText(COVER)).toBeVisible()
    await setVisibility(page, "visible")
    await expect(reminder(page, RETURN_REMINDER)).toBeVisible()
    await page.emulateMedia({media: "print"})
    await expect(page.locator(".review-screen")).toBeHidden()
    await expect(page.getByText(PRINT_LINE)).toBeVisible()
    await page.emulateMedia({media: "screen"})
})

test("warn-and-mask: the audit screen still prints the audited ballot", async ({page, portal}) => {
    publishWithPolicy(portal, "warn-and-mask")
    await review(page, portal)
    await page.getByRole("button", {name: "Audit ballot", exact: true}).click()
    await page.getByRole("button", {name: "Yes, discard my ballot to audit"}).click()
    await expect(page).toHaveURL(/\/audit/)
    await expect(page.locator(".capture-watermark")).toHaveCount(0)
    await expect(page.locator(".capture-print-notice")).toHaveCount(0)

    await page.emulateMedia({media: "print"})
    await expect(page.getByRole("button", {name: "Download", exact: true})).toBeVisible()
    await page.emulateMedia({media: "screen"})

    await page.evaluate(() => {
        window.print = () => {
            document.body.dataset.printed = "true"
        }
    })
    await page.getByRole("button", {name: "Print", exact: true}).click()
    await expect(page.locator("body")).toHaveAttribute("data-printed", "true")
    await setVisibility(page, "hidden")
    await expect(page.getByText(COVER)).toHaveCount(0)
})

test("warn: the voter is told and reminded, the ballot is marked but neither covered nor kept off paper", async ({
    page,
    portal,
}) => {
    publishWithPolicy(portal, "warn")
    await openBallot(page, portal)
    await expect(page.getByRole("note")).toContainText(NOTICE)
    await page.getByRole("button", {name: "Start Voting", exact: true}).click()
    await expect(page.getByRole("checkbox", {name: /Alice Example/})).toBeVisible()
    await expect(page.getByRole("note")).toHaveCount(0)
    await expect(page.locator(".capture-watermark text").first()).toHaveText(WATERMARK)

    await setVisibility(page, "hidden")
    await expect(page.getByText(COVER)).toHaveCount(0)
    await setVisibility(page, "visible")
    await expect(reminder(page, RETURN_REMINDER)).toBeVisible()
    await expect(reminder(page, RETURN_REMINDER)).toHaveCount(0)
    await page.keyboard.press("PrintScreen")
    await expect(reminder(page, SCREENSHOT_REMINDER)).toBeVisible()

    await page.emulateMedia({media: "print"})
    await expect(page.locator(".voting-screen")).toBeVisible()
    await expect(page.getByText(PRINT_LINE)).toHaveCount(0)
})

for (const [setting, policy] of [
    ["without a policy", undefined],
    ["with the policy disabled", "disabled"],
] as const) {
    test(`${setting} nothing changes`, async ({page, portal}) => {
        publishWithPolicy(portal, policy)
        await openBallot(page, portal)
        await expect(page.getByRole("note")).toHaveCount(0)
        await page.getByRole("button", {name: "Start Voting", exact: true}).click()
        await expect(page.getByRole("checkbox", {name: /Alice Example/})).toBeVisible()
        await expect(page.getByRole("note")).toHaveCount(0)
        await expect(page.locator(".capture-watermark")).toHaveCount(0)

        await setVisibility(page, "hidden")
        await setVisibility(page, "visible")
        await page.keyboard.press("PrintScreen")
        await expect(page.getByText(COVER)).toHaveCount(0)
        await expect(page.getByRole("alert")).toHaveCount(0)

        await page.emulateMedia({media: "print"})
        await expect(page.locator(".voting-screen")).toBeVisible()
    })
}
