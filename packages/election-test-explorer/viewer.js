// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

"use strict"
const initial = JSON.parse(document.getElementById("data").textContent)
const live = initial === null
const byId = id => document.getElementById(id)
let rows = [], selectedId, filter = "all", downloadUrl

function make(tag, text, className) {
    const node = document.createElement(tag)
    if (text != null) node.textContent = text
    if (className) node.className = className
    return node
}

function badge(status) {
    const name = status === "running" && !live ? "Incomplete" : status
    return make("span", name, "badge " + status)
}

function timing(ms) {
    return make("span", ms == null ? "" : ms < 1000 ? ms + " ms" : (ms / 1000).toFixed(1) + " s", "time")
}

function results(tally) {
    const panel = make("section", null, "tally")
    const {candidate_totals: totals, elected_candidates: winners, turnout} = tally
    panel.append(make("h3", "Tally"), make("p",
        turnout.total_votes + " cast · " + turnout.eligible + " eligible · " + turnout.total_valid_votes +
        " valid · " + turnout.total_blank_votes + " blank · " + turnout.total_invalid_votes + " invalid"))
    const max = Math.max(1, ...Object.values(totals))
    for (const [name, votes] of Object.entries(totals)) {
        const bar = make("div", null, "candidate")
        const fill = make("div", null, "bar")
        fill.style.width = 100 * votes / max + "%"
        const track = make("div", null, "track")
        track.append(fill)
        bar.append(make("span", name), track, make("strong", votes))
        if (winners.includes(name)) bar.append(make("span", "Elected", "elected"))
        panel.append(bar)
    }
    const download = make("a", "Download tally summary (JSON)")
    downloadUrl = URL.createObjectURL(new Blob([JSON.stringify(tally, null, 2)], {type: "application/json"}))
    download.href = downloadUrl
    download.download = "tally-summary.json"
    panel.append(download)
    return panel
}

function downloads(files) {
    const panel = make("section", null, "downloads")
    panel.append(make("h3", "Downloads"))
    for (const {label, format, name} of files) {
        const link = make("a", label + " (" + format + ")")
        link.href = "./downloads/" + name
        link.download = name
        panel.append(link)
    }
    return panel
}

function ballotPreview(preview) {
    const figure = make("figure", null, "ballot-preview")
    const image = make("img")
    image.src = preview.dataUrl || preview.path
    image.alt = "Unmarked City council ballot showing Alice, Bob and Carol"
    const save = make("a", "Download PNG")
    save.href = preview.path
    save.download = "ballot-screen.png"
    const caption = make("figcaption")
    caption.append(make("strong", preview.label), make("span", "PC-08 · Voting Portal · before marking"), save)
    figure.append(caption, image)
    return figure
}

function inspect(row) {
    const panel = byId("scenario")
    if (downloadUrl) URL.revokeObjectURL(downloadUrl)
    panel.replaceChildren()
    if (!row) {
        panel.append(make("h2", rows.length ? "No matching scenarios" : "Waiting for the first run"),
            make("p", rows.length ? "Clear the search or switch to All." :
                "Start a test in the connected results directory. The timeline will update here."))
        return
    }
    const meta = make("div", null, "meta")
    meta.append(make("code", row.caseId), badge(row.status), timing(row.durationMs))
    if (row.sha) meta.append(make("code", row.sha.slice(0, 12)))
    panel.append(meta, make("h2", row.title))
    if (row.preview) panel.append(ballotPreview(row.preview))
    const list = make("ol")
    row.steps.forEach((step, index) => {
        const node = make("li", null, step.status)
        const label = make("div", null, "line")
        label.append(make("span", index + 1, "marker"), make("strong", step.title),
            timing(step.durationMs), badge(step.status))
        node.append(label)
        if (step.detail || step.expected || step.actual) {
            const diagnostic = make("div", null, "diagnostic")
            if (step.detail) diagnostic.append(make("p", step.detail, "diagnostic-detail"))
            const comparison = make("dl")
            if (step.expected) comparison.append(make("dt", "Expected"), make("dd", step.expected))
            if (step.actual) comparison.append(make("dt", "Observed"), make("dd", step.actual))
            if (comparison.children.length) diagnostic.append(comparison)
            node.append(diagnostic)
        }
        list.append(node)
    })
    panel.append(make("h3", "Timeline"), list)
    if (!row.steps.length) panel.append(make("p", "No steps recorded."))
    if (row.tally) panel.append(results(row.tally))
    if (row.downloads?.length) panel.append(downloads(row.downloads))
}

function render() {
    const query = byId("search").value.toLowerCase().trim()
    const found = rows.filter(row => (row.caseId + " " + row.title).toLowerCase().includes(query))
    const matches = found.filter(row => filter === "all" || row.status === filter)
    const selected = matches.find(row => row.caseId === selectedId) || matches[0]
    selectedId = selected?.caseId
    byId("count").textContent = rows.length
    for (const button of byId("filters").children) {
        const key = button.value
        const count = key === "all" ? found.length : found.filter(row => row.status === key).length
        button.textContent = key + " " + count
        button.setAttribute("aria-pressed", key === filter)
    }
    const nav = byId("cases")
    const active = document.activeElement
    nav.replaceChildren(...matches.map(row => {
        const button = make("button")
        button.value = row.caseId
        button.append(make("code", row.caseId), badge(row.status), make("strong", row.title))
        button.setAttribute("aria-current", row === selected)
        button.onclick = () => {
            selectedId = row.caseId
            render()
            if (matchMedia("(max-width: 760px)").matches) byId("scenario").scrollIntoView()
        }
        return button
    }))
    if (active && !active.isConnected) nav.querySelector('[aria-current="true"]')?.focus({preventScroll: true})
    inspect(selected)
}

for (const key of ["all", "failed", "passed"]) {
    const button = make("button")
    button.value = key
    button.onclick = () => { filter = key; render() }
    byId("filters").append(button)
}
byId("search").oninput = render
byId("mode").textContent = live ? "Live · read only" : "Saved run · read only"

async function refresh() {
    const notice = byId("notice")
    try {
        const response = await fetch("/runs.json", {cache: "no-store"})
        if (!response.ok) throw new Error()
        const next = await response.json()
        if (JSON.stringify(next) !== JSON.stringify(rows)) {
            rows = next
            render()
        }
        notice.hidden = true
    } catch {
        notice.textContent = "Updates paused. Showing the last valid snapshot. Retrying…"
        notice.hidden = false
    }
    setTimeout(refresh, 1500)
}

rows = initial || []
render()
if (live) refresh()
