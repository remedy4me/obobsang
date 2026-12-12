import test from "node:test";
import assert from "node:assert/strict";
import {DockState,position,shortcut} from "../ui/dock-state.js";

const note=(id,revision=1,book=1)=>({id,book,revision,title:"Title "+id,body:"private body",source:"private",trash:false});
const pos=(id,top,revision=1,book=1)=>position(note(id,revision,book),{scrollTop:top});
function pair() {
    const state=new DockState();
    state.arrive(note(1),null);
    state.arrive(note(2),pos(1,155));
    return state;
}
test("one tab per document and plain selection coordinates without text",()=>{
    const state=new DockState();
    const n=note(1);
    state.arrive(n,null);
    const snapshot=position(n,{scrollTop:126.6,selectionStart:2,selectionEnd:7,selectionDirection:"backward",value:"private"});
    assert.deepEqual(snapshot,{id:1,book:1,revision:1,top:127,start:2,end:7,direction:"backward"});
    assert.equal(state.arrive(n,snapshot),snapshot);
    assert.equal(state.back.length,0);
    state.arrive(note(2),snapshot);
    assert.deepEqual(state.arrive(n,pos(2,88)),snapshot);
    assert.deepEqual(state.snapshot(),[1,2]);
    assert.ok(!JSON.stringify(state).includes("private"));
    assert.equal(position({...n,trash:true},{}),null);
});
test("bidirectional history and same-note block locations with branching",()=>{
    const s=pair();
    s.jump(pos(2,21),pos(2,800));
    s.jump(pos(2,800),pos(2,800));
    assert.equal(s.back.length,2);
    assert.equal(s.arrive(note(2),pos(2,800),{travel:"back"}).top,21);
    assert.equal(s.arrive(note(1),pos(2,21),{travel:"back"}).top,155);
    assert.equal(s.arrive(note(2),pos(1,179),{travel:"forward"}).top,21);
    assert.equal(s.forward.at(-1).top,800);
    s.arrive(note(3),pos(2,321));
    assert.equal(s.forward.length,0);
    assert.deepEqual(s.back.at(-1),pos(2,321));
    assert.deepEqual(s.snapshot(),[1,2,3]);
});
test("changed revisions and moved documents invalidate old scroll coordinates",()=>{
    const s=pair();
    s.reconcile([1,2],[note(1,2,8),note(2)],false);
    assert.equal(s.find(1).book,8);
    assert.equal(s.arrive(note(1,2,8),pos(2,77),{travel:"back"}),undefined);
    s.saved({...note(1,3,8),title:"😀".repeat(150)});
    assert.equal(s.find(1).title,"😀".repeat(120));
    assert.equal(s.arrive(note(2,2),pos(1,50,3,8),{travel:"forward"}),undefined);
    s.reconcile([1],[note(1,1,1)],false);
    assert.equal(s.find(1).revision,3);
});
test("closing selects the right then left neighbor, no resurrection of closed tabs",()=>{
    const s=pair();
    s.arrive(note(3),pos(2,44));
    s.arrive(note(2),pos(3,77));
    assert.equal(s.neighbor(2),3);
    assert.equal(s.arrive(note(3),pos(2,33),{close:2}).top,77);
    assert.equal(s.neighbor(3),1);
    assert.equal(s.arrive(note(1),pos(3,88),{close:3}).top,155);
    assert.ok(s.back.every(p=>p.id===1));
    s.arrive(null,pos(1,99),{close:1});
    assert.equal(s.tabs.length+s.back.length+s.forward.length,0);
    assert.equal(s.active,null);
});
test("closed books and recycled notes are pruned, a dirty active note stays until resolved",()=>{
    const s=pair();
    s.reconcile([1,2],[],true);
    assert.deepEqual(s.snapshot(),[2]);
    assert.equal(s.active,2);
    assert.equal(s.back.length,0);
    s.reconcile([2],[],false);
    assert.equal(s.active,null);
    s.arrive(note(3),null);
    s.arrive({...note(3,2),trash:true},pos(3,75));
    assert.equal(s.tabs.length,0);
});
test("bounded session evicts least recently used, separate windows do not share identity",()=>{
    const a=pair(), b=pair();
    a.arrive(note(1),pos(2,9));
    for(let i=3;i<=33;i++) a.arrive(note(i),pos(a.active,i));
    assert.equal(a.tabs.length,32);
    assert.ok(a.find(1));
    assert.ok(!a.find(2));
    assert.deepEqual(b.snapshot(),[1,2]);
    for(let i=0;i<1000;i++)a.jump(pos(33,i),pos(33,i+1));
    assert.equal(a.back.length,160);
});
test("shortcuts leave composition, other modifiers and unrelated editor keys alone",()=>{
    const s=pair();
    const ctrl=(key,extras)=>shortcut({ctrlKey:true,key,...extras},s);
    assert.deepEqual(ctrl("w"),{close:2});
    assert.deepEqual(ctrl("Tab",{shiftKey:true}),{step:-1});
    assert.deepEqual(ctrl("PageDown"),{step:1});
    assert.deepEqual(ctrl("1"),{id:1});
    assert.deepEqual(ctrl("9"),{id:2});
    assert.deepEqual(shortcut({metaKey:true,key:"w"},s),{close:2});
    assert.deepEqual(shortcut({altKey:true,key:"ArrowLeft"},s),{travel:"back"});
    for(const value of [ctrl("S"),ctrl("Tab",{altKey:true}),ctrl("w",{isComposing:true}),
        ctrl("W",{shiftKey:true}),ctrl("w",{defaultPrevented:true}),ctrl("8")])assert.equal(value,undefined);
});
