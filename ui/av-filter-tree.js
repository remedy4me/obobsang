// Groups use object identity rather than column IDs. A column may occur
// repeatedly, including on opposite sides of an OR.
export const maxDepth=3, limit=64;
const grouped=node=>node && typeof node==="object" &&
    (Object.hasOwn(node,"combination")||Object.hasOwn(node,"filters"));

export function parseTree(rules, supported) {
    if (!Array.isArray(rules)) return null;
    let leaves=0,groups=0;
    function read(node,depth){
        if(!node || typeof node!=="object" || Array.isArray(node))return null;
        if(!grouped(node))return ++leaves<=limit && supported(node)?{rule:node}:null;
        if(depth>maxDepth || ++groups>limit ||
            Object.keys(node).some(k=>!["column","value","operator","filters","combination"].includes(k)) ||
            !["and","or"].includes(node.combination) || ![undefined,""].includes(node.column) ||
            ![undefined,""].includes(node.operator) || node.value!=null)return null;
        const items=node.filters??[];
        if(!Array.isArray(items)||items.length>limit*2 || !items.length&&(depth||node.combination==="or"))return null;
        const children=[];
        for(const child of items){
            const value=read(child,depth+1);
            if(!value)return null;
            children.push(value);
        }
        return {mode:node.combination,children};
    }
    return read(rules.length===1&&grouped(rules[0])?rules[0]:{combination:"and",filters:rules},0);
}

export function positions(root){
    const table=new Map();
    function visit(node,parent,index,depth,path){
        const position={parent,index,depth,path,height:node.children?0:-1};
        table.set(node,position);
        node.children?.forEach((child,i)=>{
            const height=visit(child,node,i,depth+1,path?path+"."+(i+1):String(i+1));
            position.height=Math.max(position.height,1+height);
        });
        return position.height;
    }
    visit(root,null,0,0,"");
    return table;
}

export function canMove(table,node,target){
    const item=table.get(node), group=table.get(target);
    if(!group || !item?.parent || !target.children || group.depth+1+item.height>maxDepth)return false;
    for(let check=target;check;check=table.get(check).parent)if(check===node)return false;
    return true;
}

export function move(root,node,target,index){
    const map=positions(root);
    if(!canMove(map,node,target))return false;
    const old=map.get(node);
    const end=target.children.length-Number(old.parent===target);
    if(index===undefined)index=end;
    if(!Number.isInteger(index)||index<0||index>end)return false;
    old.parent.children.splice(old.index,1);
    target.children.splice(index,0,node);
    return true;
}

export function collectTree(root){
    let leaves=0,groups=0;
    function collect(node,depth){
        if(!node.children){
            if(++leaves>limit)throw Error("最多可编辑 64 条筛选条件。");
            return node.read?node.read():node.rule;
        }
        if(depth>maxDepth || ++groups>limit)throw Error("条件组最多四级，共 64 组。");
        if(!node.children.length)throw Error("请补全或移除空的条件组。");
        if(!["and","or"].includes(node.mode))throw Error("请选择条件组的组合方式。");
        return {column:"",operator:"",value:null,combination:node.mode,
            filters:node.children.map(child=>collect(child,depth+1))};
    }
    return root.children.length?[collect(root,0)]:[];
}
