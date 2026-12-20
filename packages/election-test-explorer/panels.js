// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The run-wide views (coverage, enum variants, families, benchmarks, slowest tests,
// history) and the parts of a test's page that come from them: its replay command, its
// history, its random elections and the evidence its failure points at. Inlined before
// viewer.js, whose `make`, `badge`, `timing`, `report` and `render` these use when called.
const SVG = "http://www.w3.org/2000/svg"
const VIEWS = [
    ["tests", "Tests", () => true],
    ["coverage", "Coverage", data => Boolean(data.coverage)],
    ["enums", "Enum variants", data => Boolean(data.coverage?.enumVariants)],
    ["families", "Families", data => Boolean(data.families?.length)],
    ["benchmarks", "Benchmarks", data => Boolean(data.benchmarks?.length)],
    ["slowest", "Slowest", data => data.tests.some(test => Number.isFinite(test.durationMs))],
    ["history", "History", data => Boolean(data.history)],
]
const VARIANT_NAMES = {runtime: "Runtime", "admin-only": "Admin only", "storage-only": "Storage only", refused: "Refused",
    unreachable: "Unreachable", missing: "Missing"}
const VERDICT_NAMES = {"no-baseline": "No baseline", within: "Within", slower: "Slower", worse: "Worse",
    "report-only": "Report only", unjudged: "Unjudged", missing: "Missing", discarded: "Discarded"}
const VERDICT_BADGES = {within: "passed", slower: "failed", worse: "failed", missing: "failed", unjudged: "failed",
    "no-baseline": "not-run", "report-only": "not-run", discarded: "skipped"}
let view = "tests", prepared = null, findTest = () => undefined, drawnView = null, coverageFilter = ""

// ---- Shared pieces ---------------------------------------------------------------------

/** Called on every render: the loaded report's links between tests and the other reports. */
function prepare() {
    if (prepared === report) return
    prepared = report
    findTest = Insights.testFinder(report.tests)
    const entries = Insights.coverageByTest(report.coverage?.rowStates, findTest)
    for (const test of report.tests) test.coverage = entries.get(test.id) || []
}

function hashView() {
    const named = new URLSearchParams(location.hash.slice(1)).get("view")
    return VIEWS.some(([key, , shown]) => key === named && shown(report)) ? named : "tests"
}

function setView(key) {
    history.replaceState(null, "", key === "tests" ? location.pathname + location.search : "#view=" + key)
    render()
}

function viewButtons() {
    const nav = byId("views")
    view = hashView()
    const shown = VIEWS.filter(([, , available]) => available(report))
    const problems = problemsNote()
    nav.hidden = shown.length < 2 && !problems
    nav.replaceChildren(...shown.map(([key, name]) => {
        const button = make("button", name, "view")
        button.setAttribute("aria-pressed", String(key === view))
        button.onclick = () => setView(key)
        return button
    }))
    if (problems) nav.append(problems)
}

/** Opens a test in the Tests view. */
function openCase(id) {
    history.replaceState(null, "", "#" + new URLSearchParams({case: id}).toString())
    render()
    byId("scenario").scrollIntoView({block: "start"})
}

/** A test a report names: a button that opens it with its status, or the name alone when it did not run here. */
function caseLink(name, source) {
    const test = findTest(name, source)
    if (!test) {
        const span = make("span", name, "case-ref absent")
        span.title = "Not in this run"
        return span
    }
    const button = make("button", null, "case-ref " + test.status)
    button.append(make("span", null, "dot"), make("span", name))
    button.title = NAMES[test.status] + " · open the test"
    button.onclick = () => openCase(test.id)
    return button
}

function svg(tag, attributes) {
    const node = document.createElementNS(SVG, tag)
    for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, String(value))
    return node
}

/**
 * An inline SVG sparkline of `values` (null for a gap). `marks[i]` names a point's class
 * (`failed`, `current`); `titles[i]` is its tooltip.
 */
