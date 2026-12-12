function node(tag, label) {
    const el = document.createElement(tag);
    if (label) el.textContent = label;
    return el;
}

function button(label, click) {
    const el = node("button", label);
    el.type = "button";
    el.onclick = click;
    return el;
}

function row(...parts) {
    const el = node("div");
    el.className = "row";
    el.append(...parts);
    return el;
}

function excerpt(block) {
    return block.TextMarkTextContent || block.Data || (block.Children || []).map(excerpt).join("");
}

const states = {new:"新卡", learning:"学习中", review:"复习", relearning:"重新学习"};

// Apply the shared daily allowance *after* the user chooses a set.
// The backend checks the current allowance again inside each rating.
function queue(cards, ahead = false) {
    const counts = new Map();
    return cards.filter(card => {
        if (!(ahead ? card.early : card.eligible)) return false;
        if (!card.allowance) return true;
        const [key, limit] = card.allowance;
        const n = (counts.get(key) || 0) + 1;
        counts.set(key, n);
        return n <= limit;
    });
}

export async function openCards(api, book, note, onSelect, onPrepared) {
    let list = await api("cards", {book});
    const panel = node("dialog");
    panel.id = "cardBrowser";
    panel.setAttribute("aria-label", "块闪卡与问答卡");
    panel.onclose = () => panel.remove();
    const content = node("div");
    const footer = node("p");
    footer.setAttribute("role", "status");
    const filter = node("select");
    filter.setAttribute("aria-label", "手动复习集");
    filter.append(new Option("全部闪卡", ""));
    for (const set of list.sets) filter.append(new Option(set.name, set.id));
    const due = node("input");
    due.type = "checkbox";
    const label = node("label");
    label.append(due, " 仅到期");
    const summary = node("small");
    const picked = () => list.cards.filter(card =>
        (!filter.value || card.sets.includes(filter.value)) &&
        (!due.checked || (!card.suspended && card.buried_until <= Date.now() && card.due <= Date.now())));
    function jump(card) {
        panel.close();
        onSelect(card.note, card.block);
    }
    const target = card => ({card:card.id, ticket:card.ticket});
    function editView(title, ...items) {
        controls.hidden = true;
        if (create) create.hidden = true;
        summary.textContent = title;
        footer.textContent = "";
        content.replaceChildren(...items);
        content.scrollTop = 0;
    }
    async function changeCards(op, args, message) {
        if (panel.inert) return;
        panel.inert = true;
        panel.setAttribute("aria-busy", "true");
        let saved = false;
        try {
            await api(op, args);
            saved = true;
            list = await api("cards", {book});
            if (op === "save_qa") {
                filter.value = "";
                due.checked = false;
            }
            browse();
            footer.textContent = message;
        } catch (error) {
            if (saved) content.replaceChildren(node("p", "已保存，刷新失败。请关闭并重新打开闪卡。"));
            footer.textContent = String(error);
        } finally {
            panel.inert = false;
            panel.removeAttribute("aria-busy");
        }
    }
    function manage(card) {
        const actions = row();
        const apply = (change, message) => changeCards("manage_card", {book, target:target(card), change}, message);
        const toggle = (change, label) => {
            const item = button(label, () => apply(change, "已" + label));
            item.dataset.change = change;
            actions.append(item);
        };
        if (card.qa_direction) {
            const edit = button("编辑问答", () => compose(card));
            edit.id = "qaEdit";
            actions.append(edit);
        }
        if (card.suspended) toggle("resume", "恢复复习");
        else toggle("suspend", "暂停复习");
        if (card.buried_until > Date.now()) toggle("unbury", "取消搁置");
        else toggle("bury", "搁置至明天");
        const remove = button("移除此卡", () => {
            const confirm = button("确认移除", () => apply("remove", "已移除，原文和复习历史已保留"));
            confirm.id = "cardConfirmRemove";
            const tip = card.prompt ? "移除当前方向后，切换方向也无法重新启用它。" : "移除后不能再用同一块创建快捷卡。";
            editView("确认移除闪卡", node("b", card.prompt || card.content),
                node("p", tip + "原文和复习历史仍会保留。如需暂时停用，请选择暂停。"),
                row(button("取消", () => manage(card)), confirm));
        });
        remove.id = "cardRemove";
        const title = card.direction === "reverse" ? "反向问答" : card.prompt ? "正向问答" : "块闪卡";
        editView(title + " · " + (card.suspended ? "已暂停" : states[card.state]),
            node("h3", card.title), node("b", card.prompt), node("p", card.content),
            node("small", "下次复习 " + new Date(card.due).toLocaleString() +
                (card.early ? " · 管理操作将结束本地学习会话" : "")), actions,
            row(button("返回列表", browse), remove));
    }
    async function compose(card) {
        const parts = card ? [...card.parts] : [];
        const direction = node("select");
        direction.id = "qaDirection";
        direction.setAttribute("aria-label", "出题方向");
        for (const [value, title] of [["forward","正向"],["reverse","反向"],["bidirectional","双向"]]) {
            const option = new Option(title, value);
            option.disabled = !!card?.removed_direction && (value === card.removed_direction || value === "bidirectional");
            direction.append(option);
        }
        direction.value = card?.qa_direction || "forward";
        const docs = node("select");
        docs.id = "qaDoc";
        docs.setAttribute("aria-label", "选择来源文档");
        const blocks = node("select");
        blocks.id = "qaBlocks";
        blocks.setAttribute("aria-label", "选择段落或标题");
        const pickedParts = node("div");
        pickedParts.id = "qaParts";
        const status = node("small");
        let candidates = [];
        const add = button("加入", () => {
            const candidate = candidates.find(item => item.pick.block === blocks.value);
            if (!candidate || parts.some(item => item.pick.block === blocks.value)) return;
            parts.push(candidate);
            render();
        });
        add.id = "qaCollect";
        const save = button(card ? "保存更改" : "创建问答卡", () => changeCards("save_qa", {edit:{
            book, stamp:list.stamp, existing:card ? target(card) : null, direction:direction.value,
            blocks:parts.map(item => item.pick)
        }}, card ? "已更新问答卡，原有排期已保留" : "已创建问答卡"));
        save.id = "qaSave";
        function render() {
            pickedParts.replaceChildren();
            for (const [index, part] of parts.entries()) {
                const line = node("span", (index ? "答案 " + index : "问题") + " · " + part.preview);
                line.title = part.pick.block;
                const move = (delta, title) => {
                    const next = index + delta;
                    const action = button(title, () => {
                        [parts[index], parts[next]] = [parts[next], parts[index]];
                        render();
                    });
                    action.disabled = next < 0 || next >= parts.length;
                    return action;
                };
                pickedParts.append(row(line, move(-1, "上移"), move(1, "下移"), button("移出", () => {
                    parts.splice(index, 1);
                    render();
                })));
            }
            blocks.replaceChildren();
            const used = new Set(parts.map(item => item.pick.block));
            for (const item of candidates) {
                if (!used.has(item.pick.block)) blocks.append(new Option(item.preview, item.pick.block));
            }
            blocks.disabled = !blocks.value;
            add.disabled = blocks.disabled || parts.length >= 65;
            save.disabled = parts.length < 2 || parts.length > 65;
            status.textContent = parts.length ? "已选择 " + (parts.length - 1) + " / 64 个答案块" : "先加入问题，再加入答案";
        }
        let request = 0;
        async function load() {
            const generation = ++request;
            candidates = [];
            render();
            footer.textContent = "";
            if (!docs.value) return;
            try {
                const items = await api("card_blocks", {book, note:Number(docs.value)});
                if (generation !== request || !docs.isConnected) return;
                candidates = items;
                render();
                if (!items.length) footer.textContent = "没有可用的文本段落或标题，请选择其他文档。";
            } catch (error) {
                if (generation === request && docs.isConnected) footer.textContent = String(error);
            }
        }
        docs.onchange = load;
        editView(card ? "编辑问答来源与方向" : "新建问答卡",
            node("p", "首块为问题，其余块按顺序组成答案。可切换文档继续选择。反向出题时，问题和答案互换。"),
            row(docs, direction), row(blocks, add), status, pickedParts,
            node("small", card ? "改动应用于两个方向，保留各自排期，结束本地学习会话。原文不变。" : "正反两张卡各自排期。只引用原文，原文修改后卡片会同步更新。"),
            row(button("取消", browse), save));
        render();
        try {
            const tree = await api("tree", {book});
            if (!docs.isConnected) return;
            if (!tree.length) footer.textContent = "请先在当前笔记本中创建含段落或标题的块文档。";
            for (const item of tree) docs.append(new Option(item.title || "无标题", item.id));
            const first = card?.note || note?.id;
            if (tree.some(item => item.id === first)) docs.value = String(first);
            if (docs.value) await load();
        } catch (error) {
            if (docs.isConnected) footer.textContent = String(error);
        }
    }
    function browse() {
        controls.hidden = false;
        if (create) create.hidden = false;
        const cards = picked();
        const skipped = list.skipped ? " · 工作空间另有 " + list.skipped + " 张未展示的卡" : "";
        summary.textContent = "本笔记本 " + cards.length + " 张 · 仅显示手动加入的复习集关系" + skipped;
        preview.disabled = !cards.length;
        const count = queue(cards).length;
        review.disabled = !count || !list.writable;
        review.textContent = "复习到期卡 · " + count;
        const waiting = queue(cards, true).length;
        early.hidden = !waiting || !list.writable;
        early.textContent = "提前学习 · " + waiting;
        content.replaceChildren();
        if (!cards.length) content.append(node("p", "没有符合条件的闪卡。"));
        for (const card of cards) {
            const link = button("", () => jump(card));
            link.className = "cardEntry";
            const buried = card.buried_until > Date.now();
            const status = card.held ? "其他会话中" : card.suspended ? "暂停" : buried ? card.sibling_buried ? "同源搁置" : "已搁置" :
                card.early ? "可提前学习" : card.allowance?.[1] === 0 ? "今日额度已用完" : states[card.state] || card.state;
            const date = new Date(buried ? card.buried_until : card.due).toLocaleString();
            const direction = card.prompt ? (card.direction === "reverse" ? "反向问答 · " : "正向问答 · ") : "";
            link.append(node("b", card.title || "无标题"), node("span", buried && card.sibling_buried ? "同源卡今天已复习" : (card.prompt || card.content).slice(0, 140)),
                node("small", direction + status + (buried ? "至 " : " · 到期时间 ") + date));
            link.title = "打开来源块";
            if (list.writable) {
                const action = button("管理", () => manage(card));
                action.disabled = card.held;
                if (card.held) action.title = "请先结束多卡学习或原版思源中的相关会话";
                action.className = "cardManage";
                action.dataset.direction = card.direction;
                content.append(row(link, action));
            } else content.append(link);
        }
        content.scrollTop = 0;
    }
    function practice(cards, index, scored, ahead = false, remaining) {
        const card = cards[index];
        if (!card) return browse();
        controls.hidden = true;
        if (create) create.hidden = true;
        const started = performance.now();
        const answer = node("p", card.content);
        answer.hidden = true;
        answer.className = "cardAnswer";
        const ratings = row();
        ratings.hidden = true;
        async function rate(rating) {
            if (panel.getAttribute("aria-busy") === "true") return;
            panel.setAttribute("aria-busy", "true");
            panel.inert = true;
            let saved = false;
            try {
                const result = await api("study_card", {review:{
                    book, card:card.id, revision:card.revision, ticket:card.ticket,
                    rating, learn_ahead:ahead, duration_ms:Math.round(performance.now() - started)
                }});
                saved = true;
                list = await api("cards", {book});
                footer.textContent = "已评分 · 下次复习 " + new Date(result.due).toLocaleString() +
                    (result.buried.length ? " · 同源卡搁置至明天 " + result.buried.length + " 张" : "");
                // Keep only the remaining selection. Never reuse stale ratings,
                // answers or sibling schedules from the old journal snapshot.
                remaining.delete(card.id);
                const fresh = queue(picked().filter(item => remaining.has(item.id)), ahead);
                practice([...cards.slice(0, index + 1), ...fresh], index + 1, true, ahead, remaining);
            } catch (error) {
                footer.textContent = (saved ? "评分已保存，刷新失败。" : "") + String(error);
                try {
                    list = await api("cards", {book});
                    browse();
                } catch {
                    content.replaceChildren(node("p", "请关闭并重新打开闪卡。"));
                }
            } finally {
                panel.inert = false;
                panel.removeAttribute("aria-busy");
            }
        }
        if (scored) {
            for (const [key,title] of [["again","重来"],["hard","困难"],["good","良好"],["easy","简单"]]) {
                const choice = button(title, () => rate(key));
                choice.dataset.rating = key;
                ratings.append(choice);
            }
        }
        const next = button(card.prompt ? "显示答案" : "显示原文", () => {
            if (!answer.hidden) return practice(cards, index + 1, scored);
            answer.hidden = false;
            if (scored) {
                ratings.hidden = false;
                next.hidden = true;
                ratings.querySelector('[data-rating="good"]').focus();
            } else next.textContent = index + 1 === cards.length ? "完成" : "下一张";
        });
        next.id = "cardReveal";
        const mode = ahead ? "提前学习 · 评分按当前时间更新排期" : scored ? "评分将更新本地排期" : "自测不会更改排期";
        const prompt = node("p", card.prompt || "试着回想这个块的内容。");
        prompt.className = "cardPrompt";
        content.replaceChildren(
            row(node("small", (index + 1) + " / " + cards.length + " · " + mode), button("返回列表", browse)),
            node("h3", card.title || "无标题"), prompt, answer,
            row(button("来源块", () => jump(card)), next), ratings
        );
        content.scrollTop = 0;
        next.focus();
    }
    function study(ahead) {
        const candidates = picked().filter(item => ahead ? item.early : item.eligible);
        practice(queue(candidates, ahead), 0, true, ahead, new Set(candidates.map(item => item.id)));
    }
    const preview = button("自测", () => practice(picked(), 0, false));
    const review = button("复习到期卡", () => study(false));
    review.id = "cardReview";
    const early = button("提前学习", () => study(true));
    early.id = "cardEarly";
    early.title = "只复习今天学过，且今天还要再学的卡片";
    const refresh = button("刷新", async () => {
        panel.inert = true;
        try {
            list = await api("cards", {book});
            browse();
            footer.textContent = "已更新复习队列";
        } catch (error) {
            footer.textContent = String(error);
        } finally {
            panel.inert = false;
        }
    });
    refresh.id = "cardRefresh";
    const controls = row(filter, label, refresh, preview, review, early);
    if (list.writable) {
        const rounds = button("多卡学习", async () => {
            if (panel.inert) return;
            panel.inert = true;
            panel.setAttribute("aria-busy", "true");
            try {
                const {openRounds} = await import("./card-rounds.js");
                await openRounds(api, book);
                list = await api("cards", {book});
                browse();
                footer.textContent = "会话进度已保留，重新进入多卡学习可继续。";
            } catch (error) {
                footer.textContent = String(error);
            } finally {
                panel.inert = false;
                panel.removeAttribute("aria-busy");
                rounds.focus();
            }
        });
        rounds.id = "cardRounds";
        controls.append(rounds);
        const qa = button("新建问答卡", () => compose(null));
        qa.id = "qaNew";
        controls.append(qa);
    }
    let create;
    panel.oncancel = event => {
        if (panel.getAttribute("aria-busy") === "true") event.preventDefault();
    };
    filter.onchange = due.onchange = browse;
    panel.append(row(node("h3", "块闪卡与问答卡"), button("关闭", () => panel.close())));
    if (list.writable && note?.structured && note.book === book && !note.trash) {
        if (list.initialize) footer.textContent = "首次制卡时将在本地副本创建思源 v2 闪卡库。";
        const identity = {id:note.id, revision:note.revision};
        const doc = await api("document", identity);
        const picker = node("select");
        picker.id = "cardBlock";
        picker.setAttribute("aria-label", "选择当前文档的块");
        picker.append(new Option("选择当前文档的段落或标题", ""));
        for (const block of doc.Children || []) {
            if (!block.ID || !["NodeParagraph", "NodeHeading"].includes(block.Type)) continue;
            const title = excerpt(block).trim().slice(0, 90);
            if (title) picker.append(new Option(title, block.ID));
        }
        const add = button("制卡", async () => {
            add.disabled = true;
            try {
                await api("create_card", {...identity, block:picker.value});
                footer.textContent = "已创建块闪卡";
                list = await api("cards", {book});
                filter.value = picker.value = "";
                due.checked = false;
                browse();
            } catch (error) {
                footer.textContent = String(error);
            } finally {
                add.disabled = !picker.value;
            }
        });
        add.id = "cardAdd";
        add.disabled = true;
        picker.onchange = () => { add.disabled = !picker.value; };
        create = row(picker, add);
        panel.append(create);
    } else if (list.writable && note && note.book === book && !note.trash) {
        const prepare = button("生成段落并制卡", async () => {
            if (panel.inert) return;
            panel.inert = true;
            panel.setAttribute("aria-busy","true");
            try {
                await api("prepare_card_source",{book,id:note.id,revision:note.revision});
                panel.close();
                onPrepared(note.id,book);
            } catch (error) {
                footer.textContent = String(error);
            } finally {
                panel.inert = false;
                panel.removeAttribute("aria-busy");
            }
        });
        prepare.id = "cardPrepare";
        create = row(prepare);
        panel.append(create);
        footer.textContent = "按空行拆分当前笔记，保留原文字和历史。生成后使用块编辑，不会自动创建闪卡。";
    } else if (!list.writable) {
        footer.textContent = "请导入完整工作空间。旧版卡库需先在思源中迁移到 v2。";
    }
    content.className = "cardList";
    panel.append(controls, summary, content, footer);
    browse();
    document.body.append(panel);
    panel.showModal();
}
