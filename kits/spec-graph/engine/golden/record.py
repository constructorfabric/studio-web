"""Records what the Python engine answers, for the Rust engine's tests to compare with.

    python golden/record.py <checkout of the Python engine>
    python golden/record.py <checkout of the Python engine> text <repository> <commit> <file.json>
    python golden/record.py <checkout of the Python engine> graph <repository> <commit> <file.json> [<documents>]
    python golden/record.py <checkout of the Python engine> rules <repository> <commit> <file.json> [<documents>]
    python golden/record.py <checkout of the Python engine> change <repository> <base>..<head> <file.json> <documents>

The first rewrites `tests/golden/*.json`. The others record a whole repository:
what is read from every document and code file, its graph, what the rules
answer, or what a change brings, over the folder of its documents or, without
one, over its gears. The tests of the same names say how to compare with them.
Run this only while the Python engine is the reference.
"""

import contextlib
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


def rules(repo: str, rev: str, scope: dict, **settings) -> dict:
    """`scope`: {"gears": [folder, ...]} or {"documents": folder, "project": name}."""
    import re

    import verify.engine
    from ingest.project import Corpus
    from specq import check

    answered, run_all = [], verify.engine.run_all

    def kept(*args, **kwargs):
        verdicts, seen = run_all(*args, **kwargs)
        answered.extend(verdicts)
        return verdicts, seen

    verify.engine.run_all = kept
    corpus, docs, name = Corpus(repo, rev), scope.get("documents"), scope.get("project")
    reg = check.registry(repo, rev, None, settings.get("labels"), settings.get("rules"))
    found, view = check.deterministic(repo, rev, scope.get("gears", ["."]), docs, name, None, reg,
                                      settings.get("trace", "auto"))
    verify.engine.run_all = run_all
    return {
        "revision": corpus.rev,
        "files": corpus.files("."),
        "scope": scope,
        "settings": settings,
        "trace": view.trace,
        "verdicts": [{"rule": v.rule, "subject": v.subject, "verdict": v.verdict, "place": v.gear,
                      "reason": re.sub(r" \(profile: .*", "", v.reason), "judge": v.judge} for v in answered],
        "findings": [{k: v for k, v in asdict(f).items() if k != "source"} for f in found],
    }


@contextlib.contextmanager
def committed(folder: str):
    """The files of `golden/<folder>` as a git repository."""
    at = "2026-12-23T09:00:00Z"
    env = {**os.environ, "GIT_AUTHOR_DATE": at, "GIT_COMMITTER_DATE": at, "GIT_CONFIG_GLOBAL": os.devnull}
    with tempfile.TemporaryDirectory() as tmp:
        shutil.copytree(HERE / folder, tmp, dirs_exist_ok=True)
        for args in (["init", "-q"], ["add", "-f", "."],
                     ["-c", "user.name=golden", "-c", "user.email=golden@example.com", "commit", "-qm", "golden"]):
            subprocess.run(["git", "-C", tmp, *args], check=True, env=env)
        yield tmp


def change(repo: str, base: str, head: str, scope: dict, project: dict | None = None) -> dict:
    """What `head` brings over `base`, as the service answered a review. `project`: its decisions."""
    from ingest.project import Corpus
    from specq import check, contract, labels

    with tempfile.TemporaryDirectory() as kept:
        os.environ["NS_LABELS"] = kept
        own = project or {"labels": {}, "dismissed": {}}
        (pathlib.Path(kept) / "p.json").write_text(json.dumps(own))
        docs, name = scope.get("documents"), scope.get("project")
        res = check.check(repo, base, head, scope.get("gears", ["."]), docs_root=docs, name=name,
                          extra_labels=list(own["labels"].values()))
        decided = labels.merged("p", repo)   # reads the working copy: `head`
        calibrated = labels.calibration("p", repo)["rules"]
    new = [f.to_dict() for f in res.new if f.fingerprint not in decided["dismissed"]]
    patches, path = {}, None
    diff = subprocess.run(["git", "-C", repo, "diff", "--no-color", "-U3", base, head],
                          check=True, capture_output=True).stdout.decode(errors="replace")
    for line in diff.split("\n"):
        if line.startswith("diff --git"):
            path = None
        elif line.startswith("+++ b/"):
            path = line[6:].removesuffix("\t")
        elif path:
            patches.setdefault(path, []).append(line)
    # its own reading of the diff stops at a byte that is not UTF-8
    contract.diff_lines = lambda *_: {p: contract.commentable("\n".join(lines)) for p, lines in patches.items()}
    return {
        "base": {"revision": res.base, "files": Corpus(repo, base).files(".")},
        "head": {"revision": res.head, "files": Corpus(repo, head).files(".")},
        "scope": scope,
        "patches": {p: "\n".join(lines) for p, lines in patches.items()},
        "problems": len(res.stats.get("config_errors", [])),
        "new": [f.fingerprint for f in res.new],
        "gone": [f.fingerprint for f in res.gone],
        "decided": decided,
        "calibration": {rule: [c["decided"], c["may_block"]] for rule, c in calibrated.items()},
        "documents": contract.by_document(new),
        "review": contract.review_threads(repo, res.base, res.head, new),
    }


