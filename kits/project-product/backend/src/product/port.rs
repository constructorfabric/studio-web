//! What another gear asks studio-product for, through the ClientHub.
//!
//! - [`ProjectProducts`]: a project's records, which the core reads (a
//!   project's status, a build's description).
//! - The contracts another kit reads gears through (`studio_kit_ports::gears`,
//!   ADR-0079 Amendment 4): [`Engine`], the Gearbox engine over the
//!   platform's corpus, which the catalogue asks what each gear's `gear.gdl`
//!   says and checks repositories out with, so the catalogue and the
//!   previews read one corpus; [`ProjectGears`], a project's gear repository
//!   and picks; [`Writes`], a gear declared (ADR-0041 P3), scaffolded
//!   (ADR-0042 §2) or contributed (ADR-0042 §4), with a pull request.
//!
//! All are resolved when used, so a consumer does not depend on the order
//! gears start in.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use toolkit::client_hub::ClientHub;
use toolkit_security::SecurityContext;
use uuid::Uuid;

/// Each gear's `config` in a description, as JSON, by gear or plugin id.
pub use super::description_edit::gear_configs;
use super::gearbox::{CorpusSource, Gearbox};
/// The commits a build takes for each source a description uses (ADR-0060
/// §3): studio-environments resolves them before it queues a build.
pub use super::sources_lock::build_refs;
use studio_kit_ports::catalogue::EngineChange;
use studio_kit_ports::gears::{GearEngine, ProjectGears};

#[async_trait]
pub trait ProjectProducts: Send + Sync + 'static {
    /// The gear repository connected to a project, as recorded:
    /// `{tenant, connection_id, repo, branch}`. `None` when none is connected.
    async fn gear_repo(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Value>>;

    /// The gears the project's product picks, as recorded (crate names or
    /// engine ids). `None` before anything was picked. The registry's
    /// consumer graph reads it (ADR-0041 P4).
    async fn product_gears(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Vec<String>>>;

    /// The project's product record as stored (`gears`, `last_preview`,
    /// `written`, ...); `None` before anything was picked. What a project's
    /// status reads in process. The route laying a repository's own
    /// product.gdl over it is not applied here.
    async fn product_record(
        &self,
        _ctx: &SecurityContext,
        _project_id: &str,
    ) -> anyhow::Result<Option<Value>> {
        Ok(None)
    }

    /// Where the Product step last committed the product's description:
    /// its path in the repository, and the branch, `None` when it went onto
    /// the repository's own. `None` before it was ever written. A build that
    /// names nothing builds this.
    async fn saved_description(
        &self,
        _ctx: &SecurityContext,
        _project_id: &str,
    ) -> anyhow::Result<Option<SavedDescription>> {
        Ok(None)
    }

    /// The latest revision of the project's description, which Studio keeps
    /// (ADR-0053): what a build lays at the product's path before it
    /// generates. `None` before anything was saved, or in a deployment that
    /// keeps none -- the build then reads the file in the checkout.
    async fn latest_description(
        &self,
        _ctx: &SecurityContext,
        _project_id: Uuid,
    ) -> anyhow::Result<Option<DescriptionRevision>> {
        Ok(None)
    }
}

/// [`ProjectProducts::latest_description`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DescriptionRevision {
    pub revision: i64,
    pub text: String,
    /// Where it goes in the repository, when the record says.
    pub path: Option<String>,
    /// The commit of each source the text uses, pinned at save (ADR-0060
    /// §3); `None` for a revision saved before locks were kept.
    pub sources_lock: Option<super::sources_lock::SourcesLock>,
    /// The project sources the text uses, each at its branch now: what a dev
    /// build takes.
    pub planned: Vec<super::sources_lock::LockedSource>,
}

/// [`ProjectProducts::saved_description`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedDescription {
    pub path: String,
    pub branch: Option<String>,
}

