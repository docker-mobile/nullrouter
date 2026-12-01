//! Managed API keys, used when the router requires one.
//!
//! # The one thing this page must not get wrong
//!
//! The secret is returned once, by the create call, and never again. There is no way to reveal it
//! afterwards because the store does not keep it -- only a hash. So the created key is shown in a place
//! that cannot be missed and cannot be dismissed by accident, and the copy button is offered before the
//! paragraph explaining why.

use leptos::prelude::*;

use crate::t;
use crate::ui::use_toasts;

use crate::api::{Hydrate, Save, decode, encode, load, post, put, submit};
use crate::routes::types::{
    ApiKeyRow, CreateKeyBody, CreatedKey, KeysList, UpdateKeyBody, timestamp_label,
};
use crate::routes::{
    Alert, AlertDescription, AlertTitle, AlertVariant, Badge, BadgeVariant, Button, ButtonSize,
    ButtonVariant, Card, CardContent, CardHeader, CardTitle, Dialog, DialogContent,
    DialogDescription, DialogDismiss, DialogFooter, DialogHeader, DialogTitle, ErrorNote, Field,
    Icon, IconName, Input, PageBody, PageHeader, Panel, Table, TableCell, TableEmpty, TableFrame,
    TableHead, TableHeaderCell, TableRow,
};

