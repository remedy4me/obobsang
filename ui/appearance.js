import {space} from "./spaces.js";
const key = "obobsang.appearance.v1" + (space.current.id === "default" ? "" : "." + space.current.id);
const defaults = {mode:"system", palette:"jade", size:17, line:1.9, width:800};
const modes = {system:"跟随系统", light:"浅色", dark:"深色"};
const palettes = {jade:"松绿", ocean:"海蓝", plum:"梅紫", amber:"琥珀", custom:"导入的配色"};
const sliders = [
    ["size", "正文字号", 14, 24, 1, " px"],
    ["line", "行距", 1.4, 2.4, 0.1, " 倍"],
    ["width", "正文最大宽度", 560, 1200, 20, " px"]
];
const root = document.documentElement;
const system = matchMedia("(prefers-color-scheme: dark)");
const channel = new BroadcastChannel("obobsang-appearance-" + space.channel);
let preview = null;
let storageError = false;

// Only convert these literal colors. Theme files never enter a stylesheet.
const variables = {
    primary:"accent", background:"paper", surface:"side",
    "on-background":"ink", "on-surface":"muted", "background-light":"line"
};

function color(value) {
    if (typeof value !== "string" || !/^#(?:[a-f\d]{3}|[a-f\d]{6})$/i.test(value)) return null;
    return value.length === 4 ? "#" + value.slice(1).split("").map(ch => ch + ch).join("") : value;
}

function luminance(value) {
    return value.slice(1).match(/../g).reduce((sum,pair,i) => {
        const v = parseInt(pair,16) / 255;
        return sum + [0.2126,0.7152,0.0722][i] * (v <= 0.04045 ? v/12.92 : ((v+0.055)/1.055)**2.4);
    },0);
}

function contrast(a,b) {
    const x = luminance(a), y = luminance(b);
    return (Math.max(x,y)+0.05)/(Math.min(x,y)+0.05);
}

function colors(input) {
    const result = {};
    for (const name of Object.values(variables)) {
        const hex = color(input?.[name]);
        if (hex) result[name] = hex;
    }
    if (!result.accent) return null;
    // Buttons use white text. Darken very light accents for readability.
    while (contrast(result.accent, "#ffffff") < 4.5) {
        result.accent = "#" + result.accent.slice(1).match(/../g)
            .map(pair => Math.floor(parseInt(pair,16)*0.94).toString(16).padStart(2,"0")).join("");
    }
    if (!result.paper || !result.ink || contrast(result.paper,result.ink) < 4.5) return {accent:result.accent};
    if (!result.side || contrast(result.side,result.ink) < 4.5) result.side = result.paper;
    if (!result.muted || contrast(result.side,result.muted) < 4.5 || contrast(result.paper,result.muted) < 4.5) {
        result.muted = result.ink;
    }
    return result;
}

function theme(text) {
    const raw = {};
    const source = text.replace(/\/\*[\s\S]*?(?:\*\/|$)/g,"");
    const declarations = /--b3-theme-([a-z-]{1,28})\s*:\s*(#[a-f\d]{3}(?:[a-f\d]{3})?)\s*(?=[;}])/gi;
    for (const [,variable,value] of source.matchAll(declarations)) {
        if (Object.hasOwn(variables,variable)) raw[variables[variable]] = value;
    }
    return colors(raw);
}

function read() {
    const state = {...defaults};
    try {
        const saved = JSON.parse(localStorage.getItem(key));
        storageError = false;
        if (!saved) return state;
        state.custom = colors(saved.custom);
        if (typeof saved.mode === "string" && Object.hasOwn(modes,saved.mode)) state.mode = saved.mode;
        if (typeof saved.palette === "string" && Object.hasOwn(palettes,saved.palette) && (saved.palette !== "custom" || state.custom)) {
            state.palette = saved.palette;
        }
        for (const [name,,min,max,step] of sliders) {
            const num = saved[name];
            if (Number.isFinite(num) && num >= min && num <= max) {
                state[name] = Number((Math.round(num/step)*step).toFixed(1));
            }
        }
    } catch {
        storageError = true;
    }
    return state;
}

function render(state) {
    const scheme = state.mode === "system" ? (system.matches ? "dark" : "light") : state.mode;
    Object.assign(root.dataset,{mode:state.mode,palette:state.palette,scheme});
    root.style.setProperty("--editor-size", state.size + "px");
    root.style.setProperty("--editor-line", String(state.line));
    root.style.setProperty("--editor-width", state.width + "px");
    for (const name of Object.values(variables)) root.style.removeProperty("--"+name);
    if (state.palette === "custom" && state.custom) {
        const {paper,accent} = state.custom;
        const matching = paper && ((luminance(paper) < 0.18) === (scheme === "dark"));
        for (const [name,value] of Object.entries(matching ? state.custom : {accent})) {
            root.style.setProperty("--"+name,value);
        }
    }
}

function sync() {
    if (!preview) render(read());
    else document.getElementById("appearanceStatus").textContent = "其他窗口已更新外观。取消可载入最新设置，保存将采用当前预览。";
}
render(read());
system.addEventListener("change", () => render(preview || read()));
channel.onmessage = sync;
window.addEventListener("storage", event => {
    if (event.key === key || event.key === null) sync();
});

function el(tag, id, text) {
    const node = document.createElement(tag);
    if (id) node.id = id;
    if (text) node.textContent = text;
    return node;
}

export function openAppearance() {
    if (preview) return;
    preview = read();
    const panel = el("dialog","appearanceDialog");
    panel.setAttribute("aria-labelledby","appearanceTitle");
    panel.append(el("h3","appearanceTitle","外观与排版"));
    const form = el("form");
    const controls = {};
    const status = el("p","appearanceStatus");
    status.setAttribute("role","status");

    function add(name,label,control) {
        const wrap = el("label");
        wrap.append(el("span",null,label),control);
        controls[name] = control;
        control.oninput = control.onchange = () => {
            preview[name] = control.type === "range" ? Number(control.value) : control.value;
            update();
        };
        form.append(wrap);
        return wrap;
    }
    for (const [name,label,options] of [["mode","显示模式",modes],["palette","配色",palettes]]) {
        const select = el("select",name === "mode" ? "appearanceMode" : "appearancePalette");
        for (const [value,text] of Object.entries(options)) select.add(new Option(text,value));
        add(name,label,select);
    }
    for (const [name,label,min,max,step] of sliders) {
        const input = el("input","appearance"+name[0].toUpperCase()+name.slice(1));
        Object.assign(input,{type:"range",min,max,step});
        add(name,label,input).append(el("output","appearance-"+name));
    }
    const sample = el("p","appearanceSample","文字与留白\n春水初生，春林初盛。");
    const file = el("input","appearanceThemeFile");
    Object.assign(file,{type:"file",accept:".css"});
    const upload = el("label","appearanceUpload");
    upload.append(el("span",null,"思源主题配色"),file);
    const explanation = el("p","appearanceHelp",
        "仅提取 theme.css 中的十六进制纯色。背景和文字仅在明暗模式匹配时使用。为保证可读性，部分颜色会自动调整。");
    const actions = el("div");
    actions.className = "row";
    const reset = el("button","appearanceReset","恢复默认");
    const cancel = el("button","appearanceCancel","取消");
    const save = el("button","appearanceSave","保存");
    cancel.type = reset.type = "button";
    save.type = "submit";
    actions.append(reset,cancel,save);
    form.append(sample,upload,explanation,status,actions);
    panel.append(form);
    document.body.append(panel);

    function update() {
        render(preview);
        controls.palette.querySelector('[value="custom"]').disabled = !preview.custom;
        for (const [name,control] of Object.entries(controls)) control.value = String(preview[name]);
        for (const [name,,,,,unit] of sliders) {
            document.getElementById("appearance-"+name).value = preview[name]+unit;
        }
    }
    file.onchange = async () => {
        const selected = file.files[0];
        file.value = "";
        if (!selected) return;
        if (selected.size > 1024*1024) {
            status.textContent = "请选择不超过 1 MiB 的 theme.css。";
            return;
        }
        const current = preview;
        save.disabled = file.disabled = true;
        try {
            const imported = theme(await selected.text());
            if (preview !== current) return;
            if (!imported) {
                status.textContent = "未找到有效的 --b3-theme-primary 纯色，请检查主题文件。";
                return;
            }
            preview.custom = imported;
            preview.palette = "custom";
            status.textContent = "已预览配色，保存后在本机生效。";
            update();
        } catch {
            status.textContent = "无法读取主题文件。";
        } finally {
            save.disabled = file.disabled = false;
        }
    };
    reset.onclick = () => {
        preview = {...defaults};
        status.textContent = "保存将恢复默认外观并清除已导入的配色。";
        update();
    };
    cancel.onclick = () => panel.close();
    form.onsubmit = event => {
        event.preventDefault();
        if (save.disabled) return;
        try {
            localStorage.setItem(key,JSON.stringify(preview));
        } catch {
            status.textContent = "本地存储不可用，外观尚未保存。";
            return;
        }
        channel.postMessage("updated");
        panel.close();
    };
    panel.onclose = () => {
        preview = null;
        panel.remove();
        render(read());
    };
    update();
    if (storageError) status.textContent = "无法读取上次设置，已采用默认外观。";
    panel.showModal();
}
