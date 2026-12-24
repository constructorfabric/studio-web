use anyhow::{Result, anyhow, ensure};
use async_trait::async_trait;
use reqwest::{Client, Method};
use serde_json::{Value, json};
use studio_kit_ports::session::{LaunchSpec, LaunchStage, NoCapacity};
use uuid::Uuid;

use crate::driver::{Cloud, Machine, client, response, user_data};
use crate::settings::{Provider, Settings, Size};

const ACCOUNT: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
const API: &str = "https://kubernetes.default.svc";
const VMS: &str = "virtualmachines";
const VMIS: &str = "virtualmachineinstances";

pub struct Cluster {
    #[cfg(test)]
    local: Option<String>,
    settings: Settings,
    http: Client,
    ns: String,
    storage: String,
    image: String,
}

impl Cluster {
    pub fn new(settings: Settings) -> Result<Self> {
        let Provider::KubeVirt {
            namespace,
            storage_class,
            image,
            ..
        } = settings.provider.clone()
        else {
            anyhow::bail!("expected cluster settings")
        };
        let ca = std::fs::read(format!("{ACCOUNT}/ca.crt"))?;
        let http = client()
            .add_root_certificate(reqwest::Certificate::from_pem(&ca)?)
            .build()?;
        Ok(Self {
            #[cfg(test)]
            local: None,
            settings,
            http,
            ns: namespace,
            storage: storage_class,
            image,
        })
    }
    async fn call(
        &self,
        method: Method,
        kind: &str,
        suffix: &str,
        body: Option<Value>,
    ) -> Result<Option<Value>> {
        let group = match kind {
            VMS | VMIS => "apis/kubevirt.io/v1",
            "networkpolicies" => "apis/networking.k8s.io/v1",
            _ => "api/v1",
        };
        let path = format!("/{group}/namespaces/{}/{kind}{suffix}", self.ns);
        #[cfg(test)]
        if let Some(local) = &self.local {
            return response(
                self.http
                    .request(method, format!("{local}{path}"))
                    .json(&body),
            )
            .await;
        }
        let url = format!("{API}{path}");
        let bearer = std::fs::read_to_string(format!("{ACCOUNT}/token"))?;
        let mut request = self.http.request(method, url).bearer_auth(bearer.trim());
        if let Some(value) = body {
            request = request.json(&value);
        }
        response(request).await
    }
    async fn ensure_claim(&self, spec: &LaunchSpec, windows: bool) -> Result<(String, bool)> {
        let volume = format!(
            "ws-{}{}",
            if windows { "win-" } else { "" },
            spec.workspace_dir
        );
        let claim = self
            .call(
                Method::GET,
                "persistentvolumeclaims",
                &format!("/{volume}"),
                None,
            )
            .await?;
        if let Some(existing) = &claim {
            ensure!(
                existing["metadata"]["labels"]["cf.studio.workspace_id"]
                    == spec.labels["cf.studio.workspace_id"]
                    && existing["metadata"]["labels"]["cf.studio.owner"]
                        == spec.labels["cf.studio.owner"],
                "workspace claim ownership mismatch"
            );
        } else {
            self.post("persistentvolumeclaims",json!({"apiVersion":"v1","kind":"PersistentVolumeClaim",
                "metadata":{"name":volume,"labels":{"cf.studio.workspace_id":spec.labels["cf.studio.workspace_id"],"cf.studio.owner":spec.labels["cf.studio.owner"]}},
                "spec":{"storageClassName":self.storage,"accessModes":["ReadWriteOnce"],"resources":{"requests":{"storage":format!("{}Gi",self.settings.workspace_gib)}}}
            })).await?;
        }
        Ok((volume, claim.is_none()))
    }
    async fn post(&self, kind: &str, body: Value) -> Result<()> {
        self.call(Method::POST, kind, "", Some(body))
            .await?
            .ok_or_else(|| anyhow!("cluster resource unavailable"))?;
        Ok(())
    }
    fn host(&self, name: &str) -> String {
        format!("{name}.{}.svc", self.ns)
    }
}

