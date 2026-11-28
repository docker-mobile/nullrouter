//! The MITM control surface, as the API reports it: the root CA a client must trust, and the
//! host redirects that mark a tool as intercepted.
//!
//! # What is reported, and what is not
//!
//! Everything on screen comes from `GET /api/cli-tools/antigravity-mitm`; the endpoint answers
//! with the CA's location and the privileged command that installs it, because the system trust
//! store is a root-only thing and this service runs unprivileged. The intercepting proxy itself
//! is not ported: the status reports `running: false` for that reason, and this page says so in
//! prose rather than dressing the gap up as a control.

use std::collections::BTreeMap;

use leptos::prelude::*;
use serde::Deserialize;

use crate::api::{Hydrate, load};
use crate::t;

use crate::routes::controls::Caution;
use crate::routes::{
    Button, ButtonSize, ButtonVariant, Card, CardContent, CardHeader, CardTitle, EmptyState,
    IconName, Mono, PageBody, PageHeader, Panel, StatusDot, StatusTone, Table, TableCell,
    TableEmpty, TableFrame, TableHead, TableHeaderCell, TableRow,
};
use crate::ui::{Toasts, use_toasts};

/// The CA as the status endpoint reports it.
///
/// Every field carries `#[serde(default)]`, so an upstream field added later is ignored rather
/// than taking the panel down -- the shape-change rule the status DTOs follow.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthorityReport {
    #[serde(default)]
    exists: bool,
    /// Absolute path to the PEM certificate a client must trust. The private key's path is never
    /// sent, so there is none to leak here.
    #[serde(default)]
    certificate_path: String,
    /// Hex SHA-256 over the certificate DER.
    #[serde(default)]
    fingerprint: String,
    #[serde(default)]
    can_install: bool,
    /// The command that performs the privileged install step, named rather than run.
    #[serde(default)]
    install_command: String,
}

/// The status the endpoint reports, trimmed to what this page renders.
///
/// `dnsStatus` maps each known tool to whether its hosts-file entries are in place. It is decoded
/// as a map rather than a struct per tool, so a tool added upstream appears as a row without a
/// change here.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MitmStatus {
    #[serde(default)]
    dns_status: BTreeMap<String, bool>,
    #[serde(default)]
    authority: AuthorityReport,
}

#[component]
pub fn Mitm() -> impl IntoView {
    let (status, set_status) = signal(Hydrate::<MitmStatus>::Loading);

    let reload = move || {
        set_status.set(Hydrate::Loading);
        load("/api/cli-tools/antigravity-mitm", set_status);
    };
    reload();

    view! {
        <PageHeader title=t!("nav.mitm") description=t!("mitm.description") />

        <PageBody>
            <Card>
                <CardHeader>
                    <CardTitle>{t!("mitm.ca_title")}</CardTitle>
                </CardHeader>
                <CardContent>
                    <Panel
                        state=status
                        on_retry=Callback::new(move |()| reload())
                        children=move |data: MitmStatus| view! { <CaStatus data=data /> }
                    />
                </CardContent>
            </Card>

            <Card>
                <CardHeader>
                    <CardTitle>{t!("mitm.hosts_title")}</CardTitle>
                </CardHeader>
                <CardContent class="space-y-3">
                    <Panel
                        state=status
                        on_retry=Callback::new(move |()| reload())
                        children=move |data: MitmStatus| view! { <HostRules data=data /> }
                    />
                    <p class="max-w-3xl text-xs leading-relaxed text-muted-foreground">
                        {t!("mitm.hosts_hint")}
                    </p>
                </CardContent>
            </Card>
        </PageBody>
    }
}

