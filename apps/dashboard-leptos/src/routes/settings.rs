//! Writable router settings: every knob the state service stores, one card per subject.
//!
//! # One card per subject, one save per card
//!
//! The persisted knobs split into four subjects -- request authentication, access paths, the
//! token saver, and routing -- and each card sends only its own fields in one `PUT /api/settings`
//! write, so a refusal lands next to the thing that caused it and saving the token saver never
//! re-sends the API-key gate.
//!
//! Two groups of persisted knobs stay off this page on purpose. The SSO fields on the same
//! endpoint live on their own page (`/dashboard/sso`): secrets are write-only there, and the
//! store treats a present key as "set this", so a save from these cards that carried an SSO
//! field would rewrite an identity-provider configuration it never read. The per-combo strategy
//! overrides are a map the combos page owns and saves whole; the Routing card links there rather
//! than editing a second copy of it.
//!
//! The appearance picker is not part of the settings payload: the theme is a cookie, not server
//! state, and saving it alongside the router's switches implied a persistence it does not have.

use leptos::prelude::*;

use crate::api::{Hydrate, Save, encode, load, post, put, submit};
use crate::routes::types::{SettingsPatch, SettingsView, combo_strategy_options};
use crate::t;
use crate::theme::{Selection, use_theme};
use crate::ui::{
    Alert, AlertDescription, AlertTitle, AlertVariant, Button, ButtonSize, ButtonVariant, Card,
    CardContent, CardDescription, CardFooter, CardHeader, CardTitle, Checkbox, ErrorNote, Field,
    Icon, IconName, Input, PageBody, PageHeader, Panel, Select, Separator, Switch,
};

/// The id of each section's card wrapper, in page order. The ids are machine-consumed --
/// QA tooling targets one section by id -- and the render test keeps them distinct.
const SECURITY_SECTION: &str = "settings-security";
const ACCESS_SECTION: &str = "settings-access";
const TOKEN_SAVER_SECTION: &str = "settings-token-saver";
const ROUTING_SECTION: &str = "settings-routing";

/// Every section the page renders.
const SECTIONS: [&str; 4] = [
    SECURITY_SECTION,
    ACCESS_SECTION,
    TOKEN_SAVER_SECTION,
    ROUTING_SECTION,
];

/// The whole number a numeric field carries: `None` when the text does not parse.
///
/// `input_type="number"` keeps keyboards numeric but still receives pasted text, and a value
/// the store would refuse must not ride along with the switches that share the save.
fn parse_numeric<T: std::str::FromStr>(raw: &str) -> Option<T> {
    raw.trim().parse::<T>().ok()
}

/// The write the Security card sends.
fn security_patch(require_api_key: bool) -> SettingsPatch {
    SettingsPatch {
        require_api_key: Some(require_api_key),
        ..SettingsPatch::default()
    }
}

/// The write the Access card sends: the dashboard tunnel and the outbound proxy triple.
fn access_patch(tunnel: bool, proxy: bool, proxy_url: String, no_proxy: String) -> SettingsPatch {
    SettingsPatch {
        tunnel_dashboard_access: Some(tunnel),
        outbound_proxy_enabled: Some(proxy),
        outbound_proxy_url: Some(proxy_url),
        outbound_no_proxy: Some(no_proxy),
        ..SettingsPatch::default()
    }
}

/// The write the Token saver card sends: the switch pair and the two numerics.
fn token_saver_patch(
    pxpipe: bool,
    auto_install: bool,
    min_chars: u64,
    timeout_ms: u64,
) -> SettingsPatch {
    SettingsPatch {
        pxpipe_enabled: Some(pxpipe),
        pxpipe_auto_install: Some(auto_install),
        pxpipe_min_chars: Some(min_chars),
        pxpipe_timeout_ms: Some(timeout_ms),
        ..SettingsPatch::default()
    }
}

/// The write the Routing card sends. A scalar the router never reported stays absent: the
/// store sets every key that arrives, and sending a value the page did not see would
/// rewrite a setting the operator was never shown.
fn routing_patch(
    fallback: Option<String>,
    sticky: Option<u32>,
    combo: Option<String>,
    combo_sticky: Option<u32>,
) -> SettingsPatch {
    SettingsPatch {
        fallback_strategy: fallback,
        sticky_round_robin_limit: sticky,
        combo_strategy: combo,
        combo_sticky_round_robin_limit: combo_sticky,
        ..SettingsPatch::default()
    }
}

