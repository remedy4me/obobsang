import {readFileSync} from "node:fs";
import {collectRows,prepare,session} from "../ui/live-session.js";
const fixture=JSON.parse(readFileSync(new URL("fixtures/outline.sy",import.meta.url)));
const host=()=>({dataset:{}});
const model=session(collectRows(fixture,{get:host}).map(prepare),{makeHost:host,render(){},changed(){}});
const [first,second,third,done,todo,quote,empty,blank,ref]=model.rows;
const pos=start=>({start,end:start});
const indent=row=>model.structure(row,pos(0),"indent");
const enter=(row,at=0)=>model.structure(row,pos(at),"enter");
const next=row=>model.rows[model.rows.indexOf(row)+1];
indent(second);
indent(third);
model.structure(second,pos(1),"outdent");
enter(second,4);
const tail=next(second);
model.type(tail,pos(0),"继续");
enter(done,2);
const newTask=next(done);
model.type(newTask,pos(0),"新任务");
indent(newTask);
enter(todo,2);
enter(next(todo));
model.type(next(todo),pos(0),"已退出");
enter(empty);
model.type(empty,pos(0),"引述外");
for (const marker of ["-","[ ]"]) {
    model.type(blank,pos(0),marker);
    model.structure(blank,pos(marker.length),"shortcut");
}
model.type(blank,pos(0),"快捷任务");
const batches=[];
await model.flush(request=>{
    batches.push(request);
    return {ids:request.lines.map(l=>l.id)};
});
console.log(JSON.stringify(batches));
