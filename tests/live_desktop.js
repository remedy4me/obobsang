// Loaded only in the isolated desktop smoke profile. Exercise real WebKit
// ranges, the reader and IPC. Synthetic composition covers event ordering,
// not a particular operating system's IME candidate window.
window.runLiveSmoke = async (el,wait) => {
    const reader = el("reader"), fixture = window.testLive;
    const previous = () => el("items").querySelector('button[aria-current="true"]')?.textContent;
    const before = previous();
    const files = new DataTransfer();
    files.items.add(new File([JSON.stringify(fixture)],fixture.ID + ".sy"));
    el("files").files = files.files;
    el("files").dispatchEvent(new Event("change"));
    const byId = node => reader.querySelector('[data-block="' + node.ID + '"]');
    const [first,refs,heading,quote] = fixture.Children;
    const active = () => reader.querySelector('[contenteditable="true"]');
    const ready = () => !el("editor").inert && !el("liveTools").hidden && !!active();
    const check = (condition,label) => {
        if (!condition) throw Error(label + " / " + el("liveReason").textContent + " / " +
            (active()?.textContent ?? "no editing host"));
    };
    const select = (index,start,end=start) => {
        let leaf = active().querySelector('[data-live-run="' + index + '"]:not(.liveToken)');
        check(leaf,"live leaf " + index);
        while (leaf.firstChild) leaf = leaf.firstChild;
        const range = document.createRange();
        range.setStart(leaf,start);
        range.setEnd(leaf,end);
        const selection = getSelection();
        selection.removeAllRanges();
        selection.addRange(range);
    };
    const key = (key,args={}) => active().dispatchEvent(new KeyboardEvent("keydown",{
        key,bubbles:true,cancelable:true,...args
    }));
    function send(type,properties={}) {
        const event = new Event(type,{bubbles:true,cancelable:true});
        for (const [key,value] of Object.entries(properties)) Object.defineProperty(event,key,{value});
        active().dispatchEvent(event);
    }
    const type = data => send("beforeinput",{inputType:"insertText",data});
    const double = node => byId(node).dispatchEvent(new MouseEvent("dblclick",{bubbles:true,cancelable:true}));
    await wait("load inline fixture", () => !el("editor").inert && el("title").value === fixture.Properties.title &&
        !el("liveOpen").hidden && byId(first));
    double(first);
    check(ready() && active() === byId(first),"activate by double click");
    select(0,1);
    key("b",{ctrlKey:true});
    send("compositionstart");
    active().querySelector("[data-live-run]").firstChild.data = "首zh段";
    send("input",{isComposing:true,inputType:"insertCompositionText",data:"zh"});
    key("Enter",{isComposing:true});
    check(active() === byId(first) && active().textContent.includes("zh"),"IME accidentally split");
    send("compositionend",{data:"中文"});
    check(active().querySelector("strong")?.textContent === "中文","IME styles");
    select(1,2);
    type("🌱");
    check(active().textContent === "首中文🌱段样式","continuous input");
    key("s",{ctrlKey:true});
    await wait("inline save without focus loss", () => ready() && el("status").textContent.includes("已保存") &&
        !el("liveUndo").disabled && document.activeElement === active());
    el("liveUndo").click();
    await wait("undo saved inline batch", () => ready() && active().textContent === "首段样式");
    el("liveRedo").click();
    await wait("redo saved inline batch", () => ready() && active().textContent === "首中文🌱段样式");

    select(1,4);
    key("Enter");
    type("连续");
    check(active() !== byId(first) && active().textContent === "连续段样式","typing immediately after Enter");
    select(0,0);
    key("Backspace");
    check(active() === byId(first) && active().textContent === "首中文🌱连续段样式","merge by Backspace");
    select(2,2);
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/html","<img src=x onerror=alert(1)>");
    clipboardData.setData("text/plain","<img src=x>\n第二行");
    send("paste",{clipboardData});
    check(!reader.querySelector("img") && byId(first).textContent.endsWith("<img src=x>") &&
        active().textContent === "第二行段样式","paste literal text and split");
    el("liveUndo").click();
    check(active() === byId(first) && !active().textContent.includes("img"),"undo local paste");

    byId(refs).click();
    check(active() === byId(refs) && active().querySelectorAll(".liveToken").length === 2,"protected tokens");
    key("a",{ctrlKey:true});
    type("不可覆盖");
    check(active().querySelector(".reference") && !active().textContent.includes("不可覆盖"),"protected selection");
    byId(quote.Children[1]).click();
    select(0,1);
    key("Enter");
    type("续写");
    check(active().textContent === "续写述","nested split and input");
    el("blocks").click();
    await wait("advanced editor after inline save", () => el("blockEditor").open && !el("blockEditor").inert);
    el("blockCancel").click();
    await wait("return from advanced editor", () => !el("blockEditor").open && !el("editor").inert);
    el("liveOpen").click();
    byId(heading).click();
    select(0,0);
    type("自动");
    await wait("inline autosave and heading update", () => ready() && el("status").textContent.includes("已保存") &&
        active() === byId(heading) && el("headings").textContent.includes("自动第三段"));
    select(0,2);
    type("保存");
    el("search").value = "siyuan://blocks/"+first.ID;
    el("search").dispatchEvent(new Event("input"));
    el("search").dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true,cancelable:true}));
    await wait("flush draft before navigating a block link", () => !el("editor").inert && !active() &&
        !el("search").value && byId(heading)?.textContent === "自动保存第三段");
    const api = action => window.__TAURI__.core.invoke("dispatch",{action});
    const {id} = await api({op:"open_link",link:"siyuan://blocks/"+first.ID});
    const {revision} = await api({op:"get",id});
    const doc = await api({op:"document",id,revision});
    check(doc.Children[3].Children[2].Children[0].Data === "续写述" &&
        doc.Children[1].Children[0].TextMarkBlockRefID === first.ID,"nested and reference persisted");

    // Real stale revision using the native store, without delivering a
    // BroadcastChannel warning to the originating WebView.
    double(first);
    select(0,0);
    type("本地");
    await api({op:"edit",id,revision,edits:[{kind:"text",path:[0,0],text:"另一个窗口"}]});
    el("blocks").click();
    await wait("protect stale inline draft", () => ready() && !el("liveFailure").hidden && !el("copy").hidden);
    check(active().textContent.startsWith("本地") && !el("blockEditor").open,"stale save navigated");
    const oldConfirm = window.confirm;
    try {
        window.confirm = () => true;
        el("liveReload").click();
        await wait("discard after explicit confirmation", () => !el("editor").inert && !active() &&
            byId(first)?.textContent.startsWith("另一个窗口"));
    } finally { window.confirm = oldConfirm; }
    el("remove").click();
    await wait("retire inline fixture", () => !el("editor").inert && el("title").value !== fixture.Properties.title);
    const prior = [...el("items").querySelectorAll("button[aria-current]")].find(b => b.textContent === before);
    if (prior && before !== previous()) {
        prior.click();
        await wait("return after inline fixture", () => !el("editor").inert && previous() === before);
    }
};
