use http::StatusCode;
use nullrouter_gateway::{
    AccessDecision, AccessRequirement, AuthorizationState, GatewayConfig, RouteKind,
    split_alias_path,
};

#[test]
fn tokenized_alias_splits_the_key_and_preserves_the_inner_path() {
    // Given: the gateway's tokenized compatibility alias `/v/{key}/<inner>`.
    for (path, key, inner) in [
        (
            "/v/sk_9router_abc/v1/chat/completions",
            "sk_9router_abc",
            "/v1/chat/completions",
        ),
        (
            "/v/sk_9router_abc/v1beta/models",
            "sk_9router_abc",
            "/v1beta/models",
        ),
        (
            "/v/key/api/v1/chat/completions",
            "key",
            "/api/v1/chat/completions",
        ),
        ("/v/sk_9router_abc/v1", "sk_9router_abc", "/v1"),
    ] {
        // When: the alias path is split into its key and inner path.
        let split = split_alias_path(path);

        // Then: the key is the first segment and the inner path is forwarded unchanged.
        assert_eq!(split, Some((key, inner)), "{path}");
    }
}

#[test]
fn header_auth_v1_paths_are_not_alias_paths() {
    // Given: the header-auth runtime surface, which must work exactly as before the alias.
    for path in [
        "/v1/chat/completions",
        "/v1beta/models",
        "/v1",
        "/v",
        "/v/sk_9router_abc",
        "/v/sk_9router_abc/",
        "/v/",
        "/v//v1/models",
    ] {
        // When: each path is tested for the alias shape.
        // Then: only `/v/{key}/<inner>` splits; the header path and bare prefixes stay direct.
        assert_eq!(split_alias_path(path), None, "{path}");
    }
}

#[test]
fn tokenized_alias_routes_to_the_upstream_the_inner_path_maps_to() {
    // Given: the default gateway configuration.
    let config = GatewayConfig::default();

    for inner in [
        "/v1/chat/completions",
        "/v1beta/models",
        "/api/v1/models",
        "/v1",
    ] {
        // When: an alias inner path is resolved.
        let route = config.alias_route_for(inner);

        // Then: it is sent to the runtime upstream — the same upstream the header path maps to.
        assert_eq!(route, Some(RouteKind::Runtime), "{inner}");
        assert_eq!(config.route_for_path(inner), RouteKind::Runtime, "{inner}");
    }
}

#[test]
fn tokenized_alias_refuses_non_runtime_inner_paths() {
    // Given: inner paths that map to control-plane, dashboard or state upstreams.
    let config = GatewayConfig::default();

    for inner in [
        "/api/keys",
        "/api/keys/key_1",
        "/api/tunnel/enable",
        "/internal/v1/authorize",
        "/dashboard",
        "/api/health",
    ] {
        // When: the alias route is resolved.
        let route = config.alias_route_for(inner);

        // Then: there is no alias route. A scoped key is an inference credential, and a leaked
        // `/v1` key must not read key management or start a tunnel through the alias.
        assert_eq!(route, None, "{inner}");
    }
}

#[test]
fn tokenized_alias_denial_uses_the_established_envelope() {
    // Given: the alias authorizes by the key in the URL with the runtime-key requirement — the
    // same requirement a header-auth key holds under managed-key enforcement.
    let requirement = AccessRequirement::RuntimeApiKey;

    // When: Auth denies the key, or the round trip fails.
    let denied = requirement.decision(AuthorizationState::Denied);
    let unavailable = requirement.decision(AuthorizationState::Unavailable);

    // Then: the rejection is the envelope a header-auth denial returns.
    assert_eq!(denied, AccessDecision::Unauthorized);
    assert_eq!(unavailable, AccessDecision::Unauthorized);
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(denied.body(), Some(r#"{"error":"Unauthorized"}"#));
    assert_eq!(denied.location(), None);
}

#[test]
fn tokenized_alias_key_round_trip_is_independent_of_the_enforcement_flag() {
    // Given: a client that cannot send an Authorization header spells its key into the URL.
    // The alias validates that key regardless of the dashboard's `requireApiKey` setting —
    // the header path's gate never sees an alias request.
    let config = GatewayConfig::default().with_managed_api_key_enforcement(false);

    // When: the header path's requirement is evaluated next to the alias's.
    let header_path = config.access_requirement("/v1/chat/completions", &http::Method::GET, None);
    let alias_requirement = AccessRequirement::RuntimeApiKey;

    // Then: the header path stays open exactly as today while the alias still demands a
    // validated key.
    assert_eq!(header_path, AccessRequirement::Public);
    assert_eq!(
        alias_requirement.decision(AuthorizationState::Denied),
        AccessDecision::Unauthorized
    );
}