function sparklineSvg(values, {label, marks = [], titles = [], width = 140, height = 30}) {
    const box = svg("svg", {viewBox: "0 0 " + width + " " + height, width, height, role: "img", class: "sparkline"})
    box.setAttribute("aria-label", label)
    const points = Insights.sparkline(values, width, height, 4)
    if (points.length > 1) box.append(svg("polyline", {points: points.map(point => point.x.toFixed(1) + "," + point.y.toFixed(1)).join(" ")}))
    for (const point of points) {
        const dot = svg("circle", {cx: point.x.toFixed(1), cy: point.y.toFixed(1), r: marks[point.index] ? 3 : 2,
            class: marks[point.index] || ""})
        if (titles[point.index]) {
            const title = svg("title", {})
            title.textContent = titles[point.index]
            dot.append(title)
        }
        box.append(dot)
    }
    return box
}

/** A command with a copy button. */
function commandBox(command, label) {
    const box = make("div", null, "command")
    const code = make("code", command)
    const copy = make("button", "Copy", "copy")
    copy.setAttribute("aria-label", "Copy " + label.toLowerCase())
    copy.onclick = async () => {
        try {
            await navigator.clipboard.writeText(command)
            copy.textContent = "Copied"
        } catch {
            // Without clipboard access, select the text for Ctrl+C.
            const range = document.createRange()
            range.selectNodeContents(code)
            getSelection().removeAllRanges()
            getSelection().addRange(range)
            copy.textContent = "Selected"
        }
        setTimeout(() => { copy.textContent = "Copy" }, 2000)
    }
    box.append(code, copy)
    return box
}

function replayBox(test) {
    const replay = Replay.replayCommand(test, report.runs[test.run])
    const box = make("section", null, "replay")
    box.append(make("p", "Run it again locally", "label"))
    if (!replay) {
        box.append(make("p", "This run does not name its product or lane, so no replay command is offered.", "note"))
        return box
    }
    box.append(commandBox(replay.command, "Replay command"))
    if (!replay.seed) box.append(make("p", "The run recorded no background seed: the runner's default applies.", "note"))
    return box
}

function percent(value) {
    return Math.round(value * 100) + "%"
}

function shortCommit(commit) {
    return commit ? commit.slice(0, 10) : "unknown commit"
}

function historyBox(test) {
    const found = Insights.testHistory(report.history, test.id)
    if (!found.entries.length) return null
    const box = make("section", null, "history")
    box.append(make("p", "Recorded runs", "label"))
    const line = make("p", null, "history-line")
    line.append(make("strong", found.passRate === null ? "No passed or failed run" : percent(found.passRate) + " passed"),
        " over " + found.entries.length + (found.entries.length === 1 ? " run " : " runs "))
    line.append(sparklineSvg(found.durations, {
        label: "Duration in the recorded runs, oldest first",
        marks: found.entries.map(entry => entry.status === "failed" ? "failed" : ""),
        titles: found.entries.map(entry => entry.run.date.slice(0, 10) + (entry.run.attempt > 1 ? " · attempt " + entry.run.attempt : "") +
            " · " + shortCommit(entry.run.commit) + " · " +
            NAMES[entry.status] + (Number.isFinite(entry.durationMs) ? " · " + timing(entry.durationMs).textContent : "")),
    }))
    box.append(line)
    if (found.flakyCommits.length) {
        box.append(make("p", "Flaky: passed and failed on " + found.flakyCommits.map(shortCommit).join(", ") +
            " (re-run attempts included)", "flaky"))
    }
    return box
}

function jsonDetails(title, value) {
    const details = make("details")
    details.append(make("summary", title), make("pre", JSON.stringify(value, null, 2), "message plain"))
    return details
}

