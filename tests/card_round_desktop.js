// Injected only by --features smoke, against two synthetic notebooks.
(async () => {
    const el = id => document.getElementById(id);
    const find = selector => document.querySelector("#studyRound " + selector);
    const finish = error => window.__TAURI__.core.invoke("finish",{error});
    const api = (op,args={}) => window.__TAURI__.core.invoke("dispatch",{action:{op,...args}});
    const ready = () => el("studyRound")?.getAttribute("aria-busy") === "false";
    async function wait(label,test) {
        for (let i=0; i<180; i++) {
            if (test()) return;
            await new Promise(resolve => setTimeout(resolve,50));
        }
        throw Error([label,el("message")?.innerText,el("dialogError")?.innerText,
            el("cardBrowser")?.innerText,el("studyRound")?.innerText].join(" / "));
    }
    const progress = count => ready() && el("roundProgress")?.innerText.includes("完成 " + count + " / 2");
    async function answer() {
        el("roundReveal").click();
        if (!el("roundAnswer").innerText.startsWith("答案")) throw Error("answer missing");
        const grade = find('[data-rating="easy"]');
        grade.click();
        grade.click();
    }
    try {
        await wait("bootstrap", () => el("book").options.length>1 && el("status").innerText!=="正在读取…");
        const resume = window.cardRoundFixture==="resume";
        if (!resume) {
            el("workspace").click();
            el("name").value=window.cardRoundFixture;
            el("name").dispatchEvent(new Event("input"));
            el("confirm").click();
            await wait("import",()=> !el("editor").inert && !el("dialog").open && !el("cards").hidden);
            const books=(await api("books")).filter(b=>b.name.startsWith("学科"));
            if (books.length!==2) throw Error("missing test notebooks");
            for (const b of books) {
                const [{id}]=await api("tree",{book:b.id});
                const [c]=await api("card_blocks",{book:b.id,note:id});
                await api("create_card",{id,revision:c.pick.revision,block:c.pick.block});
            }
        } else {
            el("book").value=[...el("book").options].find(o=>o.textContent==="学科0").value;
            el("book").dispatchEvent(new Event("change"));
            await wait("selected book",()=>!el("editor").inert && !el("cards").hidden);
        }
        el("cards").click();
        await wait("browser",()=>el("cardBrowser")?.open && el("cardRounds"));
        el("cardRounds").click();
        await wait("rounds",()=>ready() && el("roundStart"));
        if (!resume) {
            const other=find('input[name="roundBook"]:not(:checked)');
            other.click();
            if (!el("roundStart").disabled) throw Error("stale selection accepted");
            el("roundUpdate").click();
            await wait("plan",()=>ready() && el("roundCount")?.innerText.includes("可学 2 张"));
            el("roundStart").click();
            await wait("round",()=>progress(0));
            await answer();
            await wait("first grade",()=>progress(1) && el("roundUndo"));
            el("roundUndo").click();
            await wait("undo",()=>progress(0) && !el("roundUndo") && el("roundScores").innerText.includes("简单 0"));
            await answer();
            await wait("second grade",()=>progress(1));
            el("roundAbandon").click();
            el("roundBack").click();
            if (!el("roundAbandon")) throw Error("cancel failed");
        } else {
            find(".roundResume").click();
            await wait("resume",()=>progress(1) && !el("roundUndo") && el("roundScores").innerText.includes("简单 1"));
            await answer();
            await wait("complete",()=>progress(2) && el("roundFinish"));
            el("roundFinish").click();
            await wait("closed",()=>ready() && el("roundStart")?.disabled && !find(".roundResume"));
        }
        el("roundClose").click();
        await wait("back",()=>!el("studyRound") && !el("cardBrowser").inert);
        el("cardBrowser").close();
        await finish("");
    } catch (error) {
        await finish(String(error));
    }
})();