#[allow(
    clippy::too_many_lines,
    reason = "create form, the one-time secret and the key table are one page's subject"
)]
#[component]
pub fn Keys() -> impl IntoView {
    let (keys, set_keys) = signal(Hydrate::<KeysList>::Loading);
    let (save, set_save) = signal(Save::Idle);
    let (name, set_name) = signal(String::new());
    let (created_secret, set_created_secret) = signal(None::<String>);
    // Quota caps, one text field each: blank = uncapped, a number = capped.
    let (tokens_cap, set_tokens_cap) = signal(String::new());
    let (requests_cap, set_requests_cap) = signal(String::new());
    let (usd_cap, set_usd_cap) = signal(String::new());
    // The key an edit dialog is open for; the caps are the only editable fields.
    let (edit_target, set_edit_target) = signal(None::<ApiKeyRow>);
    let toasts = use_toasts();

    let reload = move || {
        set_keys.set(Hydrate::Loading);
        load("/api/keys", set_keys);
    };
    reload();

    // The cap fields parsed once per keystroke: `Ok(None)` = uncapped, `Ok(Some(cap))` =
    // capped, `Err(_)` = text a cap cannot be parsed from, which holds the submit button
    // rather than reaching the server and failing there.
    let caps = Signal::derive(move || {
        (
            parse_quota_u64(&tokens_cap.get()),
            parse_quota_u64(&requests_cap.get()),
            parse_quota_f64(&usd_cap.get()),
        )
    });
    let caps_valid = Signal::derive(move || {
        let (tpm, rpm, monthly_usd) = caps.get();
        tpm.is_ok() && rpm.is_ok() && monthly_usd.is_ok()
    });

    let create = move || {
        let label = name.get();
        if label.trim().is_empty() {
            return;
        }
        let (tokens_cap, requests_cap, usd_cap) = caps.get();
        let (Ok(tokens_cap), Ok(requests_cap), Ok(usd_cap)) = (tokens_cap, requests_cap, usd_cap)
        else {
            return;
        };
        let Ok(body) = encode(&CreateKeyBody {
            name: label.trim(),
            quota_tpm: tokens_cap,
            quota_rpm: requests_cap,
            quota_monthly_usd: usd_cap,
        }) else {
            return;
        };
        submit(
            set_save,
            move || async move { post("/api/keys", &body).await },
            move |response| {
                // Decoded to confirm the shape is a created key before putting its secret on screen:
                // a body that decoded to something else would otherwise render an empty code block and
                // read as a key of zero length.
                if let Ok(created) = decode::<CreatedKey>(&response) {
                    set_created_secret.set(Some(created.key.key));
                    set_name.set(String::new());
                    set_tokens_cap.set(String::new());
                    set_requests_cap.set(String::new());
                    set_usd_cap.set(String::new());
                    reload();
                }
            },
        );
    };

    // Hoisted: `view!` moves anything it references, so a value used both in the tree and inside a
    // closure has to be split before the tree is built.
    let heading = t!("nav.keys");
    let blurb = t!("keys.description");
    let create_action = t!("keys.create");
    let create_hint = t!("keys.create_hint");
    let name_placeholder = t!("keys.name_placeholder");
    let created_once = t!("keys.created_once");
    // A second binding: the success card and the create card both title themselves with this word, and
    // `view!` moves each binding into the closure that reads it.
    let create_card_title = created_once.clone();
    let stored_title = t!("keys.stored_warning");
    let stored_body = t!("keys.stored_warning_body");
    let copy_label = t!("action.copy");

    view! {
        <PageHeader title=heading description=blurb />

        <PageBody>
            {move || {
                let title = created_once.clone();
                let stored_title = stored_title.clone();
                let stored_body = stored_body.clone();
                let copy_label = copy_label.clone();
                created_secret
                    .get()
                    .map(|secret| {
                        let value = secret.clone();
                        view! {
                            <Card class="nr-panel-enter border-success/40">
                                <CardHeader>
                                    <CardTitle class="flex items-center gap-1.5 text-success">
                                        <Icon name=IconName::Check class="size-4" />
                                        {title.clone()}
                                    </CardTitle>
                                </CardHeader>
                                <CardContent class="space-y-3">
                                    <div class="flex flex-col gap-2 sm:flex-row">
                                        <code class="min-w-0 flex-1 overflow-x-auto rounded-md border \
                                                     border-border bg-muted/50 px-3 py-2 font-mono \
                                                     text-[0.8125rem] whitespace-nowrap">
                                            {secret.clone()}
                                        </code>
                                        <button
                                            type="button"
                                            class=crate::ui::button_class(
                                                ButtonVariant::Outline,
                                                ButtonSize::Default,
                                            )
                                            on:click=move |_| {
                                                let text = value.clone();
                                                let toasts = toasts;
                                                leptos::task::spawn_local(async move {
                                                    if copy_to_clipboard(&text).await {
                                                        toasts.success("Key copied to clipboard.");
                                                    } else {
                                                        toasts.error("Could not copy the key.");
                                                    }
                                                });
                                            }
                                        >
                                            <Icon name=IconName::Copy class="size-4" />
                                            {copy_label.clone()}
                                        </button>
                                    </div>
                                    <Alert variant=AlertVariant::Warning>
                                        <AlertTitle>{stored_title.clone()}</AlertTitle>
                                        <AlertDescription>{stored_body.clone()}</AlertDescription>
                                    </Alert>
                                </CardContent>
                            </Card>
                        }
                    })
            }}

            <Card>
                <CardHeader>
                    <CardTitle>{create_card_title}</CardTitle>
                </CardHeader>
                <CardContent class="space-y-3">
                    <p class="text-[0.8125rem] leading-relaxed text-muted-foreground">
                        {create_hint}
                    </p>
                    <form
                        class="flex flex-col gap-2 sm:flex-row sm:flex-wrap sm:items-center"
                        on:submit=move |event| {
                            event.prevent_default();
                            create();
                        }
                    >
                        <label class="w-full min-w-0 sm:w-auto sm:basis-52 sm:grow">
                            <span class="sr-only">{name_placeholder.clone()}</span>
                            <Input
                                value=Signal::derive(move || name.get())
                                on_input=Callback::new(move |value| set_name.set(value))
                                placeholder=name_placeholder.clone()
                                class="h-9"
                            />
                        </label>
                        <label class="w-full sm:w-36">
                            <span class="sr-only">"Tokens per minute cap"</span>
                            <Input
                                input_type="number"
                                value=Signal::derive(move || tokens_cap.get())
                                on_input=Callback::new(move |value| set_tokens_cap.set(value))
                                placeholder="Quota TPM"
                                class="h-9"
                                invalid=Signal::derive(move || caps.get().0.is_err())
                            />
                        </label>
                        <label class="w-full sm:w-32">
                            <span class="sr-only">"Requests per minute cap"</span>
                            <Input
                                input_type="number"
                                value=Signal::derive(move || requests_cap.get())
                                on_input=Callback::new(move |value| set_requests_cap.set(value))
                                placeholder="Quota RPM"
                                class="h-9"
                                invalid=Signal::derive(move || caps.get().1.is_err())
                            />
                        </label>
                        <label class="w-full sm:w-36">
                            <span class="sr-only">"Monthly spend cap (USD)"</span>
                            <Input
                                input_type="number"
                                value=Signal::derive(move || usd_cap.get())
                                on_input=Callback::new(move |value| set_usd_cap.set(value))
                                placeholder="Monthly $ cap"
                                class="h-9"
                                invalid=Signal::derive(move || caps.get().2.is_err())
                            />
                        </label>
                        <Button
                            label=create_action
                            button_type="submit"
                            size=ButtonSize::Default
                            class="sm:ml-auto"
                            disabled=Signal::derive(move || {
                                save.get().is_saving()
                                    || name.get().trim().is_empty()
                                    || !caps_valid.get()
                            })
                            busy=Signal::derive(move || save.get().is_saving())
                        />
                    </form>
                    <p class="text-[0.8125rem] leading-relaxed text-muted-foreground">
                        "Quotas are optional: leave a field empty and the key stays uncapped."
                    </p>
                    {move || {
                        save
                            .get()
                            .message()
                            .map(|message| view! { <ErrorNote message=message /> })
                    }}
                </CardContent>
            </Card>

            <Panel
                state=keys
                on_retry=Callback::new(move |()| reload())
                children=move |data: KeysList| {
                    view! { <KeysTable rows=data.keys reload=reload set_edit=set_edit_target /> }
                }
            />
        </PageBody>

        <EditQuotasDialog target=edit_target set_target=set_edit_target reload=reload />
    }
}