fn phase(vmi: &Value) -> Result<Option<LaunchStage>> {
    if vmi["status"]["conditions"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|c| {
            c["reason"] == "Unschedulable"
                || c["message"]
                    .as_str()
                    .is_some_and(|s| s.contains("exceeded quota"))
        })
    {
        return Err(NoCapacity {
            detail: "launcher has no eligible node".into(),
        }
        .into());
    }
    Ok(match vmi["status"]["phase"].as_str() {
        Some("Failed" | "Succeeded") => None,
        Some("Scheduled") => Some(LaunchStage::AttachingVolume),
        Some("Running") => Some(LaunchStage::Booting),
        _ => Some(LaunchStage::Scheduling),
    })
}

#[async_trait]
impl Cloud for Cluster {
    async fn available(&self) -> Result<bool> {
        Ok(true)
    }
    /// The namespace's closed session policy, read now: it must exist and close
    /// the launcher Pods' egress ([`crate::egress::policy_closes`]). The policy
    /// each VM gets from the driver limits ingress alone, so it says nothing
    /// here; no policy named, the answer is `false`.
    async fn egress_closed(&self) -> Result<bool> {
        let Provider::KubeVirt {
            egress_policy: Some(name),
            ..
        } = &self.settings.provider
        else {
            return Ok(false);
        };
        Ok(self
            .call(Method::GET, "networkpolicies", &format!("/{name}"), None)
            .await?
            .is_some_and(|policy| crate::egress::policy_closes(&policy)))
    }
    async fn create(&self, spec: &LaunchSpec, size: &Size, launch: Uuid) -> Result<Machine> {
        let name = format!("studio-{}", launch.simple());
        let pooled = spec.labels.contains_key("cf.studio.pool");
        let (volume, new) = if pooled {
            (String::new(), false)
        } else {
            self.ensure_claim(spec, size.windows_image.is_some())
                .await?
        };
        let userdata = user_data(spec, &self.settings, "workspace", new)?;
        let port = spec.runtime.container_port;
        let selector = json!({"cf.studio.pod":name});
        let mut labels = spec.labels.clone();
        labels.insert("cf.studio.pod".into(), name.clone());
        labels.insert("cf.studio.vm".into(), "1".into());
        let mut devices = json!({"interfaces":[{"name":"default","masquerade":{},"ports":[{"port":port,"protocol":"TCP"}]}],
            "disks":[{"name":"root","disk":{"bus":"virtio"}},{"name":"workspace","serial":"workspace","disk":{"bus":"virtio"}},{"name":"init","disk":{"bus":"virtio"}}]});
        if size.gpus > 0 {
            devices["gpus"] = Value::Array(
                (0..size.gpus)
                    .map(|i| json!({"name":format!("gpu{i}"),"deviceName":size.gpu_resource}))
                    .collect(),
            );
        }
        let mut vm = json!({"apiVersion":"kubevirt.io/v1","kind":"VirtualMachine","metadata":{"name":name,"labels":labels},
        "spec":{"runStrategy":"Always","template":{"metadata":{"labels":labels},"spec":{
            "terminationGracePeriodSeconds":10,"evictionStrategy":"None",
            "domain":{"cpu":{"cores":size.vcpus},"resources":{"requests":{"memory":format!("{}Gi",size.memory_gib)}},"devices":devices},
            "networks":[{"name":"default","pod":{}}],
            "volumes":[{"name":"root","containerDisk":{"image":size.windows_image.as_ref().unwrap_or(&self.image)}},{"name":"workspace","persistentVolumeClaim":{"claimName":volume}},
                {"name":"init","cloudInitNoCloud":{"userDataSecretRef":{"name":name}}}]
        }}}});
        if size.windows_image.is_some() {
            let guest = &mut vm["spec"]["template"]["spec"];
            guest["domain"]["features"] =
                json!({"acpi":{},"apic":{},"hyperv":{"relaxed":{},"vapic":{}}});
            guest["domain"]["clock"] = json!({"utc":{},"timer":{"hyperv":{}}});
            guest["volumes"][2] =
                json!({"name":"init","cloudInitConfigDrive":{"userDataSecretRef":{"name":name}}});
        }
        if pooled {
            let guest = &mut vm["spec"]["template"]["spec"];
            guest["volumes"]
                .as_array_mut()
                .ok_or_else(|| anyhow!("invalid VM volumes"))?
                .remove(1);
            guest["domain"]["devices"]["disks"]
                .as_array_mut()
                .ok_or_else(|| anyhow!("invalid VM disks"))?
                .remove(1);
        }
        self.post("networkpolicies",json!({"apiVersion":"networking.k8s.io/v1","kind":"NetworkPolicy","metadata":{"name":name},
            "spec":{"podSelector":{"matchLabels":selector},"policyTypes":["Ingress"],"ingress":[{"from":[{"ipBlock":{"cidr":format!("{}/32",self.settings.backend_ip)}}],"ports":[{"protocol":"TCP","port":port}]}]}})).await?;
        let created: Result<()> = async {
            self.post("secrets",json!({"apiVersion":"v1","kind":"Secret","metadata":{"name":name},"stringData":{"userdata":userdata}})).await?;
            self.post("services",json!({"apiVersion":"v1","kind":"Service","metadata":{"name":name},"spec":{"type":"ClusterIP","publishNotReadyAddresses":true,"selector":selector,"ports":[{"port":port,"targetPort":port}]}})).await?;
            self.post(VMS,vm).await
        }.await;
        if let Err(e) = created {
            let _ = self.delete(&name).await;
            return Err(e);
        }
        Ok(Machine {
            host: self.host(&name),
            handle: name,
            launch,
            live: true,
        })
    }
    async fn attach(&self, machine: &Machine, spec: &LaunchSpec) -> Result<(String, bool)> {
        let (volume, new) = self.ensure_claim(spec, false).await?;
        let bearer = std::fs::read_to_string(format!("{ACCOUNT}/token"))?;
        let url = format!(
            "{API}/apis/subresources.kubevirt.io/v1/namespaces/{}/virtualmachines/{}/addvolume",
            self.ns, machine.handle
        );
        response(self.http.put(url).bearer_auth(bearer.trim()).json(&json!({
            "name":"workspace","disk":{"serial":"workspace","disk":{"bus":"scsi"}},
            "volumeSource":{"persistentVolumeClaim":{"claimName":volume}}
        })))
        .await?
        .ok_or_else(|| anyhow!("volume hotplug unavailable"))?;
        Ok(("workspace".into(), new))
    }
    async fn list(&self) -> Result<Vec<Machine>> {
        let list = self
            .call(Method::GET, VMS, "?labelSelector=cf.studio.vm%3D1", None)
            .await?
            .ok_or_else(|| anyhow!("KubeVirt unavailable"))?;
        let mut machines = vec![];
        for vm in list["items"]
            .as_array()
            .ok_or_else(|| anyhow!("invalid VM list"))?
        {
            let meta = &vm["metadata"];
            if !meta["deletionTimestamp"].is_null() {
                continue;
            }
            let launch: Uuid =
                serde_json::from_value(meta["labels"]["cf.studio.launch_id"].clone())?;
            let name = format!("studio-{}", launch.simple());
            ensure!(meta["name"] == name, "unexpected VM identity");
            machines.push(Machine {
                host: self.host(&name),
                handle: name,
                launch,
                live: true,
            });
        }
        Ok(machines)
    }
    async fn state(&self, handle: &str) -> Result<Option<LaunchStage>> {
        let suffix = format!("/{handle}");
        let Some(vm) = self.call(Method::GET, VMS, &suffix, None).await? else {
            return Ok(None);
        };
        if vm["status"]["printableStatus"] == "ErrorUnschedulable"
            || vm["status"]["conditions"]
                .to_string()
                .contains("exceeded quota")
        {
            return Err(NoCapacity {
                detail: "launcher capacity exhausted".into(),
            }
            .into());
        }
        phase(
            &self
                .call(Method::GET, VMIS, &suffix, None)
                .await?
                .unwrap_or_default(),
        )
    }
    async fn delete(&self, handle: &str) -> Result<()> {
        for kind in [VMS, "services", "secrets", "networkpolicies"] {
            self.call(Method::DELETE, kind, &format!("/{handle}"), None)
                .await?;
        }
        Ok(())
    }
}

