"use strict";
// Applied to the pinned SiYuan sources in memory, before ifdef-loader. Keep
// upstream registration and rendering for the other controls. A changed
// integration point must stop the build rather than drop an adjacent action.
const fs = require("node:fs");
const path = require("node:path");
const shortcuts = keymap => `delete ${keymap}?.general?.agentChat;
    delete ${keymap}?.general?.agentSend;
    delete ${keymap}?.editor?.general?.ai;
    delete ${keymap}?.editor?.general?.aiWriting;`;

module.exports = function exclude(file, source) {
    function replace(token, replacement="", count=1) {
        const parts = source.split(token);
        if (parts.length !== count+1) throw Error("Unexpected SiYuan declaration in " + file);
        source = parts.join(replacement);
    }
    function cut(begin, end, replacement="") {
        const first = source.indexOf(begin);
        const last = end ? source.indexOf(end, first+begin.length) : source.length;
        if (first < 0 || last < first || first !== source.lastIndexOf(begin)) {
            throw Error("Unexpected SiYuan section in " + file + " at " + begin);
        }
        source = source.slice(0, first) + replacement + source.slice(last);
    }
    // Restrict this to complete lines, including the exact indentation before
    // the closing brace. Never print any captured source in diagnostics.
    function remove(pattern, count=1) {
        const matches = source.match(pattern);
        if (!matches || matches.length !== count) throw Error("Unexpected SiYuan entries in "+file);
        source = source.replace(pattern, "");
    }

    switch (file) {
        case "protyle/util/compatibility.ts":
            replace("return window.siyuan.config.system.disabledFeatures?", 'return feature === "ai" || window.siyuan.config.system.disabledFeatures?');
            replace('right: ["outline", "backlink", "agent"]', 'right: ["outline", "backlink"]');
            break;
        case "constants.ts":
            cut('type: "agentChat",', 'type: "graph",');
            remove(/^ +(?:agentChat|agentSend|ai|aiWriting): \{default:.*$/gm,4);
            remove(/^ +public static readonly (?:SIYUAN_AGENT_NOTIFICATION|LOCAL_AGENT_PERMISSION_MODE|LOCAL_BUILTIN_AI\w+|DIALOG_AI\w+|MENU_AI)\b.*$/gm,10);
            break;
        case "config/tabs/secretsVariablesUi.ts":
            replace("Constants.DIALOG_AIPROVIDER", '"dialog-secret-variable"');
            break;
        case "boot/onGetConfig.ts":
            replace("correctHotkey(app);", shortcuts("window.siyuan.config.keymap")+"\n    correctHotkey(app);");
            break;
        case "config/tabs/keymapRuntime.ts":
            replace("window.siyuan.config.keymap = data;",shortcuts("data")+"\n    window.siyuan.config.keymap = data;");
            break;
        case "config/tabs/keymapUi.ts":
            cut("const agentSend = ", "rows.forEach(row => {");
            cut("return !(row.dataset.key === agentSend", "\n        }));", "return true;");
            break;
        case "util/hotKeyPolicy.ts":
            cut("RESERVED_KEYMAPS.has(hotkey) &&", ";", "RESERVED_KEYMAPS.has(hotkey)");
            break;
        case "layout/util.ts":
            cut("const DOCK_KEYS = ", "const initInternalDock = ");
            replace("ensureAgentChatDock(json);");
            // Preserve initInternalDock's old layout cleanup, even if disabledFeatures is absent.
            break;
        case "layout/dock/index.ts":
            cut('case "agentChat":','default:');
            replace(', "agentChat"]', ']');
            replace(' || type === "agentChat"', "", 2);
            break;
        case "config/entryVisibility/catalog.ts":
            remove(/^ +(?:node\("(?:ai|addToAgent|aiWriting|agentChat)",|\["agentChat",).*$/gm,5);
            break;
        case "config/setting/tabs.ts":
            cut("ai: setting.tab({","secretsVariables: setting.tab({");
            break;
        case "config/setting/sync.ts":
            cut('if (includes("ai")','if (includes("sync")');
            replace('"appearance", "ai", "sync"', '"appearance", "sync"');
            break;
        case "config/index.ts":
            replace('initialTab: TSettingTab = "editor") => {', 'initialTab: TSettingTab = "editor") => {\n    if (initialTab === "ai") initialTab = "editor";');
            remove(/^ +(?:const aiProvider =|if \(aiProvider === "chatgpt").*$/gm,4);
            replace(', options?: {aiProvider?: "chatgpt"}', '');
            break;
        case "config/setting/nativeWindow.ts":
            replace('aiProvider?: "chatgpt";');
            break;
        case "config/tabs/accountUi.ts":
            cut('key: "builtinAIHistory",','key: "accountPayment",');
            replace("restorePendingBuiltinAIRequests();");
            break;
        case "util/iOSPurchase.ts":
            cut("const AI_APP_STORE_EVENT =", "export const processIOSPurchaseResponse =");
            cut("interface AppStoreAIEvent {");
            break;
        case "command/insertCommands.ts":
            replace('"blockEmbed", "aiWriting", "database"', '"blockEmbed", "database"');
            remove(/^    if \(id === "aiWriting"\) \{\n[^\n]+\n    }$/gm,2);
            break;
        case "protyle/gutter/index.ts":
            remove(/^( +)if \([^\n]*(?:\n +)?!isDisabledFeature\("ai"\)\) \{[\s\S]*?^\1}$/gm,4);
            cut("export const addBlockToAgent =", undefined);
            break;
        case "protyle/hint/extend.ts":
            cut('...(isDisabledFeature("ai") ?', 'filter: [window.siyuan.languages.database', '{\n        ');
            break;
        case "protyle/hint/index.ts":
            // Never let an old slash command delete a selection.
            replace('range.deleteContents();\n                AIChat(protyle, nodeElement);');
            break;
        case "protyle/toolbar/defaults.ts":
            cut('key: "ai",', 'key: "separator_1",');
            break;
        case "protyle/toolbar/util.ts":
            cut('name: "ai",', 'name: "strong",');
            replace('isDisabledFeature("ai") && ["ai", "agentQuote"].includes(currentMenuItem.name)',
                '["ai", "agentQuote"].includes(typeof currentMenuItem === "string" ? currentMenuItem : currentMenuItem.name)');
            break;
        case "protyle/toolbar/index.ts":
            cut('const quote = this.element.querySelector<HTMLElement>(\'[data-type="agentQuote"]\')', 'const cloze = ');
            break;
        case "protyle/wysiwyg/keydown.ts":
            cut("if (!event.repeat && matchHotKey(window.siyuan.config.keymap.editor.general.ai,",
                "if (!event.repeat && matchHotKey(window.siyuan.config.keymap.editor.general.openInNewTab,");
            break;
        case "protyle/util/destroy.ts":
            replace("destroyAIEditor(protyle);");
            break;
        case "plugin/index.ts":
            remove(/^ +public agentCapabilities:.*$/gm);
            cut("public addAgentCapability(", "public addDock(");
            break;
        case "plugin/uninstall.ts":
            cut('runCleanup(plugin, "agent capability", () => {', 'runCleanup(plugin, "flashcard type"');
            break;
        case "search/menu.ts":
            remove(/^    if \(!isDisabledFeature\("ai"\) && window.siyuan.config.ai.embedding.enabled\) \{[\s\S]*?^    }$/gm,2);
            break;
        case "search/spread.ts":
            replace(' && (isDisabledFeature("ai") || !window.siyuan.config.ai.embedding.enabled)');
            break;
        case "search/util.ts":
        case "mobile/menu/search.ts":
            if (file === "search/util.ts") {
                remove(/^        case 4:\n +methodTip = window.siyuan.languages.semanticSearch;\n +methodIcon = "Sparkles";\n +break;$/gm);
                replace("switch (method) {", "switch (method === 4 ? 0 : method) {");
                cut("method: searchData ? searchData.method : (localData.method === 4", "\n",
                    "method: searchData ? (searchData.method === 4 ? 0 : searchData.method) : (localData.method === 4 ? 0 : localData.method),");
            } else {
                replace(' && (isDisabledFeature("ai") || !window.siyuan.config.ai.embedding.enabled)');
            }
            replace('const endpoint = requestConfig.method === 4 ? "/api/search/semanticSearchBlock" : ',
                'if (requestConfig.method === 4) requestConfig.method = 0;\n            const endpoint = ');
            replace("abortable: requestConfig.method !== 4,", "abortable: true,");
            break;
        case "asset/imageOCRAvailability.ts":
            cut("const ai = local &&", "return {text, local, ai};");
            replace("return {text, local, ai};", "return {text, local};");
            break;
        case "menus/imageOCRMenu.ts":
            replace('availability.local && window.siyuan.config.ocr?.provider !== "ai"', "availability.local");
            remove(/^ +(?:aiAvailable|runAI):.*$/gm,2);
            break;
        case "menus/declarations/imageOCRMenu.ts":
            remove(/^ +(?:aiAvailable|runAI):.*$/gm,2);
            cut("const aiLabel = ", "\n            });");
            replace(" && !context.aiAvailable");
            cut('}, {\n        id: "reAIOCR",', '}],');
            break;
        case "config/ocr.ts":
            cut('}).slot({\n        key: "ocrAIModel"', '});\n    const thresholds =');
            replace('"PaddleOCR", "AI",', '"PaddleOCR",');
            replace('const isAI = provider === "ai";');
            cut("const managedModels =", "const providerOptions =");
            cut("const hasManaged =", "return providers.map");
            replace("[...data.providers].sort", 'data.providers.filter(p => p.id === "tesseract" || p.id === "paddleocr").sort');
            replace('provider.id === "ai" ? "AI" : ');
            replace(' || (hasManaged && provider.id === "ai")');
            cut("const aiModelOptions =", "const updateForm =");
            cut("if (!objEquals(previous.aiModels,", "provider.value = data.config.provider;");
            cut('root.querySelector<HTMLSelectElement>("#ocrReasoningEffort").innerHTML', "updateForm(data);");
            cut("window.addEventListener(AI_CONFIG_CHANGED_EVENT,", "const saveConfig =");
            cut('if (target.id === "ocrProvider" && target.value === "ai"', "await saveConfig();", "updateControls();\n        ");
            replace("unwatchAccount();");
            source = source.replace(/^.*"#ocr(?:AIModel|ReasoningEffort)".*$/gm,"");
            break;
        case "boot/globalEvent/click.ts":
        case "boot/globalEvent/mousemove.ts":
            remove(/^ +!?hasClosestByClassName\(.*"protyle-hint--agent-overlay"\).*$/gm);
            break;
        case "protyle/header/documentTitleKeys.ts":
            replace('"newContentFile", "ai", "aiWriting", "attr"', '"newContentFile", "attr"');
            break;
        case "mobile/util/liteSlashMenu.ts":
            cut('if (content.querySelector(\'[data-type="agent-skill"]\'))', "const uploads =");
            break;
        case "mobile/util/keyboardToolbar.ts":
            cut("const previousContainer = lastAndroidBoundedSelection?.container;", "const protyle = getCurrentEditor()?.protyle;");
            cut('if (container.classList.contains("agent-chat__body"))', "\n    androidMovingSelectionEndpoint = undefined;");
            cut('if (name === "agentQuote")', 'if (name === "quickMakeCard")');
            cut('if (type === "agentQuote")', 'if (type === "undo")');
            remove(/^ +\$\{isDisabledFeature\("ai"\).*$/gm);
            break;
        case "mobile/util/MobileBackFoward.ts":
            cut('} else if (window.siyuan.mobile.agentChatController', '} else if (document.getElementById("model")');
            break;
        case "mobile/util/mobileBottomBarConfig.ts":
            replace('    "agent",');
            break;
        case "protyle/lite/mobileToolbar.ts":
            cut('const agentPanel = ', 'return owner.lite ?');
            break;
        case "assets/scss/base.scss":
            remove(/^@use "business\/(?:skill|memory)-manager" as \*;.*$/gm,2);
            break;
        case "dialog/progress.ts":
            replace('id = data.data?.scope === "ai" ? "progress-ai" : "progress"', 'id = "progress"');
            break;
        case "assets/scss/business/_config.scss":
            cut(".config-chatgpt__actions,", ".workspace-storage {");
            remove(/^  &-(?:ai-provider|agent-capability|agent-user-skills)__view.*,$/gm,6);
            cut("  &-agent-user-skills {", "  &-entry-visibility {");
            cut(".config-ai-wallet {");
            break;
        // The bundled PDF reader enables a fake image-description model in
        // debug builds. Keep its ordinary alt text, search and annotations.
        case "asset/pdf/app.js":
            replace("ExternalServices, initCom, MLManager", "ExternalServices, initCom");
            cut("import {\n    ImageAltTextSettings,", "import {LinkTarget,");
            cut('            if (typeof PDFJSDev === "undefined" || PDFJSDev.test("TESTING")) {\n                if (AppOptions.get("enableFakeMLManager"))',
                "// Ensure that the `L10n`-instance", "        }\n\n        ");
            cut("if (\n            this.mlManager &&", "if (appConfig.documentProperties)");
            cut('if (AppOptions.get("enableAltText"))', 'this.secondaryToolbar = new SecondaryToolbar(');
            cut("function onImageAltTextSettings()", "function onFindFromUrlHash(");
            remove(/^ +enable(?:FakeMLManager|GuessAltText|AltText): x =>.*$/gm,3);
            remove(/^ +eventBus.on\("imagealttextsettings".*$/gm);
            break;
        case "asset/pdf/viewer.js":
            cut("imageAltTextSettingsButton: element.", "documentPropertiesButton: element.");
            cut("newAltTextDialog: {", "annotationEditorParams: {");
            break;
        case "asset/pdf/genericcom.js":
            cut("class MLManager {", "export { ExternalServices, initCom, MLManager, Preferences };");
            replace("initCom, MLManager, Preferences", "initCom, Preferences");
            break;
        case "asset/pdf/secondary_toolbar.js":
            cut("element: options.imageAltTextSettingsButton,", "element: options.documentPropertiesButton,");
            break;
        case "asset/pdf/app_options.js":
            cut('"enableAltTextModelDownload",', '"enableAutoLinking",');
            cut('"enableGuessAltText",', '"enableHighlightFloatingButton",');
            cut('"enableFakeMLManager",', 'kind: OptionKind.VIEWER,', '"enableFakeMLManager",\n          {\n            value: false,\n            ');
            cut('"enableNewAltTextWhenAddingImage",', 'kind: OptionKind.VIEWER + OptionKind.PREFERENCE,',
                '"enableNewAltTextWhenAddingImage",\n    {\n      value: false,\n      ');
            break;
        case "assets/scss/main/_main.scss":
            replace("  &.sy__agentChat,");
            break;
        case "assets/scss/util/_tokens.scss":
            remove(/^  "--agent-code-pad".*$/gm);
            break;
        default:
            return source;
    }
    return source.replace(/^import [^\n]+ from "[^"]*\/(?:ai\/[^"]+|layout\/dock\/agent\/[^"]+|asset\/imageAIOCR)";\r?$/gm,"");
};

// These are shared with ordinary document, backlink, database and notebook
// controls. Their identifiers are historical and do not represent actions.
const shared = new Set([
    "agentCatNotebook", "agentCatDoc", "agentCatBlock", "agentCapabilitiesUnavailable",
    "noProviderConfigured", "testConnection", "testConnectionTesting", "testConnectionFail",
    "testConnectionSuccess", "testConnectionFailMsg",
]);
const dedicated = [
    /^(?:ai(?:[A-Z]|$)|builtinAI|chatGPT|openAI|agent(?:[A-Z]|$)|addToAgent|addAi|decision[A-Z])/,
    /^(?:mcp[A-Z]|configGroup(?:Rerank|Mcp|Embedding)|embedding[A-Z]|rerank[A-Z]|semanticSearch|reasoningEffort)/,
    /^(?:ocrAIModel|ocrReasoningEffort|performAIOCR|reAIOCR|retryFailedEmbedding|rebuildEmbeddingIndex)/,
    /^(?:tokenCat|tokenUsage|modelContextLength|fetchAvailableModels|testConnection|no(?:McpServer|Model|Provider)Configured)/,
    /^(?:selectModel|defaultModel|clearContext|clearContextSucc|api(?:Type|Key|Endpoint|Timeout|Proxy|Model|Dimensions|Concurrency|BatchSize|MaxTokens|Temperature|MaxContexts|BaseURL|UserAgent|Version|Provider)(?:[A-Z].*)?)$/,
];
const messages = [352,379,412,413,414,415,416,417,418,419,448,449,450,451,452,453,454,455,456,457,458,459,466,467,468,470,471,480];

module.exports.language = function language(json) {
    for (const key of Object.keys(json)) {
        if (!shared.has(key) && dedicated.some(pattern => pattern.test(key))) delete json[key];
    }
    // Preserve numeric IDs: the upstream dictionary is an object, not a list.
    if (json._kernel) for (const id of messages) delete json._kernel[id];
    const zh = json.agentCatNotebook === "笔记本";
    const neutral = {
        slogan: json.siyuanNote,
        ocrProviderTip: "Tesseract / PaddleOCR",
        ocrAutoTip: zh ? "仅处理尚无 OCR 结果的普通笔记本图片" :
            "Only process unencrypted notebook images without OCR results.",
        encryptedNotebookRiskTip: zh ?
            "忘记主密码则内容无法恢复。加密笔记本解锁后，插件、API 等均能读取其中内容。" :
            "A lost master password cannot be recovered. Plugins and APIs can read an unlocked notebook.",
        secretsTip: zh ? "密钥值加密存储。请限制允许访问的主机。" :
            "Secret values are encrypted. Limit the allowed hosts.",
        variablesTip: zh ? "变量以明文存储，请勿填写密钥。" :
            "Variables are stored in plain text. Do not enter secrets.",
    };
    for (const [key, value] of Object.entries(neutral)) {
        if (key in json && value) json[key] = value;
    }
    return json;
};

// fs.cpSync filter. A clean webpack output directory is required each build.
module.exports.copy = source => !/(?:^|[\\/])stage[\\/]images[\\/]ai-providers(?:[\\/]|$)/.test(source);
// Sass resolves @use internally and may skip webpack's pre-loader on partials.
// Filter only the dedicated selectors, retaining e.g. shared settings groups.
module.exports.css = function css(source, postcss) {
    const sheet = postcss.parse(source);
    const dedicated = /\.(?:config-(?:chatgpt|ai-|agent-)|sy__agentChat|skill-manager|memory-manager)/;
    sheet.walkRules(rule=>{
        if (!dedicated.test(rule.selector)) return;
        const rest = rule.selectors.filter(s=>!dedicated.test(s));
        if (rest.length) rule.selectors = rest;
        else rule.remove();
    });
    return sheet.toString();
};

module.exports.assets = function assets(out, app = path.join(require("./prepare.cjs").checkout,"app")) {
    const icons = path.join(out,"appearance/icons/litheness/icon.js");
    const stat = fs.lstatSync(icons);
    if (!stat.isFile() || stat.nlink !== 1) throw Error("Expected a copied icon file");
    const source = fs.readFileSync(icons,"utf8");
    const symbol = /<symbol id="iconSparkles"[^>]*>[\s\S]*?<\/symbol>/g;
    if (source.match(symbol)?.length !== 1) throw Error("Unexpected SiYuan icon definitions");
    fs.writeFileSync(icons,source.replace(symbol,""));
    const postcss = require("node:module").createRequire(path.join(app,"package.json"))("postcss");
    const desktop = path.join(out,"stage/build/desktop");
    for (const name of fs.readdirSync(desktop)) {
        if (!/^base\.[a-f0-9]+\.css$/.test(name)) continue;
        const file = path.join(desktop, name);
        const info = fs.lstatSync(file);
        if (!info.isFile() || info.nlink !== 1) throw Error("Expected compiled CSS");
        const before = fs.readFileSync(file,"utf8");
        const after = module.exports.css(before,postcss);
        if (before !== after) fs.writeFileSync(file,after);
    }
};
