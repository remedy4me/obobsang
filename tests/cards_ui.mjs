// Run with node tests/cards_ui.mjs. No WebView, network or DOM dependency.
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";

const source = await readFile(new URL("../ui/cards.js", import.meta.url));
const {openCards} = await import("data:text/javascript;base64," + source.toString("base64"));

class Element {
    attrs = new Map();
    children = [];
    dataset = {};
    value = "";
    append(...items) { this.children.push(...items); }
    replaceChildren(...items) { this.children = items; }
    setAttribute(k,v) { this.attrs.set(k,v); }
    getAttribute(k) { return this.attrs.get(k); }
    removeAttribute(k) { this.attrs.delete(k); }
    showModal() {}
    focus() {}
    find(test) {
        if (test(this)) return this;
        for (const child of this.children) {
            const item = child.find?.(test);
            if (item) return item;
        }
    }
    querySelector(selector) {
        assert.equal(selector, '[data-rating="good"]');
        return this.find(el => el.dataset.rating === "good");
    }
}
const body = new Element();
globalThis.document = {body, createElement: () => new Element()};
globalThis.Option = Element;
const id = key => body.find(el => el.id === key);
const cls = key => body.find(el => el.className === key);
const rate = key => body.find(el => el.dataset.rating === key).onclick();
const label = text => body.find(el => el.textContent === text);
const card = (id, update={}) => ({
    id, note:1, state:"new", eligible:true, early:false, sets:[], prompt:id,
    direction:"forward", content:"answer " + id, revision:"1", ticket:"initial",
    due:1, buried_until:0, allowance:["default:new",2], ...update
});
let cards = [card("A"),card("reverse",{direction:"reverse"}),card("B")];
const sent = [];
const api = async (op,data) => {
    if (op === "cards") return {cards,sets:[],writable:true};
    assert.equal(op,"study_card");
    const r = data.review;
    sent.push(r);
    if (sent.length === 1) {
        cards = [
            card("A",{state:"learning",early:true,eligible:false,ticket:"early",revision:"2",due:Date.now()+60000}),
            card("reverse",{eligible:false,sibling_buried:true,buried_until:Date.now()+90000}),
            card("B",{ticket:"fresh",prompt:"updated B",allowance:["default:new",1]})
        ];
        return {due:cards[0].due,buried:["reverse"]};
    }
    if (r.card === "B") {
        cards = cards.slice(0,2);
        return {due:Date.now()+86400000,buried:[]};
    }
    cards = [];
    throw new Error("排期过期");
};

await openCards(api,1,null,()=>{});
assert.equal(id("cardReview").textContent,"复习到期卡 · 2");
assert.ok(id("cardEarly").hidden);
label("自测").onclick();
id("cardReveal").onclick();
assert.equal(cls("cardAnswer").hidden,false);
label("返回列表").onclick();
assert.equal(sent.length,0);
id("cardReview").onclick();
assert.equal(cls("cardPrompt").textContent,"A");
assert.equal(cls("cardAnswer").hidden,true);
id("cardReveal").onclick();
await Promise.all([rate("again"), rate("again")]);
assert.equal(sent.length,1);
assert.equal(cls("cardPrompt").textContent,"updated B");
id("cardReveal").onclick();
await rate("easy");
assert.equal(sent[1].ticket,"fresh");
assert.equal(sent[1].learn_ahead,false);
assert.equal(id("cardReview").disabled,true);
assert.equal(id("cardEarly").hidden,false);
await id("cardRefresh").onclick();
id("cardEarly").onclick();
id("cardReveal").onclick();
await rate("good");
assert.equal(sent[2].learn_ahead,true);
assert.equal(sent[2].ticket,"early");
assert.equal(sent[2].revision,"2");
assert.ok(label("Error: 排期过期"));
assert.ok(id("cardEarly").hidden && !id("cardReveal"));
console.log("Verified self-test, capped queue, sibling removal, fresh snapshots, double-click guard and early rating conflict");
