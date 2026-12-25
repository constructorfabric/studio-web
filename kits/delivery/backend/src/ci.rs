//! A host proves one immutable commit. No workflow gets a Studio credential.
use super::{build::StepLog, connections::catalog};
use anyhow::{Context, Result, ensure};
use studio_kit_ports::{
    ci::{CiHost, Run, WAKE},
    connectors::ConnectionAuth,
    git_space::GitSpaceProvider,
    tasks::TaskContext,
};
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

pub async fn open(
    hub: &std::sync::Arc<ClientHub>,
    ctx: &SecurityContext,
    tenant: Uuid,
    connection: Uuid,
) -> Result<(Box<dyn CiHost>, ConnectionAuth)> {
    let provider = hub
        .get::<dyn GitSpaceProvider>()
        .map_err(|_| anyhow::anyhow!("CI host unavailable"))?;
    let (info, auth) = catalog(hub).open(ctx, tenant, connection).await?;
    ensure!(
        info.provider == provider.provider(),
        "CI is not supported on this source host"
    );
    Ok((provider.ci_host().context("CI host unavailable")?, auth))
}
pub async fn wait(hub: &std::sync::Arc<ClientHub>, ctx: &TaskContext, run: &Run) -> Result<()> {
    let (host, auth) = open(hub, &ctx.security, run.tenant, run.connection).await?;
    ctx.progress(format!("Checking CI run {} for {}", run.id, run.sha))
        .await;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3600);
    loop {
        ensure!(!ctx.cancelled(), "CI watch cancelled");
        ensure!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for CI run {}",
            run.id
        );
        match host.verified(&auth, run).await? {
            Some(true) => return Ok(()),
            Some(false) => anyhow::bail!("CI run {} failed for {}", run.id, run.sha),
            None => {
                tokio::select! {_=ctx.cancel.cancelled()=>anyhow::bail!("CI watch cancelled"),_=WAKE.notified()=>{},_=tokio::time::sleep(std::time::Duration::from_secs(15))=>{}}
            }
        }
    }
}
pub async fn logs(
    hub: &std::sync::Arc<ClientHub>,
    ctx: &SecurityContext,
    run: &Run,
) -> Result<Vec<StepLog>> {
    let (host, auth) = open(hub, ctx, run.tenant, run.connection).await?;
    Ok(host
        .logs(&auth, run)
        .await?
        .into_iter()
        .map(|(job, log)| StepLog {
            step: format!("CI #{} · {}", run.id, job.name),
            state: match job.conclusion.as_deref() {
                Some("success") => "passed",
                Some(_) => "failed",
                None if job.status.as_deref() == Some("in_progress") => "running",
                None => "waiting",
            }
            .to_owned(),
            log,
        })
        .collect())
}

pub fn rootless_allowed(org: Uuid, prefix: &str) -> Result<bool> {
    let Some(file) = studio_kit_ports::ci::robot_file(org) else {
        return Ok(false);
    };
    let cfg: serde_json::Value = serde_json::from_slice(&std::fs::read(file)?)?;
    let base = cfg["prefix"]
        .as_str()
        .context("missing registry namespace")?;
    ensure!(
        base.contains('/')
            && !base.ends_with('/')
            && prefix
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with('/')),
        "registry path outside configured organization namespace"
    );
    Ok(true)
}
fn checked_image<'a>(prefix: &str, sha: &str, app: &str, image: &'a str) -> Result<&'a str> {
    ensure!(
        !app.is_empty()
            && app
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')),
        "invalid application name"
    );
    let digest = image
        .strip_prefix(&format!("{prefix}/{app}:sha-{sha}@"))
        .context("image outside the expected SHA tag")?;
    ensure!(super::images::is_digest(digest), "invalid digest");
    Ok(digest)
}
pub async fn published(
    hub: &std::sync::Arc<ClientHub>,
    ctx: &TaskContext,
    p: &super::build::BuildPayload,
    run: &Run,
    registry: &studio_kit_ports::registry::RegistryAccess,
) -> Result<studio_kit_ports::builds::BuildOutcome> {
    super::service::protection_service::refuse_runner_images(
        hub,
        &ctx.security,
        p.organization_id,
        &p.build_id,
    )
    .await?;
    ensure!(
        registry.holds(&p.prefix)
            && rootless_allowed(p.organization_id, &p.prefix)?
            && run.proposal.runner_prefix.as_ref() == Some(&p.prefix),
        "runner publishing disabled"
    );
    let (host, auth) = open(hub, &ctx.security, run.tenant, run.connection).await?;
    let data = host.manifest(&auth, run).await?;
    let product = &run.proposal.product;
    ensure!(
        data["commit"] == run.sha && data["product"] == *product && data["profile"] == p.profile,
        "manifest does not describe this build"
    );
    let rows = data["images"]
        .as_array()
        .context("manifest images missing")?;
    ensure!((1..=20).contains(&rows.len()), "invalid image count");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let mut images = Vec::new();
    for row in rows {
        let app = row["app"].as_str().context("app missing")?;
        let image = row["image"].as_str().context("image missing")?;
        let digest = checked_image(&p.prefix, &run.sha, app, image)?;
        let path = format!("{}/{app}", super::build::registry_path(&p.prefix));
        let url = registry.url(&format!("/v2/{path}/manifests/sha-{}", run.sha))?;
        let request = || {
            client.head(url.clone()).header("Accept","application/vnd.oci.image.manifest.v1+json, application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.v2+json")
        };
        let mut response = request()
            .basic_auth(registry.username(), Some(registry.password()))
            .send()
            .await?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            let (token, _) = registry.push_token(&client, &[path]).await?;
            response = request().bearer_auth(token).send().await?;
        }
        ensure!(
            response
                .error_for_status()?
                .headers()
                .get("docker-content-digest")
                .and_then(|s| s.to_str().ok())
                == Some(digest),
            "registry digest does not match CI for {app}"
        );
        images.push((app.to_owned(), format!("{}/{app}@{digest}", p.prefix)));
    }
    let chart = format!("oci://{}/charts/{product}", p.prefix);
    let version = format!("0.1.0-sha.{}", run.sha);
    ensure!(
        data["chart"]["reference"] == chart && data["chart"]["version"] == version,
        "unexpected chart"
    );
    Ok(studio_kit_ports::builds::BuildOutcome {
        build_id: p.build_id.clone(),
        r#where: Some("ci".into()),
        status: "passed".into(),
        product: Some(product.clone()),
        profile: Some(p.profile.clone()),
        repository: Some(run.proposal.repo.clone()),
        commit: Some(run.sha.clone()),
        images,
        chart_ref: Some(chart),
        chart_version: Some(version),
        ..Default::default()
    })
}
#[test]
fn ci_image_must_be_scoped_and_pinned() {
    let image = format!("example.org/org/shop/api:sha-abc@sha256:{}", "a".repeat(64));
    assert!(checked_image("example.org/org/shop", "abc", "api", &image).is_ok());
    assert!(checked_image("example.org/org/shop", "def", "api", &image).is_err());
    assert!(checked_image("example.org/other/shop", "abc", "api", &image).is_err());
    assert!(checked_image("example.org/org/shop", "abc", "../api", &image).is_err());
}
