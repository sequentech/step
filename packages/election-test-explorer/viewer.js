// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

"use strict"
const initial = JSON.parse(document.getElementById("data").textContent)
const live = initial === null
const byId = id => document.getElementById(id)
const STATUSES = ["all", "failed", "passed", "skipped", "not-run"]
const NAMES = {passed: "Passed", failed: "Failed", skipped: "Skipped", "not-run": "Not run", running: "Running"}
let report = {runs: [], tests: []}, inspected, selectedId, filter = "all", lane = "all"
const opened = new Set()

function make(tag, text, className) {
    const node = document.createElement(tag)
    if (text != null) node.textContent = text
    if (className) node.className = className
    return node
}

// Robot marks rich messages with *HTML*, for instance the note Rebot's --merge puts on a
// re-executed test. Show their text: the parser runs no scripts and the result is only
// ever set as textContent.
function messageText(message) {
    if (!message.startsWith("*HTML*")) return message
    const html = message.slice(6).replace(/<(br|hr)\s*\/?>/gi, "\n")
    const text = new DOMParser().parseFromString(html, "text/html").body.textContent
    return text.replace(/\n{3,}/g, "\n\n").trim()
}

function badge(status) {
    const name = status === "running" && !live ? "Incomplete" : NAMES[status] || status
    return make("span", name, "badge " + status)
}

function timing(ms) {
    if (ms == null) return make("span", "", "time")
    const text = ms < 1000 ? ms + " ms" : ms < 60000 ? (ms / 1000).toFixed(1) + " s" :
        Math.floor(ms / 60000) + " min " + Math.round(ms % 60000 / 1000) + " s"
    return make("span", text, "time")
}

// The Given/When/Then words lead a story step; show them apart from the sentence.
function sentence(title) {
    const node = make("span", null, "sentence")
    const match = /^(Given|When|Then|And|But) (.*)$/s.exec(title)
    if (match) node.append(make("b", match[1] + " ", "gherkin"), match[2])
    else node.append(title)
    return node
}

