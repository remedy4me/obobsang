"use strict";
// Hook only the desktop renderer's original menu and title. The rest of the
// browser build retains its host capability checks and has no path API.
const adapter = JSON.stringify(require.resolve("./workspace.js"));

module.exports = function workspace(file, source) {
    function replace(before, after) {
        if (source.split(before).length !== 2) throw Error("Workspace integration point changed: " + file);
        source = source.replace(before, () => after);
    }

    switch (file) {
        case "menus/mainMenu.ts": {
            const first = source.indexOf("let workspaceSubMenu: IMenu[];");
            const end = source.indexOf("if (!isBrowser() || isInMobileApp()) {", first);
            if (first < 0 || end < 0 || !source.slice(first, end).includes("removeWorkspaceDirPhysically")) {
                throw Error("Unexpected desktop workspace menu");
            }
            replace(source.slice(first, end), "");
            replace('if (!isBrowser() || isInMobileApp()) {\n                        window.siyuan.menus.menu.append(new MenuItem({\n                            id: "workspaceList",',
                'if (workspaces) {\n                        window.siyuan.menus.menu.append(new MenuItem({\n                            id: "workspaceList",');
            replace("submenu: workspaceSubMenu,", "submenu: workspaceItems(workspaces, {openInputDialog, confirmDialog, showMessage, hideMessage, escapeHtml}),");
            replace('fetchPost("/api/system/getWorkspaces", {}, (response) => renderMenu(response.data));',
                "renderMenu(await workspaceList(showMessage));");
            source = 'import {workspaceItems, workspaceList} from ' + adapter +
                ';\nimport {hideMessage} from "../dialog/message";\n' + source;
            break;
        }
        case "boot/onGetConfig.ts":
            replace("    initBar(app);", "    await workspaceList(showMessage);\n    initBar(app);");
            source = 'import {workspaceList} from ' + adapter + ';\n' + source;
            break;
        case "util/processTitle.ts":
            replace("const dir = window.siyuan.config.system.workspaceDir;",
                "const dir = workspaceName() || window.siyuan.config.system.workspaceDir;");
            source = 'import {workspaceName} from ' + adapter + ';\n' + source;
            break;
    }
    return source;
};