#[component]
pub fn Settings() -> impl IntoView {
    let (settings, set_settings) = signal(Hydrate::<SettingsView>::Loading);
    let reload = move || {
        set_settings.set(Hydrate::Loading);
        load("/api/settings", set_settings);
    };
    reload();

    view! {
        <PageHeader title=t!("nav.settings") description=t!("settings.description") />

        <PageBody>
            <AppearanceCard />

            <Panel
                state=settings
                on_retry=Callback::new(move |()| reload())
                children=move |data: SettingsView| {
                    view! {
                        <div class="grid gap-4 xl:grid-cols-2">
                            <div class="space-y-4">
                                <section id=SECURITY_SECTION>
                                    <SecurityCard data=data.clone() reload=reload />
                                </section>
                                <section id=ACCESS_SECTION>
                                    <AccessCard data=data.clone() reload=reload />
                                </section>
                                <section id=TOKEN_SAVER_SECTION>
                                    <TokenSaverCard data=data.clone() reload=reload />
                                </section>
                            </div>
                            <div class="space-y-4">
                                <section id=ROUTING_SECTION>
                                    <RoutingCard data=data.clone() reload=reload />
                                </section>
                                <ApiKeysCard />
                            </div>
                        </div>
                    }
                }
            />

            <MigrateCard />
        </PageBody>
    }
}

/// Whatever went wrong with a card's last save, in the server's words.
#[component]
fn SaveError(save: ReadSignal<Save>) -> impl IntoView {
    view! {
        {move || {
            save.get()
                .failure()
                .map(|error| view! { <ErrorNote message=error.message() /> })
        }}
    }
}

/// The footer row every section card ends with: the save hint and the one action that
/// sends the card's own fields.
#[component]
fn SaveFooter(
    save: ReadSignal<Save>,
    /// Extra conditions, beyond a save already in flight, that hold the button.
    holds: Signal<bool>,
    on_save: Callback<()>,
) -> impl IntoView {
    view! {
        <CardFooter>
            <p class="text-xs text-muted-foreground">{t!("settings.save_hint")}</p>
            <Button
                label=t!("settings.save")
                size=ButtonSize::Sm
                disabled=Signal::derive(move || save.get().is_saving() || holds.get())
                busy=Signal::derive(move || save.get().is_saving())
                on_click=on_save
            />
        </CardFooter>
    }
}

/// Request authentication: the one switch that gates `/v1` on a managed API key.
#[component]
fn SecurityCard(
    data: SettingsView,
    reload: impl Fn() + Copy + 'static + Send + Sync,
) -> impl IntoView {
    let (require_api_key, set_require_api_key) = signal(data.require_api_key);
    let (save, set_save) = signal(Save::Idle);

    let save_fields = move || {
        if save.get().is_saving() {
            return;
        }
        let Ok(body) = encode(&security_patch(require_api_key.get())) else {
            return;
        };
        submit(
            set_save,
            move || async move { put("/api/settings", &body).await },
            move |_| reload(),
        );
    };

    view! {
        <Card>
            <CardHeader>
                <div class="space-y-1">
                    <CardTitle>"Security"</CardTitle>
                    <CardDescription>"Request authentication on the model endpoints."</CardDescription>
                </div>
            </CardHeader>
            <CardContent class="space-y-3">
                <SwitchRow
                    label=t!("settings.require_api_key")
                    description=t!("settings.require_api_key_hint")
                    checked=require_api_key
                    set=set_require_api_key
                />
                <SaveError save=save />
            </CardContent>
            <SaveFooter
                save=save
                holds=Signal::derive(|| false)
                on_save=Callback::new(move |()| save_fields())
            />
        </Card>
    }
}

