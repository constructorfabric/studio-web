//! Pure functions over catalogue data that another gear applies to nodes it
//! has read. Data the catalogue owns is read through [`super::port`]; a
//! component's readiness and a title's group, which the Reports kit's crate
//! reads too, are the roadmap port's (`studio_kit_ports::roadmap`).

pub(crate) use super::values::resolve;
