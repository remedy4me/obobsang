// Compile the upstream desktop renderer. The source checkout stays read-only.
// Usage: node renderer/prepare.cjs && node renderer/build.cjs
const fs = require("node:fs");
const path = require("node:path");
const {createRequire} = require("node:module");
const source = fs.realpathSync(path.join(require("./prepare.cjs").checkout,"app"));
const from = createRequire(path.join(source,"package.json"));
const upstream = from("./package.json");
if (upstream.version !== "3.9.0-beta.11") throw Error("Expected SiYuan 3.9.0-beta.11");
const webpack = from("webpack");
const target = path.join(__dirname,"dist");
const stage = fs.mkdtempSync(path.join(__dirname,".work","build-"));
const out = path.join(stage,"dist");
const exclude = require("./no-ai.cjs");
const desktop = "stage/build/desktop";
const cfg = from("./webpack.desktop.js")({}, {mode:"production"});
cfg.context = source;
cfg.output = {...cfg.output, path:path.join(out,desktop)};
cfg.resolveLoader = {modules:[path.join(source,"node_modules")]};
cfg.module.rules.unshift({
    test:/\.(?:ts|scss|js)$/,
    include:[path.join(source,"src")],
    enforce:"pre",
    loader:path.join(__dirname,"upstream-loader.cjs")
});
const disabled = /(?:^|\/)(?:ai\/|layout\/dock\/agent\/|agent\/AgentChat|asset\/imageAIOCR$)/;
cfg.plugins.push(new webpack.NormalModuleReplacementPlugin(disabled, path.join(__dirname,"excluded.cjs")));
const compiler=webpack(cfg);
compiler.run((error, stats)=>{
    compiler.close(()=>{});
    if (error) throw error;
    const report=stats.toJson({all:false,modules:true,nestedModules:true,errors:true,warnings:true});
    const used=new Set();
    function visit(items) {
        for(const module of items || []) {
            if(module.nameForCondition)used.add(path.relative(source,module.nameForCondition).replaceAll("\\","/"));
            visit(module.modules);
        }
    }
    visit(report.modules);
    const violations=[...used].filter(n=>n.startsWith("src/") && disabled.test(n));
    if (stats.hasErrors() || violations.length) {
        console.error(stats.toString({all:false,errors:true,errorDetails:true}));
        throw Error("Renderer build failed "+violations.join(", "));
    }
    fs.writeFileSync(path.join(__dirname,"webpack-stats.json"), JSON.stringify([...used].sort(),null,2)+"\n");
    // Tauri resolves a static fallback before the per-window resource handler.
    // This inert document lets that handler answer local /assets/ requests.
    fs.writeFileSync(path.join(out,"index.html"),"<!doctype html><title>obobsang</title>");
    const html=path.join(out,desktop,"index.html");
    const sourceHTML=fs.readFileSync(html,"utf8");
    if(!sourceHTML.includes("<head>")) throw Error("Unexpected upstream HTML");
    fs.writeFileSync(html,sourceHTML.replace("<head>",'<head><script src="/bridge.js"></script>'));
    for(const item of ["appearance/themes","appearance/icons/litheness","appearance/fonts","appearance/emojis/conf.json",
        "appearance/LICENSE","stage/icon.svg","stage/icon.png","stage/protyle","stage/images"]) {
        fs.cpSync(path.join(source,item),path.join(out,item),{recursive:true,filter:exclude.copy});
    }
    const languages=path.join(out,"appearance/langs");
    fs.mkdirSync(languages,{recursive:true});
    for(const locale of fs.readdirSync(path.join(source,"appearance/langs"))) {
        if(!/^[a-zA-Z-]+\.json$/.test(locale)) continue;
        const json=JSON.parse(fs.readFileSync(path.join(source,"appearance/langs",locale),"utf8"));
        exclude.language(json);
        fs.writeFileSync(path.join(languages,locale),JSON.stringify(json));
    }
    fs.copyFileSync(path.join(__dirname,"bridge.js"),path.join(out,"bridge.js"));
    exclude.assets(out,source);
    // Never overlay an older distribution. Old chunks or provider images
    // must not survive a rebuild when their sources have been excluded.
    const previous=path.join(stage,"previous");
    if(fs.existsSync(target)) {
        if(!fs.lstatSync(target).isDirectory() ||
           !fs.readFileSync(path.join(target,desktop,"index.html"),"utf8").includes('src="/bridge.js"'))
            throw Error("Move the unrecognised renderer/dist directory aside before building");
        fs.renameSync(target,previous);
    }
    try { fs.renameSync(out,target); }
    catch(error) {
        if(fs.existsSync(previous))fs.renameSync(previous,target);
        throw error;
    }
    fs.rmSync(stage,{recursive:true});
    console.log(stats.toString({all:false,timings:true,errors:true,warnings:true,colors:false}).slice(-1500));
    console.log("Compiled",upstream.version,[...used].filter(n=>n.startsWith("src/")).length,"upstream modules");
});
