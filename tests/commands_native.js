// Node 24, run beside the unmodified reference checkout. Both modules are pure.
// Only resolve the TypeScript extension in a temporary copy of the source.
import assert from "node:assert/strict";
import {readFile,writeFile,mkdtemp,unlink,rmdir} from "node:fs/promises";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {pathToFileURL} from "node:url";
import {commands,normalize,rank,recents} from "../ui/command-model.js";

const source=new URL("../../siyuanVIP/app/src/command/",import.meta.url);
const search=await readFile(new URL("search.ts",source),"utf8");
const core=await readFile(new URL("paletteCore.ts",source),"utf8");
const dir=await mkdtemp(join(tmpdir(),"obobsang-commands-"));
const searchPath=join(dir,"search.ts"), palettePath=join(dir,"paletteCore.ts");
try {
    await writeFile(searchPath,search,{flag:"wx"});
    await writeFile(palettePath,core.replace('from "./search"', 'from "./search.ts"'),{flag:"wx"});
    const native=await import(pathToFileURL(palettePath));
    const orig=await import(pathToFileURL(searchPath));
    const histories=[undefined, [null,""," ","deepSearch","pop","pop","ghost","new",4],
        commands.map(c=>c.id).reverse(),Array.from({length:90},(_,i)=>"unused"+i)];
    const queries=["","引用","标题"," search     TEXT ","导出ＭＤ","export.md","录","新建 笔记","DailyNote",
        "属性","Open_in-New/Window","WEBdav","导入 思源","命令 插件","NoMatch","   ","🪴","fooBar33",
        ...commands.flatMap(c=>[c.id,c.label,c.english])];
    let total=0;
    for (const history of histories) {
        assert.deepEqual(recents(history),native.normalizePaletteHistory(history));
        for (const {id} of commands) {
            assert.deepEqual(recents(history,id),native.recordPaletteCommand(history,id));
        }
        for (const rows of [commands,commands.filter((_,i)=>i%3!==1)]) {
            const registry={list:()=>rows.map(c=>({id:c.id,label:()=>c.label,
                englishLabel:()=>c.english,keywords:()=>c.keywords}))};
            for (const query of queries) {
                assert.equal(normalize(query),orig.normalizeCommandSearchText(query));
                const ids=results=>results.map(c=>c.id);
                assert.deepEqual(ids(rank(rows,query,history)),
                    ids(native.queryCommandPalette(registry,{},query,history)),query);
                total++;
            }
        }
    }
    console.log(total,"command search and ordering comparisons passed for",commands.length,"registered controls.");
} finally {
    await Promise.all([searchPath,palettePath].map(path=>unlink(path).catch(()=>{})));
    await rmdir(dir);
}
