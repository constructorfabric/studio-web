//! The domain-model port (ADR-0070, ADR-0079 §4, #1200): an organization's
//! effective model as a kit reads it, and a kit's own layer of it.
//!
//! ADR-0070 makes an organization's model a stack of layers: the core's, and
//! one per kit that applies there. A kit brings its types, fields, relations,
//! tabs and lifecycles as *its* layer (the `model` of its `kit.json`), never
//! as edits to the core's; an upgrade replaces only that layer, and an
//! uninstall takes it away (a type that still has objects stays dormant,
//! [`ModelType::left_by`]). This port is shaped for that:
//!
//! - [`DomainModel::effective`] reads the model as it stands, every piece
//!   marked with the [`Layer`] it comes from, so a kit can find its own
//!   pieces and the core's without knowing how they are stored;
//! - [`DomainModel::contribute`] hands the core a kit's layer
//!   ([`KitLayer`]) to bring the organization's model in step with. The
//!   core applies only the layer of the version the kit is installed at,
//!   as that version's manifest records it: a kit cannot change what an
//!   organization's administrator installed by contributing something else.
//!   A gear calls it before it writes objects of its kit's types, and a kit
//!   gear beside Studio (ADR-0077) will bring its layer in through it.
//!
//! Nothing here names a store, a model version or the core's document
//! format: where the layers live (today one model per organization with
//! every piece marked by its origin; ADR-0070's separate layers later) is
//! the core's to answer. The core publishes it on the ClientHub
//! (`hub.get::<dyn DomainModel>()`), filled by studio-kits.

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use toolkit_security::SecurityContext;
use uuid::Uuid;

use crate::runtime::Refusal;

/// The `failed_precondition` reason [`DomainModel::contribute`] answers when
/// a layer is not the one the kit is installed at.
pub const KIT_LAYER_MISMATCH: &str = "KIT_LAYER_MISMATCH";

/// The `failed_precondition` violation a write to a dormant type answers
/// (ADR-0070 §4, Amendment 1): the type's kit is not installed any more, its
/// objects are kept read-only. The violation's subject is the kit.
pub const DOMAIN_TYPE_DORMANT: &str = "DOMAIN_TYPE_DORMANT";

/// The `not_found` resource a type answers where its kit is not installed:
/// written `DOMAIN_TYPE_NOT_INSTALLED:<kit>`. What a member reading a dormant
/// type gets, and what anybody gets for a type whose kit never came here.
pub const DOMAIN_TYPE_NOT_INSTALLED: &str = "DOMAIN_TYPE_NOT_INSTALLED";

/// Why a domain type is not in use where the caller acts (ADR-0070 §4,
/// Amendment 1): the one refusal every gear and MCP tool gives for it.
///
/// The rule is [`TypeAbsence::on_write`] and [`TypeAbsence::on_read`]; the
/// core answers it over REST as one canonical error (a failed precondition
/// with [`DOMAIN_TYPE_DORMANT`] naming the kit, or a not-found with the
/// resource `DOMAIN_TYPE_NOT_INSTALLED:<kit>`), and a kit's function hands it
/// back as [`Refusal::TypeAbsent`] to be answered the same. A gear that holds
/// the type keeps writing it: its sync is not the kit's (ADR-0070 §4), so
/// the rule is asked of people's writes, not of a gear's own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TypeAbsence {
    /// The kit that brought the type is gone; its objects stay, read-only.
    Dormant { entity: String, kit: String },
    /// The type comes with a kit that is not installed for the caller.
    NotInstalled { entity: String, kit: String },
}

impl TypeAbsence {
    /// A write to `entity`, left by kit `left_by` when it is dormant: refused
    /// while it is.
    pub fn on_write(entity: &str, left_by: Option<&str>) -> Option<Self> {
        left_by.map(|kit| Self::Dormant {
            entity: entity.to_owned(),
            kit: kit.to_owned(),
        })
    }

    /// A read of `entity`, left by kit `left_by` when it is dormant: an
    /// administrator of the model still reads it, for anybody else it is not
    /// installed.
    pub fn on_read(entity: &str, left_by: Option<&str>, administers: bool) -> Option<Self> {
        match left_by {
            Some(kit) if !administers => Some(Self::NotInstalled {
                entity: entity.to_owned(),
                kit: kit.to_owned(),
            }),
            _ => None,
        }
    }

    /// The code a client branches on: [`DOMAIN_TYPE_DORMANT`] or
    /// [`DOMAIN_TYPE_NOT_INSTALLED`].
    pub fn code(&self) -> &'static str {
        match self {
            Self::Dormant { .. } => DOMAIN_TYPE_DORMANT,
            Self::NotInstalled { .. } => DOMAIN_TYPE_NOT_INSTALLED,
        }
    }

    /// The type, by its id in the model.
    pub fn entity(&self) -> &str {
        match self {
            Self::Dormant { entity, .. } | Self::NotInstalled { entity, .. } => entity,
        }
    }

    /// The kit that brings the type.
    pub fn kit(&self) -> &str {
        match self {
            Self::Dormant { kit, .. } | Self::NotInstalled { kit, .. } => kit,
        }
    }
}

