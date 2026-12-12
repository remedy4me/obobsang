import assert from "node:assert/strict";
import test from "node:test";
import {insertion} from "../ui/av-create.js";
const data={blocks:3,databases:[{file:7,revision:4,views:[{id:"v"}]},{file:1,revision:8,views:[{id:"w"}]}]};
const initial={mode:"create",name:" 工作 ",primary:" 事项 ",select:"状态",position:"end"};
test("new database includes trimmed names and a top-level insertion point",()=>{
    assert.deepEqual(insertion(data,initial),{index:3,source:{kind:"create",name:"工作",primary:"事项",select:"状态"}});
    assert.equal(insertion(data,{...initial,position:"start"}).index,0);
    assert.equal(insertion(data,{...initial,position:"after",after:"2"}).index,2);
    for(const after of ["","0","-1","1.5","4"])assert.throws(()=>insertion(data,{...initial,position:"after",after}));
    for(const update of [{name:" "},{primary:" "},{select:"事项"}])assert.throws(()=>insertion(data,{...initial,...update}));
});
test("mirror binds the selected file version and one of its own views",()=>{
    const selected={...initial,mode:"existing",file:"7",view:"v"};
    assert.deepEqual(insertion(data,selected),{index:3,source:{kind:"existing",file:7,file_revision:4,view:"v"}});
    assert.throws(()=>insertion(data,{...selected,file:"1"}));
    assert.throws(()=>insertion(data,{...selected,view:"w"}));
    assert.throws(()=>insertion({...data,databases:[]},selected));
});
