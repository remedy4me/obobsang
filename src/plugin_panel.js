// QuickJS only. Virtual elements, menu closures and tab data never cross into
// WebKit. An interaction reconstructs the previous screens inside the worker.
(function panelHost(name, request, recording) {
    const steps=request==null ? [] : JSON.parse(request);
    const encode=JSON.stringify;
    const top=[], docks=[], tabs=new Map(), nodes=new WeakMap();
    let view, active=false, created=0;
    function unsupported(){throw Error("Unsupported plugin panel");}
    function text(value) {
        if (typeof value!=="string" || !value.trim()) unsupported();
        return value;
    }
    const row=(role,text,enabled=false,depth=0)=>({role,text,enabled,depth});
    const event=target=>Object.freeze({type:"click",target,currentTarget:target,
        button:0,clientX:0,clientY:0,preventDefault(){},stopPropagation(){}});
    function createElement(tag){
        tag=String(tag).toLowerCase();
        if (++created>384 || !["div","section","p","span","strong","em","code","pre","ul","ol","li",
            "small","h1","h2","h3","h4","h5","h6","button","hr","br"].includes(tag)) unsupported();
        const children=[], handlers=[];
        const element={
            tagName:tag.toUpperCase(),disabled:false,hidden:false,className:"",
            classList:Object.freeze({add(){},remove(){},toggle(){return false;}}),
            get textContent(){return children.map(c=>typeof c==="string"?c:c.textContent).join("");},
            set textContent(s){children.length=0;children.push(String(s??""));},
            get innerText(){return this.textContent;},
            set innerText(s){this.textContent=s;},
            set innerHTML(value){if(value!=="") unsupported(); children.length=0;},
            getBoundingClientRect(){return Object.freeze({left:0,right:0,top:0,bottom:0,x:0,y:0,height:0,width:0});},
            setAttribute(k,v){
                if (["title","type","aria-label","class"].includes(k)) return;
                if (k==="disabled" || k==="hidden") {this[k]=true;return;}
                unsupported();
            },
            addEventListener(type,fn){
                if(type!=="click" || tag!=="button" || typeof fn!=="function" || handlers.length>=8) unsupported();
                handlers.push(fn);
            },
            appendChild(child){
                if(children.length>=128 || (!nodes.has(child) && typeof child!=="string")) unsupported();
                children.push(child);
                return child;
            },
            append(...items){for(const c of items) this.appendChild(c);},
            replaceChildren(...items){children.length=0;this.append(...items);},
        };
        nodes.set(element,{tag,children,handlers});
        return element;
    }
    function addTopBar(options){
        if(options.element || !/^icon[A-Za-z0-9_-]+$/.test(String(options.icon||"").trim())) unsupported();
        const old=typeof options.id==="string" && top.find(e=>e.id===options.id);
        const el=old?.el || createElement("div");
        const index=old ? top.indexOf(old) : top.length;
        el.id=typeof options.id==="string" ? "plugin_"+encodeURIComponent(name)+":"+encodeURIComponent(options.id)
            : "plugin_"+name+"_"+index;
        el.onclick=options.callback;
        top[index]={id:options.id,el,title:text(options.title),left:options.position==="left",context:options.contextMenu};
        if(top.length>16) unsupported();
        return el;
    }
    function removeTopBar(id){
        const i=top.findIndex(t=>t.id===id);
        if(i>=0)top.splice(i,1);
    }
    function removeDock(id){
        const i=docks.findIndex(d=>d.id===id);
        if(i>=0) docks.splice(i,1);
    }
    function addDock(options){
        const type=text(options.type);
        const id=options.id || type;
        if(typeof options.init!=="function" || !options.config) unsupported();
        const old=docks.find(d=>d.type===type);
        if(old)removeDock(old.id);
        removeDock(id);
        const config=options.config;
        text(config.title);
        if(config.index===undefined)config.index=1000;
        docks.push({id,type,config,options});
        if(docks.length>8)unsupported();
        return {id,config};
    }
    function addTab(options){
        if(typeof options.init!=="function")unsupported();
        tabs.set(name+text(options.type),options);
        if(tabs.size>16)unsupported();
        // The actual model factory requires a privileged Tab; no direct access.
        return unsupported;
    }
    const tasks=[];
    function model(kind,options,title,data){
        if(!active)unsupported();
        const element=createElement("div");
        const custom={type:name+options.type,element,data,init:options.init};
        view={kind,title:text(title),element};
        const result=custom.init(custom);
        if(result && typeof result.then==="function") tasks.push(result);
        return custom;
    }
    function openTab(options){
        if(!options?.custom || ["doc","asset","pdf","search","card","afterOpen"].some(k=>options[k]!=null)) unsupported();
        const {id,title,data}=options.custom;
        if(!tabs.has(id))unsupported();
        return Promise.resolve(model("tab",tabs.get(id),title,data));
    }
    class Menu{
        constructor(id,closeCB){
            this.items=[];
            this.isOpen=false;
            this.closeCB=closeCB;
            this.element=createElement("div");
        }
        addItem(item){
            if(this.isOpen || item.ignore)return;
            if(this.items.length>=96 || item.element || item.bind || item.iconHTML || item.loadSubmenu)unsupported();
            if(Number.isInteger(item.index) && item.index>=0) this.items.splice(item.index,0,item);
            else this.items.push(item);
        }
        addSeparator(options,ignore=false){
            if(typeof options==="number")options={index:options,ignore};
            this.addItem({type:"separator",index:options?.index,ignore:options?.ignore});
        }
        open(){
            if(!active)unsupported();
            if(!this.isOpen){
                this.isOpen=true;
                view={kind:"menu",title:"菜单",menu:this};
            }
        }
        close(){
            if(!this.isOpen)return;
            this.isOpen=false;
            if(view?.menu===this)view=null;
            this.closeCB?.();
        }
    }
    function menuItems(menu,items,append,depth=0,disabled=false){
        if(!Array.isArray(items) || depth>4)unsupported();
        for(const item of items){
            if(item.ignore)continue;
            if(item.element || item.bind || item.iconHTML || item.loadSubmenu)unsupported();
            if(item.type==="separator"){append(row("separator","",false,depth));continue;}
            const label=(item.checked?"✓ ":"")+text(item.label);
            const blocked=disabled || !!item.disabled || ["readonly","empty"].includes(item.type);
            if(item.submenu){
                append(row("heading",label,false,depth));
                menuItems(menu,item.submenu,append,depth+1,blocked);
            }else{
                const enabled=!blocked && typeof item.click==="function";
                append(row("item",label,enabled,depth),async()=>{
                    const keep=await item.click(menu.element,event(menu.element));
                    if(!keep)menu.close();
                });
            }
        }
    }
    function content(element,append,seen=new Set(),level=0){
        if(level>12 || seen.has(element))unsupported();
        seen.add(element);
        if(element.hidden)return;
        const {tag,children,handlers}=nodes.get(element);
        if(tag==="button"){
            if(children.some(c=>typeof c!=="string"))unsupported();
            const enabled=!element.disabled && (handlers.length>0 || typeof element.onclick==="function");
            append(row("button",text(element.textContent),enabled),async()=>{
                const e=event(element);
                for(const fn of handlers)await fn.call(element,e);
                await element.onclick?.(e);
            });
        }else if(tag==="hr"){
            append(row("separator",""));
        }else{
            for(const child of children){
                if(typeof child==="string"){
                    if(child.trim())append(row(/^h[1-6]$/.test(tag)?"heading":"text",child));
                }else content(child,append,seen,level+1);
            }
        }
    }
    function describe(){
        const entries=[],rows=[],actions=[];
        function entry(type,label,callback){
            if(entries.length>=24)unsupported();
            entries.push(row(type,label,!!callback));
            actions.push(callback);
        }
        for(const item of [...top].sort((a,b)=>Number(b.left)-Number(a.left))){
            const {title,el,context}=item;
            entry("top",title,typeof el.onclick==="function"?()=>el.onclick(event(el)):null);
            if(typeof context==="function")entry("context",title,async()=>{
                const menu=new Menu();
                await context(menu);
                menu.open();
            });
        }
        for(const d of docks){
            entry("dock",d.config.title,()=>model("dock",d.options,d.config.title,d.options.data));
        }
        function append(item,action){
            if(rows.length>=96)unsupported();
            rows.push(item);
            actions.push(action);
        }
        if(view?.menu)menuItems(view.menu,view.menu.items,append);
        else if(view)content(view.element,append);
        return {screen:{entries,kind:view?.kind || "home",title:view?.title || "",rows},actions};
    }
    async function run(){
        if(request==null)return null;
        active=true;
        for(let i=0;i<steps.length;i++){
            const {index,screen:expected}=steps[i];
            const {screen,actions}=describe();
            const item=[...screen.entries,...screen.rows][index];
            if(encode(screen)!==encode(expected) || !item?.enabled || typeof actions[index]!=="function")unsupported();
            recording(i===steps.length-1);
            try{
                await actions[index]();
                for(const work of tasks)await work;
                tasks.length=0;
            }finally{recording(false);}
        }
        active=false;
        return describe().screen;
    }
    function editorMenu(items,expected,index){
        const menu=new Menu(),rows=[],actions=[];
        menuItems(menu,items,(row,fn)=>{
            if(rows.length>=96)unsupported();
            rows.push(row);
            actions.push(fn);
        });
        const screen={entries:[],kind:"menu",title:"菜单",rows};
        if(expected==null)return {screen};
        if(encode(screen)!==encode(expected)||!rows[index]?.enabled||typeof actions[index]!=="function")unsupported();
        return {screen,click:actions[index]};
    }
    return {Menu,openTab,addTopBar,removeTopBar,addDock,removeDock,addTab,run,editorMenu,
        document:Object.freeze({createElement,createTextNode:value=>String(value)})};
})
