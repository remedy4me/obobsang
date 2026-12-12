"""Insert below a filtered Protyle row, save, and reopen on a fresh Xvfb.

Use a debug obobsang-siyuan binary and a private D-Bus session. No browser
hooks or direct writes to the imported database: input goes through XTest.
"""
from pathlib import Path
import argparse
import ctypes as C
import json
import re
import tempfile
import time

from api_av_native import AV, FIRST, SECOND, K, TB, V, X, write
from renderer_desktop import Display, Run, check, seed, wait_for
from renderer_workspace_desktop import snapshot


HIDDEN = "20240208161000-noauthr"
GROUP = "20240208161010-group01"
# Native select chips locate visible rows without assuming fonts or header heights.
ALICE, BOB, EMPTY = 0x23C7AB, 0xECAF42, 0xBD33D4
ROWS = [(FIRST, "Alice", ALICE), (SECOND, "Bob", BOB), (HIDDEN, "", EMPTY)]


def fixture(source):
    note = seed(source)
    doc = json.loads(note.read_bytes())
    doc["Children"].insert(1, dict(Type="NodeAttributeView", ID=TB, AttributeViewID=AV,
                                   AttributeViewType="table", Properties={
                                       "id": TB, "updated": TB[:14], "custom-sy-av-view": V}))
    write(note, doc)
    titles, authors, options, groups = [], [], [], []
    for index, (item, name, color) in enumerate(ROWS):
        titles.append(dict(id=f"20240208155932-title0{index}", keyID=K, blockID=item,
                           type="block", isDetached=True, block=dict(content=f"Book {index}")))
        authors.append(dict(id=f"20240208155932-authr0{index}", keyID=X, blockID=item,
                            type="text", text=dict(content=name)))
        label = f"Reading group {index + 1}"
        theme = dict(color="#162327", backgroundColor=f"#{color:06x}")
        options.append(dict(name=label, color=str(index + 1), resolvedColor=dict(light=theme, dark=theme)))
        groups.append(dict(id=f"20240208155932-group0{index}", keyID=GROUP, blockID=item,
                           type="select", mSelect=[dict(content=label, color=str(index + 1))]))
    rule = dict(column=X, operator="Is not empty", value=dict(type="text", text=dict(content="")))
    view = dict(id=V, name="Authors", type="table", itemIds=[FIRST, SECOND, HIDDEN],
                filters=[dict(combination="and", filters=[rule])],
                table=dict(id="20240208155918-j5lys77",
                           columns=[dict(id=key, width="160px") for key in (K, X, GROUP)]))
    av = dict(id=AV, spec=17, name="Books", keyIDs=[K, X, GROUP], viewID=V, views=[view], keyValues=[
        dict(key=dict(id=K, name="Book", type="block"), values=titles),
        dict(key=dict(id=X, name="Author", type="text"), values=authors),
        dict(key=dict(id=GROUP, name="Group", type="select", options=options), values=groups),
    ])
    folder = source / "storage/av"
    folder.mkdir(parents=True)
    write(folder / (AV + ".json"), av)
    return av


def enable_shortcut(profile):
    # The upstream table command has no default shortcut. Give it a binding
    # only in this test profile, just as the split-window case does.
    def bindings(node):
        if isinstance(node, dict):
            return {name: bindings(value) for name, value in node.items()}
        return {"default": node, "custom": node}

    schema = Path(__file__).resolve().parents[1] / "src/renderer_config/shortcuts.json"
    keymap = bindings(json.loads(schema.read_bytes()))
    keymap["editor"]["table"]["insertRowBelow"]["custom"] = "F8"
    profile.mkdir()
    write(profile / "renderer-settings-v1.json", {"keymap": {"revision": 1, "value": keymap}})


def geometry(d):
    # Display.focus positions a 1120x760 client at the origin. Sample only
    # that synthetic client, not the root display. Xvfb uses 24-bit TrueColor.
    d.x.XGetImage.restype = C.c_void_p
    d.x.XGetPixel.restype = C.c_ulong
    image = C.c_void_p(d.x.XGetImage(d.d, d.win, 0, 0, 1120, 760, C.c_ulong(-1), 2))
    check(image.value, "Cannot read the synthetic Protyle window")
    points = {ALICE: [], BOB: [], EMPTY: []}
    try:
        for y in range(120, 744, 3):
            for x in range(250, 1110, 6):
                color = d.x.XGetPixel(image, x, y) & 0xFFFFFF
                if color in points:
                    points[color].append((x, y))
    finally:
        d.x.XDestroyImage(image)
    check(len(points[EMPTY]) < 12, "The empty author row escaped the active filter")
    if min(len(points[ALICE]), len(points[BOB])) < 16:
        return None

    def mid(values):
        return (min(values) + max(values)) // 2

    xs, ys = zip(*points[ALICE])
    gap = mid([y for _, y in points[BOB]]) - mid(ys)
    if gap > 16 and max(xs) - min(xs) > 40:
        # The adjacent Author column is 160px wide and immediately to the left.
        return min(xs) - 90, mid(ys), gap