/// Access paths: the dashboard tunnel, and the outbound proxy a provider connection
/// dials through.
#[component]
fn AccessCard(
    data: SettingsView,
    reload: impl Fn() + Copy + 'static + Send + Sync,
) -> impl IntoView {
    let (tunnel, set_tunnel) = signal(data.tunnel_dashboard_access);
    let (proxy, set_proxy) = signal(data.outbound_proxy_enabled);
    let (proxy_url, set_proxy_url) = signal(data.outbound_proxy_url);
    let (no_proxy, set_no_proxy) = signal(data.outbound_no_proxy);
    let (save, set_save) = signal(Save::Idle);

    let save_fields = move || {
        if save.get().is_saving() {
            return;
        }
        let Ok(body) = encode(&access_patch(
            tunnel.get(),
            proxy.get(),
            proxy_url.get().trim().to_owned(),
            no_proxy.get().trim().to_owned(),
        )) else {
            return;
        };
        submit(
            set_save,
            move || async move { put("/api/settings", &body).await },
            move |_| reload(),
        );
    };

    view! {
        <Card>
            <CardHeader>
                <div class="space-y-1">
                    <CardTitle>"Access"</CardTitle>
                    <CardDescription>
                        "How the dashboard and provider traffic reach this router."
                    </CardDescription>
                </div>
            </CardHeader>
            <CardContent class="space-y-3">
                <div class="space-y-1">
                    <SwitchRow
                        label=t!("settings.tunnel_dashboard")
                        description=t!("settings.tunnel_dashboard_hint")
                        checked=tunnel
                        set=set_tunnel
                    />
                    <Separator />
                    <SwitchRow
                        label=t!("settings.outbound_proxy")
                        description=t!("settings.outbound_proxy_hint")
                        checked=proxy
                        set=set_proxy
                    />
                </div>
                <div class="grid gap-3 sm:grid-cols-2">
                    <Field
                        label="Proxy URL"
                        description="Where provider traffic is routed instead of connecting directly."
                    >
                        <Input
                            value=Signal::derive(move || proxy_url.get())
                            on_input=Callback::new(move |value| set_proxy_url.set(value))
                            placeholder="http://proxy:8080"
                            autocomplete="off"
                            class="font-mono text-xs"
                        />
                    </Field>
                    <Field
                        label="No-proxy hosts"
                        description="Hosts that bypass the proxy, comma separated."
                    >
                        <Input
                            value=Signal::derive(move || no_proxy.get())
                            on_input=Callback::new(move |value| set_no_proxy.set(value))
                            placeholder="localhost,127.0.0.1"
                            autocomplete="off"
                            class="font-mono text-xs"
                        />
                    </Field>
                </div>
                <Alert variant=AlertVariant::Info>
                    <AlertTitle>{t!("settings.sso_elsewhere_title")}</AlertTitle>
                    <AlertDescription>
                        <a
                            href="/dashboard/sso"
                            class="inline-flex items-center gap-1 text-foreground underline-offset-4 hover:underline"
                        >
                            {t!("nav.sso")}
                            <Icon name=IconName::ChevronRight class="size-3.5" />
                        </a>
                        " · "
                        {t!("settings.sso_elsewhere_body")}
                    </AlertDescription>
                </Alert>
                <SaveError save=save />
            </CardContent>
            <SaveFooter
                save=save
                holds=Signal::derive(|| false)
                on_save=Callback::new(move |()| save_fields())
            />
        </Card>
    }
}

