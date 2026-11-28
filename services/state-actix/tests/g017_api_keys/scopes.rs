//! Scoped access (model/combo allow-lists) on API keys.
//!
//! Two lists per key: `allowedModels` and `allowedCombos`. An EMPTY list is
//! unrestricted — exactly the pre-scopes behaviour — and a key carrying a
//! non-empty list may call only what it names. Storage is plain fields next to
//! the name; only key material is hashed. Entries are trimmed and blanks
//! dropped, so a blank-only list reads as unrestricted.

use actix_web::http::{Method, StatusCode};
use nullrouter_state::StateStore;
use serde_json::json;

use super::support::{
    TestResult, assert_json_response, create_key, field, gate, gate_key, request, request_json,
    string_field,
};

#[actix_rt::test]
async fn created_key_round_trips_scoped_allow_lists() -> TestResult {
    // Given
    let store = StateStore::memory();
    let payload = r#"{"name":"scoped","allowedModels":["openai/gpt-5"],"allowedCombos":["Main"]}"#;

    // When
    let response = request_json(store.clone(), request(Method::POST, "/api/keys", payload)).await?;

    // Then: the create response carries both lists.
    assert_eq!(response.status, StatusCode::CREATED);
    assert_json_response(&response);
    let body = response.json()?;
    assert_eq!(field(&body, "allowedModels")?, &json!(["openai/gpt-5"]));
    assert_eq!(field(&body, "allowedCombos")?, &json!(["Main"]));

    // And the persisted record comes back identically through the view route,
    // which wraps the key object.
    let uri = format!("/api/keys/{}", string_field(&body, "id")?);
    let fetched = request_json(store, request(Method::GET, uri.as_str(), "")).await?;
    assert_eq!(fetched.status, StatusCode::OK);
    let fetched_body = fetched.json()?;
    assert_eq!(
        fetched_body.pointer("/key/allowedModels"),
        Some(&json!(["openai/gpt-5"]))
    );
    assert_eq!(
        fetched_body.pointer("/key/allowedCombos"),
        Some(&json!(["Main"]))
    );
    Ok(())
}

#[actix_rt::test]
async fn key_created_without_scopes_stays_unrestricted() -> TestResult {
    // Given
    let store = StateStore::memory();

    // When
    let created = create_key(store.clone(), "unrestricted").await?;
    let uri = format!("/api/keys/{}", created.id);
    let fetched = request_json(store, request(Method::GET, uri.as_str(), "")).await?;

    // Then: no scope fields at all, i.e. the empty/unrestricted encoding.
    let body = fetched.json()?;
    assert!(
        body.get("allowedModels").is_none(),
        "an unscoped key must not grow scope fields: {body}"
    );
    assert!(body.get("allowedCombos").is_none());
    Ok(())
}

#[actix_rt::test]
async fn update_replaces_scopes_while_a_toggle_only_update_leaves_them() -> TestResult {
    // Given
    let store = StateStore::memory();
    let payload =
        r#"{"name":"rotating","allowedModels":["openai/gpt-5"],"allowedCombos":["Main"]}"#;
    let created = request_json(store.clone(), request(Method::POST, "/api/keys", payload)).await?;
    let uri = format!("/api/keys/{}", string_field(&created.json()?, "id")?);

    // When: a scoped update narrows the model list without touching the combos.
    let narrowed = request_json(
        store.clone(),
        request(
            Method::PUT,
            uri.as_str(),
            r#"{"allowedModels":["anthropic/claude-sonnet-4.5"]}"#,
        ),
    )
    .await?;

    // Then: the update response wraps the key object.
    assert_eq!(narrowed.status, StatusCode::OK);
    let narrowed_body = narrowed.json()?;
    assert_eq!(
        narrowed_body.pointer("/key/allowedModels"),
        Some(&json!(["anthropic/claude-sonnet-4.5"]))
    );
    assert_eq!(
        narrowed_body.pointer("/key/allowedCombos"),
        Some(&json!(["Main"]))
    );

    // When: the legacy toggle-only payload, exactly what the pre-scopes
    // dashboard sent on every save.
    request_json(
        store.clone(),
        request(Method::PUT, uri.as_str(), r#"{"isActive":false}"#),
    )
    .await?;

    // Then: both lists survive untouched, read through the key wrapper.
    let after_toggle = request_json(store, request(Method::GET, uri.as_str(), "")).await?;
    let after_toggle_body = after_toggle.json()?;
    assert_eq!(
        after_toggle_body.pointer("/key/allowedModels"),
        Some(&json!(["anthropic/claude-sonnet-4.5"]))
    );
    assert_eq!(
        after_toggle_body.pointer("/key/allowedCombos"),
        Some(&json!(["Main"]))
    );
    Ok(())
}

#[actix_rt::test]
async fn scope_entries_are_trimmed_and_blank_entries_dropped() -> TestResult {
    // Given
    let store = StateStore::memory();
    let payload = r#"{"name":"messy","allowedModels":[" openai/gpt-5 ","   "],"allowedCombos":[]}"#;

    // When
    let response = request_json(store, request(Method::POST, "/api/keys", payload)).await?;

    // Then
    let body = response.json()?;
    assert_eq!(field(&body, "allowedModels")?, &json!(["openai/gpt-5"]));
    // A list emptied by normalization reads as unrestricted: the field is
    // dropped from the view.
    assert!(body.get("allowedCombos").is_none());
    Ok(())
}

#[actix_rt::test]
async fn gate_reports_scopes_only_for_the_matched_key() -> TestResult {
    // Given
    let store = StateStore::memory();
    let scoped_payload =
        r#"{"name":"scoped-gate","allowedModels":["openai/gpt-5"],"allowedCombos":["Main"]}"#;
    let scoped = request_json(
        store.clone(),
        request(Method::POST, "/api/keys", scoped_payload),
    )
    .await?;
    let scoped_secret = string_field(&scoped.json()?, "key")?;
    request_json(
        store.clone(),
        request(Method::PUT, "/api/settings", r#"{"requireApiKey":true}"#),
    )
    .await?;

    // When: the scoped key's own secret goes through the one-call gate.
    let scoped_decision = gate(&gate_key(store.clone(), Some(&scoped_secret)).await?)?;

    // Then
    assert!(scoped_decision.valid);
    assert!(scoped_decision.active);
    assert_eq!(scoped_decision.allowed_models, vec!["openai/gpt-5"]);
    assert_eq!(scoped_decision.allowed_combos, vec!["Main"]);

    // When: an unscoped key on the same state.
    let plain = create_key(store.clone(), "plain-gate").await?;
    let plain_decision = gate(&gate_key(store, Some(&plain.secret)).await?)?;

    // Then: absent scopes read as unrestricted — the pre-scopes response shape.
    assert!(plain_decision.valid);
    assert_eq!(plain_decision.allowed_models, Vec::<String>::new());
    assert_eq!(plain_decision.allowed_combos, Vec::<String>::new());
    Ok(())
}
