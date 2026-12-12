// node renderer/window.test.cjs [path/to/SiYuan/app] after renderer/prepare.cjs
"use strict";
const assert = require("node:assert/strict");
const {readFileSync} = require("node:fs");
const {createRequire} = require("node:module");
const {join, resolve} = require("node:path");
const vm = require("node:vm");
const platform = require("./platform.cjs");
const app = resolve(process.argv[2] || join(require("./prepare.cjs").checkout, "app"));
const from = createRequire(join(app, "package.json"));
const parse = from("ifdef-loader/preprocessor").parse;
const {transformSync} = createRequire(from.resolve("esbuild-loader"))("esbuild");

function compile(file) {
    const src = readFileSync(join(app, "src", file), "utf8");
    const patched = parse(platform(file, src), {BROWSER:true, MOBILE:false});
    const {code} = transformSync(patched, {loader:"ts", target:"es6", format:"cjs"});
    assert.doesNotMatch(code, /require\("electron"\)/);
    return code;
}

assert.match(compile("boot/onGetConfig.ts"), /\.mount\).*initWindowControls.*applyWindowState/);
assert.match(compile("layout/tabUtil.ts"), /hasAttribute\("data-obobsang-drag"\)/);
for (const file of ["protyle/util/compatibility.ts", "util/assets.ts"]) {
    assert.match(compile(file), /setAttribute\("data-frontend", "desktop"\)/);
}

const callbacks = new Map(), buttons = new Map(), commands = [];
const classes = new Set();
const bar = {dataset:{}};
let state = [false, false];
const controls = {
    replaceChildren: () => buttons.clear(),
    insertAdjacentHTML(_, html) {
        for (const [, id] of html.matchAll(/id="(\w+Window)"/g)) {
            const button = {classList:{contains:()=>false}, addEventListener: (_, fn) => button.click = fn};
            buttons.set("#" + id, button);
        }
    },
    querySelector: selector => buttons.get(selector),
};
const listen = (event, fn) => {
    assert(!callbacks.has(event), "duplicate " + event);
    callbacks.set(event, fn);
};
class Element {
    constructor(selector) { this.selector = selector; }
    matches(selector) { return selector.split(", ").includes(this.selector); }
}
const sandbox = vm.createContext({
    Element, console, exports:{}, module:{},
    window:{
        siyuan:{languages:{}}, addEventListener:listen, requestAnimationFrame:fn=>fn(),
        __TAURI__:{core:{invoke:async (name, {action}) => {
            assert.equal(name, "renderer_window");
            if (action === "state") return state;
            commands.push(action);
        }}},
    },
    document:{
        addEventListener:listen, querySelector:()=>bar,
        getElementById:id=>id === "windowControls" ? controls : null,
        body:{classList:{
            add:c=>classes.add(c), remove:c=>classes.delete(c),
            toggle:(c, enabled)=>enabled ? classes.add(c) : classes.delete(c),
        }},
    },
    require: id => {
        assert.equal(id, require.resolve("./window.js"));
        return sandbox.exports;
    },
});
vm.runInContext(readFileSync(join(__dirname, "window.js"), "utf8"), sandbox);
vm.runInContext(compile("boot/windowControls.ts"), sandbox);
const {initWindowControls, applyWindowState} = sandbox.module.exports;
const press = (selector, detail=1, button=0) => callbacks.get("mousedown")({
    target:new Element(selector), button, detail, preventDefault(){}, stopImmediatePropagation(){},
});
const tick = () => new Promise(resolve => setImmediate(resolve));
(async () => {
    for (let i=0;i<2;i++) sandbox.exports.mount(initWindowControls, applyWindowState);
    assert.equal(buttons.size, 4);
    buttons.get("#minWindow").click();
    buttons.get("#maxWindow").click();
    buttons.get("#restoreWindow").click();
    buttons.get("#closeWindow").click();
    press("#toolbar > #drag");
    press("#toolbar > .toolbar__window-gap", 2);
    press(".body--toolbar-hide .layout-tab-bar--readonly .item--readonly > .fn__flex-1[data-obobsang-drag]");
    press("#barSearch");
    press("#toolbar > #drag", 1, 2);
    bar.dataset.topbarReordering = "true";
    press("#toolbar > #drag");
    assert.deepEqual(commands, ["minimize","maximize","restore","close","drag","toggle","drag"]);
    await tick();
    callbacks.get("blur")();
    assert(classes.has("body--blur"));
    state = [true, false];
    callbacks.get("focus")();
    await tick();
    assert.deepEqual([...classes], ["body--maximize"]);
    state = [false, true];
    callbacks.get("resize")();
    await tick();
    assert.deepEqual([...classes], ["body--fullscreen"]);
    console.log("Original SiYuan toolbar: controls, gestures and native window states passed");
})().catch(error => { console.error(error); process.exitCode = 1; });
