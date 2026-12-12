import {test} from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {extract,serialize,readClipboard} from "../ui/live-clipboard.js";
import {collectRows,prepare,session} from "../ui/live-session.js";

const source=JSON.parse(readFileSync(new URL("fixtures/live.sy",import.meta.url)));
const host=()=>({dataset:{}});
const plain=Data=>({Type:"NodeText",Data});
const row=(value,i)=>({Type:"NodeParagraph",ID:"20261111000000-clip00"+i,Children:value ? [plain(value)] : []});
const setup=(doc=source)=>session(collectRows(doc,{get:host}).map(prepare),{makeHost:host,render(){},changed(){}});
const caret=(start=0,end=start)=>({start,end});
const data=values=>({getData:t=>values[t] ?? ""});

test("copy multiple lines, references, inline formulas and headings without source identities",()=>{
    const rows=setup().rows.slice(0,3);
    const blocks=extract(rows,caret(1,3));
    assert.deepEqual(blocks.map(b=>b.level),[0,0,2]);
    const transfer=serialize(blocks);
    assert.equal(transfer["text/plain"],"段样式\n链接x^2\n第三段");
    assert.match(transfer["text/markdown"],/段\*\*样式\*\*/);
    assert.match(transfer["text/markdown"],/## 第三段$/);
    const native=transfer["text/siyuan"];
    assert.match(native,/data-type="block-ref"/);
    assert.match(native,/data-type="inline-math"/);
    assert.match(native,/data-type="NodeHeading"/);
    for (const item of rows) assert(!native.includes('data-node-id="'+item.id+'"'));
    assert.equal(readClipboard(data(transfer),"auto").data,native);
    delete transfer["text/siyuan"];
    assert.equal(readClipboard(data(transfer),"auto").data,native);
    assert.equal(readClipboard(data(transfer),"plain").plain,transfer["text/plain"]);
    assert.equal(readClipboard(data(transfer),"markdown").data,transfer["text/markdown"]);
});
test("escaping never exports active HTML and malformed input requests only plain text",()=>{
    const text='<img src="https://example.org" onerror="alert()"> & 🌱';
    const transfer=serialize([{level:0,parts:[{style:"em",text}]}]);
    assert(!transfer["text/html"].includes("<img"));
    assert(!transfer["text/siyuan"].includes("<img"));
    assert.equal(transfer["text/plain"],text);
    for (const html of [text,"<svg></svg>","<!--data-siyuan='a'--><p>X</p>"]){
        const request=readClipboard(data({"text/html":html,"text/plain":"fallback"}),"auto");
        assert.equal(request.fallback,true);
    }
});
test("same-size rich replacement shifts no following path and replays as one undo",async()=>{
    const model=setup({Type:"NodeDocument",Children:[row("前甲",1),row("乙后",2),row("保留",3)]});
    const [first,second,third]=model.rows;
    const fragment=[{level:0,parts:[{style:"strong",text:"加粗"}]},{level:0,parts:[{style:"",text:"第二段"}]}];
    model.paste([first,second],caret(1,1),fragment);
    assert.equal(first.nodes.map(n=>n.Data??n.TextMarkTextContent).join(""),"前加粗");
    assert.notEqual(model.rows[1],second);
    assert.equal(model.rows[1].nodes.map(n=>n.Data).join(""),"第二段后");
    assert.deepEqual(third.path,[2]);
    assert(model.replay(true));
    assert.equal(model.rows[1],second);
    assert.equal(first.nodes[0].Data,"前甲");
    assert(model.replay(false));
    await assert.rejects(model.flush(()=>Promise.reject(Error("冲突"))),/冲突/);
    assert(model.dirty);
    await model.flush(({edits,lines})=>{
        assert.equal(edits[0].kind,"join_previous");
        assert.equal(edits.at(-1).kind,"paste_rich");
        return {ids:lines.map(l=>l.id || "new")};
    });
    assert.equal(model.rows[1].id,"new");
});
test("promotion, fresh IDs, protected atoms and selection guards",()=>{
    const m=setup({Type:"NodeDocument",Children:[row("",1),...source.Children]});
    const [blank,intro,refs,heading,nested]=m.rows;
    const fragment=extract([heading],caret(0,3));
    m.paste([blank],caret(),fragment);
    assert.equal(blank.level,2);
    assert.equal(blank.type,"NodeHeading");
    assert(m.replay(true));
    assert.equal(blank.type,"NodeParagraph");
    const before=JSON.stringify(refs.nodes);
    assert.throws(()=>m.paste([refs],caret(0,2),fragment),/受保护/);
    assert.throws(()=>m.textRange([intro,refs],caret(1,1),"x"),/受保护/);
    assert(m.textRange([heading,nested],caret(0,1),"x"));
    assert.equal(nested.nodes[0].Data,"述");
    assert.equal(heading.level,2);
    assert(m.replay(true));
    assert.equal(JSON.stringify(refs.nodes),before);
    assert(!m.dirty);
});
test("typing over a cross-block selection, changing style, then undoing restores all draft rows",()=>{
    const m=setup({Type:"NodeDocument",Children:[row("第一",1),row("第二",2),row("第三",3)]});
    const original=[...m.rows];
    m.styleRange(original,caret(1,1),"em");
    assert.equal(m.rows[1].nodes[0].TextMarkType,"em");
    m.textRange([...m.rows],caret(1,1),"替换");
    assert.equal(m.rows.length,1);
    assert.equal(m.rows[0].nodes.map(n=>n.Data??n.TextMarkTextContent).join(""),"第替换三");
    assert(m.replay(true));assert(m.replay(true));
    assert.deepEqual(m.rows,original);
    assert(!m.dirty);
});

test("async paste cannot overwrite a new selection, draft, composition or note",async()=>{
    const {transfer}=await import("../ui/live-transfer.js");
    const modes={};
    const previous=globalThis.document;
    globalThis.document={addEventListener(){},getElementById:()=>modes};
    try {
        const messages=[],requests=[],applied=[];
        let cursor=0;
        const state={model:{paste:(...args)=>applied.push(args),textRange:(_rows,_sel,text)=>applied.push(text)},
            current:{},generation:0};
        const clip=transfer({reader:{},api:()=>new Promise((resolve,reject)=>requests.push({resolve,reject})),
            notify:m=>messages.push(m),get:()=>state,active:()=>true,
            selection:()=>({rows:[state.current],sel:caret(cursor)})});
        const input=data({"text/html":"<b>安全</b>","text/plain":"安全"});
        const result=[{level:0,parts:[{style:"strong",text:"安全"}]}];
        for (const change of [()=>cursor++,()=>state.generation++,()=>state.composition={},()=>state.current={},()=>clip.cancel()]) {
            const pending=clip.paste(input);
            change();
            requests.shift().resolve(result);
            await pending;
            assert.equal(applied.length,0);
            state.composition=null;
        }
        const earlier=clip.paste(input), later=clip.paste(input);
        requests.pop().resolve(result);
        await later;
        requests.pop().resolve(result);
        await earlier;
        assert.equal(applied.length,1);
        assert.equal(applied[0][2],result);
        const fallback=clip.paste(input);
        requests.shift().reject(Error("格式不支持"));
        await fallback;
        assert.equal(applied[1],"安全");
        assert.match(messages.at(-1),/纯文本/);
        modes.onclick();
        modes.onclick();
        await clip.paste(input);
        assert.equal(applied[2],"安全");
        assert.equal(requests.length,0);
    } finally {globalThis.document=previous;}
});

test("malformed heading levels cannot generate HTML tags",()=>{
    const node={...source.Children[2],HeadingLevel:'1 onmouseover="x"'};
    assert.equal(setup({Type:"NodeDocument",Children:[node]}).rows.length,0);
    assert.throws(()=>serialize([{level:node.HeadingLevel,parts:[]}]));
});
