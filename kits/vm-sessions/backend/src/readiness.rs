//! Readiness: what must hold before sessions may run in virtual machines
//! (ADR-0096 amendment 2026-12-29, "Setup from Studio").
//!
//! A check is a [`Probe`] registered with [`Registration`]; the readiness run
//! ([`run`]) takes them in `order`, hands each the settings and the stored
//! credential ([`Context`]), and keeps every answer ([`Check`]) in one
//! [`Report`], saved in the settings document beside what the checks derived.
//! The kit's own checks bracket the others: `cloud` (order 0: the credential
//! signs in, the project is the one the settings name) and `settings`
//! (order 1000: every value a launch needs is resolved). Between them sit the
//! Studio-managed resources -- the guest image synced into Glance, the
//! session security group, the backend → VM and VM → Studio paths -- each
//! filling the value it manages in [`Context::settings`].
//!
//! `vms` and `both` are chosen only while the report has no blocking failure
//! for the settings as they stand ([`guard`]); `vms` also needs it fresh and
//! an explicit confirmation, since containers then no longer start. A check
//! that is not ok but only a warning ([`Check::warning`]: the probe VM did not
//! finish booting in time, a slow cloud rather than a broken one) is shown
//! with its text and never blocks: a session then just takes longer to start.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, ensure};
use async_trait::async_trait;
use reqwest::Client;
use serde_json::Value;

use crate::openstack::{Catalog, sign_in};
use crate::settings::{Provider, SessionRuntime, Settings};

/// One check's answer.
#[toolkit_macros::api_dto(request, response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmReadinessCheck {
    /// Stable: `cloud`, `volume_type`, `image`, `security_group`, `backend_path`,
    /// `gateway_path`, `settings`, ...
    pub id: String,
    pub ok: bool,
    /// What was found, for a person: `connected · project studio`.
    pub detail: String,
    /// What to do when it is not ok, precise enough to act on (a value to
    /// set, a request for the infrastructure team).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// Not ok, but a warning rather than a blocker: the check could not finish
    /// because the cloud was slow (the probe VM still booting from its image),
    /// not because something is broken. A warning never refuses `both` or
    /// `vms` ([`guard`]); sessions may take longer to start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub warning: bool,
}

/// [`VmReadinessCheck`] under the name the checks use.
pub type Check = VmReadinessCheck;

impl Check {
    pub fn pass(id: &str, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ok: true,
            detail: detail.into(),
            fix: None,
            warning: false,
        }
    }
    pub fn fail(id: &str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ok: false,
            detail: detail.into(),
            fix: Some(fix.into()),
            warning: false,
        }
    }
    /// Not ok, and not blocking ([`Self::warning`]).
    pub fn warn(id: &str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            warning: true,
            ..Self::fail(id, detail, fix)
        }
    }
    /// Failed, and refuses `both` and `vms`.
    pub fn blocks(&self) -> bool {
        !self.ok && !self.warning
    }
}

/// Where a running readiness check is, for the screen while it waits (the
/// probe VM's boot takes minutes): the run sets it, the readiness `GET`
/// reads it.
#[derive(Clone, Debug, Default)]
pub struct Progress(std::sync::Arc<std::sync::Mutex<Option<String>>>);

impl Progress {
    pub fn set(&self, phase: impl Into<String>) {
        if let Ok(mut now) = self.0.lock() {
            *now = Some(phase.into());
        }
    }
    pub fn get(&self) -> Option<String> {
        self.0.lock().ok().and_then(|now| now.clone())
    }
    pub fn clear(&self) {
        if let Ok(mut now) = self.0.lock() {
            *now = None;
        }
    }
}

/// The last readiness run.
#[toolkit_macros::api_dto(request, response)]
#[derive(Clone, Debug, PartialEq)]
pub struct VmReadinessReport {
    /// When it ran, seconds since the epoch.
    pub checked_at: u64,
    /// Every check ok (and at least one ran).
    pub ok: bool,
    /// The settings it checked ([`Settings::fingerprint`]): a report for
    /// other settings is outdated.
    pub fingerprint: String,
    pub checks: Vec<VmReadinessCheck>,
    /// A request for the infrastructure team, plain English and without
    /// secrets, when a check found something only they can change (the
    /// network paths' probe writes it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
}

/// [`VmReadinessReport`] under the name the checks use.
pub type Report = VmReadinessReport;

