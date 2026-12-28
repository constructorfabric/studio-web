//! `GET /studio-kits/v1/kit-gears`: whether this backend hosts kit gears
//! (the `kit-gears` host profile, studio-kits §3.23 step 2) and the kit gears
//! its directory holds, each with the state the directory keeps for it. Read
//! by platform administrators; `kit_gears` is the same read for an agent.

use std::sync::Arc;

use axum::{Extension, Router};
use toolkit::api::canonical_prelude::*;
use toolkit::api::{OpenApiRegistry, OperationBuilder};
use toolkit::client_hub::ClientHub;
use toolkit::directory::InstanceState;
use toolkit::{DirectoryClient, ServiceInstanceInfo};
use toolkit_security::SecurityContext;

use super::function_gears::FunctionGears;
use super::installed::KitInstaller;
use crate::kit_gears_host::{self, Host};

/// A kit gear's id starts so (`kit-<slug>` or `kit-<slug>-<name>`, ADR-0077
/// Amendment 2); Studio's own gears are in the directory too.
const KIT_GEAR_PREFIX: &str = "kit-";

/// One instance of a kit gear, as the directory holds it.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitGearInstanceDto {
    /// The gear id it registered under.
    pub gear: String,
    pub instance_id: String,
    /// The version it registered with, when it gave one.
    pub version: Option<String>,
    /// The directory's state of the instance: `registered` (not serving
    /// yet), `ready`, `healthy`, `quarantined` (missed its lease), `draining`
    /// or `unknown`. Only `ready` and `healthy` serve.
    pub reported_state: String,
    /// Whether the gateway can route to it: it registered a REST endpoint and
    /// an OpenAPI document.
    pub routable: bool,
}

/// A linked kit whose routes this deployment has its gear answer (ADR-0077
/// Amendment 6): studio-kits forwards them to the gear through the gateway.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitFunctionGearDto {
    pub kit: String,
    /// The gear that answers it; its instances are among `instances`.
    pub gear: String,
}

/// The kit-gears host of this backend and the kit gears it holds.
#[derive(Debug)]
#[toolkit_macros::api_dto(response)]
pub struct KitGearsHostDto {
    /// `on`: the directory takes kit gears over TCP with `kube`
    /// platform-plane auth enforced (the `kit-gears` host profile). `off`: it
    /// listens on no network address, and no kit gear can join.
    pub host: String,
    /// The namespaces a kit gear may register from (service-discovery's
    /// `platform_namespaces`). Empty when `off`.
    pub platform_namespaces: Vec<String>,
    /// Whether the gateway proxies the kit gears' routes (`gateway_proxy`).
    pub gateway_proxy: bool,
    /// Every instance of a kit gear (`kit-…`) the directory holds, by gear
    /// then instance. Empty when `off`.
    pub instances: Vec<KitGearInstanceDto>,
    pub total: u32,
    /// The linked kits whose routes a gear answers in this deployment
    /// (`STUDIO_KIT_FUNCTION_GEARS`), by kit. Empty: every linked kit's
    /// function answers in process, the default.
    pub function_gears: Vec<KitFunctionGearDto>,
}

fn state_name(state: InstanceState) -> &'static str {
    match state {
        InstanceState::Registered => "registered",
        InstanceState::Ready => "ready",
        InstanceState::Healthy => "healthy",
        InstanceState::Quarantined => "quarantined",
        InstanceState::Draining => "draining",
        InstanceState::Unknown => "unknown",
    }
}

/// The answer for `host`, from the directory's `instances`.
fn host_dto(
    host: &Host,
    instances: Vec<ServiceInstanceInfo>,
    function_gears: &FunctionGears,
) -> KitGearsHostDto {
    let function_gears: Vec<KitFunctionGearDto> = function_gears
        .pairs()
        .map(|(kit, gear)| KitFunctionGearDto {
            kit: kit.to_owned(),
            gear: gear.to_owned(),
        })
        .collect();
    let Host::On {
        platform_namespaces,
        gateway_proxy,
        ..
    } = host
    else {
        return KitGearsHostDto {
            host: "off".to_owned(),
            platform_namespaces: Vec::new(),
            gateway_proxy: false,
            instances: Vec::new(),
            total: 0,
            function_gears,
        };
    };
    let mut instances: Vec<KitGearInstanceDto> = instances
        .into_iter()
        .filter(|i| i.gear.starts_with(KIT_GEAR_PREFIX))
        .map(|i| KitGearInstanceDto {
            routable: i.rest_endpoint.is_some() && i.openapi_spec_hash.is_some(),
            reported_state: state_name(i.state).to_owned(),
            gear: i.gear,
            instance_id: i.instance_id,
            version: i.version,
        })
        .collect();
    instances.sort_by(|a, b| (&a.gear, &a.instance_id).cmp(&(&b.gear, &b.instance_id)));
    KitGearsHostDto {
        host: "on".to_owned(),
        platform_namespaces: platform_namespaces.clone(),
        gateway_proxy: *gateway_proxy,
        total: u32::try_from(instances.len()).unwrap_or(u32::MAX),
        instances,
        function_gears,
    }
}

/// What the route needs: who may read it, and where the directory is.
#[derive(Clone)]
struct KitGearsRoute {
    installer: Arc<KitInstaller>,
    hub: Arc<ClientHub>,
    function_gears: FunctionGears,
}

