# api-docs-mfe — the API reference kit

The API reference kit's screen, in the kit's own folder
(`kits/studio-api-docs/mfe`, issue #1201) beside its `kit.json`: it imports
only the shell SDK's packages and builds and tests with the shell SDK's
helpers. The kit has no gear: the route it reads is the gateway's.

The prototype's /api-docs/ page as the built-in kit `studio-api-docs` (ADR-0069):
the gateway's `/cf/openapi.json`, grouped by the gear that serves it
(`src/model/apiDocs.ts`, unchanged from the prototype, with its tests), in the
pinned Scalar viewer inside a sandboxed frame. Opened from the product menu.