/// What a check is handed.
pub struct Context {
    /// The settings being checked. A check that manages a value (the image
    /// and its checksum, the security group, the backend address, the
    /// gateway URL) sets it here; the run saves what the checks leave.
    pub settings: Settings,
    /// The stored application credential (OpenStack), if any.
    pub credential: Option<(String, String)>,
    /// The client for the provider's APIs: https only outside tests.
    pub http: Client,
    /// The answers of the checks before this one.
    pub done: Vec<Check>,
    /// Further answers of the running check, after the one it returns: a
    /// probe that tests several paths reports each (`gateway_path`,
    /// `egress_<n>`).
    pub more: Vec<Check>,
    /// The request for the infrastructure team ([`Report::request`]).
    pub request: Option<String>,
    /// Where the run is, for the screen ([`Progress`]).
    pub progress: Progress,
    /// Tests point the provider's APIs at a stand-in.
    #[cfg(test)]
    pub(crate) local: Option<String>,
}

impl Context {
    /// A signed-in session on the cloud of the settings, with the stored
    /// credential.
    pub(crate) async fn cloud(&self) -> Result<Catalog<'_>> {
        let Provider::OpenStack {
            auth_url, project, ..
        } = &self.settings.provider
        else {
            anyhow::bail!("expected cloud settings")
        };
        let credential = self
            .credential
            .as_ref()
            .ok_or_else(|| anyhow!("no application credential is stored"))?;
        let catalog = sign_in(&self.http, auth_url, credential).await?;
        ensure!(
            project.is_none_or(|id| id == catalog.project.0),
            "the credential belongs to another project"
        );
        Ok(catalog)
    }
    /// Whether an earlier check with this id passed.
    pub fn passed(&self, id: &str) -> bool {
        self.done.iter().any(|c| c.id == id && c.ok)
    }
    /// The cloud's API client for `settings` with the stored credential, as
    /// the driver builds it (the managed security group, the probe server).
    pub(crate) fn cloud_api(&self, settings: Settings) -> Result<crate::openstack::CloudApi> {
        #[cfg(test)]
        if let Some(url) = &self.local {
            return Ok(crate::openstack::CloudApi::local(settings, url.clone()));
        }
        let credential = self
            .credential
            .clone()
            .ok_or_else(|| anyhow!("no application credential is stored"))?;
        crate::openstack::CloudApi::new(settings, credential)
    }
}

/// A readiness check.
#[async_trait]
pub trait Probe: Send + Sync {
    /// Its [`Check::id`].
    fn id(&self) -> &'static str;
    /// Whether it applies to these settings (a provider's own check).
    fn applies(&self, settings: &Settings) -> bool {
        let _ = settings;
        true
    }
    /// Run it. It may set the values it manages in `ctx.settings`; an error
    /// is the check failing, with the error as its detail.
    async fn run(&self, ctx: &mut Context) -> Check;
}

/// A check in the readiness run, taken in `order`: `cloud` 0, `volume_type`
/// 50 ([`crate::discovery`]), `image` 100
/// ([`crate::image_sync`]), `security_group` 200 and the network paths 500
/// ([`crate::probe`]), `settings` 1000.
pub struct Registration {
    pub order: u16,
    pub probe: &'static dyn Probe,
}

inventory::collect!(Registration);

/// How old a green report may be for `vms` ([`guard`]): 30 minutes.
pub const VMS_ONLY_FRESH_SECS: u64 = 30 * 60;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Run every applicable check in order. The settings come back with what
/// the passed checks derived and the report in `readiness`: a check that
/// fails leaves the settings as it found them, so a run that stops partway
/// keeps only what the checks before it produced.
pub async fn run(
    settings: Settings,
    credential: Option<(String, String)>,
    http: Client,
) -> Settings {
    run_with(&registered(), settings, credential, http).await
}

/// Every registered check, in order.
pub fn registered() -> Vec<&'static Registration> {
    let mut probes: Vec<&Registration> = inventory::iter::<Registration>.into_iter().collect();
    probes.sort_by_key(|r| (r.order, r.probe.id()));
    probes
}

pub(crate) async fn run_with(
    probes: &[&Registration],
    settings: Settings,
    credential: Option<(String, String)>,
    http: Client,
) -> Settings {
    run_reporting(probes, settings, credential, http, Progress::default()).await
}

/// [`run_with`], saying where it is in `progress`.
pub(crate) async fn run_reporting(
    probes: &[&Registration],
    settings: Settings,
    credential: Option<(String, String)>,
    http: Client,
    progress: Progress,
) -> Settings {
    let ctx = Context {
        settings,
        credential,
        http,
        done: vec![],
        more: vec![],
        request: None,
        progress,
        #[cfg(test)]
        local: None,
    };
    run_in(probes, ctx).await
}

