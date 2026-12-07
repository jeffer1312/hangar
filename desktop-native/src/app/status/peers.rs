//! As outras máquinas no Status: o retrato de cada uma pedido ao servidor selecionado (`GET /api/status/peer/{id}`), para
//! o trilho do popover, o número do ícone e a página. Um pedido por máquina de cada vez; o último retrato bom vale 90 s.
use std::collections::HashMap;
use std::time::Instant;

use serde_json::Value;

use hangar_api::status::StatusSnapshot;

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
/// O primeiro pedido a uma máquina espera o produtor dela subir (o servidor desta espera até 25 s pelo retrato).
const TIMEOUT: u64 = 30;

/// O que o relógio e os pedidos mandam ao `Hangar`. `full`: o pedido foi do retrato completo, não do leve.
pub(in crate::app) enum PeerReply {
    Tick,
    Snapshot { id: String, full: bool, result: Result<Value, Failure> },
}

/// O ícone da barra: o desta máquina, o com as outras somadas e os problemas de cada outra, pelo nome.
pub(in crate::app) struct HealthIcon { pub local: Icon, pub icon: Icon, pub remote: Vec<(String, usize)> }

#[derive(Default)]
struct Peer {
    snapshot: Option<(Box<StatusSnapshot>, Instant)>,
    /// O retrato guardado é o completo: o leve vem sem o histórico da CPU e as séries das partes.
    full: bool,
    error: Option<Failure>,
    busy: bool,
    tried: Option<Instant>,
}

/// O estado de um retrato de `age` atrás (`None`: nenhum ainda): o último bom vale até ficar velho, mesmo com o pedido
/// seguinte falhando.
fn look(age: Option<Duration>, failed: bool) -> Reach {
    match age {
        Some(age) if age < STALE => Reach::Ready,
        _ if failed => Reach::Unreachable,
        _ => Reach::Loading,
    }
}

/// Um pedido por máquina; o próximo só depois do prazo, com meio relógio de folga (os dois não andam no mesmo compasso).
fn due(busy: bool, since: Option<Duration>, every: Duration) -> bool { !busy && since.is_none_or(|since| since + TICK / 2 >= every) }

impl Peer {
    /// O estado para a tela e, pronto, o retrato. `full`: só o completo serve (a página); o leve conta como nenhum.
    fn reading(&self, now: Instant, full: bool) -> (Reach, Option<&StatusSnapshot>) {
        let age = self.snapshot.as_ref().filter(|_| self.full || !full).map(|(_, at)| now.saturating_duration_since(*at));
        let reach = look(age, self.error.is_some());
        (reach, self.snapshot.as_ref().filter(|_| reach == Reach::Ready && (self.full || !full)).map(|(snapshot, _)| &**snapshot))
    }

    fn due(&self, now: Instant, every: Duration) -> bool { due(self.busy, self.tried.map(|at| now.saturating_duration_since(at)), every) }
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

    /// O que ainda chegar dos pedidos em curso é descartado; os retratos ficam.
    fn stop(&mut self) {
        if let Some(task) = self.ticker.take() { task.abort(); }
        self.generation = next_generation();
        for peer in self.map.values_mut() { peer.busy = false; }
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
        peer.tried = None;
        if retry { peer.error = None; }
    }
}

impl Hangar {
    /// O trilho das máquinas, montado a cada retrato (desta ou de outra); vazio com uma máquina só ou sem retrato.
    pub(in crate::app) fn health_rail(&self) -> &[RailItem] { &self.status_feed.rail }

    /// Remonta o trilho guardado: retrato novo, resposta de outra máquina, o relógio (retrato que envelheceu) ou o
    /// tentar de novo.
    pub(super) fn status_rail_refresh(&mut self) {
        let (peers, now) = (&self.status_feed.peers, Instant::now());
        let rail = self.status_feed.snapshot.as_deref().map(|local| pulse::rail(local, |id| peers.reading(id, now, false))).unwrap_or_default();
        self.status_feed.rail = rail;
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
        self.status_snapshot().map_or((Reach::Unreachable, None), |local| pulse::peer_view(local, id, reading))
    }

    /// A máquina está de pé na lista desta: só então vale pedir de novo.
    pub(super) fn status_peer_up(&self, id: &str) -> bool { self.status_snapshot().is_some_and(|s| pulse::peer_ids(s).any(|m| m.id == id)) }

