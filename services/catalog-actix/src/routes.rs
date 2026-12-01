use actix_web::{Responder, web};
use serde::Serialize;

use crate::catalog;

pub fn configure(config: &mut web::ServiceConfig) {
    config
        .route("/health", web::get().to(health))
        .route("/api/catalog", web::get().to(route_catalog))
        .route("/api/catalog/routes", web::get().to(route_catalog))
        .route("/api/catalog/providers", web::get().to(provider_catalog));
}

#[derive(Debug, Clone, Copy, Serialize)]
struct Health {
    ok: bool,
    service: &'static str,
}

async fn health() -> impl Responder {
    web::Json(Health {
        ok: true,
        service: "nullrouter-catalog",
    })
}

async fn route_catalog() -> impl Responder {
    web::Json(catalog::route_catalog())
}

async fn provider_catalog() -> impl Responder {
    web::Json(catalog::provider_catalog())
}
