"use strict";

// Imported only by the upstream desktop toolbar via platform.cjs.
let apply, pending = false, generation = 0;
const invoke = action => window.__TAURI__.core.invoke("renderer_window", {action});
const report = error => console.error("Window operation failed", error);

async function refresh() {
    const request = ++generation;
    try {
        const [maximized, fullscreen] = await invoke("state");
        if (request !== generation) return;
        apply(maximized ? "maximize" : "unmaximize");
        apply(fullscreen ? "enter-full-screen" : "leave-full-screen");
    } catch (error) {
        report(error);
    }
}

function schedule() {
    if (pending) return;
    pending = true;
    window.requestAnimationFrame(() => {
        pending = false;
        refresh();
    });
}

function send(action) {
    invoke(action).then(() => {
        if (["maximize", "restore", "toggle"].includes(action)) schedule();
    }).catch(report);
}

function drag(event) {
    if (event.button !== 0 || event.defaultPrevented || !(event.target instanceof Element)) return;
    const target = event.target;
    if (!target.matches("#toolbar > #drag, #toolbar > .toolbar__window-gap, " +
        ".body--toolbar-hide .layout-tab-bar--readonly .item--readonly > .fn__flex-1[data-obobsang-drag], " +
        ".fullscreen > .protyle-breadcrumb > .protyle-breadcrumb__space, .fullscreen > .block__icons > .fn__flex-1")) return;
    const title = document.querySelector("#toolbar > #drag");
    if (!title || title.dataset.topbarReordering === "true") return;
    // Same gesture as Tauri's drag-region handler. The compositor can consume
    // mouseup, so toggle on the second press rather than waiting for dblclick.
    event.preventDefault();
    event.stopImmediatePropagation();
    send(event.detail === 2 ? "toggle" : "drag");
}

function mount(initWindowControls, applyWindowState) {
    const controls = document.getElementById("windowControls");
    if (!controls) return;
    controls.replaceChildren();
    initWindowControls(controls, () => send("close"));
    if (!apply) {
        window.addEventListener("resize", schedule);
        window.addEventListener("focus", () => {
            apply("focus");
            schedule();
        });
        window.addEventListener("blur", () => apply("blur"));
        document.addEventListener("mousedown", drag, true);
    }
    apply = applyWindowState;
    refresh();
}

exports.send = send;
exports.mount = mount;
