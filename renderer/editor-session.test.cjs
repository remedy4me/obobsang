"use strict";

const assert=require("node:assert/strict");
const fs=require("node:fs");
const path=require("node:path");
const loader=require("./upstream-loader.cjs");

function transform(file, source) {
    return loader.call({resourcePath:"/app/src/"+file},source);
}

const editorFile="protyle/index.ts";
const scrollFile="protyle/scroll/saveScroll.ts";
const editor=`if (savedScroll) {
            getDocByScroll({protyle: this.protyle});
        } else {
            fetchPost("/api/filetree/getDoc", getDocParam, complete);
        }`;
const scroll=`export const getDocByScroll = (options: {protyle: IProtyle}) => {
    return fetchPost("/api/filetree/getDoc", params, complete);
};`;

function checkEditor(source) {
    const patched=transform(editorFile,source);
    assert.equal((patched.match(/obobsangBindSession: true/g)||[]).length,1);
    assert.match(patched,/if \(savedScroll\) \{\s*getDocByScroll\(\{\s*obobsangBindSession: true,/);
    assert.match(patched,/obobsangSession: this\.protyle\.id/);
}

function checkScroll(source) {
    const patched=transform(scrollFile,source);
    const request=patched.match(/fetchPost\("\/api\/filetree\/getDoc", ([^\n]+?),\s*(?:complete|\(response\))/);
    assert.ok(request,"scroll request expression was not found");
    const args=new Function("options","params","return "+request[1]);
    const params=Object.freeze({id:"20261212120000-example"});
    assert.strictEqual(args({protyle:{id:"background"}},params),params);
    for(const id of ["editor-a","editor-b"]) {
        assert.deepEqual(args({protyle:{id},obobsangBindSession:true},params),{...params,obobsangSession:id});
    }
    assert.equal(params.obobsangSession,undefined);
}

checkEditor(editor);
checkScroll(scroll);
assert.throws(()=>transform(editorFile,editor.replace("if (savedScroll)","if (position)")),/initial scroll restore hook changed/);
assert.throws(()=>transform(scrollFile,scroll.replace("getDoc\", params","getDoc\", other")),/scroll document hook changed/);

if(process.argv[2]) {
    const read=file=>fs.readFileSync(path.join(process.argv[2],"src",file),"utf8");
    checkEditor(read(editorFile));
    checkScroll(read(scrollFile));
}
console.log("Initial restored editors bind distinct sessions; other scroll reads do not bind a session");
