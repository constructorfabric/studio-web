"""Records what the Python engine answers, for the Rust engine's tests to compare with.

    python golden/record.py <checkout of the Python engine>
    python golden/record.py <checkout of the Python engine> text <repository> <commit> <file.json>
    python golden/record.py <checkout of the Python engine> graph <repository> <commit> <file.json> [<documents>]

The first rewrites `tests/golden/*.json`. The others record a whole repository:
what is read from every document and code file, or its graph, over the folder
of its documents or, without one, over its gears. `tests/text.rs` and
`tests/project.rs` say how to compare with them. Run this only while the Python
engine is the reference.
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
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


def text_of_repository(repo: str, rev: str) -> dict:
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


def graph(repo: str, rev: str, places: dict[str, tuple[str, str | None]]) -> dict:
    """`places`: a name to its folder and its documents' folder (None: a gear's own)."""
    from ingest.project import Corpus, project_gear
    from verify.graph import from_projection

    corpus = Corpus(repo, rev)

    def one(name: str, known: dict[str, str]):
        folder, docs = places[name]
        g = project_gear(corpus, folder, known, docs_root=docs, name=name if docs else None)
        for n in g.nodes.values():
            p = n["payload"]
            if folder == "." and n["node_key"].startswith("code:"):
                # Python cuts two characters off a path below `.`: what it means
                n["name"] = p["path"]
                p["crate"] = p["path"].split("/")[0] if "/" in p["path"] else name
        return g

    known = {}
    if len(places) > 1:
        for name in places:
            for key, n in one(name, {}).nodes.items():
                if "cpt_id" in n["payload"]:
                    known[key] = n["type_id"].rsplit(".", 2)[-2]
    graphs = {name: one(name, known) for name in places}
    view = from_projection(graphs, corpus.rev)
    return {
        "revision": corpus.rev,
        "time": corpus.time_iso,
        "files": corpus.files("."),
        "places": [[name, *place] for name, place in places.items()],
        "nodes": {k: [n["type"], n["name"], {f: v for f, v in n["payload"].items() if f != "provenance"}]
                  for k, n in view.nodes.items()},
        "edges": [[e.type, e.src, e.dst, e.discriminator, e.payload] for e in view.edges],
        "warnings": sorted(w for g in graphs.values() for w in g.warnings),
    }


def gears_of(repo: str, rev: str) -> dict:
    found = subprocess.run(["git", "-C", repo, "ls-tree", "-rd", "--name-only", rev, "gears"],
                           check=True, capture_output=True, text=True).stdout.split()
    return {d.removeprefix("gears/").removesuffix("/docs"): (d.removesuffix("/docs"), None)
            for d in found if d.endswith("/docs")}


def project() -> dict:
    at = "2026-12-23T09:00:00Z"
    env = {**os.environ, "GIT_AUTHOR_DATE": at, "GIT_COMMITTER_DATE": at, "GIT_CONFIG_GLOBAL": os.devnull}
    with tempfile.TemporaryDirectory() as tmp:
        shutil.copytree(HERE / "repository", tmp, dirs_exist_ok=True)
        for args in (["init", "-q"], ["add", "-f", "."],
                     ["-c", "user.name=golden", "-c", "user.email=golden@example.com", "commit", "-qm", "golden"]):
            subprocess.run(["git", "-C", tmp, *args], check=True, env=env)
        return {"gears": graph(tmp, "HEAD", gears_of(tmp, "HEAD")),
                "documents": graph(tmp, "HEAD", {"shop": (".", "docs")})}


def profile() -> dict:
    from ontology.profile import resolve

    out = {}
    for name, case in json.loads((HERE / "profile_cases.json").read_text()).items():
        found, problems = resolve(case.get("repository"), case.get("documents"), case.get("project"))
        out[name] = {"profile": found, "problems": problems}
    return out


if len(sys.argv) > 2:
    what, repo, rev, to, *docs = sys.argv[2:]
    places = {pathlib.Path(repo).name: (".", docs[0])} if docs else None
    answers = text_of_repository(repo, rev) if what == "text" else graph(repo, rev, places or gears_of(repo, rev))
    write(pathlib.Path(to), answers, None)
else:
    for part in (datalog, text, profile, project):
        write(HERE.parent / "tests" / "golden" / f"{part.__name__}.json", part())
