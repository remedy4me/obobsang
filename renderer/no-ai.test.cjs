// No screenshots, note data, code excerpts or profiles. Read only the pinned
// renderer checkout and (optionally) generated assets, never execute a bundle.
"use strict";
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const {createRequire} = require("node:module");
const exclude = require("./no-ai.cjs");
const args = process.argv.slice(2);
const app = path.resolve(args[0] || path.join(require("./prepare.cjs").checkout,"app"));
const from = createRequire(path.join(app,"package.json"));
const {parse} = from("ifdef-loader/preprocessor");
const {transformSync} = createRequire(from.resolve("esbuild-loader"))("esbuild");
const read = file => fs.readFileSync(file,"utf8");
const blocked = [
    /["']\/api\/(?:ai|agent|chatGPT|llm)\//i, /semanticSearchBlock/, /iconSparkles/,
    /registerAiTab|aiConfigApi|requestBuiltinAI|restorePendingBuiltinAIRequests|subscribeBuiltinAIAccount/,
    /agentCapabilities\b|addAgentCapability|addToAgent|aiBuiltin|aiModelSettings|ocrAIModel|reAIOCR|performAIOCR/,
    /config-ai-|config-agent-|config-chatgpt|skill-manager|memory-manager|sy__agentChat/,
    /\.general\.ai(?:Writing)?\.custom|\.languages\.(?:aiWriting|aiEdit|agentChat|semanticSearch)\b/,
    /new_alt_text_manager|enableAltTextModelDownload|enableGuessAltText|ai-providers\//,
];
const count = code => blocked.filter(pattern=>pattern.test(code)).length;
function check(ok, what) {
    if (!ok) {
        console.error("Renderer exclusion check failed:", what);
        process.exitCode=1;
    }
}

function original(file) {
    return read(path.join(app,"src",file));
}
function compile(file, patched=true) {
    const raw = original(file);
    const source = patched ? exclude(file,raw) : raw;
    const code = file.endsWith(".ts") ? parse(source,{BROWSER:true,MOBILE:false}) : source;
    return transformSync(code,{target:"es2022",loader:file.endsWith(".ts")?"ts":"js",format:"cjs",logLevel:"silent"}).code;
}
function run(file, patched, deps={}) {
    const module={exports:{}};
    vm.runInNewContext(compile(file,patched),{
        module, exports:module.exports, require:spec=>deps[spec],
        SIYUAN_VERSION:"3.9.0-beta.11",NODE_ENV:"production",URLSearchParams,
    },{timeout:1500});
    return module.exports;
}
function compare() {
    const names = yes => run("protyle/toolbar/defaults.ts",yes).DESKTOP_TOOLBAR_ENTRIES.map(v=>v.name);
    const before=names(false), after=names(true);
    check(after.length===before.length-2 && after.join(",")===before.filter(name=>!["agentQuote","ai"].includes(name)).join(","),"other toolbar entries");
    const maps = run("util/dockKeymap.ts",true);
    const constants = yes=>run("constants.ts",yes,{"./util/dockKeymap":maps}).Constants;
    const base=constants(false), clean=constants(true);
    const docks = data=>data.SIYUAN_EMPTY_LAYOUT.right.data.flat().map(v=>v.type);
    check(docks(clean).length===docks(base).length-1 && docks(clean).join(",")===docks(base).filter(v=>v!=="agentChat").join(","),"dock defaults");
    const keys = JSON.parse(JSON.stringify(base.SIYUAN_KEYMAP));
    delete keys.general.agentChat;
    delete keys.general.agentSend;
    delete keys.editor.general.ai;
    delete keys.editor.general.aiWriting;
    check(JSON.stringify(clean.SIYUAN_KEYMAP)===JSON.stringify(keys),"non-AI keymap");
    const entries=run("menus/declarations/imageOCRMenu.ts",true).IMAGE_OCR_MENU.children;
    check(entries.map(v=>v.id).join(",")==="ocrResult,copyOCRText,clearOCRText,separator_reOCR,reOCR","local OCR menu");
    const availability=run("asset/imageOCRAvailability.ts",true,{"../util/pathName":{isEncryptedBox:id=>id==="locked"}}).getImageOCRAvailability;
    check(availability("assets/test.png").local && !availability("assets/test.png?box=locked").local &&
        !availability("https://example.invalid/test.png").local,"OCR scope");
    const search=compile("search/util.ts");
    check(search.includes("/api/search/fullTextSearchBlock") && search.includes("regex") && search.includes("querySyntax"),"search methods");
    check(compile("asset/pdf/app.js").includes("PDFViewer") && compile("asset/pdf/viewer.js").includes("annotationEditorParams"),"PDF reader");
    check(compile("config/ocr.ts").includes("/api/asset/getOCRConfig") && compile("menus/imageOCRMenu.ts").includes("/api/asset/ocr"),"local OCR requests");
    check(!exclude.copy("app/stage/images/ai-providers") && !exclude.copy("app\\stage\\images\\ai-providers\\sample") && exclude.copy("app/stage/images/icon.svg"),"asset copy filter");
    const testCss=".config-agent-capability__view,.config-entry-visibility__view{display:flex}.config-chatgpt__actions{color:blue}";
    const css=exclude.css(testCss,from("postcss"));
    check(css.includes(".config-entry-visibility__view")&&!count(css),"shared CSS selectors");
}
function languages(dir, patched) {
    let total=0, invalid=0;
    for (const file of fs.readdirSync(dir).filter(v=>/^[a-zA-Z-]+\.json$/.test(v))) {
        const dict=JSON.parse(read(path.join(dir,file)));
        if (!patched) exclude.language(dict);
        if (["agentChat","aiWriting","semanticSearch","ocrAIModel","addToAgent","ai","agentSend","performAIOCR","agentQuote"].some(key=>key in dict)
            || ["testConnection","noProviderConfigured","testConnectionFailMsg","agentCatNotebook","agentCatDoc","agentCatBlock","agentCapabilitiesUnavailable","performOCR","ocrModel","search"].some(key=>!dict[key])) invalid++;
        total++;
    }
    return {total, invalid};
}
function sources() {
    const files = Array.from(read(path.join(__dirname,"no-ai.cjs")).matchAll(/^ +case "([^"]+)":/gm),m=>m[1]);
    let before=0;
    for (const file of files) {
        try {
            if (file.endsWith(".scss")) {
                const text = exclude(file,original(file));
                check(!count(text),file);
                continue;
            }
            before+=count(compile(file,false));
            const out=compile(file);
            check(!count(out), file);
            check(!/require\(["'][^"']*\/(?:ai\/|agent\/|asset\/imageAIOCR)/.test(out),file);
        } catch {
            check(false,file);
        }
    }
    check(before>10,"positive controls");
    const {total,invalid}=languages(path.join(app,"appearance/langs"),false);
    check(total>0&&!invalid,"language dictionaries");
    compare();
    console.log("Checked",files.length,"upstream sources,",total,"locales and",before,"pre-filter matches");
}
function dist(dir, baseline) {
    const generated=path.join(dir,"dist");
    const desktop=path.join(generated,"stage/build/desktop");
    const modules=JSON.parse(read(path.join(dir,"webpack-stats.json")));
    let hits=modules.filter(file=>/^src\/(?:ai\/|config\/tabs\/ai\/|layout\/dock\/agent\/|asset\/(?:imageAIOCR|pdf\/new_alt_text_manager))/.test(file)).length;
    let bundles=0;
    for (const name of fs.readdirSync(desktop).filter(v=>/\.(?:css|js)$/.test(v))) {
        hits+=count(read(path.join(desktop,name)));
        bundles++;
    }
    if (fs.existsSync(path.join(generated,"stage/images/ai-providers"))) hits++;
    hits+=count(read(path.join(generated,"appearance/icons/litheness/icon.js")));
    const {total,invalid}=languages(path.join(generated,"appearance/langs"),true);
    console.log("Built assets:",bundles,"bundles,",hits,"marker groups,",invalid,"invalid locales of",total);
    check(bundles>0 && total>0 && (baseline ? hits>0 : hits===0 && !invalid), "bundled assets");
}
try {
    sources();
    if (args[1]) dist(path.resolve(args[1]),args[2]==="--baseline");
} catch {
    check(false,"upstream comparison or asset inputs");
}
