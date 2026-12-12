"""Run via the ignored native_history_and_management_round_trip Rust test."""
import os
from pathlib import Path
import sys
import time

sys.dont_write_bytecode = True
from api_native import kernel_api, post


def api(name, **payload):
    response = post(base, "flashcard/" + name, payload)
    assert response["code"] == 0, (name, response)
    return response["data"]


def current(kind, identity):
    return api("getEntity", entityType=kind, entityID=identity)["revision"]


folder, sid, front, back = sys.argv[1:]
with kernel_api(Path(folder), Path(os.environ["OBOBSANG_CARD_APP"]).resolve(),
                Path(os.environ["OBOBSANG_CARD_KERNEL"]).resolve()) as base:
    assert not api("listConflicts", limit=100)
    versions = api("getSourceHistory", sourceID=sid, limit=10, offset=0)["versions"]
    assert len(versions) == 3
    expected = {(0, 1, 2): ["forward", "reverse"], (0, 2, 1, 3): ["forward"], (2, 0): ["forward", "reverse"]}
    for revision in versions:
        version = api("getSourceHistory", sourceID=sid, revisionID=revision["revisionID"])
        ids = tuple(int(r["entityID"][13]) for r in version["references"])
        assert expected.pop(ids) == version["modes"]
    assert not expected
    for card, actions in [(front, ["bury", "unbury", "suspend"]), (back, ["remove"])]:
        history = api("getCardHistory", cardID=card, limit=10, offset=0)["events"]
        assert sorted(e["payload"]["action"] for e in history if e["eventType"] == "cardStateChanged") == sorted(actions)
    state = current("reviewState", front)
    assert state["payload"]["suspended"] and not state["payload"].get("buriedUntil")
    at = int(time.time() * 1000)
    api("manageCards", operationID="go-resume", cardIDs=[front], action="resume",
        changedAt=at, expectedStateRevisions={front: state["revisionID"]})
    api("updateBasicDirection", operationID="go-direction", sourceID=sid, direction="bidirectional",
        expectedRevision=current("cardSource", sid)["revisionID"], updatedAt=at)
    assert current("card", back)["payload"]["generationStatus"] == "deleted"
    queued = api("startSession", operationID="go-session", sessionID="pending-source-edit", cardIDs=[front],
                 reviewMode="normal", now=at, newLimit=1, reviewLimit=1)
    assert queued["sessionCards"][0]["cardID"] == front
