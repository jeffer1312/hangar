//! As outras máquinas no Status: o retrato de cada uma pedido ao servidor selecionado (`GET /api/status/peer/{id}`), para
//! o trilho do popover, o número do ícone e a página. Um pedido por máquina de cada vez; o último retrato bom vale 90 s.
use std::collections::HashMap;
use std::time::Instant;

use hangar_api::status::{MachineState, StatusSnapshot};
use serde_json::Value;

use super::*;
use super::device::DeviceReply;
use super::pulse::{self, Reach, RailItem};
use super::settings::Page;

/// O relógio que decide quem pede de novo; os prazos abaixo são múltiplos dele.
const TICK: Duration = Duration::from_secs(5);
/// Retrato mais velho que isto não conta mais: nem no número do ícone, nem no trilho.
pub(super) const STALE: Duration = Duration::from_secs(90);
const PAGE_EVERY: Duration = Duration::from_secs(5);
const OPEN_EVERY: Duration = Duration::from_secs(10);
const CLOSED_EVERY: Duration = Duration::from_secs(30);
/// O primeiro pedido a uma máquina espera o produtor dela subir.
const TIMEOUT: u64 = 20;

/// O que o relógio e os pedidos mandam ao `Hangar`.
pub(in crate::app) enum PeerReply {
    Tick,
    Snapshot { id: String, result: Result<Value, Failure> },
}

/// Como está o retrato de uma máquina para a tela.
#[derive(Clone, Copy, Debug)]
pub(super) enum Reading<'a> { Ready(&'a StatusSnapshot), Loading, Failed }

#[derive(Default)]
struct Peer {
    snapshot: Option<(Box<StatusSnapshot>, Instant)>,
    error: Option<Failure>,
    busy: bool,
    tried: Option<Instant>,
}

/// O estado de um retrato de `age` atrás (`None`: nenhum ainda): o último bom vale até ficar velho, mesmo com o pedido
/// seguinte falhando.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look { Ready, Loading, Failed }

fn look(age: Option<Duration>, failed: bool) -> Look {
    match age {
        Some(age) if age < STALE => Look::Ready,
        _ if failed => Look::Failed,
        _ => Look::Loading,
    }
}

/// Um pedido por máquina; o próximo só depois do prazo, com meio relógio de folga (os dois não andam no mesmo compasso).
fn due(busy: bool, since: Option<Duration>, every: Duration) -> bool { !busy && since.is_none_or(|since| since + TICK / 2 >= every) }

impl Peer {
    fn reading(&self, now: Instant) -> Reading<'_> {
        let age = self.snapshot.as_ref().map(|(_, at)| now.saturating_duration_since(*at));
        match (look(age, self.error.is_some()), &self.snapshot) {
            (Look::Ready, Some((snapshot, _))) => Reading::Ready(snapshot),
            (Look::Failed, _) => Reading::Failed,
            _ => Reading::Loading,
        }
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
    pub(super) fn reading(&self, id: &str, now: Instant) -> Reading<'_> { self.map.get(id).map_or(Reading::Loading, |peer| peer.reading(now)) }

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
        self.map.insert(id.to_owned(), Peer { snapshot: Some((Box::new(snapshot), at)), ..Peer::default() });
    }

    /// Pede essa máquina no próximo giro, sem esperar o prazo; `retry` também volta ao carregando.
    pub(super) fn soon(&mut self, id: &str, retry: bool) {
        let peer = self.map.entry(id.to_owned()).or_default();
        peer.tried = None;
        if retry { peer.error = None; }
    }
}

impl Hangar {
    /// O trilho das máquinas, a partir do retrato desta; vazio com uma máquina só ou sem retrato.
    pub(in crate::app) fn health_rail(&self) -> Vec<RailItem> {
        let Some(local) = self.status_snapshot() else { return Vec::new() };
        let (peers, now) = (&self.status_feed.peers, Instant::now());
        pulse::rail(local, |id| match peers.reading(id, now) {
            Reading::Ready(snapshot) => (Reach::Ready, Some(snapshot)),
            Reading::Loading => (Reach::Loading, None),
            Reading::Failed => (Reach::Unreachable, None),
        })
    }

