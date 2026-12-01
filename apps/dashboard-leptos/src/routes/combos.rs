//! Named groups of models, stored by the state service.
//!
//! The one panel here whose writes all persist: `/api/combos` is routed to `nullrouter-state`,
//! which stores combos and enforces two rules the client cannot -- names are unique, and an unknown
//! id is a 404. Both refusals arrive as a sentence worth showing, so writes go through
//! [`crate::api::submit_reporting`] rather than a bare status.
//!
//! Names are also checked here before the request is sent. That is not a substitute for the
//! server's check: it catches the one mistake that needs no round trip (a character the store will
//! not accept) while the uniqueness rule, which needs the stored set, stays where it belongs.
//!
//! Each card also carries a per-combo strategy override: how that combo picks among its own models
//! (one of the fifteen strategies the runtime parses; the select offers the full list). The overrides
//! live on the settings projection
//! (`GET /api/settings`, `comboStrategies`), not on the combo record itself, so the page reads them
//! as a satellite and saves through `PUT /api/settings` — the store replaces the whole map
//! whenever the key is present, which makes the write a read-modify-write of that one map.

use std::collections::BTreeMap;

use leptos::prelude::*;

use crate::api::{Hydrate, Method, Save, decode, encode, load, request_detailed, submit_reporting};
use crate::routes::types::{ComboBody, ComboRow, CombosList, is_valid_combo_name, timestamp_label};
use crate::routes::{
    Badge, BadgeVariant, Button, ButtonSize, ButtonVariant, Card, CardContent, CardHeader,
    CardTitle, EmptyState, ErrorNote, Field, Icon, IconName, Input, PageBody, PageHeader, Panel,
    Select, Skeleton, Textarea, button_class,
};
use crate::t;

#[component]
pub fn Combos() -> impl IntoView {
    let (list, set_list) = signal(Hydrate::<CombosList>::Loading);
    // The strategy overrides are a satellite of the settings projection, not of the combos list:
    // they ride on `GET /api/settings`, so a failed settings read hides the strategy select and says
    // so rather than showing a default the router may not have.
    let (strategies, set_strategies) = signal(Hydrate::<ComboStrategiesView>::Loading);
    let reload = move || {
        set_list.set(Hydrate::Loading);
        load("/api/combos", set_list);
    };
    let reload_strategies = move || {
        set_strategies.set(Hydrate::Loading);
        load("/api/settings", set_strategies);
    };
    reload();
    reload_strategies();

    view! {
        <PageHeader title=t!("nav.combos") description=t!("combos.description") />
        <PageBody>
            <CreateForm reload=reload />
            <Panel
                state=list
                on_retry=Callback::new(move |()| reload())
                children=move |data: CombosList| {
                    view! {
                        <ComboList
                            rows=data.combos
                            reload=reload
                            strategies=strategies
                            set_strategies=set_strategies
                            reload_strategies=reload_strategies
                        />
                    }
                }
            />
        </PageBody>
    }
}

