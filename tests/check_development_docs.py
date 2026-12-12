"""Offline checks for the handoff, task list, article index and API snapshot."""
from collections import Counter
import csv
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"
INDEX = DOCS / "README.md"
ROADMAP = DOCS / "roadmap.md"


def text(path):
    return path.read_text(encoding="utf-8")


def main():
    links = 0
    for path in (ROOT / "AGENTS.md", INDEX, ROADMAP, DOCS / "handoff.md", DOCS / "renderer.md"):
        for ref in re.findall(r"\[[^\]]+\]\(([^)]+)\)", text(path)):
            if ref.startswith(("https://", "http://")):
                continue
            file, _, anchor = ref.partition("#")
            doc = (path.parent / file).resolve() if file else path
            assert doc.is_relative_to(ROOT) and doc.is_file(), (path, ref)
            if anchor:
                assert re.search(r"^#+ " + re.escape(anchor) + "$", text(doc), re.M), (doc, anchor)
            links += 1
    articles = [p.name for p in DOCS.glob("*.md") if p != INDEX]
    missing = [name for name in articles if f"]({name})" not in text(INDEX)]
    assert not missing, f"Add to docs/README.md: {missing}"
    tasks = re.findall(r"^- \[([ x])\] (R\d{2,}) ", text(ROADMAP), re.M)
    ids = [key for _, key in tasks]
    assert ids and len(set(ids)) == len(ids), "Missing or duplicate task IDs"
    for key in re.findall(r"\bR\d{2,}\b", text(DOCS / "handoff.md")):
        assert key in ids, key
    with (DOCS / "api-coverage.csv").open(encoding="utf-8-sig", newline="") as source:
        rows = list(csv.reader(source))[1:]
    assert all(len(row) == 5 and row[1].startswith("/api/") for row in rows)
    assert len({row[1] for row in rows}) == len(rows)
    statuses = Counter(row[-1] for row in rows)
    print(f"{links} document links, {len(articles)} articles, {len(tasks)} tasks, "
          f"{len(rows)} API routes. {dict(statuses)}")


if __name__ == "__main__":
    main()