/// The token saver: prompt compression, its install behaviour, and its two thresholds.
#[component]
fn TokenSaverCard(
    data: SettingsView,
    reload: impl Fn() + Copy + 'static + Send + Sync,
) -> impl IntoView {
    let (pxpipe, set_pxpipe) = signal(data.pxpipe_enabled);
    let (auto_install, set_auto_install) = signal(data.pxpipe_auto_install);
    let (min_chars, set_min_chars) = signal(data.pxpipe_min_chars.to_string());
    let (timeout_ms, set_timeout_ms) = signal(data.pxpipe_timeout_ms.to_string());
    let (save, set_save) = signal(Save::Idle);

    // Parsed at save time, so a refused value never rides along with the switches.
    let numbers = Memo::new(move |_| {
        (
            parse_numeric::<u64>(&min_chars.get()),
            parse_numeric::<u64>(&timeout_ms.get()),
        )
    });
    let numbers_valid = Memo::new(move |_| {
        let (min_chars, timeout_ms) = numbers.get();
        min_chars.is_some() && timeout_ms.is_some()
    });

    let save_fields = move || {
        if save.get().is_saving() {
            return;
        }
        let (min_chars_value, timeout_ms_value) = numbers.get_untracked();
        let (Some(min_chars_value), Some(timeout_ms_value)) = (min_chars_value, timeout_ms_value)
        else {
            return;
        };
        let Ok(body) = encode(&token_saver_patch(
            pxpipe.get(),
            auto_install.get(),
            min_chars_value,
            timeout_ms_value,
        )) else {
            return;
        };
        submit(
            set_save,
            move || async move { put("/api/settings", &body).await },
            move |_| reload(),
        );
    };

    view! {
        <Card>
            <CardHeader>
                <div class="space-y-1">
                    <CardTitle>"Token saver"</CardTitle>
                    <CardDescription>
                        "Prompt compression before a request reaches a provider."
                    </CardDescription>
                </div>
            </CardHeader>
            <CardContent class="space-y-3">
                <div class="space-y-1">
                    <SwitchRow
                        label=t!("settings.pxpipe")
                        description=t!("settings.pxpipe_hint")
                        checked=pxpipe
                        set=set_pxpipe
                    />
                    <Separator />
                    <SwitchRow
                        label="Auto-install"
                        description="Install the pxpipe helper on demand when a request needs it."
                        checked=auto_install
                        set=set_auto_install
                    />
                </div>
                <div class="grid gap-3 sm:grid-cols-2">
                    <Field
                        label="Minimum characters"
                        description="Prompts shorter than this pass through uncompressed."
                    >
                        <Input
                            input_type="number"
                            value=Signal::derive(move || min_chars.get())
                            on_input=Callback::new(move |value| set_min_chars.set(value))
                            invalid=Signal::derive(move || numbers.get().0.is_none())
                            autocomplete="off"
                        />
                    </Field>
                    <Field
                        label="Timeout (ms)"
                        description="Give up on compression after this many milliseconds."
                    >
                        <Input
                            input_type="number"
                            value=Signal::derive(move || timeout_ms.get())
                            on_input=Callback::new(move |value| set_timeout_ms.set(value))
                            invalid=Signal::derive(move || numbers.get().1.is_none())
                            autocomplete="off"
                        />
                    </Field>
                </div>
                <SaveError save=save />
            </CardContent>
            <SaveFooter
                save=save
                holds=Signal::derive(move || !numbers_valid.get())
                on_save=Callback::new(move |()| save_fields())
            />
        </Card>
    }
}

/// The two account-level fallback strategies the store documents: `fill-first` (the
/// default) and `round-robin`.
fn fallback_options() -> Vec<(String, String)> {
    vec![
        ("fill-first".to_owned(), "Fill first".to_owned()),
        ("round-robin".to_owned(), "Round-robin".to_owned()),
    ]
}

