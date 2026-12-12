// Loaded only after the user opens multi-card study. Session state always
// comes from the journal. No automatic retries of writes or early learning.
function element(tag, text, id) {
    const el = document.createElement(tag);
    if (text !== undefined) el.textContent = text;
    if (id) el.id = id;
    return el;
}

function row(...parts) {
    const el = element("div");
    el.className = "row";
    el.append(...parts);
    return el;
}

function button(id, text, run) {
    const b = element("button", text, id);
    b.type = "button";
    b.onclick = run;
    return b;
}

function options(title, name, values, selected) {
    const field = element("fieldset");
    field.append(element("legend", title));
    for (const [value, label] of values) {
        const item = element("label");
        const input = element("input");
        input.type = "checkbox";
        input.name = name;
        input.value = value;
        input.checked = selected.some(v => String(v) === value);
        item.append(input, " ", label);
        field.append(item);
    }
    return field;
}

export async function openRounds(api, book) {
    const dialog = element("dialog", undefined, "studyRound");
    dialog.setAttribute("aria-label", "多卡学习");
    const body = element("div", undefined, "roundContent");
    const message = element("p", "", "roundStatus");
    message.setAttribute("role", "status");
    const close = button("roundClose", "关闭", () => dialog.close());
    const heading = element("h3", "多卡学习");
    dialog.append(row(heading, close), body, message);
    document.body.append(dialog);
    const closed = new Promise(resolve => {
        dialog.onclose = () => { dialog.remove(); resolve(); };
    });
    dialog.oncancel = event => { if (dialog.inert) event.preventDefault(); };
    dialog.showModal();

    let scope = {books: [book], sets: [], limit: 20};
    let sid = null;
    let committed = false;
    async function run(task) {
        if (dialog.inert || !dialog.open) return;
        dialog.inert = true;
        dialog.setAttribute("aria-busy", "true");
        message.textContent = "正在读取…";
        committed = false;
        try {
            await task();
            message.textContent = "";
        } catch (e) {
            message.textContent = (committed ? "已保存，刷新失败。请重新读取，不要重复评分。" : "") + String(e);
            body.replaceChildren(row(
                button("roundRetry", "重新读取", () => run(sid ? study : plan)),
                button("roundReset", "重置范围", () => {
                    scope = {books:[book], sets:[], limit:20};
                    sid = null;
                    run(plan);
                })));
        } finally {
            dialog.inert = false;
            dialog.setAttribute("aria-busy", "false");
            body.scrollTop = 0;
            body.querySelector("#roundReveal, #roundEarly, #roundRetry, #roundFinish")?.focus();
        }
    }

    async function plan() {
        sid = null;
        close.textContent = "关闭";
        heading.textContent = "多卡学习";
        const p = await api("round_plan", {book, scope});
        body.replaceChildren();
        if (p.active.length) {
            body.append(element("h4", "未结束的学习"));
            for (const active of p.active) {
                const date = new Date(active.started).toLocaleString();
                const resume = button("", active.expired ? "查看过期会话" : "继续学习", () => run(async () => {
                    sid = active.id;
                    await study();
                }));
                resume.className = "roundResume";
                body.append(row(element("span", date + " · " + active.total + " 张"), resume));
            }
        }
        const form = element("div");
        const books = options("已打开的笔记本", "roundBook", Object.entries(p.books), scope.books);
        const sets = options("手动复习集（不选即全部卡）", "roundSet", p.sets.map(s => [s.id,s.name]), scope.sets);
        const limit = element("input", undefined, "roundLimit");
        limit.type = "number";
        limit.min = "1";
        limit.max = "200";
        limit.value = String(scope.limit);
        const label = element("label", "本轮上限 ");
        label.append(limit);
        const count = element("p", "可学 " + p.count + " 张 · 新卡 " + p.new + " · 复习 " + (p.count - p.new), "roundCount");
        const selected = field => Array.from(field.querySelectorAll("input:checked"), el => el.value);
        const read = () => ({books:selected(books).map(Number),sets:selected(sets),limit:Number(limit.value)});
        const update = button("roundUpdate", "更新范围", () => {
            const value = read();
            if (!value.books.length || !Number.isInteger(value.limit) || value.limit < 1 || value.limit > 200) {
                message.textContent = "请至少选择一本笔记本，并填写 1 至 200 的整数。";
                return;
            }
            scope = value;
            run(plan);
        });
        const start = button("roundStart", "开始学习", () => run(async () => {
            sid = await api("start_round", {book,scope,token:p.token});
            committed = true;
            await study();
        }));
        start.disabled = !p.count;
        form.oninput = form.onchange = () => {
            start.disabled = true;
            count.textContent = "范围已修改，请更新范围后开始。";
        };
        form.append(books);
        if (p.sets.length) form.append(sets);
        form.append(row(label, update), count, start);
        body.append(element("h4", "新一轮"), form,
            element("small", "按到期时间排队，多个复习集合并去重。排除已在会话中的卡，遵守每日限额。关闭后可在此继续。"));
    }

    async function study() {
        const v = await api("study_round", {book,sid});
        close.textContent = "暂停并关闭";
        heading.textContent = "学习进度";
        const progress = element("progress");
        progress.max = v.total;
        progress.value = v.finished + v.skipped;
        progress.setAttribute("aria-label", "本轮进度");
        const stats = element("p", "完成 " + v.finished + " / " + v.total + " · 待重复 " + v.repeats +
            " · 跳过 " + v.skipped + "（同源 " + v.siblings + "）", "roundProgress");
        const labels = ["再次","困难","良好","简单"];
        const scores = element("small", labels.map((name,i) => name + " " + v.scores[i]).join(" · ") +
            " · 用时 " + Math.round(v.duration_ms / 1000) + " 秒", "roundScores");
        body.replaceChildren(progress,stats,scores);
        function apply(action) {
            run(async () => {
                await api("round_action", {book,sid,token:v.token,action});
                committed = true;
                if (["finish","abandon"].includes(action.kind)) await plan();
                else await study();
            });
        }
        const card = v.next;
        if (v.expired || v.blocked) {
            body.append(element("p", v.expired ? "复习日已改变，请结束本轮后重新排队。" :
                v.blocked + " 张卡无法复习。请检查来源笔记本、其他会话和每日额度，或提前结束本轮。"));
        } else if (!card) {
            body.append(element("h4", "本轮已学完"), button("roundFinish", "完成学习", () => apply({kind:"finish"})));
        } else {
            const question = element("div", undefined, "roundQuestion");
            const show = () => {
                const started = performance.now();
                const prompt = element("p", card.prompt || "回忆此文档中的内容", "roundPrompt");
                const reveal = button("roundReveal", "显示答案", () => {
                    const ratings = row();
                    ["again","hard","good","easy"].forEach((rating,i) => {
                        const grade = button("", labels[i], () => apply({kind:"rate",card:card.id,rating,
                            duration_ms:Math.round(performance.now() - started),learn_ahead:card.early}));
                        grade.dataset.rating = rating;
                        ratings.append(grade);
                    });
                    reveal.replaceWith(element("p",card.content,"roundAnswer"), ratings);
                    ratings.querySelector('[data-rating="good"]').focus();
                });
                question.replaceChildren(element("small",v.notebook),element("h4",card.title || "无标题"),prompt,reveal);
                reveal.focus();
            };
            if (card.early) {
                question.append(element("p", "下一张将在 " + new Date(card.due).toLocaleTimeString() + " 到期。"),
                    button("roundEarly", "提前学习这张卡", show));
            } else show();
            body.append(question);
        }
        const controls = row(button("roundRefresh", "刷新", () => run(study)));
        if (card) controls.append(button("roundSkip", "本轮跳过", () => apply({kind:"skip",card:card.id})));
        if (v.undo) controls.append(button("roundUndo", "撤销上次评分", () => apply({kind:"undo"})));
        if (card || v.blocked || v.expired) {
            const abandon = button("roundAbandon","提前结束", () => {
                const confirm = row(element("span","保留已提交的评分，释放本轮卡片？"),
                    button("roundConfirm","确认结束", () => apply({kind:"abandon"})),
                    button("roundBack","返回", () => confirm.replaceWith(abandon)));
                abandon.replaceWith(confirm);
            });
            controls.append(abandon);
        }
        body.append(controls);
    }
    await run(plan);
    await closed;
}
