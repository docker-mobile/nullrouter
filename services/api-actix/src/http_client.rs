//! One shared outbound HTTP client for the crate's one-shot calls.
//!
//! Every call site used to build a throwaway `reqwest::Client` per call, paying a fresh
//! TCP+TLS handshake each time. One pooled client serves them all instead. It carries no
//! default timeout on purpose: each caller keeps its own budget and sets it per request
//! with `RequestBuilder::timeout`, which applies to that request alone.
//!
//! `proxy_test` deliberately does not share it: a pooled connection a previous proxy
//! opened would misreport a proxy's reachability, so that probe keeps a fresh client.

use std::sync::LazyLock;

/// The pooled client behind every one-shot outbound call.
pub(crate) static CLIENT: LazyLock<reqwest::Client> =
    LazyLock::new(|| reqwest::Client::builder().build().unwrap_or_default());
