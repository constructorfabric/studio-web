"""Records what the Python engine answers, for the Rust engine's tests to compare with.

    python golden/record.py <checkout of the Python engine>

Rewrites `tests/golden/*.json`. Run it only while the Python engine is the reference.
"""

import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, sys.argv[1])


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


OUT = HERE.parent / "tests" / "golden"
for part in (datalog,):
    text = json.dumps(part(), indent=1, ensure_ascii=False, sort_keys=True)
    (OUT / f"{part.__name__}.json").write_text(text + "\n")
