//! Dashboard overview: what this router is doing right now.
//!
//! # Why there is no hero banner
//!
//! The previous version opened with a full-width gradient panel, two blurred decorative orbs, an `h1`
//! in 40px type, and a tagline split into pill-shaped tags. It took a third of the first screen to say
//! the product's name, and the numbers an operator actually opens this page for were pushed below it.
//!
//! This version leads with the numbers. The page heading is the same size as every other page's, and the
//! four figures that matter are the first thing under it. The brand is in the sidebar, where it belongs.

use leptos::prelude::*;

use crate::t;
use nullrouter_contracts::VersionResponse;

use crate::api::{Hydrate, Method, load, request_detailed};
use crate::routes::types::{
    AuthStatus, CombosList, DisabledModels, ModelRow, ModelsList, ProvidersList, SettingsView,
    StateView, UsageStats, encode_query,
};
use crate::routes::{
    AlertDialog, Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardContent,
    CardHeader, CardTitle, Icon, IconName, Input, PageBody, PageHeader, Panel, StatusDot,
    StatusTone, or_dash,
};
use crate::ui::{Mono, Toasts, use_toasts};

/// Assemble the routing view model from the two live endpoints.
///
/// A failure on either side stays a failure — folding it into an empty list would render "no
/// connections" when the request simply did not arrive. A still-loading side keeps the whole view
/// loading so the lanes do not disagree with each other.
pub fn combine_state(
    providers: &Hydrate<ProvidersList>,
    combos: &Hydrate<CombosList>,
) -> Hydrate<StateView> {
    match (providers, combos) {
        (Hydrate::Failed(error), _) | (_, Hydrate::Failed(error)) => Hydrate::Failed(*error),
        (Hydrate::Loading, _) | (_, Hydrate::Loading) => Hydrate::Loading,
        (Hydrate::Ready(connections), Hydrate::Ready(combo_list)) => Hydrate::Ready(StateView {
            connections: connections.connections.clone(),
            combos: combo_list.combos.clone(),
        }),
    }
}