    /// Pede já todas as outras máquinas de pé, sem esperar o relógio (o popover abriu).
    pub(super) fn status_peers_now(&mut self) {
        let ids: Vec<String> = self.status_snapshot().map(|s| pulse::peer_ids(s).map(|m| m.id.clone()).collect()).unwrap_or_default();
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

    /// O nome de uma máquina da lista do retrato desta.
    pub(super) fn status_peer_label(&self, id: &str) -> String {
        self.status_snapshot().and_then(|s| pulse::listed(s).find(|m| m.id == id)).map_or_else(|| id.to_owned(), |m| m.label.clone())
    }

    /// Liga o relógio das outras máquinas junto da conexão do retrato, só com outra máquina de pé na lista desta.
    pub(super) fn status_peers_ensure(&mut self) {
        let wanted = feed_wanted(self.api.is_some(), self.active_invite(), self.window_tray.hidden)
            && self.status_snapshot().is_some_and(|s| pulse::peer_ids(s).next().is_some());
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

    /// Pede o retrato das máquinas de pé cujo prazo venceu: 5 s a da página (completo), 10 s com o popover aberto,
    /// 25 s no resto do tempo (leve). Só pelo servidor de pé: é ele quem pede às outras.
    pub(super) fn status_peers_poll(&mut self) {
        let Some(api) = self.api.clone() else { return };
        if self.status_feed.peers.ticker.is_none() || self.server_down() { return; }
        #[cfg(debug_assertions)]
        if self.status_feed.peers.preview { return; }
        let Some(local) = self.status_feed.snapshot.as_deref() else { return };
        let page = self.status_feed.peers.page.clone().filter(|_| self.settings == Some(Page::Status));
        let open = self.health_open;
        let ids: Vec<String> = pulse::peer_ids(local).map(|m| m.id.clone()).collect();
        let now = Instant::now();
        let generation = self.status_feed.peers.generation;
        for id in ids {
            let full = page.as_deref() == Some(id.as_str());
            let every = if full { PAGE_EVERY } else if open { OPEN_EVERY } else { CLOSED_EVERY };
            let peer = self.status_feed.peers.map.entry(id.clone()).or_default();
            if !peer.due(now, every) { continue; }
            (peer.busy, peer.tried) = (true, Some(now));
            let (api, done) = (api.clone(), self.device_send_later());
            self.runtime.spawn(async move {
                let query: &[(&str, &str)] = if full { &[] } else { &[("light", "1")] };
                let result = api.server_read(&["status", "peer", &id], query, TIMEOUT).await;
                done(DeviceReply::Status(0, Feed::Peer(generation, PeerReply::Snapshot { id, full, result }))).await;
            });
        }
    }

    pub(super) fn receive_peer(&mut self, generation: u64, reply: PeerReply, cx: &mut Context<Self>) {
        if generation != self.status_feed.peers.generation { return; }
        let id = match reply {
            PeerReply::Tick => { self.status_peers_poll(); None }
            PeerReply::Snapshot { id, full, result } => {
                // A página pede o completo; se o leve estava em curso quando ela abriu, o completo sai logo depois dele.
                let page_wants_full = self.settings == Some(Page::Status) && self.status_feed.peers.page.as_deref() == Some(id.as_str());
                let peer = self.status_feed.peers.map.entry(id.clone()).or_default();
                peer.busy = false;
                match result.and_then(|value| serde_json::from_value::<StatusSnapshot>(value).map_err(|_| Failure::local("invalid_response"))) {
                    Ok(snapshot) => (peer.snapshot, peer.full, peer.error) = (Some((Box::new(snapshot), Instant::now())), full, None),
                    Err(error) => {
                        // Falha de acompanhamento: vai ao log, não à tela (o pedido HTTP já foi ao diário pela Api).
                        crate::log_line(&format!("status: status_peer_failed: {id} {} {}",
                            error.status.map_or_else(|| "-".to_owned(), |s| s.to_string()),
                            // Sem resposta HTTP, o `detail` já é o código local; com ela, só o código do envelope (o texto fica fora).
                            if error.status.is_none() { error.detail.as_str() } else { error.code.as_deref().unwrap_or("-") }));
                        peer.error = Some(error);
                    }
                }
                if page_wants_full && !full {
                    peer.tried = None;
                    self.status_peers_poll();
                }
                Some(id)
            }
        };
        // O relógio também conta: um retrato que envelheceu tira o número do ícone sem resposta nova.
        self.status_rail_refresh();
        let page = id.is_some() && self.settings == Some(Page::Status) && self.status_feed.peers.page == id;
        if page { self.status_page_sync(cx); }
        self.status_redraw(page || (self.health_open && id.is_some()), cx);
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_remote_snapshot_goes_stale_after_ninety_seconds() {
        let secs = Duration::from_secs;
        assert_eq!(look(Some(secs(89)), false), Reach::Ready);
        assert_eq!(look(Some(secs(91)), false), Reach::Loading, "velho e sem falha: espera o próximo");
        assert_eq!(look(Some(secs(91)), true), Reach::Unreachable, "velho e sem resposta: apagada no trilho");
        assert_eq!(look(Some(secs(30)), true), Reach::Ready, "uma falha não apaga o retrato ainda novo");
        assert_eq!(look(None, false), Reach::Loading);
        assert_eq!(look(None, true), Reach::Unreachable);
    }

    #[test]
    fn one_request_per_machine_and_only_after_its_interval() {
        assert!(due(false, None, CLOSED_EVERY));
        assert!(!due(true, None, PAGE_EVERY), "um pedido em curso por máquina");
        let since = Some(Duration::from_secs(5));
        assert!(due(false, since, PAGE_EVERY) && !due(false, since, OPEN_EVERY) && !due(false, since, CLOSED_EVERY));
    }
}
