# tests-mfe — the Tests kit

The Tests kit's screen, in the kit's own folder (`kits/project-tests/mfe`,
issue #1201) beside its `kit.json`: it imports only the shell SDK's packages
and builds and tests with the shell SDK's helpers. The kit's claims are on
`studio-artifact-ingest`, a core gear; the kit has no gear of its own yet
(ADR-0091).

Project › Tests, carried over from the prototype (ADR-0069). A built-in kit
(ADR-0068 §7) and, until a platform administrator removes it, a base kit
(ADR-0069 §4).

- `src/model/tests.ts` — the prototype's `tests-model.ts`, unchanged, with the
  build helpers it needs; `tests.test.ts` is its test suite.
- `src/api/TestsApiService.ts` — the reads: CI runs, repositories, open pull
  requests (`studio-artifact-ingest`), document checks (`studio-documents`),
  spec ↔ code (`studio-spec-mapping`).
- `src/screens/tests/TestsScreen.tsx` — the screen.

The joins the screen does are a backend candidate: one route that answers
"is this project green?" for a person and an agent alike.
