// Compiled into the QuickJS worker, never evaluated in the WebView. Storage
// names are logical keys only. The parent owns the installation and version.
(async function run(source, options, selected, snapshot, selection, {settings, settingsHost, panel, panelHost, menu, eventHost}) {
    const form = settingsHost(settings);
    if(menu!=null && (settings!=null || panel!=null || selected!=null || selection==null))throw Error("Conflicting actions");
    const events=eventHost(menu);
    if (settings != null) {
        if (selected != null || selection != null) throw Error("Conflicting actions");
        // Only the dedicated settings worker can create inert form controls.
        globalThis.document = Object.freeze({createElement:form.createElement});
        globalThis.Option = form.Option;
    }
    const commands = [];
    const messages = [];
    const output = JSON.stringify;
    const parse = JSON.parse;
    const opts = parse(options);
    const files = Object.assign(Object.create(null), parse(snapshot));
    // Only an explicit final click may propose data changes. Initialization,
    // reconstructed previous clicks and cleanup have no persistence grant.
    const proposed=panel==null ? null : Object.assign(Object.create(null),parse(snapshot));
    let recording=false;
    const ui=panelHost(opts.name,panel,value=>{recording=value;if(value)messages.length=0;});
    if(panel!=null){
        if(selected!=null || selection!=null || settings!=null) throw Error("Conflicting actions");
        globalThis.document=ui.document;
    }
    const keys = Object.keys;
    const entries = Object.entries;
    let disposed = false;

    const error = (code,msg) => ({code,msg,data:null});
    const ok = () => ({code:0,msg:"",data:null});
    // QuickJS has no browser TextEncoder. Count UTF-8 bytes and reject lone
    // surrogates, including those escaped by JSON.stringify.
    function bytes(text) {
        // Avoid allocating a JS string for each code point of large ASCII
        // values. Non-ASCII inputs still go through surrogate validation.
        if (text.length >= 64 && !/[^\x00-\x7f]/.test(text)) return text.length;
        let size = 0;
        for (const ch of text) {
            const code = ch.codePointAt(0);
            if (code >= 0xd800 && code <= 0xdfff) throw error(400,"Invalid Unicode");
            size += code < 128 ? 1 : code < 2048 ? 2 : code < 65536 ? 3 : 4;
        }
        return size;
    }
    // SiYuan's normalizeStoragePath clamps '..' at the plugin root. Retain
    // the original spelling only in the instance cache, as the SDK does.
    function keyFor(name) {
        if (disposed) throw error(410,"Plugin lifecycle has ended");
        const invalid = error(400,"Invalid storage name");
        if (typeof name !== "string" || name.length > 1024 || /[:\x00-\x1f\x7f-\x9f]/.test(name)) throw invalid;
        const parts = [];
        for (const part of name.replace(/\\/g,"/").split("/")) {
            if (part === "..") parts.pop();
            else if (part && part !== ".") {
                if (["__proto__","prototype","constructor"].includes(part)) throw invalid;
                parts.push(part);
            }
        }
        const path = parts.join("/");
        if (!path || bytes(path) > 240) throw invalid;
        return path;
    }
    function checkJSON(value,depth = 0) {
        if (typeof value === "string") bytes(value);
        if (!value || typeof value !== "object") return;
        if (depth >= 32) throw error(400,"JSON too deep");
        for (const [key,item] of entries(value)) {
            bytes(key);
            checkJSON(item,depth+1);
        }
    }
    function serialize(data) {
        let raw;
        try {
            raw = output(data, (_,v) => {
                if (typeof v === "number" && !Number.isFinite(v)) throw error(400,"Invalid number");
                return v;
            });
            if (typeof raw !== "string") throw error(400,"Invalid JSON");
        } catch {
            throw error(400,"Invalid JSON");
        }
        const length = raw.length > 65536 ? raw.length : bytes(raw);
        if (length > 65536) throw error(400,"Value too large");
        checkJSON(parse(raw));
        return {raw, length};
    }
    let size = 0;
    for (const [key,raw] of entries(files)) size += bytes(key) + bytes(raw);
    const showMessage = text => {
        if (messages.length >= 32) throw Error("Too many messages");
        messages.push(String(text).slice(0, 2048));
        return String(messages.length);
    };
    class Plugin {
        constructor(options) {
            this.app = options.app;
            this.eventBus = new events.EventBus();
            Object.defineProperty(this,"name",{value:opts.name,writable:false});
            this.displayName = options.displayName;
            this.i18n = options.i18n;
            this.commands = [];
            this.data = {};
        }
        onload() {}
        onLayoutReady() {}
        onunload() {}
        openSetting() { this.setting?.open(this.displayName || this.name); }
        async loadData(name) {
            const path = keyFor(name);
            if (files[path] !== undefined) this.data[name] = parse(files[path]);
            else if (!Object.hasOwn(this.data,name) || this.data[name] === undefined) this.data[name] = "";
            return this.data[name];
        }
        async saveData(name,data) {
            const path = keyFor(name);
            const {raw, length} = serialize(data);
            const prior = files[path];
            if (prior === undefined && keys(files).length >= 128) throw error(400,"Too many storage keys");
            const next = size + length + (prior === undefined ? bytes(path) : -bytes(prior));
            if (next > 262144) throw error(400,"Plugin data quota exceeded");
            this.data[name] = data;
            files[path] = raw;
            if(recording)proposed[path]=raw;
            size = next;
            return ok();
        }
        async removeData(name) {
            const path = keyFor(name);
            delete this.data[name];
            if(recording)delete proposed[path];
            if (files[path] !== undefined) {
                size -= bytes(path) + bytes(files[path]);
                delete files[path];
            }
            return ok();
        }
        addTopBar(options) { return ui.addTopBar(options); }
        removeTopBar(id) { return ui.removeTopBar(id); }
        addTab(options) { return ui.addTab(options); }
        addDock(options) { return ui.addDock(options); }
        removeDock(id) { return ui.removeDock(id); }
        addIcons() {} // Never expose plugin-supplied SVG.
        addCommand(command) {
            if (disposed) return;
            const key = command.langKey;
            const editor=typeof command.editorCallback==="function";
            const scoped=editor || command.fileTreeCallback || command.dockCallback || command.globalCallback;
            const generic=typeof command.callback==="function" || typeof command.globalCallback==="function" ||
                (!scoped && typeof command.execute==="function");
            // Commands scoped exclusively to a file tree or dock cannot run here.
            if (!generic && !editor && (command.fileTreeCallback || command.dockCallback)) return;
            if (typeof key !== "string" || !key || key.length > 128 ||
                (!generic && !editor) || commands.length >= 100 ||
                commands.some(item => item.key === key)) throw Error("Unsupported command");
            if (typeof command.hotkey !== "string") command.hotkey = "";
            command.customHotkey = command.hotkey;
            commands.push({key, generic, editor, command});
            this.commands.push(command);
        }
    }
    // Only the selected string is shared by default. An explicit full-block
    // menu can additionally receive that one block ID and type.
    let replacement = null;
    let editor, context;
    let allowed = false, reading = false;
    let checking = false;
    const insertContent = options => {
        if (!allowed) return {status:"no-editor"};
        const {data, dataType="markdown",editor:target,range} = options || {};
        if (typeof data !== "string" || !["markdown","html"].includes(dataType)) throw TypeError("Invalid content");
        if (target != null && target !== editor) return {status:"no-editor"};
        if (range != null && range !== context.range) return {status:"invalid-range"};
        if (data === "") return {status:"empty-content"};
        let value = data;
        if (dataType==="html") {
            // Plain HTML text only. No elements, attributes or rendering.
            if (data.includes("<")) return {status:"unsupported-content"};
            value=data.replace(/&(amp|quot|apos|lt|gt|#39);/g,(_,key)=>({
                amp:"&",quot:'"',apos:"'",lt:"<",gt:">","#39":"'"
            })[key]);
        }
        replacement = (replacement ?? "") + value;
        if (replacement.length > 65536) throw Error("Editor output too large");
        return {status:"inserted"};
    };
    const api = Object.freeze({Plugin,EventBus:events.EventBus,Setting:form.Setting,Menu:ui.Menu,openTab:ui.openTab,showMessage,getFrontend:() => "desktop",
        getActiveEditor:() => (allowed || reading) ? editor : undefined,insertContent});
    if (selection !== null && selection !== undefined) {
        const text = () => (allowed || reading) && replacement === null ? selection : "";
        const erase = () => { if (allowed && replacement===null) replacement=""; };
        const range = Object.freeze({
            toString:text, get collapsed() {return checking ? selection.length===0 : !text();},
            deleteContents:erase,
        });
        const snapshot = Object.freeze({
            toString:text, get isCollapsed() {return !text();},
            rangeCount:1, getRangeAt(index) {if (index!==0) throw RangeError();return range;},
            deleteFromDocument:erase,
        });
        const getSelection = () => (allowed || reading) ? snapshot : null;
        globalThis.getSelection = getSelection;
        const document = Object.freeze({getSelection});
        globalThis.document = document;
        globalThis.window = Object.freeze({getSelection,document});
        const protyle={toolbar:Object.freeze({range}),disabled:false};
        editor = Object.freeze({
            protyle,
            insert(html,isBlock=false) {
                if (isBlock) throw Error("Block insert unavailable");
                const {status}=insertContent({data:html,dataType:"html"});
                if (status!=="inserted" && status!=="empty-content") throw Error("Only plain text supported");
            }
        });
        protyle.model=Object.freeze({editor});
        Object.freeze(protyle);
        context = Object.freeze({source:"commandPanel",focus:"editor",protyle,range});
    }
    const require = name => {
        if (name !== "siyuan") throw Error("Module unavailable");
        return api;
    };
    const module = {exports:{}};
    const entry = new Function("require","module","exports",source);
    entry(require,module,module.exports);
    const Type = module.exports.default || module.exports;
    if (!(Type.prototype instanceof Plugin)) throw Error("Not a SiYuan plugin");
    const plugin = new Type({...opts,app:Object.freeze({})});
    await plugin.onload?.();
    await plugin.onLayoutReady?.();
    const fields = await form.run(plugin);
    const general=Object.freeze({source:"commandPanel",focus:"global",
        protyle:undefined,range:undefined,fileTree:undefined,dock:undefined});
    function matches(command,key,ctx) {
        const predicate=command[key];
        if (predicate==null) return true;
        if (typeof predicate==="boolean") return predicate;
        if (typeof predicate!=="function") throw Error("Invalid command predicate");
        // A predicate on the authorized action may test collapsed state,
        // but the content and mutation API stay sealed until dispatch.
        checking=true;
        let result;
        try { result=predicate.call(command,ctx); }
        finally { checking=false; }
        if (typeof result!=="boolean") throw Error("Expected a synchronous command predicate");
        return result;
    }
    const list = [];
    let action;
    if(settings==null && panel==null && menu==null) for (const item of commands) {
        const {key,editor,generic,command}=item;
        const chosen = key===selected;
        // Editor-only predicates are deferred until an authorized invocation.
        // The ordinary command panel gets no document or selection.
        const check = context ? chosen : generic;
        const visible = !check || matches(command,"when",context || general);
        if (!visible && !editor) continue;
        const enabled = visible && (!check || matches(command,"enabled",context || general));
        const label = String(command.langText || plugin.i18n[key] || key).slice(0,256);
        list.push({key,label,editor,generic:generic && visible,enabled});
        if(chosen && enabled) action=item;
    }
    if (selected != null) {
        if (!action) throw Error("Command unavailable");
        const command = action.command;
        if (context) {
            if (!action.editor) throw Error("Not an editor command");
            allowed=true;
            try {
                if (typeof command.execute==="function") await command.execute.call(plugin,context);
                else await command.editorCallback.call(plugin,context.protyle,context);
            } finally {allowed=false;}
        } else {
            if (!action.generic) throw Error("Editor grant required");
            const callback=command.execute || command.callback || command.globalCallback;
            await callback.call(plugin,general);
        }
    }
    let screen;
    if(menu!=null){
        let prepared;
        reading=true;
        try{prepared=events.prepare(plugin.eventBus,context,ui);}
        finally{reading=false;}
        screen=prepared.screen;
        if(prepared.click){
            messages.length=0;
            allowed=true;
            try{await prepared.click();}
            finally{allowed=false;}
        }
    }else screen=await ui.run();
    await plugin.onunload?.();
    disposed = true;
    return output({__proto__:null,commands:list,messages,files:proposed || files,replacement,settings:fields,panel:screen});
})
