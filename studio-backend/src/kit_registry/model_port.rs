//! The domain-model kit port (`studio_kit_ports::model`, ADR-0070, #1200),
//! filled by studio-kits and published on the ClientHub: an organization's
//! effective model as a kit reads it, and a kit's layer brought in step.
//!
//! Today an organization's model is one stored document in which every piece
//! a kit brought carries its marks (`meta.origin = "kit"`, `meta.kit`,
//! `meta.kit_version` on a type; `origin`, `kit`, `kit_version` on a
//! property; [`crate::domain_model::kit_overlay`]). [`effective_model`]
//! reads those marks as the port's layers, so a kit sees the layers
//! ADR-0070 describes and nothing of how they are stored: when the layers
//! are stored apart (wave 5 of #1197), only this file changes.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use super::installed::{KitInstaller, Refusal};
use crate::domain_model::port::{KitModelChange, KitOverlay, validate_kit_overlay};
use crate::org_scope::OrgAccess;
use studio_kit_ports::model as port;
use studio_kit_ports::runtime::Refusal as PortRefusal;

/// The port over the installer and the organization access check.
pub struct PortModel {
    pub installer: Arc<KitInstaller>,
    pub access: OrgAccess,
}

impl PortModel {
    /// The caller acting in `org`, once shown to reach it.
    async fn reach(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> Result<SecurityContext, PortRefusal> {
        crate::org_scope::resolve(self.access.0.as_ref(), ctx, Some(org))
            .await
            .map_err(PortRefusal::Answered)
    }
}

/// The installer's refusal as a kit crate sees it.
fn to_port(r: Refusal) -> PortRefusal {
    match r {
        Refusal::KitNotInstalled(kit) => PortRefusal::KitNotInstalled(kit),
        Refusal::Precondition(subject, detail, kind) => {
            PortRefusal::Precondition(subject, detail, kind)
        }
        Refusal::Invalid(detail) => PortRefusal::Invalid(detail),
        Refusal::Internal(e) => PortRefusal::Internal(e),
        other => PortRefusal::Answered(super::rest::refused(other)),
    }
}

#[async_trait]
impl port::DomainModel for PortModel {
    async fn effective(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
    ) -> Result<port::EffectiveModel, PortRefusal> {
        let at = self.reach(ctx, org).await?;
        let models = self.installer.models().ok_or_else(|| {
            PortRefusal::Internal(anyhow::anyhow!("the domain model is not running"))
        })?;
        // The layers of the kits that apply are in place before they are read.
        self.installer.models_in_step(org).await.map_err(to_port)?;
        let document = models.model_document(&at).await?;
        let kits = models.kit_models(&at).await?;
        Ok(effective_model(org, &document, kits))
    }

    async fn contribute(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        layer: &port::KitLayer,
    ) -> Result<port::LayerChange, PortRefusal> {
        self.reach(ctx, org).await?;
        let overlay: KitOverlay = serde_json::from_value(layer.model.clone()).map_err(|e| {
            PortRefusal::Invalid(format!(
                "the layer of kit `{}` does not read: {e}",
                layer.kit
            ))
        })?;
        validate_kit_overlay(&layer.kit, &overlay)
            .map_err(|e| PortRefusal::Invalid(format!("the layer of kit `{}`: {e}", layer.kit)))?;
        let change = self
            .installer
            .contribute_layer(org, &layer.kit, &layer.version, &overlay)
            .await
            .map_err(to_port)?;
        Ok(layer_change(change))
    }
}

/// What applying a layer changed, as the port says it.
pub fn layer_change(c: KitModelChange) -> port::LayerChange {
    port::LayerChange {
        added: c.added,
        updated: c.updated,
        removed: c.removed,
        kept: c.kept,
    }
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// The layer a piece carrying `marks` comes from: a kit's where its origin
/// is a kit, the core's otherwise.
fn layer_of(marks: &Value) -> port::Layer {
    match (text(marks, "origin").as_deref(), text(marks, "kit")) {
        (Some("kit"), Some(kit)) => port::Layer::Kit {
            kit,
            version: text(marks, "kit_version").unwrap_or_default(),
        },
        _ => port::Layer::Core,
    }
}

/// An organization's model document read as the port's layers: a type a
/// kit brought is in the kit's layer, a property a kit added to any type in
/// the kit's, everything else in the core's; a gear-declared type a kit
/// claims (ADR-0071 §3) stays in the core's, with `claimed_by`.
pub fn effective_model(
    org: Uuid,
    document: &Value,
    kits: BTreeMap<String, String>,
) -> port::EffectiveModel {
    let null = Value::Null;
    let types = document
        .get("entities")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let id = text(e, "id")?;
            let meta = e.get("meta").unwrap_or(&null);
            let layer = layer_of(meta);
            let claimed_by = match (layer.kit(), text(meta, "origin").as_deref()) {
                (None, Some("gear")) => text(meta, "kit"),
                _ => None,
            };
            let properties = e
                .get("properties")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    Some(port::ModelProperty {
                        name: text(p, "name")?,
                        type_name: text(p, "type").unwrap_or_default(),
                        required: p.get("required").and_then(Value::as_bool).unwrap_or(false),
                        relation: text(p, "relation"),
                        layer: layer_of(p),
                    })
                })
                .collect();
            Some(port::ModelType {
                name: text(e, "name").unwrap_or_else(|| id.clone()),
                extends: text(e, "extends"),
                gts: text(meta, "gts"),
                is_abstract: e.get("abstract").and_then(Value::as_bool).unwrap_or(false),
                claimed_by,
                left_by: meta.get("left_by").and_then(|l| text(l, "kit")),
                layer,
                properties,
                id,
            })
        })
        .collect();
    port::EffectiveModel {
        organization: org,
        kits,
        types,
    }
}

#[cfg(test)]
#[path = "model_port_tests.rs"]
mod tests;
