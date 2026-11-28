//! The agent-facing capability endpoints, as a wiring reference for a client.
//!
//! # Why this page is static
//!
//! Every entry is a path the router's contract exposes, not live data: an endpoint exists or it
//! does not, and a panel that "loaded" a fixed table would only pretend the router had answered.
//! The one live-derived value is the base address, composed from the browser's own origin -- the
//! same rule the overview applies, so the address a client is pointed at is the address this
//! dashboard is actually served on. A missing origin degrades to an em dash rather than a
//! fabricated host.

use leptos::prelude::*;

use crate::t;

use crate::routes::{
    Button, ButtonSize, ButtonVariant, Card, CardContent, CardHeader, CardTitle, Icon, IconName,
    Mono, PageBody, PageHeader,
};
use crate::ui::{Toasts, use_toasts};

/// The browser's own origin, which is what an absolute endpoint address is built from. Native
/// builds have no origin, and every address on this page degrades rather than guesses a host.
#[cfg(target_arch = "wasm32")]
fn browser_origin() -> String {
    web_sys::window()
        .and_then(|window| window.location().origin().ok())
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn browser_origin() -> String {
    String::new()
}

/// The `/v1` face every capability hangs off, from the browser's own origin.
fn base_url(origin: &str) -> String {
    if origin.trim().is_empty() {
        return "—".to_owned();
    }
    format!("{}/v1", origin.trim_end_matches('/'))
}

/// The absolute address of one capability: the real origin plus the contract path.
///
/// A missing origin yields the relative path rather than a fabricated host: the path is the part
/// the router's contract spells, and it is still true with no origin to prefix.
fn absolute_url(origin: &str, path: &str) -> String {
    if origin.trim().is_empty() {
        return path.to_owned();
    }
    format!("{}{}", origin.trim_end_matches('/'), path)
}

/// Copy text through the browser's clipboard (`web-sys` feature `Clipboard`).
#[cfg(target_arch = "wasm32")]
async fn copy_text(text: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    wasm_bindgen_futures::JsFuture::from(window.navigator().clipboard().write_text(text))
        .await
        .is_ok()
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::unused_async, reason = "mirrors the wasm signature")]
async fn copy_text(_text: &str) -> bool {
    false
}

/// One agent-facing capability.
#[derive(Debug)]
struct Capability {
    name: String,
    description: String,
    /// The path as the router's contract spells it.
    path: &'static str,
    /// The absolute address, composed from the browser's own origin.
    absolute: String,
    icon: IconName,
}

/// Every capability the gateway serves, in contract order.
///
/// Built per render through `t!` so every key is a literal the i18n scanner finds. The same list as
/// a table of `&'static str` keys would be invisible to the scanner, and its keys would be pruned
/// from the locale files on the next regeneration.
fn capabilities(origin: &str) -> Vec<Capability> {
    vec![
        Capability {
            name: t!("skills.chat"),
            description: t!("skills.chat_desc"),
            path: "/v1/chat/completions",
            absolute: absolute_url(origin, "/v1/chat/completions"),
            icon: IconName::MessageSquare,
        },
        Capability {
            name: t!("skills.search"),
            description: t!("skills.search_desc"),
            path: "/v1/search",
            absolute: absolute_url(origin, "/v1/search"),
            icon: IconName::Search,
        },
        Capability {
            name: t!("skills.web_fetch"),
            description: t!("skills.web_fetch_desc"),
            path: "/v1/web/fetch",
            absolute: absolute_url(origin, "/v1/web/fetch"),
            icon: IconName::Globe,
        },
        Capability {
            name: t!("skills.image"),
            description: t!("skills.image_desc"),
            path: "/v1/images/generations",
            absolute: absolute_url(origin, "/v1/images/generations"),
            icon: IconName::Sparkles,
        },
        Capability {
            name: t!("skills.tts"),
            description: t!("skills.tts_desc"),
            path: "/v1/audio/speech",
            absolute: absolute_url(origin, "/v1/audio/speech"),
            icon: IconName::Activity,
        },
        Capability {
            name: t!("skills.stt"),
            description: t!("skills.stt_desc"),
            path: "/v1/audio/transcriptions",
            absolute: absolute_url(origin, "/v1/audio/transcriptions"),
            icon: IconName::ScrollText,
        },
        Capability {
            name: t!("skills.embeddings"),
            description: t!("skills.embeddings_desc"),
            path: "/v1/embeddings",
            absolute: absolute_url(origin, "/v1/embeddings"),
            icon: IconName::Database,
        },
        Capability {
            name: t!("skills.video"),
            description: t!("skills.video_desc"),
            path: "/v1/videos/generations",
            absolute: absolute_url(origin, "/v1/videos/generations"),
            icon: IconName::Play,
        },
    ]
}

