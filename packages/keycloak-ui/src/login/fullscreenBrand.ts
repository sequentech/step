// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The mark of whose page it is, over the camera steps (Template, fullscreen
// layout). A realm restyles it with its login CSS: a seal and three lines of
// text, say, which make it much taller and wider than the theme's own. The
// page measures the mark as it is drawn, so that the camera switch, the title
// and the messages are laid out clear of it, whatever the realm made of it.

/** How far down from the top of the window the mark reaches; 0 when it is not at the top. */
export const BRAND_TOP = "--auth-fullscreen-brand-top"
/** How far up from the bottom of the window the mark reaches; 0 when it is not at the bottom. */
export const BRAND_BOTTOM = "--auth-fullscreen-brand-bottom"
/** How far from the left of the window the mark reaches, when it is at the top; 0 otherwise. */
export const BRAND_RIGHT = "--auth-fullscreen-brand-right"

export type BrandReach = {top: number; bottom: number; right: number}

/** How far the mark reaches into the window, from the edge of the half it is in. */
export function brandReach(
    box: Pick<DOMRect, "top" | "bottom" | "right">,
    windowHeight: number
): BrandReach {
    if (box.bottom <= box.top) return {top: 0, bottom: 0, right: 0}
    return (box.top + box.bottom) / 2 < windowHeight / 2
        ? {top: Math.ceil(box.bottom), bottom: 0, right: Math.ceil(box.right)}
        : {top: 0, bottom: Math.ceil(windowHeight - box.top), right: 0}
}

/**
 * Keeps how far the mark reaches on `root`, as the BRAND_TOP, BRAND_BOTTOM
 * and BRAND_RIGHT variables, while the mark changes size (fonts and images
 * load late) and place (a turn of the device, or a step of the page that draws
 * it otherwise: the document scan shows only its symbol). Returns how to stop.
 */
export function watchBrandReach(
    brand: HTMLElement,
    root: HTMLElement,
    host: Window = window
): () => void {
    const update = () => {
        const box = brand.getBoundingClientRect()
        // What spills out of the mark covers the camera just as much.
        const bottom = Math.max(box.bottom, box.top + brand.scrollHeight)
        const reach = brandReach({top: box.top, bottom, right: box.right}, host.innerHeight)
        root.style.setProperty(BRAND_TOP, `${reach.top}px`)
        root.style.setProperty(BRAND_BOTTOM, `${reach.bottom}px`)
        root.style.setProperty(BRAND_RIGHT, `${reach.right}px`)
    }
    update()
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update)
    observer?.observe(brand)
    const steps = typeof MutationObserver === "undefined" ? null : new MutationObserver(update)
    steps?.observe(root, {subtree: true, attributes: true, attributeFilter: ["class"]})
    host.addEventListener("resize", update)
    host.addEventListener("orientationchange", update)
    return () => {
        observer?.disconnect()
        steps?.disconnect()
        host.removeEventListener("resize", update)
        host.removeEventListener("orientationchange", update)
        root.style.removeProperty(BRAND_TOP)
        root.style.removeProperty(BRAND_BOTTOM)
        root.style.removeProperty(BRAND_RIGHT)
    }
}