async fn run_in(probes: &[&Registration], mut ctx: Context) -> Settings {
    for registration in probes {
        if registration.probe.applies(&ctx.settings) {
            ctx.progress
                .set(format!("checking {}", registration.probe.id()));
            let before = ctx.settings.clone();
            let check = registration.probe.run(&mut ctx).await;
            if !check.ok {
                ctx.settings = before;
            }
            ctx.done.push(check);
            ctx.done.append(&mut ctx.more);
        }
    }
    ctx.progress.clear();
    let mut settings = ctx.settings;
    settings.readiness = Some(Report {
        checked_at: now(),
        ok: !ctx.done.is_empty() && ctx.done.iter().all(|c| c.ok),
        fingerprint: settings.fingerprint(),
        checks: ctx.done,
        request: ctx.request,
    });
    settings
}

/// Why a runtime choice is refused: a fixed code and a sentence.
#[derive(Debug, PartialEq)]
pub struct Refused {
    pub reason: &'static str,
    pub detail: String,
}

/// The checks of a report that refuse `both` and `vms` ([`Check::blocks`]).
pub fn blocking(report: &Report) -> Vec<&Check> {
    report.checks.iter().filter(|c| c.blocks()).collect()
}

/// Whether a report lets `both` and `vms` be chosen: at least one check ran
/// and none of them blocks (warnings are shown, never refuse).
pub fn usable(report: &Report) -> bool {
    !report.checks.is_empty() && blocking(report).is_empty()
}

/// Whether `next.runtime` may be saved, coming from `previous`: `pods`
/// always, an unchanged choice always (an installation keeps running where
/// it ran); `both` while the stored readiness report has no blocking failure
/// for these settings ([`usable`]: a slow-boot warning does not count); `vms`
/// also only with a report at most [`VMS_ONLY_FRESH_SECS`] old and
/// `confirm_vms_only`, since no container starts then.
pub fn guard(
    previous: SessionRuntime,
    next: &Settings,
    confirm_vms_only: bool,
    now: u64,
) -> Result<(), Refused> {
    if next.runtime == SessionRuntime::Pods || next.runtime == previous {
        return Ok(());
    }
    let Some(report) = &next.readiness else {
        return Err(Refused {
            reason: "VM_READINESS_REQUIRED",
            detail: "Run the readiness check first (Check on the Virtual machines screen, or \
                     vm_check): sessions run in virtual machines only once every check is green"
                .into(),
        });
    };
    if !usable(report) {
        let failing: Vec<&str> = blocking(report).iter().map(|c| c.id.as_str()).collect();
        return Err(Refused {
            reason: "VM_READINESS_FAILED",
            detail: format!(
                "The last readiness check is not green (failing: {}); fix those and check again",
                if failing.is_empty() {
                    "no check ran".to_owned()
                } else {
                    failing.join(", ")
                }
            ),
        });
    }
    if report.fingerprint != next.fingerprint() {
        return Err(Refused {
            reason: "VM_READINESS_OUTDATED",
            detail: "The settings changed since the last readiness check; check again".into(),
        });
    }
    if next.runtime == SessionRuntime::Vms {
        if now.saturating_sub(report.checked_at) > VMS_ONLY_FRESH_SECS {
            return Err(Refused {
                reason: "VM_READINESS_STALE",
                detail: format!(
                    "The last green readiness check is older than {} minutes; check again before \
                     choosing Virtual machines only",
                    VMS_ONLY_FRESH_SECS / 60
                ),
            });
        }
        if !confirm_vms_only {
            return Err(Refused {
                reason: "VM_CONFIRMATION_REQUIRED",
                detail: "Virtual machines only: every new session runs in a virtual machine and \
                         containers no longer start. Confirm with confirm_vms_only: true"
                    .into(),
            });
        }
    }
    Ok(())
}

/// `cloud`: the stored credential signs in, to the project the settings
/// name (recorded when none is).
struct CloudCheck;

#[async_trait]
impl Probe for CloudCheck {
    fn id(&self) -> &'static str {
        "cloud"
    }
    fn applies(&self, settings: &Settings) -> bool {
        matches!(settings.provider, Provider::OpenStack { .. })
    }
    async fn run(&self, ctx: &mut Context) -> Check {
        let signed = ctx.cloud().await.map(|c| c.project.clone());
        match signed {
            Ok((id, name)) => {
                if let Provider::OpenStack { project, .. } = &mut ctx.settings.provider {
                    *project = Some(id);
                }
                Check::pass(
                    "cloud",
                    format!(
                        "connected · project {}",
                        if name.is_empty() {
                            id.to_string()
                        } else {
                            name
                        }
                    ),
                )
            }
            Err(e) => Check::fail(
                "cloud",
                format!("{e:#}"),
                "Check the identity URL and the application credential (Cloud, or vm_connect)",
            ),
        }
    }
}

