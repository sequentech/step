// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
import css from "./accessibility.css?inline"
import {
    NAMES,
    SETTINGS,
    applySettings,
    currentSettings,
    readChoices,
    storeChoices,
    type Choices,
    type Setting,
} from "./accessibility/settings"
import base from "./base.css?inline"
import {DataElement, define, h, icon, sheetOf} from "./element"

/** `sequent-accessibility`: a button for a dialog with the size of the text, contrast and so on. */
export interface AccessibilityData {
    /** `accessibility` of the voting portal's translations, as it is there. */
    texts: Record<Setting, {label: string} & Record<string, string>> & {
        button: string
        title: string
        description: string
        reset: string
        close: string
        /** With `{{setting}}` and `{{value}}`. */
        applied: string
        resetDone: string
    }
}

export class Accessibility extends DataElement<AccessibilityData> {
    protected override readonly sheet = SHEET

    protected override show({texts}: AccessibilityData, signal: AbortSignal) {
        let choices: Choices = readChoices()
        const radios = new Map<string, HTMLInputElement>()
        const status = h("p", {class: "sequent-hidden", role: "status"})

        const update = () => {
            const settings = currentSettings(choices)
            applySettings(settings)
            for (const name of NAMES) {
                const radio = radios.get(`${name} ${settings[name]}`)
                if (radio !== undefined) radio.checked = true
            }
        }
        const choose = (name: Setting, value: string) => {
            choices = {...choices, [name]: value}
            storeChoices(choices)
            update()
            status.textContent = texts.applied
                .replace("{{setting}}", () => texts[name].label)
                .replace("{{value}}", () => texts[name][value] ?? value)
        }
        const reset = () => {
            choices = {}
            storeChoices(choices)
            update()
            status.textContent = texts.resetDone
        }

        const groups = NAMES.map((name) =>
            h(
                "fieldset",
                {class: "sequent-accessibility-setting"},
                h("legend", {}, texts[name].label),
                ...SETTINGS[name].values.map((value) => {
                    const radio = h("input", {
                        type: "radio",
                        name: `sequent-${name}`,
                        value,
                        onchange: () => choose(name, value),
                    })
                    radios.set(`${name} ${value}`, radio)
                    return h("label", {}, radio, texts[name][value] ?? value)
                })
            )
        )
        const dialog = h(
            "dialog",
            {class: "sequent-accessibility", "aria-labelledby": "sequent-accessibility-title"},
            // Of its own, so that a choice is never sent with the form of the page.
            h(
                "form",
                {method: "dialog", class: "sequent-stack"},
                h("h2", {id: "sequent-accessibility-title"}, texts.title),
                h("p", {}, texts.description),
                ...groups,
                status,
                h("button", {type: "button", class: "sequent-button", onclick: reset}, texts.reset),
                h("button", {class: "sequent-button primary"}, texts.close)
            )
        )
        const open = () => {
            status.textContent = ""
            dialog.showModal()
        }
        this.append(
            h(
                "button",
                {
                    type: "button",
                    class: "sequent-button quiet sequent-accessibility-button",
                    "aria-haspopup": "dialog",
                    onclick: open,
                },
                icon("accessibility"),
                texts.button
            ),
            dialog
        )
        for (const query of ["(prefers-contrast: more)", "(prefers-reduced-motion: reduce)"]) {
            matchMedia(query).addEventListener("change", update, {signal})
        }
        update()
    }
}

const SHEET = sheetOf(base + css)

define("sequent-accessibility", Accessibility)

// What was chosen before holds on every page that loads this, also on one without the button.
document.adoptedStyleSheets.push(SHEET)
applySettings(currentSettings(readChoices()))
