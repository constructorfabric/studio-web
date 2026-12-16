Replies of a Gitea 28.4 Actions API, in the shapes of its swagger
(`templates/swagger/v1-swagger.generated.json` at go-gitea/gitea v28.4.0) and
of `services/convert/convert.go`, which the Gitea driver's tests serve from a
fake Gitea (`../../gitea_tests.rs`). The data is synthetic (`acme/*`); the
fields, their types, the zero times of a run that has not started and the
`<file>@<ref>` path of a run are Gitea's.
