"""Records what the Python engine answers, for the Rust engine's tests to compare with.

    python golden/record.py <checkout of the Python engine>
    python golden/record.py <checkout of the Python engine> <repository> <commit> <file.json>

The first rewrites `tests/golden/*.json`. The second records what is read from
every document and code file of a repository; `tests/text.rs` says how to
compare with it. Run this only while the Python engine is the reference.
"""

import json
import pathlib
import subprocess
import sys
from dataclasses import asdict

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, sys.argv[1])


def write(path: pathlib.Path, answers: dict, indent: int | None = 1) -> None:
    path.write_text(json.dumps(answers, indent=indent, ensure_ascii=False, sort_keys=True) + "\n")


def datalog() -> dict:
    from specq.datalog import DatalogError, parse, run

    cases = json.loads((HERE / "datalog_cases.json").read_text())
    facts = {p: {tuple(r) for r in rows} for p, rows in cases["facts"].items()}
    answers = {}
    for name, program in cases["programs"].items():
        try:
            rows = run(parse(program), facts)["finding"]
            answers[name] = {"finding": sorted((list(r) for r in rows), key=json.dumps)}
        except DatalogError as e:
            answers[name] = {"error": str(e)}
    return answers


def document(path: str, text: str) -> dict:
    from ingest import aliases, cpt, links, structure

    lines = text.split("\n")
    fm, heads, anchors, found, status = links.scan(text)
    ids = cpt.scan_markdown(text)
    # every label the text uses, as if some PRD gave it
    known = {m.group("label"): "id of " + m.group("label") for m in aliases.USE_RE.finditer(text)}
    owner = aliases.owners(lines, ids.definitions)
    return {
        "front_matter": fm,
        "headings": [[n, level, title, anchor, body]
                     for (n, level, title, anchor), body in zip(heads, structure.section_texts(lines, heads))],
        "anchors": sorted(anchors),
        "status": status,
        "links": [[n, image, t, target, links.resolve(path, target)] for n, image, t, target in found],
        "title": ids.title,
        "definitions": [asdict(d) for d in ids.definitions],
        "references": [asdict(r) for r in ids.references],
        "steps": [asdict(s) for s in ids.steps],
        "linked_definitions": ids.link_form_definitions,
        "labels": aliases.labels(ids.definitions, lambda i: "fr" in i.split("-")),
        "linked_documents": sorted(aliases.linked_docs(path, text)),
        "uses": [[n, label, i, row, owner[n].id if n in owner else None]
                 for n, label, i, row in aliases.uses(lines, known)],
    }


def code(text: str) -> dict:
    from ingest import cpt

    scan = cpt.scan_code(text)
    return {"markers": [asdict(m) for m in scan.markers], "mentions": scan.mentions, "malformed": scan.malformed}


def text() -> dict:
    files = {p.name: p.read_text() for p in sorted((HERE / "text").iterdir())}
    return {name: document(f"docs/{name}", t) if name.endswith(".md") else code(t) for name, t in files.items()}


def repository(repo: str, rev: str) -> dict:
    def git(*args: str) -> bytes:
        return subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True).stdout

    marked = git("grep", "-l", "-I", "-F", "cpt-", rev).decode().splitlines()
    names = {n.split(":", 1)[1] for n in marked}
    names |= {n for n in git("ls-tree", "-r", "--name-only", rev).decode().splitlines() if n.endswith(".md")}
    out = {}
    for name in sorted(names):
        t = git("show", f"{rev}:{name}").decode(errors="replace").replace("\r\n", "\n")
        out[name] = {"text": t, "says": document(name, t) if name.endswith(".md") else code(t)}
    return out


if len(sys.argv) > 2:
    write(pathlib.Path(sys.argv[4]), repository(sys.argv[2], sys.argv[3]), None)
else:
    for part in (datalog, text):
        write(HERE.parent / "tests" / "golden" / f"{part.__name__}.json", part())
