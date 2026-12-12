import test from "node:test";
import assert from "node:assert/strict";
import {positions,parseTree,canMove,move,collectTree} from "../ui/av-filter-tree.js";
import {filterControls} from "../ui/av-filters.js";

const leaf=content=>({column:"title",operator:"Contains",value:{type:"text",text:{content}}});
const group=(combination,...filters)=>({column:"",operator:"",value:null,combination,filters});
const accepts=rule=>rule.column==="title";
const deep=group("and",leaf("one"),group("or",leaf("two"),group("and",group("or",leaf("3")))));

test("four levels including the implicit root, unknown settings and global limits",()=>{
    assert.deepEqual(collectTree(parseTree([deep],accepts)),[deep]);
    assert.deepEqual(collectTree(parseTree([leaf("A"),leaf("B")],accepts)),[group("and",leaf("A"),leaf("B"))]);
    const list=n=>Array.from({length:n},(_,i)=>leaf(String(i)));
    assert.ok(parseTree([group("or",group("and",...list(32)),group("or",...list(32)))],accepts));
    for(const rules of [
        [deep,leaf("extra")],[group("and",deep)],[group("or",group("and"))],
        [group("or",null)],[group("or")],[group("or",{...deep,extra:1})],
        [{combination:"and",column:"x",filters:[leaf("x")]}],
        [group("and",leaf("ok"),group("xor",leaf("other")))],
        [group("and",group("and",...list(32)),group("or",...list(33)))],
    ])assert.equal(parseTree(rules,accepts),null);
});

test("move by identity, forbid cycles and over-depth moves without mutating draft",()=>{
    const root=parseTree([deep],accepts);
    const [first,branch]=root.children;
    const subgroup=branch.children[1],nested=subgroup.children[0];
    assert.equal(canMove(positions(root),branch,nested),false);
    assert.equal(move(root,subgroup,subgroup),false);
    assert.equal(move(root,first,root,-1),false);
    assert.deepEqual(collectTree(root),[deep]);
    assert.ok(move(root,first,nested));
    assert.equal(positions(root).get(first).path,"1.2.1.2");
    assert.ok(move(root,first,root,0));
    assert.deepEqual(collectTree(root),[deep]);
    const other={mode:"or",children:[{rule:leaf("four")}]};
    root.children.push(other);
    assert.equal(move(root,branch,other),false);
    assert.equal(move(root,other,nested),false);
    assert.ok(move(root,other,root,0));
    assert.equal(collectTree(root)[0].filters[0].filters[0].value.text.content,"four");
});

function fixture(t,filters=[deep],save=async()=>{},preview=async()=>1,extras=[]){
    const nodes=new Map();
    class Node{
        constructor(tag,id){
            this.tag=tag;this.dataset={};this.children=[];this.hidden=false;this.content="";this.textContent="";
            if(id){this.id=id;nodes.set(id,this);}
        }
        set innerHTML(html){
            for(const m of html.matchAll(/<(\w+) [^>]*?id="([^"]+)"/g))this.append(new Node(m[1],m[2]));
            nodes.set(this.id,this);
        }
        set value(v){this.content=String(v);}
        get value(){return this.content;}
        get valueAsNumber(){return this.content?Number(this.content):NaN;}
        get firstElementChild(){return this.children[0];}
        get options(){return this.children;}
        append(...items){for(const child of items)this.insertBefore(child,null);}
        insertBefore(child,ref){
            if(typeof child==="string"){const text=new Node("text");text.textContent=child;child=text;}
            if(child.parentElement)child.remove();
            if(ref===null)this.children.push(child);
            else this.children.splice(this.children.indexOf(ref),0,child);
            child.parentElement=this;
            if(this.tag==="select"&&this.children.length===1)this.value=child.value;
        }
        remove(){
            const p=this.parentElement;
            if(p)p.children.splice(p.children.indexOf(this),1);
            this.parentElement=null;
            if(this.tag==="dialog")nodes.delete(this.id);
        }
        add(child){this.append(child);}
        replaceChildren(...items){this.children=[];this.append(...items);}
        querySelector(selector){
            if(selector.startsWith("#"))return nodes.get(selector.slice(1));
            for(const child of this.children){
                if(child.className?.split(" ").includes(selector.slice(1)))return child;
                const found=child.querySelector(selector);
                if(found)return found;
            }
        }
        setAttribute(){}
        addEventListener(){}
        scrollIntoView(){}
        showModal(){this.open=true;}
        close(){this.open=false;this.onclose();}
        click(){if(!this.disabled)return this.onclick();}
        change(v){this.value=v;this.onchange();}
    }
    globalThis.Option=class extends Node{constructor(text,value){super("option");this.textContent=text;this.value=value;}};
    globalThis.document={createElement:tag=>new Node(tag),getElementById:id=>nodes.get(id),body:new Node("body")};
    t.after(()=>{delete globalThis.document;delete globalThis.Option;});
    new Node("small","tableFilterNotice");
    const open=new Node("button","tableFilterOpen");
    filterControls({view:"v",filters,can_edit_filters:true,has_filters:true,total_rows:5,rows:[],
        filter_fields:[{id:"title",kind:"text",name:"标题"},{id:"date",kind:"date",name:"开始"},...extras]},()=>true,save,preview);
    open.click();
    return {open,el:key=>nodes.get("avFilter"+key)};
}

