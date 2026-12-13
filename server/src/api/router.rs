//! Builds the top-level server router.

use crate::{
    cursor::{
        services::{app_update::AppUpdateService, provider_quotas::ProviderQuotaService},
        transport::TransportRegistry,
    },
    model::OfficialPricingCatalog,
    network::NetworkClients,
    Result,
};

pub fn router(registry: TransportRegistry, clients: NetworkClients) -> Result<axum::Router> {
    super::cursor::router(registry, clients)
}

pub fn router_with_version(
    registry: TransportRegistry,
    clients: NetworkClients,
    app_version: String,
) -> Result<axum::Router> {
    super::cursor::router_with_version(registry, clients, app_version)
}

pub fn router_with_services(
    registry: TransportRegistry,
    clients: NetworkClients,
    app_version: String,
    updater: AppUpdateService,
    quotas: ProviderQuotaService,
    pricing_catalog: OfficialPricingCatalog,
) -> Result<axum::Router> {
    super::cursor::router_with_services(
        registry,
        clients,
        app_version,
        updater,
        quotas,
        pricing_catalog,
    )
}
