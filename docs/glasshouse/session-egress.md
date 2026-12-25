# Closed session egress

What a Glasshouse IDE session can reach on the network, how the chart closes
the rest, and what a security test checks. Issue #1224; the network part of
[ADR-0094](../adr/0094-an-outside-client-drives-the-sessions-agent-through-studio.md)'s
consequences (restricting the agents is not enough: the session's network has
to be closed too).

## What a session reaches

In the Glasshouse edition (`deploy/helm/editions/glasshouse.yaml`,
`backend.sessions.networkPolicy.mode: closed`) a session Pod reaches:

| Destination | Why | How the policy names it |
|---|---|---|
| The cluster's DNS | name resolution | the DNS Pods (`closed.dns`: namespace and labels, `kube-system` / `k8s-app: kube-dns` by default), port 53 |
| The backend's API port | the session's `/studio-api` bridge, and the models: every agent reaches its model through studio-llm-proxy on the backend, never the provider directly | the backend Pods of this release |
| The installation Git (ADR-0087) | the company's Git space: clone, fetch, push | its Pods in this namespace (`closed.installationGit`), the proxy's port 8080 |
| Each entry of `closed.allow` | a package mirror, or another destination the installation decides on | its CIDRs or its Pods, with its ports |

Nothing else: not the internet, not the cluster's other Services, not another
session. Only the backend reaches a session (the policy's ingress), so the
sessions of two organizations in one namespace cannot reach each other.

The installation Git's public address (`https://<host>/gitea/`, for every host
the release serves) is handed to the session as its in-cluster Service
(`http://gitea.<namespace>.svc.cluster.local/gitea/`): the backend rewrites
the clone addresses it gives the session (`STUDIO_SESSION_GIT_URL_REWRITES`),
so the session needs no route out to clone its sources.

## The backend refuses a session it cannot confine

The edition's file (`studio-backend/editions/glasshouse.json`) guarantees
`session-egress-closed`. Where it does, the backend asks the session runtime
before every launch whether it confines the session's egress, and refuses the
launch if not (503, "IDE sessions are off"). The Kubernetes runtime answers by
reading the chart's policy (`STUDIO_SESSION_EGRESS_POLICY`): it must exist,
say `cf.studio/session-egress: closed`, select session Pods, limit their
egress and ingress, and let no rule go everywhere (no empty `to`, no
`0.0.0.0/0`). A read error counts as not closed. The VM runtimes (the
`vm-sessions` kit) answer from their own rules: on OpenStack the session
security group against the kit's `egress_allow` list, on KubeVirt the
namespace policy the kit's `provider.egress_policy` names
([vm-sessions §13.5](../design/vm-sessions.md#135-what-isolates-what)).
Without that setting a VM session is refused where the edition guarantees
closed egress.

## Settings

```yaml
backend:
  sessions:
    networkPolicy:
      enabled: true
      mode: closed
      closed:
        allow:
          - name: npm mirror
            cidrs: ["192.0.2.10/32"]      # an address, never 0.0.0.0/0
            ports: [{ port: 443 }]
          - name: in-cluster mirror
            namespace: mirrors
            podLabels: { app: package-mirror }
            ports: [{ port: 4873 }]
```

The chart refuses `egressCidrs` in mode closed, an `allow` entry of
`0.0.0.0/0` or `::/0`, an entry without ports, and an unknown mode. A
NetworkPolicy names no host: a destination outside the cluster is an address
here, or a Cilium `toFQDNs` policy kept with the cluster's own policies (the
chart renders no CiliumNetworkPolicy: some Argo CD projects refuse the kind).

The Studio edition keeps mode `open` (DNS, the backend, and `egressCidrs` on
443 and 22).

## Checklist for the security test

Closed by this change:

- [ ] A session cannot reach the internet: `curl https://example.com` and
      `git push` to an outside host fail from the IDE's terminal.
- [ ] A session cannot reach another session's Pod or Service.
- [ ] A session cannot reach the cluster's other Services (the database,
      Keycloak, the API server).
- [ ] A session clones from, fetches from and pushes to the installation Git.
- [ ] OpenCode reaches its model (through the backend).
- [ ] Deleting the policy, or changing its annotation, makes the next launch
      fail with "IDE sessions are off"; restoring it makes launches work.

To verify on the cluster, not given by the chart:

- [ ] No other policy selects session Pods and opens more: policies add up,
      so a namespace- or cluster-wide allow (for example a Cilium policy kept
      with the cluster's bundles) reopens what this one closes.
- [ ] DNS: the session can resolve names, so DNS tunnelling to an outside
      resolver depends on the cluster's DNS forwarding; a resolver that
      answers only the cluster's zones closes it.

Known open (tracked separately):

- **Package registries.** Without a mirror in `closed.allow`, `pnpm install`
  and `cargo fetch` from the public registries fail in a session. Builds use
  what the image and the workspace already hold (`CARGO_NET_OFFLINE`).
- **VM sessions** (`vm-sessions` kit): the OpenStack driver answers from the
  session security group, the KubeVirt driver from the namespace policy; the
  guest's nftables are a second layer only
  ([vm-sessions §13.4](../design/vm-sessions.md#134-inside-the-guest)). Nobody
  has run either against a live cloud or cluster yet. A Windows guest has no
  nftables layer.
- **Other channels** out of a session: IDE download and upload are held by
  the backend's IDE proxy and reviewed ([file transfers](file-transfers.md),
  #1305); the clipboard, the editor's own channel and the browser
  ([Construct Browser](construct-browser.md)) and terminal port forwarding are
  not network egress and stay with the browser track (#1315).
- **Gitea over plain HTTP in the cluster.** The session's Git traffic to the
  in-cluster Service is not TLS; it stays on the cluster network.