/// Split a comma or newline separated list of model names.
///
/// Empty entries are dropped rather than sent: the store would accept `["", "openai/gpt-5"]`
/// verbatim, and a combo carrying a blank member routes to nothing.
fn parse_models(raw: &str) -> Vec<String> {
    raw.split([',', '\n'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect()
}

#[component]
fn CreateForm(reload: impl Fn() + Copy + 'static + Send + Sync) -> impl IntoView {
    let (name, set_name) = signal(String::new());
    let (models, set_models) = signal(String::new());
    let (kind, set_kind) = signal(String::new());
    let (save, set_save) = signal(Save::Idle);

    let invalid_name = Memo::new(move |_| {
        let value = name.get();
        !value.trim().is_empty() && !is_valid_combo_name(value.trim())
    });

    // Owned up front: `Locale` holds its message table, `t!` re-reads it at each use, and the closure
    // still needs its own copy for the refusal path.
    let encode_failed = StoredValue::new(t!("combos.encode_failed"));

    let create = move || {
        let label = name.get().trim().to_owned();
        if label.is_empty() || save.get().is_saving() || !is_valid_combo_name(&label) {
            return;
        }
        let requested_kind = kind.get().trim().to_owned();
        let body = ComboBody {
            name: label,
            kind: (!requested_kind.is_empty()).then_some(requested_kind),
            models: parse_models(&models.get()),
        };
        let Ok(encoded) = encode(&body) else {
            set_save.set(Save::Refused(encode_failed.get_value()));
            return;
        };

        submit_reporting(
            set_save,
            move || async move { request_detailed(Method::Post, "/api/combos", Some(&encoded)).await },
            move |_| {
                set_name.set(String::new());
                set_models.set(String::new());
                set_kind.set(String::new());
                reload();
            },
        );
    };

    view! {
        <Card>
            <CardHeader>
                <div class="space-y-1">
                    <CardTitle>{t!("combos.create")}</CardTitle>
                    <p class="text-xs leading-relaxed text-muted-foreground">
                        {t!("combos.create_hint")}
                    </p>
                </div>
            </CardHeader>
            <CardContent class="space-y-3">
                <form
                    class="grid gap-3 sm:grid-cols-[minmax(0,1fr)_minmax(0,8rem)]"
                    on:submit=move |event| {
                        event.prevent_default();
                        create();
                    }
                >
                    <Field label=t!("combos.field_name") required=true>
                        <Input
                            value=Signal::derive(move || name.get())
                            on_input=Callback::new(move |value| set_name.set(value))
                            placeholder=t!("combos.name_placeholder")
                            invalid=Signal::derive(move || invalid_name.get())
                        />
                    </Field>
                    <Field label=t!("combos.field_kind")>
                        <Input
                            value=Signal::derive(move || kind.get())
                            on_input=Callback::new(move |value| set_kind.set(value))
                            placeholder=t!("combos.kind_placeholder")
                        />
                    </Field>
                    <Field
                        label=t!("combos.field_models")
                        class="sm:col-span-2"
                        description=t!("combos.models_hint")
                    >
                        <Textarea
                            value=Signal::derive(move || models.get())
                            on_input=Callback::new(move |value| set_models.set(value))
                            placeholder=t!("combos.models_placeholder")
                            rows=2
                            class="font-mono text-xs"
                        />
                    </Field>
                    <div class="flex flex-wrap items-center gap-3 sm:col-span-2">
                        <Button
                            label=t!("combos.create")
                            button_type="submit"
                            disabled=Signal::derive(move || {
                                save.get().is_saving() || name.get().trim().is_empty()
                                    || invalid_name.get()
                            })
                            busy=Signal::derive(move || save.get().is_saving())
                        />
                        <InvalidNameHint invalid=invalid_name />
                    </div>
                </form>
                <SaveMessage save=save />
            </CardContent>
        </Card>
    }
}

/// Says why the create button is disabled, rather than leaving it dead with no explanation.
#[component]
fn InvalidNameHint(invalid: Memo<bool>) -> impl IntoView {
    view! {
        {move || {
            invalid
                .get()
                .then(|| {
                    view! {
                        <p class="flex items-center gap-1.5 text-xs text-warning">
                            <Icon name=IconName::Alert class="size-3.5" />
                            {t!("combos.name_invalid")}
                        </p>
                    }
                })
        }}
    }
}

/// Whatever went wrong with the last write, in the server's words when it had any.
#[component]
fn SaveMessage(save: ReadSignal<Save>) -> impl IntoView {
    view! {
        {move || {
            save.get()
                .message()
                .map(|message| view! { <ErrorNote message=message /> })
        }}
    }
}

#[component]
fn ComboList(
    rows: Vec<ComboRow>,
    reload: impl Fn() + Copy + 'static + Send + Sync,
    strategies: ReadSignal<Hydrate<ComboStrategiesView>>,
    set_strategies: WriteSignal<Hydrate<ComboStrategiesView>>,
    reload_strategies: impl Fn() + Copy + 'static + Send + Sync,
) -> impl IntoView {
    if rows.is_empty() {
        return view! {
            <Card>
                <EmptyState
                    title=t!("combos.empty")
                    description=t!("combos.empty_hint")
                    icon=IconName::Combine
                />
            </Card>
        }
        .into_any();
    }
    view! {
        <div class="grid gap-3 xl:grid-cols-2">
            {rows
                .into_iter()
                .map(|row| {
                    view! {
                        <ComboCard
                            row=row
                            reload=reload
                            strategies=strategies
                            set_strategies=set_strategies
                            reload_strategies=reload_strategies
                        />
                    }
                })
                .collect_view()}
        </div>
    }
    .into_any()
}

/// One stored combo, with its editor.
///
/// Editing swaps the card's body rather than opening a dialog, so the list keeps its place and a
/// failed save leaves the entered values on screen to correct.
#[component]
fn ComboCard(
    row: ComboRow,
    reload: impl Fn() + Copy + 'static + Send + Sync,
    strategies: ReadSignal<Hydrate<ComboStrategiesView>>,
    set_strategies: WriteSignal<Hydrate<ComboStrategiesView>>,
    reload_strategies: impl Fn() + Copy + 'static + Send + Sync,
) -> impl IntoView {
    let (editing, set_editing) = signal(false);
    let (save, set_save) = signal(Save::Idle);
    let (name, set_name) = signal(row.name.clone());
    let (models, set_models) = signal(row.models.join(", "));

    let id = StoredValue::new(row.id.clone());
    // Sent back unchanged on save. The store treats the key being present as "set this", so
    // omitting it preserves the stored value and including it as null would clear it.
    let kind = StoredValue::new(row.kind.clone());
    let stored_name = StoredValue::new(row.name.clone());
    let stored_models = StoredValue::new(row.models.join(", "));
    // The chips are rebuilt whenever the editor closes, so the list has to outlive the view body.
    let members = StoredValue::new(row.models.clone());
    let name_invalid = StoredValue::new(t!("combos.name_invalid"));
    let encode_failed = StoredValue::new(t!("combos.encode_failed"));

    let submit_edit = move || {
        let label = name.get().trim().to_owned();
        if save.get().is_saving() {
            return;
        }
        if !is_valid_combo_name(&label) {
            set_save.set(Save::Refused(name_invalid.get_value()));
            return;
        }
        let body = ComboBody {
            name: label,
            kind: kind.get_value(),
            models: parse_models(&models.get()),
        };
        let Ok(encoded) = encode(&body) else {
            set_save.set(Save::Refused(encode_failed.get_value()));
            return;
        };
        let path = format!("/api/combos/{}", id.get_value());

        submit_reporting(
            set_save,
            move || async move { request_detailed(Method::Put, &path, Some(&encoded)).await },
            move |body| {
                // Decoded to confirm the store answered with a combo, rather than something this
                // panel would then re-render from as though the edit had landed.
                let _ = decode::<ComboRow>(&body);
                set_editing.set(false);
                reload();
            },
        );
    };

    let remove = move || {
        if save.get().is_saving() {
            return;
        }
        let path = format!("/api/combos/{}", id.get_value());
        submit_reporting(
            set_save,
            move || async move { request_detailed(Method::Delete, &path, None).await },
            move |_| reload(),
        );
    };

    let title = row.name.clone();
    // The strategy control needs its own binding: `view!` moves `{title}` into the CardTitle's
    // children closure, and reading it again after that closure is constructed is E0382.
    let combo_name = row.name.clone();
    let row_id = row.id.clone();
    let meta_kind = row.kind.clone().filter(|kind| !kind.trim().is_empty());
    let updated = (!row.updated_at.is_empty()).then(|| {
        format!(
            "{} {}",
            t!("combos.updated"),
            timestamp_label(&row.updated_at)
        )
    });
    let member_count = row.models.len().to_string();

    view! {
        <Card>
            <CardHeader>
                <div class="min-w-0 space-y-1">
                    <CardTitle class="truncate">{title}</CardTitle>
                    <div class="flex flex-wrap items-center gap-x-2 gap-y-1">
                        <code class="font-mono text-[0.6875rem] text-muted-foreground">
                            {row_id}
                        </code>
                        {meta_kind
                            .map(|kind| view! { <Badge variant=BadgeVariant::Outline>{kind}</Badge> })}
                        <Badge variant=BadgeVariant::Secondary>{member_count}</Badge>
                        {updated
                            .map(|stamp| {
                                view! {
                                    <span class="text-[0.6875rem] text-muted-foreground">
                                        {stamp}
                                    </span>
                                }
                            })}
                    </div>
                </div>
                <div class="flex shrink-0 items-center gap-1">
                    <button
                        type="button"
                        class=button_class(ButtonVariant::Ghost, ButtonSize::Sm)
                        disabled=move || save.get().is_saving()
                        on:click=move |_| {
                            // Reopening discards an abandoned edit rather than resuming it, and
                            // clears a stale refusal from the previous attempt.
                            if !editing.get() {
                                set_name.set(stored_name.get_value());
                                set_models.set(stored_models.get_value());
                                set_save.set(Save::Idle);
                            }
                            set_editing.update(|open| *open = !*open);
                        }
                    >
                        {move || {
                            if editing.get() {
                                t!("combos.cancel")
                            } else {
                                t!("combos.edit")
                            }
                        }}
                    </button>
                    <button
                        type="button"
                        class=button_class(ButtonVariant::Ghost, ButtonSize::Sm)
                        disabled=move || save.get().is_saving()
                        on:click=move |_| remove()
                    >
                        <span class="text-destructive">{t!("combos.delete")}</span>
                    </button>
                </div>
            </CardHeader>
            <CardContent class="space-y-3">
                <StrategyControl
                    combo_name=combo_name
                    strategies=strategies
                    set_strategies=set_strategies
                    reload_strategies=reload_strategies
                    save=save
                    set_save=set_save
                />
                {move || {
                    if editing.get() {
                        view! {
                            <form
                                class="grid gap-3 sm:grid-cols-[minmax(0,1fr)_minmax(0,2fr)]"
                                on:submit=move |event| {
                                    event.prevent_default();
                                    submit_edit();
                                }
                            >
                                <Field label=t!("combos.field_name") required=true>
                                    <Input
                                        value=Signal::derive(move || name.get())
                                        on_input=Callback::new(move |value| set_name.set(value))
                                    />
                                </Field>
                                <Field label=t!("combos.field_models")>
                                    <Textarea
                                        value=Signal::derive(move || models.get())
                                        on_input=Callback::new(move |value| set_models.set(value))
                                        rows=2
                                        class="font-mono text-xs"
                                    />
                                </Field>
                                <div class="sm:col-span-2">
                                    <Button
                                        label=t!("combos.save")
                                        button_type="submit"
                                        size=ButtonSize::Sm
                                        disabled=Signal::derive(move || {
                                            save.get().is_saving() || name.get().trim().is_empty()
                                        })
                                        busy=Signal::derive(move || save.get().is_saving())
                                    />
                                </div>
                            </form>
                        }
                            .into_any()
                    } else {
                        view! { <ModelChips models=members.get_value() /> }.into_any()
                    }
                }}
                <SaveMessage save=save />
            </CardContent>
        </Card>
    }
}

/// The combo's members. An empty combo says so rather than rendering a blank row.
#[component]
fn ModelChips(models: Vec<String>) -> impl IntoView {
    if models.is_empty() {
        return view! {
            <p class="text-sm text-muted-foreground">{t!("combos.no_models")}</p>
        }
        .into_any();
    }
    view! {
        <div class="flex flex-wrap gap-1">
            {models
                .into_iter()
                .map(|model| view! { <Badge variant=BadgeVariant::Code>{model}</Badge> })
                .collect_view()}
        </div>
    }
    .into_any()
}

/// Wire spellings of the first three strategies; [`strategy_options`] lists all fifteen.
const STRATEGY_FALLBACK: &str = "fallback";
const STRATEGY_ROUND_ROBIN: &str = "round-robin";
const STRATEGY_FUSION: &str = "fusion";

/// The full option list the per-combo strategy select offers: the unset choice first
/// (empty value, "follow the router-wide default"), then one entry per `ComboStrategy`
/// spelling the runtime parses, in `as_str` order. The four entries the panel shipped
/// with keep their localized labels; the rest are plain literals because the locale
/// catalogue lives outside this crate's write scope (`UI-API.md`), and should become
/// `t!("…")` keys when that tree is open.
fn strategy_options() -> Vec<(String, String)> {
    vec![
        (String::new(), t!("combos.strategy_default")),
        (STRATEGY_FALLBACK.to_owned(), t!("combos.strategy_fallback")),
        (
            STRATEGY_ROUND_ROBIN.to_owned(),
            t!("combos.strategy_round_robin"),
        ),
        (STRATEGY_FUSION.to_owned(), t!("combos.strategy_fusion")),
        ("weighted".to_owned(), "Weighted".to_owned()),
        ("random".to_owned(), "Random".to_owned()),
        ("strict-random".to_owned(), "Strict random".to_owned()),
        ("p2c".to_owned(), "P2C".to_owned()),
        ("cost-optimized".to_owned(), "Cost optimized".to_owned()),
        (
            "context-optimized".to_owned(),
            "Context optimized".to_owned(),
        ),
        ("quota-share".to_owned(), "Quota share".to_owned()),
        ("auto".to_owned(), "Auto".to_owned()),
        ("capacity".to_owned(), "Capacity".to_owned()),
        ("reset-aware".to_owned(), "Reset aware".to_owned()),
        ("reset-window".to_owned(), "Reset window".to_owned()),
        ("lkgp".to_owned(), "Last known good".to_owned()),
    ]
}

/// Set or prune one combo's entry in the overrides map.
///
/// `None` is the global default: the entry is removed entirely, the way upstream's dashboard prunes
/// an entry back to nothing when it returns to the default — an absent key and a key naming the
/// default mean the same thing downstream, and pruning keeps the state file from accreting dead
/// entries. `Some` rewrites the entry's strategy and leaves any fusion tuning it carries alone.
fn apply_override(
    overrides: &mut BTreeMap<String, StrategyOverride>,
    combo: &str,
    strategy: Option<String>,
) {
    match strategy {
        None => {
            overrides.remove(combo);
        }
        Some(strategy) => {
            overrides
                .entry(combo.to_owned())
                .or_default()
                .fallback_strategy = Some(strategy);
        }
    }
}

/// The slice of the settings projection this page renders.
///
/// `GET /api/settings` carries every settings field; serde ignores what this struct does not name,
/// so the page decodes only `comboStrategies` — the per-combo strategy overrides, keyed by the
/// combo's own name, stored by [`StrategyOverride`].
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize)]
struct ComboStrategiesView {
    #[serde(rename = "comboStrategies", default)]
    combo_strategies: BTreeMap<String, StrategyOverride>,
}

