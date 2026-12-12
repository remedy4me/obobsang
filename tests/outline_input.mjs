import {test} from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {collectRows,prepare,session} from "../ui/live-session.js";
import {ancestry,context} from "../ui/live-outline.js";

const source=()=>JSON.parse(readFileSync(new URL("fixtures/outline.sy",import.meta.url)));
const pos=start=>({start,end:start});
class Host {
    dataset={};
    children=[];
    constructor(kind){this.kind=kind;}
    get nextSibling(){return this.parentNode?.children[this.parentNode.children.indexOf(this)+1]??null;}
    remove(){
        const p=this.parentNode;
        if (p) p.children.splice(p.children.indexOf(this),1);
        this.parentNode=null;
    }
    insertBefore(el,anchor){
        assert.notEqual(el,this);
        if (anchor) assert.equal(anchor.parentNode,this);
        el.remove();
        this.children.splice(anchor ? this.children.indexOf(anchor) : this.children.length,0,el);
        el.parentNode=this;
    }
}
function setup(doc=source()){
    const hosts=new WeakMap();
    function build(n) {
        const el=new Host(n.Type);
        hosts.set(n,el);
        for(const c of n.Children??[]) el.insertBefore(build(c),null);
        return el;
    }
    const root=build(doc);
    const rows=collectRows(doc,hosts).map(prepare);
    const bound=[];
    const model=session(rows,{makeHost:()=>new Host("NodeParagraph"),makeScope:n=>new Host(n.Type),
        render(){},changed(){},bindScope:(el,n)=>bound.push([el,n.ID])});
    function check(){
        for(const row of rows) {
            let p=row.host.parentNode;
            for (const s of ancestry(row).reverse()) {
                assert.equal(p===s.host,true,"DOM parent at "+row.path);
                p=p.parentNode;
            }
            assert.equal(p===root,true,"attached to root at "+row.path);
        }
    }
    return {model,rows,check,bound};
}

test("nesting, middle outdent and Enter preserve order, children and rich text across undo",async()=>{
    const {model:m,rows,check}=setup(), original=rows.map(r=>r.path);
    const [first,second,third]=rows;
    assert.throws(()=>m.structure(first,pos(0),"indent"),/首项/);
    m.structure(second,pos(1),"indent");
    m.structure(third,pos(0),"indent");
    assert.deepEqual(third.path,[0,0,1,1,0]);
    check();
    m.structure(second,pos(0),"outdent");
    assert.deepEqual(second.path,[0,1,0]);
    assert.deepEqual(third.path,[0,1,1,0,0]);
    check();
    m.structure(second,pos(4),"enter");
    const next=rows[2];
    assert.equal(next.nodes[0].TextMarkType,"strong");
    assert.equal(next.nodes[0].TextMarkTextContent,"段");
    assert.deepEqual(third.path,[0,2,1,0,0]);
    m.type(next,pos(0),"续写");
    check();
    for(let i=0;i<5;i++){assert(m.replay(true));check();}
    assert.deepEqual(rows.map(r=>r.path),original);
    assert.equal(second.nodes[0].TextMarkTextContent,"中文🌱段");
    for(let i=0;i<5;i++){assert(m.replay(false));check();}
    assert.equal(next.nodes[0].TextMarkTextContent,"续写段");
    await assert.rejects(m.flush(()=>Promise.reject(Error("conflict"))));
    assert(m.dirty);
    await m.flush(({lines})=>{
        const tail=lines.find(l=>String(l.path)==="0,2,0");
        assert.equal(tail.scope[1][0],"NodeListItem");
        assert.equal(tail.scope[1][2],1);
        return {ids:lines.map(l=>l.id??"fresh")};
    });
    assert.equal(next.id,"fresh");
});
test("a task split during save binds saved container IDs to the correct pending item",async()=>{
    const {model:m,rows,check,bound}=setup();
    const done=rows[3];
    m.structure(done,pos(2),"enter");
    const next=rows[4];
    assert.deepEqual(next.path,[1,1,1]);
    let accept;
    const pending=m.flush(({lines})=>new Promise(resolve=>{accept=()=>resolve({
        ids:lines.map(l=>l.id??"fresh"),
        parents:lines.map(l=>l.scope.map(([,id])=>id??"item-id"))
    });}));
    m.type(next,pos(0),"下一项");
    m.structure(next,pos(0),"indent");
    check();
    accept();await pending;
    assert(m.dirty);
    assert.equal(bound[0][1],"item-id");
    assert.equal(bound[0][0]===next.host.parentNode,true);
    await m.flush(({lines})=>{
        assert.equal(lines[0].scope.at(-1)[1],"item-id");
        assert.equal(lines[0].id,"fresh");
        assert.deepEqual(lines[0].path,[1,0,2,0,1]);
        return {ids:["fresh"]};
    });
});
test("empty tail leaves task list and quote, saving original paragraph IDs",()=>{
    const {model:m,rows,check}=setup();
    const todo=rows[4],quote=rows[6];
    m.structure(todo,pos(2),"enter");
    const blank=rows[5];
    m.structure(blank,pos(0),"enter");
    m.structure(quote,pos(0),"enter");
    check();
    assert.deepEqual(blank.path,[2]);
    assert.deepEqual(quote.path,[4]);
    assert.equal(context(quote),"plain");
    assert(m.replay(true));
    assert(m.replay(true));
    assert.equal(context(quote),"quote");
    assert.equal(context(blank),"item");
    check();
});
test("Markdown shortcuts only fire on the complete plain prefix",()=>{
    for(const [prefix,kind] of [["*","item"],["+","item"],["1.","item"],[">","quote"],["[x]","item"]]) {
        const {rows,model:m,check}=setup();
        const blank=rows[7];
        m.type(blank,pos(0),prefix);
        assert(!m.structure(blank,pos(0),"shortcut"));
        assert(m.structure(blank,pos(prefix.length),"shortcut"));
        assert.equal(context(blank),kind);check();
        if(prefix==="[x]") assert.equal(ancestry(blank).at(-1).raw.ListData.Checked,true);
        assert(m.replay(true));
        assert.equal(context(blank),"plain");check();
    }
    const {rows,model:m,check}=setup();
    const blank=rows[7];
    for (const prefix of ["-","[ ]"]) {
        m.type(blank,pos(0),prefix);
        assert(m.structure(blank,pos(prefix.length),"shortcut"));
    }
    check();
    assert.deepEqual(blank.path,[3,0,1]);
    assert.equal(ancestry(blank).at(-1).raw.ListData.Checked,false);
    assert(m.replay(true));check();
    assert.deepEqual(blank.path,[3,0,0]);
});
test("protected exit and mismatched types do not produce drafts",()=>{
    const doc=source();
    doc.Children[1].Children[1].Properties.bookmark="keep";
    const {rows,model:m,check}=setup(doc);
    assert.throws(()=>m.structure(rows[4],pos(0),"outdent"),/独立属性/);
    assert.throws(()=>m.structure(rows[1],pos(0),"outdent"),/独立属性/);
    assert(!m.dirty);check();
});

