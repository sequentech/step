// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// Search, Interpret, Views, Replay and Insights are search.mjs, interpret.mjs, views.mjs, replay.mjs and
// insights.mjs, and panels.js the run-wide views, all inlined before this script.
"use strict"
const initial = JSON.parse(document.getElementById("data").textContent)
const live = initial === null
const byId = id => document.getElementById(id)
const STATUSES = ["all", "failed", "passed", "skipped", "not-run"]
const NAMES = {passed: "Passed", failed: "Failed", skipped: "Skipped", "not-run": "Not run", running: "Running"}
const FILE_KINDS = {"event-export": "Event export", "tally-export": "Tally export", report: "Report", "electoral-log": "Electoral log",
    "event-log": "Event log", "service-log": "Service log", other: "File"}
const PORTALS = {voter: "voting portal", admin: "admin portal"}
let report = {runs: [], tests: []}, inspected, selectedId, filter = "all", lane = "all"
const opened = new Set()
// The tab each test was left on, so a live refresh does not move the reader.
const tabs = new Map()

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

function size(bytes) {
    if (!Number.isFinite(bytes)) return ""
    return bytes < 1024 ? bytes + " B" : bytes < 1048576 ? (bytes / 1024).toFixed(1) + " KB" : (bytes / 1048576).toFixed(1) + " MB"
}

// The Given/When/Then words lead a story step; show them apart from the sentence.
function sentence(title) {
    const node = make("span", null, "sentence")
    const match = /^(Given|When|Then|And|But) (.*)$/s.exec(title)
    if (match) node.append(make("b", match[1] + " ", "gherkin"), match[2])
    else node.append(title)
    return node
}

function argList(args) {
    const node = make("span", null, "args")
    for (const arg of args) node.append(make("code", arg))
    return node
}

function stepNode(item, path) {
    const node = make("li", null, "step " + item.status + (item.kind ? " kind-" + item.kind.toLowerCase() : ""))
    const head = make("div", null, "line")
    if (item.kind) head.append(make("span", {SETUP: "Setup", TEARDOWN: "Teardown"}[item.kind] || item.kind, "kind"))
    head.append(sentence(item.title))
    if (item.args?.length) head.append(argList(item.args))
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
        const facts = [run.metadata?.[Replay.META.seed] && "seed " + run.metadata[Replay.META.seed],
            run.metadata?.[Replay.META.commit] && shortCommit(run.metadata[Replay.META.commit]),
            run.metadata?.[Replay.META.runId] && "run " + run.metadata[Replay.META.runId]].filter(Boolean)
        if (facts.length) button.append(make("span", facts.join(" · "), "counts"))
        button.onclick = () => {
            lane = lane === String(index) ? "all" : String(index)
            render()
        }
        return button
    }))
}

// ---- Search: the query, its suggestions and the tag index -------------------------------

const search = byId("search")
const listbox = byId("suggestions")
let suggestions = [], active = -1

function laneTests() {
    return report.tests.filter(test => lane === "all" || String(test.run) === lane)
}

function setQuery(text, caret = text.length) {
    search.value = text
    search.setSelectionRange(caret, caret)
    closeSuggestions()
    render()
}

function toggleTag(tag) {
    setQuery(Search.toggleTag(search.value, tag))
}

function closeSuggestions() {
    suggestions = []
    active = -1
    listbox.hidden = true
    listbox.replaceChildren()
    search.setAttribute("aria-expanded", "false")
    search.removeAttribute("aria-activedescendant")
}

function showSuggestions() {
    suggestions = Search.suggest(search.value, search.selectionStart ?? search.value.length, laneTests())
    active = -1
    if (!suggestions.length) return closeSuggestions()
    listbox.replaceChildren(...suggestions.map((item, index) => {
        const option = make("li", null, "option")
        option.id = "suggestion-" + index
        option.setAttribute("role", "option")
        option.setAttribute("aria-selected", "false")
        option.append(make("span", item.kind, "option-kind"), make("span", item.label, "option-name"),
            make("span", String(item.count), "option-count"))
        option.title = item.kind + ":" + item.value
        // Keep the focus in the box while choosing with the mouse.
        option.onmousedown = event => event.preventDefault()
        option.onclick = () => choose(index)
        return option
    }))
    listbox.hidden = false
    search.setAttribute("aria-expanded", "true")
    byId("announce").textContent = suggestions.length + (suggestions.length === 1 ? " suggestion" : " suggestions")
}

