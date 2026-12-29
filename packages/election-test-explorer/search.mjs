// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

// The search box and the tag index. Shared by the page (inlined as a classic script, so
// no imports) and the tests.

// Tag families, in the order the index lists them. Anything else with a `prefix:` gets a
// group of its own after these, and plain words go to "Other".
const FAMILIES = [
    ["family", "family:", "Families"],
    ["lane", "lane-", "Lanes"],
    ["layer", "layer:", "Layers"],
    ["scope", "scope:", "Scopes"],
    ["field", "field:", "Fields"],
    ["product", "product:", "Products"],
    ["value", "value:", "Values"],
]
const KEYS = ["tag", "suite", "file", "field", "value"]

/** The group a tag belongs to: `{key, prefix, title}`. */
export function tagGroup(tag) {
    for (const [key, prefix, title] of FAMILIES) {
        if (tag.startsWith(prefix) && tag.length > prefix.length) return {key, prefix, title}
    }
    const match = /^([a-z][a-z0-9-]{0,30}):./i.exec(tag)
    if (match) return {key: match[1].toLowerCase(), prefix: match[1] + ":", title: match[1]}
    return {key: "", prefix: "", title: "Other"}
}

/** Every tag of `tests` with its test count, grouped by family: `[{key, title, tags: [{tag, count}]}]`. */
export function tagIndex(tests) {
    const counts = new Map()
    for (const test of tests) {
        for (const tag of new Set(test.tags)) counts.set(tag, (counts.get(tag) || 0) + 1)
    }
    const groups = new Map()
    for (const [tag, count] of counts) {
        const group = tagGroup(tag)
        if (!groups.has(group.key)) groups.set(group.key, {key: group.key, title: group.title, prefix: group.prefix, tags: []})
        groups.get(group.key).tags.push({tag, count})
    }
    const order = key => {
        const known = FAMILIES.findIndex(([name]) => name === key)
        return known >= 0 ? known : key === "" ? 1000 : 100
    }
    return [...groups.values()]
        .sort((a, b) => order(a.key) - order(b.key) || a.key.localeCompare(b.key))
        .map(group => ({...group, tags: group.tags.sort((a, b) => a.tag.localeCompare(b.tag, "en", {numeric: true}))}))
}

