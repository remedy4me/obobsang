// Only transform the build in memory. No changes to the SiYuan checkout.
module.exports = function edit(source) {
    const file=this.resourcePath.replaceAll("\\","/").split("/src/").at(-1);
    if(file==="assets/scss/base.scss") {
        return source.replace(/^@use "business\/ai_(?:editor|agent)" as \*;.*$/gm,"");
    }
    if (file==="index.ts") {
        source=source.replace(/^\s*restorePendingBuiltinAIRequests\(\);/gm,"")
            .replace(/^\s*import \{restorePendingBuiltinAIRequests\}.*$/gm,"")
            .replace(/!isChromeBrowser\(\)/g,"false");
    }
    if (file==="protyle/index.ts") {
        source=source.replaceAll('fetchPost("/api/filetree/getDoc", getDocParam,',
            'fetchPost("/api/filetree/getDoc", {...getDocParam, obobsangSession: this.protyle.id},');
    }
    if (file==="layout/Model.ts") {
        source=source.replace("new WebSocket(","new window.obobsangSocket(");
    }
    if(file==="boot/startupRead.ts") {
        source=source.replace("request: typeof fetch = fetch","request: typeof fetch = window.obobsangRequest");
    }
    return source;
};