impl std::fmt::Display for TypeAbsence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dormant { entity, kit } => write!(
                f,
                "`{entity}` was left by kit `{kit}`, which is not installed: its objects are kept read-only; install the kit again to change them"
            ),
            Self::NotInstalled { entity, kit } => write!(
                f,
                "`{entity}` comes with kit `{kit}`, which is not installed in this organization"
            ),
        }
    }
}

impl std::error::Error for TypeAbsence {}

/// Where a piece of the effective model comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "layer", rename_all = "snake_case")]
pub enum Layer {
    /// The core layer: Studio's own model, what a gear declares, and what the
    /// organization's people defined. (ADR-0070's later steps may split the
    /// organization's own edits into a layer of their own; a kit reading
    /// this treats all three alike: not its own.)
    Core,
    /// A kit's layer, at the version it was applied at.
    Kit { kit: String, version: String },
}

impl Layer {
    /// The kit whose layer it is; `None` for the core's.
    pub fn kit(&self) -> Option<&str> {
        match self {
            Self::Core => None,
            Self::Kit { kit, .. } => Some(kit),
        }
    }
}

/// A field or a relation of a type in the effective model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelProperty {
    pub name: String,
    /// Its type as the model writes it (`string`, `idea | build`, the target
    /// type's label for a relation).
    #[serde(rename = "type")]
    pub type_name: String,
    pub required: bool,
    /// For a relation: the id of the type it points to.
    pub relation: Option<String>,
    pub layer: Layer,
}

/// A type of the effective model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelType {
    /// The type's id in the model (`project`, `<kit>-<name>` for a kit's own
    /// type).
    pub id: String,
    /// Its label.
    pub name: String,
    /// The type it extends.
    pub extends: Option<String>,
    /// The GTS id it is catalogued under, where the model records one.
    pub gts: Option<String>,
    /// Whether it is abstract (no objects of its own).
    pub is_abstract: bool,
    /// The layer the type itself comes from.
    pub layer: Layer,
    /// The kit that claims it, for a type a gear declares (ADR-0071 §3): it
    /// is in the core layer, and is installed with that kit.
    pub claimed_by: Option<String>,
    /// The kit that left it: a type its kit no longer brings that still has
    /// objects, kept dormant (ADR-0070 §4).
    pub left_by: Option<String>,
    pub properties: Vec<ModelProperty>,
}

impl ModelType {
    /// Whether a person may write this type's objects: the refusal when it
    /// is dormant ([`TypeAbsence::on_write`]).
    pub fn write_refusal(&self) -> Option<TypeAbsence> {
        TypeAbsence::on_write(&self.id, self.left_by.as_deref())
    }

    /// Whether the caller may read this type's objects, administering the
    /// model or not ([`TypeAbsence::on_read`]).
    pub fn read_refusal(&self, administers: bool) -> Option<TypeAbsence> {
        TypeAbsence::on_read(&self.id, self.left_by.as_deref(), administers)
    }

    /// The properties a layer brought to this type.
    pub fn properties_of<'a>(
        &'a self,
        layer: &'a Layer,
    ) -> impl Iterator<Item = &'a ModelProperty> + 'a {
        self.properties.iter().filter(move |p| p.layer == *layer)
    }
}

/// An organization's model as it stands: the core layer and every kit layer
/// applied there, merged.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveModel {
    /// The organization.
    pub organization: Uuid,
    /// The kits whose layers the model carries, with the version each was
    /// applied at (empty for a kit that only claims gear-declared types).
    pub kits: BTreeMap<String, String>,
    /// Every type, in the model's order.
    pub types: Vec<ModelType>,
}

impl EffectiveModel {
    /// The type `id`.
    pub fn get(&self, id: &str) -> Option<&ModelType> {
        self.types.iter().find(|t| t.id == id)
    }

    /// The types kit `kit`'s layer brings (its own types, dormant ones
    /// included).
    pub fn types_of<'a>(&'a self, kit: &'a str) -> impl Iterator<Item = &'a ModelType> + 'a {
        self.types
            .iter()
            .filter(move |t| t.layer.kit() == Some(kit))
    }

    /// The version of kit `kit`'s layer the model carries; `None` when it
    /// carries none.
    pub fn kit_version(&self, kit: &str) -> Option<&str> {
        self.kits.get(kit).map(String::as_str)
    }
}

/// A kit's layer: what it brings to an organization's model, in the format
/// of the `model` of its `kit.json` (`types`, `fields`, `relations`, `tabs`,
/// `lifecycles`; `docs/design/studio-kits.md`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KitLayer {
    /// The kit, by slug.
    pub kit: String,
    /// The kit version the layer is (its manifest's).
    pub version: String,
    /// The layer itself, as `kit.json` writes it.
    pub model: Value,
}

