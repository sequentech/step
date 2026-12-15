// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"

const scopes = {
    candidate: ["type","is_category_list"], area:["description"],
    event: ["elections_order", "show_cast_vote_logs", "skip_election_list", "logo_url"],
    election: ["cast_vote_confirm", "audit_button_cfg"],
    contest: ["under_vote_policy", "candidates_order"],
}

const tabs = {
    "annotations.logo_url":"Look & Feel", "annotations.css":"Look & Feel",
    "settings.help_links":"Look & Feel", "settings.gapi_key":"Integrations",
    "settings.gapi_email":"Integrations", "settings.language_conf":"LANGUAGES"
}
export async function changeField(page, {scope, field, from, to}, checking) {
    if (scope==="tenant") {
        assert(Object.hasOwn(tabs,field))
        if (field==="settings.language_conf") {
            const french = page.locator("input.MuiSwitch-input").nth(3)
            assert.equal(await french.isChecked(),checking)
            if (!checking) await french.check()
            return
        }
        const input=page.locator('form input[name="'+field+'"],form textarea[name="'+field+'"]')
        const expected=typeof to==="string"?to:JSON.stringify(to)
        if (!checking) await input.fill(expected)
        assert.equal(await input.inputValue(),expected)
        return
    }
    assert(Object.hasOwn(scopes, scope) && scopes[scope].includes(field))
    assert.notEqual(from, to)
    const source = ["type","description"].includes(field) ? field : "presentation." + field
    const bound = 'input[name="' + source + '"], textarea[name="' + source + '"]'
    const input = page.locator(scope==="area"?".MuiDrawer-paper form":"form").locator(bound)
    await input.first().waitFor({state:"attached"})
    assert.equal(await input.count(), 1)
    const accordion = input.locator('xpath=ancestor::div[contains(concat(" ", @class, " "), " MuiAccordion-root ")][1]')
    if (await accordion.count()) {
        const summary = accordion.locator(".MuiAccordionSummary-root").first()
        if (await summary.getAttribute("aria-expanded") !== "true") await summary.click()
    }
    const value = () => typeof to === "boolean" ? input.isChecked() : input.inputValue()
    assert.equal(await value(), checking ? to : from)
    if (checking) return
    if (typeof to === "boolean") {
        await page.locator("form label").filter({has:page.locator(bound)}).click()
    } else if (["type","description"].includes(field)) {
        await input.fill(to)
    } else if (field === "logo_url") {
        assert.equal(to, "https://example.invalid/robot/admin-logo.png")
        await input.fill(to)
    } else {
        assert(/^[a-z-]+$/.test(to))
        const group = input.locator('xpath=ancestor::div[contains(concat(" ", @class, " "), " MuiFormControl-root ")][1]')
        await group.getByRole("combobox").click()
        const menu = page.locator('[id="menu-' + source + '"]')
        await menu.locator('li[role="option"][data-value="' + to + '"]').click()
        await menu.waitFor({state:"hidden"})
    }
    assert.equal(await value(), to)
}

export async function editForm(page, form) {
    const {event, eventName, scope, election, contest} = form
    const portal = "http://localhost:3002"
    assert.equal(new URL(page.url()).origin,portal)
    const tree = [["election_event",event],["election",election],["contest",contest],["candidate",form.record]]
    const tenant=scope==="tenant"
    const toggle=tenant && form.field==="settings.language_conf"
    const index = tenant||scope==="area"?0:["event","election","contest","candidate"].indexOf(scope)
    const save = page.locator((scope==="area"?".MuiDrawer-paper ":"")+'form [role="toolbar"] button').first()
    assert(index >= 0)
    const sidebar = page.locator(".RaSidebar-paper")
    const open = async () => {
        if(tenant) {
            assert(Object.hasOwn(tabs,form.field))
            await sidebar.locator('a[href="/settings"]').first().click()
            await page.getByRole("tab",{name:tabs[form.field],exact:true}).click()
            if (toggle) await page.locator("input.MuiSwitch-input").first().waitFor({state:"attached"})
            else await save.waitFor()
            return
        }
        await sidebar.getByLabel("Search", {exact:true}).fill(eventName)
        for (const [kind, id] of tree.slice(0,index+1)) {
            assert(/^[0-9a-f-]{36}$/.test(id))
            const route = "/sequent_backend_" + kind + "/" + id
            await sidebar.locator('a[href="' + route + '"]').first().click()
            await page.waitForURL(url => url.origin === portal && (url.pathname === route || url.pathname.startsWith(route + "/")))
        }
        if (scope === "area") {
            await page.getByRole("tab",{name:"Areas",exact:true}).click()
            await page.locator(".edit-area-icon").first().click()
        } else if (scope === "event" || scope==="election") await page.getByRole("tab", {name:"Data",exact:true}).click()
        await save.waitFor()
    }
    const query = response => response.request().method() === "POST" && response.url().includes("/v1/graphql")
        ? response.request().postData() || "" : ""
    await open()
    if(!toggle) await changeField(page,form,false)
    const [saved] = await Promise.all([
        page.waitForResponse(response => query(response).includes("mutation")),
        toggle ? changeField(page,form,false) : save.click(),
    ])
    assert.equal(saved.status(),200)
    assert(!Object.hasOwn(await saved.json(),"errors"))
    if(tenant && !toggle && !form.field.startsWith("annotations.")) return
    await sidebar.locator('a[href="/sequent_backend_election_event"]').first().click()
    await page.waitForURL(url => url.origin === portal && url.pathname === "/sequent_backend_election_event")
    await page.locator('form [role="toolbar"]').first().waitFor({state:"hidden"})
    const [table, id] = tenant?["tenant",form.record]:scope==="area"?["area",form.record]:tree[index]
    const [fresh] = await Promise.all([
        page.waitForResponse(response => {
            const body = query(response)
            return !body.includes("mutation") && body.includes("sequent_backend_" + table) && body.includes(id)
        }),
        open(),
    ])
    assert.equal(fresh.status(),200)
    assert(!Object.hasOwn(await fresh.json(),"errors"))
    await changeField(page,form,true)
}
