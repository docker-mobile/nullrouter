//! Maps actix's plain-text over-limit 413 onto the crate's OpenAI error envelope with CORS.

use actix_web::{
    body::MessageBody,
    dev::{Service, ServiceRequest, ServiceResponse, Transform},
    http::StatusCode,
};
use futures_util::future::LocalBoxFuture;
use nullrouter_execute::build_error_body;
use std::task::{Context, Poll};

use crate::responses;

/// The message the over-limit envelope carries.
const PAYLOAD_LIMIT_MESSAGE: &str = "Request body too large";

/// Wraps every response so the one limit the service itself enforces keeps the crate's contracts.
///
/// A `web::Bytes` extractor over the payload limit raises 413 before any handler runs — actix's
/// own plain-text default, not the OpenAI error envelope, and without the CORS headers
/// [`crate::responses`] puts on every builder. The gateway forwards request bodies unbounded, so
/// this limit is the one that fires; this middleware rewrites exactly that status onto
/// [`build_error_body`] with CORS applied. Every other response passes through untouched.
pub struct PayloadLimitEnvelope;

impl<S, B> Transform<S, ServiceRequest> for PayloadLimitEnvelope
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = actix_web::Error> + 'static,
    S::Future: 'static,
    B: MessageBody + 'static,
{
    type Response = ServiceResponse;
    type Error = actix_web::Error;
    type InitError = ();
    type Transform = PayloadLimitEnvelopeService<S>;
    type Future = std::future::Ready<Result<Self::Transform, Self::InitError>>;

    fn new_transform(&self, service: S) -> Self::Future {
        std::future::ready(Ok(PayloadLimitEnvelopeService { service }))
    }
}

/// The service [`PayloadLimitEnvelope`] installs: it awaits the inner response and rewrites a 413.
pub struct PayloadLimitEnvelopeService<S> {
    service: S,
}

impl<S, B> Service<ServiceRequest> for PayloadLimitEnvelopeService<S>
where
    S: Service<ServiceRequest, Response = ServiceResponse<B>, Error = actix_web::Error> + 'static,
    S::Future: 'static,
    B: MessageBody + 'static,
{
    type Response = ServiceResponse;
    type Error = actix_web::Error;
    type Future = LocalBoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.service.poll_ready(cx)
    }

    fn call(&self, request: ServiceRequest) -> Self::Future {
        let future = self.service.call(request);
        Box::pin(async move {
            let response = future.await?;
            if response.status() != StatusCode::PAYLOAD_TOO_LARGE {
                return Ok(response.map_into_boxed_body());
            }
            // The extractor's 413 never reached a handler, so it carries actix's plain-text
            // default. Rebuild it through the crate's own response helper: the OpenAI error
            // envelope with the CORS headers every other response carries.
            let (request, _) = response.into_parts();
            let body = build_error_body(
                StatusCode::PAYLOAD_TOO_LARGE.as_u16(),
                PAYLOAD_LIMIT_MESSAGE,
            );
            Ok(ServiceResponse::new(
                request,
                responses::json(StatusCode::PAYLOAD_TOO_LARGE, &body),
            ))
        })
    }
}
