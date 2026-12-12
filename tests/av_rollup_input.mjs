// node --test tests/av_rollup_input.mjs
import test from "node:test";
import assert from "node:assert/strict";
import {rollupControls} from "../ui/av-rollups.js";

function controls(t, ready, save) {
    let panel;
    class Element {
        selectedIndex = 0;
        set innerHTML(html) {
            this.nodes = new Map(Array.from(html.matchAll(/id="([^"]+)"/g), m => ["#" + m[1], new Element()]));
        }
        setAttribute(name, value) { this[name] = value; }
        querySelector(key) { return this.nodes.get(key); }
        replaceChildren(...nodes) { this.options = nodes; this.selectedIndex = 0; }
        get value() { return this.options[this.selectedIndex].value; }
        set value(input) { this.selectedIndex = this.options.findIndex(o => o.value === input); }
        choose(value) { this.value = value; this.onchange(); }
        click() { if (!this.disabled) return this.onclick(); }
        showModal() { this.open = true; }
        close() { this.open = false; this.onclose(); }
        remove() { panel = undefined; }
    }
    const open = new Element();
    globalThis.Option = class { constructor(label, value) { this.label = label; this.value = value; } };
    globalThis.document = {
        body: {append(node) { panel = node; }},
        getElementById: id => id === "tableRollupOpen" ? open : panel,
        createElement: () => new Element(),
    };
    t.after(() => { delete globalThis.document; delete globalThis.Option; });
    const columns = [
        {id:"normal"},
        {id:"prices", name:"价格", rollup:{target_name:"<书籍>", target_field:"价格", target_revision:3,
            operator:"Sum", operators:["","Sum","Median"], filtered:true}},
        {id:"dates", name:"日期", rollup:{target_name:"日期库", target_field:"时间", target_revision:7,
            operator:"Latest", operators:["Earliest","Latest"]}},
    ];
    rollupControls({columns},ready,save);
    return {open, panel:()=>panel, el:id=>panel.querySelector("#avRollup" + id)};
}

test("rollup editor guards drafts, refreshes options per field, and cancels without saving", t => {
    let draft = true;
    const {open, panel, el} = controls(t, () => !draft, () => assert.fail("unexpected save"));
    open.click();
    assert.equal(panel(),undefined);
    draft = false;
    open.click();
    assert.equal(el("Field").value,"prices");
    assert.equal(el("Target").textContent,"<书籍> › 价格 · 已筛选");
    assert.equal(el("Operator").value,"Sum");
    assert.ok(el("Save").disabled);
    el("Operator").choose("Median");
    assert.ok(!el("Save").disabled);
    el("Field").choose("dates");
    assert.equal(el("Operator").value,"Latest");
    assert.ok(el("Save").disabled);
    assert.deepEqual(el("Operator").options.map(o => o.label),["最早日期","最晚日期"]);
    el("Cancel").click();
    assert.equal(panel(),undefined);
    rollupControls({columns:[{id:"unknown"}]},()=>true,()=>{});
    assert.ok(open.hidden);
});

test("blank means original values, failure preserves selection and prevents duplicate requests", async t => {
    const requests = [];
    let reject;
    const {open,panel,el} = controls(t,()=>true, payload => {
        requests.push(payload);
        if (requests.length === 1) return new Promise((_,fail) => { reject = fail; });
    });
    open.click();
    el("Operator").choose("");
    const pending = el("Save").click();
    el("Save").click();
    let prevented = false;
    panel().oncancel({preventDefault() { prevented = true; }});
    assert.ok(prevented && panel().inert);
    reject(Error("conflict"));
    await pending;
    assert.deepEqual(requests,[{field:"prices",target_revision:3,operator:""}]);
    assert.ok(panel().open && !panel().inert);
    assert.match(el("Error").textContent,/conflict/);
    assert.equal(el("Operator").value,"");
    el("Field").choose("dates");
    el("Operator").choose("Earliest");
    await el("Save").click();
    assert.deepEqual(requests[1],{field:"dates",target_revision:7,operator:"Earliest"});
    assert.equal(panel(),undefined);
});
