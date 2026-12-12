import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {matches,slashTrigger} from "../ui/live-slash.js";
import {collectRows,prepare,session} from "../ui/live-session.js";
import {openSlashMenu} from "../ui/live-slash-menu.js";
import {context} from "../ui/live-outline.js";

const pos=start=>({start,end:start});
const doc=()=>JSON.parse(readFileSync(new URL("fixtures/slash.sy",import.meta.url)));
function setup(source=doc()) {
    const host=()=>({dataset:{}});
    const rows=collectRows(source,{get:host}).map(prepare);
    const bound=[],created=[];
    const makeScope=n=>{created.push(n);return host();};
    const model=session(rows,{makeHost:host,makeScope,bindScope:(el,n)=>bound.push(n.ID),render(){},changed(){}});
    return {rows,bound,created,model};
}
test("slash starts only in ordinary plain text, never inside a URL, path, formatted run or selection",()=>{
    const {rows:[row]}=setup();
    for(const v of ["/","／","、"]) assert(slashTrigger(row,pos(0),v));
    assert(!slashTrigger(row,pos(1),"/"));
    assert(!slashTrigger(row,{start:0,end:1},"/"));
    for(const text of ["https:","a","\\","/","项目/进度","abc "]) {
        const r=prepare({nodes:[{Type:"NodeText",Data:text}],created:true});
        assert.equal(slashTrigger(r,pos(text.length),"/"),text.endsWith(" "));
        assert(!slashTrigger(r,pos(text.length),"、"));
    }
    for(const style of ["strong","code"]) {
        const r=prepare({nodes:[{Type:"NodeTextMark",TextMarkType:style,TextMarkTextContent:" "}],created:true});
        assert(!slashTrigger(r,pos(0),"/"));
    }
});
test("match native names, romanization and symbols, hide unsupported wrapper conversions",()=>{
    const {model,rows:[row]}=setup();
    for(const [query,id] of [["代码","code"],["latex","math"],["DMK","code"],["有序","number"],["h2","h2"],
        ["三级","h3"],["####","h4"],["六级标题","h6"],["todo","task"],["hr","divider"],["bq","quote"]])
        assert.equal(matches(row,query)[0].id,id,query);
    assert.equal(matches(row,"nothing here").length,0);
    model.slash(row,pos(0),"task");
    assert.equal(context(row),"item");
    assert.equal(matches(row,"quote").length,0);
    assert.throws(()=>model.slash(row,pos(0),"bullet"));
    model.slash(row,pos(0),"h4");
    assert.equal(matches(row,"h4").length,0);
    assert.equal(matches(row,"段落")[0].id,"paragraph");
});

test("staged insertions track non-text slots across undo/redo, retries, and edits while saving",async()=>{
    const {rows:[first,anchor,quote,,,,nested],model:m,bound,created}=setup();
    const original=first.nodes;
    m.slash(first,pos(0),"h1");
    m.slash(anchor,pos(0),"code",{language:"rust",source:"<未执行>\r\n"});
    m.slash(anchor,pos(0),"math",{source:"x < y"});
    m.slash(nested,pos(0),"divider");
    assert.deepEqual(nested.path,[8,2]);
    assert.deepEqual(anchor.path,[3]);
    assert.equal(first.level,1);
    assert.equal(first.nodes,original);
    assert.equal(created[0].Data,"<未执行>\n");
    for(let i=0;i<4;i++) assert(m.replay(true));
    assert.deepEqual(nested.path,[6,1]);
    assert.deepEqual(anchor.path,[1]);
    assert.equal(first.level,0);
    for(let i=0;i<4;i++) assert(m.replay(false));
    let sent;
    await assert.rejects(m.flush(async req=>{sent=req;throw Error("冲突");}));
    assert(m.dirty);
    assert.deepEqual(sent.edits.map(e=>e.path),[[0],[1],[2],[8,1]]);
    await m.flush(async req=>{
        assert.deepEqual(req,sent);
        assert(!m.replay(true));
        m.slash(quote,pos(0),"quote");
        return {ids:req.lines.map(l=>l.id),inserted:["code-a","math-b","line-c"]};
    });
    assert.deepEqual(bound,["code-a","math-b","line-c"]);
    assert(m.dirty);
    assert.deepEqual(quote.path,[4,1]);
    assert(m.replay(true));
    assert.deepEqual(quote.path,[4]);
    assert(!m.dirty);
});

