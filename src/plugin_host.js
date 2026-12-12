// This file is compiled into the Rust worker and never evaluated in the WebView.
(async function run(source, options, selected) {
    const commands = [];
    const messages = [];
    const output = JSON.stringify;
    const opts = JSON.parse(options);
    const showMessage = text => {
        if (messages.length >= 32) throw Error("Too many messages");
        messages.push(String(text).slice(0, 2048));
        return String(messages.length);
    };
    class Plugin {
        constructor(options) {
            this.app = options.app;
            this.name = options.name;
            this.displayName = options.displayName;
            this.i18n = options.i18n;
            this.commands = [];
        }
        addCommand(command) {
            const key = command.langKey;
            if (typeof key !== "string" || !key || key.length > 128 ||
                typeof command.callback !== "function" || commands.length >= 100 ||
                commands.some(item => item.key === key)) throw Error("Unsupported command");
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
    return output({commands:list,messages});
})
