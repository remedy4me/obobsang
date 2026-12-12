// Smoke-only. Loaded in the primary window of an isolated synthetic profile.
(async()=>{
    const q=selector=>document.querySelector(selector);
    const el=id=>document.getElementById(id);
    const root=document.documentElement;
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const check=(ok,msg)=>{if(!ok)throw Error(msg);};
    const ready=()=>q('#appearanceDialog[open][aria-busy="false"]');
    const input=(id,value)=>{
        el(id).value=value;
        el(id).dispatchEvent(new Event("input",{bubbles:true}));
    };
    async function wait(label,test){
        for(let i=0;i<240;i++){
            if(test())return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        throw Error([label,el("appearanceStatus")?.textContent,root.dataset.scheme,root.dataset.palette].join(" / "));
    }
    async function open(){
        el("appearance").click();
        await wait("appearance",ready);
        check(q("#appearanceCodeSample .syntax-keyword"),"missing sample");
    }
    async function close(id){
        el(id).click();
        await wait("closed",()=>!el("appearanceDialog"));
    }
    async function load(path){
        input("appearanceThemePath",window.themeFixture+"/"+path);
        el("appearanceThemeLoad").click();
        await wait("preview "+path,ready);
    }
    function expect(scheme,name,code){
        check(root.dataset.scheme===scheme && root.dataset.palette==="local:"+name,"unexpected "+JSON.stringify(root.dataset));
        check(root.dataset.codeTheme===code,"unexpected code theme");
        check(root.style.getPropertyValue("--paper")===(scheme==="dark"?"#1e1e1e":"#ffffff"),"paper");
        check(!window.untrusted && !getComputedStyle(root).getPropertyValue("--untrusted"),"raw resources applied");
    }
    try{
        await wait("bootstrap",()=>el("book")?.options.length>1 && el("status").innerText!=="正在读取…");
        if(window.themeFixture==="resume"){
            expect("dark","midnight","atom-one-dark");
            await open();
            check(el("appearanceCodeWrap").checked && el("appearanceCodeSize").value==="19","code preferences");
            el("appearanceUndo").click();
            expect("light","daylight","github");
            await close("appearanceCancel");
            expect("dark","midnight","atom-one-dark");
            await open();
            el("appearanceForget").click();
            check(root.dataset.palette==="jade","fallback after removal");
            el("appearanceUndo").click();
            expect("dark","midnight","atom-one-dark");
            input("appearanceMode","light");
            expect("light","daylight","github");
            const key=Object.keys(localStorage).find(k=>k.startsWith("obobsang.appearance.v1"));
            const saved=localStorage.getItem(key);
            check(!saved.includes("fixtures/") && !saved.includes("--b3-") && !saved.includes("untrusted"),"raw content persisted");
            const change=JSON.stringify({...JSON.parse(saved),size:20});
            localStorage.setItem(key,change);
            el("appearanceSave").click();
            check(ready() && el("appearanceSave").disabled && !el("appearanceReload").hidden,"overwrote new settings");
            el("appearanceReload").click();
            check(el("appearanceSize").value==="20","reload");
            el("appearanceUndo").click();
            await close("appearanceSave");
            expect("light","daylight","github");
            await open();
            el("appearanceReset").click();
            await close("appearanceSave");
            check(root.dataset.mode==="system"&&root.dataset.palette==="jade","reset");
        }else{
            await open();
            input("appearanceMode","light");
            await load("daylight");
            expect("light","daylight","github");
            await close("appearanceSave");
            await open();
            await load("bad.zip");
            check(el("appearanceStatus").textContent.includes("ZIP"),"missing bad ZIP error");
            expect("light","daylight","github");
            const file=new DataTransfer();
            file.items.add(new File([":root{--b3-theme-primary: rgb(25, 39, 53);--untrusted:999;}"],"theme.css"));
            el("appearanceThemeFile").files=file.files;
            el("appearanceThemeFile").dispatchEvent(new Event("change",{bubbles:true}));
            await wait("CSS preview",()=>ready() && root.dataset.palette==="custom");
            check(root.style.getPropertyValue("--accent")==="#192735","color conversion");
            await close("appearanceCancel");
            expect("light","daylight","github");
            await open();
            await load("theme.zip");
            expect("dark","midnight","base16/dracula");
            input("appearanceCode","atom-one-dark");
            input("appearanceCodeSize","19");
            el("appearanceCodeWrap").click();
            check(getComputedStyle(el("appearanceCodeSample")).whiteSpace==="pre-wrap","code wrap");
            await close("appearanceSave");
            expect("dark","midnight","atom-one-dark");
            el("new").click();
            await wait("new note",()=>!el("editor").hidden && !el("editor").inert);
            if(el("previewToggle").getAttribute("aria-pressed")!=="true")el("previewToggle").click();
            const line='const text = "<img src=x>"; // 测试 1';
            input("body","~~~javascript\n"+line+"\n~~~");
            await wait("markdown tokens",()=>q("#markdownPreview pre.themed-code .syntax-keyword"));
            const code=q("#markdownPreview pre.themed-code code");
            check(code.textContent===line+"\n" && !code.querySelector("img"),"preview changed source");
            check(getComputedStyle(code).fontSize==="19px","code size");
        }
        await finish("");
    }catch(error){await finish(String(error));}
})();