/// `settings`: every value a launch needs is resolved and valid. Last, so
/// it sees what the other checks derived, and so the report is never green
/// with no check run.
struct SettingsCheck;

#[async_trait]
impl Probe for SettingsCheck {
    fn id(&self) -> &'static str {
        "settings"
    }
    async fn run(&self, ctx: &mut Context) -> Check {
        match ctx.settings.launchable() {
            Ok(()) => Check::pass("settings", "every value a launch needs is set"),
            Err(e) => Check::fail(
                "settings",
                format!("{e:#}"),
                "The checks above fill what Studio manages; set the rest under Advanced",
            ),
        }
    }
}

inventory::submit! { Registration { order: 0, probe: &CloudCheck } }
inventory::submit! { Registration { order: 1000, probe: &SettingsCheck } }

/// A report as the readiness route answers it: the stored one, or none.
pub fn stored(settings: Option<&Value>) -> Option<Report> {
    settings
        .and_then(|s| s.get("readiness"))
        .and_then(|r| serde_json::from_value(r.clone()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn green(settings: &Settings, at: u64) -> Settings {
        let mut s = settings.clone();
        s.readiness = Some(Report {
            checked_at: at,
            ok: true,
            fingerprint: settings.fingerprint(),
            checks: vec![Check::pass("settings", "ok")],
            request: None,
        });
        s
    }

    #[test]
    fn pods_and_unchanged_choices_pass_without_a_report() {
        let mut s = crate::fake::settings();
        assert_eq!(guard(SessionRuntime::Vms, &s, false, 0), Ok(()));
        s.runtime = SessionRuntime::Vms;
        assert_eq!(guard(SessionRuntime::Vms, &s, false, 0), Ok(()));
        s.runtime = SessionRuntime::Both;
        assert_eq!(
            guard(SessionRuntime::Pods, &s, false, 0)
                .unwrap_err()
                .reason,
            "VM_READINESS_REQUIRED"
        );
    }

    #[test]
    fn both_needs_a_green_report_for_these_settings() {
        let mut s = crate::fake::settings();
        s.runtime = SessionRuntime::Both;
        let mut checked = green(&s, 100);
        assert_eq!(
            guard(SessionRuntime::Pods, &checked, false, 1_000_000),
            Ok(())
        );
        // The runtime is outside the fingerprint: choosing it does not
        // outdate the report.
        checked.runtime = SessionRuntime::Pods;
        assert_eq!(checked.fingerprint(), s.fingerprint());
        checked.runtime = SessionRuntime::Both;
        checked.workspace_gib += 1;
        assert_eq!(
            guard(SessionRuntime::Pods, &checked, false, 100)
                .unwrap_err()
                .reason,
            "VM_READINESS_OUTDATED"
        );
        let mut red = green(&s, 100);
        let report = red.readiness.as_mut().unwrap();
        report.ok = false;
        report.checks.push(Check::fail("image", "missing", "sync"));
        let refused = guard(SessionRuntime::Pods, &red, false, 100).unwrap_err();
        assert_eq!(refused.reason, "VM_READINESS_FAILED");
        assert!(refused.detail.contains("image"), "{}", refused.detail);
    }

    #[test]
    fn a_slow_boot_warning_does_not_block_both_or_vms() {
        let mut s = crate::fake::settings();
        s.runtime = SessionRuntime::Both;
        let mut warned = green(&s, 100);
        let report = warned.readiness.as_mut().unwrap();
        report.ok = false;
        report.checks.push(Check::warn(
            "backend_path",
            "the probe VM did not finish booting within 13 min (boot volume from a 16 GiB image)",
            "run the check again later",
        ));
        report
            .checks
            .push(Check::warn("gateway_path", "not tested", "later"));
        assert!(usable(warned.readiness.as_ref().unwrap()));
        assert_eq!(guard(SessionRuntime::Pods, &warned, false, 100), Ok(()));
        warned.runtime = SessionRuntime::Vms;
        assert_eq!(guard(SessionRuntime::Pods, &warned, true, 100), Ok(()));
        // A blocking failure beside the warning still refuses, and names only
        // the blocking check.
        let report = warned.readiness.as_mut().unwrap();
        report
            .checks
            .push(Check::fail("security_group", "denied", "grant it"));
        let refused = guard(SessionRuntime::Pods, &warned, true, 100).unwrap_err();
        assert_eq!(refused.reason, "VM_READINESS_FAILED");
        assert!(
            refused.detail.contains("security_group"),
            "{}",
            refused.detail
        );
        assert!(
            !refused.detail.contains("backend_path"),
            "{}",
            refused.detail
        );
        // A warning travels on the wire; a plain check leaves the field out.
        let wire = serde_json::to_value(&warned.readiness.as_ref().unwrap().checks).unwrap();
        assert_eq!(wire[1]["warning"], true);
        assert!(wire[0].get("warning").is_none());
    }

    #[test]
    fn vms_only_needs_a_fresh_report_and_a_confirmation() {
        let mut s = crate::fake::settings();
        s.runtime = SessionRuntime::Vms;
        let checked = green(&s, 1_000);
        assert_eq!(
            guard(SessionRuntime::Both, &checked, false, 1_000)
                .unwrap_err()
                .reason,
            "VM_CONFIRMATION_REQUIRED"
        );
        assert_eq!(guard(SessionRuntime::Both, &checked, true, 1_000), Ok(()));
        assert_eq!(
            guard(
                SessionRuntime::Pods,
                &checked,
                true,
                1_000 + VMS_ONLY_FRESH_SECS + 1
            )
            .unwrap_err()
            .reason,
            "VM_READINESS_STALE"
        );
    }

    struct Fills;
    #[async_trait]
    impl Probe for Fills {
        fn id(&self) -> &'static str {
            "backend_path"
        }
        async fn run(&self, ctx: &mut Context) -> Check {
            ctx.settings.backend_ip = Some("10.0.0.2".parse().unwrap());
            Check::pass("backend_path", "detected")
        }
    }
    struct OpenStackOnly;
    #[async_trait]
    impl Probe for OpenStackOnly {
        fn id(&self) -> &'static str {
            "image"
        }
        fn applies(&self, settings: &Settings) -> bool {
            matches!(settings.provider, Provider::OpenStack { .. })
        }
        async fn run(&self, _: &mut Context) -> Check {
            unreachable!("not for KubeVirt")
        }
    }

    #[tokio::test]
    async fn a_run_keeps_what_the_checks_derived_and_ends_on_the_settings_check() {
        let mut s = crate::fake::settings();
        s.backend_ip = None;
        let http = Client::new();
        // Only the kit's own: the KubeVirt settings miss the backend address.
        let only = run(s.clone(), None, http.clone()).await;
        let report = only.readiness.clone().unwrap();
        assert!(!report.ok);
        assert_eq!(
            report
                .checks
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["settings"]
        );
        assert!(report.checks[0].detail.contains("backend address"));
        // A probe that detects it, before the settings check: green.
        let fills = Registration {
            order: 500,
            probe: &Fills,
        };
        let skipped = Registration {
            order: 100,
            probe: &OpenStackOnly,
        };
        let settings = Registration {
            order: 1000,
            probe: &SettingsCheck,
        };
        let done = run_with(&[&skipped, &fills, &settings], s, None, http).await;
        let report = done.readiness.clone().unwrap();
        assert!(report.ok, "{report:?}");
        assert_eq!(done.backend_ip, Some("10.0.0.2".parse().unwrap()));
        assert_eq!(report.fingerprint, done.fingerprint());
        assert_eq!(
            report
                .checks
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["backend_path", "settings"]
        );
    }

    struct FillsThenFails;
    #[async_trait]
    impl Probe for FillsThenFails {
        fn id(&self) -> &'static str {
            "backend_path"
        }
        async fn run(&self, ctx: &mut Context) -> Check {
            ctx.settings.backend_ip = Some("10.0.0.9".parse().unwrap());
            ctx.more.push(Check::pass("gateway_path", "reached"));
            ctx.request = Some("Please route 3003.".into());
            Check::fail("backend_path", "unreachable", "ask for a route")
        }
    }

    #[tokio::test]
    async fn a_failed_check_keeps_nothing_it_filled_and_reports_its_paths() {
        let mut s = crate::fake::settings();
        s.backend_ip = None;
        let fails = Registration {
            order: 500,
            probe: &FillsThenFails,
        };
        let done = run_with(&[&fails], s, None, Client::new()).await;
        assert_eq!(done.backend_ip, None);
        let report = done.readiness.unwrap();
        assert_eq!(
            report
                .checks
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["backend_path", "gateway_path"]
        );
        assert!(!report.ok);
        assert_eq!(report.request.as_deref(), Some("Please route 3003."));
    }

    #[test]
    fn an_empty_run_is_never_green() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let s = rt.block_on(run_with(&[], crate::fake::settings(), None, Client::new()));
        assert!(!s.readiness.unwrap().ok);
    }
}
