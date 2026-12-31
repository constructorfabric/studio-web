"""Records what the Python engine answers, for the Rust engine's tests to compare with.

    python golden/record.py <checkout of the Python engine>
    python golden/record.py <checkout of the Python engine> text <repository> <commit> <file.json>
    python golden/record.py <checkout of the Python engine> graph <repository> <commit> <file.json> [<documents>]
    python golden/record.py <checkout of the Python engine> rules <repository> <commit> <file.json> [<documents>]
    python golden/record.py <checkout of the Python engine> stored <repository> <commit> <file.json> [<documents>]
    python golden/record.py <checkout of the Python engine> change <repository> <base>..<head> <file.json> <documents>

The first rewrites `tests/golden/*.json`. The others record a whole repository:
what is read from every document and code file, its graph, what the rules
answer, what the screens read from the stored graph, or what a change brings, over the folder of its documents or, without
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


def lines(value, depth: int = 0) -> str:
    """JSON with whatever fits on a line kept on one, so that a diff shows a record, not its commas."""
    flat = json.dumps(value, ensure_ascii=False, sort_keys=True)
    if not isinstance(value, (dict, list)) or depth + len(flat) <= 200:
        return flat
    pad = " " * (depth + 1)
    if isinstance(value, dict):
        parts = [f"{json.dumps(k, ensure_ascii=False)}: {lines(v, depth + 1)}" for k, v in sorted(value.items())]
    else:
        parts = [lines(v, depth + 1) for v in value]
    start, end = "{}" if isinstance(value, dict) else "[]"
    return f"{start}\n{pad}" + f",\n{pad}".join(parts) + f"\n{' ' * depth}{end}"


def write(path: pathlib.Path, answers: dict) -> None:
    # What a part answers may hold tuples and integer keys: read back, it is what JSON holds.
    path.write_text(lines(json.loads(json.dumps(answers))) + "\n")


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


def named(g, folder: str, name: str | None):
    """Python cuts two characters off a code file's path below `.`: what it means."""
    for n in g.nodes.values():
        p = n["payload"]
        if folder == "." and n["node_key"].startswith("code:"):
            n["name"] = p["path"]
            p["crate"] = p["path"].split("/")[0] if "/" in p["path"] else name
    return g


def graph(repo: str, rev: str, places: dict[str, tuple[str, str | None]]) -> dict:
    """`places`: a name to its folder and its documents' folder (None: a gear's own)."""
    from ingest.project import Corpus, project_gear
    from verify.graph import from_projection

    corpus = Corpus(repo, rev)

    def one(name: str, known: dict[str, str]):
        folder, docs = places[name]
        g = project_gear(corpus, folder, known, docs_root=docs, name=name if docs else None)
        return named(g, folder, name)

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


@contextlib.contextmanager
def changed(case: dict):
    """The faults as one commit, and `case`'s files as the next."""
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
                        "commit", "--allow-empty", "-qm", "change"], check=True,
                       env={**os.environ, "GIT_AUTHOR_DATE": "2026-12-23T10:00:00Z",
                            "GIT_COMMITTER_DATE": "2026-12-23T10:00:00Z", "GIT_CONFIG_GLOBAL": os.devnull})
        yield repo


def change_of_faults() -> dict:
    case = json.loads((HERE / "change.json").read_text())
    with changed(case) as repo:
        return change(repo, "HEAD~1", "HEAD", {"gears": ["gears/pay", "gears/plain"]}, case["project"])


