// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// Readers of the run's other outputs: the coverage row states, the enum-variant gaps,
// the benchmarks, the random-election failures and the battery's family designs. Each
// copies only the fields the page shows, checked for type and size, so nothing else in a
// file reaches the page. A file that fails a check is left out with a problem message;
// it never stops a report from loading.

const MAX_LIST = 5000
const MAX_TEXT = 4000

export class ReaderError extends Error {}

function check(ok, problem) {
    if (!ok) throw new ReaderError(problem)
}

const isObject = value => typeof value === "object" && value !== null && !Array.isArray(value)

function text(value, what, max = MAX_TEXT) {
    check(typeof value === "string" && value.length <= max, what + " is not a text of at most " + max + " characters")
    return value
}

// A name: a text that is not blank.
function label(value, what, max = MAX_TEXT) {
    check(typeof value === "string" && value.trim() !== "" && value.length <= max, what + " is not a name of at most " + max + " characters")
    return value
}

function optionalText(value, what, max = MAX_TEXT) {
    return value === undefined || value === null ? undefined : text(value, what, max)
}

// `{[key]: text}` for an optional text that is there, else `{}`: spread into a result.
function optional(key, value, what, max = MAX_TEXT) {
    const found = optionalText(value, what, max)
    return found === undefined ? {} : {[key]: found}
}

function list(value, what, max = MAX_LIST) {
    check(Array.isArray(value) && value.length <= max, what + " is not a list of at most " + max)
    return value
}

function number(value, what) {
    check(typeof value === "number" && Number.isFinite(value) && Math.abs(value) <= 1e15, what + " is not a finite number")
    return value
}

function count(value, what) {
    check(Number.isSafeInteger(value) && value >= 0, what + " is not a count")
    return value
}

// A short scalar shown as text: a setting's level, a seed, a credit kind.
function scalar(value, what, max = 400) {
    if (typeof value === "number" || typeof value === "boolean") return String(value)
    return text(value, what, max)
}

function choice(value, choices, what) {
    check(choices.includes(value), what + " is not one of " + choices.join(", "))
    return value
}

// A map of short names to counts or short texts, as coverage totals are.
function tally(value, what) {
    check(isObject(value), what + " is not an object")
    const entries = Object.entries(value)
    check(entries.length <= 200, what + " has too many entries")
    return Object.fromEntries(entries.map(([key, item]) => [text(key, what, 200),
        typeof item === "number" ? number(item, what) : text(item, what, 400)]))
}

// A case of a row: the test it names, where and how it ran.
function rowCase(data, what) {
    check(isObject(data), what + " is not an object")
    const out = {case: label(data.case, what + " case", 1000)}
    for (const key of ["suite", "lane", "value", "observation", "credit", "verdict"]) {
        const value = optionalText(data[key], what + " " + key, key === "value" ? 2000 : 400)
        if (value !== undefined) out[key] = value
    }
    return out
}

// A level's credits: each credit kind and how it was earned, as short texts.
function credits(value, what) {
    check(isObject(value), what + " is not an object")
    return Object.fromEntries(Object.entries(value).slice(0, 40).map(([kind, item]) =>
        [text(kind, what + " kind", 100), Array.isArray(item) ?
            list(item, what, 40).map(part => scalar(part, what)) : scalar(item, what)]))
}

/**
 * row-states.json of `step-robot coverage`: every reviewed row, its state, its levels'
 * states and credits, and its cases. The result has the file's shape with only these fields.
 */
export function readRowStates(data) {
    check(isObject(data), "row-states.json is not an object")
    const out = {rows: []}
    if (data.denominator !== undefined) out.denominator = count(data.denominator, "the denominator")
    if (data.states !== undefined) out.states = tally(data.states, "states")
    if (data.credit_totals !== undefined) out.credit_totals = tally(data.credit_totals, "credit totals")
    for (const [index, row] of list(data.rows, "rows").entries()) {
        const what = "row " + (index + 1)
        check(isObject(row), what + " is not an object")
        const item = {
            scope: label(row.scope, what + " scope", 200),
            field: label(row.field, what + " field", 200),
            state: text(row.state, what + " state", 200),
            values: {},
            value_credits: {},
            cases: list(row.cases ?? [], what + " cases", 500).map((entry, at) => rowCase(entry, what + " case " + (at + 1))),
        }
        for (const key of ["storage", "behaviour"]) {
            const value = optionalText(row[key], what + " " + key, 200)
            if (value !== undefined) item[key] = value
        }
        const reason = optionalText(row.reason, what + " reason", 1000000)
        if (reason) item.reason = reason.length > MAX_TEXT ? reason.slice(0, MAX_TEXT) + " …" : reason
        const values = row.values ?? {}
        check(isObject(values), what + " values is not an object")
        for (const [level, state] of Object.entries(values).slice(0, 200)) {
            item.values[text(level, what + " level", 400)] = text(state, what + " level state", 200)
        }
        const split = row.value_credits ?? {}
        check(isObject(split), what + " value credits is not an object")
        for (const [level, value] of Object.entries(split).slice(0, 200)) {
            item.value_credits[text(level, what + " level", 400)] = credits(value, what + " credits")
        }
        out.rows.push(item)
    }
    return out
}