// A query is words and `key:value` tokens; a value with spaces is quoted.
function tokens(text) {
    const out = []
    const pattern = /(\S+?):"([^"]*)"?|"([^"]*)"?|(\S+)/g
    let match
    while ((match = pattern.exec(text))) {
        const start = match.index
        const end = start + match[0].length
        if (match[1] !== undefined && KEYS.includes(match[1].toLowerCase())) {
            out.push({key: match[1].toLowerCase(), value: match[2], start, end})
        } else if (match[3] !== undefined) {
            out.push({key: "", value: match[3], start, end})
        } else {
            const raw = match[1] !== undefined ? match[0] : match[4]
            const keyed = /^([a-z]+):(.*)$/is.exec(raw)
            if (keyed && KEYS.includes(keyed[1].toLowerCase())) {
                out.push({key: keyed[1].toLowerCase(), value: keyed[2], start, end})
            } else {
                out.push({key: "", value: raw, start, end})
            }
        }
    }
    return out
}

/** The query's filters: `{tags, suites, files, fields, values, words}`, all lower case; empty values are ignored. */
export function parseQuery(text) {
    const query = {tags: [], suites: [], files: [], fields: [], values: [], words: []}
    for (const {key, value} of tokens(text)) {
        const lower = value.toLowerCase()
        if (!lower) continue
        if (key === "tag") query.tags.push(lower)
        else if (key === "suite") query.suites.push(lower)
        else if (key === "file") query.files.push(lower)
        else if (key === "field") query.fields.push(lower)
        else if (key === "value") query.values.push(lower)
        else query.words.push(lower)
    }
    return query
}

/**
 * The configuration fields (`scope.field`) and values a test exercises: its coverage
 * entries (from the run's row states, `test.coverage`) and its `scope:`, `field:` and
 * `value:` tags. All lower case.
 */
export function fieldsAndValues(test) {
    const fields = new Set(), values = new Set()
    for (const entry of test.coverage || []) {
        fields.add(entry.field.toLowerCase())
        if (entry.value) values.add(entry.value.toLowerCase())
    }
    const tagged = prefix => test.tags.filter(tag => tag.startsWith(prefix)).map(tag => tag.slice(prefix.length).toLowerCase())
    const scopes = tagged("scope:")
    for (const field of tagged("field:")) {
        fields.add(field)
        for (const scope of scopes) fields.add(scope + "." + field)
    }
    for (const value of tagged("value:")) values.add(value)
    return {fields, values}
}

/** Whether a test meets every filter of a parsed query (AND). A tag token is an exact tag. */
export function matches(test, query) {
    const tags = test.tags.map(tag => tag.toLowerCase())
    const suite = test.suite.toLowerCase()
    const file = (test.source || "").toLowerCase()
    if (!query.tags.every(tag => tags.includes(tag))) return false
    if (query.fields.length || query.values.length) {
        const {fields, values} = fieldsAndValues(test)
        // A field matches as `scope.field` or as the bare field name.
        const hasField = term => [...fields].some(field => field === term || field.endsWith("." + term))
        if (!query.fields.every(hasField)) return false
        if (!query.values.every(value => values.has(value))) return false
    }
    if (!query.suites.every(part => suite.includes(part))) return false
    if (!query.files.every(part => file.includes(part))) return false
    const haystack = (test.name + " " + test.suite + " " + test.tags.join(" ") + " " + (test.source || "")).toLowerCase()
    return query.words.every(word => haystack.includes(word))
}

/** A token as typed in the box: quoted when it has spaces or quotes. */
export function formatToken(key, value) {
    const safe = /^[^\s"]+$/.test(value) ? value : '"' + value.replace(/"/g, "") + '"'
    return key ? key + ":" + safe : safe
}

/** The suite name a reader recognises: the long name without its lane. */
export function suiteLabel(suite) {
    return suite.split(".").slice(1).join(".") || suite
}

/** The token being typed at `caret`: `{key, value, start, end}` (an empty one between words). */
export function tokenAt(text, caret) {
    for (const token of tokens(text)) {
        if (token.start <= caret && caret <= token.end) return token
    }
    return {key: "", value: "", start: caret, end: caret}
}

/**
 * What to offer for the token at `caret`: tags first, then suites and files, each
 * `{kind, value, label, count}`. A `tag:` token only offers tags, and so on.
 */
export function suggest(text, caret, tests, limit = 12) {
    const token = tokenAt(text, caret)
    const needle = token.value.toLowerCase()
    if (!needle && !token.key) return []
    const query = parseQuery(text.slice(0, token.start) + text.slice(token.end))
    const taken = new Set(query.tags)
    const score = name => {
        const lower = name.toLowerCase()
        if (!needle) return 2
        if (lower === needle) return 0
        if (lower.startsWith(needle)) return 1
        const at = lower.indexOf(needle)
        if (at < 0) return -1
        // A match at the start of a part of the name (after : - . / or a space) beats one inside a word.
        return /[:\-./ _]/.test(lower[at - 1]) ? 2 : 3
    }
    const out = []
    const offer = (kind, entries) => {
        const found = []
        for (const [value, label, count] of entries) {
            const rank = score(value)
            if (rank >= 0) found.push({kind, value, label, count, rank})
        }
        found.sort((a, b) => a.rank - b.rank || b.count - a.count || a.value.localeCompare(b.value))
        out.push(...found)
    }
    const want = key => !token.key || token.key === key
    if (want("tag")) {
        const counts = new Map()
        for (const test of tests) for (const tag of test.tags) counts.set(tag, (counts.get(tag) || 0) + 1)
        offer("tag", [...counts].filter(([tag]) => !taken.has(tag.toLowerCase())).map(([tag, count]) => [tag, tag, count]))
    }
    if (want("suite")) {
        const counts = new Map()
        for (const test of tests) {
            const label = suiteLabel(test.suite)
            counts.set(label, (counts.get(label) || 0) + 1)
        }
        offer("suite", [...counts].map(([label, count]) => [label, label, count]))
    }
    if (token.key === "field" || token.key === "value") {
        const fields = new Map(), values = new Map()
        for (const test of tests) {
            const found = fieldsAndValues(test)
            for (const field of found.fields) if (field.includes(".")) fields.set(field, (fields.get(field) || 0) + 1)
            for (const value of found.values) values.set(value, (values.get(value) || 0) + 1)
        }
        // Only for a field: or value: token; without a key, tags already name the same ones.
        if (token.key === "field") offer("field", [...fields].map(([field, count]) => [field, field, count]))
        if (token.key === "value") offer("value", [...values].map(([value, count]) => [value, value, count]))
    }
    if (want("file")) {
        const counts = new Map()
        for (const test of tests) if (test.source) counts.set(test.source, (counts.get(test.source) || 0) + 1)
        offer("file", [...counts].map(([source, count]) => [source, source.split("/").slice(-2).join("/"), count]))
    }
    // Without a key, keep a few of each kind rather than only tags.
    if (!token.key) {
        const byKind = kind => out.filter(item => item.kind === kind)
        const tags = byKind("tag"), suites = byKind("suite"), files = byKind("file")
        const share = Math.max(2, Math.floor(limit / 3))
        const picked = [...tags.slice(0, limit - Math.min(share, suites.length) - Math.min(share, files.length)),
            ...suites.slice(0, share), ...files.slice(0, share)]
        return picked.slice(0, limit).map(({rank, ...item}) => item)
    }
    return out.slice(0, limit).map(({rank, ...item}) => item)
}

/** The text with the token at `caret` replaced by a suggestion, and the caret after it. */
export function applySuggestion(text, caret, suggestion) {
    const token = tokenAt(text, caret)
    const inserted = formatToken(suggestion.kind, suggestion.value) + " "
    const after = text.slice(token.end).replace(/^\s+/, "")
    const value = text.slice(0, token.start) + inserted + after
    return {text: value, caret: token.start + inserted.length}
}

/** The query text with a `tag:` token added, or removed when it is already there. */
export function toggleTag(text, tag) {
    const lower = tag.toLowerCase()
    const kept = tokens(text).filter(token => !(token.key === "tag" && token.value.toLowerCase() === lower))
    const rest = kept.map(token => text.slice(token.start, token.end))
    if (kept.length === tokens(text).length) rest.push(formatToken("tag", tag))
    return rest.join(" ") + (rest.length ? " " : "")
}
