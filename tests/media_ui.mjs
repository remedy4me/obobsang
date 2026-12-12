import assert from "node:assert/strict";
import {candidate,nodePath,limits,clock} from "../ui/media.js";

const video={Type:"NodeVideo",Data:"<video>"};
const child={Type:"NodeTextMark",TextMarkType:"strong a",TextMarkAHref:"assets/声音.wav?box=box#t=1.125"};
const doc={Children:[video,{Children:[child]}]};
assert.deepEqual(nodePath(doc,child),[1,0]);
assert.throws(()=>nodePath(doc,{...child}));
assert.ok(candidate(video) && candidate(child));
for (const href of ["https://x.org/sound.wav","data:audio/mp3","file:///home/test.webm","assets/a.png","assets/a.webm.doc"]) {
    assert.equal(candidate({...child,TextMarkAHref:href}),false);
}
assert.deepEqual(limits({start_ms:1250,end_ms:3000},10,1.75),{position:1.25,start:1.25,end:3});
assert.deepEqual(limits({start_ms:null,end_ms:null},10,2),{position:2,start:0,end:10});
assert.equal(limits({start_ms:null,end_ms:null},10,10).position,0);
for (const d of [1,0,NaN,Infinity]) assert.throws(()=>limits({start_ms:1000,end_ms:null},d));
assert.equal(clock(65.7),"01:05");
assert.equal(clock(7200),"02:00:00");
console.log("Media controls, playback scope and timestamp boundaries verified.");
