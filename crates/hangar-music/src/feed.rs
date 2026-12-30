//! Produtor do estado ao vivo, publicado como evento `music` na lista do dono. Um por servidor, lê só
//! enquanto a lista do dono pede a música: a cada `PLAYING_EVERY` com algo tocando, a cada `IDLE_EVERY`
//! sem. Um comando ou a troca do player o acordam: a leitura que o serviço acabou de gravar
//! sai sem ler de novo, e seguem até `HURRY_READS` voltas na cadência rápida enquanto nada muda. Parado,
//! o canal fica vazio. Publica quando o `MusicState` muda; a posição que anda no ritmo do relógio não
//! conta, porque o cliente a interpola por `position_ms` + `at_ms`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use hangar_core::diag::DiagClient;
use tokio::sync::{watch, Notify};

use crate::lock;
use crate::model::{MusicError, MusicState, Playback, Player};
use crate::service::MusicService;

pub(crate) const PLAYING_EVERY: Duration = Duration::from_secs(1);
pub(crate) const IDLE_EVERY: Duration = Duration::from_secs(5);
/// Leituras na cadência rápida depois de um comando, mesmo sem nada tocando: o player MPRIS (Chromium)
/// atualiza o estado só depois de o método voltar, e a releitura logo após o comando ainda vê o velho.
const HURRY_READS: u8 = 3;
/// Falhas seguidas até o controle de mídia contar como fora, e a última faixa sair da tela.
const GONE_AFTER: u8 = 3;
/// Quanto a posição pode se afastar da interpolada antes de contar como mudança (seek).
pub(crate) const POSITION_TOLERANCE_MS: u64 = 1_500;

/// Falha de leitura para o diário; nunca vai à tela.
pub type Report = Arc<dyn Fn(&MusicError) + Send + Sync>;

/// O `Report` que o servidor liga: uma linha no diário com o código do erro, sem texto livre. O diário
/// limita a repetição por evento e código: o barramento fora a cada leitura não enche o arquivo.
pub fn diary(diag: DiagClient) -> Report {
    Arc::new(move |error: &MusicError| {
        diag.report("rust.music_read_failed", "music", error.code, "leitura do player de música falhou");
    })
}

pub struct Feed {
    service: Arc<MusicService>,
    report: Report,
    /// JSON do último `MusicState` publicado; um `Arc` novo a cada mudança.
    tx: watch::Sender<Option<Arc<str>>>,
    control: Mutex<Control>,
    /// Acorda o laço quando a lista abre ou fecha: com o cartão escondido ele não tem cadência.
    demand_changed: Notify,
}

#[derive(Default)]
struct Control {
    demand: bool,
    running: bool,
    /// Sobe a cada vez que a lista volta a pedir: a leitura começada antes da parada não vale depois dela.
    round: u64,
}

impl Feed {
    /// `report` é o mesmo que o serviço recebeu.
    pub fn new(service: Arc<MusicService>, report: Report) -> Arc<Self> {
        Arc::new(Self { service, report, tx: watch::channel(None).0, control: Mutex::default(), demand_changed: Notify::new() })
    }

    pub fn subscribe(&self) -> watch::Receiver<Option<Arc<str>>> {
        self.tx.subscribe()
    }

