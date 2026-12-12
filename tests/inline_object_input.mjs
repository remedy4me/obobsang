import test from "node:test";
import assert from "node:assert/strict";
import {collectRows,prepare,session} from "../ui/live-session.js";
import {objectValue,selectedText,trigger,validTag} from "../ui/live-object.js";
import {suggestions} from "../ui/live-picker.js";

const plain=Data=>({Type:"NodeText",Data});
const mark=(style,text)=>({Type:"NodeTextMark",TextMarkType:style,TextMarkTextContent:text});
const pos=start=>({start,end:start});
const tag={kind:"tag",text:"项目/进度"};
const link={kind:"link",text:"地址",title:"A & B",href:"https://example.org/?q=a&b=c"};
const ref={kind:"reference",target:"20261226000003-obj0003",text:"标题",subtype:"d"};
function setup(...nodes) {
    const doc={Type:"NodeDocument",Children:[{Type:"NodeParagraph",ID:"20261226000001-obj0001",Children:nodes}]};
    const host=()=>({dataset:{}});
    const [row]=collectRows(doc,{get:host}).map(prepare);
    const model=session([row],{makeHost:host,render(){},changed(){}});
    return {row,model,token:()=>row.runs.find(p=>p.atomic)};
}

test("committed shortcut text only, fullwidth brackets, nested tags and escapes",()=>{
    for(const pair of ["((","（（","[[","【【"]) {
        const {row}=setup(plain("🌱"+pair));
        assert.deepEqual(trigger(row,pos(4),pair),{kind:"reference",sel:{start:2,end:4,bias:0}});
        assert.equal(trigger(row,pos(4),""),undefined);
        assert.equal(trigger(setup(plain("\\"+pair)).row,pos(3),pair),undefined);
    }
    for(const raw of ["#标签#","🌱#项目/进度#"]) {
        const {row}=setup(plain(raw));
        assert.equal(trigger(row,pos(raw.length),"#").kind,"tag");
        assert.equal(trigger(setup(mark("code",raw)).row,pos(raw.length),"#"),undefined);
    }
    for(const raw of ["项目//组","",",","#"," a","a/ b","a\n","个".repeat(342)])
        assert.equal(validTag(raw),false);
});

test("object draft replaces selected plain text, retries conflict and preserves retry payload",async()=>{
    const {model,row,token}=setup(plain("前🌱后"));
    const sel={start:1,end:3};
    assert.equal(selectedText(row,sel),"🌱");
    model.object(row,sel,link);
    assert.deepEqual(objectValue(token()),link);
    model.replay(true);
    assert.deepEqual(row.nodes,[plain("前🌱后")]);
    model.replay(false);
    const previous=token();
    model.object(row,pos(1),{...link,text:"网站"},previous);
    assert.throws(()=>model.object(row,pos(1),link,previous));
    let sent;
    await assert.rejects(model.flush(async req=>{sent=req;throw Error("版本冲突");}),/版本冲突/);
    assert.ok(model.dirty && !model.busy);
    await model.flush(req=>{
        assert.deepEqual(req,sent);
        assert.equal(req.edits.at(-1).patch.old,"a");
        return {ids:[row.id]};
    });
    assert.ok(!model.dirty);
    model.object(row,pos(1),{kind:"text",text:"网站"},token());
    assert.deepEqual(row.nodes.map(n=>n.Data),["前","网站","后"]);
    model.replay(true);
    model.object(row,pos(1),{kind:"remove"},token());
    assert.deepEqual(row.nodes.map(n=>n.Data),["前","后"]);
});

test("keep adjacent static and dynamic references independent on native writeback",()=>{
    const {model,row}=setup(plain("前后"));
    model.object(row,pos(1),ref);
    model.object(row,pos(2),{...ref,subtype:"s",text:"自定义"});
    assert.deepEqual(row.nodes.map(n=>n.Data??n.TextMarkBlockRefSubtype),["前","d"," ","s","后"]);
    model.object(row,pos(4),tag);
    assert.equal(row.hasTags,true);
    model.replay(true);
    assert.equal(row.hasTags,false);
});

test("refuse protected atoms, attributes and unsafe destinations",()=>{
    for(const nodes of [[mark("strong tag","标签")],[{...mark("tag","标签"),Properties:{x:1}}],
        [mark("tag","标签"),{Type:"NodeKramdownSpanIAL",Data:"{: x=1}"}]]) {
        const {row,token,model}=setup(...nodes);
        assert.equal(objectValue(token()),undefined);
        assert.throws(()=>model.object(row,pos(0),tag,token()));
        assert.throws(()=>model.object(row,{start:0,end:1},tag));
        assert.ok(!model.dirty);
    }
    const {row,model}=setup(mark("strong","内容"));
    assert.throws(()=>model.object(row,{start:0,end:1},link));
    for (const href of ["javascript:void(0)","https://u:p@a","file:///etc/hosts","siyuan://blocks/bad"])
        assert.throws(()=>model.object(row,pos(1),{...link,href}));
    assert.ok(!model.dirty);
});

test("search cancels queued work, ignores late results and errors",async()=>{
    const pending=[],updates=[];
    let cancelled=0;
    const api=async(op,args)=>{
        if(op==="cancel_search") {cancelled++;return;}
        assert.equal(op,"full_search");
        assert.equal(args.request.inline,"reference");
        return new Promise((resolve,reject)=>pending.push({resolve,reject}));
    };
    const search=suggestions(api,{note:1,source:"a"},"reference",x=>updates.push(x));
    const tick=()=>new Promise(r=>setTimeout(r,5));
    search.search("ignored",100);
    for (const q of ["a","ab","abc"]) {search.search(q,0);await tick();}
    assert.equal(pending.length,3);
    pending[1].resolve({items:[1]});
    pending[0].reject(Error("stale"));
    await tick();
    assert.deepEqual(updates.at(-1),{loading:true});
    pending[2].resolve({items:[2]});
    await tick();
    assert.deepEqual(updates.at(-1),{items:[2]});
    search.search("d",0);
    await tick();
    search.cancel();search.cancel();
    pending[3].reject(Error("closed"));
    await tick();
    assert.equal(cancelled,1);
    assert.deepEqual(updates.at(-1),{loading:true});
});

test("undo and redo only unsent object edits during delayed saves, including retries",async()=>{
    for (const fail of [false,true]) {
        const {model,row,token}=setup(plain("正文"));
        model.object(row,pos(1),tag);
        let accept, reject;
        const writing=model.flush(()=>new Promise((ok,error)=>{accept=ok;reject=error;}));
        const edited={...tag,text:"项目/完成"};
        model.object(row,pos(1),edited,token());
        assert.equal(model.replay(true),true);
        assert.deepEqual(objectValue(token()),tag);
        assert.equal(model.replay(true),false); // The earlier tag is already in flight.
        assert.equal(model.replay(false),true);
        assert.deepEqual(objectValue(token()),edited);
        assert.equal(model.replay(true),true);
        if (fail) {
            reject(Error("版本冲突"));
            await assert.rejects(writing,/版本冲突/);
        } else {
            accept({ids:[row.id]});
            await writing;
        }
        assert.equal(model.dirty,fail);
        assert.equal(model.replay(false),true);
        assert.deepEqual(objectValue(token()),edited);
        await model.flush(({edits})=>{
            assert.equal(edits.length,fail?2:1);
            return {ids:[row.id]};
        });
        assert.ok(!model.dirty && !model.busy);
    }
});