export const VARIANT_STATES = ["runtime", "admin-only", "storage-only", "refused", "unreachable", "missing"]

/** coverage/enum-variants.json: per enum, which variants a case covers and how. */
export function readEnumVariants(data) {
    check(isObject(data) && data.version === 1, "enum-variants.json is not version 1")
    const out = {version: 1, enums: []}
    const product = optionalText(data.product, "the product", 40)
    if (product) out.product = product
    for (const [index, entry] of list(data.enums, "enums", 1000).entries()) {
        const what = "enum " + (index + 1)
        check(isObject(entry), what + " is not an object")
        out.enums.push({
            enum: label(entry.enum, what + " name", 200),
            ...optional("source", entry.source, what + " source", 400),
            rows: list(entry.rows ?? [], what + " rows", 200).map(row => text(row, what + " row", 400)),
            variants: list(entry.variants, what + " variants", 400).map((variant, at) => {
                const name = what + " variant " + (at + 1)
                check(isObject(variant), name + " is not an object")
                const item = {
                    variant: label(variant.variant, name, 200),
                    documented: variant.documented === true,
                    state: choice(variant.state, VARIANT_STATES, name + " state"),
                    credits: list(variant.credits ?? [], name + " credits", 40).map(credit => scalar(credit, name + " credit")),
                    cases: list(variant.cases ?? [], name + " cases", 200).map(item => {
                        check(isObject(item), name + " case is not an object")
                        return {name: label(item.name, name + " case name", 1000), ...optional("source", item.source, name + " case source", 400)}
                    }),
                }
                const rationale = optionalText(variant.rationale, name + " rationale")
                if (rationale) item.rationale = rationale
                return item
            }),
        })
    }
    return out
}

// "discarded" is an older run's: from round 4 a drifting runner widens the tolerance, and past
// a bound leaves the value "unjudged".
export const VERDICTS = ["no-baseline", "within", "slower", "worse", "report-only", "unjudged", "missing", "discarded"]
const MAX_RECORDED = 200

function runner(data) {
    check(isObject(data), "the runner is not an object")
    const out = {}
    const cpu = optionalText(data.cpu, "the runner's CPU", 200)
    if (cpu) out.cpu = cpu
    if (data.cpus !== undefined) out.cpus = count(data.cpus, "the runner's CPU count")
    return out
}

/** A wait for the idle stack before a calibration: `{waited_seconds, idle, cores, threshold, busiest, unknown}`. */
function idleWait(data, what) {
    check(isObject(data), what + " is not an object")
    const out = {waited_seconds: number(data.waited_seconds, what + " wait")}
    check(out.waited_seconds >= 0, what + " wait is negative")
    check(data.idle === null || data.idle === undefined || typeof data.idle === "boolean", what + " idle is not true, false or null")
    out.idle = typeof data.idle === "boolean" ? data.idle : null
    if (data.cores !== undefined && data.cores !== null) out.cores = number(data.cores, what + " cores")
    if (data.threshold !== undefined && data.threshold !== null) out.threshold = number(data.threshold, what + " threshold")
    // The busiest containers when the wait ended; a restarted one's cores are null.
    if (data.busiest !== undefined && data.busiest !== null) {
        const busiest = list(data.busiest, what + " busiest", 10).map((busy, index) => {
            check(isObject(busy), what + " busiest " + (index + 1) + " is not an object")
            const item = {service: label(busy.service, what + " busiest service", 200)}
            if (busy.cores !== undefined && busy.cores !== null) item.cores = number(busy.cores, what + " busiest cores")
            return item
        })
        if (busiest.length) out.busiest = busiest
    }
    // The containers no numeric CPU sample said anything of over its window.
    if (data.unknown !== undefined && data.unknown !== null) {
        const unknown = list(data.unknown, what + " unknown", 100).map(service => label(service, what + " unknown service", 200))
        if (unknown.length) out.unknown = unknown
    }
    return out
}

