Replies of a Gitea 28.4 Actions API, in the shapes of its swagger
(`templates/swagger/v1-swagger.generated.json` at go-gitea/gitea v28.4.0) and
of `services/convert/convert.go`, which the Gitea driver's tests serve from a
fake Gitea (`../driver_tests.rs`). The data is synthetic (`acme/*`); the
fields, their types, the zero times of a run that has not started and the
`<file>@<ref>` path of a run are Gitea's.

`runner_cluster_ca.pem` is a throwaway self-signed certificate for
`cluster.example.com` (its key was never kept), the CA the runner settings'
tests (`../git_space/runner_config.rs`, `../git_space/service_tests.rs`)
accept as a parseable PEM.
