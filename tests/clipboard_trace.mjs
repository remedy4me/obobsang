import {readFileSync} from "node:fs";
import {collectRows,prepare,session} from "../ui/live-session.js";
import {extract,serialize} from "../ui/live-clipboard.js";
const source=JSON.parse(readFileSync(new URL("fixtures/live.sy",import.meta.url)));
const host=()=>({dataset:{}});
const rows=collectRows(source,{get:host}).map(prepare);
const model=session(rows,{makeHost:host,render(){},changed(){}});
const [intro]=rows, batches=[];
const blocks=extract(rows.slice(0,3),{start:0,end:3});
const clipboard=serialize(blocks);
model.type(intro,{start:4,end:4},"\n尾行",true);
model.textRange(rows.slice(0,2),{start:1,end:1},"并");
model.paste([intro],{start:3,end:3},blocks);
await model.flush(request=>{
    batches.push(request);
    return {ids:request.lines.map(l=>l.id)};
});
console.log(JSON.stringify({batches,clipboard,blocks}));