/// What bringing a layer in step changed, in words a person reads (`type x`,
/// `field project.phase`); all empty when the model was in step already.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerChange {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub removed: Vec<String>,
    /// Types the layer no longer brings that still have objects: kept
    /// dormant, left by the kit.
    pub kept: Vec<String>,
}

impl LayerChange {
    /// Whether nothing changed.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.updated.is_empty()
            && self.removed.is_empty()
            && self.kept.is_empty()
    }
}

/// An organization's model as a kit reads it and contributes its layer to.
/// Filled by the core's studio-kits, on the ClientHub.
#[async_trait]
pub trait DomainModel: Send + Sync + 'static {
    /// Organization `org`'s effective model, read as `ctx`, with the layers
    /// of the kits that apply there in place. A caller that does not reach
    /// `org` is refused as REST refuses it ([`Refusal::Answered`]).
    async fn effective(&self, ctx: &SecurityContext, org: Uuid) -> Result<EffectiveModel, Refusal>;

    /// Bring `org`'s model in step with `layer`, kit `layer.kit`'s layer.
    /// Answers what changed (nothing, when it was in step).
    ///
    /// Refused: [`Refusal::KitNotInstalled`] where the kit does not apply to
    /// `org`; [`Refusal::Precondition`] with [`KIT_LAYER_MISMATCH`] when the
    /// layer is not the one the installed version's manifest records;
    /// [`Refusal::Invalid`] for a layer that does not read; a caller that
    /// does not reach `org` as [`Self::effective`].
    async fn contribute(
        &self,
        ctx: &SecurityContext,
        org: Uuid,
        layer: &KitLayer,
    ) -> Result<LayerChange, Refusal>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kit(k: &str) -> Layer {
        Layer::Kit {
            kit: k.into(),
            version: "1".into(),
        }
    }

    fn ty(id: &str, layer: Layer) -> ModelType {
        ModelType {
            id: id.into(),
            name: id.into(),
            extends: None,
            gts: None,
            is_abstract: false,
            layer,
            claimed_by: None,
            left_by: None,
            properties: Vec::new(),
        }
    }

    #[test]
    fn a_kit_finds_its_own_types_and_properties() {
        let mut project = ty("project", Layer::Core);
        project.properties = vec![
            ModelProperty {
                name: "name".into(),
                type_name: "string".into(),
                required: true,
                relation: None,
                layer: Layer::Core,
            },
            ModelProperty {
                name: "phase".into(),
                type_name: "idea | build".into(),
                required: false,
                relation: None,
                layer: kit("lifecycle"),
            },
        ];
        let model = EffectiveModel {
            organization: Uuid::nil(),
            kits: BTreeMap::from([("lifecycle".into(), "1".into())]),
            types: vec![project, ty("lifecycle-phase", kit("lifecycle"))],
        };
        let own: Vec<&str> = model.types_of("lifecycle").map(|t| t.id.as_str()).collect();
        assert_eq!(own, ["lifecycle-phase"]);
        let lifecycle = kit("lifecycle");
        let fields: Vec<&str> = model
            .get("project")
            .unwrap()
            .properties_of(&lifecycle)
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(fields, ["phase"]);
        assert_eq!(model.kit_version("lifecycle"), Some("1"));
        assert_eq!(model.kit_version("other"), None);
        assert_eq!(Layer::Core.kit(), None);
    }

    #[test]
    fn a_dormant_type_refuses_writes_and_members_reads_with_one_code() {
        let mut left = ty("lifecycle-phase", kit("lifecycle"));
        assert_eq!(left.write_refusal(), None);
        assert_eq!(left.read_refusal(false), None);
        left.left_by = Some("lifecycle".into());
        let write = left.write_refusal().unwrap();
        assert_eq!(write.code(), DOMAIN_TYPE_DORMANT);
        assert_eq!(
            (write.entity(), write.kit()),
            ("lifecycle-phase", "lifecycle")
        );
        assert!(write.to_string().contains("install the kit again"));
        // An administrator still reads it; a member is told it is not installed.
        assert_eq!(left.read_refusal(true), None);
        let read = left.read_refusal(false).unwrap();
        assert_eq!(read.code(), DOMAIN_TYPE_NOT_INSTALLED);
        assert_eq!(
            serde_json::to_value(&read).unwrap(),
            serde_json::json!({"state": "not_installed", "entity": "lifecycle-phase", "kit": "lifecycle"})
        );
    }

    #[test]
    fn a_layer_reads_as_its_json() {
        let layer = serde_json::to_value(kit("lifecycle")).unwrap();
        assert_eq!(
            layer,
            serde_json::json!({"layer": "kit", "kit": "lifecycle", "version": "1"})
        );
        assert_eq!(
            serde_json::to_value(Layer::Core).unwrap(),
            serde_json::json!({"layer": "core"})
        );
        assert!(LayerChange::default().is_empty());
    }
}
