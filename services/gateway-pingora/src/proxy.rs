use async_trait::async_trait;
use bytes::Bytes;
use http::header;
use nullrouter_contracts::{AuthorizeRequest, SecretString};
use pingora_core::Result as PingoraResult;
use pingora_core::upstreams::peer::HttpPeer;
use pingora_error::{Error, ErrorType};
use pingora_http::{RequestHeader, ResponseHeader};
use pingora_proxy::{ProxyHttp, Session};
use std::net::IpAddr;

use crate::auth::AuthClient;
use crate::policy::{
    AccessDecision, AccessRequirement, AuthorizationState, authorization_request,
    stamp_trusted_identity_headers,
};
use crate::routing::split_alias_path;
use crate::settings::{ProxyClientError, SettingsClient};
use crate::{GatewayConfig, RouteKind};

#[derive(Debug, Default)]
pub struct GatewayContext {
    route: Option<RouteKind>,
    client_ip: Option<IpAddr>,
    /// The inner path a `/v/{key}/<inner>` alias forwards upstream. `None` for a direct request,
    /// whose path goes upstream unchanged.
    alias_inner: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GatewayProxy {
    config: GatewayConfig,
    auth_client: AuthClient,
    settings: SettingsClient,
    /// The rate limit the boot environment configured, captured once.
    ///
    /// The persisted setting wins over it; this is the fallback a 0-valued
    /// setting reads as, and it seeds the flag until the first governed request.
    env_throttle: Option<crate::throttle::ThrottleConfig>,
    /// Shared bucket state: this proxy is cloned per worker and the buckets
    /// must be shared, since a per-clone map would multiply the effective
    /// allowance by the worker count.
    throttle: std::sync::Arc<crate::throttle::Throttle>,
}

impl GatewayProxy {
    pub fn new(config: GatewayConfig) -> Result<Self, ProxyClientError> {
        let auth_client = AuthClient::new(config.auth_upstream().addr())?;
        let settings = SettingsClient::new(config.state_upstream().addr())?;
        let env_throttle = crate::throttle::ThrottleConfig::from_env();
        if let Some(limit) = env_throttle {
            tracing::info!(
                per_second = limit.per_second,
                burst = limit.burst,
                "control-plane rate limit is active for /api/*"
            );
        }
        Ok(Self {
            config,
            auth_client,
            settings,
            env_throttle,
            throttle: std::sync::Arc::new(crate::throttle::Throttle::new(env_throttle)),
        })
    }

    fn route_for_request(&self, session: &Session, ctx: &GatewayContext) -> RouteKind {
        ctx.route
            .unwrap_or_else(|| self.config.route_for_path(session.req_header().uri.path()))
    }

    /// The `/v/{key}/<inner>` compatibility alias: authorize by the key in the URL segment, then
    /// forward the inner path, unchanged, to the same upstream it maps to.
    ///
    /// The round trip is the one a header-auth key makes, built from the URL segment instead of
    /// the headers: the alias exists for clients that cannot send one. It runs regardless of the
    /// `requireApiKey` setting — a client that spells the key into its URL is asking that key to
    /// be validated, and the header path's gate never sees this request.
    ///
    /// Only runtime inner paths are served. A scoped key is an inference credential — the Auth
    /// service never lets one reach `/api/*` — so aliasing it onto control-plane paths would let
    /// a leaked `/v1` key read key management; those inner paths are refused with the alias's
    /// denial envelope, before the Auth round trip.
    async fn alias_request(
        &self,
        session: &mut Session,
        ctx: &mut GatewayContext,
        key: &str,
        inner: &str,
        peer_ip: Option<IpAddr>,
    ) -> PingoraResult<bool> {
        let Some(route) = self.config.alias_route_for(inner) else {
            write_access_response(session, AccessDecision::Unauthorized).await?;
            return Ok(true);
        };
        ctx.route = Some(route);
        ctx.client_ip = peer_ip;

        let request = AuthorizeRequest::Runtime {
            api_key: Some(SecretString::new(key.to_owned())),
        };
        let state = match self.auth_client.authorize(&request).await {
            Ok(response) if response.authorized => AuthorizationState::Authorized {
                // A runtime key carries no dashboard role; the absence reads as the legacy
                // full-access principal, exactly as the header path reads it.
                role: response
                    .role
                    .as_deref()
                    .map(crate::policy::PrincipalRole::parse),
            },
            Ok(_) => AuthorizationState::Denied,
            Err(_) => AuthorizationState::Unavailable,
        };
        // `RuntimeApiKey`'s decision is the established denial shape for a rejected key: 401
        // `{"error":"Unauthorized"}`, the envelope a header-auth denial returns.
        let decision = AccessRequirement::RuntimeApiKey.decision(state);
        if decision != AccessDecision::Allow {
            write_access_response(session, decision).await?;
            return Ok(true);
        }
        ctx.alias_inner = Some(inner.to_owned());
        Ok(false)
    }
}

#[async_trait]
impl ProxyHttp for GatewayProxy {
    type CTX = GatewayContext;