def change_of_faults() -> dict:
    case = json.loads((HERE / "change.json").read_text())
    with committed("faults") as repo:
        for path, text in case["files"].items():
            file = pathlib.Path(repo) / path
            if text is None:
                file.unlink()
            else:
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(text)
        subprocess.run(["git", "-C", repo, "add", "-fA", "."], check=True)
        subprocess.run(["git", "-C", repo, "-c", "user.name=golden", "-c", "user.email=golden@example.com",
                        "commit", "-qm", "change"], check=True,
                       env={**os.environ, "GIT_AUTHOR_DATE": "2026-12-23T10:00:00Z",
                            "GIT_COMMITTER_DATE": "2026-12-23T10:00:00Z", "GIT_CONFIG_GLOBAL": os.devnull})
        return change(repo, "HEAD~1", "HEAD", {"gears": ["gears/pay", "gears/plain"]}, case["project"])


def project() -> dict:
    with committed("repository") as repo:
        return {"gears": graph(repo, "HEAD", gears_of(repo, "HEAD")),
                "documents": graph(repo, "HEAD", {"shop": (".", "docs")})}


def rules_of_faults() -> dict:
    gears = {"gears": ["gears/pay", "gears/plain"]}
    documents = {"documents": "docs", "project": "shop"}
    advice = [{"rule": "link.resolves", "gate": "advise"}, {"rule": "id.unique", "enabled": False}]
    with committed("faults") as repo:
        return {"gears": rules(repo, "HEAD", gears),
                "gears, strictly": rules(repo, "HEAD", gears, trace="strict", rules=advice),
                "gears, untraced": rules(repo, "HEAD", gears, trace="none"),
                "documents": rules(repo, "HEAD", documents)}


def registry() -> dict:
    from ontology.rule import validate
    from specq.registry import calibration, load

    cases = json.loads((HERE / "rule_cases.json").read_text())
    changes = {}
    for name, c in cases["changes"].items():
        labels = [{"fingerprint": f"{rule}{verdict}{i}", "rule": rule, "verdict": verdict}
                  for rule, counts in c.get("labels", {}).items() for verdict, n in counts.items() for i in range(n)]
        reg = load(c.get("repository"), labels=labels, service=c.get("project"))
        changes[name] = {
            "errors": reg.errors,
            "rules": {k: [r["gate"], r.get("enabled", True)] for k, r in reg.rules.items()},
            "labels": labels,
            "calibration": {k: [v["decided"], v["precision_lower_95"], v["precision_upper_95"], v["may_block"],
                                (v.get("suggest") or {}).get("gate")]
                            for k, v in calibration(labels, None, reg.rules).items()},
        }
    return {"problems": {name: validate(rule) for name, rule in cases["rules"].items()}, "changes": changes}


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
    if what == "change":
        base, head = rev.split("..")
        answers = change(repo, base, head, {"documents": docs[0], "project": "p"})
    elif what == "text":
        answers = text_of_repository(repo, rev)
    elif what == "rules":
        gears = [folder for folder, _ in gears_of(repo, rev).values()]
        answers = rules(repo, rev, {"documents": docs[0], "project": "p"} if docs else {"gears": gears})
    else:
        answers = graph(repo, rev, places or gears_of(repo, rev))
    write(pathlib.Path(to), answers, None)
else:
    parts = {"datalog": datalog, "text": text, "profile": profile, "project": project,
             "rules": rules_of_faults, "change": change_of_faults, "registry": registry}
    for name, part in parts.items():
        write(HERE.parent / "tests" / "golden" / f"{name}.json", part())
