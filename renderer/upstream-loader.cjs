// Only transform the build in memory. No changes to the SiYuan checkout.
module.exports = function edit(source) {
    const file=this.resourcePath.replaceAll("\\","/").split("/src/").at(-1);
    source = require("./no-ai.cjs")(file, source);
    source = require("./platform.cjs")(file, source);
    source = require("./workspace.cjs")(file, source);
    if(file==="assets/scss/base.scss") {
        return source.replace(/^@use "business\/ai_(?:editor|agent)" as \*;.*$/gm,"");
    }
    if (file==="index.ts") {
        const saves=JSON.stringify(require.resolve("./saves.js"));
        if(source.split("window.siyuan.isReady = true;").length!==2)
            throw Error("SiYuan startup hook changed");
        source=`import {installSaves} from ${saves};
            import {Dialog as SaveDialog} from "./dialog";
            import {confirmDialog as confirmSave} from "./dialog/confirmDialog";
            import {getAllEditor as saveEditors} from "./layout/getAll";
            import {exportLayout as exportSaveLayout} from "./layout/util";
            import {flushSettingSaves, settingSaveFailures} from "./config/setting/pending";
        `+source.replace("window.siyuan.isReady = true;",`
            window.siyuan.isReady = true;
            installSaves({Dialog:SaveDialog, confirmDialog:confirmSave, showMessage,
                getAllEditor:saveEditors, exportLayout:exportSaveLayout, flushSettingSaves, settingSaveFailures});
        `);
        source=source.replace(/^\s*restorePendingBuiltinAIRequests\(\);/gm,"")
            .replace(/^\s*import \{restorePendingBuiltinAIRequests\}.*$/gm,"")
            .replace(/!isChromeBrowser\(\)/g,"false");
    }
    if (file==="protyle/render/av/render.ts") {
        source=source.replace(" : fetchAVRender({"," : fetchAVRender({obobsangSession:protyle.id,");
    }
    if (file==="protyle/render/av/groups.ts") {
        source=source.replaceAll('fetchSyncPost("/api/av/setAttrViewGroup", {',
            'fetchSyncPost("/api/av/setAttrViewGroup", {obobsangSession:options.protyle.id,');
    }
    if (file==="protyle/render/av/row.ts" || file==="protyle/render/av/gallery/item.ts") {
        source=source.replace('fetchPost("/api/av/getAttributeViewAddingBlockDefaultValues", {',
            'fetchPost("/api/av/getAttributeViewAddingBlockDefaultValues", {obobsangSession:options.protyle.id,');
    }
    if (file==="protyle/render/av/rowSort.ts") {
        source=source.replace('fetchPost("/api/av/getAttributeViewRowSort", {',
            'fetchPost("/api/av/getAttributeViewRowSort", {obobsangSession:protyle.id,');
    }
    if (file==="protyle/util/paste.ts") {
        source=source.replace("files = event.clipboardData.files;",`
            files = event.clipboardData.files;
            if (event.isTrusted && !files?.length && !textHTML && !textPlain && !siyuanHTML &&
                !protyle.disabled && !isProtyleUploadDisabled(protyle)) {
                const pasted = await window.obobsangPasteImage();
                if (pasted) {
                    if (!isPasteInsertPositionAvailable()) return;
                    files = [pasted];
                }
            }`);
    }
    if (file==="protyle/upload/index.ts") {
        source=source.replace("const xhr = new XMLHttpRequest();",
            "const xhr = new window.obobsangUpload(protyle.id);");
    }
    if (file==="protyle/index.ts") {
        source=source.replaceAll('fetchPost("/api/filetree/getDoc", getDocParam,',
            'fetchPost("/api/filetree/getDoc", {...getDocParam, obobsangSession: this.protyle.id},');
        // A restored tab loads its initial snapshot via getDocByScroll, not getDoc.
        const restored='if (savedScroll) {\n            getDocByScroll({';
        if(source.split(restored).length!==2)throw Error("SiYuan initial scroll restore hook changed");
        source=source.replace(restored,restored+'\n                obobsangBindSession: true,');
    }
    if (file==="protyle/scroll/saveScroll.ts") {
        const options='export const getDocByScroll = (options: {';
        const request='fetchPost("/api/filetree/getDoc", params,';
        if(source.split(options).length!==2 || source.split(request).length!==2)
            throw Error("SiYuan scroll document hook changed");
        source=source.replace(options,options+'\n    obobsangBindSession?: boolean;')
            .replace(request,'fetchPost("/api/filetree/getDoc", options.obobsangBindSession ? {...params, obobsangSession: options.protyle.id} : params,');
    }
    if (file==="layout/Model.ts") {
        source=source.replace("new WebSocket(","new window.obobsangSocket(");
    }
    if(file==="boot/startupRead.ts") {
        source=source.replace("request: typeof fetch = fetch","request: typeof fetch = window.obobsangRequest");
    }
    return source;
};