    /// Com lista do dono aberta, liga o produtor; sem ela, ele para antes da próxima leitura e o último
    /// estado sai do canal: quem abrir a lista depois recebe primeiro uma leitura nova.
    /// Chamar dentro do runtime.
    pub fn set_demand(self: &Arc<Self>, on: bool) {
        let mut control = lock(&self.control);
        let changed = control.demand != on;
        control.demand = on;
        if changed && on {
            control.round += 1;
        }
        if !on {
            self.clear();
        }
        // O laço que já roda só precisa acordar quando a lista abre ou fecha, não a cada tique da lista.
        if changed && control.running {
            self.demand_changed.notify_one();
        }
        if on && !control.running {
            control.running = true;
            let feed = self.clone();
            tokio::spawn(async move {
                // Pânico no laço não deixa o produtor marcado como vivo para sempre.
                if tokio::spawn(feed.clone().run()).await.is_err() {
                    lock(&feed.control).running = false;
                    feed.clear();
                    (feed.report)(&MusicError::unavailable("o produtor da música caiu"));
                }
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn running(&self) -> bool {
        lock(&self.control).running
    }

    fn clear(&self) {
        self.tx.send_if_modified(|value| value.take().is_some());
    }

    async fn run(self: Arc<Self>) {
        let clock = self.service.clock().clone();
        let mut last: Option<Arc<MusicState>> = None;
        // Leituras rápidas que ainda faltam depois do último comando; zera quando algo muda.
        let mut hurry: u8 = 0;
        let mut failures: u8 = 0;
        // Acordado pelo serviço: a leitura gravada por ele vale por esta volta.
        let mut woken = false;
        loop {
            let after_wake = std::mem::take(&mut woken);
            let round = {
                let mut control = lock(&self.control);
                if !control.demand {
                    control.running = false;
                    self.clear();
                    return;
                }
                control.round
            };
            let read = match self.fresh(after_wake, clock.now_ms()) {
                Some(state) => Ok(state),
                None => self.service.state().await,
            };
            let every = match read {
                Ok(state) => {
                    failures = 0;
                    let playing = state.players.iter().any(|p| p.playback == Playback::Playing);
                    // A leitura do próprio comando pode já mudar o ativo sem o player ter mudado: só uma
                    // leitura feita aqui encerra a janela rápida.
                    if self.publish(&mut last, state, round) && !after_wake {
                        hurry = 0;
                    }
                    let fast = playing || hurry > 0;
                    hurry = hurry.saturating_sub(1);
                    if fast { PLAYING_EVERY } else { IDLE_EVERY }
                }
                Err(error) => {
                    (self.report)(&error);
                    failures = failures.saturating_add(1);
                    // Só quem tinha algo na tela precisa saber: parado ali, o cartão seguiria andando a faixa velha.
                    if failures == GONE_AFTER && last.is_some() {
                        self.publish(&mut last, Arc::new(MusicState { active: None, players: Vec::new(), at_ms: clock.now_ms() }), round);
                    }
                    IDLE_EVERY
                }
            };
            tokio::select! {
                () = clock.sleep(every) => {}
                () = self.service.woken().notified() => (hurry, woken) = (HURRY_READS, true),
                () = self.demand_changed.notified() => {}
            }
        }
    }

    /// Acordado pelo serviço, a leitura que ele acabou de gravar, se for mais nova que a cadência rápida.
    fn fresh(&self, after_wake: bool, now_ms: u64) -> Option<Arc<MusicState>> {
        let fresh_ms = PLAYING_EVERY.as_millis() as u64;
        let last = after_wake.then(|| self.service.last()).flatten();
        last.filter(|state| now_ms.saturating_sub(state.at_ms) < fresh_ms)
    }

    /// Publica o estado se ele mudou para quem o mostra. Canal vazio (parada e volta sem o laço sair):
    /// a leitura sai mesmo igual à anterior. `true` quando publicou.
    fn publish(&self, last: &mut Option<Arc<MusicState>>, state: Arc<MusicState>, round: u64) -> bool {
        let empty = self.tx.borrow().is_none();
        // Preso até publicar: a parada que limpa o canal não pode cair entre a conferência e o quadro.
        let control = lock(&self.control);
        if (empty || last.as_ref().is_none_or(|previous| changed(previous, &state)))
            && control.demand
            && control.round == round
            && let Ok(json) = serde_json::to_string(&*state)
        {
            self.tx.send_replace(Some(json.into()));
            *last = Some(state);
            return true;
        }
        false
    }
}

/// O estado mudou para quem o mostra: qualquer campo, ou a posição longe da interpolada desde `prev`.
/// Desestruturado por inteiro: campo novo não compila sem entrar aqui.
pub(crate) fn changed(prev: &MusicState, next: &MusicState) -> bool {
    let MusicState { active, players, at_ms } = prev;
    if *active != next.active || players.len() != next.players.len() {
        return true;
    }
    let elapsed = next.at_ms.saturating_sub(*at_ms);
    players.iter().zip(&next.players).any(|(a, b)| {
        let moved = match (a.position_ms, b.position_ms) {
            (Some(was), Some(now)) => {
                let expected = if a.playback == Playback::Playing { was.saturating_add(elapsed) } else { was };
                expected.abs_diff(now) > POSITION_TOLERANCE_MS
            }
            (None, None) => false,
            _ => true,
        };
        moved || *a != Player { position_ms: a.position_ms, ..b.clone() }
    })
}

#[cfg(test)]
mod tests;
