//! As outras máquinas no Status: o retrato de cada uma pedido direto ao servidor dela (`GET /api/status`), para
//! o trilho do popover, o número do ícone e a página. Um pedido por máquina de cada vez; o último retrato bom vale 90 s.
use std::collections::HashMap;
use std::time::Instant;

use serde_json::Value;

use hangar_api::status::{MachineState, StatusSnapshot};

use super::*;
use super::device::DeviceReply;
use super::pulse::{self, Icon, Reach, RailItem};
use super::settings::Page;

/// O relógio que decide quem pede de novo; os prazos abaixo são múltiplos dele.
const TICK: Duration = Duration::from_secs(5);
/// Retrato mais velho que isto não conta mais: nem no número do ícone, nem no trilho.
pub(super) const STALE: Duration = Duration::from_secs(90);
const PAGE_EVERY: Duration = Duration::from_secs(5);
const OPEN_EVERY: Duration = Duration::from_secs(10);
/// Abaixo dos 30 s em que a outra máquina mantém o produtor do retrato depois do último pedido: não o religa a cada vez.
const CLOSED_EVERY: Duration = Duration::from_secs(25);
/// O primeiro pedido a uma máquina espera o produtor dela subir (FIRST_WAIT) e a rede.
const TIMEOUT: u64 = 30;

/// O que o relógio e os pedidos mandam ao `Hangar`. `full`: o pedido foi do retrato completo, não do leve.
pub(in crate::app) enum PeerReply {
    Tick,
    Snapshot { id: String, api: Api, seq: u64, full: bool, result: Result<Value, Failure> },
}

/// O ícone da barra: o desta máquina, o com as outras somadas e os problemas de cada outra, pelo nome.
pub(in crate::app) struct HealthIcon { pub local: Icon, pub icon: Icon, pub remote: Vec<(String, usize)> }

#[derive(Clone, Copy, PartialEq, Eq)]
enum RequestOrigin { Automatic, Manual }

#[derive(Default)]
struct Peer {
    snapshot: Option<(Box<StatusSnapshot>, Instant)>,
    /// O retrato guardado é o completo: o leve vem sem o histórico da CPU e as séries das partes.
    full: bool,
    error: Option<Failure>,
    in_flight: Option<(RequestOrigin, u64)>,
    request_seq: u64,
    queued_refresh: bool,
    manual_failure: bool,
    tried: Option<Instant>,
    /// Falhas seguidas: espaçam o próximo pedido (`backoff`); zeram com resposta, com o tentar de novo ou com o estado
    /// da máquina mudando na lista desta.
    fails: u32,
    /// O estado da máquina na lista desta da última vez que o trilho foi montado.
    state: Option<MachineState>,
    /// Credencial usada no último pedido, para descartar resposta de token antigo.
    credential: Option<Api>,
}

/// O estado de um retrato de `age` atrás (`None`: nenhum ainda): o último bom vale até ficar velho, mesmo com o pedido
/// seguinte falhando.
fn look(age: Option<Duration>, failed: bool) -> Reach {
    match age {
        Some(age) if age < STALE => Reach::Ready,
        _ if failed => Reach::Failed,
        _ => Reach::Loading,
    }
}

/// Um pedido por máquina; o próximo só depois do prazo, com meio relógio de folga (os dois não andam no mesmo compasso).
fn due(busy: bool, since: Option<Duration>, every: Duration) -> bool { !busy && since.is_none_or(|since| since + TICK / 2 >= every) }

/// A espera mínima depois de `fails` falhas seguidas: máquina de pé que sempre recusa (Hangar antigo, 502) não é pedida
/// no ritmo normal para sempre, enchendo o log e o diário.
fn backoff(fails: u32) -> Duration {
    const STEPS: [u64; 5] = [30, 60, 120, 300, 600];
    match fails { 0 => Duration::ZERO, n => Duration::from_secs(STEPS[(n as usize - 1).min(STEPS.len() - 1)]) }
}