/// Routing: the account-level fallback pair and the combo-level pair, plus a pointer to
/// the per-combo overrides the combos page owns.
#[component]
fn RoutingCard(
    data: SettingsView,
    reload: impl Fn() + Copy + 'static + Send + Sync,
) -> impl IntoView {
    // Seeded from what the router reported. A router whose /api/settings predates the
    // writable scalars reports none of them: the controls then stay idle with a note,
    // because a save must not send a value the page never saw -- the store sets every
    // key that arrives, and a guessed default would silently rewrite a limit.
    let reported = data.fallback_strategy.is_some()
        && data.sticky_round_robin_limit.is_some()
        && data.combo_strategy.is_some()
        && data.combo_sticky_round_robin_limit.is_some();
    let (fallback, set_fallback) = signal(data.fallback_strategy.unwrap_or_default());
    let (sticky, set_sticky) = signal(
        data.sticky_round_robin_limit
            .map_or(String::new(), |limit| limit.to_string()),
    );
    let (combo, set_combo) = signal(data.combo_strategy.unwrap_or_default());
    let (combo_sticky, set_combo_sticky) = signal(
        data.combo_sticky_round_robin_limit
            .map_or(String::new(), |limit| limit.to_string()),
    );
    let (save, set_save) = signal(Save::Idle);

    let numbers = Memo::new(move |_| {
        (
            parse_numeric::<u32>(&sticky.get()),
            parse_numeric::<u32>(&combo_sticky.get()),
        )
    });
    let numbers_valid = Memo::new(move |_| {
        let (sticky, combo_sticky) = numbers.get();
        sticky.is_some() && combo_sticky.is_some()
    });

    let save_fields = move || {
        if save.get().is_saving() {
            return;
        }
        let (sticky_value, combo_sticky_value) = numbers.get_untracked();
        let (Some(sticky_value), Some(combo_sticky_value)) = (sticky_value, combo_sticky_value)
        else {
            return;
        };
        let Ok(body) = encode(&routing_patch(
            Some(fallback.get()),
            Some(sticky_value),
            Some(combo.get()),
            Some(combo_sticky_value),
        )) else {
            return;
        };
        submit(
            set_save,
            move || async move { put("/api/settings", &body).await },
            move |_| reload(),
        );
    };

    view! {
        <Card>
            <CardHeader>
                <div class="space-y-1">
                    <CardTitle>"Routing"</CardTitle>
                    <CardDescription>"How requests pick among accounts and models."</CardDescription>
                </div>
            </CardHeader>
            <CardContent class="space-y-3">
                <div class="grid gap-3 sm:grid-cols-2">
                    <Field
                        label="Fallback strategy"
                        description="How the router picks among an account's keys for one model."
                    >
                        <Select
                            value=Signal::derive(move || fallback.get())
                            options=Signal::derive(fallback_options)
                            on_change=Callback::new(move |picked| set_fallback.set(picked))
                            aria_label="Fallback strategy"
                            disabled=Signal::derive(move || !reported)
                        />
                    </Field>
                    <Field
                        label="Sticky round-robin limit"
                        description="Requests to keep on one account before rotating."
                    >
                        <Input
                            input_type="number"
                            value=Signal::derive(move || sticky.get())
                            on_input=Callback::new(move |value| set_sticky.set(value))
                            invalid=Signal::derive(move || numbers.get().0.is_none())
                            autocomplete="off"
                            disabled=Signal::derive(move || !reported)
                        />
                    </Field>
                    <Field label="Combo strategy" description="How a combo picks among its models.">
                        <Select
                            value=Signal::derive(move || combo.get())
                            options=Signal::derive(combo_strategy_options)
                            on_change=Callback::new(move |picked| set_combo.set(picked))
                            aria_label="Combo strategy"
                            disabled=Signal::derive(move || !reported)
                        />
                    </Field>
                    <Field
                        label="Combo sticky limit"
                        description="Requests to keep on one combo model before rotating."
                    >
                        <Input
                            input_type="number"
                            value=Signal::derive(move || combo_sticky.get())
                            on_input=Callback::new(move |value| set_combo_sticky.set(value))
                            invalid=Signal::derive(move || numbers.get().1.is_none())
                            autocomplete="off"
                            disabled=Signal::derive(move || !reported)
                        />
                    </Field>
                </div>
                <p class="text-xs leading-relaxed text-muted-foreground">
                    "Per-combo overrides live on the "
                    <a
                        href="/dashboard/combos"
                        class="text-foreground underline-offset-4 hover:underline"
                    >
                        {t!("nav.combos")}
                    </a>
                    " page, one strategy per combo."
                </p>
                {(!reported).then(|| {
                    view! {
                        <p class="flex items-center gap-1.5 text-xs text-warning">
                            <Icon name=IconName::Info class="size-3.5" />
                            "These values are not reported by the connected router; editing is unavailable."
                        </p>
                    }
                })}
                <SaveError save=save />
            </CardContent>
            <SaveFooter
                save=save
                holds=Signal::derive(move || !reported || !numbers_valid.get())
                on_save=Callback::new(move |()| save_fields())
            />
        </Card>
    }
}

/// Where the keys the Security card's gate accepts are created and revoked.
#[component]
fn ApiKeysCard() -> impl IntoView {
    view! {
        <Card>
            <CardHeader>
                <CardTitle>{t!("settings.api_keys")}</CardTitle>
            </CardHeader>
            <CardContent class="space-y-2">
                <p class="text-[0.8125rem] leading-relaxed text-muted-foreground">
                    {t!("settings.api_keys_body")}
                </p>
                <a
                    href="/dashboard/keys"
                    class=crate::ui::button_class(ButtonVariant::Outline, ButtonSize::Sm)
                >
                    <Icon name=IconName::Key class="size-4" />
                    {t!("nav.keys")}
                </a>
            </CardContent>
        </Card>
    }
}

