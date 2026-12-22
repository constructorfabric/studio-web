//! An idle guest has no workspace. Only its creating process can enroll it.
use std::collections::BTreeMap;
use std::time::Instant;

use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use studio_kit_ports::ide::IdeRuntime;
use tokio::sync::Mutex;

use super::*;

pub(super) struct Guest {
    machine: Machine,
    enrollment: [u8; 32],
    ready: bool,
    created: Instant,
}

#[derive(Default)]
pub(super) struct Pool(Mutex<BTreeMap<String, Vec<Guest>>>);

impl Pool {
    pub(super) async fn take(&self, id: &str) -> Option<Guest> {
        let mut pools = self.0.lock().await;
        let guests = pools.get_mut(id)?;
        let index = guests.iter().position(|g| g.ready)?;
        Some(guests.swap_remove(index))
    }
}

fn encrypt(key: &[u8; 32], data: &mut Vec<u8>) -> Result<()> {
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, key)
        .map_err(|_| anyhow!("invalid enrollment key"))?;
    let mut nonce = [0; 12];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| anyhow!("randomness unavailable"))?;
    aead::LessSafeKey::new(key)
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::empty(),
            data,
        )
        .map_err(|_| anyhow!("cannot seal enrollment"))?;
    data.extend_from_slice(&nonce);
    Ok(())
}

impl Driver {
    pub(super) async fn claim(
        &self,
        guest: Guest,
        spec: &LaunchSpec,
        record: &Record,
    ) -> Result<LaunchedSession> {
        let machine = guest.machine;
        let result: Result<()> = async {
            let (serial, new) = self.cloud.attach(&machine, spec).await?;
            let mut payload = user_data(spec, &self.settings, &serial, new)?.into_bytes();
            encrypt(&guest.enrollment, &mut payload)?;
            let url = format!("http://{}:{}/enroll", machine.host, record.port);
            let answer = self.probe.post(url).body(payload).send().await?;
            ensure!(
                answer.status() == StatusCode::NO_CONTENT,
                "guest enrollment failed"
            );
            self.vault
                .write(&key(machine.launch), record, false)
                .await?;
            Ok(())
        }
        .await;
        if let Err(error) = result {
            let _ = self.cloud.delete(&machine.handle).await;
            return Err(error);
        }
        Ok(LaunchedSession {
            handle: machine.handle,
            address: SessionAddress::Service {
                host: machine.host,
                port: record.port,
            },
        })
    }

    async fn prepare(&self, runtime: &'static IdeRuntime, id: &str, size: &Size) -> Result<Guest> {
        let launch = Uuid::new_v4();
        let mut enrollment = [0; 32];
        SystemRandom::new()
            .fill(&mut enrollment)
            .map_err(|_| anyhow!("randomness unavailable"))?;
        let spec = LaunchSpec {
            runtime,
            env: vec![format!("STUDIO_POOL_KEY={}", STANDARD.encode(enrollment))],
            size: None,
            workspace_dir: String::new(),
            image: String::new(),
            workspace_host_dir: String::new(),
            local_binds: vec![],
            name: format!("standby-{launch}"),
            port: runtime.container_port,
            labels: [
                ("cf.studio.pool".into(), id.into()),
                ("cf.studio.launch_id".into(), launch.to_string()),
                ("cf.studio.session".into(), "1".into()),
                ("cf.studio.workspace_id".into(), "unassigned".into()),
                ("cf.studio.owner".into(), "unassigned".into()),
            ]
            .into(),
        };
        let machine = self.cloud.create(&spec, size, launch).await?;
        Ok(Guest {
            machine,
            enrollment,
            ready: false,
            created: Instant::now(),
        })
    }

    async fn maintain(&self, runtime: &'static IdeRuntime) -> Result<bool> {
        let stored: Option<Stored> = self.vault.read(CONFIG).await?;
        let changed = stored.is_none_or(|s| json!(s.settings) != json!(self.settings));
        for (id, size) in &self.settings.sizes {
            let target = if changed { 0 } else { usize::from(size.warm) };
            let snapshot = {
                let mut pools = self.pool.0.lock().await;
                let guests = pools.entry(id.clone()).or_default();
                guests
                    .iter_mut()
                    .map(|g| {
                        if changed {
                            g.ready = false;
                        }
                        (g.machine.launch, g.machine.host.clone())
                    })
                    .collect::<Vec<_>>()
            };
            for (launch, host) in snapshot {
                let url = format!("http://{}:{}/standby", host, runtime.container_port);
                let ready = !changed
                    && self
                        .probe
                        .get(url)
                        .send()
                        .await
                        .is_ok_and(|r| r.status() == StatusCode::NO_CONTENT);
                let mut pools = self.pool.0.lock().await;
                let guests = pools.entry(id.clone()).or_default();
                // An opener may have claimed this guest while the probe was in flight.
                let Some(i) = guests.iter().position(|g| g.machine.launch == launch) else {
                    continue;
                };
                guests[i].ready = ready;
                if guests.len() > target
                    || (!ready && guests[i].created.elapsed() > Duration::from_secs(240))
                {
                    let guest = guests.swap_remove(i);
                    drop(pools);
                    if self.cloud.delete(&guest.machine.handle).await.is_err() {
                        self.pool
                            .0
                            .lock()
                            .await
                            .entry(id.clone())
                            .or_default()
                            .push(guest);
                    }
                }
            }
            let count = self.pool.0.lock().await.get(id).map_or(0, Vec::len);
            if count < target
                && let Ok(guest) = self.prepare(runtime, id, size).await
            {
                self.pool
                    .0
                    .lock()
                    .await
                    .entry(id.clone())
                    .or_default()
                    .push(guest);
            }
        }
        Ok(changed && self.pool.0.lock().await.values().all(Vec::is_empty))
    }
}

pub(super) fn start(driver: &Arc<Driver>, runtime: &'static IdeRuntime) {
    if driver.settings.sizes.values().all(|s| s.warm == 0) {
        return;
    }
    let weak = Arc::downgrade(driver);
    tokio::spawn(async move {
        loop {
            let Some(driver) = weak.upgrade() else { return };
            if driver.maintain(runtime).await.unwrap_or(false) {
                return;
            }
            drop(driver);
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });
}

#[tokio::test]
async fn only_one_opener_can_claim_a_ready_guest() {
    let pool = Arc::new(Pool::default());
    pool.0.lock().await.insert(
        "standard".into(),
        vec![Guest {
            machine: Machine {
                handle: "guest".into(),
                host: "localhost".into(),
                launch: Uuid::nil(),
                live: true,
            },
            enrollment: Default::default(),
            ready: true,
            created: Instant::now(),
        }],
    );
    let barrier = Arc::new(tokio::sync::Barrier::new(32));
    let mut openers = tokio::task::JoinSet::new();
    for _ in 0..32 {
        let pool = pool.clone();
        let barrier = barrier.clone();
        openers.spawn(async move {
            barrier.wait().await;
            pool.take("standard").await.map(|g| g.machine.handle)
        });
    }
    let mut claimed = Vec::new();
    while let Some(result) = openers.join_next().await {
        claimed.extend(result.unwrap());
    }
    assert_eq!(claimed, ["guest"]);
    assert!(pool.take("standard").await.is_none());
}