test("an empty middle item splits the list and an empty quote splits the quote",async()=>{
    const doc=source();
    const middle=doc.Children[0].Children[1];
    delete middle.Properties["custom-safe"];
    middle.Children[0].Children=[];
    const quote=doc.Children[2];
    quote.Children.push({...quote.Children[1],ID:"20261224000040-line040"});
    const {rows,model:m,check}=setup(doc);
    const second=rows[1],third=rows[2],quoteBlank=rows[6],after=rows[7];
    m.structure(second,pos(0),"enter");
    assert.deepEqual(second.path,[1]);
    assert.deepEqual(third.path,[2,0,0]);
    m.structure(quoteBlank,pos(0),"enter");
    assert.deepEqual(quoteBlank.path,[5]);
    assert.deepEqual(after.path,[6,1]);
    check();
    assert(m.replay(true)); assert(m.replay(true)); check();
    assert.deepEqual(quoteBlank.path,[2,2]);
    assert(m.replay(false)); assert(m.replay(false)); check();
    await m.flush(({lines})=>{
        assert(lines.some(l=>String(l.path)==="2,0,0"));
        assert(lines.some(l=>String(l.path)==="6,1"));
        return {ids:lines.map(l=>l.id)};
    });
});

test("normal paragraph edits and structural undo keep the same hierarchy",()=>{
    const {rows,model:m}=setup(), blank=rows[7];
    m.structure(blank,pos(0),"number");
    m.type(blank,pos(0),"第一\n同项段落",true);
    const next=rows[8];
    m.structure(next,pos(1),"enter");
    assert.deepEqual(rows[9].path,[3,1,0]);
    assert.equal(rows[9].nodes[0].Data,"项段落");
    for(let i=0;i<3;i++) assert(m.replay(true));
    assert.deepEqual(blank.path,[3]);
    for(let i=0;i<3;i++) assert(m.replay(false));
    assert.deepEqual(rows[9].path,[3,1,0]);
});