    /// O ícone com os problemas sérios das outras máquinas somados, e quantos em cada uma.
    pub(in crate::app) fn health_icon(&self) -> (pulse::Icon, Vec<(String, usize)>) {
        let down = self.server_down();
        let local = pulse::icon(self.status_snapshot(), down);
        if down { return (local, Vec::new()); }
        let remote = pulse::remote_bad(&self.health_rail());
        (pulse::merged(local, &remote), remote)
    }

    /// O nome de uma máquina da lista do retrato desta.
    pub(super) fn status_peer_label(&self, id: &str) -> String {
        self.status_snapshot().and_then(|s| pulse::listed(s).find(|m| m.id == id)).map_or_else(|| id.to_owned(), |m| m.label.clone())
    }

    /// Liga ou desliga o relógio das outras máquinas junto da conexão do retrato (`status_ensure`).
    pub(super) fn status_peers_ensure(&mut self, wanted: bool) {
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
    /// 30 s no resto do tempo (leve). Só pelo servidor de pé: é ele quem pede às outras.
    pub(super) fn status_peers_poll(&mut self) {
        let Some(api) = self.api.clone() else { return };
        if self.status_feed.peers.ticker.is_none() || self.server_down() { return; }
        #[cfg(debug_assertions)]
        if self.status_feed.peers.preview { return; }
        let Some(local) = self.status_feed.snapshot.as_deref() else { return };
        let page = self.status_feed.peers.page.clone().filter(|_| self.settings == Some(Page::Status));
        let open = self.health_open;
        let ids: Vec<String> = pulse::listed(local).filter(|m| !m.this_machine && m.state == MachineState::Ok).map(|m| m.id.clone()).collect();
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
                done(DeviceReply::Status(0, Feed::Peer(generation, PeerReply::Snapshot { id, result }))).await;
            });
        }
    }

    pub(super) fn receive_peer(&mut self, generation: u64, reply: PeerReply, cx: &mut Context<Self>) {
        if generation != self.status_feed.peers.generation { return; }
        let id = match reply {
            PeerReply::Tick => { self.status_peers_poll(); None }
            PeerReply::Snapshot { id, result } => {
                let peer = self.status_feed.peers.map.entry(id.clone()).or_default();
                peer.busy = false;
                match result.and_then(|value| serde_json::from_value::<StatusSnapshot>(value).map_err(|_| Failure::local("invalid_response"))) {
                    Ok(snapshot) => (peer.snapshot, peer.error) = (Some((Box::new(snapshot), Instant::now())), None),
                    Err(error) => peer.error = Some(error),
                }
                Some(id)
            }
        };
        let page = id.is_some() && self.settings == Some(Page::Status) && self.status_feed.peers.page == id;
        if page { self.status_page_sync(cx); }
        // O relógio também conta: um retrato que envelheceu tira o número do ícone sem resposta nova.
        let icon = self.health_icon().0;
        let moved = self.status_feed.drawn.replace(icon) != Some(icon);
        if !page && !moved && !(self.health_open && id.is_some()) { return; }
        if self.settings.is_some() { cx.notify(); } else { self.notify_areas(panes::AreaSet::NAV | panes::AreaSet::TOP, cx); }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_remote_snapshot_goes_stale_after_ninety_seconds() {
        let secs = Duration::from_secs;
        assert_eq!(look(Some(secs(89)), false), Look::Ready);
        assert_eq!(look(Some(secs(91)), false), Look::Loading, "velho e sem falha: espera o próximo");
        assert_eq!(look(Some(secs(91)), true), Look::Failed);
        assert_eq!(look(Some(secs(30)), true), Look::Ready, "uma falha não apaga o retrato ainda novo");
        assert_eq!(look(None, false), Look::Loading);
        assert_eq!(look(None, true), Look::Failed);
    }

    #[test]
    fn one_request_per_machine_and_only_after_its_interval() {
        assert!(due(false, None, CLOSED_EVERY));
        assert!(!due(true, None, PAGE_EVERY), "um pedido em curso por máquina");
        let since = Some(Duration::from_secs(5));
        assert!(due(false, since, PAGE_EVERY) && !due(false, since, OPEN_EVERY) && !due(false, since, CLOSED_EVERY));
    }
}