function highlight(index) {
    active = index
    listbox.querySelectorAll("[role=option]").forEach((option, at) => {
        option.setAttribute("aria-selected", String(at === index))
        if (at === index) option.scrollIntoView({block: "nearest"})
    })
    if (index >= 0) search.setAttribute("aria-activedescendant", "suggestion-" + index)
    else search.removeAttribute("aria-activedescendant")
}

function choose(index) {
    const item = suggestions[index]
    if (!item) return
    const {text, caret} = Search.applySuggestion(search.value, search.selectionStart ?? search.value.length, item)
    setQuery(text, caret)
    search.focus()
}

search.addEventListener("input", () => {
    render()
    showSuggestions()
})
search.addEventListener("keydown", event => {
    const open = !listbox.hidden
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        if (!open) showSuggestions()
        if (!suggestions.length) return
        event.preventDefault()
        const last = suggestions.length - 1
        if (event.key === "ArrowDown") highlight(active >= last ? 0 : active + 1)
        else highlight(active <= 0 ? last : active - 1)
    } else if (event.key === "Enter" && open && active >= 0) {
        event.preventDefault()
        choose(active)
    } else if (event.key === "Escape" && open) {
        event.preventDefault()
        closeSuggestions()
    } else if (event.key === "Tab" && open) {
        closeSuggestions()
    }
})
search.addEventListener("blur", () => closeSuggestions())

function tagIndex() {
    const query = Search.parseQuery(search.value)
    const needle = byId("tag-filter").value.trim().toLowerCase()
    const groups = Search.tagIndex(laneTests())
    byId("tag-total").textContent = groups.reduce((sum, group) => sum + group.tags.length, 0)
    const panel = byId("tag-groups")
    // Rebuild only when something it shows has changed: a refresh must not move the focus.
    const state = JSON.stringify([groups, query.tags, needle])
    if (state === tagIndex.state) return
    tagIndex.state = state
    const focused = document.activeElement?.closest?.("#tag-groups") ? document.activeElement.value : null
    const sections = []
    for (const group of groups) {
        const tags = group.tags.filter(({tag}) => !needle || tag.toLowerCase().includes(needle))
        if (!tags.length) continue
        const section = make("section", null, "tag-group")
        const heading = make("h3", group.title)
        heading.append(make("span", " " + tags.length, "count"))
        const list = make("div", null, "chips")
        for (const {tag, count} of tags) {
            const button = make("button", null, "tag chip")
            button.value = tag
            const short = group.prefix && tag.startsWith(group.prefix) ? tag.slice(group.prefix.length) : tag
            button.append(make("span", short), make("span", String(count), "chip-count"))
            button.setAttribute("aria-label", tag + ", " + count + (count === 1 ? " test" : " tests"))
            button.setAttribute("aria-pressed", String(query.tags.includes(tag.toLowerCase())))
            button.title = "tag:" + tag
            button.onclick = () => toggleTag(tag)
            list.append(button)
        }
        section.append(heading, list)
        sections.push(section)
    }
    if (!sections.length) sections.push(make("p", groups.length ? "No tag matches." : "No tags yet.", "note"))
    panel.replaceChildren(...sections)
    if (focused != null) [...panel.querySelectorAll("button")].find(button => button.value === focused)?.focus()
}
byId("tag-filter").addEventListener("input", () => tagIndex())

// ---- The failure of a test ----------------------------------------------------------------

function failurePath(path) {
    const list = make("ol", null, "fail-path")
    path.forEach((step, index) => {
        const item = make("li", null, index === path.length - 1 ? "here" : "")
        if (step.kind) item.append(make("span", {SETUP: "Setup", TEARDOWN: "Teardown"}[step.kind] || step.kind, "kind"))
        item.append(sentence(step.title))
        if (step.args?.length) item.append(argList(step.args))
        if (index === path.length - 1) item.append(make("span", "failed here", "badge failed"))
        list.append(item)
    })
    return list
}

