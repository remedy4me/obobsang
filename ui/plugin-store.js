// All metadata here comes from a local file. Never attach plugin markup or URLs.
// Keep direction controls and line breaks in untrusted metadata from
// changing the surrounding host question or its button labels.
export function packageLabel(value) {
    return String(value??"").replace(/[\u0000-\u001f\u007f-\u009f\u061c\u200e\u200f\u2028-\u202e\u2066-\u2069]/g,"�");
}
function node(tag, text) {
    const el=document.createElement(tag);
    if (text!=null) el.textContent=text;
    return el;
}
function line(title, value) {
    const p=node("p");
    p.append(node("strong",title+" "),node("bdi",packageLabel(value)));
    return p;
}
function action(id, title, callback) {
    const button=node("button",title);
    button.id=id;
    button.type="button";
    button.onclick=callback;
    return button;
}
export function reviewPackage(inspection, cancel, apply) {
    const {package:pkg,current,archive,digest,kernel,min_app_version,same,script_bytes}=inspection;
    const box=node("div");
    box.id="pluginReview";
    box.setAttribute("role","group");
    box.setAttribute("aria-label","本地插件检查结果");
    box.append(
        node("strong",current?"替换本地插件":"安装本地插件"),
        line("插件 ID",pkg.name),
        line("名称",pkg.title),
        line("新版本",pkg.version),
        line("署名",pkg.author || "未填写"),
        line("入口脚本",script_bytes+" 字节"),
        line(archive?"ZIP SHA-256":"副本 SHA-256",digest)
    );
    if (min_app_version) box.append(line("声明的思源最低版本（未验证 SDK 兼容性）",min_app_version));
    if (kernel) box.append(node("p","此包声明了内核插件。仅复制前端入口，不安装或启动内核部分。"));
    if (current) {
        box.append(line("已装版本",current.version),line("原署名",current.author || "未填写"));
        if (current.author!==pkg.author) box.append(node("strong","署名发生变化，请特别核实来源。"));
        if (current.version===pkg.version && !same) box.append(node("strong","版本号相同，但副本内容不同。"));
        if (current.previous && !same) box.append(line("本次将覆盖旧的回退副本",current.previous.version));
        box.append(node("p","保留现有 "+current.storage.keys+" 项私有数据。重新启用并运行新代码后，它能读取和修改这些数据。回退只恢复代码，无法撤销数据变更。"));
    }
    const policy=node("p",same ? "当前副本内容相同，无需替换。" :
        "摘要用来核对文件是否变化，不证明作者身份。请只安装可信来源。操作后插件处于停用状态，入口需要重新授权。运行时不能访问文件或网络；编辑选区需要单独授权。");
    policy.className="plugin-warning";
    box.append(policy);
    const controls=node("div");
    controls.className="row";
    controls.append(action("pluginReviewCancel",same?"关闭":"取消",cancel));
    if(!same) controls.append(action("pluginReviewApply",current?"确认替换并停用":"确认安装",apply));
    box.append(controls);
    return box;
}
