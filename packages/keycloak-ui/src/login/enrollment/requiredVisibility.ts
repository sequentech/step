// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

const CONTROLS = "input[required], select[required], textarea[required]"

/**
 * Shows a required field's block whatever the realm's loginCustomCss says: inline !important
 * declarations win over any stylesheet's. An optional field gets its own styling back.
 */
export function keepRequiredVisible(block: HTMLElement, required: boolean): void {
    for (const property of ["display", "visibility"]) block.style.removeProperty(property)
    if (!required) return
    block.style.setProperty("display", "block", "important")
    block.style.setProperty("visibility", "visible", "important")
}

/**
 * The last word before the browser validates: a required control the page still can't show
 * (realm CSS hid an element around it) stops being required, so the browser posts the form and
 * the server's validation answers instead of a silent "not focusable" refusal. Returns the names
 * it released.
 */
export function releaseHiddenRequired(form: HTMLFormElement | null): string[] {
    if (form === null) return []
    const released: string[] = []
    for (const control of form.querySelectorAll<
        HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement
    >(CONTROLS)) {
        if (control.type === "hidden" || typeof control.checkVisibility !== "function") continue
        if (control.checkVisibility({visibilityProperty: true})) continue
        control.required = false
        released.push(control.name || control.id)
    }
    if (released.length > 0) {
        console.warn(`Hidden required fields not enforced by the browser: ${released.join(", ")}`)
    }
    return released
}
