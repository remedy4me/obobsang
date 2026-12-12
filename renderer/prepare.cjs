// Materialize exactly the public SiYuan sources used by the desktop renderer.
// No branch checkout, untracked files or changes to the caller's Git clone.
"use strict";
const {execFileSync} = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const revision = "e92c59dc5665e3e0240fb75f64f70e0400f4861a";
const upstream = "https://github.com/siyuan-note/siyuan.git";
const work = path.join(__dirname, ".work");
const checkout = path.join(work, revision);
const inputs = [
    "app/src", "app/appearance", "app/stage/protyle", "app/stage/images",
    "app/stage/icon.svg", "app/stage/icon.png", "app/webpack.desktop.js",
    "app/package.json", "app/pnpm-workspace.yaml", "app/pnpm-lock.yaml",
    "app/scripts/preserve-watch-assets.js", "app/tsconfig.json", "kernel/av/lunar_calendar_data.json", "LICENSE"
];
function run(bin, args, cwd) {
    execFileSync(bin, args, {cwd, stdio:"inherit", env:{...process.env, ELECTRON_SKIP_BINARY_DOWNLOAD:"1"}});
}
function prepare(local, offline) {
    fs.mkdirSync(work, {recursive:true});
    let repo;
    if (local) {
        repo = fs.realpathSync(local);
    } else {
        repo = path.join(work,"source.git");
        if (!fs.existsSync(repo)) run("git", ["init","--bare",repo], work);
        try {
            execFileSync("git",["cat-file","-e",revision+"^{commit}"],{cwd:repo,stdio:"ignore"});
        } catch {
            if (offline) throw Error("No cached SiYuan commit. Supply the path to a local clone.");
            run("git",["fetch","--depth=1","--no-tags",upstream,revision],repo);
        }
    }
    const archive = path.join(work,revision+".tar");
    run("git",["--no-replace-objects","archive","--format=tar","--output="+archive,revision,...inputs],repo);
    fs.mkdirSync(checkout,{recursive:true});
    run("tar",["-xf",archive],checkout);
    fs.unlinkSync(archive);
    const app = path.join(checkout,"app");
    const args = ["install","--ignore-scripts","--frozen-lockfile",...(offline?["--offline"]:[])];
    if (process.platform==="win32") {
        // Fixed arguments only. Windows installs pnpm as a .cmd shim.
        run("cmd.exe",["/d","/c","pnpm",...args],app);
    } else run("pnpm",args,app);
    console.log("SiYuan",revision,"prepared");
}
if (require.main === module) {
    const args = process.argv.slice(2);
    prepare(args.find(v=>!v.startsWith("--")), args.includes("--offline"));
}
module.exports = {checkout,revision};
