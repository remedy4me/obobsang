// Additional confirmation and undo controls for a remote update. Only the
// Rust session holds credentials and verifies every operation's scope.
export function updateFlow(api, panel, {review, ready, changed}) {
    const get = id => panel.querySelector("#" + id);
    const invoke = (kind, data = {}) => api("check_updates", {request:{kind,...data}});
    const summary = panel.querySelector(".mergeNote");
    const paths = review.books.map(b => "「" + b.name + "」 " + b.folder).join("、");
    const scope = "工作空间「" + review.space + "」 · " + review.space_id + " · " + paths;
    const source = review.destination + " · 版本 " + review.remote_version;
    const status = get("mergeStatus"), error = get("mergeError");
    get("mergeTitle").textContent = "核对远端更新";
    summary.textContent = scope + "\n" + source +
        "\n先逐项选择冲突，再检查写回范围。不会自动发布到远端。检查、确认和整批撤销共用 10 分钟会话。";
    summary.style.whiteSpace = "pre-line";
    get("mergeBack").hidden = true;
    get("mergeApply").textContent = "预览写回范围";
    const stage = document.createElement("section");
    stage.id = "updateStage";
    stage.hidden = true;
    stage.innerHTML = `
      <p id="updateCount"></p><pre id="updatePaths"></pre><p id="updateReason"></p>
      <div id="updateStructural" hidden>
        <p>请逐项确认移动与回收。随文档移入回收站的私有附件将从当前导出中隐藏，原始内容仍在本机保留。</p>
        <div id="updateEffects"></div>
      </div>
      <p class="mergeNote">仅保留副本会生成独立加密仓库，当前本地笔记不变。写回会创建加密恢复点，并仅修改本地导入副本。请先关闭其他编辑窗口。</p>
      <label id="updateAccept"><input type="checkbox" id="updateTrust"> 我已核对上述路径，确认将这些更改写入当前工作空间</label>
      <div class="row"><button id="updateBack">返回选择</button><button id="updateCopy">仅保留副本</button><button id="updateApply">确认写回</button></div>`;
    const done = document.createElement("section");
    done.hidden = true;
    done.id = "updateDone";
    done.innerHTML = `
      <p id="updateMessage"></p><div id="updateResult"></div>
      <p class="mergeNote">独立副本可在「加密仓库」恢复到新目录，核对后通过「工作空间」作为独立副本导入。请自行保管密钥。此操作不会上传更改。</p>
      <div id="updateUndoPanel"><p class="mergeNote">本窗口内可整批撤销，恢复正文、层级和回收的文档，将新增文档移入回收站。已保留的仓库不受影响。关闭、会话过期或本地再次变化后请使用恢复点。</p>
      <label><input type="checkbox" id="updateUndoTrust"> 我确认撤销本次整批写回</label><button id="updateUndo">撤销写回</button></div>`;
    panel.append(stage, done);
    let pending = null, result = null, busy = false, touched = false, canceled = false;
    const cancel = document.createElement("button");
    cancel.id = "updateAbort";
    cancel.hidden = true;
    cancel.textContent = "取消检查";
    status.after(cancel);
    cancel.onclick = async () => {
        cancel.disabled = true;
        canceled = true;
        status.textContent = "正在取消。已提交的更改不会被自动撤销…";
        try { await invoke("close"); } catch { /* The running request reports its own result. */ }
    };
    async function check(kind, data) {
        if (canceled) throw Error("检查已取消，请关闭并重新开始。");
        cancel.hidden = false;
        try { return await invoke(kind, data); }
        finally { cancel.hidden = true; }
    }
    function lock(value) {
        busy = value;
        get("mergeClose").disabled = value;
        panel.setAttribute("aria-busy",String(value));
        stage.inert = done.inert = value;
    }
    const effects = get("updateEffects");
    const actions = {move:"移动文档",trash:"移入回收站",move_asset:"随文档移动附件",hide_asset:"随文档隐藏附件"};
    function approved() {
        return pending && !pending.reason && get("updateTrust").checked &&
            effects.querySelectorAll("input:checked").length === pending.effects.length;
    }
    function confirm() {
        get("updateApply").disabled = !approved();
    }
    function effectRow(effect) {
        const row = document.createElement("label");
        const box = document.createElement("input");
        box.type = "checkbox";
        row.append(box, actions[effect.action]);
        for (const path of effect.to ? [effect.from,effect.to] : [effect.path]) {
            const name = document.createElement("bdi");
            name.textContent = JSON.stringify(path).replace(/[\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/g,
                ch => "\\u" + ch.charCodeAt(0).toString(16).padStart(4,"0"));
            row.append(name);
        }
        return row;
    }
    function present(data) {
        pending = data;
        get("mergeReview").hidden = true;
        get("updateCount").textContent = "拟写回 " + data.updates.length + " 项修改、" + data.additions.length + " 篇新增文档、" + data.effects.length + " 项目录或附件变化";
        effects.replaceChildren(...data.effects.map(effectRow));
        get("updateStructural").hidden = !data.effects.length;
        get("updateReason").textContent = data.reason || "";
        get("updatePaths").textContent = [...data.updates.map(p => "修改  " + JSON.stringify(p)),
            ...data.additions.map(p => "新增  " + JSON.stringify(p))].join("\n");
        get("updateApply").hidden = get("updateAccept").hidden = Boolean(data.reason);
        get("updateTrust").checked = false;
        get("updateApply").disabled = true;
        stage.hidden = false;
        panel.scrollTop = 0;
    }
    function path(label, path) {
        const holder = document.createElement("label");
        holder.textContent = label;
        const input = document.createElement("input");
        input.readOnly = true;
        input.value = path;
        input.onclick = () => input.select();
        holder.append(input);
        get("updateResult").append(holder);
    }
    async function finish(write) {
        if (busy || !pending || (write && !approved())) return;
        if (write && !ready()) {
            error.textContent = "仍有未保存的草稿。请关闭窗口，保存后再检查。";
            return;
        }
        lock(true);
        status.textContent = "正在重新核对远端和本地状态…";
        error.textContent = "";
        try {
            const confirmation = pending.confirmation;
            if (!write) result = await check("copy",{confirmation});
            else if (pending.effects.length) result = await check("apply_changes",{confirmation,effects:pending.effects,saved:true});
            else result = await check("apply",{confirmation,saved:true});
            touched = write;
            pending = null;
            status.textContent = "";
            get("updateMessage").textContent = write ?
                "已写回 " + result.applied.length + " 篇文档。关闭本窗口后刷新笔记。" :
                "已保留独立的加密合并副本，未改动本地笔记。";
            path("新合并仓库", result.merged);
            path("写回前的本地加密恢复点", result.recovery);
            path("本次共同基线", result.previous);
            path(result.anchor_ready ? "远端副本 · 未撤销时可作下次检查的基线" : "远端副本", result.download);
            if (write && !result.anchor_ready) error.textContent = "文档已写回，但无法保存新基线记录。请保留加密恢复点并手动核对版本。";
            path("远端版本号", result.remote_version);
            if (canceled && write) error.textContent = "取消时已完成写回。请保留加密恢复点，如需还原可使用文档历史或独立恢复。";
            get("updateUndoPanel").hidden = !result.undo || canceled;
            get("updateUndo").disabled = true;
            stage.hidden = true;
            done.hidden = false;
            get("mergeRows").replaceChildren();
            panel.scrollTop = 0;
        } catch (err) {
            status.textContent = "";
            error.textContent = String(err.message || err) + "。如版本或会话失效，请关闭并重新检查。";
        } finally {
            lock(false);
        }
    }
    get("updateTrust").onchange = effects.onchange = confirm;
    get("updateApply").onclick = () => finish(true);
    get("updateCopy").onclick = () => finish(false);
    get("updateBack").onclick = () => {
        if (busy) return;
        pending = null;
        stage.hidden = true;
        get("mergeReview").hidden = false;
        get("mergeTrust").checked = false;
        get("mergeApply").disabled = true;
        error.textContent = "";
    };
    get("updateUndoTrust").onchange = () => get("updateUndo").disabled = !get("updateUndoTrust").checked;
    get("updateUndo").onclick = async () => {
        if (!result?.undo || busy || !get("updateUndoTrust").checked) return;
        if (!ready()) {
            error.textContent = "仍有未保存的草稿，无法撤销。";
            return;
        }
        lock(true);
        try {
            await invoke("undo", {token:result.undo, saved:true});
            result.undo = null;
            get("updateUndoPanel").hidden = true;
            get("updateMessage").textContent = "已撤销写回。下次请使用「本次共同基线」重新核对。";
            error.textContent = "";
        } catch (err) {
            error.textContent = String(err.message || err);
        } finally {
            lock(false);
        }
    };
    // The shared offline dialog handles Escape in its own busy phase.
    panel.addEventListener("cancel", event => { if (busy) event.preventDefault(); });
    return {
        compare: data => check("compare", data),
        async prepare(token,choices) { present(await check("prepare",{token,choices})); },
        async close() {
            try { await invoke("close"); } catch { /* Expiry and process shutdown release it too. */ }
            if (touched) await changed();
        }
    };
}
