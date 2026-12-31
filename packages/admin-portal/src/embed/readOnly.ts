// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Keeps the preview read-only where a screen does not ask for a permission before it lets
 * one edit: no text is typed or pasted into a field and no box is ticked, and the toolbars
 * that hold saves, imports, exports and creation are not shown (`readOnly.css`). Navigation,
 * tabs, accordions and menus still work. Writes would be refused anyway: the data
 * provider and the Apollo link answer none.
 */
export function installReadOnly(target: Document = document) {
    const editable = (node: EventTarget | null) =>
        node instanceof HTMLElement &&
        (node instanceof HTMLInputElement ||
            node instanceof HTMLTextAreaElement ||
            node.isContentEditable)
    const refuse = (event: Event) => {
        if (editable(event.target)) event.preventDefault()
    }
    const refuseToggle = (event: Event) => {
        const node = event.target
        if (node instanceof HTMLInputElement && ["checkbox", "radio"].includes(node.type))
            event.preventDefault()
    }
    for (const type of ["beforeinput", "paste", "drop", "cut"])
        target.addEventListener(type, refuse, true)
    target.addEventListener("click", refuseToggle, true)
}
