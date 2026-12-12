// A launch event only signals work. The native process owns the FIFO and
// keeps its head until we explicitly acknowledge that serial.
export function installLaunchQueue({api, transition, review, navigate, notify}) {
    const blocked = () => !!document.querySelector("dialog[open]");
    let requested = false, running = false, paused = false;
    let target = null, handled = false;

    async function drain() {
        if (running || paused) return;
        running = true;
        try {
            while (!blocked()) {
                if (!target) {
                    if (!requested) break;
                    requested = false;
                    // Poll outside transition: an empty queue must not touch
                    // an editor's focus, selection or unsaved text.
                    target = await api("launch_target");
                    if (!target || blocked()) continue;
                }
                const {serial, file, id, block, error} = target;
                if (!handled) {
                    if (error != null) {
                        notify(String(error));
                    } else {
                        let entered = false, deferred = false, closed, failure;
                        await transition(async () => {
                            entered = true;
                            // A preceding queued action may have opened a dialog.
                            if (blocked()) { deferred = true; return; }
                            if (file) {
                                let onClose;
                                closed = new Promise(resolve => { onClose = resolve; });
                                try { await review(file, serial, onClose); }
                                catch (reason) { failure = String(reason); }
                            } else {
                                try { await navigate({id, block}); }
                                catch (reason) { notify(String(reason)); }
                            }
                        });
                        // transition catches save errors itself. Keep the
                        // request until a later successful save or new launch.
                        if (!entered) { paused = true; break; }
                        if (deferred) continue;
                        if (failure != null) throw Error(failure);
                        // File import and navigation can themselves enqueue a
                        // transition. Never hold the app's queue while waiting.
                        if (closed) await closed;
                    }
                    handled = true;
                }
                // If acknowledgement fails, retry it without reopening or
                // importing an already handled file.
                await api("finish_launch", {serial});
                target = null;
                handled = false;
                requested = true;
            }
        } catch (reason) {
            paused = true;
            notify(String(reason));
        } finally {
            running = false;
        }
    }

    function wake() {
        requested = true;
        paused = false;
        void drain();
    }
    window.addEventListener("obobsang-launch", wake);
    document.addEventListener("close", () => {
        if (target || requested) queueMicrotask(drain);
    }, true);
    wake();
    return () => { if (paused) wake(); };
}