    fn new_ctx(&self) -> Self::CTX {
        GatewayContext::default()
    }

    async fn response_filter(
        &self,
        _session: &mut Session,
        upstream_response: &mut pingora_http::ResponseHeader,
        _ctx: &mut Self::CTX,
    ) -> PingoraResult<()>
    where
        Self::CTX: Send + Sync,
    {
        // Pingora stamps its own error and purge responses with `Server: Pingora`, and upstream
        // headers pass through untouched: either way the header fingerprints the stack. Stripping
        // it here covers both, for every response the edge sends.
        upstream_response.remove_header("Server");
        Ok(())
    }

    async fn request_filter(
        &self,
        session: &mut Session,
        ctx: &mut Self::CTX,
    ) -> PingoraResult<bool> {
        let path = session.req_header().uri.path();
        let peer_ip = session
            .as_downstream()
            .client_addr()
            .and_then(|address| address.as_inet())
            .map(std::net::SocketAddr::ip);
        let method = session.req_header().method.clone();
        // The tokenized compatibility alias authorizes by the key in its URL and forwards the
        // inner path; handled apart so the header path pays nothing for it.
        let alias = split_alias_path(path).map(|(key, inner)| (key.to_owned(), inner.to_owned()));
        if let Some((key, inner)) = alias {
            return self
                .alias_request(session, ctx, &key, &inner, peer_ip)
                .await;
        }
        let route = self.config.route_for_path(path);
        let requirement = self.config.access_requirement(path, &method, peer_ip);
        ctx.route = Some(route);
        ctx.client_ip = peer_ip;

        // Checked before authorization so a flood does not cost an auth service round-trip per
        // request -- which would make the gateway the amplifier for an attack on its own dependency.
        if let Some(peer) = peer_ip
            && crate::throttle::Throttle::governs(path)
        {
            // Cached 250ms; a fresh read also swaps the throttle's enforcement flag.
            let settings = self.settings.settings().await;
            self.throttle
                .reconfigure(settings.throttle(self.env_throttle));
            if let crate::throttle::Verdict::Throttle { retry_after } =
                self.throttle.check(peer, std::time::Instant::now())
            {
                tracing::warn!(
                    audit = true,
                    event = "gateway.rate_limited",
                    %peer,
                    path = %path,
                    retry_after_seconds = retry_after.as_secs(),
                    "control-plane request refused: rate limit exceeded"
                );
                write_throttled_response(session, retry_after).await?;
                return Ok(true);
            }
        }

        let state = match requirement {
            // Neither consults the auth service: `Public` needs no principal, and `Forbidden` is
            // already refused by `decision` regardless of what a principal would have been.
            crate::policy::AccessRequirement::Public
            | crate::policy::AccessRequirement::Forbidden => {
                AuthorizationState::Authorized { role: None }
            }
            _ => match authorization_request(session.req_header(), requirement) {
                Some(request) => match self.auth_client.authorize(&request).await {
                    Ok(response) if response.authorized => AuthorizationState::Authorized {
                        // Absent for a runtime API key and for a session minted before managed users
                        // existed. Both mean "no role claim", which `decision` reads as the legacy
                        // full-access principal.
                        role: response
                            .role
                            .as_deref()
                            .map(crate::policy::PrincipalRole::parse),
                    },
                    Ok(_) => AuthorizationState::Denied,
                    Err(_) => AuthorizationState::Unavailable,
                },
                None => AuthorizationState::Unavailable,
            },
        };
        let decision = requirement.decision(state);
        if decision != AccessDecision::Allow {
            write_access_response(session, decision).await?;
            return Ok(true);
        }
        Ok(false)
    }