test("editor preserves drafts and inputs across moves, preview, conflict and retry",async t=>{
    const saved=[],checks=[];
    const {el}=fixture(t,[deep],async v=>{saved.push(v);if(saved.length===1)throw Error("stale version");},
        async v=>{checks.push(v);return 2;});
    const body=el("Rules"),[row,group]=body.children;
    const input=row.querySelector(".av-filter-value");
    input.value="edited";
    group.querySelector(".av-filter-up").click();
    assert.equal(body.children[0],group);
    row.querySelector(".av-filter-move").change("g1");
    assert.equal(body.children.length,1);
    assert.equal(input.value,"edited");
    assert.equal(row.dataset.path,"1.3");
    await el("Preview").click();
    assert.equal(el("Result").textContent,"匹配 2 / 5 行");
    assert.equal(saved.length,0);
    assert.equal(checks[0][0].filters[0].filters[2].value.text.content,"edited");
    row.querySelector(".av-filter-move").change("g");
    el("Mode").change("or");
    assert.equal(el("Result").textContent,"");
    await el("Apply").click();
    assert.match(el("Error").textContent,/stale version/);
    assert.equal(el("Dialog").open,true);
    await Promise.all([el("Apply").click(),el("Apply").click()]);
    assert.equal(saved.length,2);
    assert.equal(saved[1][0].combination,"or");
    assert.equal(saved[1][0].filters[1].value.text.content,"edited");
    assert.equal(el("Dialog"),undefined);
    assert.equal(deep.filters[0].value.text.content,"one");
});

test("nested date endpoints and zero-count current periods survive unrelated edits",async t=>{
    const relative={column:"date",operator:"Is between",value:{type:"date"},valueSource:"stored",
        dateEndpoint:"end",relativeDate:{direction:0,count:0,unit:2},relativeDate2:{direction:1,count:1,unit:3}};
    let saved;
    const {el}=fixture(t,[group("and",group("or",relative),leaf("ok"))],async v=>saved=v);
    el("Rules").children[1].querySelector(".av-filter-value").value="changed";
    await el("Apply").click();
    assert.deepEqual(saved[0].filters[0].filters[0],relative);
    assert.equal(saved[0].filters[1].value.text.content,"changed");
});

test("empty subgroup blocks submission, cancellation resets draft, extensions stay read-only",async t=>{
    let writes=0;
    const {open,el}=fixture(t,[deep],async()=>writes++);
    el("AddGroup").click();
    const group=el("Rules").children.at(-1);
    group.querySelector(".av-filter-rule").querySelector(".av-filter-delete").click();
    await el("Apply").click();
    assert.match(el("Error").textContent,/空的条件组/);
    assert.equal(writes,0);
    el("Cancel").click();
    open.click();
    assert.equal(el("Rules").children.length,2);
    el("Cancel").click();
    const ext=fixture(t,[{...deep,extension:"<future>"}]);
    assert.equal(ext.open.textContent,"查看筛选");
    assert.equal(ext.el("Apply"),undefined);
});