#[test]
fn unschedulable_is_terminal_and_running_is_still_booting() {
    assert_eq!(
        phase(&json!({"status":{"phase":"Running"}})).unwrap(),
        Some(LaunchStage::Booting)
    );
    assert!(
        phase(&json!({"status":{"conditions":[{"reason":"Unschedulable"}]}}))
            .unwrap_err()
            .is::<NoCapacity>()
    );
}

#[tokio::test]
async fn creates_a_private_guest_and_retains_its_claim() {
    let (local, requests) = crate::fake::server().await;
    let settings = crate::fake::settings();
    let cluster = Cluster {
        local: Some(local),
        http: client().build().unwrap(),
        ns: "sessions".into(),
        storage: "fast".into(),
        image: "local".into(),
        settings,
    };
    let vm = cluster
        .create(
            &crate::fake::launch(),
            &cluster.settings.sizes["standard"],
            Uuid::from_u128(10),
        )
        .await
        .unwrap();
    cluster.delete(&vm.handle).await.unwrap();
    let seen = requests.lock().unwrap();
    let bodies: Vec<_> = seen
        .iter()
        .filter(|(method, _, _)| method == Method::POST)
        .map(|(_, _, body)| body)
        .collect();
    assert_eq!(bodies[0]["kind"], "PersistentVolumeClaim");
    assert_eq!(bodies[1]["kind"], "NetworkPolicy");
    assert_eq!(bodies[2]["kind"], "Secret");
    assert_eq!(bodies[3]["spec"]["type"], "ClusterIP");
    let spec = &bodies[4]["spec"]["template"]["spec"];
    // The backend owns the HTTP probe. Kubelet traffic is outside the allowed /32.
    assert!(spec["readinessProbe"].is_null());
    assert_eq!(bodies[3]["spec"]["publishNotReadyAddresses"], true);
    assert_eq!(
        spec["volumes"][2]["cloudInitNoCloud"]["userDataSecretRef"]["name"],
        vm.handle
    );
    assert!(!seen.iter().any(
        |(method, path, _)| method == Method::DELETE && path.contains("persistentvolumeclaims")
    ));
}

#[tokio::test]
async fn only_a_named_closed_policy_closes_the_launchers_egress() {
    let (local, requests) = crate::fake::server().await;
    let cluster = |egress_policy: Option<&str>| {
        let mut settings = crate::fake::settings();
        if let Provider::KubeVirt {
            egress_policy: p, ..
        } = &mut settings.provider
        {
            *p = egress_policy.map(Into::into);
        }
        Cluster {
            local: Some(local.clone()),
            http: client().build().unwrap(),
            ns: "sessions".into(),
            storage: "fast".into(),
            image: "local".into(),
            settings,
        }
    };
    assert!(!cluster(None).egress_closed().await.unwrap());
    // The fake cluster answers `{}` for the policy: it says nothing of egress.
    assert!(
        !cluster(Some("studio-session-egress"))
            .egress_closed()
            .await
            .unwrap()
    );
    assert!(requests.lock().unwrap().iter().any(|(m, p, _)| {
        m == Method::GET
            && p == "/apis/networking.k8s.io/v1/namespaces/sessions/networkpolicies/studio-session-egress"
    }));
}
