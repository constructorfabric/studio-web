//! What another gear asks studio-environments for directly, through the
//! ports (`studio_kit_ports`), never by naming this crate:
//!
//! - a pipeline's published images become the project's image records
//!   (ADR-0062 §4): studio-artifact-ingest hands them over through
//!   `studio_kit_ports::builds::record_published`, which [`crate::images_sink`]
//!   answers;
//! - `studio_kit_ports::path::ProjectDeployments`: a project's deployments for
//!   its status ([`DeploymentsPort`]);
//! - `studio_kit_ports::path::ProjectDeliveryStages`: a project's stages from
//!   its product to running, for its status's whole path
//!   ([`DeliveryStagesPort`]);
//! - `studio_kit_ports::session::ProjectVendorLines`: a project's protected
//!   code, line by line, for the Studio MCP's safe answers
//!   ([`VendorLinesPort`]).

pub(crate) use super::rest::DeploymentsPort;
pub(crate) use super::service::DeliveryStagesPort;
pub(crate) use super::service::protection_service::VendorLinesPort;
