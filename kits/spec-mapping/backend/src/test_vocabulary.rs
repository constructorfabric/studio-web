//! The vocabulary this crate's tests read documents against: the documents
//! gear's built-in capabilities (`documents::model::builtin_capabilities` in
//! the core), copied as the document-capability port hands them over, so the
//! rules are tested on the words a workspace starts with.

use studio_kit_ports::spec_needs::CapabilityWords;

pub(crate) fn vocabulary() -> Vec<CapabilityWords> {
    let entries: [(&str, &str, &[&str], &[&str]); 10] = [
        (
            "domain",
            "Domain",
            &["domain", "model", "entity", "ontology", "knowledge"],
            &[],
        ),
        (
            "tenancy",
            "Tenancy",
            &[
                "tenant",
                "tenancy",
                "account",
                "organization",
                "org",
                "resource group",
            ],
            &["cf.core.tenant_resolver.plugin.v1~"],
        ),
        (
            "auth",
            "Authentication",
            &[
                "auth",
                "authn",
                "identity",
                "idp",
                "oidc",
                "keycloak",
                "login",
                "session",
                "credential",
            ],
            &[
                "cf.core.authn_resolver.plugin.v1~",
                "cf.core.idp.plugin.v1~",
            ],
        ),
        (
            "authz",
            "Authorization",
            &[
                "authz",
                "authorization",
                "permission",
                "rbac",
                "policy",
                "access",
                "role",
            ],
            &[
                "cf.core.authz_resolver.plugin.v1~",
                "authz-resolver/AuthZResolverApi",
            ],
        ),
        (
            "storage",
            "Data & Storage",
            &[
                "storage", "graph", "postgres", "database", "file", "object", "search", "node",
            ],
            &[],
        ),
        (
            "connectors",
            "Connectors",
            &[
                "connector",
                "github",
                "gitlab",
                "bitbucket",
                "integration",
                "source",
            ],
            &[],
        ),
        (
            "facade",
            "Facade",
            &[
                "connector",
                "proxy",
                "gateway",
                "adapter",
                "facade",
                "wrapper",
                "oagw",
                "egress",
            ],
            &[],
        ),
        (
            "billing",
            "Billing",
            &[
                "billing",
                "payment",
                "invoice",
                "metering",
                "subscription",
                "usage",
            ],
            &["cf.core.uc.plugin.v1~", "cf.bss.rate_provider.plugin.v1~"],
        ),
        (
            "compliance",
            "Compliance",
            &[
                "audit",
                "compliance",
                "gdpr",
                "secret",
                "credstore",
                "policy",
            ],
            &["cf.core.credstore.plugin.v1~"],
        ),
        (
            "deploy",
            "Deployment",
            &["deploy", "gitops", "helm", "k8s", "kubernetes", "bootstrap"],
            &[],
        ),
    ];
    entries
        .into_iter()
        .map(|(key, label, terms, contracts)| CapabilityWords {
            key: key.to_owned(),
            label: label.to_owned(),
            terms: terms.iter().map(|t| (*t).to_owned()).collect(),
            contracts: contracts.iter().map(|c| (*c).to_owned()).collect(),
            nonfunctional: key == "deploy",
            hidden: false,
        })
        .collect()
}
