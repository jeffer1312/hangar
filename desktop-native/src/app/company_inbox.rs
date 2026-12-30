//! Caixa de entrada de convites da Empresa (Compartilhar sessão e Pedidos de par):
//! polling discreto (sem banner em erro transitório), badge na barra lateral/trilho/abas e diálogo
//! de aceite com escolha de sessão aberta de qualquer máquina própria ou abertura de nova sessão.
use std::collections::{HashMap, HashSet};

use super::invite::{device_label, existing_invite_token, own_server_at, parse_invite_link, redeem_failure};
use super::share::{level_choice, level_label};
use super::*;
use crate::api::PairLevel;
use super::org_photo::{self, Person};
use super::create::NewSession;
use crate::api::orgs::{AcceptPairOutcome, OrgInvitesInbox, OrgSessionInvite, org_failure_text};

const POLL_EVERY: Duration = Duration::from_secs(20);
/// Sem o Connect ligado o servidor recusa todo pedido de convites: a consulta só confere de vez em quando.
const CONNECT_OFF_RECHECK: Duration = Duration::from_secs(600);

/// `connect_off_for`: há quanto tempo a última leitura disse que o Connect não está ligado.
fn should_read(connect_off_for: Option<Duration>) -> bool {
    connect_off_for.is_none_or(|elapsed| elapsed >= CONNECT_OFF_RECHECK)
}

/// Códigos em que o servidor recusa os convites por falta de vínculo ou autorização da máquina no Connect:
/// repetir a cada 20 s não resolve sozinho, então o poll espaça para `CONNECT_OFF_RECHECK`.
fn pauses_connect_poll(code: Option<&str>) -> bool {
    matches!(
        code,
        Some(
            "connect_not_linked"
                | "connect_unlinked"
                | "connect_account_machine_unknown"
                | "connect_account_machine_revoked"
                | "connect_account_machine_pending"
        )
    )
}

/// Recebidos que a leitura anterior não tinha. Na primeira leitura da conexão, só os criados depois que ela começou
/// (`since`, segundos): os que já esperavam antes não tocam.
fn new_invites(seen: Option<&HashSet<String>>, incoming: &[OrgSessionInvite], since: f64) -> Vec<OrgSessionInvite> {
    match seen {
        Some(seen) => incoming.iter().filter(|i| !seen.contains(&i.id)).cloned().collect(),
        // Folga para o relógio do Connect e o desta máquina não baterem: um convite que já esperava pode tocar uma vez.
        None => incoming.iter().filter(|i| i.created_at >= since - 120.).cloned().collect(),
    }
}

/// Quem mandou o convite, para a foto: a miniatura é pedida pela empresa do convite.
fn sender(invite: &OrgSessionInvite) -> Person<'_> {
    Person {
        slug: Some(&invite.org_slug),
        account: &invite.from_account,
        name: invite.from_display_name.as_deref(),
        avatar_url: invite.from_avatar_url.as_deref(),
        avatar_version: invite.from_avatar_version,
    }
}

/// A foto de quem mandou ao lado da linha "de quem, por qual empresa".
fn from_line(photo: Option<Arc<RenderImage>>, invite: &OrgSessionInvite, text: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(org_photo::person_photo(photo, sender(invite).shown_name(), 24.))
        .child(div().flex_1().min_w_0().text_xs().text_color(theme::muted()).whitespace_normal().child(text))
}

fn invite_text(invite: &OrgSessionInvite) -> (String, String) {
    let key = if invite.kind == "pair" { "company_invite_toast_pair" } else { "company_invite_toast_share" };
    (tr_shared("company_invite_toast_title", &[]), tr_shared(key, &[("who", &invite.from_label()), ("sessao", &invite.session_name)]))
}

fn unix_now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or_default() }

/// O ícone de convites da barra de cima e o número em vermelho dos recebidos, sem ação: a novidade desenha o mesmo.
pub(crate) fn company_invites_icon(incoming: usize, outgoing: usize, cx: &App) -> (Button, Option<Div>) {
    let tip = if incoming > 0 { tr_shared("company_inbox_badge", &[("n", &incoming.to_string())]) }
        else { tr_shared("company_inbox_sent_badge", &[("n", &outgoing.to_string())]) };
    let button = Button::new("topbar-company-invites").custom(ButtonCustomVariant::new(cx).color(transparent_black()).foreground(theme::muted())
            .hover(theme::hover()).active(theme::hover()))
        .icon(chrome::small_icon(IconName::Users, 16., if incoming > 0 { theme::text() } else { theme::muted() })).size(px(28.)).rounded(px(6.))
        .accessibility_label(tip.clone()).tooltip(tip);
    let badge = (incoming > 0).then(|| div().absolute().top(px(-3.)).right(px(-4.)).min_w(px(15.)).h(px(15.)).px(px(3.)).rounded_full()
        .bg(theme::danger()).border_1().border_color(theme::chrome()).flex().items_center().justify_center()
        .text_size(px(9.5)).font_weight(FontWeight::BOLD).text_color(gpui::white()).child(incoming.to_string()));
    (button, badge)
}

/// Extrai e normaliza o endereço da máquina de origem de um link `<endereço>/par/<código>`.
fn parse_pair_origin(link: &str) -> Option<String> {
    let url = url::Url::parse(link.trim()).ok()?;
    let host = url.host_str()?;
    let mut base = format!("{}://{}", url.scheme(), host.to_ascii_lowercase());
    if let Some(port) = url.port() {
        let default = match url.scheme() {
            "https" => 443,
            "http" => 80,
            _ => 0,
        };
        if port != default {
            base.push_str(&format!(":{port}"));
        }
    }
    Some(servers::norm(&base))
}

