# Graph PostgreSQL for dev and test

This is an experimental PostgreSQL 19 beta deployment. PostgreSQL 19 is not in
CloudNativePG's supported PostgreSQL range yet; do not use this profile for
production data.

## Connections

`max_connections` is **164** in both templates. It is written down rather than
inherited because it is a budget several other files spend against, and an
implicit ceiling is one nobody can check. It allows **at most 2 backend
replicas**: the chart refuses to render a third, by autoscaler
(`backend.autoscaling.maxReplicas`, 2 by default) or by `backend.replicas`
(`deploy/helm/studio-web/templates/backend/deployment.yaml`). Per backend
replica:

| Consumer | Ceiling | Where it is set |
|---|---|---|
| studio-backend, 8 gear pools | 24 | `pool.max_conns: 3` on `pg_main`, `studio-backend/config/k8s.yaml` |
| studio-backend, 6 quiet gear pools | 12 | `max_conns: 2` on nodes-registry, resource-group, simple-user-settings, file-storage, oagw, mini-chat |
| studio-backend, graph-storage | 8 | that gear's own `pool` override |
| studio-backend, studio-domain-model | 8 | that gear's own `pool` override (ADR-0066); 2 until 2026-11-10, 6 until #1077 |
| studio-backend, studio-events | 2 | that gear's own `pool` override |
| studio-backend, studio-product | 2 | that gear's own `pool` override (ADR-0053) |
| studio-backend, studio-artifact-ingest | 2 | that gear's own `pool` override |
| studio-backend, studio-environments | 1 | that gear's own `pool` override (ADR-0062) |
| studio-backend, github-mirror | 2 | that gear's own `pool` override |
| studio-backend, studio-audit | 2 | that gear's own `pool` override (ADR-0092) |
| studio-backend, studio-spec-graph | 1 | that gear's own `pool` override (`kits/spec-graph/config/k8s.yaml`) |
| studio-backend, postgres-usage-collector-plugin | 3 | 1 on its toolkit `pool`, 2 on its own sqlx pool (`pool_size_max`) |
| studio-backend, advisory-lock sessions | 2 | none: toolkit-db pins one connection per `Db` that takes a session lock (its `LockManager`, a pool of `max=1`/`min=1`, never reaped), the domain model's fill lock and the scheduler's ticker |
| **One replica** | **69** | |

And once, whatever the number of replicas:

| Consumer | Ceiling | Where it is set |
|---|---|---|
| Keycloak | 10 | `keycloak.dbPoolMaxSize`, `deploy/helm/studio-web/values.yaml` |
| gears-matcher (its own release, `deploy/helm/gears-matcher`) | 3 | `database.pool`, one replica only (ADR-0076) |
| backend-bootstrap Job | ~2 | transient, one pass per upgrade |
| CloudNativePG + exporter | ~5 | the operator |
| `superuser_reserved_connections` | 3 | PostgreSQL default |
| **Everyone else** | **~23** | |

The thing to know before changing any of it: toolkit-db caches one pool **per
gear**, not per server, so the `max_conns` on `pg_main` is multiplied by the
number of gear databases that inherit it -- eight (the gears in `k8s.yaml`
with a `database:` on `pg_main` and no `pool` of their own). Raising it by one
raises the ceiling by eight per replica. Give a single gear its own `pool`
block instead, the way `graph-storage` has one.

The arithmetic for two replicas, which is the whole reason for the numbers:

