// node --test tests/av_relation_input.mjs
import test from "node:test";
import assert from "node:assert/strict";
import {relationButton} from "../ui/av-relations.js";

const item = id => ({id, label:"Row " + id});
const records = Array.from({length:54}, (_,i) => item(String(i)));
function response(page = 1, changes = {}) {
    return {target_revision:7, target_name:"Books", two_way:true, selected:[item("hidden")],
        items:records.slice((page-1)*50,page*50), page, total:records.length, has_more:page === 1, ...changes};
}

async function setup(t, save = async () => {}) {
    let panel;
    class Element {
        dataset = {};
        children = [];
        value = "";
        set innerHTML(markup) {
            this.nodes = new Map(Array.from(markup.matchAll(/id="([^"]+)"/g), m => ["#" + m[1],new Element()]));
        }
        querySelector(key) { return this.nodes.get(key); }
        append(child) { this.children.push(child); }
        replaceChildren() { this.children = []; }
        setAttribute(name,value) { this[name] = value; }
        click() { if (!this.disabled) return this.onclick(); }
        focus() {}
        scrollIntoView() {}
        showModal() { this.open = true; }
        close() { this.open = false; this.onclose?.(); }
        remove() { if (this === panel) panel = null; }
    }
    globalThis.document = {body:{append(node) { panel = node; }},
        createElement:() => new Element(), getElementById:id => panel?.id === id ? panel : null};
    t.after(() => { delete globalThis.document; });

    // Advance debounce and IPC independently, without wall-clock sleeps.
    const timers = new Set();
    t.mock.method(globalThis,"setTimeout", fn => { timers.add(fn); return fn; });
    t.mock.method(globalThis,"clearTimeout", fn => timers.delete(fn));
    function fire() {
        assert.equal(timers.size,1);
        const [fn] = timers;
        timers.delete(fn);
        return fn();
    }
    const requests = [];
    const load = args => new Promise(resolve => requests.push({...args,resolve}));
    function answer(data = response(), index = requests.length-1) { requests[index].resolve(data); }
    const open = relationButton({name:"Author",id:"author"},{text:""},() => true,load,save);
    const $ = key => panel.querySelector("#avRelation" + key);
    const ids = key => $(key).children.map(child => child.dataset.id);
    function search(value) { $("Search").value = value; $("Search").oninput(); }
    open.click();
    const first = fire();
    answer();
    await first;
    return {$, open, fire, answer, search, ids, requests, timers};
}

test("late responses cannot replace newer candidates or drop edits during debounce", async t => {
    const {$,search,fire,answer,ids,requests} = await setup(t);
    $("Candidates").children[2].click();
    search("old");
    const old = fire();
    search("new");
    assert.equal($("Save").disabled,true);
    const latest = fire();
    assert.deepEqual(requests.map(q => q.keyword),["","old","new"]);
    answer(response(1,{items:[item("new")]}));
    await latest;
    answer(response(1,{target_revision:8}),1);
    await old;
    assert.deepEqual(ids("Candidates"),["new"]);
    assert.deepEqual(ids("Selected"),["hidden","2"]);
    assert.equal($("Save").disabled,false);
    search("earlier");
    const earlier = fire();
    search("waiting");
    answer();
    await earlier;
    assert.equal($("Save").disabled,true);
    assert.deepEqual(ids("Candidates"),[]);
});

test("cancel clears pending searches and isolates a reopened picker", async t => {
    const {$,search,open,fire,answer,ids,timers} = await setup(t);
    search("pending");
    $("Cancel").click();
    assert.equal(timers.size,0);
    open.click();
    search("in flight");
    const late = fire();
    $("Cancel").click();
    open.click();
    const fresh = fire();
    answer(response(1,{items:[item("fresh")]}));
    await fresh;
    answer(response(),1);
    await late;
    assert.deepEqual(ids("Candidates"),["fresh"]);
});

test("a changed target revision blocks submitting the previous draft", async t => {
    const save = t.mock.fn();
    const {$,fire,answer,ids} = await setup(t,save);
    $("Candidates").children[1].click();
    $("Next").click();
    const next = fire();
    answer(response(2,{target_revision:8}));
    await next;
    assert.match($("Error").textContent,/已变化/);
    assert.deepEqual(ids("Selected"),["hidden","1"]);
    assert.equal($("Save").disabled,true);
    assert.equal($("Search").disabled,true);
    await $("Save").onclick();
    assert.equal(save.mock.callCount(),0);
});

test("cross-page selections keep their order through failure, retry and double clicks", async t => {
    const writes = [];
    const {$,fire,answer,ids,requests} = await setup(t,async edit => {
        writes.push(edit);
        if (writes.length === 1) throw Error("save failed");
    });
    $("Candidates").children[0].click();
    $("Next").click();
    const next = fire();
    assert.equal(requests[1].page,2);
    answer(response(2));
    await next;
    $("Candidates").children[0].click();
    $("Selected").children[2].children.find(el => el.className === "av-relation-up").click();
    await $("Save").click();
    assert.match($("Error").textContent,/save failed/);
    assert.deepEqual(ids("Selected"),["hidden","50","0"]);
    const retry = $("Save").click();
    $("Save").click();
    $("Cancel").click();
    assert.ok(document.getElementById("avRelationDialog")?.open);
    await retry;
    const expected = {target_revision:7,items:["hidden","50","0"]};
    assert.deepEqual(writes,[expected,expected]);
    assert.equal(document.getElementById("avRelationDialog"),null);
});
