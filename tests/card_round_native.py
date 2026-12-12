"""Real SiYuan round interoperability. Only invoked with temporary workspaces."""
import os
from pathlib import Path
import sys
import time

sys.dont_write_bytecode = True
from api_native import kernel_api, post

folder, mode, key, *ids = sys.argv[1:]
app = Path(os.environ.get("OBOBSANG_CARD_APP", "../siyuanVIP/app")).resolve()
kernel = Path(os.environ.get("OBOBSANG_CARD_KERNEL", "../.siyuan-dev/SiYuan-Kernel")).resolve()


def api(op, **body):
    result = post(base, "flashcard/" + op, body)
    assert result["code"] == 0, (op, result)
    return result["data"]


def inspect():
    session = api("getEntity", entityType="studySession", entityID=key)["revision"]["payload"]
    queue = api("getSessionQueue", sessionID=key)["cards"]
    assert [c["sessionCard"]["cardID"] for c in queue] == session["cardIDs"]
    assert len(queue) == 2 and queue[1]["sessionCard"]["skipReason"] == "siblingBuried", queue
    assert queue[1]["reviewState"]["buriedUntil"] == session["reviewDayEnd"]
    card = queue[0]["sessionCard"]["cardID"]
    assert queue[0]["sessionCard"]["status"] == "reviewed"
    history = api("getCardHistory", cardID=card, limit=20, offset=0)["events"]
    assert sum(e["eventType"] == "reviewUndone" for e in history) == 1, history
    state = queue[0]["reviewState"]
    if mode == "resume":
        assert session["status"] == "active" and state["state"] == "learning"
        api("reviewCard", operationID="native-resume", sessionID=key, cardID=card,
            rating="easy", durationMS=111, reviewMode="normal", learnAhead=True,
            reviewedAt=int(time.time() * 1000), stateRevisionID=state["stateRevisionID"],
            buryUntil=session["reviewDayEnd"])
    else:
        assert mode == "completed" and session["status"] == "completed" and state["state"] == "review"


with kernel_api(Path(folder), app, kernel) as base:
    if mode == "seed":
        api("setReviewSetMemberships", operationID="native-members", reviewSetID=key,
            cardIDs=ids, mode="include", changedAt=int(time.time() * 1000))
    else:
        inspect()