#[derive(Default)]
pub(in crate::app) struct CompanyInbox {
    pub(super) incoming: Vec<OrgSessionInvite>,
    pub(super) outgoing: Vec<OrgSessionInvite>,
    /// Convites já aceitos localmente (Share ou Pair) cujo `/complete` no Connect falhou, por servidor: só repetem `/complete`.
    pub(super) pending_complete: HashMap<String, HashSet<String>>,
    /// Convites enviados cuja revogação local na 8766 já terminou, preservada entre tentativas caso o DELETE remoto falhe.
    pub(super) revoked_local: HashSet<String>,
    /// Recebidos da última leitura da conexão; `None` antes da primeira, que não anuncia nada.
    seen: Option<HashSet<String>>,
    /// Convites novos que o próximo desenho anuncia; `true` = a notificação do sistema e o toque já saíram.
    announce: Vec<(OrgSessionInvite, bool)>,
    /// Quando a conexão atual começou (segundos): limite dos convites que a primeira leitura anuncia.
    since: f64,
    poll: Option<Task<()>>,
    poll_connection: u64,
    poll_seq: u64,
    /// Quando a última leitura disse que o Connect desta conexão não está ligado.
    connect_off: Option<std::time::Instant>,
    /// A última janela da caixa: com um aceite andando, abrir de novo volta a ela.
    dialog: Option<WeakEntity<CompanyInboxDialog>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenSessionChoice {
    server_key: String,
    machine_label: String,
    session_name: String,
    group: Vec<String>,
}

impl OpenSessionChoice {
    fn display(&self, multi_machine: bool) -> String {
        if multi_machine {
            format!("{} · {}", self.machine_label, self.session_name)
        } else {
            self.session_name.clone()
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PairMode {
    Existing,
    NewSession,
}

struct PairRespondState {
    invite: OrgSessionInvite,
    mode: PairMode,
    chosen: Option<usize>,
    level: PairLevel,
    new_name: Entity<InputState>,
    /// As escolhas da sessão nova (pasta, agente, conta, modo), lidas da máquina da caixa só quando o modo é escolhido.
    new_session: Option<(Entity<NewSession>, [Subscription; 2])>,
}

struct CompanyInboxDialog {
    hangar: WeakEntity<Hangar>,
    inbox_api: Api,
    active_key: String,
    active_label: String,
    runtime: tokio::runtime::Handle,
    incoming: Vec<OrgSessionInvite>,
    outgoing: Vec<OrgSessionInvite>,
    pending_complete: HashSet<String>,
    /// Aguarda reconciliação em `external_pairs` antes de liberar novo aceite após perda de rede.
    uncertain_pairs: HashMap<String, (Api, String, String, Option<String>)>,
    sessions: Vec<OpenSessionChoice>,
    multi_machine: bool,
    responding: Option<PairRespondState>,
    reload_seq: u64,
    /// Conexão do app quando a janela abriu: leitura de outra conexão não mexe no estado dela.
    connection: u64,
    loading: bool,
    load_error: Option<String>,
    busy: bool,
    /// Aceite de par andando: leva até 3 min, então a janela pode fechar e o resultado chega como aviso.
    accepting: bool,
    /// Vivo só enquanto a janela está na tela.
    on_screen: std::rc::Weak<()>,
    error: Option<String>,
    /// O aceite foi recusado antes do resgate: o mesmo convite ainda vale.
    invite_kept: bool,
}

impl CompanyInboxDialog {
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.reload_seq += 1;
        let seq = self.reload_seq;
        self.loading = true;
        self.load_error = None;
        let api = self.inbox_api.clone();
        let task = self.runtime.spawn(async move { api.org_session_invites().await });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                // Descarta leitura iniciada antes de uma mutação ou de outra recarga.
                if this.reload_seq != seq {
                    return;
                }
                this.loading = false;
                match res {
                    Ok(OrgInvitesInbox { received: incoming, sent: outgoing }) => {
                        this.load_error = None;
                        this.incoming = incoming.clone();
                        this.outgoing = outgoing.clone();
                        let key = this.active_key.clone();
                        let connection = this.connection;
                        let _ = this.hangar.update(cx, |h, cx| {
                            if h.connection != connection { return }
                            // Uma leitura do polling já em voo traria a lista de antes e desmarcaria o que esta viu.
                            h.company_inbox.poll_seq += 1;
                            let changed = h.company_inbox.incoming != incoming || h.company_inbox.outgoing != outgoing;
                            // Visto na janela de convites: a leitura seguinte não o anuncia.
                            if let Some(seen) = h.company_inbox.seen.as_mut() { seen.extend(incoming.iter().map(|i| i.id.clone())); }
                            h.company_inbox.incoming = incoming;
                            h.company_inbox.outgoing = outgoing;
                            if let Some(set) = h.company_inbox.pending_complete.get_mut(&key) {
                                set.retain(|id| h.company_inbox.incoming.iter().any(|i| i.id == *id));
                                if set.is_empty() {
                                    h.company_inbox.pending_complete.remove(&key);
                                }
                            }
                            if changed {
                                cx.notify();
                                h.redraw(panes::Area::Nav, cx);
                            }
                        });
                    }
                    Err(err) => {
                        this.load_error = Some(org_failure_text(&err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reconcile_uncertain(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((target_api, local_session, remote_session, known_peer_addr)) = self.uncertain_pairs.get(&id).cloned() else {
            return;
        };
        self.busy = true;
        self.error = None;
        let complete_api = self.inbox_api.clone();
        let invite_id = id.clone();
        let task = self.runtime.spawn(async move {
            let peer_addr = match known_peer_addr {
                Some(addr) => addr,
                None => {
                    let link_resp = complete_api.org_invite_link(&invite_id).await.map_err(|e| org_failure_text(&e))?;
                    parse_pair_origin(&link_resp.link).ok_or_else(|| tr_shared("convite_link_invalido", &[]))?
                }
            };
            let pairs = target_api.external_pairs().await.map_err(|e| org_failure_text(&e))?;
            let found = pairs.iter().any(|p| {
                p.local_session == local_session
                    && p.session == remote_session
                    && servers::norm(&p.address) == peer_addr
            });
            if !found {
                return Ok::<_, String>(None);
            }
            let complete_ok = complete_api.org_invite_complete(&invite_id).await.is_ok();
            Ok(Some(complete_ok))
        });
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(tr("network_error")));
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match res {
                    Ok(Some(true)) => {
                        this.reload_seq += 1;
                        this.uncertain_pairs.remove(&id);
                        this.clear_pending_complete(&id, cx);
                        this.incoming.retain(|i| i.id != id);
                        let id_rm = id.clone();
                        let _ = this.hangar.update(cx, |h, cx| {
                            h.company_inbox.incoming.retain(|i| i.id != id_rm);
                            h.company_inbox.poll_seq += 1;
                            h.redraw(panes::Area::Nav, cx);
                            h.refresh_company_inbox(cx);
                        });
                        window.close_all_dialogs(cx);
                        window.push_notification(Notification::info(tr_shared("company_inbox_accepted_pair", &[])), cx);
                    }
                    Ok(Some(false)) => {
                        this.reload_seq += 1;
                        this.uncertain_pairs.remove(&id);
                        this.mark_pending_complete(&id, cx);
                        cx.notify();
                    }
                    Ok(None) => {
                        this.uncertain_pairs.remove(&id);
                        cx.notify();
                    }
                    Err(msg) => {
                        this.error = Some(msg);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }
    fn sync_from_hangar(&mut self, cx: &mut Context<Self>) {
        let _ = self.hangar.update(cx, |h, cx| {
            h.company_inbox.poll_seq += 1;
            h.refresh_company_inbox(cx);
        });
    }

    fn mark_pending_complete(&mut self, id: &str, cx: &mut Context<Self>) {
        self.pending_complete.insert(id.to_owned());
        let owned = id.to_owned();
        let key = self.active_key.clone();
        let _ = self.hangar.update(cx, |h, _| {
            h.company_inbox.pending_complete.entry(key).or_default().insert(owned);
        });
    }

    fn clear_pending_complete(&mut self, id: &str, cx: &mut Context<Self>) {
        self.pending_complete.remove(id);
        let owned = id.to_owned();
        let key = self.active_key.clone();
        let _ = self.hangar.update(cx, |h, _| {
            if let Some(set) = h.company_inbox.pending_complete.get_mut(&key) {
                set.remove(&owned);
                if set.is_empty() {
                    h.company_inbox.pending_complete.remove(&key);
                }
            }
        });
    }

    fn retry_complete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let api = self.inbox_api.clone();
        let target_id = id.clone();
        let task = self.runtime.spawn(async move { api.org_invite_complete(&target_id).await });
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match res {
                    Ok(_) => {
                        this.reload_seq += 1;
                        this.clear_pending_complete(&id, cx);
                        this.incoming.retain(|i| i.id != id);
                        let id_rm = id.clone();
                        let _ = this.hangar.update(cx, |h, cx| {
                            h.company_inbox.incoming.retain(|i| i.id != id_rm);
                            h.company_inbox.poll_seq += 1;
                            h.redraw(panes::Area::Nav, cx);
                            h.refresh_company_inbox(cx);
                        });
                        window.push_notification(Notification::info(tr_shared("company_inbox_accepted_pair", &[])), cx);
                    }
                    Err(e) => this.error = Some(org_failure_text(&e)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn accept_share(&mut self, invite: OrgSessionInvite, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let inbox_api = self.inbox_api.clone();
        let invite_id = invite.id.clone();
        let device = device_label();
        let existing_servers = self
            .hangar
            .read_with(cx, |h, _| h.servers.clone())
            .unwrap_or_default();
        let task = self.runtime.spawn(async move {
            let link_resp = inbox_api.org_invite_link(&invite_id).await.map_err(|e| org_failure_text(&e))?;
            let Some((address, code)) = parse_invite_link(&link_resp.link) else {
                return Err(tr_shared("convite_link_invalido", &[]));
            };
            if own_server_at(&existing_servers, &address) {
                return Err(tr("invite_own_server"));
            }
            let existing = existing_invite_token(&existing_servers, &address);
            let host = |a: &str| url::Url::parse(a).ok().map(|u| (u.host_str().map(str::to_owned), u.port_or_known_default()));
            let redeemed = api::redeem_invite(&address, &code, &device, existing.as_deref())
                .await
                .map_err(|e| redeem_failure(&e))
                .map(|mut r| {
                    if host(&r.address).is_none() || host(&r.address) != host(&address) {
                        r.address = address.clone();
                    }
                    r
                })?;
            Ok::<_, String>(redeemed)
        });
        let invite_id_done = invite.id.clone();
        let complete_api = self.inbox_api.clone();
        let runtime = self.runtime.clone();
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(tr("network_error")));
            let installed = this
                .update_in(cx, |this, window, cx| match res {
                    Ok(redeemed) => {
                        let added = this
                            .hangar
                            .update(cx, |h, cx| {
                                h.forget_question();
                                h.add_invite_server(redeemed, window, cx)
                            })
                            .unwrap_or(false);
                        if !added {
                            this.busy = false;
                            this.error = Some(tr("invite_own_server"));
                            cx.notify();
                        }
                        added
                    }
                    Err(msg) => {
                        this.busy = false;
                        this.error = Some(msg);
                        cx.notify();
                        false
                    }
                })
                .unwrap_or(false);
            if !installed {
                return;
            }
            let id_complete = invite_id_done.clone();
            let complete_ok = runtime
                .spawn(async move { complete_api.org_invite_complete(&id_complete).await.is_ok() })
                .await
                .unwrap_or(false);
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                if complete_ok {
                    this.reload_seq += 1;
                    this.clear_pending_complete(&invite_id_done, cx);
                    this.incoming.retain(|i| i.id != invite_id_done);
                    let id_rm = invite_id_done.clone();
                    let _ = this.hangar.update(cx, |h, cx| {
                        h.company_inbox.incoming.retain(|i| i.id != id_rm);
                        h.company_inbox.poll_seq += 1;
                        h.refresh_company_inbox(cx);
                    });
                    window.close_all_dialogs(cx);
                    window.push_notification(Notification::info(tr_shared("company_inbox_accepted_share", &[])), cx);
                } else {
                    // Falha de `/complete` não abre aviso nem erro transitório na tela: mantém apenas a ação "Finalizar no Connect".
                    this.mark_pending_complete(&invite_id_done, cx);
                    this.sync_from_hangar(cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn decline(&mut self, id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let api = self.inbox_api.clone();
        let target_id = id.clone();
        let task = self.runtime.spawn(async move { api.org_invite_decline(&target_id).await });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Ok(_) => {
                        this.reload_seq += 1;
                        this.incoming.retain(|i| i.id != id);
                        this.clear_pending_complete(&id, cx);
                        if this.responding.as_ref().is_some_and(|r| r.invite.id == id) {
                            this.responding = None;
                        }
                        let id_rm = id.clone();
                        let _ = this.hangar.update(cx, |h, _| {
                            h.company_inbox.incoming.retain(|i| i.id != id_rm);
                            h.company_inbox.poll_seq += 1;
                        });
                        this.sync_from_hangar(cx);
                    }
                    Err(e) => this.error = Some(org_failure_text(&e)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn cancel_outgoing(&mut self, id: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let api = self.inbox_api.clone();
        let active_key = self.active_key.clone();
        let other_apis: Vec<Api> = self
            .hangar
            .read_with(cx, |h, _| {
                h.servers.iter()
                    .filter(|s| !s.invite && !s.disabled)
                    .map(|s| servers::norm(&s.address))
                    .filter(|k| *k != active_key)
                    .filter_map(|k| h.machine_api(&k))
                    .collect()
            })
            .unwrap_or_default();
        let already_revoked = self
            .hangar
            .read_with(cx, |h, _| h.company_inbox.revoked_local.contains(&id))
            .unwrap_or(false);
        let target_id = id.clone();
        let task = self.runtime.spawn(async move {
            let mut revoked_anywhere = already_revoked;
            if !revoked_anywhere {
                // Tenta primeiro revogar na máquina ativa se ela for a origem; senão tenta nas outras máquinas próprias.
                revoked_anywhere = match api.org_invite_revoke_local(&target_id).await {
                    Ok(found) => found,
                    Err(e) => return (false, Err(org_failure_text(&e))),
                };
                let mut first_http_err: Option<String> = None;
                if !revoked_anywhere {
                    for other in other_apis {
                        match other.org_invite_revoke_local(&target_id).await {
                            Ok(true) => {
                                revoked_anywhere = true;
                                break;
                            }
                            Ok(false) => {}
                            Err(e) if e.status.is_some() => {
                                if first_http_err.is_none() {
                                    first_http_err = Some(org_failure_text(&e));
                                }
                            }
                            Err(_) => {}
                        }
                    }
                }
                if !revoked_anywhere {
                    return (
                        false,
                        Err(first_http_err.unwrap_or_else(|| tr_shared("company_inbox_cancel_origin_unreachable", &[]))),
                    );
                }
            }
            match api.org_invite_cancel(&target_id).await {
                Ok(_) => (revoked_anywhere, Ok(())),
                Err(e) => (revoked_anywhere, Err(org_failure_text(&e))),
            }
        });
        cx.spawn(async move |this, cx| {
            let (revoked_anywhere, res) = task.await.unwrap_or_else(|_| (already_revoked, Err(tr("network_error"))));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match res {
                    Ok(()) => {
                        this.reload_seq += 1;
                        this.outgoing.retain(|i| i.id != id);
                        let id_rm = id.clone();
                        let _ = this.hangar.update(cx, |h, cx| {
                            h.company_inbox.outgoing.retain(|i| i.id != id_rm);
                            h.company_inbox.revoked_local.remove(&id_rm);
                            h.company_inbox.poll_seq += 1;
                            h.redraw(panes::Area::Nav, cx);
                        });
                        this.sync_from_hangar(cx);
                    }
                    Err(msg) => {
                        if revoked_anywhere {
                            let id_keep = id.clone();
                            let _ = this.hangar.update(cx, |h, _| {
                                h.company_inbox.revoked_local.insert(id_keep);
                            });
                        }
                        this.error = Some(msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn start_respond_pair(&mut self, invite: OrgSessionInvite, window: &mut Window, cx: &mut Context<Self>) {
        let mode = if self.sessions.is_empty() { PairMode::NewSession } else { PairMode::Existing };
        let chosen = (!self.sessions.is_empty()).then_some(0);
        let new_name = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("company_inbox_new_name_placeholder", &[])));
        (self.error, self.invite_kept) = (None, false);
        self.responding = Some(PairRespondState {
            invite,
            mode,
            chosen,
            level: PairLevel::View,
            new_name,
            new_session: None,
        });
        if mode == PairMode::NewSession { self.ensure_new_session(window, cx); }
        cx.notify();
    }

    /// A sessão nova nasce na máquina da caixa: as escolhas leem as listas dela, uma vez por resposta.
    fn ensure_new_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.responding.as_ref().is_none_or(|r| r.new_session.is_some()) { return; }
        let api = self.inbox_api.clone();
        // Depois do efeito atual: quem abriu a resposta pode estar dentro de uma atualização da janela.
        cx.defer_in(window, move |this, window, cx| {
            if this.responding.as_ref().is_none_or(|r| r.new_session.is_some()) { return; }
            let Ok(view) = this.hangar.update(cx, |h, cx| h.pair_new_session(api, window, cx)) else { return };
            this.attach_new_session(view, cx);
        });
    }

    fn attach_new_session(&mut self, view: Entity<NewSession>, cx: &mut Context<Self>) {
        let Some(r) = self.responding.as_mut() else { return };
        let observed = cx.observe(&view, |_, _, cx| cx.notify());
        // A branch automática da worktree nova sai do nome do aceite: a validação e o pedido usam o mesmo.
        let name = r.new_name.read(cx).value().trim().to_owned();
        view.update(cx, |view, cx| view.set_pair_name(name, cx));
        let named = view.clone();
        let typed = cx.subscribe(&r.new_name, move |_, input, event: &InputEvent, cx| if matches!(event, InputEvent::Change) {
            let name = input.read(cx).value().trim().to_owned();
            named.update(cx, |view, cx| view.set_pair_name(name, cx));
        });
        r.new_session = Some((view, [observed, typed]));
        cx.notify();
    }

    fn set_new_session_busy(&self, busy: bool, cx: &mut Context<Self>) {
        if let Some((view, _)) = self.responding.as_ref().and_then(|r| r.new_session.as_ref()) {
            view.update(cx, |view, cx| view.set_pair_busy(busy, cx));
        }
    }

    fn confirm_respond_pair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.invite_kept = false;
        let Some(state) = self.responding.as_ref() else { return };
        let invite_id = state.invite.id.clone();
        let level = state.level;
        let inbox_api = self.inbox_api.clone();
        let active_key = self.active_key.clone();

        enum Plan {
            ActiveExisting(String),
            RemoteExisting(Api, String),
            ActiveNew(Value),
        }

        let plan = match state.mode {
            PairMode::Existing => {
                let Some(choice) = state.chosen.and_then(|i| self.sessions.get(i)).cloned() else {
                    self.error = Some(tr("par_escolha_sessao"));
                    cx.notify();
                    return;
                };
                if choice.server_key == active_key {
                    Plan::ActiveExisting(choice.session_name)
                } else {
                    let remote_api = self
                        .hangar
                        .read_with(cx, |h, _| h.machine_api(&choice.server_key))
                        .ok()
                        .flatten();
                    let Some(target_api) = remote_api else {
                        self.error = Some(tr("connection_failed"));
                        cx.notify();
                        return;
                    };
                    Plan::RemoteExisting(target_api, choice.session_name)
                }
            }
            PairMode::NewSession => {
                let name = state.new_name.read(cx).value().trim().to_owned();
                if name.is_empty() {
                    self.error = Some(tr_shared("company_inbox_new_name_placeholder", &[]));
                    cx.notify();
                    return;
                }
                let Some((view, _)) = state.new_session.as_ref() else { return };
                if !view.read(cx).can_create(cx) { return; }
                Plan::ActiveNew(view.read(cx).pair_body(&name, cx))
            }
        };

        self.busy = true;
        self.accepting = true;
        self.error = None;
        self.set_new_session_busy(true, cx);
        enum PairRunResult {
            Done { complete_pending: bool },
            Uncertain {
                msg: String,
                target_api: Api,
                local_session: String,
                remote_session: String,
                peer_addr: Option<String>,
            },
            Failed { msg: String, created_session: Option<String>, invite_kept: bool },
        }

        let req_invite_id = invite_id.clone();
        let remote_session = state.invite.session_name.clone();
        let task = self.runtime.spawn(async move {
            let reconcile = |api: Api,
                             complete_api: Api,
                             req_id: String,
                             local_s: String,
                             rem_s: String,
                             known_peer_addr: Option<String>,
                             msg: String| async move {
                let peer_addr = match known_peer_addr {
                    Some(addr) => Some(addr),
                    None => complete_api
                        .org_invite_link(&req_id)
                        .await
                        .ok()
                        .and_then(|l| parse_pair_origin(&l.link)),
                };
                if let Some(ref expected_addr) = peer_addr
                    && let Ok(pairs) = api.external_pairs().await
                    && pairs.iter().any(|p| {
                        p.local_session == local_s
                            && p.session == rem_s
                            && servers::norm(&p.address) == *expected_addr
                    })
                {
                    let complete_pending = complete_api.org_invite_complete(&req_id).await.is_err();
                    return PairRunResult::Done { complete_pending };
                }
                PairRunResult::Uncertain {
                    msg,
                    target_api: api,
                    local_session: local_s,
                    remote_session: rem_s,
                    peer_addr,
                }
            };
            match plan {
                Plan::ActiveExisting(session) => match inbox_api.org_accept_pair(&req_invite_id, Some(&session), None, level).await {
                    AcceptPairOutcome::Done { complete_pending } => PairRunResult::Done { complete_pending },
                    AcceptPairOutcome::Failed { error, created_session: _ } if error.uncertain => {
                        reconcile(inbox_api.clone(), inbox_api, req_invite_id, session, remote_session, None, org_failure_text(&error)).await
                    }
                    AcceptPairOutcome::Failed { error, created_session } => PairRunResult::Failed {
                        msg: org_failure_text(&error),
                        created_session,
                        invite_kept: error.code.as_deref() == Some("share_reach_failed"),
                    },
                },
                Plan::ActiveNew(new_session) => {
                    let expected_name = new_session.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
                    match inbox_api.org_accept_pair(&req_invite_id, None, Some(new_session), level).await {
                        AcceptPairOutcome::Done { complete_pending } => PairRunResult::Done { complete_pending },
                        AcceptPairOutcome::Failed { error, created_session } if error.uncertain => {
                            let local = created_session.unwrap_or(expected_name);
                            reconcile(inbox_api.clone(), inbox_api, req_invite_id, local, remote_session, None, org_failure_text(&error)).await
                        }
                        AcceptPairOutcome::Failed { error, created_session } => PairRunResult::Failed {
                            msg: org_failure_text(&error),
                            created_session,
                            invite_kept: error.code.as_deref() == Some("share_reach_failed"),
                        },
                    }
                }
                Plan::RemoteExisting(target_api, session) => {
                    // Máquina destino diferente: busca o link na máquina com Connect, aceita na destino e finaliza.
                    let link_resp = match inbox_api.org_invite_link(&req_invite_id).await {
                        Ok(v) => v,
                        Err(e) => return PairRunResult::Failed { msg: org_failure_text(&e), created_session: None, invite_kept: false },
                    };
                    let peer_addr = parse_pair_origin(&link_resp.link);
                    if let Err(e) = target_api.accept_pair(&session, &link_resp.link, level).await {
                        if let crate::api::ShareFailure::Other(ref f) = e
                            && f.uncertain
                        {
                            return reconcile(target_api, inbox_api, req_invite_id, session, remote_session, peer_addr, org_failure_text(f)).await;
                        }
                        let invite_kept = matches!(e, crate::api::ShareFailure::Unreachable { .. });
                        let msg = match e {
                            crate::api::ShareFailure::Other(f) => org_failure_text(&f),
                            crate::api::ShareFailure::NeedsRust => tr_shared("share_create_needs_rust", &[]),
                            crate::api::ShareFailure::Blocked(_) => tr_shared("compartilhar_pre_requisito", &[]),
                            crate::api::ShareFailure::Unreachable { stage, .. } => crate::api::invite_kept_text(&crate::api::reach_failure_text(&stage)),
                        };
                        return PairRunResult::Failed { msg, created_session: None, invite_kept };
                    }
                    let complete_pending = inbox_api.org_invite_complete(&req_invite_id).await.is_err();
                    PairRunResult::Done { complete_pending }
                }
            }
        });

        // Janela fechada no meio do aceite: o estado segue vivo até o resultado chegar.
        let keep = cx.entity();
        cx.spawn_in(window, async move |this, cx| {
            let _keep = keep;
            let res = task.await.unwrap_or_else(|_| PairRunResult::Failed { msg: tr("network_error"), created_session: None, invite_kept: false });
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                this.accepting = false;
                this.set_new_session_busy(false, cx);
                let shown = this.on_screen.upgrade().is_some();
                match res {
                    PairRunResult::Done { complete_pending: false } => {
                        this.reload_seq += 1;
                        this.uncertain_pairs.remove(&invite_id);
                        this.clear_pending_complete(&invite_id, cx);
                        this.incoming.retain(|i| i.id != invite_id);
                        this.responding = None;
                        let id_rm = invite_id.clone();
                        let _ = this.hangar.update(cx, |h, cx| {
                            h.company_inbox.incoming.retain(|i| i.id != id_rm);
                            h.company_inbox.poll_seq += 1;
                            h.redraw(panes::Area::Nav, cx);
                        });
                        this.sync_from_hangar(cx);
                        if shown { window.close_all_dialogs(cx); }
                        window.push_notification(Notification::info(tr_shared("company_inbox_accepted_pair", &[])), cx);
                    }
                    PairRunResult::Done { complete_pending: true } => {
                        // Com a janela aberta, falha de `/complete` não abre aviso nem erro: mantém apenas a ação "Finalizar no Connect".
                        this.reload_seq += 1;
                        this.uncertain_pairs.remove(&invite_id);
                        this.mark_pending_complete(&invite_id, cx);
                        if !shown { window.push_notification(Notification::info(tr_shared("company_inbox_accepted_pair_pending", &[])), cx); }
                        this.responding = None;
                        cx.notify();
                    }
                    PairRunResult::Uncertain { msg, target_api, local_session, remote_session, peer_addr } => {
                        this.uncertain_pairs.insert(invite_id.clone(), (target_api, local_session, remote_session, peer_addr));
                        this.responding = None;
                        this.error = Some(msg);
                        cx.notify();
                    }
                    PairRunResult::Failed { msg, created_session, invite_kept } => {
                        if let Some(created) = created_session {
                            let idx = match this.sessions.iter().position(|s| s.server_key == this.active_key && s.session_name == created) {
                                Some(i) => i,
                                None => {
                                    this.sessions.push(OpenSessionChoice {
                                        server_key: this.active_key.clone(),
                                        machine_label: this.active_label.clone(),
                                        session_name: created.clone(),
                                        group: Vec::new(),
                                    });
                                    this.sessions.len() - 1
                                }
                            };
                            if let Some(st) = this.responding.as_mut() {
                                st.mode = PairMode::Existing;
                                st.chosen = Some(idx);
                            }
                            this.error = Some(format!(
                                "{msg} — {}",
                                tr_shared("company_inbox_session_created_retry", &[("session", &created)])
                            ));
                        } else {
                            (this.error, this.invite_kept) = (Some(msg), invite_kept);
                        }
                        cx.notify();
                    }
                }
                if !shown && let Some(error) = this.error.clone() { window.push_notification(Notification::error(error), cx); }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for CompanyInboxDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Com as escolhas da sessão nova e um menu aberto, o conteúdo passa da altura da janela: ele rola dentro do diálogo.
        let mut root = div().id("company-inbox").flex().flex_col().gap_3().max_h((window.viewport_size().height - px(260.)).max(px(240.))).overflow_y_scroll();
        if let Some(err) = self.error.clone() {
            root = root.child(
                div()
                    .id("company-inbox-error")
                    .role(Role::Alert)
                    .p_2()
                    .rounded_md()
                    .bg(theme::inset())
                    .text_sm()
                    .text_color(theme::danger())
                    .whitespace_normal()
                    .child(err),
            );
        }

        if let Some(state) = self.responding.as_ref() {
            let invite = state.invite.clone();
            let mode = state.mode;
            let chosen = state.chosen;
            let level = state.level;
            let new_name = state.new_name.clone();
            let new_session = state.new_session.as_ref().map(|(view, _)| view.clone());
            let group = if mode == PairMode::Existing {
                chosen.and_then(|i| self.sessions.get(i)).map(|s| s.group.clone()).unwrap_or_default()
            } else {
                Vec::new()
            };
            let org_title = invite.org_name.as_deref().unwrap_or(&invite.org_slug);
            let photo = org_photo::photo(&self.inbox_api, &self.runtime, sender(&invite), cx);

            let mut panel = div()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(tr_shared("company_inbox_accept_title", &[])))
                .child(from_line(photo, &invite, tr_shared("company_inbox_from", &[("who", &invite.from_label()), ("org", org_title)])))
                .when_some(invite.note.clone().filter(|n| !n.trim().is_empty()), |el, note| {
                    el.child(div().p_2().rounded_md().bg(theme::inset()).text_xs().whitespace_normal().child(note))
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("company-pair-mode-existing")
                                .small()
                                .when(mode == PairMode::Existing, |b| b.primary())
                                .label(tr_shared("company_inbox_pick_existing", &[]))
                                .disabled(self.busy)
                                .on_click(cx.listener(|d, _, window, cx| {
                                    if let Some(r) = d.responding.as_mut() {
                                        r.mode = PairMode::Existing;
                                    }
                                    window.refresh();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("company-pair-mode-new")
                                .small()
                                .when(mode == PairMode::NewSession, |b| b.primary())
                                .label(tr_shared("company_inbox_open_new", &[]))
                                .disabled(self.busy)
                                .on_click(cx.listener(|d, _, window, cx| {
                                    if let Some(r) = d.responding.as_mut() {
                                        r.mode = PairMode::NewSession;
                                    }
                                    d.ensure_new_session(window, cx);
                                    // A largura do diálogo é lida pela camada dos diálogos, não por esta vista.
                                    window.refresh();
                                    cx.notify();
                                })),
                        ),
                );

            match mode {
                PairMode::Existing => {
                    if self.sessions.is_empty() {
                        panel = panel.child(div().text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("company_inbox_no_sessions", &[])));
                    } else {
                        let multi = self.multi_machine;
                        panel = panel.child(div().id("company-pair-sessions").flex().flex_col().gap_1().max_h(px(160.)).overflow_y_scroll().children(
                            self.sessions.iter().enumerate().map(|(i, s)| {
                                let picked = chosen == Some(i);
                                Button::new(("company-pair-session", i))
                                    .small()
                                    .when(picked, |b| b.primary())
                                    .label(s.display(multi))
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |d, _, _, cx| {
                                        if let Some(r) = d.responding.as_mut() {
                                            r.chosen = Some(i);
                                        }
                                        cx.notify();
                                    }))
                            }),
                        ));
                    }
                }
                PairMode::NewSession => {
                    panel = panel
                        .child(Input::new(&new_name).disabled(self.busy))
                        .children(new_session.as_ref().map(|view| view.update(cx, |view, cx| view.render_pair_choices(cx))));
                }
            }

            panel = panel
                .child(level_choice(
                    "company-inbox-pair-level",
                    tr_shared("pair_level_title", &[]),
                    &group,
                    Some(level),
                    self.busy,
                    |d: &mut CompanyInboxDialog, lv, cx| {
                        if let Some(r) = d.responding.as_mut() {
                            r.level = lv;
                        }
                        cx.notify();
                    },
                    cx,
                ))
                .when(self.busy, |el| {
                    el.child(div().id("company-pair-checking").role(Role::Status).text_xs().text_color(theme::muted()).whitespace_normal().child(tr_shared("pair_accept_checking", &[])))
                })
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("company-pair-back")
                                .ghost()
                                .small()
                                .label(tr_shared("comum_voltar", &[]))
                                .disabled(self.busy)
                                .on_click(cx.listener(|d, _, _, cx| {
                                    d.responding = None;
                                    d.error = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("company-pair-confirm")
                                .primary()
                                .small()
                                .label(tr_shared(if self.busy { "pair_accept_preparing" } else if self.invite_kept { "share_reach_retry" }
                                    else { "company_inbox_confirm_pair" }, &[]))
                                .disabled(self.busy || (mode == PairMode::NewSession && !new_session.as_ref().is_some_and(|view| view.read(cx).can_create(cx))))
                                .on_click(cx.listener(|d, _, window, cx| d.confirm_respond_pair(window, cx))),
                        ),
                );
            return root.child(panel);
        }

        if self.loading && self.incoming.is_empty() {
            root = root.child(div().text_sm().text_color(theme::muted()).child(tr_shared("company_loading", &[])));
        } else if let Some(err) = self.load_error.clone()
            && self.incoming.is_empty()
        {
            root = root
                .child(div().text_sm().text_color(theme::danger()).whitespace_normal().child(err))
                .child(
                    div().child(
                        Button::new("company-inbox-retry-load")
                            .outline()
                            .small()
                            .label(tr_shared("company_retry", &[]))
                            .disabled(self.busy)
                            .on_click(cx.listener(|d, _, _, cx| d.reload(cx))),
                    ),
                );
        } else if self.incoming.is_empty() {
            root = root.child(div().text_sm().text_color(theme::muted()).child(tr_shared("company_inbox_empty", &[])));
        } else {
            let photos: Vec<_> = self.incoming.iter().map(|inv| org_photo::photo(&self.inbox_api, &self.runtime, sender(inv), cx)).collect();
            root = root.children(self.incoming.iter().zip(photos).enumerate().map(|(i, (inv, photo))| {
                let is_pair = inv.kind == "pair";
                let kind_label = tr_shared(if is_pair { "company_inbox_kind_pair" } else { "company_inbox_kind_share" }, &[]);
                let org_title = inv.org_name.as_deref().unwrap_or(&inv.org_slug);
                let inv_accept = inv.clone();
                let id_decline = inv.id.clone();
                let level_badge = inv.level.as_deref().map(|lv| {
                    let pl = if lv == "full" { PairLevel::Full } else { PairLevel::View };
                    level_label(pl)
                });
                let is_pending_complete = self.pending_complete.contains(&inv.id);
                let is_uncertain = self.uncertain_pairs.contains_key(&inv.id);
                let id_complete = inv.id.clone();
                let id_reconcile = inv.id.clone();
                div()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(kind_label))
                            .when_some(level_badge, |el, lb| el.child(div().text_xs().text_color(theme::muted()).child(lb))),
                    )
                    .child(from_line(photo, inv, tr_shared("company_inbox_from", &[("who", &inv.from_label()), ("org", org_title)])))
                    .when(!inv.session_name.trim().is_empty(), |el| {
                        el.child(div().font_family(theme::MONO).text_xs().child(inv.session_name.clone()))
                    })
                    .when_some(inv.note.clone().filter(|s| !s.trim().is_empty()), |el, n| {
                        el.child(div().text_xs().whitespace_normal().child(n))
                    })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .pt_1()
                            .when(is_pending_complete, |el| {
                                el.child(
                                    Button::new(("company-inbox-finish", i))
                                        .primary()
                                        .small()
                                        .label(tr_shared("company_inbox_finish_connect", &[]))
                                        .disabled(self.busy)
                                        .on_click(cx.listener(move |d, _, window, cx| d.retry_complete(id_complete.clone(), window, cx))),
                                )
                            })
                            .when(!is_pending_complete && is_uncertain, |el| {
                                el.child(
                                    Button::new(("company-inbox-reconcile", i))
                                        .primary()
                                        .small()
                                        .label(tr_shared("company_retry", &[]))
                                        .disabled(self.busy)
                                        .on_click(cx.listener(move |d, _, window, cx| d.reconcile_uncertain(id_reconcile.clone(), window, cx))),
                                )
                            })
                            .when(!is_pending_complete && !is_uncertain, |el| {
                                el.child(
                                    Button::new(("company-inbox-accept", i))
                                        .primary()
                                        .small()
                                        .label(tr_shared(if is_pair { "company_inbox_respond_pair" } else { "company_inbox_open_share" }, &[]))
                                        .disabled(self.busy)
                                        .on_click(cx.listener(move |d, _, window, cx| {
                                            if is_pair {
                                                d.start_respond_pair(inv_accept.clone(), window, cx);
                                            } else {
                                                d.accept_share(inv_accept.clone(), window, cx);
                                            }
                                        })),
                                )
                                .child(
                                    Button::new(("company-inbox-decline", i))
                                        .ghost()
                                        .small()
                                        .label(tr_shared("company_inbox_decline", &[]))
                                        .disabled(self.busy)
                                        .on_click(cx.listener(move |d, _, _, cx| d.decline(id_decline.clone(), cx))),
                                )
                            }),
                    )
            }));
        }

        if !self.outgoing.is_empty() {
            root = root
                .child(chrome::section_label(tr_shared("company_inbox_pending_sent", &[])))
                .children(self.outgoing.iter().enumerate().map(|(i, inv)| {
                    let id_cancel = inv.id.clone();
                    let kind_label = tr_shared(if inv.kind == "pair" { "company_inbox_kind_pair" } else { "company_inbox_kind_share" }, &[]);
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .truncate()
                                .child(format!("{} → {} ({})", kind_label, inv.to_label(), inv.session_name)),
                        )
                        .child(
                            Button::new(("company-inbox-cancel", i))
                                .ghost()
                                .xsmall()
                                .label(tr_shared("company_share_cancel_btn", &[]))
                                .disabled(self.busy)
                                .on_click(cx.listener(move |d, _, _, cx| d.cancel_outgoing(id_cancel.clone(), cx))),
                        )
                }));
        }

        root
    }
}

impl Hangar {
    /// Inicia (ou reinicia ao trocar de servidor) o polling discreto da caixa de entrada de convites da empresa.
    pub(in crate::app) fn ensure_company_inbox_poll(&mut self, cx: &mut Context<Self>) {
        if self.company_inbox.poll.is_some() && self.company_inbox.poll_connection == self.connection {
            return;
        }
        let conn_changed = self.company_inbox.poll_connection != self.connection;
        self.company_inbox.poll_connection = self.connection;
        if conn_changed {
            self.company_inbox.incoming.clear();
            self.company_inbox.outgoing.clear();
            self.company_inbox.seen = None;
            self.company_inbox.announce.clear();
            self.company_inbox.since = unix_now();
            self.company_inbox.poll_seq += 1;
            self.company_inbox.connect_off = None;
            cx.notify();
            self.redraw(panes::Area::Nav, cx);
        }
        if self.api.is_none() || self.active_invite() {
            self.company_inbox.incoming.clear();
            self.company_inbox.outgoing.clear();
            self.company_inbox.poll = None;
            return;
        }
        self.refresh_company_inbox(cx);
        let conn = self.connection;
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_EVERY).await;
                let keep = this
                    .update(cx, |this, cx| {
                        if this.connection != conn || this.api.is_none() || this.active_invite() {
                            return false;
                        }
                        if should_read(this.company_inbox.connect_off.map(|at| at.elapsed())) {
                            this.refresh_company_inbox(cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        });
        self.company_inbox.poll = Some(task);
    }

    /// O Connect ligou: a consulta volta a cada 20 s.
    pub(in crate::app) fn wake_company_inbox(&mut self) {
        self.company_inbox.connect_off = None;
        // A recusa que já estava a caminho é de antes da ligação: descartada, não reabre a espera.
        self.company_inbox.poll_seq += 1;
    }

    pub(in crate::app) fn refresh_company_inbox(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone().filter(|_| !self.active_invite()) else { return };
        let conn = self.connection;
        let server_key = self.active_key();
        self.company_inbox.poll_seq += 1;
        let seq = self.company_inbox.poll_seq;
        let task = self.runtime.spawn(async move { api.org_session_invites().await });
        cx.spawn(async move |this, cx| {
            let result = task.await.ok();
            let _ = this.update(cx, |this, cx| {
                if this.connection != conn || this.company_inbox.poll_seq != seq {
                    return;
                }
                match result {
                    Some(Ok(OrgInvitesInbox { received: incoming, sent: outgoing })) => {
                        this.company_inbox.connect_off = None;
                        let changed = this.company_inbox.incoming != incoming || this.company_inbox.outgoing != outgoing;
                        if let Some(set) = this.company_inbox.pending_complete.get_mut(&server_key) {
                            set.retain(|id| incoming.iter().any(|i| i.id == *id));
                            if set.is_empty() {
                                this.company_inbox.pending_complete.remove(&server_key);
                            }
                        }
                        let fresh = new_invites(this.company_inbox.seen.as_ref(), &incoming, this.company_inbox.since);
                        this.company_inbox.seen = Some(incoming.iter().map(|i| i.id.clone()).collect());
                        // Janela minimizada pode não desenhar: a notificação do sistema e o toque saem já na leitura.
                        let away = !chrome::window_active();
                        if away && !fresh.is_empty() {
                            let texts: Vec<(String, String)> = fresh.iter().map(invite_text).collect();
                            this.runtime.spawn_blocking(move || for (title, body) in texts { super::show_system_notification(&title, &body) });
                            super::chime::ring();
                        }
                        this.company_inbox.announce.extend(fresh.into_iter().map(|i| (i, away)));
                        this.company_inbox.incoming = incoming;
                        this.company_inbox.outgoing = outgoing;
                        if changed {
                            cx.notify();
                            this.redraw(panes::Area::Nav, cx);
                        }
                    }
                    Some(Err(err))
                        if pauses_connect_poll(err.code.as_deref())
                            || err.code.as_deref() == Some("connect_not_running") =>
                    {
                        // Ligado e ainda subindo passa sozinho em segundos: só desligado ou não reconhecido espaça a consulta.
                        if pauses_connect_poll(err.code.as_deref()) {
                            this.company_inbox.connect_off = Some(std::time::Instant::now());
                        }
                        if !this.company_inbox.incoming.is_empty() || !this.company_inbox.outgoing.is_empty() {
                            this.company_inbox.incoming.clear();
                            this.company_inbox.outgoing.clear();
                            cx.notify();
                            this.redraw(panes::Area::Nav, cx);
                        }
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// Convites da Empresa na barra de cima. O número em vermelho conta só os recebidos e fica até a pessoa responder;
    /// só com enviados, o ícone fica sem número.
    pub(super) fn render_company_invites_button(&self, online: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (incoming, outgoing) = (self.company_inbox.incoming.len(), self.company_inbox.outgoing.len());
        if incoming == 0 && outgoing == 0 { return None }
        let (button, badge) = company_invites_icon(incoming, outgoing, cx);
        let button = button.disabled(!online).on_click(cx.listener(|this, _, window, cx| this.open_company_inbox_dialog(window, cx)));
        Some(div().relative().child(button).children(badge).into_any_element())
    }

    /// Pop-up de cada convite novo (com a notificação do sistema quando a janela está em segundo plano) e um toque. O
    /// clique abre a caixa só se a conexão ainda for a de onde o convite veio.
    pub(in crate::app) fn announce_company_invites(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut notices = Vec::new();
        for (invite, sent) in std::mem::take(&mut self.company_inbox.announce) {
            let (title, body) = invite_text(&invite);
            let (owner, connection) = (cx.entity().downgrade(), self.connection);
            let notice = Notification::new().message(body).title(title).icon(IconName::Users)
                .on_click(move |_, window, cx| { let _ = owner.update(cx, |this, cx| if this.connection == connection { this.open_company_inbox_dialog(window, cx) }); });
            if sent { window.push_notification(notice, cx) } else { notices.push(notice) }
        }
        super::chime::alert(notices, window, cx);
    }

    fn open_company_inbox_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.show_company_inbox(window, cx); }

    /// `HANGAR_NATIVE_PREVIEW=company-pair` (build de debug): a caixa já respondendo um pedido de par de amostra, em
    /// "Abrir nova sessão", com as pastas do servidor conectado.
    #[cfg(debug_assertions)]
    pub(super) fn company_pair_preview(&mut self, menu: Option<super::create::Menu>, window: &mut Window, cx: &mut Context<Self>) {
        let sample = OrgSessionInvite {
            id: "preview".into(), org_slug: "empresa-exemplo".into(), org_name: Some("Empresa Exemplo".into()), kind: "pair".into(),
            from_account: "ana".into(), from_display_name: Some("Ana Souza".into()), to_account: "voce".into(), to_display_name: None,
            level: Some("view".into()), session_name: "revisao-api".into(), note: None, created_at: 0.,
            from_avatar_url: None, from_avatar_version: 0,
        };
        let Some(api) = self.api.clone() else { return };
        // A prévia roda dentro da atualização da janela: as escolhas nascem aqui, não pelo diálogo.
        let view = self.pair_new_session(api, window, cx);
        let Some(dialog) = self.show_company_inbox(window, cx) else { return };
        dialog.update(cx, |d, cx| {
            // A leitura real da caixa não substitui a amostra.
            (d.reload_seq, d.loading, d.incoming) = (d.reload_seq + 1, false, vec![sample.clone()]);
            d.start_respond_pair(sample, window, cx);
            if let Some(r) = d.responding.as_mut() { r.mode = PairMode::NewSession; }
            d.attach_new_session(view.clone(), cx);
            if let Some(menu) = menu {
                // As listas da máquina chegam antes de o menu ser desenhado.
                cx.spawn(async move |_, cx| {
                    cx.background_executor().timer(Duration::from_secs(4)).await;
                    let _ = view.update(cx, |view, cx| view.show_pair_menu(menu, cx));
                }).detach();
            }
        });
    }

    fn show_company_inbox(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<CompanyInboxDialog>> {
        let running = self.company_inbox.dialog.as_ref().and_then(WeakEntity::upgrade)
            .filter(|d| { let d = d.read(cx); d.accepting && d.connection == self.connection });
        if let Some(dialog) = running { return Some(Self::open_inbox_window(dialog, window, cx)); }
        let inbox_api = self.api.clone()?;
        let active_key = self.active_key();
        let active_label = self.server_label(cx);
        let mut sessions: Vec<OpenSessionChoice> = self
            .sessions
            .iter()
            .filter(|s| s.state != "dead" && !s.orq())
            .map(|s| {
                let target = super::sidebar::Target::new(&active_key, &s.name);
                OpenSessionChoice {
                    server_key: active_key.clone(),
                    machine_label: active_label.clone(),
                    session_name: s.name.clone(),
                    group: self.local_group(&target),
                }
            })
            .collect();

        let mut machine_count = 1usize;
        for entry in self.servers.iter().filter(|s| !s.disabled && !s.invite) {
            let key = servers::norm(&entry.address);
            if key == active_key {
                continue;
            }
            if let Some(list) = self.remote.get(&key) {
                machine_count += 1;
                for s in list.sessions.iter().filter(|s| s.state != "dead" && !s.orq()) {
                    let target = super::sidebar::Target::new(&key, &s.name);
                    sessions.push(OpenSessionChoice {
                        server_key: key.clone(),
                        machine_label: entry.label.clone(),
                        session_name: s.name.clone(),
                        group: self.local_group(&target),
                    });
                }
            }
        }

        let hangar = cx.entity().downgrade();
        let incoming = self.company_inbox.incoming.clone();
        let outgoing = self.company_inbox.outgoing.clone();
        let pending_complete = self
            .company_inbox
            .pending_complete
            .get(&active_key)
            .cloned()
            .unwrap_or_default();
        let runtime = self.runtime.handle().clone();
        let dialog = cx.new(|_| CompanyInboxDialog {
            hangar,
            inbox_api,
            active_key,
            active_label,
            runtime,
            incoming,
            outgoing,
            pending_complete,
            uncertain_pairs: HashMap::new(),
            sessions,
            multi_machine: machine_count > 1,
            responding: None,
            reload_seq: 0,
            connection: self.connection,
            loading: true,
            load_error: None,
            busy: false,
            accepting: false,
            on_screen: std::rc::Weak::new(),
            error: None,
            invite_kept: false,
        });
        dialog.update(cx, |d, cx| d.reload(cx));
        self.company_inbox.dialog = Some(dialog.downgrade());
        Some(Self::open_inbox_window(dialog, window, cx))
    }

    fn open_inbox_window(dialog: Entity<CompanyInboxDialog>, window: &mut Window, cx: &mut Context<Self>) -> Entity<CompanyInboxDialog> {
        let on_screen = std::rc::Rc::new(());
        dialog.update(cx, |d, _| d.on_screen = std::rc::Rc::downgrade(&on_screen));
        let title = tr_shared("company_inbox_title", &[]);
        let shown = dialog.clone();
        window.open_dialog(cx, move |d, window, cx| {
            let _on_screen = &on_screen;
            let locked = { let d = dialog.read(cx); d.busy && !d.accepting };
            // As escolhas da sessão nova trazem o menu de modelos, com trilho e duas colunas: o diálogo alarga.
            let wide = dialog.read(cx).responding.as_ref().is_some_and(|r| r.mode == PairMode::NewSession);
            popup::dialog(d)
                .w(px(if wide { 760. } else { 540. }).min(window.viewport_size().width * 0.94))
                .title(title.clone())
                .child(dialog.clone())
                .keyboard(!locked)
                .overlay_closable(!locked)
                .close_button(!locked)
        });
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    /// Sem o Connect ligado o servidor recusa todo pedido de convites: depois da recusa, a consulta só lê de novo após 10 min.
    #[test]
    fn invites_poll_waits_ten_minutes_after_connect_said_off() {
        assert!(should_read(None), "Connect ligado ou nunca recusado lê a cada volta");
        assert!(!should_read(Some(Duration::from_secs(20))));
        assert!(!should_read(Some(Duration::from_secs(599))));
        assert!(should_read(Some(Duration::from_secs(600))));
    }

    #[test]
    fn invites_poll_pauses_on_unlinked_and_unrecognized_machine_but_not_while_starting() {
        for code in [
            "connect_not_linked",
            "connect_unlinked",
            "connect_account_machine_unknown",
            "connect_account_machine_revoked",
            "connect_account_machine_pending",
        ] {
            assert!(pauses_connect_poll(Some(code)), "{code}");
        }
        assert!(!pauses_connect_poll(Some("connect_not_running")));
        assert!(!pauses_connect_poll(Some("connect_service_unreachable")));
        assert!(!pauses_connect_poll(None));
    }
}
