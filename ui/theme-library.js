// No CSS source, URLs or selectors enter the renderer. Recheck projected
// colors on every read, including old preferences and cross-window changes.
export const modes={system:"跟随系统",light:"浅色",dark:"深色"};
export const sliders=[
    ["size","正文字号",14,24,1," px"],
    ["line","行距",1.4,2.4,0.1," 倍"],
    ["width","正文最大宽度",560,1200,20," px"],
    ["codeSize","代码字号",12,24,1," px"]
];
const presets={jade:"松绿",ocean:"海蓝",plum:"梅紫",amber:"琥珀"};
const schemes=["light","dark"];
const fields=["accent","paper","side","ink","muted","line","active","link","reference","file","mark","markInk","inline","strong","em","quote"];
const defaults={
    light:{paper:"#fffefa",side:"#f2f2ea",ink:"#202e2b",line:"#dedfd5",muted:"#58665f"},
    dark:{paper:"#1b2120",side:"#151b1a",ink:"#e4ebe7",line:"#35403e",muted:"#a0aea7"}
};
// Fixed foreground/background and token colors from the corresponding
// bundled SiYuan highlight.js styles. Adjust low contrast tokens below.
const syntax={
    github:["GitHub","#ffffff","#24292e","#d73a49","#6a737d","#005cc5","#032f62"],
    "atom-one-light":["Atom One Light","#fafafa","#383a42","#a626a4","#a0a1a7","#986801","#50a14f"],
    "base16/dracula":["Dracula","#282936","#e9e9f4","#b45bcf","#626483","#b45bcf","#ebff87"],
    "github-dark":["GitHub Dark","#0d1117","#c9d1d9","#ff7b72","#8b949e","#79c0ff","#a5d6ff"],
    "atom-one-dark":["Atom One Dark","#282c34","#abb2bf","#c678dd","#5c6370","#d19a66","#98c379"]
};
export const codeChoices=Object.fromEntries([...Object.entries(syntax).map(([id,row])=>[id,row[0]]),["plain","跟随正文 · 无高亮"]]);
const tokenNames=["keyword","comment","number","string"];
const customId="custom";
const maxThemes=12;
function hex(value){
    if(typeof value!=="string"||!/^#(?:[a-f\d]{3}|[a-f\d]{6})$/i.test(value))return null;
    return value.length===4?"#"+value.slice(1).split("").map(c=>c+c).join(""):value;
}
function clean(raw){
    const colors={};
    for(const key of fields){
        const color=hex(raw?.[key]);
        if(color)colors[key]=color;
    }
    return colors.accent?colors:null;
}
function rgb(s){return s.slice(1).match(/../g).map(n=>parseInt(n,16));}
function luminance(s){
    return rgb(s).reduce((sum,n,i)=>{
        const v=n/255;
        return sum+[0.2126,0.7152,0.0722][i]*(v<=0.04045?v/12.92:((v+0.055)/1.055)**2.4);
    },0);
}
export function contrast(a,b){
    const x=luminance(a),y=luminance(b);
    return (Math.max(x,y)+0.05)/(Math.min(x,y)+0.05);
}
function mix(a,b,t){
    const end=rgb(b);
    return "#"+rgb(a).map((v,i)=>Math.round(v*(1-t)+end[i]*t).toString(16).padStart(2,"0")).join("");
}
function fit(value,target,surfaces){
    for(let step=0;step<20;++step){
        const s=step?mix(value,target,step/20):value;
        if(surfaces.every(other=>contrast(s,other)>=4.5))return s;
    }
    return target;
}
export function readable(raw,scheme){
    const c=clean(raw);
    if(!c)return {};
    const base=defaults[scheme], dark=scheme==="dark";
    const matches=color=>color && (dark?luminance(color)<=0.15:luminance(color)>=0.50);
    const paper=matches(c.paper)?c.paper:base.paper;
    const ink=fit(c.ink||base.ink,dark?"#ffffff":"#000000",[paper]);
    const surface=(value,fallback)=>matches(value)&&contrast(value,ink)>=4.5?value:fallback;
    const side=surface(c.side,surface(base.side,paper));
    const active=surface(c.active,surface(mix(paper,c.accent,0.15),paper));
    const text=value=>fit(value,ink,[paper,side,active]);
    const mark=c.mark||(dark?"#674c00":"#fcd47e");
    const markInk=fit(c.markInk||ink,contrast(mark,"#ffffff")>=4.5?"#ffffff":"#000000",[mark]);
    return {paper,side,ink,active,mark,markInk,
        accent:fit(c.accent,"#000000",["#ffffff"]),
        muted:text(c.muted||base.muted),link:text(c.link||c.accent),
        line:c.line && contrast(c.line,paper)>=1.18 ? c.line:mix(paper,ink,0.22),
        reference:text(c.reference||c.link||c.accent),file:text(c.file||c.link||c.accent),
        inline:surface(c.inline,side),strong:text(c.strong||ink),em:text(c.em||ink),
        quote:text(c.quote||c.accent)};
}

function label(text){
    return typeof text==="string" && !!text.trim() && text.length<=256 &&
        !/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/.test(text);
}
function entry(source){
    if(!label(source?.name)||!label(source.title)||!label(source.version))return null;
    const light=clean(source.light),dark=clean(source.dark);
    return light||dark?{name:source.name,title:source.title,version:source.version,light,dark}:null;
}
export function paletteChoices(state,scheme){
    const list={...presets};
    if(state.custom?.[scheme])list.custom="导入的 CSS";
    for(const t of state.themes){
        if(t[scheme])list["local:"+t.name]=t.title+(t.title===t.name?"":" ("+t.name+")")+" · "+t.version;
    }
    return list;
}
export function selected(state,scheme){
    const id=state.palettes[scheme];
    return id===customId?state.custom:state.themes.find(t=>"local:"+t.name===id);
}
export function normalize(raw){
    const s={mode:"system",palettes:{light:"jade",dark:"jade"},code:{light:"github",dark:"base16/dracula"},
        custom:null,themes:[],size:17,line:1.9,width:800,codeSize:15,wrap:false};
    if(!raw||typeof raw!=="object")return s;
    if(typeof raw.mode==="string"&&Object.hasOwn(modes,raw.mode))s.mode=raw.mode;
    const legacy=clean(raw.custom);
    s.custom=legacy?{name:"custom",title:"CSS",version:"CSS",light:legacy,dark:legacy}:entry(raw.custom);
    if(Array.isArray(raw.themes)){
        for(const source of raw.themes.slice(0,maxThemes)){
            const t=entry(source);
            if(t && !s.themes.some(v=>v.name===t.name))s.themes.push(t);
        }
    }
    for(const scheme of schemes){
        const id=raw.palettes?.[scheme]??raw.palette;
        if(typeof id==="string" && Object.hasOwn(paletteChoices(s,scheme),id))s.palettes[scheme]=id;
        const code=raw.code?.[scheme];
        if(typeof code==="string" && Object.hasOwn(codeChoices,code))s.code[scheme]=code;
    }
    for(const [name,,min,max,step] of sliders){
        const n=raw[name];
        if(Number.isFinite(n)&&n>=min&&n<=max)s[name]=Number((Math.round(n/step)*step).toFixed(1));
    }
    s.wrap=raw.wrap===true;
    return s;
}
function checkSelections(s){
    for(const scheme of schemes){
        if(!Object.hasOwn(paletteChoices(s,scheme),s.palettes[scheme]))s.palettes[scheme]="jade";
    }
}
export function importTheme(state,source,scheme,custom=false){
    const normalized=entry(source);
    if(!normalized)throw Error("没有可用的主题颜色。");
    const target=normalized[scheme]?scheme:normalized.light?"light":"dark";
    if(custom)state.custom=normalized;
    else{
        const i=state.themes.findIndex(t=>t.name===normalized.name);
        if(i===-1 && state.themes.length>=maxThemes)throw Error("最多保存 12 个外部主题，请先移除一个。");
        if(i===-1)state.themes.push(normalized);
        else state.themes[i]=normalized;
    }
    if(target!==scheme)state.mode=target;
    state.palettes[target]=custom?customId:"local:"+normalized.name;
    checkSelections(state);
    return target;
}
export function forget(state,scheme){
    const id=state.palettes[scheme];
    if(id===customId)state.custom=null;
    else state.themes=state.themes.filter(t=>"local:"+t.name!==id);
    checkSelections(state);
}
export function render(root,state,scheme){
    const theme=selected(state,scheme);
    const colors=readable(theme?.[scheme],scheme);
    Object.assign(root.dataset,{mode:state.mode,scheme,palette:state.palettes[scheme],
        codeTheme:state.code[scheme],codeWrap:String(state.wrap)});
    for(const key of fields){
        if(colors[key])root.style.setProperty("--"+key,colors[key]);
        else root.style.removeProperty("--"+key);
    }
    root.style.setProperty("--editor-size",state.size+"px");
    root.style.setProperty("--editor-line",String(state.line));
    root.style.setProperty("--editor-width",state.width+"px");
    root.style.setProperty("--code-size",state.codeSize+"px");
    const row=syntax[state.code[scheme]];
    root.style.setProperty("--code-paper",row?.[1]||"var(--side)");
    root.style.setProperty("--code-ink",row?.[2]||"var(--ink)");
    tokenNames.forEach((key,i)=>root.style.setProperty("--code-"+key,row?fit(row[i+3],row[2],[row[1]]):"var(--ink)"));
}
