# activity-mfe — the Activity kit

The Git collaboration kit's screens, in the kit's own folder
(`kits/project-git/mfe`, issue #1201): it imports only the shell SDK's
packages and builds and tests with the shell SDK's helpers.

Project › Activity, carried over from the prototype (ADR-0069), and the
project's Overview widgets: the `project-git` kit's (Git collaboration,
ADR-0071 step 5), a built-in kit (ADR-0068 §7) and, until a platform
administrator removes it, a base kit (ADR-0069 §4). Project › Timeline and the
Overview's phase, the `project-lifecycle` kit's (ADR-0071 §6, step 4), are
that kit's own MFE's (`kits/project-lifecycle/mfe`).

- `src/model/activity.ts` — the feed folded into what happened to one
  document on one day (a day's checks are one row), bots left out unless
  asked for, and the last week's summary.
- `src/api/ActivityApiService.ts` — the activity feed and open pull
  requests (`studio-artifact-ingest`).
- `src/screens/activity` (`ActivityRoot`) — the section.

Activity needs nothing but its kit.