/** A case's calibrations: its waits for the idle stack, the drift of each rate, whether it calibrated again and what only warned. */
function benchmarkCase(data, index) {
    const what = "case " + (index + 1)
    check(isObject(data), what + " is not an object")
    const out = {case: label(data.case, what + " name", 1000), remeasured: data.remeasured === true, drift: {}}
    const drift = data.drift ?? {}
    check(isObject(drift), what + " drift is not an object")
    for (const key of ["single", "multi"]) {
        if (drift[key] !== undefined && drift[key] !== null) out.drift[key] = number(drift[key], what + " " + key + " drift")
    }
    const idle = data.idle ?? {}
    check(isObject(idle), what + " idle is not an object")
    for (const key of ["before", "first_after", "after"]) {
        if (idle[key] !== undefined && idle[key] !== null) out[key] = idleWait(idle[key], what + " " + key)
    }
    // What only warned: the busy calibrations a pull request's run does not fail on.
    if (data.warnings !== undefined && data.warnings !== null) {
        const warnings = list(data.warnings, what + " warnings", 20).map(warning => label(warning, what + " warning", 2000))
        if (warnings.length) out.warnings = warnings
    }
    return out
}

/** benchmarks/run.json: every metric of this run against the recorded runs, in the file's shape. */
export function readBenchmarks(data) {
    check(isObject(data) && data.version === 1, "benchmarks/run.json is not version 1")
    const out = {version: 1, discarded: data.discarded === true, unjudged: data.unjudged === true}
    // false when the run read no recorded history (an expired or evicted cache): nothing was judged.
    if (typeof data.history === "boolean") out.history = data.history
    if (data.drift !== undefined && data.drift !== null) out.drift = number(data.drift, "the drift")
    Object.assign(out, optional("product", data.product, "the product", 40), optional("commit", data.commit, "the commit", 80),
        optional("recorded_at", data.recorded_at, "the time", 60))
    if (data.runner !== undefined) out.runner = runner(data.runner)
    if (data.cases !== undefined) out.cases = list(data.cases, "cases", 100).map(benchmarkCase)
    out.metrics = list(data.metrics, "metrics", 500).map((metric, index) => {
        const what = "metric " + (index + 1)
        check(isObject(metric), what + " is not an object")
        const item = {
            key: label(metric.key, what + " key", 200),
            ...optional("case", metric.case, what + " case", 1000),
            metric: label(metric.metric, what + " name", 200),
            unit: optionalText(metric.unit, what + " unit", 40) ?? "",
            direction: choice(metric.direction, ["lower", "higher"], what + " direction"),
            ...optional("kind", metric.kind, what + " kind", 100),
            verdict: choice(metric.verdict, VERDICTS, what + " verdict"),
            recorded: list(metric.recorded ?? [], what + " recorded runs", 10000).slice(-MAX_RECORDED)
                .map(value => number(value, what + " recorded value")),
        }
        // A missing metric was not measured: it has no value, and says why.
        if (item.verdict === "missing") {
            check(metric.value === null || metric.value === undefined, what + " is missing but has a value")
            Object.assign(item, optional("reason", metric.reason, what + " reason", 500))
        } else {
            item.value = number(metric.value, what + " value")
        }
        for (const key of ["allowed", "tolerance", "drift"]) {
            if (metric[key] !== undefined && metric[key] !== null) item[key] = number(metric[key], what + " " + key)
        }
        return item
    })
    return out
}

/**
 * tally-benchmark/run.json of older runs, with tally-benchmark/history.json's recorded
 * runs when given, as a benchmarks/run.json of one report-only metric.
 */
export function readLegacyBenchmark(data, history) {
    check(isObject(data) && isObject(data.benchmark), "tally-benchmark/run.json has no benchmark")
    const sizes = ["ballots", "areas"].map(key => data.benchmark[key] === undefined ? undefined :
        count(data.benchmark[key], "the benchmark's " + key))
    const recorded = []
    if (history !== undefined) {
        check(isObject(history), "tally-benchmark/history.json is not an object")
        for (const entry of list(history.runs, "recorded runs", 10000).slice(-MAX_RECORDED)) {
            check(isObject(entry), "a recorded run is not an object")
            recorded.push(number(entry.seconds, "a recorded time"))
        }
    }
    return readBenchmarks({
        version: 1,
        product: data.benchmark.product,
        commit: data.commit || undefined,
        recorded_at: data.recorded_at,
        runner: data.runner,
        metrics: [{
            key: "tally-seconds",
            case: sizes[0] === undefined ? undefined : sizes[0] + " ballots" + (sizes[1] === undefined ? "" : " in " + sizes[1] + " areas"),
            metric: "tally time",
            unit: "s",
            direction: "lower",
            kind: "wall",
            value: data.seconds,
            verdict: "report-only",
            recorded,
        }],
    })
}

