//! The one resolver of references (ADR-0047 §3): the ports'
//! (`studio_kit_ports::references`), moved there when the sync moved into the
//! Project Git kit's crate (#1201), re-exported where the drivers name it.

pub use studio_kit_ports::references::*;
