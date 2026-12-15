// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

import assert from "node:assert/strict"
import {readFileSync} from "node:fs"
import {test} from "node:test"
import {chromium} from "playwright-core"
import {changeField} from "./admin-forms.mjs"

test("each synthetic authoring field requires a change and detects a stale reload", async t => {
    const browser = await chromium.launch()
    t.after(() => browser.close())
    const page = await browser.newPage()
    page.setDefaultTimeout(1200)
    const cases = JSON.parse(readFileSync(new URL("./admin-forms.json",import.meta.url)))
    assert.equal(cases.length,31)
    for (const form of cases) {
        const {field, from, to} = form
        if(form.scope==="tenant"){
            await page.setContent("<form>"+(field==="settings.language_conf" ? '<input class="MuiSwitch-input" type="checkbox">'.repeat(8) : '<textarea name="'+field+'"></textarea>')+"</form>")
            await assert.rejects(changeField(page,form,true))
            await changeField(page,form,false)
            await changeField(page,form,true)
            continue
        }
        const name = ["type","description"].includes(field)?field:"presentation." + field
        const initial = typeof to === "boolean" ? '<label>Switch<input type="checkbox" name="' + name + '"' + (from ? " checked" : "") + '></label>'
            : '<div class="MuiFormControl-root"><input name="' + name + '" value="' + from + '"><button type="button" role="combobox" onclick="document.querySelector(\'ul\').hidden=false">Select</button></div>' +
              '<ul hidden id="menu-' + name + '"><li role="option" data-value="' + to + '" onclick="document.querySelector(\'input\').value=this.dataset.value;this.parentElement.hidden=true">Option</li></ul>'
        await page.setContent('<div class="MuiDrawer-paper"><form>'+initial+"</form></div>")
        await assert.rejects(changeField(page,form,true))
        await changeField(page,form,false)
        await changeField(page,form,true)
        await assert.rejects(changeField(page,form,false))
    }
})