/// The CA: whether it exists, where it is, and how it gets trusted.
///
/// Installation is reported, never performed from here -- the endpoint refuses to invoke sudo, so
/// the button is a copy affordance and the command is the operator's to run.
#[component]
fn CaStatus(data: MitmStatus) -> impl IntoView {
    let authority = data.authority;
    let toasts = use_toasts();

    if !authority.exists {
        return view! {
            <EmptyState
                icon=IconName::ShieldCheck
                title=t!("mitm.ca_absent")
                description=t!("mitm.ca_absent_body")
            />
        }
        .into_any();
    }

    let fingerprint = crate::routes::or_dash(&authority.fingerprint);

    view! {
        <div class="space-y-4">
            <div>
                <StatusDot label=t!("mitm.ca_present") tone=StatusTone::Success />
            </div>
            <div class="space-y-2.5">
                <DetailRow label=t!("mitm.cert_path") value=authority.certificate_path toasts=toasts />
                <DetailRow label=t!("mitm.fingerprint") value=fingerprint toasts=toasts />
                <DetailRow
                    label=t!("mitm.install_command")
                    value=authority.install_command
                    toasts=toasts
                />
            </div>
            <Caution text=t!("mitm.trust_note") />
        </div>
    }
        .into_any()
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

/// One reported value, with a copy affordance for the strings an operator transfers by hand: a
/// certificate path, a fingerprint, a command to paste into a root shell.
#[component]
fn DetailRow(
    #[prop(into)] label: String,
    #[prop(into)] value: String,
    toasts: Toasts,
) -> impl IntoView {
    let copied = t!("action.copied");
    let copy_failed = t!("action.copy_failed");
    let copyable = value.clone();

    view! {
        <div class="flex flex-wrap items-center gap-2">
            <span class="w-28 shrink-0 text-[0.6875rem] font-medium uppercase tracking-wider text-muted-foreground">
                {label}
            </span>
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
    }
}

/// The host redirects, one row per tool the endpoint tracks.
///
/// A red dot is deliberately absent: a tool whose markers cannot be read reports `false`, which is
/// the "not redirected" direction and a fact about the machine rather than a fault.
#[component]
fn HostRules(data: MitmStatus) -> impl IntoView {
    let rows: Vec<(String, bool)> = data.dns_status.into_iter().collect();

    if rows.is_empty() {
        return view! {
            <TableFrame>
                <Table>
                    <TableHead>
                        <tr>
                            <TableHeaderCell>{t!("mitm.col_tool")}</TableHeaderCell>
                            <TableHeaderCell>{t!("mitm.col_redirected")}</TableHeaderCell>
                        </tr>
                    </TableHead>
                    <TableEmpty message=t!("mitm.no_redirects") columns=2 />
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
                        <TableHeaderCell>{t!("mitm.col_tool")}</TableHeaderCell>
                        <TableHeaderCell>{t!("mitm.col_redirected")}</TableHeaderCell>
                    </tr>
                </TableHead>
                <tbody>
                    {rows
                        .into_iter()
                        .map(|(tool, redirected)| {
                            view! {
                                <TableRow>
                                    <TableCell>
                                        <span class="font-mono text-xs text-foreground">{tool}</span>
                                    </TableCell>
                                    <TableCell>
                                        <StatusDot
                                            label=if redirected {
                                                t!("state.yes")
                                            } else {
                                                t!("state.no")
                                            }
                                            tone=if redirected {
                                                StatusTone::Success
                                            } else {
                                                StatusTone::Muted
                                            }
                                        />
                                    </TableCell>
                                </TableRow>
                            }
                        })
                        .collect_view()}
                </tbody>
            </Table>
        </TableFrame>
    }
        .into_any()
}

#[cfg(test)]
mod tests {
    use super::MitmStatus;
    use crate::api::decode;

    /// A live `GET /api/cli-tools/antigravity-mitm` body, in the shape the endpoint serialises.
    const LIVE_STATUS: &str = r#"{
        "running": false,
        "pid": null,
        "certExists": true,
        "certTrusted": false,
        "dnsStatus": { "antigravity": true, "copilot": false, "cursor": true, "kiro": false },
        "hasCachedPassword": false,
        "isWin": false,
        "needsSudoPassword": false,
        "isAdmin": false,
        "mitmRouterBaseUrl": "http://localhost:20128",
        "authority": {
            "exists": true,
            "certificatePath": "/root/.9router/mitm/root-ca.crt",
            "fingerprint": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "canInstall": false,
            "installCommand": "sudo nullrouter-mitm-helper install-ca /root/.9router/mitm/root-ca.crt"
        }
    }"#;

    #[test]
    fn the_live_status_decodes_what_this_page_shows() {
        let status = decode::<MitmStatus>(LIVE_STATUS).expect("the live status decodes");
        assert!(status.authority.exists);
        assert_eq!(
            status.authority.certificate_path,
            "/root/.9router/mitm/root-ca.crt"
        );
        // A hex SHA-256 is 64 characters; a shorter string here means the field was misread.
        assert_eq!(status.authority.fingerprint.len(), 64);
        assert!(
            status
                .authority
                .install_command
                .contains("nullrouter-mitm-helper install-ca"),
            "{status:?}"
        );
        // One row per tracked tool, decoded from the map rather than a struct per tool.
        assert_eq!(status.dns_status.len(), 4);
        assert_eq!(status.dns_status.get("cursor"), Some(&true));
        assert_eq!(status.dns_status.get("copilot"), Some(&false));
    }

    #[test]
    fn fields_absent_from_the_body_degrade_to_false_rather_than_a_guessed_true() {
        // `authority.exists` driving a "Certificate present" badge is the one field where a default
        // would have to be conservative.
        let status = decode::<MitmStatus>("{}").expect("an empty object decodes");
        assert!(!status.authority.exists);
        assert!(status.dns_status.is_empty());
    }

    #[test]
    fn a_broken_body_is_a_failure_rather_than_a_default() {
        assert!(decode::<MitmStatus>("truncated").is_err());
        // `dnsStatus` as a list is a shape change and has to surface, not render as no rows.
        assert!(decode::<MitmStatus>(r#"{"dnsStatus": []}"#).is_err());
    }
}