async fn get_kit_gears(
    Extension(ctx): Extension<SecurityContext>,
    Extension(route): Extension<KitGearsRoute>,
) -> ApiResult<JsonBody<KitGearsHostDto>> {
    route
        .installer
        .require_platform_admin(&ctx)
        .await
        .map_err(super::rest::refused)?;
    let host = kit_gears_host::host();
    let instances = match host {
        Host::Off => Vec::new(),
        Host::On { .. } => {
            let directory = route.hub.get::<dyn DirectoryClient>().map_err(|e| {
                CanonicalError::internal(format!("the directory is not available: {e}")).create()
            })?;
            directory.list_all_instances().await.map_err(|e| {
                CanonicalError::internal(format!("the directory does not answer: {e}")).create()
            })?
        }
    };
    Ok(Json(host_dto(&host, instances, &route.function_gears)))
}

pub(super) fn register_kit_gears_route(
    router: Router,
    openapi: &dyn OpenApiRegistry,
    installer: Arc<KitInstaller>,
    hub: Arc<ClientHub>,
    function_gears: FunctionGears,
) -> Router {
    let route = OperationBuilder::get("/studio-kits/v1/kit-gears")
        .operation_id("studio_kits.get_kit_gears")
        .summary("Whether this Studio hosts kit gears, and the kit gears its directory holds")
        .description(
            "Platform administrators only (403 `PLATFORM_ADMIN_REQUIRED`). `host` is `on` when \
             the backend runs the `kit-gears` host profile: its directory takes kit gears over \
             TCP with `kube` platform-plane auth enforced, from the `platform_namespaces` \
             listed, and `gateway_proxy` says whether their routes are proxied. `off`: the \
             directory listens on no network address and no kit gear can join. `instances` \
             are the kit gears (`kit-…`) the directory holds, each with its `reported_state` \
             (`registered`, `ready`, `healthy`, `quarantined`, `draining`, `unknown`) and \
             whether it is `routable`. `function_gears` are the linked kits whose routes this \
             deployment has a gear answer, forwarded to it through the gateway; empty, every \
             linked kit's function answers in process.",
        )
        .tag("StudioKits")
        .authenticated()
        .require_license_features::<super::rest::License>([])
        .handler(get_kit_gears)
        .json_response_with_schema::<KitGearsHostDto>(
            openapi,
            StatusCode::OK,
            "The host and its kit gears",
        )
        .error_401(openapi)
        .error_403(openapi)
        .error_500(openapi)
        .register(Router::new(), openapi)
        .layer(Extension(KitGearsRoute {
            installer,
            hub,
            function_gears,
        }));
    router.merge(route)
}

#[cfg(test)]
mod tests {
    use super::*;
    use toolkit::ServiceEndpoint;

    fn instance(gear: &str, id: &str, state: InstanceState) -> ServiceInstanceInfo {
        ServiceInstanceInfo::new(gear, id).with_state(state)
    }

    #[test]
    fn off_answers_no_gears() {
        let dto = host_dto(
            &Host::Off,
            vec![instance("kit-a", "1", InstanceState::Healthy)],
            &FunctionGears::default(),
        );
        assert_eq!(dto.host, "off");
        assert!(dto.instances.is_empty() && dto.platform_namespaces.is_empty());
        assert_eq!(dto.total, 0);
        assert!(dto.function_gears.is_empty());
    }

    #[test]
    fn on_answers_the_kit_gears_with_their_state() {
        let host = Host::On {
            listen: "0.0.0.0:50051".parse().unwrap(),
            platform_namespaces: vec!["studio".into(), "studio-kits".into()],
            gateway_proxy: true,
        };
        let routable = instance("kit-b", "2", InstanceState::Ready)
            .with_version(Some("0.1.0".into()))
            .with_rest_endpoint(Some(ServiceEndpoint::new("http://10.0.0.7:8080")))
            .with_openapi_spec_hash(Some("abc".into()));
        let dto = host_dto(
            &host,
            vec![
                routable,
                // Studio's own gears are in the directory as well.
                instance("studio-kits", "0", InstanceState::Healthy),
                instance("kit-a", "9", InstanceState::Quarantined),
                instance("kit-a", "1", InstanceState::Registered),
            ],
            &FunctionGears::new(
                [("fx-phases".to_owned(), "kit-fx-phases".to_owned())].into(),
                super::super::function_gears::DEFAULT_GATEWAY_URL,
            ),
        );
        assert_eq!(dto.host, "on");
        assert_eq!(dto.platform_namespaces, ["studio", "studio-kits"]);
        assert!(dto.gateway_proxy);
        let seen: Vec<(&str, &str, &str, bool)> = dto
            .instances
            .iter()
            .map(|i| {
                (
                    i.gear.as_str(),
                    i.instance_id.as_str(),
                    i.reported_state.as_str(),
                    i.routable,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("kit-a", "1", "registered", false),
                ("kit-a", "9", "quarantined", false),
                ("kit-b", "2", "ready", true),
            ]
        );
        assert_eq!(dto.instances[2].version.as_deref(), Some("0.1.0"));
        assert_eq!(dto.total, 3);
        let routed: Vec<(&str, &str)> = dto
            .function_gears
            .iter()
            .map(|f| (f.kit.as_str(), f.gear.as_str()))
            .collect();
        assert_eq!(routed, [("fx-phases", "kit-fx-phases")]);
    }
}
