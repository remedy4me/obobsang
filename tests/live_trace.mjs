// Emit actual frontend requests. No mock serializer or hand-coded Rust AST.
import {readFileSync} from "node:fs";
import {collectRows,prepare,session} from "../ui/live-session.js";

const fixture=JSON.parse(readFileSync(new URL("fixtures/live.sy",import.meta.url)));
const host=()=>({dataset:{}});
const rows=collectRows(fixture,{get:host}).map(prepare);
const [intro,references,heading,nested]=rows;
const editor=session(rows,{makeHost:host,render(){},changed(){}});
const caret=(start,end=start)=>({start,end});
const requests=[];
const flush=()=>editor.flush(payload=>{
    requests.push(payload);
    return {ids:payload.lines.map(line=>line.id)};
});

editor.type(intro,caret(1),"中文🌱");
editor.style(intro,caret(1,5),"em");
editor.type(references,caret(0),"前面");
editor.type(references,caret(3),"中间");
editor.type(references,caret(6),"后面");
await flush();
editor.type(intro,caret(5),"\n",true);
editor.type(rows[1],caret(0),"新增 & 内容");
editor.type(heading,caret(0,1),"新");
editor.type(nested,caret(1),"\n",true);
editor.type(rows.at(-1),caret(0),"续写");
await flush();
editor.combine(nested,rows.at(-1));
editor.type(nested,caret(1),"文");
editor.style(rows[1],caret(0,2),"strong");
await flush();
console.log(JSON.stringify(requests));
