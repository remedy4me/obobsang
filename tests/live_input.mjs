// Node 22+ runs the same modules shipped to the WebView, without a DOM.
import assert from "node:assert/strict";
import {test} from "node:test";
import {readFileSync} from "node:fs";
import {collectRows, prepare, session} from "../ui/live-session.js";
import {step} from "../ui/live-dom.js";
import {format, replace, split, runs} from "../ui/live-model.js";

const text = Data => ({Type:"NodeText",Data});
const mark = (TextMarkType,TextMarkTextContent) => ({Type:"NodeTextMark",TextMarkType,TextMarkTextContent});
const host = () => ({dataset:{}});
const cursor = (start,end=start,bias) => ({start,end,bias});
function setup() {
    const doc = JSON.parse(readFileSync(new URL("fixtures/live.sy",import.meta.url)));
    const rows = collectRows(doc,{get:host}).map(prepare);
    return session(rows,{makeHost:host,render(){},changed(){}});
}
test("typing during a delayed save preserves new text, coalesces and recovers after rejection", async () => {
    const m = setup(), row=m.rows[0];
    m.type(row,cursor(0),"a");
    m.type(row,cursor(1),"b");
    let accept;
    const writing = m.flush(({edits,lines}) => {
        assert.equal(edits.length,1);
        assert.equal(lines[0].parts[0][2],"ab首段");
        return new Promise(ok=>accept=ok);
    });
    assert.equal(m.replay(true),false);
    m.type(row,cursor(2),"甲");
    m.type(row,cursor(3),"乙");
    accept({ids:[row.id]});
    await writing;
    assert(m.dirty);
    let request;
    await assert.rejects(m.flush(batch => {request=batch;throw Error("conflict");}), /conflict/);
    assert(m.dirty && !m.busy);
    assert.equal(request.edits.length,1);
    assert.equal(request.edits[0].text,"ab甲乙首段");
    await m.flush(batch=>{assert.deepEqual(batch,request);return {ids:[row.id]};});
    assert(!m.dirty);
});
test("multiline paste, local undo and redo shift nested paths without changing a list item", async () => {
    const m = setup(), row=m.rows[0], nested=m.rows.at(-1);
    const original=[...nested.path];
    m.type(row,cursor(1),"<a>中\r\n\n末",true);
    assert.deepEqual(nested.path,[original[0]+2,...original.slice(1)]);
    assert.equal(m.rows[0].nodes[0].Data,"首<a>中");
    assert.equal(m.rows[1].nodes.length,0);
    assert.equal(m.rows[2].nodes[0].Data,"末段");
    assert(m.replay(true));
    assert.deepEqual(nested.path,original);
    assert.equal(row.nodes[0].Data,"首段");
    assert(m.replay(false));
    m.combine(m.rows[1],m.rows[2]);
    assert.equal(m.rows[1].nodes[0].Data,"末段");
    assert.throws(()=>m.combine(m.rows.at(-2),nested));
    await m.flush(({edits,lines})=>{
        assert.equal(edits.filter(e=>e.kind==="split_block").length,2);
        assert.equal(lines.length,2);
        return {ids:[row.id,"generated"]};
    });
    assert.equal(m.rows[1].host.dataset.block,"generated");
});
test("protected tokens never become editable and gaps use structural insertion", () => {
    const atom = mark("block-ref","链接"), second=mark("inline-math","x");
    const nodes = [atom,second];
    const row = {nodes,path:[1],runs:runs(nodes)};
    for(const pos of [0,1,2]){
        const r=replace(row,cursor(pos),"👩‍💻");
        assert.deepEqual(r.edits,[{kind:"insert_inline",parent:[1],index:pos,text:"👩‍💻"}]);
        assert.deepEqual(r.nodes.filter(n=>n.Type==="NodeTextMark"),nodes);
    }
    assert.throws(()=>replace(row,cursor(0,2),"no"));
    assert.throws(()=>format(row,cursor(0,2),"strong"));
    assert.throws(()=>split(row,cursor(0,2)));
    const current=prepare({nodes:[text("a👩‍💻e\u0301")]});
    assert.equal(step(current,1,true),6);
    assert.equal(step(current,8,false),6);
    assert.equal(step(current,6,false),1);
});
test("rich selection toggles styles and retains paired attributes", () => {
    const ial={Type:"NodeKramdownSpanIAL",Data:'{: memo="keep"}'};
    const nodes = [text("ab"),{...mark("em","🌱c"),Properties:{memo:"keep"}},ial];
    const row = {nodes,path:[1],runs:runs(nodes)};
    const r=format(row,cursor(1,4),"strong");
    assert.deepEqual(r.nodes,[text("a"),mark("strong","b"),
        {...mark("em strong","🌱"),Properties:{memo:"keep"}},ial,
        {...mark("em","c"),Properties:{memo:"keep"}},ial]);
    assert.deepEqual(split(row,cursor(4)).right,[{...mark("em","c"),Properties:{memo:"keep"}},ial]);
    assert.equal(replace(row,cursor(1,4),"#").nodes[1].TextMarkTextContent,"c");
});
test("caret formatting applies to a whole IME candidate without changing adjacent text", async () => {
    const m=setup(),row=m.rows[0];
    m.type(row,cursor(1),"中文🌱",false,["em","strong"]);
    assert.deepEqual(row.nodes.slice(0,3),[text("首"),mark("em strong","中文🌱"),text("段")]);
    m.type(row,cursor(5,5,1),"后",false,["em","strong"]);
    assert.deepEqual(row.nodes.slice(0,4),[text("首"),mark("em strong","中文🌱"),text("后"),text("段")]);
    await m.flush(({edits})=>{
        assert.deepEqual(edits.map(e=>e.kind),["text","format_range","format_range","text","format_range","format_range"]);
        return {ids:[row.id]};
    });
});
test("repeated Enter and typing into blank split blocks remain ordered across flushes", async () => {
    const m=setup();
    const row = m.rows[0];
    assert.equal(m.type(row,cursor(0,1),"首"),false);
    m.type(row,cursor(0),"\n",true);
    m.type(m.rows[1],cursor(0),"\n",true);
    m.type(m.rows[1],cursor(0),"中间");
    m.type(m.rows[2],cursor(0),"末");
    const seen=[];
    await m.flush(({lines,edits})=>{
        seen.push(...edits);
        assert.deepEqual(lines.map(line=>line.path),[[0],[1],[2]]);
        assert.equal(lines[1].parts[0][2],"中间");
        return {ids:[row.id,"new1","new2"]};
    });
    assert.deepEqual(seen.map(e=>e.path),[[0,0],[1,0],[1],[2,0]]);
    m.type(m.rows[1],cursor(2),"正文");
    await m.flush(({lines})=>{
        assert.equal(lines[0].id,"new1");
        assert.equal(lines[0].parts[0][2],"中间正文");
        return {ids:["new1"]};
    });
});