impl Peer {
    fn sync_credential(&mut self, current: &Api) -> bool {
        let changed = self.credential.as_ref().is_some_and(|prev| !prev.same_credential(current));
        if changed {
            (self.snapshot, self.full, self.error, self.in_flight, self.queued_refresh, self.manual_failure, self.tried, self.fails) =
                (None, false, None, None, false, false, None, 0);
        }
        self.credential = Some(current.clone());
        changed
    }

    fn start(&mut self, now: Instant, every: Duration) -> Option<u64> {
        if !self.due(now, every) { return None; }
        let origin = if std::mem::take(&mut self.queued_refresh) {
            (self.error, self.fails, self.manual_failure) = (None, 0, false);
            RequestOrigin::Manual
        } else { RequestOrigin::Automatic };
        self.request_seq = self.request_seq.wrapping_add(1);
        let seq = self.request_seq;
        self.in_flight = Some((origin, seq));
        self.tried = Some(now);
        Some(seq)
    }

    fn finish(&mut self, result: Result<StatusSnapshot, Failure>, full: bool, now: Instant) {
        self.manual_failure = self.in_flight.take().is_some_and(|(origin, _)| origin == RequestOrigin::Manual) && result.is_err();
        match result {
            Ok(snapshot) => {
                (self.snapshot, self.full, self.error, self.fails) = (Some((Box::new(snapshot), now)), full, None, 0);
            }
            Err(error) => {
                self.fails += 1;
                self.error = Some(error);
            }
        }
    }

    /// Aplica a resposta apenas se ela ainda pertencer à credencial atual e ao pedido em curso; resposta obsoleta só libera `in_flight`.
    fn finish_for(&mut self, sent: &Api, seq: u64, current: Option<&Api>, result: Result<StatusSnapshot, Failure>, full: bool, now: Instant) -> bool {
        let same_request = self.in_flight.is_some_and(|(_, cur)| cur == seq);
        if current.is_none_or(|cur| !cur.same_credential(sent)) {
            if same_request { self.in_flight = None; }
            if let Some(cur) = current { self.sync_credential(cur); }
            return false;
        }
        if !same_request { return false; }
        self.finish(result, full, now);
        true
    }

    /// O estado para a tela e, pronto, o retrato. `full`: só o completo serve (a página); o leve conta como nenhum.
    fn reading(&self, now: Instant, full: bool) -> (Reach, Option<&StatusSnapshot>) {
        let age = self.snapshot.as_ref().filter(|_| self.full || !full).map(|(_, at)| now.saturating_duration_since(*at));
        let reach = look(age, self.error.is_some());
        (reach, self.snapshot.as_ref().filter(|_| reach == Reach::Ready && (self.full || !full)).map(|(snapshot, _)| &**snapshot))
    }

    fn due(&self, now: Instant, every: Duration) -> bool {
        match self.tried { None => self.in_flight.is_none(), Some(at) => self.due_after(now.saturating_duration_since(at), every) }
    }

    /// Já passou o prazo, `since` depois do último pedido, contando a espera das falhas.
    fn due_after(&self, since: Duration, every: Duration) -> bool { due(self.in_flight.is_some(), Some(since), every.max(backoff(self.fails))) }
}

#[derive(Default)]
pub(super) struct Peers {
    generation: u64,
    ticker: Option<tokio::task::JoinHandle<()>>,
    map: HashMap<String, Peer>,
    /// A máquina escolhida no popover; `None` é esta. Volta para esta a cada abertura.
    pub(super) selected: Option<String>,
    /// A máquina escolhida na página Status; volta para esta quando a página sai.
    pub(super) page: Option<String>,
    /// `HANGAR_NATIVE_PREVIEW`: os retratos são de amostra e nada é pedido.
    #[cfg(debug_assertions)]
    pub(super) preview: bool,
}

impl Drop for Peers {
    fn drop(&mut self) { self.stop(); }
}

