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

export async function openCards(api, book, note, onSelect) {
    let list = await api("cards", {book});
    const panel = node("dialog");
    panel.id = "cardBrowser";
    panel.setAttribute("aria-label", "块闪卡");
    panel.onclose = () => panel.remove();
    const content = node("div");
    const footer = node("p");
    footer.setAttribute("role", "status");
    const filter = node("select");
    filter.setAttribute("aria-label", "手动复习集");
    filter.append(new Option("所有块闪卡", ""));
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
    function browse() {
        const cards = picked();
        const skipped = list.skipped ? " · 工作空间另有 " + list.skipped + " 张非活动或不支持的卡" : "";
        summary.textContent = "本笔记本 " + cards.length + " 张 · 仅显示手动加入的复习集关系" + skipped;
        preview.disabled = !cards.length;
        content.replaceChildren();
        if (!cards.length) content.append(node("p", "没有符合条件的块闪卡。"));
        for (const card of cards) {
            const link = button("", () => jump(card));
            link.className = "cardEntry";
            const status = card.suspended ? "暂停" : card.buried_until > Date.now() ? "已搁置" : states[card.state] || card.state;
            const date = new Date(card.due).toLocaleString();
            link.append(node("b", card.title || "无标题"), node("span", card.content.slice(0, 140)), node("small", status + " · 到期时间 " + date));
            link.title = "打开来源块";
            content.append(link);
        }
        content.scrollTop = 0;
    }
    function practice(cards, index) {
        const card = cards[index];
        if (!card) return browse();
        const answer = node("p", card.content);
        answer.hidden = true;
        answer.className = "cardAnswer";
        const next = button("显示原文", () => {
            if (!answer.hidden) return practice(cards, index + 1);
            answer.hidden = false;
            next.textContent = index + 1 === cards.length ? "完成" : "下一张";
        });
        content.replaceChildren(
            row(node("small", (index + 1) + " / " + cards.length + " · 自测不会更改排期"), button("返回列表", browse)),
            node("h3", card.title || "无标题"), node("p", "试着回想这个块的内容。"), answer,
            row(button("来源块", () => jump(card)), next)
        );
        content.scrollTop = 0;
        next.focus();
    }
    const preview = button("自测", () => practice(picked(), 0));
    filter.onchange = due.onchange = browse;
    panel.append(row(node("h3", "块闪卡"), button("关闭", () => panel.close())));
    if (list.writable && note && note.book === book && !note.trash) {
        if (list.initialize) footer.textContent = "首次制卡时将在本地副本创建思源 v2 闪卡库。";
        const identity = {id:note.id, revision:note.revision};
        const doc = await api("document", identity);
        const picker = node("select");
        picker.id = "cardBlock";
        picker.setAttribute("aria-label", "选择当前文档的块");
        picker.append(new Option("选择当前文档的段落或标题", ""));
        for (const block of doc.Children) {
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
        panel.append(row(picker, add));
    } else if (!list.writable) {
        footer.textContent = "请导入完整工作空间。旧版卡库需先在思源中迁移到 v2。";
    }
    content.className = "cardList";
    panel.append(row(filter, label, preview), summary, content, footer);
    browse();
    document.body.append(panel);
    panel.showModal();
}