function comparisonView(found) {
    if (found.kind === "diff") {
        const box = make("div", null, "compare")
        if (found.subject) box.append(make("p", found.subject, "subject"))
        const pre = make("pre", null, "diff")
        for (const line of found.lines) {
            pre.append(make("span", line.text + "\n", {"+": "add", "-": "del", hunk: "hunk", file: "file"}[line.sign] || ""))
        }
        box.append(pre)
        return box
    }
    const box = make("div", null, "compare")
    if (found.subject) box.append(make("p", found.subject, "subject"))
    const grid = make("dl", null, "pair")
    grid.append(make("dt", "Expected"), make("dd", found.expected === "" ? "(empty)" : found.expected, "expected"),
        make("dt", "Actual"), make("dd", found.actual === "" ? "(empty)" : found.actual, "actual"))
    box.append(grid)
    return box
}

function interpretation(found) {
    const box = make("section", null, "interpretation")
    box.setAttribute("aria-label", "What this failure usually means")
    box.append(make("p", "What it usually means", "eyebrow"), make("p", found.title, "title"), make("p", found.meaning))
    for (const line of found.details) box.append(make("p", line, "detail"))
    for (const line of found.context) box.append(make("p", line, "detail"))
    const next = make("p")
    next.append(make("b", "Where to look next: "), found.next)
    box.append(next, make("p", "Read from the message's wording by a fixed catalog; a hint, not a diagnosis.", "note"))
    return box
}

function failure(test) {
    const section = make("section", null, "failure")
    section.setAttribute("aria-labelledby", "failure-heading")
    const heading = make("h3", "Failure")
    heading.id = "failure-heading"
    section.append(heading)
    const path = Interpret.failedPath(test.steps)
    if (path.length) section.append(make("p", "Where it failed", "label"), failurePath(path))
    const deepest = [...path].reverse().find(step => step.message)?.message
    const message = test.message || deepest
    if (message) {
        section.append(make("p", "Error", "label"), make("pre", messageText(message), "message failure"))
        if (deepest && test.message && messageText(deepest) !== messageText(test.message)) {
            section.append(make("p", "Message of the failed step", "label"), make("pre", messageText(deepest), "message failure"))
        }
        const text = messageText(message)
        const compared = Interpret.comparison(text) || (deepest && Interpret.comparison(messageText(deepest)))
        if (compared) section.append(make("p", "Expected and actual", "label"), comparisonView(compared))
        const found = Interpret.interpret(text) || (deepest && Interpret.interpret(messageText(deepest)))
        if (found) section.append(interpretation(found))
    }
    const links = evidenceLinks(test, path)
    if (links) section.append(links)
    section.append(replayBox(test))
    return section
}

// ---- Evidence: downloads and portal views -----------------------------------------------

function evidence(test) {
    const section = make("section", null, "evidence")
    section.setAttribute("aria-labelledby", "evidence-heading")
    const heading = make("h3", "Downloads")
    heading.id = "evidence-heading"
    section.append(heading)
    const reason = {failed: "Captured when the test failed.", "story-sample": "Captured as the sample of its suite file."}[test.evidence.reason]
    if (reason) section.append(make("p", reason, "note"))
    if (test.files?.length) {
        const list = make("ul", null, "downloads")
        for (const file of test.files) {
            const item = make("li")
            const link = make("a", file.label)
            link.href = file.href
            link.download = file.href.split("/").pop()
            item.append(link, make("span", FILE_KINDS[file.kind] || file.kind, "file-kind"), make("span", size(file.bytes), "time"))
            list.append(item)
        }
        section.append(list)
    } else {
        section.append(make("p", "No files were captured.", "note"))
    }
    if (test.evidence.problems?.length) {
        const problems = make("ul", null, "problems")
        problems.setAttribute("aria-label", "Capture problems")
        for (const problem of test.evidence.problems) problems.append(make("li", problem))
        section.append(make("p", "Capture problems", "label"), problems)
    }
    return section
}

// One listener for every framed portal: the frame being shown handles its own replies.
let frameHandler = null
window.addEventListener("message", event => frameHandler?.(event))

async function viewData(view) {
    if (view.data !== undefined) return view.data
    // Only a file:// page cannot fetch its downloads; a served saved report can.
    if (!live && location.protocol === "file:") {
        throw new Error("This view's data is too large to keep inside the saved report; download it instead.")
    }
    const response = await fetch(view.href, {cache: "no-store"})
    if (!response.ok) throw new Error("The view's data could not be read (HTTP " + response.status + ").")
    return JSON.parse(await response.text())
}