class Memory:
    """graph-storage in memory, behind the interface of `ingest.client.GraphClient`.
    `tests/common/memory.rs` is the same in Rust."""

    def __init__(self):
        self.rows, self.links = {}, {}

    def ingest(self, nodes, edges, scope=None, embed=None):
        for n in nodes:
            self.rows[n["node_key"]] = {"node_key": n["node_key"], "type_id": n["type_id"], "name": n["name"],
                                        "payload": n["payload"]}
        brought = set()
        for e in edges:
            src, dst, at = e["src_node_key"], e["dst_node_key"], e.get("discriminator")
            for end in (src, dst):
                self.rows.setdefault(end, {"node_key": end, "type_id": PHANTOM, "name": None, "payload": {}})
            key = f"{e['type_id']}|{src}|{dst}|{at or ''}"
            self.links[key] = {"type": e["type_id"], "src": src, "dst": dst, "payload": e.get("payload") or {},
                               "of": scope and scope[1]}
            brought.add(key)
        if scope:
            self.replace(scope[1], {n["node_key"] for n in nodes}, brought)

    def replace(self, scope, nodes, edges):
        """What graph-storage removes: the static edges the scope no longer brings and those at a node it no longer
        brings, then these nodes, but for the ones a conclusion is still about."""
        gone = {k for k, r in self.rows.items() if (r["payload"] or {}).get("scope") == scope and k not in nodes}
        for key, link in list(self.links.items()):
            left = link["of"] == scope and key not in edges or link["src"] in gone or link["dst"] in gone
            if left and "static_edge" in link["type"]:
                del self.links[key]
        for key in gone - {end for link in self.links.values() for end in (link["src"], link["dst"])}:
            del self.rows[key]

    def delete_node(self, key):
        del self.rows[key]
        for e in [k for k, link in self.links.items() if key in (link["src"], link["dst"])]:
            del self.links[e]

    def delete_edge(self, key):
        del self.links[key]

    def purge_node(self, key):
        self.delete_node(key)

    def node(self, key):
        from ingest.client import GraphError
        if key not in self.rows:
            raise GraphError(404, key)
        return self.rows[key]

    def edge(self, key):
        return self.links[key]

    def list_nodes(self, pattern):
        for key in sorted(self.rows):
            if pattern.endswith("*") or self.rows[key]["type_id"] == pattern:
                yield self.rows[key]

    def search(self, query, limit, type_patterns):
        hits = [r for _, r in sorted(self.rows.items()) if query.lower() in (r["name"] or "").lower()
                and (not type_patterns or r["type_id"] in type_patterns)]
        return {"hits": hits[:limit]}

    def traverse(self, seeds, depth, edge_type_patterns=None, node_type_patterns=None, direction="either",
                 max_nodes=1000):
        if not hasattr(self, "at") or self.at[0] != len(self.links):
            near = {}
            for key in sorted(self.links):
                for end in {self.links[key]["src"], self.links[key]["dst"]}:
                    near.setdefault(end, []).append(key)
            self.at = (len(self.links), near)
        found = [k for k in dict.fromkeys(seeds) if k in self.rows]
        have, edges, wave, cut = set(found), {}, found, False
        for _ in range(depth):
            after = []
            for here in wave:
                for key in self.at[1].get(here, []):
                    e = self.links[key]
                    if edge_type_patterns and e["type"] not in edge_type_patterns:
                        continue
                    for way, a, b in (("outgoing", e["src"], e["dst"]), ("incoming", e["dst"], e["src"])):
                        if a != here or direction not in (way, "either"):
                            continue
                        if b not in have:
                            if len(have) >= max_nodes:
                                cut = True
                                continue
                            have.add(b)
                            after.append(b)
                        edges[key] = {"edge_key": key, "edge_type_id": e["type"], "src": e["src"], "dst": e["dst"]}
            found, wave = found + after, after
        if node_type_patterns:  # of what the walk came to, whatever is between
            found = [k for k in found if k in seeds or self.rows[k]["type_id"] in node_type_patterns]
            edges = {k: e for k, e in edges.items() if e["src"] in found and e["dst"] in found}
        by = str
        if edge_type_patterns and all("finding_cites" in t for t in edge_type_patterns):
            # the engine showed a finding's places, and took a conflict's two sides, as they came
            def by(key):
                says = self.links[key]["payload"]
                return says.get("role", ""), says.get("path", ""), int(says.get("lines", "0").split("-")[0] or 0)
        return {"nodes": [self.rows[k] for k in found], "edges": [edges[k] for k in sorted(edges, key=by)],
                "truncated": cut}


