// Compiled into the QuickJS worker, never evaluated in the WebView. Storage
// names are logical keys only. The parent owns the installation and version.
(async function run(source, options, selected, snapshot) {
    const commands = [];
    const messages = [];
    const output = JSON.stringify;
    const parse = JSON.parse;
    const opts = parse(options);
    const files = Object.assign(Object.create(null), parse(snapshot));
    const keys = Object.keys;
    const entries = Object.entries;
    let disposed = false;

    const error = (code,msg) => ({code,msg,data:null});
    const ok = () => ({code:0,msg:"",data:null});
    // QuickJS has no browser TextEncoder. Count UTF-8 bytes and reject lone
    // surrogates, including those escaped by JSON.stringify.
    function bytes(text) {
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
        if (raw.length > 65536 || bytes(raw) > 65536) throw error(400,"Value too large");
        checkJSON(parse(raw));
        return raw;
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
            Object.defineProperty(this,"name",{value:opts.name,writable:false});
            this.displayName = options.displayName;
            this.i18n = options.i18n;
            this.commands = [];
            this.data = {};
        }
        onload() {}
        onLayoutReady() {}
        onunload() {}
        async loadData(name) {
            const path = keyFor(name);
            if (files[path] !== undefined) this.data[name] = parse(files[path]);
            else if (!Object.hasOwn(this.data,name) || this.data[name] === undefined) this.data[name] = "";
            return this.data[name];
        }
        async saveData(name,data) {
            const path = keyFor(name);
            const raw = serialize(data);
            const prior = files[path];
            if (prior === undefined && keys(files).length >= 128) throw error(400,"Too many storage keys");
            const next = size + bytes(raw) + (prior === undefined ? bytes(path) : -bytes(prior));
            if (next > 262144) throw error(400,"Plugin data quota exceeded");
            this.data[name] = data;
            files[path] = raw;
            size = next;
            return ok();
        }
        async removeData(name) {
            const path = keyFor(name);
            delete this.data[name];
            if (files[path] !== undefined) {
                size -= bytes(path) + bytes(files[path]);
                delete files[path];
            }
            return ok();
        }
        addCommand(command) {
            if (disposed) return;
            const key = command.langKey;
            if (typeof key !== "string" || !key || key.length > 128 ||
                typeof command.callback !== "function" || commands.length >= 100 ||
                commands.some(item => item.key === key)) throw Error("Unsupported command");
            if (typeof command.hotkey !== "string") command.hotkey = "";
            command.customHotkey = command.hotkey;
            const label = String(this.i18n[key] || key).slice(0, 256);
            commands.push({key, label, callback:command.callback});
            this.commands.push(command);
        }
    }
    const api = Object.freeze({Plugin,showMessage,getFrontend:() => "desktop"});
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
    const list = commands.map(({key,label}) => ({key,label}));
    if (selected != null) {
        const action = commands.find(item => item.key === selected);
        if (!action) throw Error("Command unavailable");
        await action.callback.call(plugin);
    }
    await plugin.onunload?.();
    disposed = true;
    return output({__proto__:null,commands:list,messages,files});
})
