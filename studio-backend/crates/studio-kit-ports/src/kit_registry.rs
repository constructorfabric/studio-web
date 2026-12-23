//! What the core's kit registry (studio-kits) tells a kit's gear about the
//! kits and the gears (ADR-0079 Amendment 4): a kit's passport read from its
//! `kit.gdl` (ADR-0061), what the built-in kits claim of a gear, and the MCP
//! tools each gear serves. The components catalogue reads them for what it
//! shows of a kit found in a repository and of a gear's page.
//!
//! The core answers once, with
//! `inventory::submit! { KitRegistryCore { .. } }`, as it answers
//! [`crate::catalog_graph::store`]. In a build that links no core a passport
//! is not read, and no gear has claims or tools.

use crate::mcp::Tool;

/// The file that marks a kit: its passport.
pub const PASSPORT_FILE: &str = "kit.gdl";

/// What a `kit.gdl` declares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KitPassport {
    /// Its slug: what a project installs it by.
    pub name: String,
    /// What a person calls it.
    pub title: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub publisher: Option<String>,
    /// `public` or `private`.
    pub visibility: Option<String>,
    /// The installer's manifest, relative to the passport's directory.
    pub manifest: Option<String>,
    /// The kinds of artifact it brings templates and rules for.
    pub kinds: Vec<String>,
    /// Its documents, relative to the passport's directory.
    pub docs: Vec<String>,
    /// The levels it may be installed on (GDL 1.7): `platform`,
    /// `organization`, `workspace`, `project`.
    pub levels: Vec<String>,
    /// Its built micro-frontend bundles (GDL 1.7), relative to the passport's
    /// directory.
    pub mfe: Vec<String>,
}

/// What one built-in kit claims of one gear: the kit, and the gear's types,
/// MCP tools and write routes it stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GearClaims {
    /// The kit's slug.
    pub kit: String,
    /// The kit's name, as the library shows it.
    pub kit_name: String,
    pub types: Vec<String>,
    pub mcp_tools: Vec<String>,
    pub routes: Vec<String>,
}

/// The core's answers, submitted once, by the core.
pub struct KitRegistryCore {
    /// A `kit.gdl` read without evaluating it; `Err` says why it is not one.
    pub read_passport: fn(&str) -> Result<KitPassport, String>,
    /// Every built-in kit's claims on a gear (case-blind).
    pub gear_claims: fn(&str) -> Vec<GearClaims>,
    /// Every MCP tool of a running kit, with the gear that serves it.
    pub tools_by_gear: fn() -> Vec<(&'static str, Tool)>,
}

inventory::collect!(KitRegistryCore);

fn core() -> Option<&'static KitRegistryCore> {
    inventory::iter::<KitRegistryCore>.into_iter().next()
}

/// Read a kit's passport, `src` being its `kit.gdl`. `Err` says why it is
/// not one this reads, or that no core is linked to read it.
pub fn read_passport(src: &str) -> Result<KitPassport, String> {
    match core() {
        Some(core) => (core.read_passport)(src),
        None => Err(format!(
            "{PASSPORT_FILE} is not read in a build without Studio's kit registry"
        )),
    }
}

/// Every built-in kit's claims on `gear` (case-blind), in the catalogue's
/// order: what a component's page lists as the kits that stand for it. None
/// with no core linked.
pub fn gear_claims(gear: &str) -> Vec<GearClaims> {
    core()
        .map(|core| (core.gear_claims)(gear))
        .unwrap_or_default()
}

/// Every MCP tool the running kits' gears serve, each with its gear, in
/// studio-mcp's order. None with no core linked.
pub fn tools_by_gear() -> Vec<(&'static str, Tool)> {
    core()
        .map(|core| (core.tools_by_gear)())
        .unwrap_or_default()
}
