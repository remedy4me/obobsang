"use strict";
// Loader hook before ifdef-loader. Keep BROWSER=true everywhere, including the
// upstream permission checks. Only the desktop chrome needs the native host.
const adapter = JSON.stringify(require.resolve("./window.js"));

module.exports = function platform(file, source) {
    function patch(before, after) {
        if (source.split(before).length !== 2) {
            throw Error("Unexpected SiYuan window integration point in " + file + ": " + before);
        }
        source = source.replace(before, () => after);
    }

    switch (file) {
        case "boot/onGetConfig.ts":
            patch('document.querySelector(".toolbar").classList.add("toolbar--browser");',
                "mount(initWindowControls, applyWindowState);");
            // The original imports are inside #if !BROWSER. Move just these two.
            patch('import {applyWindowState, initWindowControls} from "./windowControls";', "");
            source = 'import {applyWindowState, initWindowControls} from "./windowControls";\n' +
                'import {mount} from ' + adapter + ';\n' + source;
            break;
        case "boot/windowControls.ts":
            // Use the actual button markup, labels, disabled handling and state
            // transitions. No Electron overlay or macOS traffic light offsets.
            patch('import {ipcRenderer} from "electron";', 'import {send} from ' + adapter + ';');
            patch('import {Constants} from "../constants";', "");
            patch('import {setToolbarLeftMac} from "../util/functions";', "");
            patch('setToolbarLeftMac(window.siyuan.storage[Constants.LOCAL_ZOOM]);', "");
            patch('import {initWindowControlsOverlay} from "./windowControlsOverlay";', "");
            patch('if (initWindowControlsOverlay(container)) return;', "");
            for (const action of ["minimize", "maximize", "restore"]) {
                patch('ipcRenderer.send(Constants.SIYUAN_CMD, "' + action + '");', 'send("' + action + '");');
            }
            break;
        case "protyle/util/compatibility.ts":
        case "util/assets.ts":
            // Both startup and a theme change write the CSS platform marker.
            patch('setAttribute("data-frontend", getFrontend())', 'setAttribute("data-frontend", "desktop")');
            break;
        case "layout/tabUtil.ts":
            // WebKitGTK has no -webkit-app-region. Use the same layout test
            // and the same filler span so narrow tabs still get the fallback gap.
            patch('(dragElement.style as CSSStyleDeclarationElectron).WebkitAppRegion = "drag";',
                'dragElement.setAttribute("data-obobsang-drag", "");');
            patch('(dragElement.style as CSSStyleDeclarationElectron).WebkitAppRegion = "";',
                'dragElement.removeAttribute("data-obobsang-drag");');
            patch('style.getPropertyValue("-webkit-app-region") === "drag"',
                'element.hasAttribute("data-obobsang-drag")');
            break;
    }
    return source;
};