/// Copy a string the user cannot see again. The outcome is reported so a silently refused clipboard
/// does not leave a "copied" button looking successful.
#[cfg(target_arch = "wasm32")]
async fn copy_to_clipboard(value: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    wasm_bindgen_futures::JsFuture::from(window.navigator().clipboard().write_text(value))
        .await
        .is_ok()
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::unused_async, reason = "mirrors the wasm signature")]
async fn copy_to_clipboard(_value: &str) -> bool {
    false
}

/// One per-minute cap field as a form holds it.
///
/// `Ok(None)` = the field is blank, which means uncapped; `Ok(Some(cap))` = capped;
/// `Err(_)` = text a whole-number cap cannot be parsed from. The state service stores
/// `u64` and refuses anything else, so the form refuses it first and the submit button
/// holds rather than the write failing.
fn parse_quota_u64(value: &str) -> Result<Option<u64>, &'static str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .parse::<u64>()
        .map(Some)
        .map_err(|_| "a per-minute cap must be a whole number")
}

/// The monthly spend cap as sent: finite and non-negative, mirroring the state service's
/// own `normalize_monthly_usd` so the form refuses exactly what the server would.
fn parse_quota_f64(value: &str) -> Result<Option<f64>, &'static str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let parsed: f64 = trimmed
        .parse()
        .map_err(|_| "a monthly cap must be a number")?;
    if parsed.is_finite() && parsed >= 0.0 {
        Ok(Some(parsed))
    } else {
        Err("a monthly cap cannot be negative")
    }
}

/// A per-minute cap as a compact badge label: `12_000` -> `"12k"`, `1_500_000` -> `"1.5M"`.
///
/// A quotient with at most one exact decimal digit compacts; anything else stays the raw
/// number, because a rounded cap is a claim about a setting the store does not hold.
fn compact_count(value: u64) -> String {
    for (divisor, suffix) in [(1_000_000, "M"), (1_000, "k")] {
        let tenths_of_divisor = divisor / 10;
        if value >= divisor && value.is_multiple_of(tenths_of_divisor) {
            let tenths = value / tenths_of_divisor;
            return if tenths.is_multiple_of(10) {
                format!("{}{suffix}", tenths / 10)
            } else {
                format!("{}.{}{suffix}", tenths / 10, tenths % 10)
            };
        }
    }
    value.to_string()
}