function randomElections(test) {
    const section = make("section", null, "random-elections")
    section.append(make("h3", test.randomElections.length === 1 ? "Random election" : "Random elections"))
    for (const record of test.randomElections) {
        const box = make("div", null, "random-election")
        box.append(make("p", "Seed " + record.seed + (record.lane ? " · " + record.lane + " lane" : ""), "label"))
        // Rebuilt from the record's seed and lane and the run's product, never its own text.
        const replay = Replay.randomElectionReplay(record, report.runs[test.run])
        if (replay) box.append(commandBox(replay, "Random election replay command"))
        if (record.shrunk_from !== undefined) {
            box.append(make("p", "Shrunk from " + (typeof record.shrunk_from === "object" ?
                JSON.stringify(record.shrunk_from) : String(record.shrunk_from)), "note"))
        }
        if (record.expected !== undefined || record.actual !== undefined) {
            const grid = make("dl", null, "pair")
            grid.append(make("dt", "Expected"), make("dd", JSON.stringify(record.expected, null, 2) ?? "(none)", "expected"),
                make("dt", "Actual"), make("dd", JSON.stringify(record.actual, null, 2) ?? "(none)", "actual"))
            box.append(grid)
        }
        if (record.election !== undefined) box.append(jsonDetails("The generated election (JSON)", record.election))
        section.append(box)
    }
    return section
}

/** The evidence the failed step points at: a tab to open, a file to download. */
function evidenceLinks(test, path) {
    const targets = Insights.evidenceTargets(test, path)
    if (!targets.length) return null
    const box = make("div", null, "evidence-links")
    box.append(make("p", "Evidence for this failure", "label"))
    const list = make("div", null, "chips")
    for (const target of targets) {
        if (target.type === "view") {
            const button = make("button", "Open " + target.label, "evidence-link")
            button.onclick = () => {
                tabs.set(test.id, target.index)
                inspected = undefined
                render()
                byId("tab-" + target.index)?.focus()
                byId("tab-panel")?.scrollIntoView({block: "start"})
            }
            list.append(button)
        } else {
            const link = make("a", "Download " + target.label, "evidence-link")
            link.href = target.href
            link.download = target.href.split("/").pop()
            list.append(link)
        }
    }
    box.append(list)
    return box
}

function problemsNote() {
    if (!report.problems?.length) return null
    const details = make("details", null, "report-problems")
    details.append(make("summary", report.problems.length + (report.problems.length === 1 ?
        " report file was left out" : " report files were left out")))
    const list = make("ul", null, "problems")
    for (const problem of report.problems) list.append(make("li", problem))
    details.append(list)
    return details
}

function chipList(entries) {
    const list = make("div", null, "chips")
    for (const [name, value] of entries) {
        const chip = make("span", null, "chip static")
        chip.append(make("span", name), make("span", String(value), "chip-count"))
        list.append(chip)
    }
    return list
}

// ---- Coverage ----------------------------------------------------------------------------

function stateClass(state) {
    const text = (state || "").toLowerCase()
    if (/^(covered|verified|runtime|observed)/.test(text)) return "passed"
    if (/(fail|missing|open|no case|defect)/.test(text)) return "failed"
    if (/(outside|not run|skipped)/.test(text)) return "not-run"
    return "skipped"
}

function stateBadge(state) {
    return make("span", state, "badge " + stateClass(state))
}

function creditText(credits) {
    return Object.entries(credits).map(([kind, value]) => kind + ": " + (Array.isArray(value) ? value.join(", ") : value)).join(" · ")
}

function levelBox(row, level) {
    const box = make("details", null, "level")
    const summary = make("summary")
    summary.append(make("code", level.value === null ? "other cases" : level.value === "" ? "(empty)" : level.value))
    if (level.state) summary.append(" ", stateBadge(level.state))
    summary.append(make("span", " " + level.cases.length + (level.cases.length === 1 ? " case" : " cases"), "count"))
    box.append(summary)
    if (level.credits) box.append(make("p", creditText(level.credits), "credits"))
    const list = make("ul", null, "level-cases")
    for (const entry of level.cases) {
        const item = make("li")
        item.append(caseLink(entry.case, entry.suite))
        const facts = [entry.lane && entry.lane + " lane", entry.credit && "credit " + entry.credit, entry.observation, entry.verdict]
            .filter(Boolean).join(" · ")
        if (facts) item.append(make("span", facts, "time"))
        list.append(item)
    }
    if (!level.cases.length) list.append(make("li", "No case names this level.", "note"))
    box.append(list)
    return box
}

