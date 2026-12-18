//! The URL guard every driver checks a configured address with: the ports'
//! (`studio_kit_ports::url_guard`), moved there so a kit's crate reaches a
//! registry through the same guard (#1201), named here as before.

pub(crate) use studio_kit_ports::url_guard::{HostRule, allow_private_hosts, check_url};
