// Runs only in the disposable QuickJS worker. These records are never DOM
// nodes. Neither HTML nor callback code crosses into the application.
(function settingsHost(request) {
    const controls = new WeakMap();
    const settings = new WeakMap();
    const parse = JSON.parse, encode = JSON.stringify;
    const submission = request == null ? null : parse(request);
    let opened;
    function unsupported() { throw Error("Unsupported plugin settings"); }
    class Setting {
        constructor(options = {}) {
            settings.set(this, {items:[], confirm:options.confirmCallback, destroy:options.destroyCallback});
        }
        addItem(item) {
            const items = settings.get(this).items;
            if (items.length >= 32) unsupported();
            items.push(item);
        }
        open() {
            if (request != null) opened = this;
        }
        close() { if (opened === this) opened = undefined; }
    }
    function createElement(tag) {
        const tagName = String(tag).toUpperCase();
        if (!["INPUT","TEXTAREA","SELECT","OPTION"].includes(tagName)) unsupported();
        const handlers = {input:[],change:[]};
        const options = [];
        let value = null;
        const el = {
            tagName, type:tagName === "INPUT" ? "text" : "", className:"",
            checked:false, selected:false, textContent:"",
            get text() { return this.textContent; },
            set text(s) { this.textContent=String(s); },
            get value() {
                if (value !== null) return value;
                if (tagName === "OPTION") return this.textContent;
                if (tagName === "SELECT") return (options.find(o=>o.selected) || options[0])?.value ?? "";
                return "";
            },
            set value(s) { value=String(s ?? ""); },
            setAttribute(name,v) {
                if (name==="class") this.className=String(v);
                else if (["type","value","placeholder"].includes(name)) this[name]=String(v);
                else if (["checked","selected"].includes(name)) this[name]=true;
                else unsupported();
            },
            set innerHTML(_) { unsupported(); },
            appendChild(child) {
                if (tagName!=="SELECT" || !controls.has(child) || child.tagName!=="OPTION" || options.length>=128) unsupported();
                options.push(child);
                return child;
            },
            append(...children) { for(const child of children) this.appendChild(child); },
            add(child) { this.appendChild(child); },
            addEventListener(type,listener) {
                if (!Object.hasOwn(handlers,type) || typeof listener!=="function" || handlers[type].length>=32) unsupported();
                handlers[type].push(listener);
            },
        };
        el.classList = {
            add(...tokens){el.className+=" "+tokens.join(" ");},
            contains(key){return el.className.split(/\s+/).includes(key);}
        };
        controls.set(el, {options, handlers});
        return el;
    }
    function Option(label="", value=label, _, selected=false) {
        const item = createElement("option");
        item.textContent = String(label);
        item.value = value;
        item.selected = selected;
        return item;
    }
    function field(item, el) {
        if (!controls.has(el) || el.disabled || el.readOnly || el.multiple) unsupported();
        const kind=el.tagName==="INPUT" ? el.type : el.tagName.toLowerCase();
        if (!["text","textarea","checkbox","select"].includes(kind)) unsupported();
        const value=kind==="checkbox" ? String(Boolean(el.checked)) : el.value;
        const choices=controls.get(el).options.map(o=>{
            if(o.disabled) unsupported();
            return {label:o.textContent,value:o.value};
        });
        return {title:item.title, description:item.description ?? "", kind, value, choices};
    }
    async function run(plugin) {
        if(request==null) return null;
        await plugin.openSetting?.();
        const owner = opened || plugin.setting;
        if (owner == null) return [];
        const model=settings.get(owner);
        if (!model || typeof model.confirm!=="function") unsupported();
        const elements=model.items.map(item=>item.actionElement || item.createActionElement?.());
        if (new Set(elements).size!==elements.length) unsupported();
        const fields=model.items.map((item,i)=>field(item,elements[i]));
        if (!submission || encode(fields)!==encode(submission.fields)) return fields;
        // Only a fresh explicit confirmation supplies values. The parent
        // independently compares the form and storage token before committing.
        for (let i=0;i<fields.length;i++) {
            const el=elements[i], value=submission.values[i];
            if (fields[i].kind==="checkbox") el.checked=value==="true";
            else el.value=value;
        }
        for (let i=0;i<fields.length;i++) {
            if (submission.values[i]===fields[i].value) continue;
            const el=elements[i];
            for(const type of ["input","change"]){
                const event=Object.freeze({target:el,currentTarget:el,type});
                for (const fn of controls.get(el).handlers[type]) await fn.call(el,event);
                await el["on"+type]?.(event);
            }
        }
        await model.confirm.call(owner);
        await model.destroy?.call(owner);
        return fields;
    }
    return {Setting,run,createElement,Option};
})