function table(headings, rows) {
    const node = make("table")
    const head = make("tr")
    for (const heading of headings) head.append(make("th", heading))
    const body = make("tbody")
    for (const row of rows) {
        const line = make("tr")
        row.forEach(cell => line.append(cell instanceof Node ? (() => {
            const td = make("td")
            td.append(cell)
            return td
        })() : make("td", cell == null ? "" : String(cell))))
        body.append(line)
    }
    const thead = make("thead")
    thead.append(head)
    node.append(thead, body)
    return node
}

function choiceRange(contest) {
    if (contest.min === undefined && contest.max === undefined) return ""
    return contest.min === contest.max ? "choose " + contest.max : "choose " + (contest.min ?? 0) + "–" + (contest.max ?? "?")
}

function contestList(contests) {
    const list = make("ul", null, "outline")
    for (const contest of contests) {
        const item = make("li")
        const name = make("p", null, "contest")
        name.append(make("strong", contest.name), make("span", " " + choiceRange(contest), "time"))
        const candidates = make("div", null, "chips")
        for (const candidate of contest.candidates) candidates.append(make("span", candidate, "chip static"))
        if (!contest.candidates.length) candidates.append(make("span", "No candidates", "note"))
        item.append(name, candidates)
        list.append(item)
    }
    return list
}

function standingsTable(candidates) {
    return table(["Candidate", "Votes", "Result"], candidates.map(candidate => [candidate.name,
        candidate.votes ?? "", candidate.position ? make("span", "Winner #" + candidate.position, "badge passed") : ""]))
}

function totalsLine(totals) {
    const parts = [["Valid", totals.valid], ["Blank", totals.blank], ["Invalid", totals.invalid], ["Census", totals.census]]
        .filter(([, value]) => value !== undefined).map(([name, value]) => name + " " + value)
    return parts.length ? make("p", parts.join(" · "), "time") : null
}

function outline(kind, data, names) {
    const box = make("div", null, "outline-view")
    if (kind === "admin-event") {
        const event = Views.eventOutline(data)
        box.append(make("h4", "Event: " + event.name))
        for (const election of event.elections) {
            box.append(make("p", "Election: " + election.name, "label"), contestList(election.contests))
        }
        if (event.areas.length) {
            box.append(make("p", "Areas", "label"), table(["Area", "Contests"], event.areas.map(area => [area.name, area.contests.join(", ")])))
        }
    } else if (kind === "admin-tally") {
        const tally = Views.tallyOutline(data, names)
        if (tally.status) box.append(make("p", "Tally status: " + tally.status, "time"))
        if (!tally.contests.length) box.append(make("p", "No results were stored.", "note"))
        for (const contest of tally.contests) {
            box.append(make("h4", contest.name))
            const totals = totalsLine(contest.totals)
            if (totals) box.append(totals)
            if (contest.winners.length) box.append(make("p", "Winners: " + contest.winners.join(", "), "winners"))
            box.append(standingsTable(contest.candidates))
            if (contest.areas.length) {
                const areas = make("details")
                areas.append(make("summary", "By area (" + contest.areas.length + ")"))
                for (const area of contest.areas) {
                    areas.append(make("p", area.name, "label"))
                    const line = totalsLine(area.totals)
                    if (line) areas.append(line)
                    areas.append(standingsTable(area.candidates))
                }
                box.append(areas)
            }
        }
    } else {
        const ballot = Views.ballotOutline(data)
        if (ballot.area) box.append(make("p", "Area " + ballot.area, "time"))
        for (const election of ballot.elections) box.append(make("p", "Election: " + election.name, "label"), contestList(election.contests))
        if (!ballot.elections.length) box.append(make("p", "No ballot for this area.", "note"))
    }
    const raw = make("details", null, "raw")
    raw.append(make("summary", "Captured data (JSON)"))
    const text = JSON.stringify(data, null, 2)
    raw.append(make("pre", text.length > 200000 ? text.slice(0, 200000) + "\n…" : text, "message"))
    box.append(raw)
    return box
}