#[component]
pub fn Skills() -> impl IntoView {
    let toasts = use_toasts();
    let origin = browser_origin();
    let base = base_url(&origin);

    view! {
        <PageHeader title=t!("nav.skills") description=t!("skills.description") />

        <PageBody>
            <Card>
                <CardHeader>
                    <CardTitle>{t!("skills.connect_title")}</CardTitle>
                </CardHeader>
                <CardContent class="space-y-3">
                    <CopyRow label=t!("skills.base_url") value=base toasts=toasts />
                    <p class="max-w-3xl text-xs leading-relaxed text-muted-foreground">
                        {t!("skills.base_url_hint")}
                    </p>
                </CardContent>
            </Card>

            <div class="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
                {capabilities(&origin)
                    .into_iter()
                    .map(|capability| {
                        view! { <CapabilityCard capability=capability toasts=toasts /> }
                    })
                    .collect_view()}
            </div>
        </PageBody>
    }
}

/// One copyable address. The label is static text; the value is the caller's to compose.
#[component]
fn CopyRow(
    #[prop(into)] label: String,
    #[prop(into)] value: String,
    toasts: Toasts,
) -> impl IntoView {
    let copied = t!("action.copied");
    let copy_failed = t!("action.copy_failed");
    let copyable = value.clone();

    view! {
        <div class="space-y-1">
            <p class="text-[0.6875rem] font-medium uppercase tracking-wider text-muted-foreground">
                {label}
            </p>
            <div class="flex flex-wrap items-center gap-2">
                <Mono
                    value=value
                    class="min-w-0 flex-1 rounded-md border border-border/70 bg-muted/25 px-2.5 py-1.5"
                />
                <Button
                    label=t!("action.copy")
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    on_click=Callback::new(move |()| {
                        let text = copyable.clone();
                        let copied = copied.clone();
                        let failed = copy_failed.clone();
                        let toasts = toasts;
                        leptos::task::spawn_local(async move {
                            if copy_text(&text).await {
                                toasts.success(copied);
                            } else {
                                toasts.error(failed);
                            }
                        });
                    })
                />
            </div>
        </div>
    }
}

/// One capability card: name, the contract path with its copy affordance, and one line of prose.
#[component]
fn CapabilityCard(capability: Capability, toasts: Toasts) -> impl IntoView {
    let copied = t!("action.copied");
    let copy_failed = t!("action.copy_failed");
    let copyable = capability.absolute.clone();

    view! {
        <Card>
            <CardHeader>
                <CardTitle>
                    <span class="flex items-center gap-2">
                        <Icon name=capability.icon class="size-4 shrink-0 text-muted-foreground" />
                        {capability.name}
                    </span>
                </CardTitle>
            </CardHeader>
            <CardContent class="space-y-2.5">
                <div class="flex flex-wrap items-center gap-2">
                    <Mono
                        value=capability.path.to_owned()
                        class="min-w-0 flex-1 rounded-md border border-border/70 bg-muted/25 px-2.5 py-1.5"
                    />
                    <Button
                        label=t!("action.copy")
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        on_click=Callback::new(move |()| {
                            let text = copyable.clone();
                            let copied = copied.clone();
                            let failed = copy_failed.clone();
                            let toasts = toasts;
                            leptos::task::spawn_local(async move {
                                if copy_text(&text).await {
                                    toasts.success(copied);
                                } else {
                                    toasts.error(failed);
                                }
                            });
                        })
                    />
                </div>
                <p class="text-sm leading-relaxed text-muted-foreground">
                    {capability.description}
                </p>
            </CardContent>
        </Card>
    }
}

#[cfg(test)]
mod tests {
    use super::{absolute_url, base_url, capabilities};

    #[test]
    fn base_urls_join_the_real_origin_without_a_double_slash() {
        assert_eq!(
            base_url("http://127.0.0.1:20128"),
            "http://127.0.0.1:20128/v1"
        );
        assert_eq!(
            base_url("http://127.0.0.1:20128/"),
            "http://127.0.0.1:20128/v1"
        );
        // No origin (native build): the em dash, never a guessed host.
        assert_eq!(base_url(""), "—");
        assert_eq!(base_url("   "), "—");
    }

    #[test]
    fn capability_addresses_are_the_origin_plus_the_contract_path() {
        assert_eq!(
            absolute_url("http://127.0.0.1:20128", "/v1/chat/completions"),
            "http://127.0.0.1:20128/v1/chat/completions"
        );
        assert_eq!(
            absolute_url("http://host/", "/v1/search"),
            "http://host/v1/search"
        );
        // No origin: the relative path, which is still the contract's own truth.
        assert_eq!(absolute_url("", "/v1/search"), "/v1/search");
    }

    #[test]
    fn the_capability_table_is_complete_and_distinct() {
        let caps = capabilities("");
        assert_eq!(caps.len(), 8);

        let mut paths: Vec<&str> = caps.iter().map(|capability| capability.path).collect();
        paths.sort_unstable();
        let distinct = paths.len();
        paths.dedup();
        assert_eq!(paths.len(), distinct, "two capabilities share a path");

        for capability in &caps {
            assert!(capability.path.starts_with("/v1/"), "{capability:?}");
            assert!(
                capability.absolute.ends_with(capability.path),
                "{capability:?}"
            );
            assert!(!capability.name.is_empty(), "{capability:?}");
            assert!(!capability.description.is_empty(), "{capability:?}");
        }
    }
}