/// The caps one key carries, as the badge labels its row shows.
///
/// Uncapped is empty: the row shows nothing rather than an invented "unlimited", because
/// no cap is the absence of a setting, not one the store made.
fn quota_labels(
    tokens_cap: Option<u64>,
    requests_cap: Option<u64>,
    usd_cap: Option<f64>,
) -> Vec<String> {
    let mut labels = Vec::new();
    if let Some(tokens_cap) = tokens_cap {
        labels.push(format!("{}/min", compact_count(tokens_cap)));
    }
    if let Some(requests_cap) = requests_cap {
        labels.push(format!("{} req/min", compact_count(requests_cap)));
    }
    if let Some(usd_cap) = usd_cap {
        labels.push(format!("${usd_cap}/mo"));
    }
    labels
}

#[component]
fn KeysTable(
    rows: Vec<ApiKeyRow>,
    reload: impl Fn() + Copy + 'static + Send + Sync,
    set_edit: WriteSignal<Option<ApiKeyRow>>,
) -> impl IntoView {
    // `t!` reads the locale at each use, so the labels need no shared binding -- but the empty branch
    // returns before the table branch builds its tree, and a `move`-captured locale would not survive that
    // boundary. Reading each label on its own line sidesteps it entirely. "Limits" is a literal because
    // the locale catalogue lives outside this crate's write scope and the page already carries literals.
    let empty = t!("keys.empty");
    let empty_hint = t!("keys.empty_hint");
    let col_name = t!("keys.col_name");
    let col_id = t!("keys.col_id");
    let col_status = t!("keys.col_status");
    let col_created = t!("keys.col_created");
    let col_actions = t!("table.actions");

    if rows.is_empty() {
        return view! {
            <TableFrame>
                <Table>
                    <TableEmpty message=empty columns=5 hint=empty_hint />
                </Table>
            </TableFrame>
        }
        .into_any();
    }

    view! {
        <TableFrame>
            <Table>
                <TableHead>
                    <tr>
                        <TableHeaderCell>{col_name}</TableHeaderCell>
                        <TableHeaderCell>{col_id}</TableHeaderCell>
                        <TableHeaderCell>{col_status}</TableHeaderCell>
                        <TableHeaderCell>"Limits"</TableHeaderCell>
                        <TableHeaderCell>{col_created}</TableHeaderCell>
                        <TableHeaderCell class="text-right">{col_actions}</TableHeaderCell>
                    </tr>
                </TableHead>
                <tbody>
                    {rows
                        .into_iter()
                        .map(|row| view! { <KeyRow row=row reload=reload set_edit=set_edit /> })
                        .collect_view()}
                </tbody>
            </Table>
        </TableFrame>
    }
    .into_any()
}

#[component]
fn KeyRow(
    row: ApiKeyRow,
    reload: impl Fn() + Copy + 'static + Send + Sync,
    set_edit: WriteSignal<Option<ApiKeyRow>>,
) -> impl IntoView {
    let (save, set_save) = signal(Save::Idle);
    let active = row.is_active;
    let id = row.id.clone();
    // Caps are `Copy` pieces, read before the tree so the label helper runs without the
    // row the cells below consume.
    let limit_labels = quota_labels(row.quota_tpm, row.quota_rpm, row.quota_monthly_usd);
    // The edit dialog opens with a copy: the row itself moves into the cells.
    let edit_row = row.clone();
    let enabled = t!("state.enabled");
    let disabled = t!("state.disabled");
    let toggle_label = if active {
        t!("keys.disable")
    } else {
        t!("keys.enable")
    };

    let toggle = move || {
        let path = format!("/api/keys/{id}");
        let Ok(body) = encode(&UpdateKeyBody {
            is_active: Some(!active),
            ..UpdateKeyBody::default()
        }) else {
            return;
        };
        submit(
            set_save,
            move || async move { put(&path, &body).await },
            move |_| reload(),
        );
    };

    // Static per row instance: the caps change only when a reload re-creates the row, so
    // the badges build once here instead of behind a per-render closure.
    let limits_cell = (!limit_labels.is_empty()).then(|| {
        let badges = limit_labels
            .into_iter()
            .map(|label| {
                view! { <Badge variant=BadgeVariant::Outline class="font-mono">{label}</Badge> }
            })
            .collect_view();
        view! { <div class="flex flex-wrap items-center gap-1">{badges}</div> }.into_any()
    });
    // The raw store value is the cell's title; the cell itself reads as the same relative age the
    // users page shows, because `unix-ms:…` is a wire encoding, not something to put on screen.
    let created_title = row.created_at.clone();
    let created_label = timestamp_label(&row.created_at);

    view! {
        <TableRow>
            <TableCell class="font-medium">{row.name}</TableCell>
            <TableCell>
                <code class="font-mono text-xs text-muted-foreground">{row.id.clone()}</code>
            </TableCell>
            <TableCell>
                <Badge variant=if active { BadgeVariant::Success } else { BadgeVariant::Secondary }>
                    {if active { enabled } else { disabled }}
                </Badge>
            </TableCell>
            <TableCell>{limits_cell}</TableCell>
            <TableCell>
                <span
                    class="whitespace-nowrap font-mono text-xs text-muted-foreground"
                    title=created_title
                >
                    {created_label}
                </span>
            </TableCell>
            <TableCell class="text-right">
                <div class="flex justify-end gap-1">
                    <button
                        type="button"
                        class=crate::ui::button_class(ButtonVariant::Ghost, ButtonSize::Sm)
                        on:click=move |_| set_edit.set(Some(edit_row.clone()))
                    >
                        "Edit"
                    </button>
                    <button
                        type="button"
                        class=crate::ui::button_class(ButtonVariant::Ghost, ButtonSize::Sm)
                        disabled=move || save.get().is_saving()
                        on:click=move |_| toggle()
                    >
                        {toggle_label}
                    </button>
                </div>
            </TableCell>
        </TableRow>
    }
}