function portalFrame(view, data, panel, fallback) {
    const embed = Views.embedFor(view.kind)
    const status = make("p", "Starting the " + PORTALS[embed.name] + "…", "frame-status")
    status.setAttribute("role", "status")
    const frame = make("iframe", null, "portal")
    frame.title = view.label + " (" + PORTALS[embed.name] + ")"
    frame.referrerPolicy = "no-referrer"
    frame.src = embed.path
    const message = Views.viewMessage(view.kind, data)
    const target = location.protocol === "file:" ? "*" : location.origin
    let answered = false
    const timer = setTimeout(() => {
        if (!answered) status.textContent = "The " + PORTALS[embed.name] + " did not answer. The captured data is below."
        fallback.open = true
    }, 20000)
    frameHandler = event => {
        if (event.source !== frame.contentWindow) return
        const reply = Views.readReply(view.kind, event.data)
        if (!reply) return
        answered = true
        clearTimeout(timer)
        if (reply.state === "ready") {
            status.textContent = "Rendering with the " + PORTALS[embed.name] + "'s own code…"
            frame.contentWindow.postMessage(message, target)
        } else if (reply.state === "rendered") {
            status.textContent = "Rendered by the " + PORTALS[embed.name] + "'s own code."
        } else {
            status.textContent = "The " + PORTALS[embed.name] + " could not show this view: " + reply.detail
            status.className = "frame-status error"
            fallback.open = true
        }
    }
    panel.append(status, frame)
}

async function viewPanel(test, view, panel) {
    const head = make("div", null, "view-head")
    const link = make("a", "Download data")
    link.href = view.href
    link.download = view.href.split("/").pop()
    head.append(make("span", size(view.bytes), "time"), link)
    panel.append(head)
    let data
    try {
        data = await viewData(view)
    } catch (error) {
        panel.append(make("p", error.message, "note"))
        return
    }
    if (!panel.isConnected) return
    // The tally names its candidates by ID; the event view of the same test has their names.
    const event = view.kind === "admin-tally" && test.views.find(item => item.kind === "admin-event")
    const names = event ? await viewData(event).catch(() => null) : null
    if (!panel.isConnected) return
    const embed = Views.embedFor(view.kind)
    const fallback = make("details", null, "fallback")
    fallback.append(make("summary", "Captured data as a table"), outline(view.kind, data, names))
    // The admin embed names a tally's elections and candidates from the event it is given.
    const sent = view.kind === "admin-tally" && names && !data.event ? {...data, event: names} : data
    if (report.embeds?.[embed.name] && Views.viewMessage(view.kind, sent)) {
        portalFrame(view, sent, panel, fallback)
        panel.append(fallback)
    } else {
        panel.append(make("p", "The live " + PORTALS[embed.name] + " view is not in this report (it has no " + embed.path +
            "). Showing the captured data instead.", "note"), outline(view.kind, data, names))
    }
}

function story(test) {
    const box = make("div")
    if (test.steps.length) {
        const list = make("ol", null, "story")
        test.steps.forEach((item, index) => list.append(stepNode(item, test.id + "#" + index)))
        box.append(list)
    } else {
        box.append(make("p", "No steps recorded."))
    }
    if (test.truncated) box.append(make("p", "This test has more steps than the Explorer keeps; see output.xml.", "note"))
    return box
}

// The story and each portal view, as tabs.
function tabbed(test) {
    const entries = [{label: "Story"}, ...test.views]
    const wrap = make("div", null, "tabbed")
    const list = make("div", null, "tablist")
    list.setAttribute("role", "tablist")
    list.setAttribute("aria-label", "Story and portal views")
    const panel = make("div", null, "tabpanel")
    panel.setAttribute("role", "tabpanel")
    panel.id = "tab-panel"
    panel.tabIndex = 0
    const buttons = entries.map((entry, index) => {
        const button = make("button", entry.label, "tab")
        button.id = "tab-" + index
        button.setAttribute("role", "tab")
        button.setAttribute("aria-controls", panel.id)
        button.onclick = () => select(index)
        button.onkeydown = event => {
            const keys = {ArrowRight: 1, ArrowLeft: -1}
            if (event.key in keys) {
                event.preventDefault()
                const next = (index + keys[event.key] + entries.length) % entries.length
                select(next)
                buttons[next].focus()
            } else if (event.key === "Home" || event.key === "End") {
                event.preventDefault()
                const next = event.key === "Home" ? 0 : entries.length - 1
                select(next)
                buttons[next].focus()
            }
        }
        return button
    })
    function select(index) {
        tabs.set(test.id, index)
        buttons.forEach((button, at) => {
            button.setAttribute("aria-selected", String(at === index))
            button.tabIndex = at === index ? 0 : -1
        })
        panel.setAttribute("aria-labelledby", buttons[index].id)
        frameHandler = null
        panel.replaceChildren()
        if (index === 0) panel.append(story(test))
        else {
            // A fresh holder per selection: a slow read for a tab left behind finds it detached.
            const holder = make("div")
            panel.append(holder)
            viewPanel(test, entries[index], holder)
        }
    }
    list.append(...buttons)
    wrap.append(list, panel)
    select(Math.min(tabs.get(test.id) || 0, entries.length - 1))
    return wrap
}