function coverageView() {
    const rows = report.coverage.rowStates
    const panel = make("div", null, "coverage")
    panel.append(make("h2", "Coverage"), make("p", "Every reviewed configuration row, its state, and each level with the cases " +
        "that cover it. A case opens its test; search " + "field:scope.field or value:level to filter the tests.", "doc"))
    if (rows.denominator !== undefined) panel.append(make("p", rows.denominator + " rows", "label"))
    if (rows.states) panel.append(chipList(Object.entries(rows.states)))
    if (rows.credit_totals) panel.append(make("p", "Credit", "label"), chipList(Object.entries(rows.credit_totals)))
    const filter = make("input")
    filter.type = "search"
    filter.placeholder = "Filter rows by scope, field or state"
    filter.setAttribute("aria-label", "Filter coverage rows")
    filter.value = coverageFilter
    const table = make("div", null, "coverage-rows")
    const draw = () => {
        coverageFilter = filter.value
        const needle = filter.value.trim().toLowerCase()
        const shown = rows.rows.filter(row => !needle || (row.scope + "." + row.field + " " + row.state).toLowerCase().includes(needle))
        table.replaceChildren(...shown.slice(0, 400).map(row => {
            const item = make("section", null, "coverage-row")
            const head = make("div", null, "line")
            const name = make("button", row.scope + "." + row.field, "row-name")
            name.title = "Find the tests of this field"
            name.onclick = () => {
                search.value = "field:" + row.scope + "." + row.field + " "
                setView("tests")
            }
            head.append(name, stateBadge(row.state))
            if (row.storage || row.behaviour) head.append(make("span", ["storage " + (row.storage || "–"), "behaviour " + (row.behaviour || "–")].join(" · "), "time"))
            item.append(head)
            const levels = make("div", null, "levels")
            levels.append(...Insights.rowLevels(row).map(level => levelBox(row, level)))
            item.append(levels)
            if (row.reason) {
                const reason = make("details")
                reason.append(make("summary", "Reason"), make("p", row.reason, "doc"))
                item.append(reason)
            }
            return item
        }))
        if (shown.length > 400) table.append(make("p", "Showing 400 of " + shown.length + ". Narrow the filter.", "note"))
    }
    filter.oninput = draw
    draw()
    if (!report.coverage.enumVariants) panel.append(make("p", "This run has no enum-variant report (coverage/enum-variants.json).", "note"))
    panel.append(filter, table)
    return panel
}

