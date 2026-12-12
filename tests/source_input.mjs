import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {collectRows,prepare,session} from "../ui/live-session.js";
import {objectValue} from "../ui/live-object.js";
import {indent,newline,sourceError} from "../ui/live-source-model.js";

const fixture=()=>JSON.parse(readFileSync(new URL("fixtures/source.sy",import.meta.url)));
function setup(doc=fixture()) {
    const host=()=>({dataset:{}});
    const frames=[],rows=collectRows(doc,{get:host}).map(prepare);
    const m=session(rows,{makeHost:host,makeScope:host,changed(){},render:(from,to,point)=>frames.push(point)});
    return {m,rows,frames};
}
const pos=start=>({start,end:start});
const data=row=>row.nodes[0].Data;
const write=(m,row,text,lang="")=>m.source(row,pos(0),text,lang,pos(text.length));
const accept=({lines})=>({ids:lines.map(l=>l.id)});

test("unindent preserves UTF-16 ranges and ignores a trailing column-zero line",()=>{
    const original="🌱\n中文\n下一行";
    const added=indent(original,0,6,false,"  ");
    assert.deepEqual(added,{text:"  🌱\n  中文\n下一行",start:0,end:10});
    assert.deepEqual(indent(added.text,added.start,added.end,true,"  "),{text:original,start:0,end:6});
    assert.deepEqual(indent("abc",1,1,false,"    "),{text:"a   bc",start:4,end:4});
    assert.deepEqual(indent("\na",0,0,false,"\t"),{text:"\t\na",start:1,end:1});
    assert.deepEqual(indent("\t a",1,1,true,"  "),{text:" a",start:0,end:0});
    assert.deepEqual(indent("  a",1,1,true,"    "),{text:"a",start:0,end:0});
    assert.deepEqual(newline("  if {\n}",6,6,"  "),{text:"  if {\n    \n}",start:11,end:11});
    assert.deepEqual(newline("  x {",5,5,null),{text:"  x {\n  ",start:8,end:8});
});

test("source-only documents preserve nested paths, selection direction, retries and projections",async()=>{
    const doc=fixture();
    doc.Children.pop();
    const {rows:[code,math],m,frames}=setup(doc);
    assert.equal(code.source,"code");assert.equal(code.nodes[0].language,"js");
    assert.equal(math.source,"math");assert.deepEqual(math.path,[1,1]);
    const sel={start:1,bias:{end:3,direction:"backward"}};
    m.source(code,sel,"a","rust",pos(1));
    write(m,code,"ab","rust");
    assert(m.replay(true));
    assert.equal(frames.at(-1).offset,1);
    assert.deepEqual(frames.at(-1).bias,sel.bias);
    assert.equal(code.nodes[0].language,"js");
    assert(m.replay(false));
    assert.equal(data(code),"ab");
    write(m,math,"\\sqrt{x}");
    let failed;
    await assert.rejects(m.flush(req=>{failed=req;throw Error("版本冲突");}));
    assert.equal(m.busy,false);
    assert(m.dirty);
    assert.equal(failed.edits.length,2);
    assert.equal(failed.edits[0].block,code.id);
    assert.deepEqual(failed.lines[1].source,{kind:"math",text:"\\sqrt{x}"});
    await m.flush(req=>{assert.deepEqual(req,failed);return accept(req);});
    assert(!m.dirty);
});

test("new slash sources bind the returned ID even with edits during IPC",async()=>{
    const {rows,m}=setup();
    const body=rows.at(-1);
    m.slash(body,pos(0),"code",{source:"old",language:"js"});
    const code=rows[2];
    assert.equal(data(code),"old");
    assert.deepEqual(body.path,[3]);
    write(m,code,"new","rust");
    const key="20261228000007-src0007";
    await m.flush(({edits,lines})=>{
        assert.deepEqual(edits.map(e=>e.kind),["slash","source_block"]);
        assert.equal(edits[1].block,null);
        assert.equal(lines[0].source.text,"new");
        write(m,code,"future","python");
        return {ids:[key,body.id],inserted:[key]};
    });
    assert.equal(code.id,key);
    assert.equal(data(code),"future");
    await m.flush(req=>{
        assert.equal(req.edits[0].block,key);
        assert.equal(req.lines[0].source.language,"python");
        return accept(req);
    });
    assert(!m.dirty);
});

