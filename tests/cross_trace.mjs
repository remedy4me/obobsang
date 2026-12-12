// Use the same decoded projection as display_document.
import {pathToFileURL} from "node:url";
import {readFileSync} from "node:fs";
import {collectRows,prepare,session} from "../ui/live-session.js";

export function setup(doc=JSON.parse(readFileSync(new URL("fixtures/nested.sy",import.meta.url))),render=()=>{}) {
    const host=()=>({dataset:{}});
    const rows=collectRows(doc,{get:host}).map(row=>{
        for (const node of row.nodes) if (node.TextMarkTextContent)
            node.TextMarkTextContent=node.TextMarkTextContent.replaceAll("&amp;","&");
        return prepare(row);
    });
    return session(rows,{makeScope:host,makeHost:host,render,changed(){}});
}

if (import.meta.url===pathToFileURL(process.argv[1]).href) {
    const m=setup(), rows=m.rows;
    const batches=[];
    function flush() {
        return m.flush(request=>{
            batches.push(request);
            return {ids:request.lines.map(l=>l.id)};
        });
    }
    m.textRange(rows.slice(0,6),{start:1,end:1},"春🌱\n承接\n子项\n下一条\n引述\n中");
    m.levelRange(rows.slice(3,5),{start:0,end:1},3);
    m.styleRange(rows.slice(1,7),{start:1,end:3},"strong");
    await flush();
    m.paste(rows.slice(2,4),{start:0,end:1},[
        {level:0,parts:[{style:"u",text:"层级"}]},
        {level:2,parts:[{style:"em",text:"第"}]}
    ]);
    await flush();
    console.log(JSON.stringify(batches));
}