/// Edit one key's quota caps.
///
/// The store sets a cap only when the field is present, so an emptied field keeps the
/// current cap: there is no "unset" on this surface, and the note under the form says so
/// rather than letting a clear look like it worked. The fields start from the caps the
/// key already holds, so the common change (raising a cap) is editing the number in place.
#[allow(
    clippy::too_many_lines,
    reason = "three cap fields plus the unset caveat are one dialog's subject"
)]
#[component]
fn EditQuotasDialog(
    target: ReadSignal<Option<ApiKeyRow>>,
    set_target: WriteSignal<Option<ApiKeyRow>>,
    reload: impl Fn() + Copy + 'static + Send + Sync,
) -> impl IntoView {
    let (tpm, set_tpm) = signal(String::new());
    let (rpm, set_rpm) = signal(String::new());
    let (monthly_usd, set_monthly_usd) = signal(String::new());
    let (save, set_save) = signal(Save::Idle);

    // The dialog is created once for the page, so the fields are refilled from the key it
    // was opened for every time the target changes.
    Effect::new(move |_| {
        let Some(row) = target.get() else {
            return;
        };
        set_tpm.set(
            row.quota_tpm
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        set_rpm.set(
            row.quota_rpm
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
        set_monthly_usd.set(
            row.quota_monthly_usd
                .map(|value| value.to_string())
                .unwrap_or_default(),
        );
    });

    let caps = Signal::derive(move || {
        (
            parse_quota_u64(&tpm.get()),
            parse_quota_u64(&rpm.get()),
            parse_quota_f64(&monthly_usd.get()),
        )
    });

    let save_caps = move || {
        let Some(row) = target.get_untracked() else {
            return;
        };
        let (Ok(tpm), Ok(rpm), Ok(monthly_usd)) = caps.get_untracked() else {
            return;
        };
        let path = format!("/api/keys/{}", row.id);
        let Ok(body) = encode(&UpdateKeyBody {
            is_active: None,
            quota_tpm: tpm,
            quota_rpm: rpm,
            quota_monthly_usd: monthly_usd,
        }) else {
            return;
        };
        submit(
            set_save,
            move || async move { put(&path, &body).await },
            move |_| {
                set_target.set(None);
                reload();
            },
        );
    };

    view! {
        <Dialog
            open=Signal::derive(move || target.get().is_some())
            on_open_change=Callback::new(move |next: bool| {
                if !next {
                    set_target.set(None);
                }
            })
        >
            <DialogHeader>
                <div class="space-y-1">
                    <DialogTitle>"Edit quotas"</DialogTitle>
                    <DialogDescription>
                        {move || {
                            target.get().map(|row| {
                                let name = row.name;
                                format!("Per-key caps on {name}.")
                            })
                        }}
                    </DialogDescription>
                </div>
                <DialogDismiss />
            </DialogHeader>
            <DialogContent class="space-y-3">
                <div class="grid gap-3 sm:grid-cols-2">
                    <Field label="Tokens per minute">
                        <Input
                            input_type="number"
                            value=Signal::derive(move || tpm.get())
                            on_input=Callback::new(move |value| set_tpm.set(value))
                            placeholder="12000"
                            autocomplete="off"
                            class="font-mono"
                            invalid=Signal::derive(move || caps.get().0.is_err())
                        />
                    </Field>
                    <Field label="Requests per minute">
                        <Input
                            input_type="number"
                            value=Signal::derive(move || rpm.get())
                            on_input=Callback::new(move |value| set_rpm.set(value))
                            placeholder="60"
                            autocomplete="off"
                            class="font-mono"
                            invalid=Signal::derive(move || caps.get().1.is_err())
                        />
                    </Field>
                    <Field label="Monthly spend (USD)">
                        <Input
                            input_type="number"
                            value=Signal::derive(move || monthly_usd.get())
                            on_input=Callback::new(move |value| set_monthly_usd.set(value))
                            placeholder="25.50"
                            autocomplete="off"
                            class="font-mono"
                            invalid=Signal::derive(move || caps.get().2.is_err())
                        />
                    </Field>
                </div>
                <p class="text-xs leading-relaxed text-muted-foreground">
                    "Blank fields keep the cap they already hold; the store cannot unset a cap \
                     once one is set."
                </p>
                {move || {
                    save.get().message().map(|message| view! { <ErrorNote message=message /> })
                }}
            </DialogContent>
            <DialogFooter>
                <Button
                    label="Cancel"
                    variant=ButtonVariant::Outline
                    size=ButtonSize::Sm
                    on_click=Callback::new(move |()| set_target.set(None))
                />
                <Button
                    label="Save caps"
                    size=ButtonSize::Sm
                    disabled=Signal::derive(move || {
                        save.get().is_saving() || caps.get().0.is_err()
                            || caps.get().1.is_err() || caps.get().2.is_err()
                    })
                    busy=Signal::derive(move || save.get().is_saving())
                    on_click=Callback::new(move |()| save_caps())
                />
            </DialogFooter>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::{compact_count, parse_quota_f64, parse_quota_u64, quota_labels};

    #[test]
    fn capped_key_labels_show_each_cap_compactly() {
        assert_eq!(
            quota_labels(Some(12_000), Some(60), Some(25.5)),
            vec!["12k/min", "60 req/min", "$25.5/mo"]
        );
        assert_eq!(quota_labels(Some(500), None, None), vec!["500/min"]);
        assert_eq!(quota_labels(None, Some(30), None), vec!["30 req/min"]);
        assert_eq!(quota_labels(None, None, Some(10.0)), vec!["$10/mo"]);
    }

    #[test]
    fn an_uncapped_key_shows_no_labels() {
        // Empty = uncapped: an invented "unlimited" badge would claim a setting the store
        // never made.
        assert_eq!(quota_labels(None, None, None), Vec::<String>::new());
    }

    #[test]
    fn compact_counts_stay_exact() {
        assert_eq!(compact_count(12_000), "12k");
        assert_eq!(compact_count(1_500_000), "1.5M");
        assert_eq!(compact_count(900), "900");
        // Not a clean multiple: the exact number rather than a rounded one.
        assert_eq!(compact_count(1_234), "1234");
    }

    #[test]
    fn quota_parsing_mirrors_the_state_services_boundary() {
        assert_eq!(parse_quota_u64(""), Ok(None));
        assert_eq!(parse_quota_u64(" 12000 "), Ok(Some(12_000)));
        assert!(parse_quota_u64("abc").is_err());
        assert!(parse_quota_u64("-5").is_err());
        assert!(parse_quota_u64("1.5").is_err());

        assert_eq!(parse_quota_f64(""), Ok(None));
        assert_eq!(parse_quota_f64(" 25.5 "), Ok(Some(25.5)));
        // The store accepts a zero monthly cap, so the form does too.
        assert_eq!(parse_quota_f64("0"), Ok(Some(0.0)));
        assert!(parse_quota_f64("-1").is_err());
        assert!(parse_quota_f64("nan").is_err());
        assert!(parse_quota_f64("inf").is_err());
    }
}