#[component]
pub fn Overview() -> impl IntoView {
    let (version, set_version) = signal(Hydrate::<VersionResponse>::Loading);
    let (settings, set_settings) = signal(Hydrate::<SettingsView>::Loading);
    // There is no single `/api/state` endpoint. The view model below is assembled from the two
    // endpoints the dashboard already reads; each holds only data the server actually sent.
    let (providers, set_providers) = signal(Hydrate::<ProvidersList>::Loading);
    let (combos, set_combos) = signal(Hydrate::<CombosList>::Loading);
    let (state, set_state) = signal(Hydrate::<StateView>::Loading);
    let (models, set_models) = signal(Hydrate::<ModelsList>::Loading);
    let (usage, set_usage) = signal(Hydrate::<UsageStats>::Loading);
    let (auth, set_auth) = signal(Hydrate::<AuthStatus>::Loading);

    // `state` is derived, never fetched. An Effect keeps it in step with both source panels so a
    // reload of either one updates the counts and the routing lanes without a second request.
    Effect::new(move |_| {
        set_state.set(combine_state(&providers.get(), &combos.get()));
    });

    let reload = move || {
        set_version.set(Hydrate::Loading);
        set_settings.set(Hydrate::Loading);
        set_providers.set(Hydrate::Loading);
        set_combos.set(Hydrate::Loading);
        set_models.set(Hydrate::Loading);
        set_usage.set(Hydrate::Loading);
        set_auth.set(Hydrate::Loading);
        load("/api/version", set_version);
        load("/api/settings", set_settings);
        load("/api/providers", set_providers);
        load("/api/combos", set_combos);
        load("/api/models", set_models);
        load("/api/usage/stats?period=7d", set_usage);
        load("/api/auth/status", set_auth);
    };
    reload();

    // Every label the tree below reads is resolved once, up front. `view!` moves whatever it
    // references into the closures it builds -- the `Children` prop of a container, each `move ||`
    // block -- so a `Locale` read inside one of those is consumed by it and unavailable to the next.
    // Reading the strings first is the same fix as cloning, without a clone per use.
    let heading = t!("nav.dashboard");
    let blurb = t!("overview.description");
    let chat_action = t!("overview.action_chat");
    let request_handling = t!("overview.request_handling");
    let version_title = t!("overview.version");
    let health_title = t!("overview.health");
    let quick_actions = t!("overview.quick_actions");

    view! {
        <PageHeader title=heading description=blurb>
            <a
                href="/dashboard/chat"
                class=crate::ui::button_class(
                    crate::ui::ButtonVariant::Default,
                    crate::ui::ButtonSize::Sm,
                )
            >
                <Icon name=IconName::MessageSquare class="size-4" />
                {chat_action}
            </a>
        </PageHeader>

        <PageBody>
            <StatGrid state=state models=models usage=usage version=version />

            <Card>
                <CardHeader>
                    <CardTitle>"Endpoint"</CardTitle>
                </CardHeader>
                <CardContent>
                    <EndpointBody settings=settings />
                </CardContent>
            </Card>

            <RoutingDiagram state=state models=models />

            <ModelTools />

            <div class="grid gap-4 lg:grid-cols-3">
                <div class="lg:col-span-2">
                    <Card>
                        <CardHeader>
                            <CardTitle>{request_handling}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            <Panel
                                state=settings
                                on_retry=Callback::new(move |()| reload())
                                children=|data: SettingsView| {
                                    view! { <SettingsSummary data=data /> }
                                }
                            />
                        </CardContent>
                    </Card>
                </div>

                <Card>
                    <CardHeader>
                        <CardTitle>{version_title}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        <Panel
                            state=version
                            on_retry=Callback::new(move |()| reload())
                            children=|data: VersionResponse| view! { <VersionBody data=data /> }
                        />
                    </CardContent>
                </Card>
            </div>

            <div class="grid gap-4 lg:grid-cols-2">
                <Card>
                    <CardHeader>
                        <CardTitle>{health_title}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        <Panel
                            state=auth
                            on_retry=Callback::new(move |()| reload())
                            children=|data: AuthStatus| view! { <AccessSummary data=data /> }
                        />
                    </CardContent>
                </Card>

                <Card>
                    <CardHeader>
                        <CardTitle>{quick_actions}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        <QuickActions />
                    </CardContent>
                </Card>
            </div>
        </PageBody>
    }
}

/// The four figures the page exists to show.
///
/// A grid of tiles rather than a hero band's inline stats: each one is a card with its own label, so the
/// numbers line up in a column on a narrow screen and a row on a wide one without a bespoke layout.
#[component]
fn StatGrid(
    state: ReadSignal<Hydrate<StateView>>,
    models: ReadSignal<Hydrate<ModelsList>>,
    usage: ReadSignal<Hydrate<UsageStats>>,
    version: ReadSignal<Hydrate<VersionResponse>>,
) -> impl IntoView {
    let locale = crate::i18n::use_locale();
    // One clone per closure below, because each `move ||` takes ownership of whatever it names.
    let hint_locale = locale;

    view! {
        <div class="nr-stagger grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
            <Stat
                label=t!("overview.providers_connected")
                icon=IconName::Plug
                value=Signal::derive(move || {
                    state
                        .get()
                        .ready().map_or_else(|| "—".to_owned(), |state| state.connections.len().to_string())
                })
                hint=Signal::derive(move || {
                    let locale = hint_locale.clone();
                    state
                        .get()
                        .ready()
                        .map(|state| {
                            let active = state
                                .connections
                                .iter()
                                .filter(|connection| connection.is_active)
                                .count();
                            locale.fmt("overview.of_total_active", &[("count", &active.to_string())])
                        })
                        .unwrap_or_default()
                })
            />
            <Stat
                label=t!("overview.active_combos")
                icon=IconName::Combine
                value=Signal::derive(move || {
                    state
                        .get()
                        .ready().map_or_else(|| "—".to_owned(), |state| state.combos.len().to_string())
                })
                hint=Signal::derive(String::new)
            />
            <Stat
                label=t!("overview.models_available")
                icon=IconName::Box
                value=Signal::derive(move || {
                    models
                        .get()
                        .ready().map_or_else(|| "—".to_owned(), |models| models.models.len().to_string())
                })
                hint=Signal::derive(String::new)
            />
            <Stat
                label=t!("usage.requests")
                icon=IconName::Activity
                value=Signal::derive(move || {
                    usage
                        .get()
                        .ready().map_or_else(|| "—".to_owned(), |usage| format_count(usage.total_requests))
                })
                hint=Signal::derive(move || {
                    version
                        .get()
                        .ready()
                        .map(|version| format!("v{}", version.current_version))
                        .unwrap_or_default()
                })
            />
        </div>
    }
}

