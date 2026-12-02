use serde::Serialize;

use crate::{provider_inventory::PROVIDERS, route_inventory::ROUTE_FAMILIES};

#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct RouteCatalog {
    pub(crate) families: &'static [RouteFamily],
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RouteFamily {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) upstream: &'static str,
    pub(crate) gateway_prefix: &'static str,
    pub(crate) source_prefix: &'static str,
    pub(crate) routes: &'static [&'static str],
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderCatalog {
    pub(crate) providers: &'static [Provider],
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Provider {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) description: &'static str,
    pub(crate) auth_label: &'static str,
    pub(crate) accent: &'static str,
}

pub(crate) const fn route_catalog() -> RouteCatalog {
    RouteCatalog {
        families: &ROUTE_FAMILIES,
    }
}

pub(crate) const fn provider_catalog() -> ProviderCatalog {
    ProviderCatalog {
        providers: &PROVIDERS,
    }
}