function enumsView() {
    const data = report.coverage.enumVariants
    const panel = make("div", null, "enums")
    panel.append(make("h2", "Enum variants"), make("p", "For each enum a configuration row reads, how its variants are " +
        "covered: at runtime, only through the admin portal, only in storage, refused, unreachable, or missing." +
        (data.product ? " Product: " + data.product + "." : ""), "doc"))
    const totals = Object.fromEntries(Object.keys(VARIANT_NAMES).map(state => [state, 0]))
    for (const item of data.enums) for (const variant of item.variants) totals[variant.state]++
    panel.append(chipList(Object.entries(totals).map(([state, count]) => [VARIANT_NAMES[state], count])))
    for (const item of data.enums) {
        const box = make("section", null, "enum")
        const head = make("div", null, "line")
        head.append(make("strong", item.enum))
        if (item.source) head.append(make("code", item.source))
        box.append(head)
        if (item.rows.length) box.append(make("p", "Rows: " + item.rows.join(", "), "time"))
        box.append(stateBar(item.variants))
        const table = make("table", null, "grid")
        const header = make("tr")
        for (const name of ["Variant", "State", "Credits", "Cases", "Rationale"]) header.append(make("th", name))
        const thead = make("thead")
        thead.append(header)
        const body = make("tbody")
        for (const variant of item.variants) {
            const row = make("tr", null, "variant " + variant.state)
            const name = make("td")
            name.append(make("code", variant.variant))
            if (!variant.documented) name.append(make("span", " undocumented", "time"))
            const state = make("td")
            state.append(make("span", VARIANT_NAMES[variant.state], "badge variant-" + variant.state))
            const cases = make("td")
            for (const entry of variant.cases) cases.append(caseLink(entry.name, entry.source))
            row.append(name, state, make("td", variant.credits.join(", ")), cases, make("td", variant.rationale || ""))
            body.append(row)
        }
        table.append(thead, body)
        box.append(table)
        panel.append(box)
    }
    return panel
}

// The share of each state as one bar.
function stateBar(variants) {
    const width = 300, height = 10
    const box = svg("svg", {viewBox: "0 0 " + width + " " + height, width, height, class: "state-bar", role: "img"})
    const counts = Object.keys(VARIANT_NAMES).map(state => [state, variants.filter(variant => variant.state === state).length])
    box.setAttribute("aria-label", counts.filter(([, count]) => count).map(([state, count]) => VARIANT_NAMES[state] + " " + count).join(", "))
    let x = 0
    for (const [state, count] of counts) {
        if (!count) continue
        const part = count / variants.length * width
        box.append(svg("rect", {x: x.toFixed(1), y: 0, width: part.toFixed(1), height, class: "variant-" + state}))
        x += part
    }
    return box
}

// ---- Families ----------------------------------------------------------------------------

let familyKey = null, cornerIndex = -1

function familiesView() {
    const families = report.families
    const family = families.find(item => item.key === familyKey) || families[0]
    familyKey = family.key
    const panel = make("div", null, "families")
    panel.append(make("h2", "Families"), make("p", "Each family's rows as a grid of its factors' levels. A matched control " +
        "differs from its partner row in one factor only (marked); the four corners of two factors show their interaction.", "doc"))
    const picker = make("div", null, "chips")
    for (const item of families) {
        const button = make("button", item.name, "tag chip")
        button.setAttribute("aria-pressed", String(item === family))
        button.onclick = () => {
            familyKey = item.key
            cornerIndex = -1
            render()
        }
        picker.append(button)
    }
    panel.append(picker)
    if (family.suite) panel.append(make("p", family.suite, "time"))
    const corner = family.four_corners[cornerIndex]
    if (family.four_corners.length) {
        const corners = make("div", null, "corners")
        corners.append(make("p", "Four corners", "label"))
        family.four_corners.forEach((item, index) => {
            const button = make("button", item.factors.join(" × "), "corner-button")
            button.setAttribute("aria-pressed", String(index === cornerIndex))
            button.title = item.interaction || ""
            button.onclick = () => {
                cornerIndex = cornerIndex === index ? -1 : index
                render()
            }
            corners.append(button)
        })
        if (corner?.interaction) corners.append(make("p", corner.interaction, "doc"))
        panel.append(corners)
    }
    const partners = new Map()
    for (const control of family.matched_controls) partners.set(control.row, control)
    const cornerRows = new Set(family.four_corners.flatMap(item => item.rows))
    const table = make("table", null, "grid family-grid")
    const head = make("tr")
    head.append(make("th", "Row"))
    for (const factor of family.factors) {
        const th = make("th", factor.name)
        th.title = [factor.scope, factor.field].filter(Boolean).join(".")
        if (corner?.factors.includes(factor.name)) th.className = "corner-factor"
        head.append(th)
    }
    head.append(make("th", "Control"), make("th", "Case"))
    const thead = make("thead")
    thead.append(head)
    const body = make("tbody")
    for (const row of family.rows) {
        const control = partners.get(row.id)
        const line = make("tr")
        if (corner?.rows.includes(row.id)) line.className = "corner-row"
        else if (cornerRows.has(row.id)) line.className = "in-corner"
        const id = make("td", row.id)
        if (row.state) id.append(make("span", " " + row.state, "time"))
        line.append(id)
        for (const factor of family.factors) {
            const cell = make("td", row.settings[factor.name] ?? "–")
            if (control?.factor === factor.name) {
                cell.className = "control-diff"
                cell.title = "Differs from " + control.partner + " in this factor only"
            }
            line.append(cell)
        }
        line.append(make("td", control ? "↔ " + control.partner : ""))
        const cell = make("td")
        if (row.case) cell.append(caseLink(row.case, row.suite || family.suite))
        if (row.expected) cell.title = row.expected
        line.append(cell)
        body.append(line)
    }
    table.append(thead, body)
    const scroll = make("div", null, "grid-scroll")
    scroll.append(table)
    panel.append(scroll)
    return panel
}

