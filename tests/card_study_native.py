"""Native half of tests/card_study.rs. Runs against temporary workspaces only."""
import json
import os
from pathlib import Path
import sys
import time

sys.dont_write_bytecode = True
from api_native import BOX, DOC, kernel_api, post

folder = Path(sys.argv[1]).resolve()
mode = sys.argv[2]
data = folder / "workspace/data"
blocks = [f"2026102200000{i}-study0{i}" for i in range(3)]
if mode == "seed":
    conf = data / BOX / ".siyuan/conf.json"
    conf.parent.mkdir(parents=True)
    conf.write_text(json.dumps({"name": "Study", "closed": False}))
    doc = {"ID": DOC, "Type": "NodeDocument", "Spec": "2",
           "Properties": {"id": DOC, "updated": DOC[:14], "title": "Planets", "type": "doc"},
           "Children": [{"ID": i, "Type": "NodeParagraph", "Properties": {"id": i, "updated": i[:14]},
                         "Children": [{"Type": "NodeText", "Data": text}]}
                        for i, text in zip(blocks, ["Red planet?", "Mars", "火星"])]}
    (data / BOX / f"{DOC}.sy").write_text(json.dumps(doc, ensure_ascii=False))


def api(op, **body):
    result = post(base, "flashcard/" + op, body)
    assert result["code"] == 0, (op, result)
    return result["data"]


def entity(kind, identity):
    return api("getEntity", entityType=kind, entityID=identity)["revision"]["payload"]


def inspect():
    card, sibling, until = sys.argv[3:6]
    other = entity("reviewState", sibling)
    assert other["buriedUntil"] == int(until) and other["buriedReason"] == "sibling", other
    assert other["state"] == "new" and other["reps"] == 0, other
    history = api("getCardHistory", cardID=card, limit=10, offset=0)["events"]
    events = [e["payload"] for e in history if e["eventType"] == "review"]
    first = next(e for e in events if e["rating"] == "again")
    session = first["sessionID"]
    state = entity("reviewState", card)
    queue = api("getSessionQueue", sessionID=session)["cards"]
    assert len(queue) == 1 and queue[0]["sessionCard"]["status"] == "reviewed", queue
    assert queue[0]["reviewState"] == state
    if mode == "resume":
        assert len(events) == 1 and state["state"] == "learning"
        # Have SiYuan itself recognize the local same-batch repeat, then
        # compare its FSRS result at the exact Rust review timestamp.
        result = api("reviewCard", operationID="native-early", cardID=card, sessionID=session,
                     buryUntil=int(until), learnAhead=True, rating="good", durationMS=120, reviewMode="normal",
                     reviewedAt=int(sys.argv[6]), stateRevisionID=state["stateRevisionID"])
        state = result["afterState"]
    else:
        assert mode == "finished" and len(events) == 2
        second = next(e for e in events if e["rating"] == "good")
        assert second["sessionID"] == session and second["schedulerInput"]["learnAhead"] is True
        assert entity("studySession", session)["status"] == "completed"
        state.pop("cardID")
    state.pop("stateRevisionID")
    (folder / "state.json").write_text(json.dumps(state))


with kernel_api(folder, Path(os.environ["OBOBSANG_CARD_APP"]).resolve(),
                Path(os.environ["OBOBSANG_CARD_KERNEL"]).resolve()) as base:
    if mode == "seed":
        api("createBasicSource", operationID="create-qa", sourceID="qa-planets",
            direction="bidirectional", blockIDs=blocks, createdAt=int(time.time()*1000) - 60000)
    else:
        inspect()
