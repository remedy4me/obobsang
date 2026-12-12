// Only the account form is shared. Each mode has its own authorization.
export function serviceFields(prefix,get,val) {
    function field(id, caption, placeholder = "", secret = false) {
        const label = document.createElement("label");
        label.textContent = caption;
        const node = document.createElement("input");
        node.id = prefix + id;
        node.type = secret ? "password" : "text";
        node.autocomplete = "off";
        node.spellcheck = false;
        node.placeholder = placeholder;
        node.maxLength = secret ? 8192 : 4096;
        node.setAttribute("autocapitalize", "off");
        node.setAttribute("autocorrect", "off");
        label.append(node);
        get("Fields").append(label);
    }
    const s3 = val("Provider") === "s3";
    field("Endpoint", s3 ? "S3 服务端点" : "WebDAV 根地址", "https://…");
    if (s3) {
        field("Region", "区域", "如 us-east-1");
        field("Bucket", "专用桶名称");
        const style = document.createElement("label");
        style.innerHTML = '访问方式<select class="style"><option value="path">路径式</option><option value="virtual">虚拟主机式</option></select>';
        style.querySelector("select").id = prefix + "Style";
        get("Fields").append(style);
        field("AccessKey", "访问密钥 ID", "", true);
        field("Password", "签名密钥", "", true);
        field("SessionToken", "临时会话令牌（可选）", "", true);
    } else {
        field("Directory", "相对同步目录", "如 notes");
        field("Username", "用户名", "", true);
        field("Password", "WebDAV 专用密码", "", true);
    }
    return {s3, field};
}
export function selectedSite(val) {
    const site = {provider:val("Provider"), endpoint:val("Endpoint").trim()};
    if (site.provider === "s3") Object.assign(site, {region:val("Region").trim(),bucket:val("Bucket").trim(),
        path_style:val("Style") === "path",access_key:val("AccessKey"),secret_key:val("Password"),session_token:val("SessionToken") || null});
    else Object.assign(site, {directory:val("Directory"),username:val("Username"),password:val("Password")});
    return site;
}
