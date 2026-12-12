// Only existing, explicitly listed controls can become actions. The id is also
// the local history key. Titles, selection contents and queries are not stored.
export const commands = [
    ["search","搜索笔记","Search notes","标题 正文 文档 跳转 块链接","K"],
    ["deepSearch","搜索文档和块","Full text search","全文 块搜索 正则","Shift + F"],
    ["new","新建笔记","New note","创建 添加 文档","N"],
    ["findOpen","文档内查找","Find in document","本页 搜索","F"],
    ["daily","打开日记","Daily note","日志 今天 日期"],
    ["pop","在新窗口打开","Open in new window","独立窗口","Shift + N"],
    ["history","文档历史","Document history","版本 恢复 比较"],
    ["links","引用","References and backlinks","反链 反向链接 提及"],
    ["graph","关系图","Knowledge graph","图谱"],
    ["bookmarks","书签","Bookmarks","收藏"],
    ["tags","标签","Tags","跳转"],
    ["manageTags","标签管理","Manage tags","重命名 顺序"],
    ["liveOpen","直接编辑正文","Edit in place","段落 富文本 原位"],
    ["blocks","块编辑","Block editor","正文 修改"],
    ["attributes","文档属性","Document attributes","自定义 别名"],
    ["editTitle","标题格式","Format title","富标题"],
    ["editorCommand","选区命令","Selection commands","插件"],
    ["insertDatabase","插入数据库","Insert database","表格 看板 新建 视图"],
    ["attach","添加附件","Add attachment","文件 图片 资源"],
    ["duplicate","复制文档","Duplicate document","子树 克隆 副本"],
    ["move","移动文档","Move document","笔记本 位置"],
    ["outline","切换目录和最近编辑","Toggle document tree","列表 层级 大纲"],
    ["templates","从模板新建","New from template","插入 创建"],
    ["cards","闪卡复习","Flashcard review","记忆 学习 制卡"],
    ["workspace","导入工作空间","Import workspace","导入笔记本 思源 压缩包 sy.zip"],
    ["import","导入文件","Import file","Markdown 文本 思源"],
    ["export","导出 HTML 或 Markdown","Export HTML or Markdown","网页 md"],
    ["original","导出原文","Export original","快照 文件"],
    ["sy","导出当前 .sy","Export current SiYuan document","思源 文件"],
    ["resources","资源与导出","Resources and export","数据库 附件 检查"],
    ["switchSpace","切换工作空间","Switch workspace","启动 恢复位置"],
    ["add","新建笔记本","New notebook","添加 创建"],
    ["renameBook","重命名笔记本","Rename notebook","改名"],
    ["manageBooks","管理笔记本","Manage notebooks","排序 打开 关闭 还原"],
    ["localSync","从工作空间更新","Update from local workspace","同步"],
    ["backup","本地备份","Local backup","恢复"],
    ["repository","加密仓库","Encrypted repository","快照 同步 WebDAV S3"],
    ["trash","切换回收站","Toggle trash","已删除 恢复 返回"],
    ["appearance","外观设置","Appearance","主题 暗色 字体 配色"],
    ["plugins","插件管理","Plugins","扩展 安装 设置"]
].map(([id,label,english,keywords,shortcut])=>({id,label,english,keywords:keywords.split(" "),shortcut}));

export function normalize(value) {
    return value.normalize("NFKC").replace(/([a-z\d])([A-Z])/g, "$1 $2")
        .replace(/[._:/\\-]+/g, " ").trim().replace(/\s+/g, " ").toLowerCase();
}
export function recents(raw,next) {
    const values=Array.isArray(raw)?raw:[];
    const history=new Set();
    if (typeof next==="string" && next.trim()) history.add(next);
    for (const id of values) {
        if (typeof id==="string" && id.trim()) history.add(id);
        if (history.size===64) break;
    }
    return [...history];
}
export function rank(list,query,history) {
    const q=normalize(query), terms=q.split(" ");
    const recent=new Map(recents(history).map((id,i)=>[id,i]));
    function score({id,label,english,keywords}) {
        if (!q) return 0;
        const fields=[label,english,id,...keywords].map(normalize).flatMap(f=>[f,f.replaceAll(" ","")]);
        if (!terms.every(t=>fields.some(f=>f.includes(t)))) return -1;
        if (fields.includes(q)) return 3;
        return fields.some(f=>f.startsWith(q)) ? 2 : 1;
    }
    return list.map(command=>({command,score:score(command),index:recent.get(command.id)??64}))
        .filter(row=>row.score>=0).sort((a,b)=>b.score-a.score || a.index-b.index).map(row=>row.command);
}

export function paletteKey(event) {
    return !!(event.altKey && event.shiftKey && !event.metaKey && !event.ctrlKey && !event.repeat &&
        !event.defaultPrevented && !event.isComposing && event.keyCode!==229 &&
        (event.code==="KeyP" || event.key.toLowerCase()==="p"));
}