| Pools | per replica | two replicas | with everyone else | fits? |
|---|---|---|---|---|
| shared 4 (until 2026-11) | 82 | 164 | 187 | no |
| shared 3, domain-model 6 (until #1077) | 68 | 136 | 159 | yes, 1 spare |
| shared 3, six quiet gears at 2, domain-model 8 (until the audit) | 64 | 128 | 151 | yes, 9 spare |
| the same and studio-audit at 2 (ADR-0092), as the table counted it | 66 | 132 | 155 | yes, 5 spare |
| the same with the two lock sessions it left out | 68 | 136 | 159 | 160: yes, 1 spare |
| **the same and studio-spec-graph at 1 (today)** | **69** | **138** | **161** | **164: yes, 3 spare** |
| shared 2 everywhere | 54 | 108 | 131 | yes, but a queue |

A third replica at today's pools would need 207, 230 with everyone else, so
two is the most the budget allows. A change that lets a third in, smaller
pools or a higher `max_connections`, updates this table and the chart's
refusal together.

The shared pool was 4 until the domain read model (ADR-0066), the product
descriptions (ADR-0053) and the environments gear (ADR-0062) each took their
own pool: two replicas then needed more than 160, and a second replica could
not start without raising `max_connections` again. It is 3 now, not the
server limit higher:

- **Lowering one knob** that every small gear inherits frees eight
  connections per replica; lowering any single gear's own pool frees one or
  two, and the gears with their own pools have them because they need them.
- **Two replicas at 3 give each gear 6** connections in all, more than one
  replica at 4 gave it. A gear that queues behind 3 on one replica is one that
  wants its own `pool` block anyway.
- **Raising the ceiling is not free.** A PostgreSQL backend is a process, so
  every ten more is roughly another 30 MB of resident memory at saturation,
  and `max_connections` is not reloadable.

Two is the floor not to go to for a gear serving a burst: it would be a queue
rather than a budget. The six quiet gears are at 2 because they serve none --
over a week neither Dev nor Test held more than two connections to any of
their databases, so their third connection was budget nobody spent.

That budget went to studio-domain-model (#1077). Documents, artifacts, kits,
reports and the domain-object PDP all read the model through its pool, and at
6 it queued 1441 waits over 2 s in 47 minutes on Dev. Eight is six for a
screen's dozen parallel reads and two for the read-model fills and sweeps
that hold a connection for seconds at a time. It is not more because
PostgreSQL has one CPU on Dev: a ninth connection would queue inside the
server instead of in the pool. Most of those waits were reads that should not
have happened (every project's rows read once per project, writes on reads);
they are removed in their own changes, and the pool is sized for what is
left. The pooler below is the other way to make room and is not available
yet.

It went from 160 to 164 for studio-spec-graph's one connection: the budget had
one to spare, and two replicas needed two.

> **Changing `max_connections` takes effect on the next Deploy Infra**, and it
> restarts PostgreSQL -- it is not a reloadable parameter. Plan it like any
> other database restart. Changing a `max_conns` takes effect on the next
> backend deploy.

### PgBouncer

`pooler.template.yaml` is a CloudNativePG `Pooler` and is **deliberately not
applied**. Session pooling would multiplex nothing here (the backend's pools
are long-lived, so each would simply hold a server connection), and transaction
pooling is blocked by two things in the backend: sqlx's per-connection prepared
statement cache, which toolkit-db exposes no way to disable, and
studio-scheduler's session-level advisory lock, which transaction pooling would
quietly stop enforcing. The file states both in full, along with what to change
and how to verify it afterwards.

## Ordering

1. Create an `infra-v*` tag on a tested commit from `main` and wait for the
   **Build Images** workflow to publish the infrastructure release.
2. Confirm that the graph PostgreSQL and Keycloak release images are readable
   from GHCR.
   Public image visibility does not grant Kubernetes deploy access; deployments
   remain controlled by cluster RBAC.
3. Install the pinned CloudNativePG operator version documented in the cluster
   runbook and wait for its controller deployment.
4. Run **Deploy Infra** with the published `infra-v*` tag. It renders the
   matching template with the versioned image reference and applies it to the
   selected namespace.
5. Wait for `cluster/studio-postgres` to report `Cluster in healthy state`.
6. Verify that Secret `studio-postgres-app` exists. CloudNativePG creates it;
   both Helm environment values map the username key to `username`.

The dev template creates one 10 GiB Cinder-backed instance. The test template
creates two 20 GiB Cinder-backed instances on separate nodes. Neither exposes a
public Service. Each template also reconciles a separate logical `keycloak`
database and login role inside the same PostgreSQL cluster. Create the
namespace-local `keycloak-postgres-app` Secret before applying the template; it
must use type `kubernetes.io/basic-auth`, contain `username: keycloak` and a
strong `password`, and also provide `host`, `port`, and `dbname` keys for the
Keycloak workload. Keycloak 26.7 does not officially support PostgreSQL 19, so
this shared-cluster layout is for dev/test only. Backup configuration is
intentionally a separate gate and must be completed before storing important
data.