/// The `written` of a product record, as a [`SavedDescription`]; for a
/// record with only a Studio revision (ADR-0053), its path and no branch.
/// The path is the recorded one, else the product's own
/// `products/<product_id>/product.gdl` (`description_path`); `None` before
/// anything was written or kept, or for a record that names no product.
pub fn saved_of(record: &Value) -> Option<SavedDescription> {
    let written = record.get("written");
    if written.is_none() && record.get("description").is_none() {
        return None;
    }
    let path = super::service::description_service::description_path(Some(record))?;
    let branch = written
        .and_then(|w| w.get("branch"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some(SavedDescription { path, branch })
}

/// The picks of a product record: its `gears`, trimmed, blanks dropped.
pub fn picks_of(record: &Value) -> Option<Vec<String>> {
    let gears = record.get("gears")?.as_array()?;
    Some(
        gears
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

#[async_trait]
impl ProjectProducts for super::service::ProductService {
    async fn gear_repo(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Value>> {
        let project = Uuid::parse_str(project_id)
            .map_err(|_| anyhow::anyhow!("`{project_id}` is not a project id"))?;
        let reached = self.reach_project(ctx, project).await?;
        Ok(self
            .get_project_repo(&reached, project_id)
            .await?
            .map(|n| n.value))
    }

    async fn product_gears(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Vec<String>>> {
        Ok(self
            .get_project_product(ctx, project_id)
            .await?
            .and_then(|n| picks_of(&n.value)))
    }

    async fn product_record(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Value>> {
        Ok(self
            .get_project_product(ctx, project_id)
            .await?
            .map(|n| n.value))
    }

    async fn saved_description(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<SavedDescription>> {
        Ok(self
            .get_project_product(ctx, project_id)
            .await?
            .and_then(|n| saved_of(&n.value)))
    }

    async fn latest_description(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Option<DescriptionRevision>> {
        if self.descriptions().is_none() {
            return Ok(None);
        }
        // The service's own (inherent) read, which takes over a project's
        // last saved description the first time (ADR-0053 §5).
        let reached = self.reach_project(ctx, project_id).await?;
        let Some(latest) =
            super::service::ProductService::latest_description(self, &reached, project_id).await?
        else {
            return Ok(None);
        };
        let record = self
            .get_project_product(ctx, &project_id.to_string())
            .await?
            .map(|n| n.value);
        let path = super::service::description_service::description_path(record.as_ref());
        let sources = self.project_sources(ctx, &project_id.to_string()).await;
        let planned = super::sources_lock::plan(
            &super::sources_lock::sources(&latest.text),
            path.as_deref().unwrap_or("product.gdl"),
            &sources,
            studio_kit_ports::source_roles::description_home(&sources),
        )
        .into_iter()
        .map(|(l, _)| l)
        .collect();
        Ok(Some(DescriptionRevision {
            revision: latest.revision,
            text: latest.text,
            path,
            sources_lock: latest.sources_lock,
            planned,
        }))
    }
}

#[cfg(test)]
mod saved_tests {
    use super::*;

    #[test]
    fn a_record_says_where_its_description_was_written() {
        let r = serde_json::json!({ "written": {
            "branch": "product/shop-1a2b3c4d", "commit_sha": "abc", "path": "products/shop/product.gdl" } });
        assert_eq!(
            saved_of(&r),
            Some(SavedDescription {
                path: "products/shop/product.gdl".into(),
                branch: Some("product/shop-1a2b3c4d".into()),
            })
        );
        // Without a recorded path it is the product's own, never the root's.
        let onto_base = serde_json::json!({ "product_id": "shop",
            "written": { "branch": null, "commit_sha": "abc" } });
        assert_eq!(
            saved_of(&onto_base),
            Some(SavedDescription {
                path: "products/shop/product.gdl".into(),
                branch: None
            })
        );
        let nameless = serde_json::json!({ "written": { "branch": null, "commit_sha": "abc" } });
        assert_eq!(saved_of(&nameless), None);
        let at_root =
            serde_json::json!({ "product_id": "shop", "written": { "path": "product.gdl" } });
        assert_eq!(
            saved_of(&at_root).map(|s| s.path).as_deref(),
            Some("product.gdl")
        );
        assert_eq!(saved_of(&serde_json::json!({ "gears": [] })), None);
    }
}

/// The Gearbox engine studio-product published at `init`. `None` when
/// `STUDIO_GEARBOX_WORKDIR` is not set, or in an assembly without the gear.
pub fn engine(hub: &ClientHub) -> Option<Arc<Gearbox>> {
    hub.get::<Gearbox>().ok()
}

/// Which corpus a request in `tenant` reads (ADR-0046): its organization's --
/// the platform's gear repositories, then the organization's own, read into
/// the engine when due -- or the platform's when `tenant` is in none. The
/// caller has already shown that `ctx` reaches `tenant`.
pub async fn engine_scope(
    hub: &Arc<ClientHub>,
    ctx: &SecurityContext,
    tenant: Uuid,
) -> super::gearbox::Scope {
    let gearbox = engine(hub)?;
    // The organization, on the core's proof that the caller reaches it.
    let org = studio_kit_ports::reach::reach_organization_of(hub, ctx, tenant)
        .await
        .ok();
    super::gear_roots::scope_for(&gearbox, hub, org.as_ref(), false).await
}

/// `router` with the platform's gear repositories read into the engine on the
/// way into a route that may run it (ADR-0046). A gear whose routes use the
/// engine wraps them with this; without an engine it is `router` unchanged.
pub fn with_gear_roots(router: axum::Router, hub: &Arc<ClientHub>) -> axum::Router {
    let Some(gearbox) = engine(hub) else {
        return router;
    };
    let hub = Arc::clone(hub);
    router.layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let gearbox = Arc::clone(&gearbox);
            let hub = Arc::clone(&hub);
            async move { super::gear_roots::layer(gearbox, hub, request, next).await }
        },
    ))
}

/// studio-product's [`GearEngine`]: the Gearbox engine over the platform's
/// corpus, as another kit reads it (`studio_kit_ports::gears`).
pub struct Engine {
    gearbox: Arc<Gearbox>,
    hub: Arc<ClientHub>,
}

impl Engine {
    pub(super) fn new(gearbox: Arc<Gearbox>, hub: Arc<ClientHub>) -> Self {
        Self { gearbox, hub }
    }
}

#[async_trait]
impl GearEngine for Engine {
    fn workdir(&self) -> std::path::PathBuf {
        self.gearbox.workdir().to_path_buf()
    }

    fn corpus_label(&self) -> String {
        self.gearbox.corpus_label(None)
    }

    async fn catalogue_json(&self) -> anyhow::Result<(Arc<Value>, Option<String>)> {
        self.gearbox.catalogue_json(None).await
    }

    async fn facts(&self) -> anyhow::Result<(String, std::collections::BTreeMap<String, Value>)> {
        self.gearbox.facts(None).await
    }

    async fn complete(&self, gears: &[String]) -> anyhow::Result<Vec<EngineChange>> {
        let done = self
            .gearbox
            .complete(None, gears, &super::gearbox::GearConfig::new())
            .await?;
        Ok(done
            .changes
            .into_iter()
            .map(|c| EngineChange {
                gear: c.gear,
                added: c.added,
                reason: c.reason,
            })
            .collect())
    }

    async fn checkout(&self, source: &CorpusSource) -> anyhow::Result<std::path::PathBuf> {
        self.gearbox.checkout(source).await
    }

    fn checkout_as_is(&self, source: &CorpusSource) -> Option<std::path::PathBuf> {
        self.gearbox.checkout_as_is(source)
    }

    fn with_gear_roots(&self, router: axum::Router) -> axum::Router {
        with_gear_roots(router, &self.hub)
    }
}

/// studio-product's [`ProjectGears`]: a project's records, as another kit
/// reads them (`studio_kit_ports::gears`).
#[async_trait]
impl ProjectGears for super::service::ProductService {
    async fn gear_repo(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Value>> {
        ProjectProducts::gear_repo(self, ctx, project_id).await
    }

    async fn product_gears(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Vec<String>>> {
        ProjectProducts::product_gears(self, ctx, project_id).await
    }
}

// ── Declare it (ADR-0041 P3), Create a gear, Publish ─────────────────────────

/// Existing code to declare a gear, a new gear to scaffold, what a scaffold
/// wrote and why it did not: the ports' types (`studio_kit_ports::gears`), the
/// contract another kit writes a gear through.
pub use studio_kit_ports::gears::{
    DeclarationSpec, GearWrites, NewGear, ScaffoldFailure, ScaffoldOutcome,
};

/// One file a declaration writes, the words of its commit and pull request,
/// and where it landed: the ports' types (`studio_kit_ports::product`), which
/// a kit's crate writes into a project's repository with.
pub use studio_kit_ports::product::{DeclarationFile, DeclarationWritten, PullRequestText};

/// The repository a declaration is written into, through which connection,
/// and the branch its pull request goes back to: the core's type
/// (`studio_kit_ports::project`), which the project repository port answers.
pub use studio_kit_ports::project::RepositoryTarget;

/// How another gear writes into a project's repository, the one its product
/// description goes to: the ports' trait (`studio_kit_ports::product`), which
/// a kit's crate asks for on the ClientHub.
pub use studio_kit_ports::product::ProjectFiles;

/// studio-product's [`ProjectFiles`]: its own project writer.
pub struct Files {
    service: Arc<super::service::ProductService>,
}

impl Files {
    pub(super) fn new(service: Arc<super::service::ProductService>) -> Self {
        Self { service }
    }

    /// The core's proof that the caller another kit passes on reaches the
    /// project's organization: the contract takes a caller, and this is its
    /// boundary.
    async fn reach(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<studio_kit_ports::reach::Reached> {
        let project = Uuid::parse_str(project_id)
            .map_err(|_| anyhow::anyhow!("`{project_id}` is not a project id"))?;
        self.service.reach_project(ctx, project).await
    }
}

#[async_trait]
impl ProjectFiles for Files {
    async fn read(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        path: &str,
    ) -> anyhow::Result<Option<String>> {
        let reached = self.reach(ctx, project_id).await?;
        self.service
            .read_project_file(&reached, project_id, path)
            .await
    }

    async fn write(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        branch: &str,
        files: &[DeclarationFile],
        text: &PullRequestText,
        propose: bool,
    ) -> anyhow::Result<DeclarationWritten> {
        let onto_base = !propose
            && matches!(
                self.service.write_share_mode(ctx, project_id).await,
                Some(studio_kit_ports::sources::ShareMode::Branch)
            );
        let files: Vec<super::scaffold::ScaffoldFile> = files
            .iter()
            .map(|f| super::scaffold::ScaffoldFile {
                path: f.path.clone(),
                content: f.content.clone(),
            })
            .collect();
        let reached = self.reach(ctx, project_id).await?;
        let w = self
            .service
            .write_to_project_repo(
                &reached,
                project_id,
                (!onto_base).then_some(branch),
                &files,
                &text.message,
                (!onto_base).then_some(text.title.as_str()),
            )
            .await?;
        Ok(DeclarationWritten {
            branch: w.branch,
            commit_sha: w.commit_sha,
            pr_url: w.pr_url,
        })
    }

    async fn create_issue(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
        title: &str,
        body: &str,
        assignees: &[String],
    ) -> anyhow::Result<(i64, Option<String>)> {
        let reached = self.reach(ctx, project_id).await?;
        self.service
            .create_project_issue(&reached, project_id, title, body, assignees)
            .await
    }
}

/// studio-product's answer to the kit port a kit's crate reads a project's
/// product through (`studio_kit_ports::product::ProductDescriptions`): the
/// in-process [`ProjectProducts`], with the parsers a kit names no copy of
/// (a gear's `config`, the refs a revision pins) applied here. A thin
/// adapter: the product gear's own store and parsers stay in the core.
pub struct Descriptions(pub Arc<dyn ProjectProducts>);

#[async_trait]
impl studio_kit_ports::product::ProductDescriptions for Descriptions {
    async fn product_record(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<Value>> {
        self.0.product_record(ctx, project_id).await
    }

    async fn saved_description(
        &self,
        ctx: &SecurityContext,
        project_id: &str,
    ) -> anyhow::Result<Option<studio_kit_ports::product::SavedDescription>> {
        Ok(self.0.saved_description(ctx, project_id).await?.map(|s| {
            studio_kit_ports::product::SavedDescription {
                path: s.path,
                branch: s.branch,
            }
        }))
    }

    async fn latest_description(
        &self,
        ctx: &SecurityContext,
        project_id: Uuid,
    ) -> anyhow::Result<Option<studio_kit_ports::product::DescriptionRevision>> {
        Ok(self.0.latest_description(ctx, project_id).await?.map(|d| {
            studio_kit_ports::product::DescriptionRevision {
                dev_refs: build_refs(d.sources_lock.as_ref(), &d.planned, false)
                    .unwrap_or_default(),
                pinned_refs: build_refs(d.sources_lock.as_ref(), &d.planned, true),
                revision: d.revision,
                text: d.text,
                path: d.path,
            }
        }))
    }

    fn gear_configs(&self, text: &str) -> std::collections::BTreeMap<String, Value> {
        gear_configs(text)
    }

    fn engine_pin(&self) -> (String, Option<String>) {
        super::gearbox::engine_pin()
    }
}

/// studio-product's [`GearWrites`]: the skeleton's manifest and the engine's
/// `gear.gdl` for a declaration, the skeleton a project's scaffold writes for
/// a new gear, and the scaffold's writer for all of them, acting as the
/// proof's [`studio_kit_ports::reach::Reached::acting`].
pub struct Writes {
    service: Arc<super::service::ProductService>,
    hub: Arc<ClientHub>,
}

impl Writes {
    pub(super) fn new(service: Arc<super::service::ProductService>, hub: Arc<ClientHub>) -> Self {
        Self { service, hub }
    }
}

/// The ports' files as the scaffold's writer takes them.
fn scaffold_files(files: &[DeclarationFile]) -> Vec<super::scaffold::ScaffoldFile> {
    files
        .iter()
        .map(|f| super::scaffold::ScaffoldFile {
            path: f.path.clone(),
            content: f.content.clone(),
        })
        .collect()
}

#[async_trait]
impl GearWrites for Writes {
    async fn declaration_files(
        &self,
        spec: &DeclarationSpec,
    ) -> anyhow::Result<Vec<DeclarationFile>> {
        let slug = super::skeleton::gear_slug(&spec.name);
        // The engine's own description, so the gear is composable from its
        // first commit; without an engine, or when it refuses, the manifest
        // alone declares it.
        let gdl = match engine(&self.hub) {
            Some(gearbox) => match gearbox
                .scaffold_gdl(super::gearbox::GearScaffold {
                    crate_name: slug.clone(),
                    name: super::skeleton::title_case(&slug),
                    kind: super::gearbox::GearKind::Service,
                    plugin: None,
                })
                .await
            {
                Ok(gdl) => Some(gdl),
                Err(e) => {
                    tracing::warn!(error = %format!("{e:#}"), gear = %slug, "gearbox: no gear.gdl for the declaration");
                    None
                }
            },
            None => None,
        };
        Ok(super::skeleton::declaration(
            &spec.dir,
            &slug,
            &spec.description,
            spec.category.as_deref(),
            &spec.capabilities,
            spec.plugin,
            gdl,
        )
        .into_iter()
        .map(|f| DeclarationFile {
            path: f.path,
            content: f.content,
        })
        .collect())
    }

    async fn open_declaration(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        target: &RepositoryTarget,
        branch: &str,
        files: &[DeclarationFile],
        text: &PullRequestText,
    ) -> anyhow::Result<DeclarationWritten> {
        self.contribute(reached, target, branch, files, text).await
    }

    async fn scaffold_into(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        target: &RepositoryTarget,
        gear: &NewGear,
    ) -> Result<ScaffoldOutcome, ScaffoldFailure> {
        let gearbox = engine(&self.hub);
        // The corpus of the organization `reached.tenant()` is in, which may
        // be a project.
        let scope = engine_scope(&self.hub, reached.acting(), reached.tenant()).await;
        let files = super::new_gear::files(gearbox.as_deref(), scope, &target.repo, gear).await?;
        let listed: Vec<DeclarationFile> = files
            .iter()
            .map(|f| DeclarationFile {
                path: f.path.clone(),
                content: f.content.clone(),
            })
            .collect();
        let slug = super::skeleton::gear_slug(&gear.slug);
        if gear.dry_run {
            return Ok(ScaffoldOutcome {
                branch: format!("scaffold/{slug}"),
                commit_sha: String::new(),
                pr_url: None,
                files: listed,
            });
        }
        let w = self
            .service
            .scaffold_into_target(reached, target, &slug, &files, gear.open_pr)
            .await?;
        Ok(ScaffoldOutcome {
            branch: w.branch,
            commit_sha: w.commit_sha,
            pr_url: w.pr_url,
            files: listed,
        })
    }

    async fn contribute(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        target: &RepositoryTarget,
        branch: &str,
        files: &[DeclarationFile],
        text: &PullRequestText,
    ) -> anyhow::Result<DeclarationWritten> {
        let w = self
            .service
            .write_to_repository(reached, target, branch, &scaffold_files(files), text)
            .await?;
        Ok(DeclarationWritten {
            branch: w.branch,
            commit_sha: w.commit_sha,
            pr_url: w.pr_url,
        })
    }

    async fn contribute_changes(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        target: &RepositoryTarget,
        branch: &str,
        files: &[DeclarationFile],
        deleted: &[String],
        text: &PullRequestText,
    ) -> anyhow::Result<DeclarationWritten> {
        let w = self
            .service
            .write_changes_to_repository(
                reached,
                target,
                branch,
                &scaffold_files(files),
                deleted,
                text,
            )
            .await?;
        Ok(DeclarationWritten {
            branch: w.branch,
            commit_sha: w.commit_sha,
            pr_url: w.pr_url,
        })
    }

    async fn tag(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        target: &RepositoryTarget,
        tag: &str,
    ) -> anyhow::Result<String> {
        self.service.tag_repository(reached, target, tag).await
    }
}

/// A repository a project's creation made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MadeRepository {
    /// `owner/name`.
    pub full_name: String,
    pub default_branch: String,
    pub clone_url: String,
}

/// What a project's creation asks of studio-product, as one run of
/// studio-organizations (`organizations.project_create`): the repository its
/// gears go to, made or attached. The caller's right to the connection was
/// checked when the run was asked for; `reached` is the core's proof of the
/// organization the project is created in, acting there as the run
/// (`studio_kit_ports::creation`).
#[async_trait]
pub trait ProjectRepositories: Send + Sync {
    /// Create a repository through `connection_id` (the organization's own)
    /// and record it as the project's gear repository and one of its
    /// sources.
    #[allow(clippy::too_many_arguments)]
    async fn create(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        project_id: Uuid,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<MadeRepository>;

    /// Record an existing repository as the project's gear repository,
    /// adding it to the project's sources when it is not one.
    async fn attach(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        project_id: Uuid,
        target: &RepositoryTarget,
    ) -> anyhow::Result<()>;

    /// The repository the project's gears go to, when one is recorded.
    async fn gear_repository(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        project_id: Uuid,
    ) -> anyhow::Result<Option<RepositoryTarget>>;
}

/// studio-product's [`ProjectRepositories`].
pub struct Repositories {
    service: Arc<super::service::ProductService>,
}

impl Repositories {
    pub(super) fn new(service: Arc<super::service::ProductService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl ProjectRepositories for Repositories {
    async fn create(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        project_id: Uuid,
        tenant: Uuid,
        connection_id: Option<Uuid>,
        owner: Option<&str>,
        is_org: bool,
        name: &str,
        private: bool,
    ) -> anyhow::Result<MadeRepository> {
        let made = self
            .service
            .create_project_repo(
                reached,
                &project_id.to_string(),
                tenant,
                connection_id,
                owner,
                is_org,
                name,
                private,
            )
            .await?;
        Ok(MadeRepository {
            full_name: made.full_name,
            default_branch: made.default_branch,
            clone_url: made.html_url,
        })
    }

    async fn attach(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        project_id: Uuid,
        target: &RepositoryTarget,
    ) -> anyhow::Result<()> {
        self.service.ensure_owned(reached, target).await?;
        self.service
            .set_project_repo(
                reached,
                &project_id.to_string(),
                serde_json::json!({
                    "tenant": target.tenant,
                    "connection_id": target.connection_id,
                    "repo": target.repo,
                    "branch": target.base_branch,
                }),
            )
            .await
            .map(|_| ())
    }

    async fn gear_repository(
        &self,
        reached: &studio_kit_ports::reach::Reached,
        project_id: Uuid,
    ) -> anyhow::Result<Option<RepositoryTarget>> {
        let Some(node) = self
            .service
            .get_project_repo(reached, &project_id.to_string())
            .await?
        else {
            return Ok(None);
        };
        let v = &node.value;
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        let Some(repo) = text("repo").filter(|r| !r.is_empty()) else {
            return Ok(None);
        };
        Ok(Some(RepositoryTarget {
            tenant: text("tenant")
                .and_then(|t| Uuid::parse_str(&t).ok())
                .unwrap_or(project_id),
            connection_id: text("connection_id").and_then(|c| Uuid::parse_str(&c).ok()),
            repo,
            base_branch: text("branch").unwrap_or_else(|| "main".to_string()),
        }))
    }
}

/// What the Specs kit's spec pipeline asks for at its last step: a proposal
/// of which gears build the product, here a gear match of the project's
/// specifications. A contract between kits (`studio_kit_ports::product`),
/// answered by this gear.
pub use studio_kit_ports::product::{ProductProposals, ProposalStarted};

/// [`ProductProposals`] over the shipped strategy's gear matches.
pub struct Proposals {
    service: Arc<super::service::ProductService>,
    matches: Arc<super::gear_match::GearMatches>,
}

impl Proposals {
    pub fn new(
        service: Arc<super::service::ProductService>,
        matches: Arc<super::gear_match::GearMatches>,
    ) -> Self {
        Self { service, matches }
    }
}

#[async_trait]
impl ProductProposals for Proposals {
    async fn propose(
        &self,
        organization: &studio_kit_ports::reach::Reached,
        project: Uuid,
        key: &str,
    ) -> Result<ProposalStarted, String> {
        use super::gear_match::services::SHIPPED_STRATEGY;
        let (ctx, org) = (organization.acting(), organization.tenant());
        // The product id the match is told, as a person's match is.
        let product_id = self
            .service
            .get_project_product(ctx, &project.to_string())
            .await
            .ok()
            .flatten()
            .and_then(|n| {
                n.value
                    .get("product_id")
                    .and_then(Value::as_str)
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| format!("project-{}", &project.simple().to_string()[..8]));
        let request = super::gear_match::StartRequest {
            idempotency_key: Some(key.to_owned()),
            ..super::gear_match::StartRequest::default()
        };
        self.matches
            .start(ctx, org, project, &product_id, SHIPPED_STRATEGY, request)
            .await
            .map(|m| ProposalStarted {
                match_id: m.id,
                state: m.state,
            })
            .map_err(|e| e.to_string())
    }
}
