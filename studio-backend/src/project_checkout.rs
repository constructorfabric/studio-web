//! A project's one checkout of each source on this server, as the last sync
//! left it: the checkout port (`studio_kit_ports::checkout`) every gear reads
//! a project's code through, moved there when the sync moved into the Project
//! Git kit's crate (#1201). The kit registers the [`ProjectCheckout`] in the
//! `ClientHub`; a reader never names it. Re-exported where the core's gears
//! always named it.

pub use studio_kit_ports::checkout::{ProjectCheckout, SourceCheckout};
