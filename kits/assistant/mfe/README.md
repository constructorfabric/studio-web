# assistant-mfe — the Assistant kit

The Assistant kit's panel, in the kit's own folder (`kits/assistant/mfe`,
epic #1197): it imports only the shell SDK's packages and builds and tests
with the shell SDK's helpers, as a kit in its own repository would.

Studio AI, the built-in kit `assistant` (ADR-0068 §7): the old prototype's
`studio-ai.tsx`, the assistant docked to the right edge of the shell.

- One extension in the **sidebar** domain (`presentation.kit: "assistant"`).
  The shell's `layout/KitDock.tsx` mounts it only while the kit is installed
  where the person is, and never over the editor.
- It answers through studio-llm-proxy on the person's own key
  (`/cf/studio-llm/v1/[workspaces/{id}/]client-config` and
  `…/chat/completions`, streamed). No key: the server's sentence saying where
  to add one, and no composer.
- The thread lives in the panel; nothing is stored. Model, tool and message
  types arrive with ADR-0070 phase 8, not here.

A second entry, `./profileKeysLifecycle`: the model keys kept in the
person's profile (issue #1130), the kit's section of Profile › Your
connections. It contributes to the shell's `admin.profile.connections`
slot, so the profile names no kit and shows no keys where the kit is not
installed. It reads `GET /studio-llm/v1/keys` and
`GET /studio-llm/v1/providers`, and saves a key as the person's private
credstore secret (`POST`, `PUT` and `DELETE /credstore/v1/secrets/…`).