def select_cell(d, x, y):
    # Clicking once opens the text editor. Drag within the same cell instead
    # so Protyle retains that cell as the keyboard selection/focus.
    def move(px):
        d.fake.XTestFakeMotionEvent(d.d, 0, px, y, 0)
        d.sync()
        time.sleep(.12)

    move(x)
    d.fake.XTestFakeButtonEvent(d.d, 1, 1, 0)
    d.sync()
    time.sleep(.12)
    move(x + 30)
    d.fake.XTestFakeButtonEvent(d.d, 1, 0, 0)
    d.sync()
    time.sleep(.2)


def resource(app):
    rows = app.rows("notes", "SELECT revision,data,edited FROM resources WHERE '/'||path LIKE ?",
                    "%/storage/av/" + AV + ".json")
    check(len(rows) == 1, "Expected a unique imported database")
    revision, original, edited = rows[0]
    return revision, json.loads(original), json.loads(edited) if edited is not None else None


def verify(av, original):
    check(av and av["views"][0]["filters"] == original["views"][0]["filters"],
          "Insertion removed or changed the filter")
    order = av["views"][0]["itemIds"]
    check(len(order) == 4 and order[0] == FIRST and order[2:] == [SECOND, HIDDEN]
          and len(set(order)) == 4 and re.fullmatch(r"\d{14}-[a-z0-9]{7}", order[1]),
          "Expected one new row directly after Alice")
    columns = {col["key"]["id"]: col["values"] for col in av["keyValues"]}
    inserted = [v for v in columns[K] if v["blockID"] == order[1]]
    check(len(inserted) == 1 and inserted[0]["isDetached"], "Missing new detached item")
    authors = {cell["blockID"]: cell["text"]["content"] for cell in columns[X]}
    check(len(columns[X]) == 4 and authors == {FIRST: "Alice", order[1]: "Alice", SECOND: "Bob", HIDDEN: ""},
          "The new row did not inherit Alice from the active cell")


def exercise(app):
    source = app.root / "source"
    original = fixture(source)
    untouched = snapshot(source)
    enable_shortcut(app.profile)
    d = app.display
    app.start(importing=True)
    d.click(65, 100)
    app.until("API /api/filetree/listDocTreeRange 0")
    time.sleep(.7)
    d.click(149, 130)
    app.until("API /api/filetree/getDoc 0")
    app.until("API /api/av/renderAttributeView 0")
    x, y, gap = wait_for(lambda: geometry(d), "Could not locate Alice and Bob in the filtered table")
    revision, base, edited = resource(app)
    check(base == original and edited is None, "Merely rendering the database changed it")
    print("Opened filtered table; Alice and Bob visible, empty author hidden", flush=True)
    select_cell(d, x, y)
    offset = app.log.stat().st_size
    d.key("F8")
    app.until("API /api/av/getAttributeViewAddingBlockDefaultValues 0", offset)
    app.until("API /api/transactions 0", offset)
    saved = resource(app)
    check(saved[:2] == (revision + 1, original), "Unexpected resource revision or source mutation")
    verify(saved[2], original)
    print("Inserted below Alice; original preview request and saved row verified", flush=True)
    d.click(1099, 20)
    check(app.p.wait(12) == 0, "Failed to close after inserting a database row")

    app.start(restart=True)
    app.until("API /api/filetree/getDoc 0")
    app.until("API /api/av/renderAttributeView 0")
    _, _, after = wait_for(lambda: geometry(d), "Missing filtered table after restart")
    check(1.5 * gap < after < 2.5 * gap, "New row not visible between Alice and Bob on restart")
    check(resource(app) == saved, "The persisted database changed across restart")
    app.check_data("Daily notes.")
    check(snapshot(source) == untouched, "The original synthetic workspace was modified")
    print("Restart retained one visible inserted row, the filter and the original data", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--private-display", required=True)
    args = parser.parse_args()
    display = Display(args.private_display)
    with tempfile.TemporaryDirectory() as folder:
        app = Run(display, Path(folder), args.binary.resolve(strict=True), None, "av-anchor")
        try:
            exercise(app)
        finally:
            app.stop()


if __name__ == "__main__":
    main()