impl Peers {
    pub(super) fn reading(&self, id: &str, now: Instant, full: bool) -> (Reach, Option<&StatusSnapshot>) {
        self.map.get(id).map_or((Reach::Loading, None), |peer| peer.reading(now, full))
    }

    pub(super) fn error(&self, id: &str) -> Option<&Failure> { self.map.get(id)?.error.as_ref() }

    pub(super) fn busy(&self, id: &str) -> bool { self.map.get(id).is_some_and(|peer| peer.in_flight.is_some()) }

    pub(super) fn refresh_failed(&self, id: &str) -> bool {
        self.map.get(id).is_some_and(|peer| peer.manual_failure)
    }

    /// O que ainda chegar dos pedidos em curso é descartado; os retratos ficam.
    fn stop(&mut self) {
        if let Some(task) = self.ticker.take() { task.abort(); }
        self.generation = next_generation();
        for peer in self.map.values_mut() { (peer.in_flight, peer.queued_refresh, peer.manual_failure) = (None, false, false); }
    }

    /// Retrato de amostra que não envelhece, para a prévia do build de debug.
    #[cfg(debug_assertions)]
    pub(super) fn preview_fill(&mut self, id: &str, snapshot: StatusSnapshot) {
        self.preview = true;
        // ponytail: carimbo num ano à frente; a idade satura em zero e o retrato nunca fica velho.
        let at = Instant::now().checked_add(Duration::from_secs(365 * 24 * 3600)).unwrap_or_else(Instant::now);
        self.map.insert(id.to_owned(), Peer { snapshot: Some((Box::new(snapshot), at)), full: true, ..Peer::default() });
    }

    /// Pede essa máquina no próximo giro, sem esperar o prazo; `retry` também volta ao carregando.
    pub(super) fn soon(&mut self, id: &str, retry: bool) {
        let peer = self.map.entry(id.to_owned()).or_default();
        // Um clique atrasado aguarda a leitura automática sem mudar a origem dela.
        if retry {
            if peer.in_flight.is_some_and(|(origin, _)| origin == RequestOrigin::Manual) { return; }
            peer.queued_refresh = true;
        }
        if retry || peer.fails == 0 { peer.tried = None; }
    }
}

impl Hangar {
    /// Servidores próprios habilitados no app (ativo primeiro), fora da prévia de debug.
    pub(super) fn status_own_servers(&self) -> Vec<pulse::RailServer> {
        let mut seen = std::collections::HashSet::new();
        let mut active = None;
        let mut rest = Vec::new();
        for entry in self.ordered_servers().into_iter().filter(|s| !s.invite && !s.disabled) {
            let key = servers::norm(&entry.address);
            if !seen.insert(key.clone()) { continue; }
            let label = if entry.label.is_empty() { servers::default_label(&entry.address) } else { entry.label.clone() };
            let this = self.is_active_key(&key);
            let unreachable = !this && self.status_remote_unreachable(&key);
            let item = pulse::RailServer { id: key, label, this, unreachable };
            if this { active = Some(item); } else { rest.push(item); }
        }
        let mut out = Vec::with_capacity(rest.len() + usize::from(active.is_some()));
        if let Some(first) = active { out.push(first); }
        out.extend(rest);
        out
    }

    fn status_remote_unreachable(&self, key: &str) -> bool {
        self.remote.get(key).is_some_and(|list| list.unreachable || (!list.online && list.error.is_some()))
    }

    fn status_other_api(&self, key: &str) -> Option<Api> {
        self.machine_api(key).or_else(|| {
            self.servers.iter().find(|s| !s.invite && !s.disabled && servers::norm(&s.address) == key)
                .and_then(|s| Api::new(&s.address, &s.token).ok())
        })
    }

    #[cfg(debug_assertions)]
    pub(super) fn status_is_preview(&self) -> bool { self.status_feed.peers.preview }
    #[cfg(not(debug_assertions))]
    pub(super) fn status_is_preview(&self) -> bool { false }

