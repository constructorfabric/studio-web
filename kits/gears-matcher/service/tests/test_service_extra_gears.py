"""The caller's own gears (`gears` of `POST /v1/runs`): checked, kept with the run, and judged with
the service's catalogue for that run only.

Studio sends its organization's gear repositories here: the service's catalogue is the platform's
gears-rust alone, and a product made of the organization's own gears had nothing to be matched to.
"""

import hashlib
from pathlib import Path
from typing import Any

import pytest
import yaml
from jsonschema import Draft202012Validator

from gears_matcher.catalogue import with_gears
from gears_matcher.catalogue.build import has_code
from gears_matcher.catalogue.models import Catalogue, ParseReport
from gears_matcher.models import Gear, SourceRef
from gears_matcher.service.errors import ProblemError
from gears_matcher.service.request import Limits, RunRequest, parse_request

SPEC = yaml.safe_load(
    (Path(__file__).parent.parent / "schemas/service/matcher-service.openapi.yaml").read_text(
        encoding="utf-8"
    )
)
DOC = "# Todo\n"


def body(**over: Any) -> dict[str, Any]:
    out: dict[str, Any] = {
        "product": "studio",
        "documents": [
            {
                "path": "docs/prd.md",
                "sha256": hashlib.sha256(DOC.encode()).hexdigest(),
                "content": DOC,
            }
        ],
    }
    out.update(over)
    return out


INGEST = {
    "id": "studio-backend/studio-artifact-ingest",
    "name": "Studio Artifact Ingest",
    "category": "core-functionality",
    "description": "Pull issues, pull requests and files from a connector source into the graph.",
    "capabilities": ["db", "rest"],
    "crate": "cf-studio-backend",
    "path": "studio-backend/src/artifact_ingest/gear.gdl",
}


def test_the_contract_and_the_check_agree_on_a_gear() -> None:
    Draft202012Validator(
        {"$ref": "#/components/schemas/RunRequest", "components": SPEC["components"]}
    ).validate(body(gears=[INGEST]))
    run = parse_request(body(gears=[INGEST]), Limits())
    assert [g.id for g in run.gears] == ["studio-backend/studio-artifact-ingest"]
    assert run.gears[0].capabilities == ("db", "rest")


@pytest.mark.parametrize(
    "gears",
    [
        "not a list",
        [{"name": "no id"}],
        [{"id": "no-source", "name": "x"}],
        [{**INGEST, "extra": 1}],
        [INGEST, INGEST],
        [{**INGEST, "name": ""}],
        [{**INGEST, "capabilities": ["x"] * 51}],
        [{**INGEST, "description": "x" * 4001}],
    ],
)
def test_a_bad_gear_is_refused_before_anything_is_paid(gears: Any) -> None:
    with pytest.raises(ProblemError):
        parse_request(body(gears=gears), Limits())


def test_the_gears_survive_a_restart_with_the_stored_run() -> None:
    run = parse_request(body(gears=[INGEST]), Limits())
    again = RunRequest.from_json(run.to_json())
    assert again.gears == run.gears
    # A run stored before gears were sent has none.
    old = run.to_json()
    del old["gears"]
    assert RunRequest.from_json(old).gears == ()


def _catalogue(*gears: Gear) -> Catalogue:
    report = ParseReport(
        md_sections=0, md_skipped=(), gdl_gears=0, gdl_plugins=0, gdl_skipped=(), joined=0,
        md_only=(), gdl_only=(), markers_stripped=0,
    )  # fmt: skip
    return Catalogue(gears_md_commit=None, gear_gdl_commit="c1", gears=gears, report=report)


PLATFORM = Gear(
    id="gears-rust/authn-resolver",
    name="AuthN Resolver",
    category="core",
    responsibility="Authentication primitives.",
    crate="cf-gears-authn-resolver",
    sources=(SourceRef(kind="gear-gdl", path="gears/authn/gear.gdl", line=1),),
)


def test_the_callers_gears_join_the_catalogue_for_the_run_and_the_platforms_stay() -> None:
    base = _catalogue(PLATFORM)
    run = parse_request(
        body(
            gears=[
                INGEST,
                # The platform's own gear sent again: the service's record stays.
                {"id": "gears-rust/authn-resolver", "name": "Renamed", "description": "other"},
                {"id": "studio-backend/studio-later", "name": "Later"},  # described, not built
            ]
        ),
        Limits(),
    )
    merged = with_gears(base, run.gears)
    by_id = merged.by_id()
    assert sorted(by_id) == [
        "gears-rust/authn-resolver",
        "studio-backend/studio-artifact-ingest",
        "studio-backend/studio-later",
    ]
    assert by_id["gears-rust/authn-resolver"] == PLATFORM
    ingest = by_id["studio-backend/studio-artifact-ingest"]
    assert ingest.responsibility.startswith("Pull issues")
    assert has_code(ingest)
    assert not has_code(by_id["studio-backend/studio-later"])
    # The service's own catalogue is untouched for the next run.
    assert base.gears == (PLATFORM,)
    assert with_gears(base, ()) is base