test("legacy heading marker moves with level, extended markers and unsupported code retain source",()=>{
    const source=doc();
    const marker={Type:"NodeHeadingC8hMarker",Data:"### "};
    source.Children[5].Children.unshift(marker);
    const {rows,model:m}=setup(source);
    const h=rows[5];
    m.slash(h,pos(0),"h1");
    assert.equal(h.nodes[0].Data,"# ");
    m.slash(h,pos(0),"paragraph");
    assert.equal(h.nodes[0].Data,"小结");
    m.replay(true);m.replay(true);
    marker.Properties={future:"safe"};
    assert.throws(()=>m.slash(h,pos(0),"paragraph"));
    assert.throws(()=>m.slash(h,pos(0),"code",{language:"mermaid",source:"foo"}));
    assert.throws(()=>m.slash(h,pos(0),"code",{language:"rust",source:"\x00"}));
    assert.throws(()=>m.slash(h,pos(0),"math",{source:"x".repeat(32769)}));
    assert.throws(()=>m.slash(h,pos(0),"math",{source:""}));
    assert.throws(()=>m.slash(h,pos(0),"h8"));
    assert(!m.dirty);
});

const old=globalThis.document;
test.afterEach(()=>{globalThis.document=old;});
function menu(row,prefix="/",apply=()=>{}) {
    const byId={},closed=[];
    class El {
        children=[];dataset={};value="";events={};
        set id(value){byId[value]=this;this.name=value;}
        get id(){return this.name;}
        append(el){this.children.push(el);}
        replaceChildren(){this.children=[];}
        setAttribute(k,v){this[k]=v;}
        removeAttribute(k){delete this[k];}
        addEventListener(type,fn){this.events[type]=fn;}
        focus(){} select(){} scrollIntoView(){}
        click(){this.onclick();}
        showModal(){this.open=true;}
        close(){this.open=false;}
        remove(){}
    }
    globalThis.document={body:new El(),createElement:()=>new El(),querySelector:()=>null};
    openSlashMenu({row,prefix,apply,resume:done=>closed.push(done)});
    const panel=byId.liveSlashDialog,input=byId.liveSlashFilter;
    const press=(key,extra={})=>panel.onkeydown({target:input,key,preventDefault(){},...extra});
    return {el:name=>byId["liveSlash"+name],closed,press,panel,input,filter:q=>{input.value=q;input.oninput();}};
}

test("combobox ignores composition, wraps arrow keys and applies exactly once",()=>{
    const {rows:[row]}=setup();
    const sent=[];
    const {press,filter,panel,input,el,closed}=menu(row,"/",id=>sent.push(id));
    panel.events.compositionstart();
    filter("标题");press("Enter");
    assert(panel.open);
    panel.events.compositionend({target:input});
    press("Enter",{isComposing:true});
    press("Enter",{keyCode:229});
    assert(panel.open);
    press("ArrowUp");
    assert.equal(el("Choice5")["aria-selected"],"true");
    press("ArrowDown");press("ArrowDown");press("Enter");press("Enter");
    assert.deepEqual(sent,["h2"]);
    assert.deepEqual(closed,[true]);
});

test("escape retains literal text, backspace cancels, code source survives validation and back",()=>{
    const {rows:[row]}=setup();
    const values=[];
    const first=menu(row,"／",(_,v)=>values.push(v.text));
    first.filter("home/user");first.press("Escape");
    assert.deepEqual(values,["／home/user"]);
    const clear=menu(row);clear.press("Backspace");
    assert.deepEqual(clear.closed,[false]);
    const {el,press,filter,panel,closed}=menu(row,"",(_,v)=>{if(!v.source)throw Error("请填写");});
    filter("code");press("Enter");
    el("Apply").click();
    assert(panel.open);
    assert.equal(el("Error").textContent,"请填写");
    el("Source").value="let a = 1;";
    press("Escape");
    press("Enter");
    assert.equal(el("Source").value,"let a = 1;");
    press("Enter",{ctrlKey:true,target:el("Source")});
    assert.deepEqual(closed,[true]);
});

test("discarding unsaved code through cancel or a different command needs confirmation",()=>{
    const {rows:[row]}=setup();
    const sent=[];
    const {el,press,filter,panel,closed}=menu(row,"/",action=>sent.push(action));
    filter("code");press("Enter");
    el("Source").value="draft";
    el("Cancel").click();
    assert(panel.open && !el("Warning").hidden);
    press("Escape");
    filter("h3");press("Enter");
    assert.deepEqual(sent,[]);
    assert(panel.open);
    el("Discard").checked=true;
    press("Enter");
    assert.deepEqual(sent,["h3"]);
    assert.deepEqual(closed,[true]);
});