    /// O trilho das máquinas, montado a partir dos servidores próprios do app (ou da fixture em prévia); vazio com uma máquina só.
    pub(in crate::app) fn health_rail(&self) -> &[RailItem] { &self.status_feed.rail }

    /// Remonta o trilho guardado: retrato novo, resposta de outra máquina, o relógio (retrato que envelheceu) ou o
    /// tentar de novo. Diz se mudou.
    pub(super) fn status_rail_refresh(&mut self) -> bool {
        if self.status_is_preview() {
            let feed = &mut self.status_feed;
            let (peers, now) = (&feed.peers, Instant::now());
            let rail = feed.snapshot.as_deref().map(|local| pulse::rail(local, |id| peers.reading(id, now, false))).unwrap_or_default();
            let changed = rail != feed.rail;
            feed.rail = rail;
            return changed;
        }
        let list = self.status_own_servers();
        let local_down = self.server_down();
        let feed = &mut self.status_feed;
        // Máquina que saiu de offline para online volta a ser pedida no ritmo normal.
        for s in list.iter().filter(|s| !s.this) {
            let state = if s.unreachable { MachineState::Down } else { MachineState::Ok };
            let peer = feed.peers.map.entry(s.id.clone()).or_default();
            if peer.state.replace(state).is_some_and(|before| before != state) { peer.fails = 0; }
        }
        let (peers, now) = (&feed.peers, Instant::now());
        let rail = pulse::rail_servers(&list, feed.snapshot.as_deref(), local_down, |id| peers.reading(id, now, false));
        let changed = rail != feed.rail;
        feed.rail = rail;
        changed
    }

    /// O ícone desta máquina, o com os problemas sérios das outras somados e quantos em cada uma.
    pub(in crate::app) fn health_icon(&self) -> HealthIcon {
        let down = self.server_down();
        let local = pulse::icon(self.status_snapshot(), down);
        let remote = if down { Vec::new() } else { pulse::remote_bad(self.health_rail()) };
        HealthIcon { local, icon: pulse::merged(local, &remote), remote }
    }

    /// Retrato novo desta ou de outra máquina: redesenha quando o ícone mudou ou `force` (a página, o popover aberto).
    pub(super) fn status_redraw(&mut self, force: bool, cx: &mut Context<Self>) {
        let icon = self.health_icon().icon;
        let moved = self.status_feed.drawn.replace(icon) != Some(icon);
        if !force && !moved { return; }
        if self.settings.is_some() { cx.notify(); } else { self.notify_areas(panes::AreaSet::NAV | panes::AreaSet::TOP, cx); }
    }

    /// O retrato de outra máquina para o corpo do popover e a página, com a mesma regra do trilho.
    pub(super) fn status_peer_reading(&self, id: &str, full: bool) -> (Reach, Option<&StatusSnapshot>) {
        let reading = self.status_feed.peers.reading(id, Instant::now(), full);
        if self.status_is_preview() {
            return self.status_snapshot().map_or((Reach::Unreachable, None), |local| pulse::peer_view(local, id, reading));
        }
        if self.status_peer_up(id) { reading } else { (Reach::Unreachable, None) }
    }

    /// A máquina está cadastrada como própria no app e não está marcada fora do ar: só então vale pedir de novo.
    pub(super) fn status_peer_up(&self, id: &str) -> bool {
        if self.status_is_preview() {
            return self.status_snapshot().is_some_and(|s| pulse::peer_ids(s).any(|m| m.id == id));
        }
        self.status_own_servers().iter().any(|s| !s.this && s.id == id && !s.unreachable)
    }

    /// Pede já todas as outras máquinas próprias online, sem esperar o relógio (o popover abriu).
    pub(super) fn status_peers_now(&mut self) {
        let ids: Vec<String> = self.status_own_servers().into_iter().filter(|s| !s.this && !s.unreachable).map(|s| s.id).collect();
        for id in &ids { self.status_feed.peers.soon(id, false); }
        self.status_rail_refresh();
        self.status_peers_poll();
    }

