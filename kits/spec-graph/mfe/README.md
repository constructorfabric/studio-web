# spec-graph-mfe

Project › Spec graph, the Spec graph kit's screen (`kits/spec-graph/kit.json`).

The project's spec findings, from the kit's gear `studio-spec-graph`:

- **Findings**: `POST /cf/studio-spec-graph/v1/checks`, every deterministic finding at the project's branch as it is now, with what a model found in the last run while the passages it cites read the same; the others are listed apart as out of date.

Both are grouped by document. Each finding can be confirmed or dismissed (`POST …/findings/{fingerprint}/decision`): the decision is recorded in Application model's decision table, and a dismissed finding leaves checks and reviews. A project that is not set up gets a form for its documents (`PUT …/project`).

```
npm run build && npm run preview   # port 3380
npm run test:unit
```