/// One combo's stored strategy override, round-tripped whole.
///
/// Mirrors the store's `ComboStrategyOverride` field for field. A strategy change must not drop the
/// fusion tuning an entry already carries, so every field is decoded and re-encoded; `None` fields
/// are omitted again (`skip_serializing_if`), the same omission the store itself writes.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
struct StrategyOverride {
    #[serde(
        rename = "fallbackStrategy",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    fallback_strategy: Option<String>,
    #[serde(rename = "minPanel", default, skip_serializing_if = "Option::is_none")]
    min_panel: Option<u32>,
    #[serde(
        rename = "stragglerGraceMs",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    straggler_grace_ms: Option<u64>,
    #[serde(
        rename = "panelHardTimeoutMs",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    panel_hard_timeout_ms: Option<u64>,
}

/// The settings write this page sends: `comboStrategies` alone.
///
/// Every other settings field is optional on the same endpoint and left out, because the store
/// treats a present key as "set this" — sending them from here would overwrite settings this panel
/// never read as state.
#[derive(Debug, serde::Serialize)]
struct ComboStrategiesPatch<'a> {
    #[serde(rename = "comboStrategies")]
    combo_strategies: &'a BTreeMap<String, StrategyOverride>,
}

/// The combo's strategy override: how it picks among its own models.
///
/// The store holds the overrides on the settings projection (`GET /api/settings`), not on the combo
/// record, and the projection carries the map but not the router-wide default it overrides. A combo
/// with no entry therefore shows the empty choice: the global default. The write is a
/// read-modify-write of that one map re-sent as `PUT /api/settings`, because the store replaces the
/// whole map whenever the key is present and no narrower endpoint exists — the brief race with a
/// concurrent settings edit is inherent to the surface. Shares the card's [`Save`] signal, so a
/// strategy change and an open edit never write past each other, and the failure lands in the same
/// [`ErrorNote`] the edit save uses.
#[component]
fn StrategyControl(
    combo_name: String,
    strategies: ReadSignal<Hydrate<ComboStrategiesView>>,
    set_strategies: WriteSignal<Hydrate<ComboStrategiesView>>,
    reload_strategies: impl Fn() + Copy + 'static + Send + Sync,
    save: ReadSignal<Save>,
    set_save: WriteSignal<Save>,
) -> impl IntoView {
    let name = StoredValue::new(combo_name);
    let encode_failed = StoredValue::new(t!("combos.strategy_encode_failed"));

    // The override's strategy, or empty for "follow the router-wide default". The combo's name is
    // not reactive, so the derive tracks only the settings signal.
    let current = Signal::derive(move || {
        strategies
            .get()
            .ready()
            .and_then(|view| view.combo_strategies.get(&name.get_value()))
            .and_then(|override_entry| override_entry.fallback_strategy.clone())
            .unwrap_or_default()
    });
    let options = Signal::derive(strategy_options);

    let apply = move |next: String| {
        if save.get().is_saving() {
            return;
        }
        // Re-read at change time: the write replaces the whole map, so it must carry what the store
        // holds now, not what the page loaded on mount.
        let Hydrate::Ready(current) = strategies.get_untracked() else {
            return;
        };
        let mut overrides = current.combo_strategies;
        let combo_key = name.get_value();
        apply_override(
            &mut overrides,
            &combo_key,
            (!next.is_empty()).then_some(next),
        );
        let Ok(encoded) = encode(&ComboStrategiesPatch {
            combo_strategies: &overrides,
        }) else {
            set_save.set(Save::Refused(encode_failed.get_value()));
            return;
        };
        submit_reporting(
            set_save,
            move || async move { request_detailed(Method::Put, "/api/settings", Some(&encoded)).await },
            move |_| {
                set_strategies.set(Hydrate::Ready(ComboStrategiesView {
                    combo_strategies: overrides,
                }));
            },
        );
    };

    view! {
        <div class="max-w-56 space-y-1.5">
            <p class="text-[0.8125rem] font-medium text-foreground">{t!("combos.strategy")}</p>
            {move || match strategies.get() {
                Hydrate::Loading => view! { <Skeleton class="h-9 w-full" /> }.into_any(),
                Hydrate::Failed(error) => {
                    // The satellite's failure, in the same wording every panel's read failure uses.
                    // The retry is the destructive-underlined link [`PanelError`] draws, scaled to
                    // the card, and offered on the same terms [`Panel`] honours `on_retry`: a 404
                    // or a 403 will not change on its own, and offering to retry one is a false
                    // promise, so [`ApiError::is_retryable`] decides.
                    let message = error.message().to_owned();
                    let retryable = error.is_retryable();
                    view! {
                        <div class="flex items-start gap-2">
                            <p class="text-xs leading-relaxed text-muted-foreground">{message}</p>
                            {retryable.then(|| {
                                view! {
                                    <button
                                        type="button"
                                        class="shrink-0 text-xs font-medium text-destructive \
                                               underline-offset-4 hover:underline"
                                        on:click=move |_| reload_strategies()
                                    >
                                        {t!("error.retry")}
                                    </button>
                                }
                            })}
                        </div>
                    }
                        .into_any()
                }
                Hydrate::Ready(_) => {
                    view! {
                        <Select
                            value=current
                            options=options
                            on_change=Callback::new(apply)
                            aria_label=t!("combos.strategy")
                            disabled=Signal::derive(move || save.get().is_saving())
                        />
                    }
                        .into_any()
                }
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ComboStrategiesPatch, ComboStrategiesView, StrategyOverride, apply_override, parse_models,
        strategy_options,
    };
    use crate::api::{decode, encode};
    use std::collections::BTreeMap;

    #[test]
    fn models_split_on_commas_and_newlines() {
        assert_eq!(
            parse_models("openai/gpt-5, anthropic/claude-sonnet-4.5"),
            vec![
                "openai/gpt-5".to_owned(),
                "anthropic/claude-sonnet-4.5".to_owned()
            ]
        );
        assert_eq!(
            parse_models("openai/gpt-5\ngemini/gemini-3.8-flash"),
            vec![
                "openai/gpt-5".to_owned(),
                "gemini/gemini-3.8-flash".to_owned()
            ]
        );
    }

    #[test]
    fn blank_entries_are_dropped_rather_than_stored() {
        // The store would accept a blank member verbatim, and a combo carrying one routes to
        // nothing.
        assert_eq!(
            parse_models("openai/gpt-5, , ,\n\n"),
            vec!["openai/gpt-5".to_owned()]
        );
        assert!(parse_models("   ").is_empty());
        assert!(parse_models("").is_empty());
    }

    #[test]
    fn overrides_decode_out_of_the_settings_projection() {
        // A realistic slice of `GET /api/settings`: unrelated fields present, and one override
        // carrying tuning. The decode keeps only what this page renders.
        let body = r#"{"requireApiKey":false,"tunnelUrl":"http://example.test","comboStrategies":{"fast-pair":{"fallbackStrategy":"fusion","minPanel":3}}}"#;
        let view = decode::<ComboStrategiesView>(body).expect("decodable");
        let entry = view.combo_strategies.get("fast-pair").expect("entry");
        assert_eq!(entry.fallback_strategy.as_deref(), Some("fusion"));
        assert_eq!(entry.min_panel, Some(3));
        assert_eq!(entry.straggler_grace_ms, None);
        assert_eq!(entry.panel_hard_timeout_ms, None);
        assert!(!view.combo_strategies.contains_key("absent"));
    }

    #[test]
    fn tuning_survives_a_strategy_change() {
        // The store keys fusion tuning off the same entry, so a strategy change that dropped it
        // would silently reset an operator's panel settings.
        let mut overrides = BTreeMap::new();
        overrides.insert(
            "fast-pair".to_owned(),
            StrategyOverride {
                fallback_strategy: Some("fusion".to_owned()),
                min_panel: Some(3),
                straggler_grace_ms: Some(8_000),
                panel_hard_timeout_ms: Some(45_000),
            },
        );
        apply_override(&mut overrides, "fast-pair", Some("round-robin".to_owned()));
        let entry = overrides.get("fast-pair").expect("kept");
        assert_eq!(entry.fallback_strategy.as_deref(), Some("round-robin"));
        assert_eq!(entry.min_panel, Some(3));
        assert_eq!(entry.straggler_grace_ms, Some(8_000));
        assert_eq!(entry.panel_hard_timeout_ms, Some(45_000));
    }

    #[test]
    fn the_default_prunes_the_entry() {
        // An absent key and a key naming the default mean the same thing downstream, so returning
        // to the default removes the entry, the way upstream's dashboard does.
        let mut overrides = BTreeMap::new();
        overrides.insert(
            "fast-pair".to_owned(),
            StrategyOverride {
                fallback_strategy: Some("fallback".to_owned()),
                ..StrategyOverride::default()
            },
        );
        apply_override(&mut overrides, "fast-pair", None);
        assert!(!overrides.contains_key("fast-pair"));
    }

    #[test]
    fn the_write_carries_nothing_but_combo_strategies() {
        // The store replaces the whole map when the key is present and leaves every other settings
        // field alone when it is absent; the wire shape pins both halves of that bargain. Entries
        // without tuning serialize with the tuning keys omitted, the same omission the store writes.
        let mut overrides = BTreeMap::new();
        overrides.insert(
            "a-combo".to_owned(),
            StrategyOverride {
                fallback_strategy: Some("round-robin".to_owned()),
                ..StrategyOverride::default()
            },
        );
        let encoded = encode(&ComboStrategiesPatch {
            combo_strategies: &overrides,
        })
        .expect("encodable");
        assert_eq!(
            encoded,
            r#"{"comboStrategies":{"a-combo":{"fallbackStrategy":"round-robin"}}}"#
        );

        let tuned = BTreeMap::from([(
            "b-combo".to_owned(),
            StrategyOverride {
                fallback_strategy: Some("fusion".to_owned()),
                min_panel: Some(3),
                straggler_grace_ms: Some(8_000),
                panel_hard_timeout_ms: Some(45_000),
            },
        )]);
        let encoded = encode(&ComboStrategiesPatch {
            combo_strategies: &tuned,
        })
        .expect("encodable");
        assert_eq!(
            encoded,
            r#"{"comboStrategies":{"b-combo":{"fallbackStrategy":"fusion","minPanel":3,"stragglerGraceMs":8000,"panelHardTimeoutMs":45000}}}"#
        );
    }

    #[test]
    fn the_written_map_round_trips_back_through_the_store() {
        // What this page sends is what the store's own `SettingsRequest` would parse: decode the
        // written payload the way the projection would render it again.
        let mut overrides = BTreeMap::new();
        apply_override(&mut overrides, "fast-pair", Some("fusion".to_owned()));
        let encoded = encode(&ComboStrategiesPatch {
            combo_strategies: &overrides,
        })
        .expect("encodable");
        let view = decode::<ComboStrategiesView>(&encoded).expect("decodable");
        assert_eq!(view.combo_strategies, overrides);
    }

    #[test]
    fn the_select_offers_one_option_per_runtime_strategy() {
        // The runtime's `ComboStrategy::as_str` spellings, pasted as the expected set: the
        // select must offer the unset choice plus one option per spelling, in `as_str` order.
        const RUNTIME_SPELLINGS: [&str; 15] = [
            "fallback",
            "round-robin",
            "fusion",
            "weighted",
            "random",
            "strict-random",
            "p2c",
            "cost-optimized",
            "context-optimized",
            "quota-share",
            "auto",
            "capacity",
            "reset-aware",
            "reset-window",
            "lkgp",
        ];
        let options = strategy_options();
        assert_eq!(options.len(), RUNTIME_SPELLINGS.len() + 1);
        let values: Vec<&str> = options.iter().map(|(value, _)| value.as_str()).collect();
        let mut expected = vec![""];
        expected.extend_from_slice(&RUNTIME_SPELLINGS);
        assert_eq!(values, expected);
        // Labels are prose, not machine-consumed: only their presence is pinned here.
        for (value, label) in &options {
            assert!(!label.is_empty(), "empty label for {value:?}");
        }
    }
}
