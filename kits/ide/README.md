# The ide kit

A project's IDE (ADR-0080): the core's IDE port, filled by this kit, with the
IDE builds the kit runs. Everything the kit is lives in this folder.

| Folder | What it is | Built by |
|---|---|---|
| `kit.json`, `config/` | The kit's manifest and its config fragments | the backend |
| `backend/` | The kit's crate (`ide-kit`): the IDE runtimes and the studio-theia bridge ([README](backend/README.md)) | the backend's Cargo workspace |
| `mfe/`, `shell/` | The portal's IDE screen and the kit's shell contributions | the portal's npm workspaces |
| `theia/` | The Theia IDE: the browser session image, the desktop app, the Studio extensions ([README](theia/README.md)) | its own npm project and `theia/Dockerfile` (context `kits/ide/theia`) |
| `vscode/` | The VS Code (openvscode-server) session image | `vscode/build.sh`, from the repository root |
| `bridge/` | The IDE bridge protocol (`protocol.json`) the backend, the portal and both IDEs test their names against | nothing: read by tests |

`theia/` and `vscode/` are products of their own, with their own lint, tests
and images. The portal's lint and dependency rules, the backend and portal
Dockerfiles (`Dockerfile.src.dockerignore`) and the backend and frontend CI
filters leave them out; `.github/workflows/studio-delivery.yml`'s `theia`
filter, `desktop.yml`, `gearbox-engine.yml` and `studio-cli.yml` build them.