/// One figure.
///
/// The icon is decorative and muted, the label is a single line, and the value is the largest thing in
/// the tile. Deliberately no sparkline: this page has no history endpoint behind it, and a fake trend
/// line is worse than none.
#[component]
fn Stat(
    label: String,
    icon: IconName,
    value: Signal<String>,
    hint: Signal<String>,
) -> impl IntoView {
    view! {
        <div class="rounded-xl border border-border bg-card p-4 shadow-xs">
            <div class="flex items-center gap-1.5 text-muted-foreground">
                <Icon name=icon class="size-3.5" />
                <span class="truncate text-xs font-medium">{label}</span>
            </div>
            <p class="mt-2 font-mono text-2xl font-semibold tracking-tight tabular-nums">
                {move || value.get()}
            </p>
            {move || {
                let hint = hint.get();
                (!hint.is_empty())
                    .then(|| {
                        view! { <p class="mt-0.5 truncate text-xs text-muted-foreground">{hint}</p> }
                    })
            }}
        </div>
    }
}

/// The browser's own origin, never a guessed host. Native builds have no origin and say so.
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

/// Compose the endpoint from a real origin. A missing origin degrades to an em dash, not to a
/// fabricated URL someone might copy into a client.
fn endpoint_url(origin: &str) -> String {
    if origin.trim().is_empty() {
        "—".to_owned()
    } else {
        format!("{}/v1", origin.trim_end_matches('/'))
    }
}

#[cfg(target_arch = "wasm32")]
async fn copy_text(text: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let clipboard = window.navigator().clipboard();
    wasm_bindgen_futures::JsFuture::from(clipboard.write_text(text))
        .await
        .is_ok()
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::unused_async, reason = "mirrors the wasm signature")]
async fn copy_text(_text: &str) -> bool {
    false
}

/// The chat completion path served by the gateway, derived from the same real origin.
fn chat_endpoint_url(origin: &str) -> String {
    if origin.trim().is_empty() {
        "—".to_owned()
    } else {
        format!("{}/v1/chat/completions", origin.trim_end_matches('/'))
    }
}

/// One copyable address. The label is static text; the value comes from the browser's origin.
#[component]
fn EndpointRow(
    #[prop(into)] label: String,
    #[prop(into)] value: String,
    toasts: Toasts,
) -> impl IntoView {
    let copyable = value.clone();
    view! {
        <div class="space-y-1">
            <p class="text-[0.6875rem] font-medium uppercase tracking-wider text-muted-foreground">
                {label}
            </p>
            <div class="flex flex-wrap items-center gap-2">
                <Mono value=value class="min-w-0 flex-1 rounded-md border border-border/70 bg-muted/25 px-2.5 py-1.5" />
                <Button
                    label="Copy"
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    on_click=Callback::new(move |()| {
                        let text = copyable.clone();
                        let toasts = toasts;
                        leptos::task::spawn_local(async move {
                            if copy_text(&text).await {
                                toasts.success("Copied to clipboard.");
                            } else {
                                toasts.error("Could not copy the address.");
                            }
                        });
                    })
                />
            </div>
        </div>
    }
}

