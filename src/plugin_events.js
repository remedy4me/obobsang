// QuickJS only. No application event target or live DOM object crosses into
// the runtime. Each bus and every callback die with the single invocation.
(function eventHost(request) {
    const input=request==null?null:JSON.parse(request);
    const buses=new WeakMap();
    let count=0,dispatches=0;
    function subscribe(bus,type,fn,once){
        if(typeof type!=="string" || type.length>128 || !type || typeof fn!=="function")throw TypeError("Invalid listener");
        const {listeners}=buses.get(bus);
        let list=listeners.get(type);
        if(!list)listeners.set(type,list=new Map());
        if(list.has(fn))return;
        if(++count>256)throw Error("Listener limit");
        list.set(fn,{once});
    }
    function remove(bus,type,fn){
        const {listeners}=buses.get(bus);
        const list=listeners.get(type);
        if(list?.delete(fn)){
            --count;
            if(!list.size)listeners.delete(type);
        }
    }
    function dispatch(bus,type,detail){
        if(++dispatches>1024)throw Error("Event limit");
        const {listeners,target}=buses.get(bus);
        const list=listeners.get(type);
        if(!list)return true;
        let cancelled=false,stopped=false,current=target;
        const event=Object.freeze({
            type,detail:detail===undefined?null:detail,target,cancelable:true,bubbles:false,isTrusted:false,
            get currentTarget(){return current;},get defaultPrevented(){return cancelled;},
            preventDefault(){cancelled=true;},stopPropagation(){},stopImmediatePropagation(){stopped=true;}
        });
        try{
            // Additions during dispatch wait for a future emit. A removed
            // then re-added function is a new registration, as in EventTarget.
            for(const [fn,registration] of Array.from(list)){
                if(list.get(fn)!==registration)continue;
                if(registration.once)remove(bus,type,fn);
                const value=fn.call(target,event);
                if(input && type===input.scope.kind && value && typeof value.then==="function"){
                    throw Error("Menu listeners must register synchronously");
                }
                if(stopped)break;
            }
            return !cancelled;
        }finally{current=null;}
    }
    class EventBus{
        constructor(){
            buses.set(this,{listeners:new Map(),target:Object.freeze({})});
        }
        on(type,fn){subscribe(this,type,fn,false);}
        once(type,fn){subscribe(this,type,fn,true);}
        off(type,fn){remove(this,type,fn);}
        emit(type,detail){return dispatch(this,type,detail);}
    }
    class SubMenu{
        constructor(){this.menus=[];}
        addItem(item){
            if(this.menus.length>=96)throw Error("Menu limit");
            if(typeof item.index==="number")this.menus.splice(item.index,0,item);
            else this.menus.push(item);
        }
        addSeparator(index,id){
            if(this.menus.length>=96)throw Error("Menu limit");
            if(typeof index==="number")this.menus.splice(index,0,{type:"separator",id});
            else this.menus.push({type:"separator",id});
        }
    }
    function prepare(bus,context,ui){
        const {range,protyle}=context;
        const {scope,expected,index}=input;
        const menu=new SubMenu();
        const detail={menu,protyle};
        if(scope.kind==="open-menu-content"){
            detail.range=range;
            detail.element=Object.freeze({get textContent(){return range.toString();},get innerText(){return range.toString();}});
        }else if(scope.kind==="click-blockicon"){
            const dataset=Object.freeze({nodeId:scope.id,type:scope.block_type});
            detail.blockElements=[Object.freeze({
                dataset,tagName:"DIV",
                getAttribute(key){return key==="data-node-id"?dataset.nodeId:key==="data-type"?dataset.type:null;},
                get textContent(){return range.toString();},get innerText(){return range.toString();}
            })];
        }else throw Error("Unsupported menu context");
        dispatch(bus,scope.kind,detail);
        return ui.editorMenu(menu.menus,expected,index);
    }
    return {EventBus,prepare};
})