test("invalid draft never sends and can be repaired in place",async()=>{
    const {rows:[code,math,body],m}=setup();
    assert.throws(()=>m.type(code,pos(1),"abc"));
    assert.throws(()=>m.combine(code,body));
    assert.throws(()=>m.styleRange([code,math],{start:0,end:2},"strong"));
    const reject=()=>m.flush(()=>assert.fail("invalid payload"));
    write(m,math,"");
    await assert.rejects(reject(),/公式不能为空/);
    assert(m.dirty && !m.busy);
    write(m,math,"z");
    write(m,code,"code","mermaid");
    await assert.rejects(reject(),/普通代码语言/);
    write(m,code,"code","python");
    await m.flush(req=>{assert.equal(req.edits.length,2);return accept(req);});
    assert(!m.dirty);
    assert(sourceError("code","🌱".repeat(65537)));
    assert(sourceError("math","x".repeat(32769)));
});

test("unsupported layouts are skipped and inline formula editing keeps neighbours",()=>{
    for(const alter of [n=>n.Children.pop(),n=>n.CodeBlockInfo="Yw==",n=>n.CodeBlockFenceLen=2,
        n=>n.Children[1].CodeBlockInfo=btoa("graphviz"),n=>n.Children[2].Children=[{}]]) {
        const root=fixture();
        alter(root.Children[0]);
        assert.equal(setup(root).rows[0].source,"math");
    }
    const {rows,m}=setup(),body=rows.at(-1),original=body.nodes;
    const value={kind:"formula",text:"a < b"};
    m.object(body,pos(0),value);
    const part=body.runs.find(p=>p.atomic);
    assert.deepEqual(objectValue(part),value);
    assert.throws(()=>m.object(body,pos(0),{kind:"formula",text:"a\nb"},part));
    m.object(body,pos(0),{kind:"formula",text:"x^2"},part);
    assert.equal(body.nodes[0].TextMarkInlineMathContent,"x^2");
    assert.deepEqual(body.nodes.slice(1),original);
    assert(!objectValue({...part,node:{...part.node,Properties:{keep:true}}}));
    m.replay(true);m.replay(true);
    assert.deepEqual(body.nodes,original);
});

test("textarea composition, selection and stale preview cleanup",async()=>{
    const {sourceEditor}=await import("../ui/live-source.js");
    const old={document:globalThis.document,Option:globalThis.Option};
    const elements=new Map(),renders=[];
    class Element {
        dataset={};handlers={};children=[];value="";
        selectionStart=0;selectionEnd=0;selectionDirection="none";
        classList={add(){},contains(){return false;}};
        set id(name){elements.set(name,this);}
        setAttribute(k,v){this[k]=v;}
        append(el){this.children.push(el);}
        replaceWith() {}
        replaceChildren(...els){this.children=els;}
        addEventListener(type,fn){this.handlers[type]=fn;}
        focus(){document.activeElement=this;}
        scrollIntoView() {}
        setSelectionRange(a,b,d){this.selectionStart=a;this.selectionEnd=b;this.selectionDirection=d;}
        key(key,extra={}){this.onkeydown({key,preventDefault(){},stopPropagation(){},...extra});}
    }
    globalThis.document={createElement:()=>new Element()};
    globalThis.Option=Element;
    try {
        const {rows:[code]}=setup();
        code.host=new Element();
        let committed=0;
        const ui=sourceEditor({render:n=>{renders.push(n);return new Element();},bind(){},reschedule(){},
            change:(row,prev,text,language,after)=>{
                committed++;
                row.nodes[0]={Type:"NodeText",Data:text,language};
                ui.activate(row,after.start,after.bias);
            }});
        ui.activate(code,0);
        const text=elements.get("liveSourceText");
        assert.equal(document.activeElement,text);
        text.handlers.compositionstart();
        text.value="候选";
        text.oninput({isComposing:true});
        text.key("Tab");
        assert.equal(text.value,"候选");
        assert.equal(committed,0);
        assert(ui.composing);
        text.handlers.compositionend();
        assert.equal(committed,1);
        assert(!ui.composing);
        text.setSelectionRange(0,2,"backward");
        text.key("Tab");
        assert.equal(text.value,"    候选");
        assert.equal(text.selectionDirection,"backward");
        text.key("Tab",{shiftKey:true});
        assert.equal(text.value,"候选");
        ui.leave();
        await new Promise(r=>setTimeout(r,200));
        assert.equal(renders.length,1);
        assert.equal(renders[0].Data,"候选");
    } finally { Object.assign(globalThis,old); }
});