// ---- Benchmarks --------------------------------------------------------------------------

function number(value, unit) {
    if (!Number.isFinite(value)) return ""
    const digits = Math.abs(value) >= 100 ? 1 : Math.abs(value) >= 1 ? 2 : 4
    return value.toFixed(digits) + (unit ? " " + unit : "")
}

function benchmarksView() {
    const panel = make("div", null, "benchmarks")
    panel.append(make("h2", "Benchmarks"), make("p", "Each metric of this run, the most it is allowed against the recorded " +
        "runs, and the verdict. The sparkline shows the recorded runs, oldest first, then this run (the larger dot).", "doc"))
    for (const benchmark of report.benchmarks) {
        const box = make("section", null, "benchmark")
        const facts = [benchmark.shard, benchmark.product, benchmark.commit && shortCommit(benchmark.commit), benchmark.recorded_at,
            benchmark.runner?.cpu && benchmark.runner.cpu + (benchmark.runner.cpus ? " × " + benchmark.runner.cpus : "")].filter(Boolean)
        box.append(make("p", facts.join(" · "), "time"))
        if (benchmark.discarded) box.append(make("p", "This run's measurements were discarded: they are shown but judge nothing.", "note"))
        if (benchmark.history === false) {
            const none = make("p", null, "note")
            none.append(make("strong", "No history: nothing judged."), document.createTextNode(" The run read no recorded runs " +
                "(on CI the benchmarks' cache expired or was evicted, or no push recorded one yet): every value is no-baseline."))
            box.append(none)
        }
        const busy = (benchmark.cases || []).some(item => [item.before, item.first_after, item.after].some(idle => idle?.idle === false))
        if (busy) {
            const note = make("p", null, "note")
            note.append(make("strong", "Stack not idle:"), document.createTextNode(" a case calibrated the runner on a stack still " +
                "busy after the wait, which fails it."))
            box.append(note)
        }
        if (benchmark.unjudged) {
            box.append(make("p", "Runner too noisy to judge: a case's calibration moved too much between its calibrations " +
                "on the idle stack, twice" + (Number.isFinite(benchmark.drift) ? " (" + number(benchmark.drift * 100) + "%)" : "") +
                ". Its normalised values are unjudged, never recorded, and the case failed.", "note"))
        }
        if (benchmark.metrics.some(metric => metric.verdict === "missing")) {
            box.append(make("p", "Missing: a case did not measure a value it requires.", "note"))
        }
        if (benchmark.cases?.length) {
            const wait = idle => !idle ? "–" : idle.idle === null ? "not sampled" :
                number(idle.waited_seconds, "s") + (idle.idle ? "" : ", still busy") +
                (Number.isFinite(idle.cores) ? " (" + number(idle.cores) + " cores" +
                    (Number.isFinite(idle.threshold) ? " of " + number(idle.threshold) : "") + ")" : "") +
                (idle.idle === false && idle.busiest ? ": " + idle.busiest.map(busy => busy.service + " " +
                    (Number.isFinite(busy.cores) ? number(busy.cores) : "restarted")).join(", ") : "") +
                (idle.unknown ? "; no CPU sample of " + idle.unknown.join(", ") : "")
            const percent = value => Number.isFinite(value) ? number(value * 100) + "%" : "–"
            const calibrations = make("table", null, "grid")
            const head = make("tr")
            for (const name of ["Case", "Wait for the idle stack, before", "After", "Drift, one core", "All cores"]) head.append(make("th", name))
            const thead = make("thead")
            thead.append(head)
            const tbody = make("tbody")
            for (const item of benchmark.cases) {
                const row = make("tr")
                row.append(make("td", item.case + (item.remeasured ? " (calibrated again)" : "")), make("td", wait(item.before)),
                    make("td", (item.first_after ? wait(item.first_after) + "; again " : "") + wait(item.after)),
                    make("td", percent(item.drift.single)), make("td", percent(item.drift.multi)))
                tbody.append(row)
            }
            calibrations.append(thead, tbody)
            box.append(make("p", "Each case calibrates the runner once the stack has gone idle, before and after its work.", "doc"),
                calibrations)
            for (const item of benchmark.cases) {
                for (const warning of item.warnings ?? []) {
                    box.append(make("p", "Warned, not failed (a pull request's run; a push fails on it): " + item.case + ": " + warning, "note"))
                }
            }
        }
        const table = make("table", null, "grid")
        const header = make("tr")
        for (const name of ["Metric", "Value", "Allowed", "Verdict", "Recorded runs"]) header.append(make("th", name))
        const thead = make("thead")
        thead.append(header)
        const body = make("tbody")
        for (const metric of benchmark.metrics) {
            const row = make("tr")
            const name = make("td")
            name.append(make("strong", metric.metric))
            if (metric.case) name.append(make("span", " " + metric.case, "time"))
            const values = [...metric.recorded, ...(Number.isFinite(metric.value) ? [metric.value] : [])]
            const trend = make("td")
            trend.append(sparklineSvg(values, {
                label: metric.metric + ": " + metric.recorded.length + " recorded runs and this run",
                marks: values.map((_, index) => index === values.length - 1 && Number.isFinite(metric.value)
                    ? (VERDICT_BADGES[metric.verdict] === "failed" ? "failed" : "current") : ""),
                titles: values.map((value, index) => (index === values.length - 1 ? "This run: " : "Recorded: ") + number(value, metric.unit)),
            }))
            const verdict = make("td")
            verdict.append(make("span", VERDICT_NAMES[metric.verdict], "badge " + VERDICT_BADGES[metric.verdict]))
            if (metric.reason) verdict.append(make("span", " " + metric.reason, "time"))
            const allowed = Number.isFinite(metric.allowed) ? number(metric.allowed, metric.unit) +
                (Number.isFinite(metric.tolerance) ? " (tolerance " + number(metric.tolerance) +
                    (Number.isFinite(metric.drift) ? ", widened by " + number(metric.drift) + " for the runner's drift" : "") + ")" : "") : "–"
            const value = Number.isFinite(metric.value) ? number(metric.value, metric.unit) + (metric.direction === "higher" ? " ↑" : "") : "–"
            row.append(name, make("td", value), make("td", allowed), verdict, trend)
            body.append(row)
        }
        table.append(thead, body)
        box.append(table)
        panel.append(box)
    }
    return panel
}

