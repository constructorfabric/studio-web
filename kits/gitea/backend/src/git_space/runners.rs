//! ADR-0090 §5. Only the bootstrap account talks to Kubernetes. The runner
//! gets a namespaced service account and jobs get no Kubernetes credential.
use super::{gitea_admin::GiteaAdmin, service::Backing};
use anyhow::{Context, Result, ensure};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use studio_kit_ports::{
    git_space::{RunnerAction, RunnerStatus},
    reach::Reached,
};

const NAME: &str = "studio-runner";
const MANAGED: &str = "app.kubernetes.io/managed-by";
const OWNER: &str = "studio.constructor.tech/organization";

struct Cluster {
    http: reqwest::Client,
    root: String,
    token: String,
}
impl Cluster {
    fn configured() -> Result<Self> {
        let root = std::env::var("STUDIO_RUNNER_CLUSTER_URL")?;
        ensure!(
            root.starts_with("https://"),
            "runner cluster requires HTTPS"
        );
        let ca = std::fs::read(std::env::var("STUDIO_RUNNER_CLUSTER_CA_FILE")?)?;
        let token = std::fs::read_to_string(std::env::var("STUDIO_RUNNER_CLUSTER_TOKEN_FILE")?)?;
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(30))
            .add_root_certificate(reqwest::Certificate::from_pem(&ca)?)
            .build()?;
        Ok(Self {
            http,
            root: root.trim_end_matches('/').to_owned(),
            token: token.trim().to_owned(),
        })
    }
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Option<Value>> {
        let missing_ok = method != Method::PATCH;
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.root))
            .bearer_auth(&self.token);
        if let Some(v) = body {
            req = req
                .query(&[("fieldManager", "studio-ci")])
                .header("Content-Type", "application/apply-patch+yaml")
                .body(serde_json::to_vec(v)?)
        }
        let res = req.send().await?;
        if missing_ok && res.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let res = res.error_for_status()?;
        if res.status() == StatusCode::NO_CONTENT {
            return Ok(None);
        }
        Ok(Some(res.json().await?))
    }
}
fn objects(ns: &str, root: &str, token: &str, image: &str, job: &str) -> Vec<(String, Value)> {
    let core = format!("/api/v1/namespaces/{ns}");
    let rbac = format!("/apis/rbac.authorization.k8s.io/v1/namespaces/{ns}");
    let apps = format!("/apis/apps/v1/namespaces/{ns}");
    let meta = json!({"name":NAME,"namespace":ns});
    let role = "rbac.authorization.k8s.io/v1";
    vec![
        (
            format!("{rbac}/rolebindings/studio-bootstrap"),
            json!({"apiVersion":role,"kind":"RoleBinding","metadata":{"name":"studio-bootstrap","namespace":ns},"roleRef":{"apiGroup":"rbac.authorization.k8s.io","kind":"ClusterRole","name":"admin"},"subjects":[{"kind":"ServiceAccount","name":"deployer","namespace":"studio-environments"}]}),
        ),
        (
            format!("{core}/serviceaccounts/{NAME}"),
            json!({"apiVersion":"v1","kind":"ServiceAccount","metadata":meta}),
        ),
        (
            format!("{rbac}/roles/{NAME}"),
            json!({"apiVersion":role,"kind":"Role","metadata":meta,"rules":[
 {"apiGroups":[""],"resources":["pods"],"verbs":["create","get","list","delete"]},
 {"apiGroups":[""],"resources":["pods/exec"],"verbs":["create","get"]},
 {"apiGroups":[""],"resources":["pods/log"],"verbs":["get"]},
 {"apiGroups":[""],"resources":["secrets"],"verbs":["create","delete"]}]}),
        ),
        (
            format!("{rbac}/rolebindings/{NAME}"),
            json!({"apiVersion":role,"kind":"RoleBinding","metadata":meta,"roleRef":{"apiGroup":"rbac.authorization.k8s.io","kind":"Role","name":NAME},"subjects":[{"kind":"ServiceAccount","name":NAME,"namespace":ns}]}),
        ),
        (
            format!("{core}/secrets/{NAME}"),
            json!({"apiVersion":"v1","kind":"Secret","metadata":meta,"stringData":{"token":token}}),
        ),
        (
            format!("{core}/persistentvolumeclaims/{NAME}"),
            json!({"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":meta,"spec":{"accessModes":["ReadWriteOnce"],"resources":{"requests":{"storage":"1Gi"}}}}),
        ),
        (
            format!("{apps}/deployments/{NAME}"),
            json!({"apiVersion":"apps/v1","kind":"Deployment","metadata":meta,"spec":{"replicas":1,"strategy":{"type":"Recreate"},"selector":{"matchLabels":{"app":NAME}},"template":{"metadata":{"labels":{"app":NAME}},"spec":{"serviceAccountName":NAME,
 "volumes":[{"name":"data","persistentVolumeClaim":{"claimName":NAME}}],
 "containers":[{"name":"runner","image":image,"securityContext":{"privileged":false,"allowPrivilegeEscalation":false},"volumeMounts":[{"name":"data","mountPath":"/data"}],
 "env":[{"name":"GITEA_INSTANCE_URL","value":root},{"name":"GITEA_RUNNER_NAME","value":ns},{"name":"GITEA_RUNNER_LABELS","value":format!("studio:kubernetes://{job}")},{"name":"GITEA_RUNNER_REGISTRATION_TOKEN","valueFrom":{"secretKeyRef":{"name":NAME,"key":"token"}}}]}]}}}}),
        ),
    ]
}
async fn reconcile_robot(admin: &GiteaAdmin, owner: &str, robot: Option<&Value>) -> Result<()> {
    for (key, name) in [
        ("username", "STUDIO_REGISTRY_USERNAME"),
        ("token", "STUDIO_REGISTRY_TOKEN"),
    ] {
        let path = format!("/orgs/{owner}/actions/secrets/{name}");
        if let Some(r) = robot {
            let value = r[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .context("incomplete registry robot")?;
            admin
                .req(Method::PUT, &path)
                .json(&json!({"data":value}))
                .send()
                .await?
                .error_for_status()?;
        } else {
            let response = admin.req(Method::DELETE, &path).send().await?;
            if response.status() != StatusCode::NOT_FOUND {
                response.error_for_status()?;
            }
        }
    }
    Ok(())
}
async fn mirrors(admin: &GiteaAdmin) -> Result<()> {
    let version: Value = admin
        .req(Method::GET, "/version")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    ensure!(version["version"] == "28.4.0", "expected Gitea 28.4.0");
    for (name, pin) in studio_kit_ports::git_space::MIRRORED_ACTIONS {
        let path = format!("/repos/actions/{name}");
        let repo = admin.req(Method::GET, &path).send().await?;
        if repo.status() == StatusCode::NOT_FOUND {
            admin.req(Method::POST,"/repos/migrate").json(&json!({"repo_owner":"actions","repo_name":name,"clone_addr":format!("https://github.com/actions/{name}.git"),"mirror":true,"service":"git"})).send().await?.error_for_status()?;
        } else {
            ensure!(
                repo.error_for_status()?.json::<Value>().await?["mirror"] == true,
                "actions/{name} must be a mirror"
            )
        }
        let commit: Value = admin
            .req(Method::GET, &format!("{path}/git/commits/{pin}"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        ensure!(commit["sha"] == pin, "missing pinned actions/{name}");
    }
    Ok(())
}
pub(super) async fn reconcile(
    admin: &GiteaAdmin,
    backing: &dyn Backing,
    reached: &Reached,
    owner: &str,
    action: RunnerAction,
) -> Result<RunnerStatus> {
    let org = reached.tenant().to_string();
    let ns = format!("studio-ci-{org}");
    let path = format!("/orgs/{owner}/actions/runners");
    let cluster = Cluster::configured()?;
    let nspath = format!("/api/v1/namespaces/{ns}");
    let namespace = cluster.call(Method::GET, &nspath, None).await?;
    if let Some(v) = &namespace {
        let labels = &v["metadata"]["labels"];
        ensure!(
            labels[MANAGED] == "constructor-studio"
                && labels[OWNER] == org
                && labels["pod-security.kubernetes.io/enforce"] == "baseline",
            "unexpected runner namespace ownership or security policy"
        );
    }
    let rows: Value = admin
        .req(Method::GET, &format!("{path}?limit=100"))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let all = rows
        .as_array()
        .or_else(|| rows["runners"].as_array())
        .or_else(|| rows["entries"].as_array())
        .context("unknown runner response")?;
    ensure!(
        rows["total_count"].as_u64().unwrap_or_default() <= all.len() as u64,
        "runner listing incomplete"
    );
    let ours: Vec<_> = all.iter().filter(|r| r["name"] == ns).collect();
    let mut registered = ours.len();
    if action == RunnerAction::Provision {
        let image = std::env::var("STUDIO_RUNNER_IMAGE")?;
        let job = std::env::var("STUDIO_RUNNER_JOB_IMAGE")?;
        for value in [&image, &job] {
            ensure!(
                value.contains("@sha256:") && !value.contains([',', ' ', '\n']),
                "pin runner images by digest"
            )
        }
        mirrors(admin).await?;
        let robot = studio_kit_ports::ci::robot_file(reached.tenant())
            .map(|p| -> Result<Value> { Ok(serde_json::from_slice(&std::fs::read(p)?)?) })
            .transpose()?;
        reconcile_robot(admin, owner, robot.as_ref()).await?;
        if namespace.is_none() {
            cluster.call(Method::PATCH,&nspath,Some(&json!({"apiVersion":"v1","kind":"Namespace","metadata":{"name":ns,"labels":{(MANAGED):"constructor-studio",(OWNER):org,"pod-security.kubernetes.io/enforce":"baseline"}}}))).await?;
        }
        let registration: Value = admin
            .req(Method::POST, &format!("{path}/registration-token"))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let token = registration["token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("no runner registration token")?;
        backing.keep_runner_registration(reached, token).await?;
        for (url, body) in objects(&ns, admin.root(), token, &image, &job) {
            cluster.call(Method::PATCH, &url, Some(&body)).await?;
        }
    } else if action == RunnerAction::Remove {
        if namespace.is_some() {
            for (url, _) in objects(&ns, "", "", "", "").into_iter().rev().take(6) {
                cluster.call(Method::DELETE, &url, None).await?;
            }
        }
        for r in ours {
            let id = r["id"].as_u64().context("missing runner id")?;
            admin
                .req(Method::DELETE, &format!("{path}/{id}"))
                .send()
                .await?
                .error_for_status()?;
        }
        reconcile_robot(admin, owner, None).await?;
        backing.keep_runner_registration(reached, "revoked").await?;
        registered = 0;
    }
    let ready = registered > 0
        && cluster
            .call(
                Method::GET,
                &format!("/apis/apps/v1/namespaces/{ns}/deployments/{NAME}"),
                None,
            )
            .await?
            .is_some_and(|v| v["status"]["readyReplicas"] == 1);
    Ok(RunnerStatus {
        namespace: ns,
        ready,
        registered,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn runner_is_namespaced_and_unprivileged() {
        let items = objects(
            "org-a",
            "https://git.example.org",
            "registration",
            "runner",
            "job",
        );
        for (url, body) in &items {
            assert!(url.contains("/namespaces/org-a/"));
            assert_eq!(body["metadata"]["namespace"], "org-a");
            if body["kind"] != "Secret" {
                assert!(!body.to_string().contains("registration"))
            }
        }
        let pod = &items.last().unwrap().1["spec"]["template"]["spec"];
        assert_eq!(pod["containers"][0]["securityContext"]["privileged"], false);
        assert!(pod.to_string().contains("studio:kubernetes://job"));
        assert!(!pod.to_string().contains("hostPath"));
    }
}
