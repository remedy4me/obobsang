// Run the original headless editor helpers directly from the reference app.
// parse5 builds an inert fragment. No document code or URLs are evaluated.
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {join} from "node:path";
import {createRequire} from "node:module";
import {pathToFileURL} from "node:url";

const app=process.argv[2], require=createRequire(join(app,"package.json"));
const {parseFragment}=await import(pathToFileURL(require.resolve("parse5")).href);
const ts=require("typescript");
async function helper(name) {
    const path=join(app,"src/protyle/wysiwyg",name+".ts");
    const {outputText}=ts.transpileModule(readFileSync(path,"utf8"),
        {compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext}});
    return import("data:text/javascript;base64,"+Buffer.from(outputText).toString("base64"));
}
const {getVisibleMoveElements}=await helper("transactionMove");
const {getBlockDragSelectBlock}=await helper("blockDragSelect");
const {page,doc}=JSON.parse(readFileSync(0,"utf8"));
const byId=new Map();
function adapt(node,parentElement=null) {
    node.getAttribute=k=>node.attrs?.find(a=>a.name===k)?.value ?? null;
    node.parentElement=parentElement;
    node.children=(node.childNodes || []).filter(v=>v.tagName);
    for (const [i,child] of node.children.entries()) {
        child.nextElementSibling=node.children[i+1];
        adapt(child,node);
    }
    const id=node.getAttribute("data-node-id");
    if (id) {
        assert(!byId.has(id));
        byId.set(id,node);
        assert(node.children.some(child=>child.getAttribute("class")==="protyle-attr"));
    }
    return node;
}
const root=adapt(parseFragment(page.content));
assert.equal(page.rootID,doc.ID);
assert.equal(page.blockCount,doc.Children.length);
assert.deepEqual(getVisibleMoveElements(root.children[0],doc.Children.map(n=>n.ID)).map(n=>n.getAttribute("data-node-id")),
    doc.Children.map(n=>n.ID));
for (const [index,el] of root.children.entries()) assert.equal(el.getAttribute("data-node-index"),String(index));
function check(n) {
    if (n.ID && n!==doc) {
        const el=byId.get(n.ID);
        assert.equal(el.getAttribute("data-type"),n.Type);
        if (n.Properties.updated) assert.equal(el.getAttribute("updated"),n.Properties.updated);
        if (["NodeParagraph","NodeHeading"].includes(n.Type)) assert.equal(el.children[0].getAttribute("contenteditable"),"true");
    }
    for (const c of n.Children||[]) check(c);
}
check(doc);
const item=doc.Children[2].Children[0];
for (const index of [1,2]) {
    const el=byId.get(item.Children[index].ID);
    const owner=getBlockDragSelectBlock(el,root,v=>v.getAttribute("data-node-id") && v,
        v=>["NodeList","NodeListItem","NodeBlockquote","NodeSuperBlock"].includes(v.getAttribute("data-type")),
        v=>v.getAttribute("data-type")==="NodeListItem");
    assert.equal(owner.getAttribute("data-node-id"),index===1?item.ID:item.Children[index].ID);
}
const cols=doc.Children[4].Children.slice(2,-1).map(v=>v.ID);
assert.deepEqual(getVisibleMoveElements(byId.get(cols[0]),cols).map(v=>v.getAttribute("data-node-id")),cols);
console.log("Original Protyle sibling and drag selection checks passed for",byId.size,"blocks");