/// The addresses clients actually use, plus the auth mode the server reported.
#[component]
fn EndpointBody(settings: ReadSignal<Hydrate<SettingsView>>) -> impl IntoView {
    let origin = browser_origin();
    let base = endpoint_url(&origin);
    let chat = chat_endpoint_url(&origin);
    let auth = Signal::derive(move || match settings.get().ready() {
        Some(settings) if settings.require_api_key => "API key required",
        Some(_) => "No API key required",
        None => "—",
    });
    let toasts = use_toasts();

    view! {
        <div class="grid gap-3 sm:grid-cols-2">
            <EndpointRow label="Base URL" value=base toasts=toasts />
            <EndpointRow label="Chat endpoint" value=chat toasts=toasts />
        </div>
        <p class="mt-3 text-[0.6875rem] text-muted-foreground">
            "Authentication: " {move || auth.get()}
        </p>
    }
}

/// First `limit` names from a lane, in caller order. Missing entries are never replaced with samples.
pub fn lane_names(values: Vec<String>, limit: usize) -> Vec<String> {
    values.into_iter().take(limit).collect()
}

/// Filter the model catalogue by a case-insensitive substring of id or alias.
pub fn filter_models(models: &ModelsList, query: &str) -> Vec<ModelRow> {
    let needle = query.trim().to_lowercase();
    models
        .models
        .iter()
        .filter(|model| {
            needle.is_empty()
                || model.full_model.to_lowercase().contains(&needle)
                || model.model.to_lowercase().contains(&needle)
                || model.alias.to_lowercase().contains(&needle)
        })
        .cloned()
        .collect()
}

/// A three-lane picture of the routing table, from `/api/providers`, `/api/combos` and `/api/models`.
#[component]
fn RoutingDiagram(
    state: ReadSignal<Hydrate<StateView>>,
    models: ReadSignal<Hydrate<ModelsList>>,
) -> impl IntoView {
    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Routing"</CardTitle>
            </CardHeader>
            <CardContent>
                <div class="grid gap-3 sm:grid-cols-3">
                    <Panel state=state children=move |data: StateView| {
                        let names = data.connections.iter().map(|row| {
                            if row.name.trim().is_empty() { row.id.clone() } else { row.name.clone() }
                        }).collect::<Vec<_>>();
                        view! {
                            <Lane
                                label="Connections"
                                count=data.connections.len()
                                names=lane_names(names, 3)
                                icon=IconName::Plug
                            />
                        }
                    } />
                    <Panel state=state children=move |data: StateView| {
                        let names = data.combos.iter().map(|combo| combo.name.clone()).collect::<Vec<_>>();
                        view! {
                            <Lane
                                label="Combos"
                                count=data.combos.len()
                                names=lane_names(names, 3)
                                icon=IconName::Combine
                            />
                        }
                    } />
                    <Panel state=models children=move |data: ModelsList| {
                        let names = data.models.iter().map(|model| model.full_model.clone()).collect::<Vec<_>>();
                        view! {
                            <Lane
                                label="Models"
                                count=data.models.len()
                                names=lane_names(names, 3)
                                icon=IconName::Box
                            />
                        }
                    } />
                </div>
                <p class="mt-3 text-[0.6875rem] text-muted-foreground">
                    "Connections feed combos; combos select models. Counts come from /api/providers, /api/combos and /api/models."
                </p>
            </CardContent>
        </Card>
    }
}