    async fn upstream_peer(
        &self,
        session: &mut Session,
        ctx: &mut Self::CTX,
    ) -> PingoraResult<Box<HttpPeer>> {
        let route = self.route_for_request(session, ctx);
        let target = self.config.target_for(route);
        Ok(Box::new(HttpPeer::new(target.addr(), false, String::new())))
    }

    async fn upstream_request_filter(
        &self,
        session: &mut Session,
        upstream_request: &mut RequestHeader,
        ctx: &mut Self::CTX,
    ) -> PingoraResult<()>
    where
        Self::CTX: Send + Sync,
    {
        let route = self.route_for_request(session, ctx);
        let target = self.config.target_for(route);
        upstream_request.insert_header(header::HOST, target.authority())?;
        // An alias request forwards the inner path, query preserved: the upstream sees the same
        // request a header-auth client would have sent, minus the URL segment that authorized it.
        if let Some(inner) = ctx.alias_inner.as_deref() {
            let path_and_query = session
                .req_header()
                .uri
                .path_and_query()
                .and_then(|value| value.query())
                .map_or_else(|| inner.to_owned(), |query| format!("{inner}?{query}"));
            let uri = http::Uri::builder()
                .path_and_query(path_and_query)
                .build()
                .map_err(|error| {
                    Error::because(
                        ErrorType::InvalidHTTPHeader,
                        "alias path rewrite built an invalid request URI",
                        error,
                    )
                })?;
            upstream_request.set_uri(uri);
        }
        let client_ip = ctx
            .client_ip
            .ok_or_else(|| Error::new(ErrorType::InternalError))?;
        stamp_trusted_identity_headers(upstream_request, client_ip)?;
        Ok(())
    }
}

/// A 429 with `Retry-After`, so a client backs off by the interval the limiter computed rather than
/// guessing.
async fn write_throttled_response(
    session: &mut Session,
    retry_after: std::time::Duration,
) -> PingoraResult<()> {
    const BODY: &str = r#"{"error":"rate_limited","message":"Too many control-plane requests. Retry after the interval in the Retry-After header."}"#;

    let mut response = ResponseHeader::build(429_u16, Some(4))?;
    response.insert_header(header::CACHE_CONTROL, "no-store")?;
    response.insert_header(header::RETRY_AFTER, retry_after.as_secs().to_string())?;
    response.insert_header(header::CONTENT_TYPE, "application/json")?;
    response.insert_header(header::CONTENT_LENGTH, BODY.len().to_string())?;
    session
        .write_response_header(Box::new(response), false)
        .await?;
    session
        .write_response_body(Some(Bytes::from_static(BODY.as_bytes())), true)
        .await?;
    Ok(())
}

async fn write_access_response(
    session: &mut Session,
    decision: AccessDecision,
) -> PingoraResult<()> {
    let mut response = ResponseHeader::build(decision.status().as_u16(), Some(4))?;
    response.insert_header(header::CACHE_CONTROL, "no-store")?;
    if let Some(location) = decision.location() {
        response.insert_header(header::LOCATION, location)?;
    }

    if let Some(body) = decision.body() {
        response.insert_header(header::CONTENT_TYPE, "application/json")?;
        response.insert_header(header::CONTENT_LENGTH, body.len().to_string())?;
        session
            .write_response_header(Box::new(response), false)
            .await?;
        session
            .write_response_body(Some(Bytes::from_static(body.as_bytes())), true)
            .await?;
    } else {
        response.insert_header(header::CONTENT_LENGTH, "0")?;
        session
            .write_response_header(Box::new(response), true)
            .await?;
    }
    Ok(())
}
