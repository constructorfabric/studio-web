# studio-insight

The integration seam to **Constructor Insight**
(`github.com/constructorfabric/insight`), a decision-intelligence platform whose
REST API is rooted at `/api`.

The design — why there is one seam, the upstream SQL contract, what the
warehouse holds, how components are carved out of repositories, how errors are
mapped, and the REST surface — is
[`docs/design/studio-insight.md`](../../../docs/design/studio-insight.md). This
README is what you need to work in the directory.

## In the assembly

- Gear `studio-insight`, capabilities `[rest]`, no gear deps.
- Config section `gears.studio-insight`; the host is in `config/*.yaml` and the
  key comes from the environment (`api_key_env`, `STUDIO_INSIGHT_API_KEY`), so
  the credential is never in the repository.
- Not configured in every profile — a deployment without an Insight to talk to
  simply omits the section, and every call then answers 503 with the variables
  to set. `GET /studio-insight/v1/health` says whether the wiring answers.
- The Constructor Insight kit's crate (`insight-kit`, `kits/insight/`): it names the core
  only through `studio_kit_ports` (#1201).
- Another gear reaches Insight in process, not through the gateway:
  `InsightClient` under the ClientHub scope `INSIGHT_INSTANCE_ID`, or the typed
  `studio_kit_ports::delivery::ComponentDelivery` (what [`components_catalog`](../../components/backend/src/components_catalog)
  uses for `/activity`), or `port::RepositoryAnalytics` (`activity.rs`:
  git, CI and task figures for a set of repositories over a window against
  the one before, per bucket; answered to the organizations metrics board through the repository metrics
  port, `studio_kit_ports::metrics`, in `metrics_board.rs`).
  All are published in `init`.
- [`docs/insight-quickstart.md`](../../../docs/insight-quickstart.md)
  has worked queries with their real answers and how to check the wiring.

## Working here

- `components.rs` and `activity.rs` build every SQL statement. A new value interpolated into one
  is validated and passed through `sql_string`, both.
- A new typed operation is a change here and nowhere else; `pull`/`push` stay
  as the escape hatch until it exists.
- Every route decides who may in `access.rs`: Insight is reached with the
  installation's token, so `query` and `pull`/`push` are a platform
  administrator's (`pull`/`push` only to `passthrough_resources`), the
  component routes take a repository of a project the caller reads, and
  `people/figures` builds its statements (`people.rs`) from the logins an
  organization's members confirmed.