function stepNode(item, path) {
    const node = make("li", null, "step " + item.status + (item.kind ? " kind-" + item.kind.toLowerCase() : ""))
    const head = make("div", null, "line")
    if (item.kind) head.append(make("span", {SETUP: "Setup", TEARDOWN: "Teardown"}[item.kind] || item.kind, "kind"))
    head.append(sentence(item.title))
    if (item.args?.length) {
        const args = make("span", null, "args")
        for (const arg of item.args) args.append(make("code", arg))
        head.append(args)
    }
    head.append(timing(item.durationMs), badge(item.status))
    if (item.message) {
        node.append(head, make("pre", messageText(item.message), "message"))
    } else {
        node.append(head)
    }
    if (item.steps?.length) {
        const details = make("details")
        // Open the path to a failure, and whatever the reader opened before a refresh.
        details.open = opened.has(path) || item.status === "failed"
        details.ontoggle = () => details.open ? opened.add(path) : opened.delete(path)
        details.append(make("summary", item.steps.length + (item.steps.length === 1 ? " inner step" : " inner steps")))
        const list = make("ol")
        item.steps.forEach((child, index) => list.append(stepNode(child, path + "." + index)))
        details.append(list)
        node.append(details)
    }
    if (item.truncated) node.append(make("p", "Deeper steps are in output.xml.", "note"))
    return node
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

function runSummary() {
    const panel = byId("runs")
    panel.replaceChildren(...report.runs.map((run, index) => {
        const button = make("button", null, "run")
        button.value = index
        button.setAttribute("aria-pressed", lane === String(index))
        const counts = run.counts
        button.append(make("strong", run.label || run.name), badge(run.complete ? run.status : "running"),
            make("span", counts.passed + " passed · " + counts.failed + " failed · " + counts.skipped + " skipped" +
                (counts["not-run"] ? " · " + counts["not-run"] + " not run" : ""), "counts"))
        if (run.metadata?.["Background seed"]) button.append(make("span", "seed " + run.metadata["Background seed"], "counts"))
        button.onclick = () => {
            lane = lane === String(index) ? "all" : String(index)
            render()
        }
        return button
    }))
}

function inspect(test) {
    const panel = byId("scenario")
    panel.replaceChildren()
    if (!test) {
        panel.append(make("h2", report.tests.length ? "No matching tests" : "Waiting for the first result"),
            make("p", report.tests.length ? "Clear the search, the lane or the status filter." :
                "Start a lane with step-robot --explorer in the connected results directory. Results appear as each test finishes."))
        return
    }
    const run = report.runs[test.run]
    const crumbs = make("p", null, "crumbs")
    crumbs.append(...test.suite.split(".").flatMap((part, index) => index ? [" › ", part] : [part]))
    const meta = make("div", null, "meta")
    meta.append(badge(test.status), timing(test.durationMs))
    if (test.source) meta.append(make("code", test.source + (test.line ? ":" + test.line : "")))
    if (run?.generator) meta.append(make("span", run.generator, "generator"))
    panel.append(crumbs, make("h2", test.name), meta)
    if (test.doc) panel.append(make("p", test.doc, "doc"))
    if (test.tags.length) {
        const tags = make("div", null, "tags")
        for (const tag of test.tags) {
            const button = make("button", tag, "tag")
            button.title = "Find tests with this tag"
            button.onclick = () => {
                byId("search").value = tag
                render()
            }
            tags.append(button)
        }
        panel.append(tags)
    }
    if (test.message) {
        const failed = test.status === "failed"
        panel.append(make("h3", failed ? "Failure" : "Message"),
            make("pre", messageText(test.message), failed ? "message failure" : "message"))
    }
    if (test.preview) panel.append(ballotPreview(test.preview))
    panel.append(make("h3", "Story"))
    if (test.steps.length) {
        const list = make("ol", null, "story")
        test.steps.forEach((item, index) => list.append(stepNode(item, test.id + "#" + index)))
        panel.append(list)
    } else {
        panel.append(make("p", "No steps recorded."))
    }
    if (test.truncated) panel.append(make("p", "This test has more steps than the Explorer keeps; see output.xml.", "note"))
}

function matchesQuery(test, words) {
    const haystack = (test.name + " " + test.suite + " " + test.tags.join(" ") + " " + (test.source || "")).toLowerCase()
    return words.every(word => haystack.includes(word))
}

function render() {
    runSummary()
    const words = byId("search").value.toLowerCase().split(/\s+/).filter(Boolean)
    const inLane = report.tests.filter(test => lane === "all" || String(test.run) === lane)
    const found = inLane.filter(test => matchesQuery(test, words))
    const matches = found.filter(test => filter === "all" || test.status === filter)
    const linked = new URLSearchParams(location.hash.slice(1)).get("case")
    const selected = matches.find(test => test.id === linked) ||
        matches.find(test => test.id === selectedId) || matches.find(test => test.status === "failed") || matches[0]
    selectedId = selected?.id
    byId("count").textContent = report.tests.length
    for (const button of byId("filters").children) {
        const key = button.value
        const count = key === "all" ? found.length : found.filter(test => test.status === key).length
        button.textContent = (key === "all" ? "All" : NAMES[key]) + " " + count
        button.setAttribute("aria-pressed", key === filter)
        button.hidden = key !== "all" && key !== filter && !count
    }
    // Group by suite, keeping the order the lanes ran them in.
    const groups = new Map()
    for (const test of matches) {
        if (!groups.has(test.suite)) groups.set(test.suite, [])
        groups.get(test.suite).push(test)
    }
    const nav = byId("cases")
    const active = document.activeElement
    const limit = 3000
    let shown = 0
    const sections = []
    for (const [suite, tests] of groups) {
        if (shown >= limit) break
        const section = make("details", null, "suite")
        const failed = tests.filter(test => test.status === "failed").length
        section.open = groups.size <= 12 || failed > 0 || tests.includes(selected) || opened.has("suite:" + suite)
        section.ontoggle = () => section.open ? opened.add("suite:" + suite) : opened.delete("suite:" + suite)
        const summary = make("summary")
        summary.append(make("span", suite.split(".").slice(1).join(" › ") || suite),
            make("span", failed ? failed + " failed" : String(tests.length), failed ? "count failed" : "count"))
        section.append(summary)
        for (const test of tests.slice(0, limit - shown)) {
            const button = make("button", null, "case " + test.status)
            button.value = test.id
            button.append(make("span", null, "dot"), make("span", test.name, "name"))
            button.setAttribute("aria-current", test === selected)
            button.onclick = () => {
                selectedId = test.id
                history.replaceState(null, "", "#" + new URLSearchParams({case: selectedId}).toString())
                render()
                if (matchMedia("(max-width: 760px)").matches) byId("scenario").scrollIntoView()
            }
            section.append(button)
            shown++
        }
        sections.push(section)
    }
    if (shown < matches.length) sections.push(make("p", "Showing " + shown + " of " + matches.length + ". Narrow the search.", "note"))
    nav.replaceChildren(...sections)
    if (active && !active.isConnected) nav.querySelector('[aria-current="true"]')?.focus({preventScroll: true})
    // Polling unrelated tests must not reset the reader's open steps or keyboard focus.
    const state = JSON.stringify([selected, report.runs[selected?.run]?.generator, Boolean(report.tests.length)])
    if (state !== inspected) {
        inspected = state
        inspect(selected)
    }
}

for (const key of STATUSES) {
    const button = make("button")
    button.value = key
    button.onclick = () => { filter = key; render() }
    byId("filters").append(button)
}
window.addEventListener("hashchange", render)
byId("search").oninput = render
byId("mode").textContent = live ? "Live · read only" : "Saved run · read only"

async function refresh() {
    const notice = byId("notice")
    try {
        const response = await fetch("/runs.json", {cache: "no-store"})
        if (!response.ok) throw new Error()
        const text = await response.text()
        if (text !== refresh.last) {
            refresh.last = text
            report = JSON.parse(text)
            render()
        }
        notice.hidden = true
    } catch {
        notice.textContent = "Updates paused. Showing the last valid snapshot. Retrying…"
        notice.hidden = false
    }
    setTimeout(refresh, 2000)
}

report = initial || report
render()
if (live) refresh()
