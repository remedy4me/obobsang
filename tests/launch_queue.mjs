// node --test tests/launch_queue.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { installLaunchQueue } from "../ui/launch-queue.js";

const tick = () => new Promise(resolve => setImmediate(resolve));
const signal = () => window.dispatchEvent(new Event("obobsang-launch"));

function setup(queue, flags = {}) {
    globalThis.window = new EventTarget();
    globalThis.document = new EventTarget();
    document.querySelector = () => flags.modal;
    const calls = [], messages = [];
    let close;
    const resume = installLaunchQueue({
        async api(op, args) {
            if (op === "launch_target") {
                calls.push("read");
                return queue[0] || null;
            }
            assert.equal(op, "finish_launch");
            assert.deepEqual(args, {serial:queue[0].serial});
            calls.push("finish " + args.serial);
            if (flags.failFinish) throw Error("ack failed");
            queue.shift();
        },
        async transition(callback) {
            calls.push("transition");
            if (flags.saveFailed) return;
            if (flags.openFirst) flags.modal = true;
            await callback();
        },
        review(file, serial, onClose) {
            calls.push("review " + serial + " " + file.name);
            flags.modal = true;
            close = onClose;
        },
        async navigate({id, block}) { calls.push("jump " + id + " " + block); },
        notify(message) { messages.push(message); }
    });
    function dismiss() {
        flags.modal = false;
        document.dispatchEvent(new Event("close"));
        close?.();
    }
    return {calls, messages, resume, dismiss};
}

test("idle polling leaves the editor untouched and coalesces overlapping signals", async () => {
    const queue = [];
    const {calls, resume, dismiss} = setup(queue);
    await tick();
    resume();
    dismiss();
    await tick();
    assert.deepEqual(calls, ["read"]);
    signal(); // empty result already in flight
    queue.push({serial:1, id:7, block:"abc"});
    signal();
    signal();
    await tick();
    assert.deepEqual(calls, ["read","read","read","transition","jump 7 abc","finish 1","read"]);
});

test("waits for dialogs, including one opened by an earlier queued action", async () => {
    const flags = {modal:true, openFirst:true};
    const {calls, dismiss} = setup([{serial:2, file:{name:"hello.md"}}, {serial:3,error:"invalid"}], flags);
    signal();
    await tick();
    assert.deepEqual(calls, []);
    dismiss();
    await tick();
    assert.deepEqual(calls, ["read","transition"]);
    flags.openFirst = false;
    dismiss();
    await tick();
    signal();
    assert.deepEqual(calls, ["read","transition","transition","review 2 hello.md"]);
    dismiss();
    await tick();
    assert.deepEqual(calls.slice(4), ["finish 2","read","finish 3","read"]);
});

test("failed save pauses without acknowledging or repolling; failed ack never reopens", async () => {
    const flags = {saveFailed:true, failFinish:true};
    const {calls, resume, dismiss, messages} = setup([{serial:4,file:{name:"a.sy"}}, {serial:5,id:1,block:"b"}], flags);
    await tick();
    assert.deepEqual(calls, ["read","transition"]);
    flags.saveFailed = false;
    resume();
    await tick();
    assert.equal(calls.at(-1),"review 4 a.sy");
    dismiss();
    await tick();
    assert.deepEqual(messages, ["Error: ack failed"]);
    flags.failFinish = false;
    resume();
    await tick();
    assert.deepEqual(calls, ["read","transition","transition","review 4 a.sy","finish 4",
        "finish 4","read","transition","jump 1 b","finish 5","read"]);
});