PHANTOM = "gts.cf.core.graph.node.v1~cf.core.graph.phantom_node.v1~"


def index(client: Memory, repo: str, rev: str, scope: dict, at: str, generation: int) -> None:
    """What the `index` job did: the graph, then the findings of the rules."""
    from ingest.project import Corpus, project_gear
    from specq import check, store

    corpus, docs, name = Corpus(repo, rev), scope.get("documents"), scope.get("project")
    # of two gears one inside the other, the inner one writes last and names what both have
    folders = sorted(scope.get("gears", ["."]), key=lambda f: f.count("/"))
    known = {}
    if not docs:
        for folder in folders:
            for key, n in project_gear(corpus, folder).nodes.items():
                if "cpt_id" in n["payload"]:
                    known[key] = n["type_id"].rsplit(".", 2)[-2]
    for folder in folders:
        g = named(project_gear(corpus, folder, known, docs_root=docs, name=name), folder, name)
        nodes, edges = g.batch()
        client.ingest(nodes, edges, ("scope", f"gear:{name or folder.removeprefix('gears/')}", generation))
    reg = check.registry(repo, rev, None, None, None)
    found, _ = check.deterministic(repo, rev, folders, docs, name, None, reg, "auto")
    batch = store.batch

    def told_apart(*args):
        # two places in one section got one edge: which of them was kept is the storage's choice
        nodes, edges = batch(*args)
        for e in edges:
            e["discriminator"] += ":" + e["payload"]["role"]
        return nodes, edges

    store.batch = told_apart
    # Python calls a rule written as a program a model's
    store.write(client, [{**f.to_dict(), "source": "deterministic"} for f in found], "p/rules", corpus.rev,
                {name} if docs else {f.removeprefix("gears/") for f in folders}, None, at)
    store.batch = batch


def answers_of(client: Memory, ask: dict) -> dict:
    from graphmcp.tools import GraphTools
    from specq import contract

    tools = GraphTools(client)
    found = tools.findings(limit=200)
    kept = [contract.from_graph(f) for f in found["findings"] if f["fingerprint"] not in ask.get("dismissed", [])]
    return {
        "ontology": tools.ontology(counts=True),
        "overview": tools.graph(),
        "overview of some": tools.graph(types=["document", "section"], limit=20),
        "node": {k: tools.node(k) for k in ask["keys"]},
        "neighbors": {k: tools.neighbors(k) for k in ask["keys"]},
        "incoming": {k: tools.neighbors(k, direction="incoming") for k in ask["keys"]},
        "subgraph": {k: tools.subgraph(k) for k in ask["keys"]},
        "subgraph of some": {k: tools.subgraph(k, 3, ["document", "requirement"], 10) for k in ask["keys"]},
        "search": {q: tools.search(q, ["requirement", "section"], limit=5) for q in ask["queries"]},
        "findings": {"count": found["count"], "shown": len(kept), "dismissed": len(found["findings"]) - len(kept),
                     "documents": contract.by_document(kept)},
        "metrics": tools.metrics("p"),
    }


def stored(repo: str, rev: str, scope: dict) -> dict:
    """A whole repository, indexed once; every tenth node is asked about, at most 300 of them."""
    from ingest.project import Corpus

    client, corpus = Memory(), Corpus(repo, rev)
    index(client, repo, rev, scope, "2026-12-23T09:00:00Z", 1)
    keys = [k for k, r in sorted(client.rows.items()) if r["type_id"] != PHANTOM][::10][:300]
    ask = {"keys": keys, "queries": ["graph", "error", "tenant"]}
    return {"revision": corpus.rev, "files": corpus.files("."), "scope": scope, "ask": ask,
            "answers": answers_of(client, ask)}


