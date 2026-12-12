import {test} from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {continuous} from "../ui/live-continuity.js";
import {extract,serialize} from "../ui/live-clipboard.js";
import {setup} from "./cross_trace.mjs";

const fixture=()=>JSON.parse(readFileSync(new URL("fixtures/nested.sy",import.meta.url)));
const range=(start=0,end=1)=>({start,end});
const values=m=>m.rows.map(row=>row.runs.map(p=>p.value ?? "?").join(""));

test("nested clipboard formats keep row order, Markdown markers and no copied identities",()=>{
    const group=setup().rows.slice(0,8);
    assert(continuous(group));
    const data=serialize(extract(group,range(1,2)),group);
    assert.equal(data["text/plain"],"🌱乙\n接续\n内层条目\n下一项\n前段\n中段\n甲&乙\n结尾");
    assert.match(data["text/markdown"],/^- \[x\] 🌱乙\n\n  接续\n\n  1\. 内层条目\n\n- \[ \] 下一项\n\n> 前段\n\n> 中段/);
    for (const row of group) assert(!data["text/siyuan"].includes(row.id));
});
test("distributed replacement and cut preserve IDs, empty slots and one undo frame",async()=>{
    let focus;
    const m=setup(undefined,(_a,_b,p)=>{focus=p;});
    const initial=values(m), group=m.rows.slice(1,6), paths=structuredClone(group.map(r=>r.path));
    m.textRange(group,range(1,1),"中\r\n🌱");
    assert.deepEqual(values(m).slice(1,6),["接中","🌱","","","段"]);
    assert.equal(focus.row,group[1]);
    assert.equal(focus.offset,2);
    assert(m.replay(true));
    assert.deepEqual(values(m),initial);
    m.textRange(group,range(1,1),"");
    assert.deepEqual(values(m).slice(1,6),["接","","","","段"]);
    assert(m.replay(true) && m.replay(false));
    assert.deepEqual(group.map(r=>r.path),paths);
    let batch;
    await assert.rejects(m.flush(req=>{batch=req;throw Error("conflict");}),/conflict/);
    assert(m.dirty);
    await m.flush(req=>{
        assert.deepEqual(req,batch);
        assert(req.edits.every(e=>e.kind==="text"));
        assert.deepEqual(req.lines.map(l=>l.id),group.map(r=>r.id));
        assert.deepEqual(req.lines.map(l=>l.scope.length),paths.map(path=>path.length-1));
        assert.equal(req.lines[1].scope[3][2],1);
        return {ids:group.map(r=>r.id)};
    });
    assert(!m.dirty);
});
test("partial mixed styles apply uniformly, levels convert and paste never promotes a row",()=>{
    const m=setup(), group=m.rows.slice(5,8);
    m.styleRange(group,range(1,1),"em");
    assert.deepEqual(group.map(r=>r.runs.map(p=>p.styles.join())),[["","em"],["em"],["em",""]]);
    m.styleRange(group,range(1,1),"em");
    assert(group.every(r=>r.runs.every(p=>!p.styles.length)));
    assert(m.replay(true) && m.replay(true));
    m.levelRange(group,range(1,0),4);
    assert.deepEqual(group.map(r=>r.level),[4,4,0]);
    assert(m.replay(true));
    m.paste(group,range(1,1),[{level:5,parts:[{style:"strong",text:"壹"}]},{level:0,parts:[]}]);
    assert.deepEqual(group.map(r=>r.level),[0,2,0]);
    assert.deepEqual(values(m).slice(5,8),["中壹","","尾"]);
});
test("selection barriers, extra lines and protected spans leave the entire draft intact",()=>{
    for (const alter of [
        doc=>doc.Children[1].ID=doc.Children[0].ID,
        doc=>doc.Children[1].Children[0].Children=[{Type:"NodeText",Data:"不能跳过"}],
        doc=>doc.Children.splice(1,0,{Type:"NodeTable"}),
        doc=>doc.Children[1].Children.splice(1,0,{Type:"NodeThematicBreak"}),
        doc=>doc.Children[0].Children[1].Properties.fold="1",
        doc=>doc.Children[2].Children[1].Data="other",
        doc=>doc.Children[0].Children[1].Children[0].Type="NodeMystery",
        doc=>doc.Children[1].Children[1].Children[0].Custom="keep",
        doc=>doc.Children[1].Children[1].Children.push({Type:"NodeKramdownSpanIAL",Data:"{: kept}"})
    ]) {
        const doc=fixture();
        alter(doc);
        const m=setup(doc), before=values(m), group=m.rows.slice(0,-1);
        assert.throws(()=>m.textRange(group,range(0,2),"替换"));
        assert.throws(()=>m.styleRange(group,range(0,2),"em"));
        assert.deepEqual(values(m),before);
        assert(!m.dirty);
    }
    const m=setup();
    assert.throws(()=>m.textRange(m.rows.slice(0,3),range(),"一\n二\n三\n四"),/行数/);
    assert.throws(()=>m.styleRange(m.rows,range(),"s"),/受保护/);
    assert.throws(()=>m.textRange(m.rows.slice(0,3),range(2,1),"x"),/拆开字符/);
    assert.throws(()=>continuous([m.rows[0],m.rows[3]]));
    assert(!m.dirty);
});
test("generated wrappers remain traversable during undo, redo and pending IPC",async()=>{
    const m=setup(), first=m.rows[0], last=m.rows.at(-1);
    m.structure(last,range(0,0),"quote");
    assert(continuous(m.rows));
    assert(m.replay(true) && continuous(m.rows) && m.replay(false));
    let accept;
    const pending=m.flush(req=>new Promise(resolve=>{accept=()=>resolve({ids:req.lines.map(l=>l.id),
        parents:[["new-quote"]]});}));
    m.textRange(m.rows,range(0,0),"初");
    accept();
    await pending;
    await m.flush(({lines})=>{
        assert.equal(lines.at(-1).scope[0][1],"new-quote");
        assert.equal(lines[0].id,first.id);
        return {ids:lines.map(l=>l.id)};
    });
});
