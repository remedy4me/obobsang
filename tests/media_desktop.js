// Runs only in a disposable smoke WebView. Measure real media progression,
// including a native decoder frame, and track object URL ownership.
(async () => {
    const el=id=>document.getElementById(id);
    const $=selector=>document.querySelector(selector);
    const finish=error=>window.__TAURI__.core.invoke("finish",{error});
    const wait=async(label,predicate)=>{
        for (let i=0;i<400;i++) {
            if (predicate()) return;
            await new Promise(resolve=>setTimeout(resolve,50));
        }
        const player=$("#reader audio,#reader video");
        throw Error([label,el("message").textContent,el("status").textContent,
            $(".mediaError")?.textContent,$(".mediaStatus")?.textContent,
            player?.readyState,player?.duration,player?.currentTime,player?.error?.message].join(" / "));
    };
    const buttons=()=>[...document.querySelectorAll("#reader .mediaOpen")];
    const idle=()=>!el("editor").inert && !el("dialog").inert;
    const urls=new Set();
    const create=URL.createObjectURL.bind(URL),revoke=URL.revokeObjectURL.bind(URL);
    URL.createObjectURL=blob=>{
        const url=create(blob);
        if (blob.type.startsWith("audio/") || blob.type.startsWith("video/")) urls.add(url);
        return url;
    };
    URL.revokeObjectURL=url=>{urls.delete(url);revoke(url);};
    async function open(index,tag,expected) {
        buttons()[index].click();
        const item=()=>buttons()[index].parentElement.querySelector(tag);
        await wait("metadata "+index,()=>item()?.readyState>=2 && !item().seeking &&
            Math.abs(item().currentTime-expected)<0.18 && urls.size===1);
        if (!item().paused || !item().src.startsWith("blob:")) throw Error("must open local and paused");
        return item();
    }
    async function progress(player){
        player.muted=true;
        const start=player.currentTime;
        await player.play();
        await wait("native playback",()=>player.currentTime>start+0.16 && !player.paused);
        player.pause();
    }
    try {
        await wait("ready",()=>idle() && el("status").textContent==="本地工作区");
        el("workspace").click();
        el("name").value=window.mediaFixture;
        el("name").dispatchEvent(new Event("input",{bubbles:true}));
        el("confirm").click();
        await wait("import",()=>idle() && buttons().length===6 && el("title").value==="本地媒体");
        if (urls.size || $("#reader audio,#reader video")) throw Error("unexpected autoplay or eager load");
        let audio=await open(0,"audio",0);
        await progress(audio);
        const speed=$(".mediaTools select");
        speed.value="1.25";
        speed.dispatchEvent(new Event("change",{bubbles:true}));
        if (audio.playbackRate!==1.25) throw Error("speed");
        $(".mediaTools button:nth-child(2)").click();
        await wait("seek forward",()=>audio.currentTime>5 && !audio.seeking);
        const remembered=audio.currentTime;
        $(".mediaClose").click();
        if (audio.hasAttribute("src") || !audio.paused || urls.size) throw Error("audio handle leaked");
        audio=await open(0,"audio",remembered);
        const video=await open(1,"video",1);
        if (audio.hasAttribute("src")) throw Error("previous audio still attached");
        await progress(video);
        if (video.videoWidth!==160 || video.videoHeight!==90) throw Error("VP8 frame");
        const clip=await open(2,"audio",1.25);
        clip.muted=true;
        await clip.play();
        await wait("fragment stop",()=>clip.paused && clip.currentTime>=2.70 && clip.currentTime<3.6);
        $(".mediaClose").click();
        for(const [index,text] of [[3,"找不到"],[4,"损坏"],[5,"本地附件"]]){
            const opener=buttons()[index];
            opener.click();
            await wait("media error "+index,()=>opener.parentElement.querySelector(".mediaError")?.textContent.includes(text));
            if (urls.size) throw Error("URL allocated on rejected media");
        }
        audio=await open(0,"audio",remembered);
        audio.currentTime=2.25;
        await wait("timestamp",()=>!audio.seeking && Math.abs(audio.currentTime-2.25)<0.05);
        $(".mediaTools button:nth-child(4)").click();
        $(".mediaCaption input").value="桌面时间标记";
        $(".mediaCaption button").click();
        await wait("saved",()=>idle() && !urls.size && buttons().length===7 && buttons()[6].textContent.includes("桌面时间标记"));
        const linked=await open(6,"audio",2.25);
        await progress(linked);
        [...document.querySelectorAll("#items button")].find(b=>b.textContent==="另一篇").click();
        await wait("switch",()=>idle() && el("title").value==="另一篇");
        if (urls.size || linked.hasAttribute("src") || !linked.paused) throw Error("playback after navigation");
        await finish("");
    } catch(error) {
        await finish(String(error)+" "+error.stack);
    }
})();