def stored_of_faults() -> dict:
    """The sample indexed, judged, changed and indexed again."""
    from ingest.project import Corpus
    from ontology.model import edge_type_id, node_type_id

    case, after = (json.loads((HERE / f).read_text()) for f in ("stored.json", "change.json"))
    scope, client, runs = {"gears": ["gears/pay", "gears/plain"]}, Memory(), []
    with changed(after) as repo:
        for i, rev in enumerate(["HEAD~1", "HEAD"]):
            index(client, repo, rev, scope, f"2026-12-23T1{i}:00:00Z", i + 1)
            if i == 0:   # what the judges wrote
                client.ingest([{**n, "type_id": node_type_id(n.pop("type"))} for n in case["nodes"]],
                              [{**e, "type_id": edge_type_id(e.pop("type"))} for e in case["edges"]])
            runs.append({
                "revision": Corpus(repo, rev).rev,
                "files": Corpus(repo, rev).files("."),
                "nodes": {k: [r["type_id"], r["name"], {f: v for f, v in r["payload"].items() if f != "provenance"}]
                          for k, r in client.rows.items()},
                "edges": {k: {f: v for f, v in e["payload"].items() if f != "provenance"}
                          for k, e in client.links.items()},
                "answers": answers_of(client, case["ask"]),
            })
    return {"scope": scope, "runs": runs}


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


def infer(repo: str, rev: str, scope: dict, project: dict | None) -> dict:
    """What the service answered when asked to infer a profile."""
    from collections import Counter

    from ingest.project import Corpus
    from ontology.profile import resolve
    from specq import infer

    def most_common(self, n=None):   # of two as frequent, the one that came first went first
        return sorted(self.items(), key=lambda kv: (-kv[1], kv[0]))[:n]

    of_python, Counter.most_common = Counter.most_common, most_common
    gears, docs, name = scope.get("gears", ["."]), scope.get("documents"), scope.get("project")
    now, _ = resolve(None, docs, project)
    r = infer.infer(repo, rev, gears, docs, name, now)
    accept = infer.merged(project, r["proposed"])
    out = {"proposed": r["proposed"], "accept": accept, "evidence": r["evidence"], "trace": r["trace"]}
    if r["proposed"]:
        out["effect"] = infer.effect(repo, rev, gears, docs, name, now, resolve(None, docs, accept)[0], r["languages"])
    Counter.most_common = of_python
    corpus = Corpus(repo, rev)
    return {"revision": corpus.rev, "files": corpus.files("."), "scope": scope, "project": project, "answer": out}


def inferred() -> dict:
    gears = {"gears": ["gears/pay", "gears/plain"]}
    out = {}
    for name, c in json.loads((HERE / "infer_cases.json").read_text()).items():
        with changed({"files": c["files"]}) as repo:
            out[name] = infer(repo, "HEAD", c.get("scope", gears), c.get("project"))
    return out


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
            "report": calibration(labels, None, reg.rules),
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
    elif what in ("rules", "stored", "infer"):
        gears = [folder for folder, _ in gears_of(repo, rev).values()]
        scope = {"documents": docs[0], "project": "p"} if docs else {"gears": gears}
        ask = {"rules": rules, "stored": stored, "infer": lambda *a: infer(*a, None)}
        answers = ask[what](repo, rev, scope)
    else:
        answers = graph(repo, rev, places or gears_of(repo, rev))
    pathlib.Path(to).write_text(json.dumps(answers, ensure_ascii=False, sort_keys=True) + "\n")
else:
    parts = {"datalog": datalog, "text": text, "profile": profile, "project": project,
             "rules": rules_of_faults, "change": change_of_faults, "stored": stored_of_faults, "registry": registry, "infer": inferred}
    for name, part in parts.items():
        write(HERE.parent / "tests" / "golden" / f"{name}.json", part())
