//! Router health: the status of the endpoints this dashboard already talks to.
//!
//! `status.rs` is the wildcard fallback for paths that have no page; it is not a health page. This
//! route reads only endpoints the dashboard already uses, so a green tile means "this browser can
//! reach that API", not that every background worker is healthy. Nothing is inferred from a missing
//! field: an absent `ok` is reported as unknown, not as success.

use leptos::prelude::*;
use serde_json::Value;

use crate::api::{Hydrate, load};
use crate::ui::{
    Button, ButtonSize, ButtonVariant, Card, CardContent, CardHeader, CardTitle, PageBody,
    PageHeader, Panel, StatusDot, StatusTone,
};

/// The verdict for one service. Pure so it can be tested without a browser.
pub fn service_status(state: &Hydrate<Value>) -> (StatusTone, &'static str) {
    match state {
        Hydrate::Loading => (StatusTone::Muted, "Checking"),
        Hydrate::Failed(_) => (StatusTone::Destructive, "Unreachable"),
        Hydrate::Ready(value) => {
            if value.get("ok").and_then(Value::as_bool).unwrap_or(false) {
                (StatusTone::Success, "Operational")
            } else if value.get("service").and_then(Value::as_str).is_some() {
                (StatusTone::Destructive, "Reported unhealthy")
            } else {
                (StatusTone::Warning, "No verdict reported")
            }
        }
    }
}

/// The known fields worth showing, in a stable order. Unknown fields are not invented.
const DETAIL_KEYS: [(&str, &str); 6] = [
    ("service", "Service"),
    ("version", "Version"),
    ("keys", "Keys"),
    ("connections", "Connections"),
    ("providerNodes", "Provider nodes"),
    ("combos", "Combos"),
];

/// Read only fields the server actually sent.
pub fn detail_lines(value: &Value) -> Vec<(String, String)> {
    DETAIL_KEYS
        .iter()
        .filter_map(|(key, label)| {
            let text = match value.get(*key) {
                Some(Value::String(text)) if !text.is_empty() => text.clone(),
                Some(Value::Number(number)) => number.to_string(),
                _ => return None,
            };
            Some(((*label).to_owned(), text))
        })
        .collect()
}

#[component]
pub fn Health() -> impl IntoView {
    let (gateway, set_gateway) = signal(Hydrate::<Value>::Loading);
    let (api, set_api) = signal(Hydrate::<Value>::Loading);
    let (version, set_version) = signal(Hydrate::<Value>::Loading);
    let (providers, set_providers) = signal(Hydrate::<Value>::Loading);
    let (auth, set_auth) = signal(Hydrate::<Value>::Loading);

    let reload = move || {
        set_gateway.set(Hydrate::Loading);
        set_api.set(Hydrate::Loading);
        set_version.set(Hydrate::Loading);
        set_providers.set(Hydrate::Loading);
        set_auth.set(Hydrate::Loading);
        load("/api/health", set_gateway);
        load("/api/status", set_api);
        load("/api/version", set_version);
        load("/api/providers", set_providers);
        load("/api/auth/status", set_auth);
    };
    reload();

    let overall = Memo::new(move |_| service_status(&gateway.get()));

    view! {
        <PageHeader title="Health" description="The endpoints this dashboard can reach right now.">
            {move || {
                let (tone, text) = overall.get();
                view! { <StatusDot label=text.to_owned() tone=tone /> }
            }}
            <Button
                label="Refresh"
                variant=ButtonVariant::Outline
                size=ButtonSize::Sm
                on_click=Callback::new(move |()| reload())
            />
        </PageHeader>

        <PageBody>
            <div class="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
                <ServiceCard title="Gateway" path="/api/health" state=gateway />
                <ServiceCard title="API" path="/api/status" state=api />
                <ServiceCard title="Version" path="/api/version" state=version />
                <ServiceCard title="Providers" path="/api/providers" state=providers />
                <ServiceCard title="Access" path="/api/auth/status" state=auth />
            </div>
        </PageBody>
    }
}

/// One service tile. The path is shown so a tile can be checked by hand in a browser.
#[component]
fn ServiceCard(
    #[prop(into)] title: String,
    #[prop(into)] path: String,
    state: ReadSignal<Hydrate<Value>>,
) -> impl IntoView {
    // The panel's children closure and the footer each need their own owned copy.
    let path_for_panel = path.clone();

    view! {
        <Card>
            <CardHeader>
                <CardTitle>{title}</CardTitle>
            </CardHeader>
            <CardContent>
                <Panel state=state children=move |payload: Value| {
                    let visible_path = path_for_panel.clone();
                    let (tone, text) = service_status(&Hydrate::Ready(payload.clone()));
                    let rows = detail_lines(&payload);
                    view! {
                        <div class="space-y-3">
                            <StatusDot label=text.to_owned() tone=tone />
                            {if rows.is_empty() {
                                view! {
                                    <p class="text-xs text-muted-foreground">"No details reported."</p>
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <dl class="divide-y divide-border/70">
                                        {rows
                                            .into_iter()
                                            .map(|(label, value)| {
                                                view! {
                                                    <div class="flex items-center justify-between gap-3 py-1.5">
                                                        <dt class="truncate text-xs text-muted-foreground">{label}</dt>
                                                        <dd class="min-w-0 truncate font-mono text-xs">{value}</dd>
                                                    </div>
                                                }
                                            })
                                            .collect_view()}
                                    </dl>
                                }
                                    .into_any()
                            }}
                            <p class="break-all font-mono text-[0.6875rem] text-muted-foreground/70">
                                {visible_path}
                            </p>
                        </div>
                    }
                } />
            </CardContent>
        </Card>
    }
}

#[cfg(test)]
mod tests {
    use super::{Hydrate, Value, detail_lines, service_status};
    use crate::ui::StatusTone;

    #[test]
    fn an_explicit_ok_is_the_only_success_verdict() {
        let value = serde_json::json!({ "ok": true, "service": "nullrouter-api" });
        assert_eq!(
            service_status(&Hydrate::Ready(value)),
            (StatusTone::Success, "Operational")
        );
        let value = serde_json::json!({ "service": "nullrouter-api" });
        assert_eq!(
            service_status(&Hydrate::Ready(value)),
            (StatusTone::Destructive, "Reported unhealthy")
        );
    }

    #[test]
    fn loading_and_failure_are_not_reported_as_healthy() {
        assert_eq!(
            service_status(&Hydrate::Loading),
            (StatusTone::Muted, "Checking")
        );
        assert_eq!(
            service_status(&Hydrate::Failed(crate::api::ApiError::Network)),
            (StatusTone::Destructive, "Unreachable")
        );
    }

    #[test]
    fn detail_lines_skip_fields_the_server_did_not_send() {
        let value =
            serde_json::json!({ "service": "nullrouter-state", "keys": 3, "extra": "ignored" });
        let lines = detail_lines(&value);
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines.first().map(|(k, v)| (k.as_str(), v.as_str())),
            Some(("Service", "nullrouter-state"))
        );
        assert_eq!(
            lines.get(1).map(|(k, v)| (k.as_str(), v.as_str())),
            Some(("Keys", "3"))
        );
    }

    #[test]
    fn a_version_payload_without_ok_is_not_a_health_verdict() {
        let value = serde_json::json!({ "currentVersion": "0.5.20" });
        assert_eq!(
            service_status(&Hydrate::Ready(value)),
            (StatusTone::Warning, "No verdict reported")
        );
        assert!(detail_lines(&Value::Null).is_empty());
    }
}
