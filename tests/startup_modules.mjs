import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";

const root=new URL("../ui/",import.meta.url);
const source=name=>readFileSync(new URL(name,root),"utf8");
function graph(entry="app.js") {
    const loaded=new Set();
    function add(name) {
        if (loaded.has(name)) return;
        loaded.add(name);
        const code=source(name);
        for (const hit of code.matchAll(/^import\s+(?:[^;"']*?\s+from\s*)?["']\.\/([^"']+\.js)["']/gm))
            add(hit[1]);
    }
    add(entry);
    return loaded;
}

test("dialog dependencies stay out of the startup module graph",()=>{
    const modules=graph();
    for (const core of ["spaces.js","commands.js","reader.js","appearance.js","live-editor.js","pdf-link.js"])
        assert(modules.has(core),core);
    // Keep the explicit import list auditable. Only local files, no user data.
    const dialogs=[...source("dialogs.js").matchAll(/export const (\w+).*?import\("\.\/([a-z0-9_-]+\.js)"\)\)\.(\w+)\(/g)];
    assert.equal(dialogs.length,17);
    for(const [,symbol,file,method] of dialogs) {
        assert.equal(method,symbol);
        assert.match(source(file),new RegExp("export (?:async )?function "+symbol+"\\b"));
        assert(!modules.has(file),file);
    }
    const deferred=new Set(dialogs.flatMap(([, ,file])=>[...graph(file)]).filter(file=>!modules.has(file)));
    const size=files=>[...files].reduce((n,file)=>n+Buffer.byteLength(source(file)),0);
    console.log("Startup",modules.size,"modules,",size(modules),"bytes. Deferred",deferred.size,"modules,",size(deferred),"bytes.");
});