    /// Pede essa máquina já, sem esperar o relógio; `retry` também volta ao carregando.
    pub(super) fn status_peer_now(&mut self, id: &str, retry: bool) {
        self.status_feed.peers.soon(id, retry);
        self.status_rail_refresh();
        self.status_peers_poll();
    }

    pub(super) fn status_peer_label(&self, id: &str) -> String {
        if self.status_is_preview() {
            return self.status_snapshot().and_then(|s| pulse::listed(s).find(|m| m.id == id)).map_or_else(|| id.to_owned(), |m| m.label.clone());
        }
        self.status_own_servers().into_iter().find(|s| s.id == id).map_or_else(|| id.to_owned(), |s| s.label)
    }

    /// Liga o relógio das outras máquinas enquanto a janela está à vista e há outra máquina própria no app.
    pub(super) fn status_peers_ensure(&mut self) {
        let has_others = self.status_own_servers().iter().any(|s| !s.this);
        let wanted = !self.window_tray.hidden && has_others;
        match (wanted, self.status_feed.peers.ticker.is_some()) {
            (true, false) => {
                let done = self.device_send_later();
                let peers = &mut self.status_feed.peers;
                peers.generation = next_generation();
                let generation = peers.generation;
                peers.ticker = Some(self.runtime.spawn(async move {
                    loop {
                        tokio::time::sleep(TICK).await;
                        done(DeviceReply::Status(0, Feed::Peer(generation, PeerReply::Tick))).await;
                    }
                }));
            }
            (false, true) => self.status_feed.peers.stop(),
            _ => {}
        }
    }

    /// Pede o retrato direto em cada outra máquina própria online (`GET /api/status`), no ritmo de `PAGE_EVERY`,
    /// `OPEN_EVERY` ou `CLOSED_EVERY` conforme a tela aberta. Não depende do servidor ativo estar de pé nem do
    /// `peers.json`. Retorna se o botão da máquina visível passou a indicar leitura em andamento.
    pub(super) fn status_peers_poll(&mut self) -> bool {
        if self.status_feed.peers.ticker.is_none() || self.status_is_preview() { return false; }
        let page = self.status_feed.peers.page.clone().filter(|_| self.settings == Some(Page::Status));
        let open = self.health_open;
        let targets: Vec<(String, Api)> = self.status_own_servers().into_iter()
            .filter(|s| !s.this && !s.unreachable)
            .filter_map(|s| self.status_other_api(&s.id).map(|api| (s.id, api)))
            .collect();
        let now = Instant::now();
        let generation = self.status_feed.peers.generation;
        let mut visible = false;
        for (id, api) in targets {
            let full = page.as_deref() == Some(id.as_str());
            let every = if full { PAGE_EVERY } else if open { OPEN_EVERY } else { CLOSED_EVERY };
            let peer = self.status_feed.peers.map.entry(id.clone()).or_default();
            peer.sync_credential(&api);
            let Some(seq) = peer.start(now, every) else { continue };
            visible |= full || (open && self.status_feed.peers.selected.as_deref() == Some(id.as_str()));
            let done = self.device_send_later();
            let sent = api.clone();
            self.runtime.spawn(async move {
                api::route::ensure(&api).await;
                let query: &[(&str, &str)] = if full { &[] } else { &[("light", "1")] };
                let result = api.server_read(&["status"], query, TIMEOUT).await;
                done(DeviceReply::Status(0, Feed::Peer(generation, PeerReply::Snapshot { id, api: sent, seq, full, result }))).await;
            });
        }
        visible
    }