const MAX_JSON_BYTES = 256 * 1024
const MAX_JSON_DEPTH = 24

// Plain JSON data shown as indented text: objects, lists, texts, numbers, booleans and null.
function plainJson(value, what, depth = 0) {
    check(depth <= MAX_JSON_DEPTH, what + " is nested too deeply")
    if (value === null || typeof value === "boolean" || typeof value === "string") return value
    if (typeof value === "number") return number(value, what)
    if (Array.isArray(value)) return list(value, what, 10000).map(item => plainJson(item, what, depth + 1))
    check(isObject(value), what + " is not JSON data")
    return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, plainJson(item, what, depth + 1)]))
}

function boundedJson(value, what) {
    if (value === undefined) return {}
    const data = plainJson(value, what)
    check(JSON.stringify(data).length <= MAX_JSON_BYTES, what + " is larger than " + MAX_JSON_BYTES + " bytes")
    return data
}

/** random-election/<seed>.json: a generated election a test failed on, and how to replay it. */
export function readRandomElection(data) {
    check(isObject(data) && data.version === 1, "the random-election record is not version 1")
    const seed = scalar(data.seed, "the seed", 40)
    check(/^\d{1,20}$/.test(seed), "the seed is not a non-negative integer")
    const out = {version: 1, seed, test: label(data.test, "the test", 1000)}
    Object.assign(out, optional("lane", data.lane, "the lane", 40), optional("replay", data.replay, "the replay command", 2000))
    for (const key of ["election", "expected", "actual", "shrunk_from"]) {
        if (data[key] !== undefined) out[key] = boundedJson(data[key], "the " + key.replace("_", " "))
    }
    return out
}

function settingsOf(value, what) {
    check(isObject(value), what + " settings are not an object")
    return Object.fromEntries(Object.entries(value).slice(0, 40).map(([key, item]) =>
        [text(key, what + " factor", 200), scalar(item, what + " level")]))
}

function names(value, what) {
    if (typeof value === "string") return [text(value, what, 400)]
    return list(value ?? [], what, 40).map(item => text(item, what, 400))
}

/** A battery family's design (scripts/e2e/robot/battery/<family>/family.json): its factor grid, in the file's shape. */
export function readFamily(data) {
    check(isObject(data), "the family is not an object")
    const factors = list(data.factors, "factors", 20).map((factor, index) => {
        const what = "factor " + (index + 1)
        check(isObject(factor), what + " is not an object")
        return {
            name: label(factor.name, what + " name", 200),
            ...optional("field", factor.field, what + " field", 200),
            ...optional("scope", factor.scope, what + " scope", 200),
            levels: list(factor.levels ?? [], what + " levels", 40).map(level => scalar(level, what + " level")),
        }
    })
    const rows = list(data.rows, "rows", 2000).map((row, index) => {
        const what = "row " + (index + 1)
        check(isObject(row), what + " is not an object")
        return {
            id: scalar(row.id, what + " id", 200),
            ...optional("case", row.case, what + " case", 1000),
            ...optional("suite", row.suite, what + " suite", 400),
            settings: settingsOf(row.settings ?? {}, what),
            ...optional("state", row.state, what + " state", 200),
            ...optional("expected", row.expected, what + " expected"),
        }
    })
    const matched = list(data.matched_controls ?? [], "matched controls", 2000).map((control, index) => {
        const what = "matched control " + (index + 1)
        check(isObject(control), what + " is not an object")
        return {row: scalar(control.row, what + " row"), partner: scalar(control.partner, what + " partner"),
            factor: label(control.factor, what + " factor", 200)}
    })
    const corners = list(data.four_corners ?? [], "four corners", 200).map((corner, index) => {
        const what = "four corners " + (index + 1)
        check(isObject(corner), what + " is not an object")
        return {
            factors: names(corner.factors, what + " factors"),
            rows: names(corner.rows, what + " rows"),
            ...optional("interaction", corner.interaction ?? corner.demonstrated ?? corner.name, what + " interaction"),
        }
    })
    return {name: label(data.name, "the family name", 400), ...optional("suite", data.suite, "the suite", 400),
        factors, rows, matched_controls: matched, four_corners: corners}
}