function inspect(test) {
    const panel = byId("scenario")
    frameHandler = null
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
        tags.setAttribute("aria-label", "Tags")
        const query = Search.parseQuery(search.value)
        for (const tag of test.tags) {
            const button = make("button", tag, "tag")
            button.title = "Find tests with this tag"
            button.setAttribute("aria-pressed", String(query.tags.includes(tag.toLowerCase())))
            button.onclick = () => toggleTag(tag)
            tags.append(button)
        }
        panel.append(tags)
    }
    const recorded = historyBox(test)
    if (recorded) panel.append(recorded)
    if (test.status === "failed") {
        panel.append(failure(test))
    } else {
        if (test.message) panel.append(make("h3", "Message"), make("pre", messageText(test.message), "message"))
        panel.append(replayBox(test))
    }
    if (test.randomElections?.length) panel.append(randomElections(test))
    if (test.preview) panel.append(ballotPreview(test.preview))
    if (test.evidence) panel.append(evidence(test))
    if (test.views?.length) {
        panel.append(make("h3", "Story and portal views"), tabbed(test))
    } else {
        panel.append(make("h3", "Story"), story(test))
    }
}

function render() {
    prepare()
    viewButtons()
    runSummary()
    tagIndex()
    const query = Search.parseQuery(search.value)
    const inLane = laneTests()
    const found = inLane.filter(test => Search.matches(test, query))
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
    // Group by suite, keeping the order the lanes ran them in; or one list, slowest first.
    const groups = new Map()
    const byDuration = byId("order").value === "duration"
    if (byDuration) {
        groups.set("Slowest first", [...matches].sort((a, b) => (b.durationMs ?? -1) - (a.durationMs ?? -1)))
    } else {
        for (const test of matches) {
            if (!groups.has(test.suite)) groups.set(test.suite, [])
            groups.get(test.suite).push(test)
        }
    }
    const nav = byId("cases")
    const focus = document.activeElement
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
        summary.append(make("span", byDuration ? suite : Search.suiteLabel(suite).split(".").join(" › ")),
            make("span", failed ? failed + " failed" : String(tests.length), failed ? "count failed" : "count"))
        section.append(summary)
        for (const test of tests.slice(0, limit - shown)) {
            const button = make("button", null, "case " + test.status)
            button.value = test.id
            button.append(make("span", null, "dot"), make("span", test.name, "name"))
            if (byDuration) button.append(timing(test.durationMs))
            if (test.evidence && (test.files?.length || test.views?.length)) {
                const mark = make("span", "files", "has-evidence")
                mark.title = "Has downloads or portal views"
                button.append(mark)
            }
            button.setAttribute("aria-current", test === selected)
            button.onclick = () => {
                selectedId = test.id
                history.replaceState(null, "", "#" + new URLSearchParams({case: selectedId}).toString())
                render()
                if (matchMedia("(max-width: 860px)").matches) byId("scenario").scrollIntoView()
            }
            section.append(button)
            shown++
        }
        sections.push(section)
    }
    if (shown < matches.length) sections.push(make("p", "Showing " + shown + " of " + matches.length + ". Narrow the search.", "note"))
    nav.replaceChildren(...sections)
    if (focus && !focus.isConnected) nav.querySelector('[aria-current="true"]')?.focus({preventScroll: true})
    if (view !== "tests") {
        // Back on Tests, the selected test is drawn again.
        inspected = undefined
        showView()
        return
    }
    drawnView = null
    // Polling unrelated tests must not reset the reader's open steps or keyboard focus.
    const state = JSON.stringify([selected, report.runs[selected?.run]?.generator, Boolean(report.tests.length), report.embeds])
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
byId("order").addEventListener("change", () => render())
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
            // Suggestions follow the tests as they arrive.
            if (document.activeElement === search && !listbox.hidden) showSuggestions()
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