// ---- Slowest tests and steps -------------------------------------------------------------

function durationBar(ms, longest) {
    const width = 120
    const box = svg("svg", {viewBox: "0 0 " + width + " 8", width, height: 8, class: "bar", "aria-hidden": "true"})
    box.append(svg("rect", {x: 0, y: 0, width: Math.max(1, ms / longest * width).toFixed(1), height: 8}))
    return box
}

function slowestView() {
    const panel = make("div", null, "slowest")
    panel.append(make("h2", "Slowest tests and steps"), make("p", "Per lane, the ten slowest tests and the ten slowest story " +
        "steps (a test's own Given/When/Then lines). Order the test list by duration with the list's order control.", "doc"))
    report.runs.forEach((run, index) => {
        const tests = report.tests.filter(test => test.run === index)
        const slow = Insights.slowestTests(tests)
        if (!slow.length) return
        const box = make("section", null, "lane-slowest")
        box.append(make("h3", run.label || run.name))
        const longest = slow[0].durationMs || 1
        const list = make("ol", null, "slow-list")
        for (const test of slow) {
            const item = make("li")
            item.append(durationBar(test.durationMs, longest), timing(test.durationMs), caseLink(test.name, test.source))
            list.append(item)
        }
        box.append(make("p", "Tests", "label"), list)
        const steps = Insights.slowestSteps(tests)
        if (steps.length) {
            const stepList = make("ol", null, "slow-list")
            const top = steps[0].durationMs || 1
            for (const entry of steps) {
                const item = make("li")
                const open = make("button", entry.test.name, "case-ref " + entry.test.status)
                open.onclick = () => openCase(entry.test.id)
                item.append(durationBar(entry.durationMs, top), timing(entry.durationMs), sentence(entry.step.title), make("span", " in ", "time"), open)
                stepList.append(item)
            }
            box.append(make("p", "Steps", "label"), stepList)
        }
        panel.append(box)
    })
    return panel
}