    pub(super) fn receive_peer(&mut self, generation: u64, reply: PeerReply, cx: &mut Context<Self>) {
        if generation != self.status_feed.peers.generation { return; }
        let mut started = false;
        let mut rail = false;
        let id = match reply {
            PeerReply::Tick => {
                // Atualiza o estado online/offline antes do poll para zerar o recuo da máquina que acabou de voltar.
                rail |= self.status_rail_refresh();
                started = self.status_peers_poll();
                None
            }
            PeerReply::Snapshot { id, api, seq, full, result } => {
                // A página pede o completo; se o leve estava em curso quando ela abriu, o completo sai logo depois dele.
                let page_wants_full = self.settings == Some(Page::Status) && self.status_feed.peers.page.as_deref() == Some(id.as_str());
                let current = self.status_other_api(&id);
                let result = result.and_then(|value| serde_json::from_value::<StatusSnapshot>(value).map_err(|_| Failure::local("invalid_response")));
                let peer = self.status_feed.peers.map.entry(id.clone()).or_default();
                if !peer.finish_for(&api, seq, current.as_ref(), result, full, Instant::now()) {
                    if current.is_some() { started = self.status_peers_poll(); }
                    None
                } else {
                    if peer.fails == 1 && let Some(error) = &peer.error {
                        crate::log_line(&format!("status: status_peer_failed: {id} {} {}",
                            error.status.map_or_else(|| "-".to_owned(), |s| s.to_string()),
                            // Sem resposta HTTP, o `detail` já é o código local; com ela, só o código do envelope (o texto fica fora).
                            if error.status.is_none() { error.detail.as_str() } else { error.code.as_deref().unwrap_or("-") }));
                    }
                    if peer.queued_refresh || (page_wants_full && !full) {
                        peer.tried = None;
                        started = self.status_peers_poll();
                    }
                    Some(id)
                }
            }
        };
        // O relógio também conta: um retrato que envelheceu muda o trilho e tira o número do ícone sem resposta nova.
        rail |= self.status_rail_refresh();
        let on_page = self.settings == Some(Page::Status);
        let page = on_page && self.status_feed.peers.page.as_ref().is_some_and(|shown| {
            id.as_ref() == Some(shown) || (rail && self.status_peer_reading(shown, true).1.is_none())
        });
        if page { self.status_page_sync(cx); }
        // Uma falha nova também muda o botão de atualizar, mesmo se o trilho não mudou.
        self.status_redraw(started || page || (self.health_open && id.is_some()) || (rail && (self.health_open || on_page)), cx);
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn status_refresh_keeps_the_click_after_automatic_success_or_failure() {
        let now = Instant::now();
        let snapshot = || serde_json::from_str(include_str!("../../../../crates/hangar-api/tests/fixtures/status.json")).expect("fixture");
        for result in [Err(Failure::local("network_error")), Ok(snapshot())] {
            let mut peers = Peers::default();
            let peer = peers.map.entry("casa".to_owned()).or_default();
            peer.snapshot = Some((Box::new(snapshot()), now));
            assert!(peer.start(now, OPEN_EVERY).is_some());
            assert!(peers.busy("casa"));
            peers.soon("casa", true);
            peers.soon("casa", true);
            let peer = peers.map.get_mut("casa").expect("máquina");
            assert!(peer.start(now, OPEN_EVERY).is_none());
            peer.finish(result, false, now);
            assert!(!peers.refresh_failed("casa"), "a leitura automática não responde pelo clique");
            assert!(peers.map.get_mut("casa").expect("máquina").start(now, OPEN_EVERY).is_some());
            peers.soon("casa", true);
            let peer = peers.map.get_mut("casa").expect("máquina");
            peer.finish(Err(Failure::local("network_error")), false, now);
            assert!(peer.start(now, OPEN_EVERY).is_none(), "os cliques repetidos não duplicam o pedido");
            assert!(peers.refresh_failed("casa"), "a falha do pedido manual aparece");
        }
    }

    #[test]
    fn cached_status_warns_only_after_manual_refresh_failure_on_the_requested_peer() {
        let mut peers = Peers::default();
        let now = Instant::now();
        for id in ["casa", "notebook"] {
            peers.soon(id, false);
            let peer = peers.map.get_mut(id).expect("máquina");
            peer.snapshot = Some((serde_json::from_str(include_str!("../../../../crates/hangar-api/tests/fixtures/status.json")).expect("fixture"), now));
            assert!(peer.start(now, OPEN_EVERY).is_some());
            peer.finish(Err(Failure::local("network_error")), false, now);
            assert_eq!(peers.reading(id, now, false).0, Reach::Ready);
            assert!(!peers.refresh_failed(id));
        }
        peers.soon("casa", true);
        assert!(!peers.refresh_failed("casa"));
        let peer = peers.map.get_mut("casa").expect("máquina");
        assert!(peer.start(now, OPEN_EVERY).is_some());
        peer.finish(Err(Failure::local("network_error")), false, now);
        assert!(peers.refresh_failed("casa"));
        assert!(!peers.refresh_failed("notebook"));
        peers.stop();
        assert!(!peers.refresh_failed("casa"));
    }

    #[test]
    fn stale_credential_reply_is_discarded_and_releases_in_flight() {
        let now = Instant::now();
        let old = Api::new("https://b.test", "token-antigo").unwrap();
        let fresh = Api::new("https://b.test", "token-novo").unwrap();
        let mut peer = Peer::default();
        peer.sync_credential(&old);
        let seq = peer.start(now, OPEN_EVERY).unwrap();
        assert!(peer.in_flight.is_some());
        let err = Failure { status: Some(401), ..Failure::local("unauthorized") };
        assert!(!peer.finish_for(&old, seq, Some(&fresh), Err(err), false, now));
        assert!(peer.in_flight.is_none() && peer.error.is_none() && peer.fails == 0);
        let seq2 = peer.start(now, OPEN_EVERY).unwrap();
        // Uma resposta atrasada do pedido anterior não limpa `in_flight` do pedido novo.
        assert!(!peer.finish_for(&old, seq, Some(&fresh), Err(Failure::local("late")), false, now));
        assert!(peer.in_flight.is_some_and(|(_, cur)| cur == seq2));
    }

    #[test]
    fn a_remote_snapshot_goes_stale_after_ninety_seconds() {
        let secs = Duration::from_secs;
        assert_eq!(look(Some(secs(89)), false), Reach::Ready);
        assert_eq!(look(Some(secs(91)), false), Reach::Loading, "velho e sem falha: espera o próximo");
        assert_eq!(look(Some(secs(91)), true), Reach::Failed, "velho e sem resposta: falhou, não fora do ar");
        assert_eq!(look(Some(secs(30)), true), Reach::Ready, "uma falha não apaga o retrato ainda novo");
        assert_eq!(look(None, false), Reach::Loading);
        assert_eq!(look(None, true), Reach::Failed);
    }

    #[test]
    fn one_request_per_machine_and_only_after_its_interval() {
        assert!(due(false, None, CLOSED_EVERY));
        assert!(!due(true, None, PAGE_EVERY), "um pedido em curso por máquina");
        let since = Some(Duration::from_secs(5));
        assert!(due(false, since, PAGE_EVERY) && !due(false, since, OPEN_EVERY) && !due(false, since, CLOSED_EVERY));
    }

    #[test]
    fn a_machine_that_keeps_failing_waits_longer_up_to_ten_minutes() {
        let secs = Duration::from_secs;
        assert_eq!([0, 1, 2, 3, 4, 5, 40].map(backoff), [secs(0), secs(30), secs(60), secs(120), secs(300), secs(600), secs(600)]);
        let peer = |fails, since: u64| Peer { fails, ..Peer::default() }.due_after(secs(since), CLOSED_EVERY);
        assert!(peer(0, 25) && !peer(1, 25) && peer(1, 30), "a primeira falha espera 30 s");
        assert!(!peer(4, 200) && peer(4, 300));
    }
}