const linked=[
    {id:"books",name:"作品",kind:"relation",linked:{version:"12:1",kind:"relation",items:[
        {id:"b1",label:"同名"}, {id:"b2",label:"同名"}, {id:"b3",label:"<other>"}]}},
    {id:"count",name:"作品数",kind:"rollup",linked:{version:"12:1",kind:"number"}},
    {id:"dates",name:"出版日期",kind:"rollup",linked:{version:"12:1",kind:"date"}},
];
const exact={column:"books",operator:"Contains any item",
    value:{type:"relation",relation:{blockIDs:["b2"],contents:null}}};
const rolled=(column,operator,inner)=>({column,operator,value:{type:"rollup",rollup:{contents:[inner]}}});

test("linked records are picked by ID, editable across searches, never by a duplicate label",async t=>{
    let result,preview;
    const {el}=fixture(t,[exact],async v=>result=v,async v=>{preview=v;return 1;},linked);
    const row=el("Rules").children[0], list=row.querySelector(".av-filter-options");
    assert.equal(list.children[1].children[0].checked,true);
    assert.equal(list.children[0].children[0].checked,false);
    await el("Preview").click();
    assert.deepEqual(preview[0].filters[0],exact);
    const search=row.querySelector(".av-filter-input").children[0];
    search.value="b3";search.oninput();
    assert.equal(list.children.length,1);
    const box=list.children[0].children[0];
    box.checked=true;box.onchange();
    row.querySelector(".av-filter-op").change("Does not contain any item");
    await el("Apply").click();
    assert.deepEqual(result[0].filters[0].value.relation,{blockIDs:["b2","b3"],contents:[]});
    assert.equal(result[0].filters[0].quantifier,undefined);
});

test("changing exact selection to keyword drops IDs and requires a new operand",async t=>{
    let result;
    const {el}=fixture(t,[exact],async v=>result=v,undefined,linked);
    const row=el("Rules").children[0];
    row.querySelector(".av-filter-op").change("Contains");
    await el("Apply").click();
    assert.match(el("Error").textContent,/关键词/);
    assert.equal(result,undefined);
    row.querySelector(".av-filter-value").value="同名";
    await el("Apply").click();
    assert.deepEqual(result[0].filters[0].value.relation.blockIDs,["同名"]);
});

test("rollup comparisons preserve old implicit quantifiers and nested relative dates",async t=>{
    const old=rolled("count","Is empty",{type:"number"});
    const dynamic={...rolled("dates",">",{type:"date"}),quantifier:"All",
        relativeDate:{direction:0,unit:2,count:0},dateEndpoint:"end"};
    let saved,preview;
    const {el}=fixture(t,[group("and",old,group("or",dynamic))],async v=>saved=v,
        async v=>{preview=v;return 1;},linked);
    const [row,branch]=el("Rules").children;
    assert.equal(row.querySelector(".av-filter-quantifier").value,"");
    assert.equal(branch.querySelector(".av-filter-quantifier").value,"All");
    await el("Preview").click();
    assert.deepEqual(preview[0].filters[0],old);
    row.querySelector(".av-filter-quantifier").value="None";
    row.querySelector(".av-filter-op").change(">");
    row.querySelector(".av-filter-value").value="4";
    await el("Apply").click();
    assert.equal(saved[0].filters[0].quantifier,"None");
    assert.equal(saved[0].filters[0].value.rollup.contents[0].number.content,4);
    assert.deepEqual(saved[0].filters[1].filters[0],dynamic);
});

test("orphan IDs, extra relation properties and unknown quantifiers keep the whole view read-only",t=>{
    for(const rule of [
        {...exact,value:{type:"relation",relation:{blockIDs:["missing"]}}},
        {...exact,value:{type:"relation",relation:{blockIDs:["b1"],unknown:1}}},
        {...rolled("count","Is empty",{type:"number"}),quantifier:"Other"}
    ]){
        const {open,el}=fixture(t,[group("or",leaf("ok"),rule)],undefined,undefined,linked);
        assert.equal(open.textContent,"查看筛选");
        assert.equal(el("Apply"),undefined);
    }
});