// ---- History ------------------------------------------------------------------------------

function historyView() {
    const {runs} = report.history
    const panel = make("div", null, "history-view")
    panel.append(make("h2", "History"), make("p", runs.length + " recorded full runs, from " + runs[0].date.slice(0, 10) +
        " to " + runs[runs.length - 1].date.slice(0, 10) + ". A test is flaky when it passed and failed on the same commit.", "doc"))
    const flaky = Insights.flakyTests(report.history).map(id => report.tests.find(test => test.id === id)).filter(Boolean)
    panel.append(make("h3", flaky.length ? flaky.length + (flaky.length === 1 ? " flaky test" : " flaky tests") : "No flaky test"))
    const list = make("ul", null, "level-cases")
    for (const test of flaky) {
        const found = Insights.testHistory(report.history, test.id)
        const item = make("li")
        item.append(caseLink(test.name, test.source), make("span", percent(found.passRate ?? 0) + " passed · " +
            found.flakyCommits.map(shortCommit).join(", "), "time"))
        list.append(item)
    }
    panel.append(list)
    const failing = report.tests.map(test => [test, Insights.testHistory(report.history, test.id)])
        .filter(([, found]) => found.failed).sort((a, b) => a[1].passRate - b[1].passRate).slice(0, 30)
    panel.append(make("h3", "Lowest pass rates"))
    const rates = make("ul", null, "level-cases")
    for (const [test, found] of failing) {
        const item = make("li")
        item.append(caseLink(test.name, test.source), make("span", percent(found.passRate) + " of " + (found.passed + found.failed), "time"))
        rates.append(item)
    }
    if (!failing.length) rates.append(make("li", "No test failed in the recorded runs.", "note"))
    panel.append(rates)
    return panel
}

/** The article for a view other than Tests, drawn again only when it or the report changed. */
function showView() {
    const state = [view, familyKey, cornerIndex, report]
    if (drawnView?.every((item, index) => item === state[index])) return
    drawnView = state
    const panel = byId("scenario")
    frameHandler = null
    const build = {coverage: coverageView, enums: enumsView, families: familiesView, benchmarks: benchmarksView,
        slowest: slowestView, history: historyView}[view]
    panel.replaceChildren(build())
}