/// One lane. The arrow is decoration; the words carry the meaning.
#[component]
fn Lane(
    #[prop(into)] label: String,
    count: usize,
    #[prop(into)] names: Vec<String>,
    icon: IconName,
) -> impl IntoView {
    view! {
        <div class="relative rounded-lg border border-border bg-muted/25 p-3">
            <div class="flex items-center gap-2 text-muted-foreground">
                <Icon name=icon class="size-3.5" />
                <span class="truncate text-xs font-medium">{label}</span>
                <span class="ms-auto font-mono text-sm font-semibold tabular-nums text-foreground">
                    {count}
                </span>
            </div>
            {if count == 0 {
                view! { <p class="mt-2 text-sm text-muted-foreground">"No entries yet."</p> }.into_any()
            } else {
                view! {
                    <ul class="mt-2 space-y-0.5">
                        {names
                            .into_iter()
                            .map(|name| view! { <li class="truncate font-mono text-[0.6875rem] text-muted-foreground">{name}</li> })
                            .collect_view()}
                    </ul>
                }
                    .into_any()
            }}
        </div>
    }
}

/// Searchable model list plus one bulk action that uses the existing disabled-model endpoint.
#[component]
fn ModelTools() -> impl IntoView {
    let (models, set_models) = signal(Hydrate::<ModelsList>::Loading);
    let (disabled, set_disabled) = signal(Hydrate::<DisabledModels>::Loading);
    let (query, set_query) = signal(String::new());
    let (confirm, set_confirm) = signal(false);
    let (busy, set_busy) = signal(false);
    let toasts = use_toasts();

    let reload = move || {
        set_models.set(Hydrate::Loading);
        set_disabled.set(Hydrate::Loading);
        load("/api/models", set_models);
        load("/api/models/disabled", set_disabled);
    };
    reload();

    let filtered = Signal::derive(move || {
        models
            .get()
            .ready()
            .map(|data| filter_models(data, &query.get()))
            .unwrap_or_default()
    });
    let aliases = Signal::derive(move || {
        disabled
            .get()
            .ready()
            .map(|data| data.disabled.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default()
    });

    let enable_all = move || {
        let list = aliases.get_untracked();
        if list.is_empty() || busy.get_untracked() {
            return;
        }
        set_busy.set(true);
        leptos::task::spawn_local(async move {
            let mut failures = 0usize;
            for alias in list {
                let path = format!(
                    "/api/models/disabled?providerAlias={}",
                    encode_query(&alias)
                );
                if !request_detailed(Method::Delete, &path, None)
                    .await
                    .is_ok_and(|response| response.ok)
                {
                    failures += 1;
                }
            }
            set_busy.set(false);
            if failures == 0 {
                toasts.success("Disabled models enabled.");
            } else {
                toasts.error("Some models could not be enabled.");
            }
            reload();
        });
    };

    let disabled_count = move || aliases.get().len();

    view! {
        <Card>
            <CardHeader>
                <CardTitle>"Model catalog"</CardTitle>
            </CardHeader>
            <CardContent class="space-y-3">
                <div class="flex flex-wrap items-center gap-2">
                    <Input
                        value=Signal::derive(move || query.get())
                        on_input=Callback::new(move |value: String| set_query.set(value))
                        placeholder="Search models"
                        input_type="search"
                        aria_label="Search models"
                        class="max-w-xs"
                    />
                    <Button
                        label="Enable all"
                        variant=ButtonVariant::Outline
                        size=ButtonSize::Sm
                        disabled=Signal::derive(move || busy.get() || disabled_count() == 0)
                        on_click=Callback::new(move |()| set_confirm.set(true))
                    />
                </div>
                <Panel state=models children=move |_: ModelsList| {
                    view! {
                        <ul class="max-h-48 space-y-1 overflow-y-auto">
                            {move || {
                                let rows = filtered.get();
                                if rows.is_empty() {
                                    return view! {
                                        <li class="py-2 text-xs text-muted-foreground">"No models match this search."</li>
                                    }
                                        .into_any();
                                }
                                rows
                                    .into_iter()
                                    .take(20)
                                    .map(|model| {
                                        view! {
                                            <li class="flex items-center justify-between gap-2 rounded-md bg-muted/25 px-2 py-1.5">
                                                <span class="min-w-0 truncate font-mono text-[0.6875rem]">{model.full_model}</span>
                                                {if model.alias.is_empty() {
                                                    None
                                                } else {
                                                    Some(view! { <Badge variant=BadgeVariant::Outline>{model.alias}</Badge> })
                                                }}
                                            </li>
                                        }
                                    })
                                    .collect_view()
                                    .into_any()
                            }}
                        </ul>
                    }
                } />
                <p class="text-[0.6875rem] text-muted-foreground">
                    "Bulk enable clears disabled entries one provider at a time, using the same endpoint as the model page."
                </p>
            </CardContent>
        </Card>

        <AlertDialog
            open=confirm
            on_open_change=Callback::new(move |next: bool| set_confirm.set(next))
            title="Enable all disabled models?"
            description="This clears the disabled list stored for every provider. It does not change provider connections."
            confirm_label="Enable all"
            cancel_label="Cancel"
            on_confirm=Callback::new(move |()| enable_all())
        />
    }
}

/// Thousands, with a locale-independent separator.
///
/// `1_234_567` reads as one number; `1234567` needs counting. Not `toLocaleString`: the crate would have
/// to thread a locale tag through, and the dashboard's own locale is the interface language, not the
/// number format the operator expects.
fn format_count(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[component]
fn VersionBody(data: VersionResponse) -> impl IntoView {
    let locale = crate::i18n::use_locale();
    let current = data.current_version.clone();
    let latest = data.latest_version.clone();
    let has_update = data.has_update;

    view! {
        <div class="space-y-2">
            <p class="font-mono text-2xl font-semibold tracking-tight tabular-nums">{current}</p>
            {if has_update {
                let target = latest.unwrap_or_default();
                view! {
                    <p class="flex items-center gap-2 text-sm">
                        <span class="size-1.5 shrink-0 rounded-full bg-warning" aria-hidden="true" />
                        <span class="text-foreground">
                            {locale.fmt("overview.update_available", &[("version", &target)])}
                        </span>
                    </p>
                }
                    .into_any()
            } else if latest.is_some() {
                view! {
                    <p class="flex items-center gap-2 text-sm text-muted-foreground">
                        <span class="size-1.5 shrink-0 rounded-full bg-success" aria-hidden="true" />
                        {t!("overview.up_to_date")}
                    </p>
                }
                    .into_any()
            } else {
                view! {
                    <p class="text-sm text-muted-foreground">
                        {t!("overview.update_unknown")}
                    </p>
                }
                    .into_any()
            }}
        </div>
    }
}

/// The router's switches, as a definition list.
#[component]
fn SettingsSummary(data: SettingsView) -> impl IntoView {
    view! {
        <dl class="divide-y divide-border/70">
            <Row
                label=t!("settings.require_api_key")
                on=data.require_api_key
            />
            <Row
                label=t!("settings.tunnel_dashboard")
                on=data.tunnel_dashboard_access
            />
            <Row
                label=t!("settings.outbound_proxy")
                on=data.outbound_proxy_enabled
            />
            <Row label=t!("settings.pxpipe") on=data.pxpipe_enabled />
            <Row
                label=t!("settings.oidc")
                on=data.oidc_client_secret_set || !data.oidc_client_id.is_empty()
            />
        </dl>
    }
}

#[component]
fn Row(label: String, on: bool) -> impl IntoView {
    let text = if on {
        t!("state.enabled")
    } else {
        t!("state.disabled")
    };

    view! {
        <div class="flex items-center justify-between gap-4 py-2 first:pt-0 last:pb-0">
            <dt class="truncate text-sm text-muted-foreground">{label}</dt>
            <dd class="shrink-0">
                <StatusDot
                    label=text
                    tone=if on { StatusTone::Success } else { StatusTone::Muted }
                />
            </dd>
        </div>
    }
}

/// Who can get in, and how.
///
/// The shared-password case is called out rather than left implicit: it is the state a fresh install
/// starts in, and the one an operator is most likely to leave behind by accident.
#[component]
fn AccessSummary(data: AuthStatus) -> impl IntoView {
    let locale = crate::i18n::use_locale();
    let method = if data.login_method.trim().is_empty() {
        t!("state.unknown")
    } else {
        data.login_method.clone()
    };
    let needs_attention = !data.users_configured && data.has_password;

    view! {
        <div class="space-y-3">
            <dl class="divide-y divide-border/70">
                <div class="flex items-center justify-between gap-4 pb-2">
                    <dt class="text-sm text-muted-foreground">
                        {t!("overview.signed_in_as")}
                    </dt>
                    <dd class="truncate text-sm font-medium">{or_dash(&data.display_name)}</dd>
                </div>
                <div class="flex items-center justify-between gap-4 py-2">
                    <dt class="text-sm text-muted-foreground">
                        {t!("overview.login_method")}
                    </dt>
                    <dd class="truncate text-sm">{method}</dd>
                </div>
                <div class="flex items-center justify-between gap-4 pt-2">
                    <dt class="text-sm text-muted-foreground">
                        {t!("overview.accounts_configured")}
                    </dt>
                    <dd class="shrink-0">
                        <StatusDot
                            label=locale.fmt("overview.account_count", &[
                                ("count", &data.users_configured.to_string()),
                            ])
                            tone=if data.users_configured {
                                StatusTone::Success
                            } else {
                                StatusTone::Muted
                            }
                        />
                    </dd>
                </div>
            </dl>
            {needs_attention
                .then(|| {
                    view! {
                        <a
                            href="/dashboard/users"
                            class="flex items-start gap-2 rounded-md border border-warning/35 \
                                   bg-warning/[0.07] px-3 py-2 text-[0.8125rem] leading-relaxed \
                                   text-foreground transition-colors hover:bg-warning/10"
                        >
                            <Icon name=IconName::Alert class="mt-0.5 size-3.5 shrink-0 text-warning" />
                            <span>{t!("users.shared_password_notice")}</span>
                        </a>
                    }
                })}
        </div>
    }
}

/// The four places an operator is most likely to go next.
#[component]
fn QuickActions() -> impl IntoView {
    let locale = crate::i18n::use_locale();

    let actions = [
        (
            "/dashboard/providers",
            IconName::Plug,
            "overview.action_providers",
        ),
        ("/dashboard/models", IconName::Box, "overview.action_models"),
        (
            "/dashboard/chat",
            IconName::MessageSquare,
            "overview.action_chat",
        ),
        (
            "/dashboard/settings",
            IconName::Settings,
            "overview.action_settings",
        ),
    ];

    view! {
        <div class="grid gap-2 sm:grid-cols-2">
            {actions
                .into_iter()
                .map(|(href, icon, key)| {
                    let label = locale.get(key).to_owned();
                    view! {
                        <a
                            href=href
                            class="group flex items-center gap-2.5 rounded-lg border border-border \
                                   bg-background px-3 py-2.5 text-sm font-medium transition-colors \
                                   hover:border-ring/40 hover:bg-accent \
                                   focus-visible:ring-[3px] focus-visible:ring-ring/50 outline-none"
                        >
                            <Icon
                                name=icon
                                class="size-4 text-muted-foreground group-hover:text-foreground"
                            />
                            <span class="truncate">{label}</span>
                            <Icon
                                name=IconName::ChevronRight
                                class="ml-auto size-3.5 text-muted-foreground/50 \
                                       transition-transform group-hover:translate-x-0.5"
                            />
                        </a>
                    }
                })
                .collect_view()}
        </div>
        <a
            href="/dashboard/health"
            class="mt-2 inline-flex items-center gap-1.5 rounded-md text-xs font-medium \
                   text-muted-foreground underline-offset-4 hover:text-foreground hover:underline \
                   focus-visible:ring-[3px] focus-visible:ring-ring/50 outline-none"
        >
            <Icon name=IconName::Activity class="size-3.5" />
            "Health and status"
        </a>
    }
}

#[cfg(test)]
mod tests {
    use super::{
        chat_endpoint_url, combine_state, endpoint_url, filter_models, format_count, lane_names,
    };
    use crate::api::{ApiError, Hydrate};
    use crate::routes::types::{
        CombosList, ModelCaps, ModelRow, ModelsList, ProvidersList, StateView,
    };

    #[test]
    fn endpoint_is_built_from_a_real_origin_without_a_double_slash() {
        assert_eq!(
            endpoint_url("https://router.example"),
            "https://router.example/v1"
        );
        assert_eq!(
            endpoint_url("https://router.example/"),
            "https://router.example/v1"
        );
        assert_eq!(endpoint_url(""), "—");
        assert_eq!(endpoint_url("   "), "—");
    }

    #[test]
    fn routing_state_is_assembled_from_the_two_live_endpoints() {
        let providers = Hydrate::Ready(ProvidersList {
            connections: Vec::new(),
        });
        let combos = Hydrate::Ready(CombosList { combos: Vec::new() });
        assert!(matches!(
            combine_state(&providers, &combos),
            Hydrate::Ready(_)
        ));
        assert!(matches!(
            combine_state(&Hydrate::Loading, &combos),
            Hydrate::Loading
        ));
        assert!(matches!(
            combine_state(&providers, &Hydrate::Loading),
            Hydrate::Loading
        ));
    }

    #[test]
    fn a_failed_source_is_not_shown_as_an_empty_routing_table() {
        let combos = Hydrate::Ready(CombosList { combos: Vec::new() });
        assert!(matches!(
            combine_state(&Hydrate::Failed(ApiError::Network), &combos),
            Hydrate::Failed(ApiError::Network)
        ));
        assert!(matches!(
            combine_state(
                &Hydrate::Ready(ProvidersList {
                    connections: Vec::new(),
                }),
                &Hydrate::Failed(ApiError::Status(404))
            ),
            Hydrate::Failed(ApiError::Status(404))
        ));
    }

    #[test]
    fn a_state_view_model_has_no_endpoint_of_its_own() {
        // It is only the combined shape the routing panels render; both sources are real API reads.
        let view = StateView::default();
        assert!(view.connections.is_empty());
        assert!(view.combos.is_empty());
    }

    #[test]
    fn chat_endpoint_uses_the_same_real_origin() {
        assert_eq!(
            chat_endpoint_url("https://router.example/"),
            "https://router.example/v1/chat/completions"
        );
        assert_eq!(chat_endpoint_url(""), "—");
    }

    #[test]
    fn model_search_matches_ids_and_aliases_without_case() {
        let rows = vec![
            ModelRow {
                provider: "openai".to_owned(),
                model: "gpt-4o".to_owned(),
                full_model: "openai/gpt-4o".to_owned(),
                alias: "fast".to_owned(),
                caps: ModelCaps::default(),
            },
            ModelRow {
                provider: "anthropic".to_owned(),
                model: "claude".to_owned(),
                full_model: "anthropic/claude".to_owned(),
                alias: String::new(),
                caps: ModelCaps::default(),
            },
        ];
        let models = ModelsList { models: rows };
        assert_eq!(filter_models(&models, "GPT").len(), 1);
        assert_eq!(filter_models(&models, "fast").len(), 1);
        assert_eq!(filter_models(&models, "").len(), 2);
        assert!(filter_models(&models, "missing").is_empty());
    }

    #[test]
    fn diagram_lanes_never_invent_names() {
        assert_eq!(
            lane_names(vec!["a".to_owned(), "b".to_owned(), "c".to_owned()], 2),
            vec!["a".to_owned(), "b".to_owned()]
        );
        assert!(lane_names(Vec::new(), 3).is_empty());
    }

    #[test]
    fn large_counts_are_grouped_in_threes() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1000), "1,000");
        assert_eq!(format_count(1234), "1,234");
        assert_eq!(format_count(1_234_567), "1,234,567");
        assert_eq!(format_count(1_000_000_000), "1,000,000,000");
    }
}
