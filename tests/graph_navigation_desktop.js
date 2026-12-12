// Run against the disposable test-a / test-b / test-c fixture.
window.graphNavigationSmoke = async (el,input,wait) => {
    const ready=()=>!el("graphFind").disabled;
    const hit=()=>el("graphHits").querySelector(".graph-hit");
    el("graphBacklinks").click();
    await wait("incoming paragraph",()=>ready() && hit()?.dataset.block==="source-p" && hit().innerText.includes("来源前文"));
    el("graphChildren").click();
    await wait("direct document references",()=>ready() && !hit());
    el("graphChildren").click();
    await wait("restore child references",()=>ready() && hit());
    el("graphMentions").click();
    await wait("unlinked mention",()=>ready() && hit()?.dataset.block==="mention-p" && hit().querySelector("mark")?.textContent==="test-b");
    input("graphKeyword","无匹配");
    el("graphFind").click();
    await wait("no matching mentions",()=>ready() && !hit());
    input("graphKeyword","提及");
    el("graphFind").click();
    await wait("matching mention",()=>ready() && hit()?.dataset.block==="mention-p");
    hit().click();
    await wait("mention jump",()=>el("title").value==="test-c" && !el("editor").inert && !el("graphDialog")?.open);
    el("graph").click();
    await wait("open graph from mention",()=>el("graphDialog")?.open);
};