/// The theme picker, as three mutually exclusive options rather than a cycle button.
#[component]
fn AppearanceCard() -> impl IntoView {
    let theme = use_theme();

    // Literal keys, not a table of `&str` looked up later: `t!` takes a literal so the key scanner can
    // find it, and a key built from a variable would be invisible to it and left untranslated.
    let options = [
        (Selection::System, IconName::Monitor, t!("theme.system")),
        (Selection::Light, IconName::Sun, t!("theme.light")),
        (Selection::Dark, IconName::Moon, t!("theme.dark")),
    ];

    view! {
        <Card>
            <CardHeader>
                <div class="space-y-1">
                    <CardTitle>{t!("settings.appearance")}</CardTitle>
                    <CardDescription>{t!("settings.appearance_hint")}</CardDescription>
                </div>
            </CardHeader>
            <CardContent>
                <div
                    role="radiogroup"
                    aria-label=t!("theme.label")
                    class="inline-flex items-center gap-0.5 rounded-lg border border-border \
                           bg-muted/50 p-0.5"
                >
                    {options
                        .into_iter()
                        .map(|(choice, icon, label)| {
                            view! {
                                <button
                                    type="button"
                                    role="radio"
                                    class="inline-flex items-center gap-1.5 rounded-[6px] px-3 py-1.5 \
                                           text-[0.8125rem] font-medium outline-none transition-colors \
                                           focus-visible:ring-[3px] focus-visible:ring-ring/50"
                                    class=("bg-background text-foreground shadow-xs", move || {
                                        theme.selection.get() == choice
                                    })
                                    class=("text-muted-foreground hover:text-foreground", move || {
                                        theme.selection.get() != choice
                                    })
                                    aria-checked=move || (theme.selection.get() == choice).to_string()
                                    on:click=move |_| theme.set(choice)
                                >
                                    <Icon name=icon class="size-3.5" />
                                    {label}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            </CardContent>
        </Card>
    }
}

/// A labelled switch with a sentence explaining what flipping it does.
///
/// The whole row is the label, so the text is a click target. A switch whose only hit area is the 36px
/// track is a switch people miss.
#[component]
fn SwitchRow(
    #[prop(into)] label: String,
    #[prop(into)] description: String,
    checked: ReadSignal<bool>,
    set: WriteSignal<bool>,
) -> impl IntoView {
    // The switch's accessible name is a second copy: the visible label is moved into the tree below, and
    // `view!` cannot read the same `String` twice.
    let switch_name = label.clone();

    view! {
        <div class="flex items-start justify-between gap-4 py-2.5">
            <div class="min-w-0 space-y-0.5">
                <p class="text-[0.8125rem] font-medium text-foreground">{label}</p>
                <p class="text-xs leading-relaxed text-muted-foreground">{description}</p>
            </div>
            <Switch
                checked=Signal::derive(move || checked.get())
                on_change=Callback::new(move |next| set.set(next))
                aria_label=switch_name
            />
        </div>
    }
}

/// The import response.
///
/// The counts sit under `report`, not at the top level. Flattening them here would compile and deserialize
/// fine -- `serde(default)` fills every missing field -- and then report "0 connections" after an import that
/// actually moved two, which is the failure mode this dashboard's API layer exists to prevent.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrateResponse {
    #[serde(default)]
    ok: bool,
    /// Present only on failure.
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    report: MigrateReport,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrateReport {
    #[serde(default)]
    source: String,
    #[serde(default)]
    connections_imported: u64,
    #[serde(default)]
    combos_imported: u64,
    #[serde(default)]
    proxy_pools_imported: u64,
    /// Per-record problems that did not abort the import, such as API keys that cannot be re-derived.
    /// Surfaced because an import that silently skipped credentials looks complete.
    #[serde(default)]
    warnings: Vec<String>,
}

#[component]
fn MigrateCard() -> impl IntoView {
    let (data_dir, set_data_dir) = signal(String::new());
    let (dry_run, set_dry_run) = signal(true);
    let (save, set_save) = signal(Save::Idle);
    let (report, set_report) = signal(None::<MigrateResponse>);

    let run = move || {
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body {
            #[serde(skip_serializing_if = "Option::is_none")]
            data_dir: Option<String>,
            dry_run: bool,
        }
        let dir = data_dir.get();
        let body = Body {
            data_dir: if dir.trim().is_empty() {
                None
            } else {
                Some(dir)
            },
            dry_run: dry_run.get(),
        };
        let Ok(encoded) = encode(&body) else {
            return;
        };
        set_report.set(None);
        submit(
            set_save,
            move || async move { post("/api/migrate/legacy", &encoded).await },
            move |body: String| {
                if let Ok(parsed) = serde_json::from_str::<MigrateResponse>(&body) {
                    set_report.set(Some(parsed));
                } else {
                    set_report.set(Some(MigrateResponse {
                        ok: false,
                        message: body,
                        ..MigrateResponse::default()
                    }));
                }
            },
        );
    };

    view! {
        <Card>
            <CardHeader>
                <div class="space-y-1">
                    <CardTitle>{t!("settings.migrate")}</CardTitle>
                    <CardDescription>{t!("settings.migrate_help")}</CardDescription>
                </div>
            </CardHeader>
            <CardContent class="space-y-3">
                <Field
                    label=t!("settings.migrate_dir")
                    description=t!("settings.migrate_dir_hint")
                >
                    <Input
                        value=Signal::derive(move || data_dir.get())
                        on_input=Callback::new(move |value| set_data_dir.set(value))
                        placeholder=t!("settings.migrate_dir_placeholder")
                    />
                </Field>

                <Checkbox
                    checked=Signal::derive(move || dry_run.get())
                    on_change=Callback::new(move |next| set_dry_run.set(next))
                    label=t!("settings.migrate_dry_run")
                />

                {move || {
                    save.get()
                        .failure()
                        .map(|error| view! { <ErrorNote message=error.message() /> })
                }}

                {move || {
                    report.get().map(|report| {
                        let success = report.ok && report.error.is_empty();
                        let summary = if success {
                            let head = if report.message.is_empty() {
                                t!("settings.migrate_ok")
                            } else {
                                report.message.clone()
                            };
                            let mut summary = format!(
                                "{head} · {} {} · {} {} · {} {}",
                                report.report.connections_imported,
                                t!("settings.migrate_connections"),
                                report.report.proxy_pools_imported,
                                t!("settings.migrate_pools"),
                                report.report.combos_imported,
                                t!("settings.migrate_combos"),
                            );
                            // Where the data came from. Worth showing: discovery searches several
                            // locations, so "which install did it read" is not obvious from the counts.
                            if !report.report.source.is_empty() {
                                summary.push_str(" · ");
                                summary.push_str(&report.report.source);
                            }
                            if !report.report.warnings.is_empty() {
                                summary.push_str(" · ");
                                summary.push_str(&report.report.warnings.join("; "));
                            }
                            summary
                        } else {
                            let detail = if !report.message.is_empty() {
                                report.message
                            } else if !report.error.is_empty() {
                                report.error
                            } else {
                                t!("settings.migrate_failed")
                            };
                            detail
                        };
                        view! {
                            <Alert variant=if success {
                                AlertVariant::Info
                            } else {
                                AlertVariant::Destructive
                            }>
                                <AlertDescription>
                                    <p class="whitespace-pre-wrap break-words">{summary}</p>
                                </AlertDescription>
                            </Alert>
                        }
                    })
                }}
            </CardContent>
            <div class="flex items-center justify-between gap-3 border-t border-border bg-muted/30 px-5 py-3">
                <p class="text-xs text-muted-foreground">{t!("settings.migrate_warning")}</p>
                <Button
                    label=t!("settings.migrate_run")
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    disabled=Signal::derive(move || save.get().is_saving())
                    busy=Signal::derive(move || save.get().is_saving())
                    on_click=Callback::new(move |()| run())
                />
            </div>
        </Card>
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MigrateResponse, SECTIONS, access_patch, parse_numeric, routing_patch, security_patch,
        token_saver_patch,
    };
    use crate::api::encode;

    #[test]
    fn the_page_renders_four_distinct_sections() {
        // Each section carries its own card and its own id; a duplicate or a stray count
        // would make two sections indistinguishable to the QA tooling that targets them.
        assert_eq!(SECTIONS.len(), 4);
        let unique: std::collections::BTreeSet<&str> = SECTIONS.into_iter().collect();
        assert_eq!(unique.len(), SECTIONS.len());
    }

    /// The exact bodies `PUT /api/settings` receives from each section's save. Pinned as
    /// literals because the names are the state service's: a snake_case name would
    /// deserialize to `None` server-side and the write would silently never land.
    #[test]
    fn the_security_save_sends_only_the_api_key_gate() {
        let body = encode(&security_patch(true)).expect("encodes");
        assert_eq!(body, r#"{"requireApiKey":true}"#);
    }

    #[test]
    fn the_access_save_sends_only_its_own_fields() {
        let body = encode(&access_patch(
            true,
            false,
            "http://proxy:8080".to_owned(),
            "localhost".to_owned(),
        ))
        .expect("encodes");
        assert_eq!(
            body,
            r#"{"tunnelDashboardAccess":true,"outboundProxyEnabled":false,"outboundProxyUrl":"http://proxy:8080","outboundNoProxy":"localhost"}"#
        );
    }

    #[test]
    fn the_token_saver_save_sends_its_four_fields() {
        let body = encode(&token_saver_patch(true, false, 25_000, 15_000)).expect("encodes");
        assert_eq!(
            body,
            r#"{"pxpipeEnabled":true,"pxpipeAutoInstall":false,"pxpipeMinChars":25000,"pxpipeTimeoutMs":15000}"#
        );
    }

    #[test]
    fn the_routing_save_sends_only_the_scalars_it_saw() {
        let body = encode(&routing_patch(
            Some("fill-first".to_owned()),
            Some(3),
            Some("fallback".to_owned()),
            Some(1),
        ))
        .expect("encodes");
        assert_eq!(
            body,
            r#"{"fallbackStrategy":"fill-first","stickyRoundRobinLimit":3,"comboStrategy":"fallback","comboStickyRoundRobinLimit":1}"#
        );

        // A router that reported none of the scalars sends nothing: absence must not
        // become a zero, which the store would store as the new limit.
        let body = encode(&routing_patch(None, None, None, None)).expect("encodes");
        assert_eq!(body, "{}");
    }

    #[test]
    fn the_settings_saves_never_carry_an_sso_field() {
        // The store treats a present key as "set this"; a save from these cards that
        // carried an SSO field would rewrite an identity-provider configuration the
        // cards never read. The overrides map belongs to the combos page for the same
        // reason.
        let bodies = [
            encode(&security_patch(false)).expect("encodes"),
            encode(&access_patch(false, false, String::new(), String::new())).expect("encodes"),
            encode(&token_saver_patch(false, true, 1, 1)).expect("encodes"),
            encode(&routing_patch(None, None, None, None)).expect("encodes"),
        ];
        for body in bodies {
            assert!(!body.contains("oidc"), "{body}");
            assert!(!body.contains("saml"), "{body}");
            assert!(!body.contains("comboStrategies"), "{body}");
        }
    }

    #[test]
    fn a_numeric_field_refuses_text_that_is_not_a_whole_number() {
        assert_eq!(parse_numeric::<u64>("25000"), Some(25_000));
        assert_eq!(parse_numeric::<u64>(" 3 "), Some(3));
        assert_eq!(parse_numeric::<u32>(""), None);
        assert_eq!(parse_numeric::<u32>("soon"), None);
        assert_eq!(parse_numeric::<u64>("-1"), None);
    }

    /// The exact body `POST /api/migrate/legacy` returns, captured from a running router.
    ///
    /// Pinned as a literal because the counts are nested under `report`: a flat struct would deserialize this
    /// without error and render "0 connections" after importing two.
    const LIVE_RESPONSE: &str = r#"{
        "dryRun": true,
        "ok": true,
        "report": {
            "apiKeysFound": 1,
            "apiKeysImported": 0,
            "combosFound": 0,
            "combosImported": 0,
            "connectionsFound": 2,
            "connectionsImported": 2,
            "format": "sqlite",
            "proxyPoolsFound": 0,
            "proxyPoolsImported": 0,
            "settingsImported": false,
            "source": "/root/.9router/db/data.sqlite",
            "warnings": ["1 API key(s) found but not imported."]
        }
    }"#;

    #[test]
    fn the_live_response_decodes_with_its_counts() {
        let parsed: MigrateResponse =
            serde_json::from_str(LIVE_RESPONSE).expect("the live body must decode");
        assert!(parsed.ok);
        assert_eq!(parsed.report.connections_imported, 2);
        assert_eq!(parsed.report.source, "/root/.9router/db/data.sqlite");
        assert_eq!(parsed.report.warnings.len(), 1);
    }

    #[test]
    fn a_failure_body_is_not_read_as_success() {
        let body =
            r#"{"ok": false, "error": "no_legacy_installation", "message": "nothing found"}"#;
        let parsed: MigrateResponse = serde_json::from_str(body).expect("decodes");
        assert!(!parsed.ok);
        assert_eq!(parsed.error, "no_legacy_installation");
        assert_eq!(parsed.report.connections_imported, 0);
    }
}
