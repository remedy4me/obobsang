// Synthetic, per-run loopback test, never connected to a real bucket.
(async () => {
    const config = JSON.parse(window.testBucketJSON);
    delete window.testBucketJSON;
    const el = id => document.getElementById(id);
    const get = name => el("transfer" + name);
    const verify = (ok, label) => { if (!ok) throw Error(label); };
    const wait = async (label, ready) => {
        for (let i = 0; i < 600; ++i) {
            if (ready()) return;
            await new Promise(resolve => setTimeout(resolve, 50));
        }
        throw Error(label);
    };
    function mode(kind) {
        get("Modes").querySelector('[data-kind="' + kind + '"]').click();
    }
    const values = {
        Endpoint:"endpoint", Region:"region", Bucket:"bucket", AccessKey:"access_key", Password:"secret_key",
        SessionToken:"session_token", Key:"key", Source:"source"
    };
    function fill() {
        for (const [name, key] of Object.entries(values)) if (get(name)) get(name).value = config[key];
    }
    function checkSecrets() {
        verify(!get("Dialog").querySelector("input[type=password]:not([autocomplete=off])"),"autocomplete");
        for (const key of ["AccessKey","Password","SessionToken","Key"]) {
            verify(get(key).type === "password" && !get(key).value, "retained field " + key);
            verify(!get("Dialog").textContent.includes(config[values[key]]), "leaked " + key);
        }
    }
    async function run(label, stage) {
        get("Submit").click();
        await wait(label, () => get("Dialog").getAttribute("aria-busy") === "false");
        const error = get("Error").textContent;
        checkSecrets();
        if (stage === "error") {
            verify(error && get("Review").hidden && get("Result").hidden, label);
            return;
        }
        if (error) throw Error(label + " / " + error);
        verify(!get(stage).hidden, label);
    }
    const finish = error => window.__TAURI__.core.invoke("finish", {error});
    try {
        await wait("startup", () => el("book").options.length > 1 && el("status").innerText !== "正在读取…");
        el("repository").click();
        await wait("ready", () => el("repoS3") && !el("repoS3").hidden);
        el("repoS3").click();
        await wait("S3", () => get("Dialog")?.open && !el("repoDialog"));
        verify(get("Title").textContent.includes("S3") && !get("Directory"), "S3 fields");
        fill();
        get("Style").value = "virtual";
        await run("reject numeric virtual host", "error");
        fill();
        get("Style").value = "path";
        await run("empty bucket", "Result");
        verify(get("Result").textContent.includes("远端为空"),"empty");
        mode("upload");
        fill();
        await run("inspect", "Review");
        const text = get("Review").textContent;
        verify([config.tip, config.bucket, config.region, "repo/"].every(k => text.includes(k)), "confirm target");
        get("Reset").click();
        checkSecrets();
        fill();
        await run("inspect after cancel", "Review");
        await run("publish", "Result");
        const version = get("Token")?.value;
        verify(version && get("Result").textContent.includes(config.tip), "published token");
        fill();
        await run("refuse stale empty version", "error");
        mode("download");
        fill();
        get("Key").value = "";
        await run("check only", "Result");
        verify(!get("Output") && !get("Token") && get("Result").textContent.includes(config.tip), "head only");
        fill();
        await run("inspect download", "Review");
        await run("download", "Result");
        verify(get("Token").value === version && get("Output").value.startsWith("/"), "download revision");
        get("Close").click();
        await wait("close", () => !get("Dialog"));
        await finish("");
    } catch (error) {
        await finish(String(error.message || error) + " / " + (error.stack || ""));
    }
})();
