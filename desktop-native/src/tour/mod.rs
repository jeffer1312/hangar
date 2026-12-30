//! Tour de primeiro uso: balões presos às peças reais da tela, lidas pelo registro de âncoras (`app::popup`).
//! Aqui fica a fila (qual balão aparece agora) e o passo atual, sem janela; o desenho é o `balloon`.
pub mod anchors;
pub mod balloon;
pub mod state;
pub mod steps;

use std::{collections::VecDeque, time::{Duration, Instant}};
use gpui_kit::{Bounds, Pixels};
use state::{Outcome, Seen, Switch};
use steps::TourId;

/// Quanto dura a comemoração de um passo feito antes do próximo balão.
pub const CELEBRATION: Duration = Duration::from_millis(1300);

/// Quanto a dica de dentro de um painel suspenso fica à vista para fechar o painel valer o "Entendi". Os instantes do tour
/// são o relógio de quem chama (`Duration` desde uma origem fixa): o teste passa os dele.
pub const POPUP_TIP_READ: Duration = Duration::from_secs(1);

/// Passo cuja peça some por este tempo (outra sessão aberta, linha rolada para fora) é pulado, e o tour segue.
pub const STALL: Duration = Duration::from_secs(4);

/// Depois de um "Entendi", a próxima dica espera este tempo: várias seguidas viravam uma fila de balões.
pub const TIP_GAP: Duration = Duration::from_secs(120);

/// O que segura qualquer balão: diálogo aberto por cima (conexão, primeira execução, novidades), janela escondida na
/// bandeja, ou o que já foi visto ainda não lido. `popup`: o painel suspenso aberto, com as peças de dentro dele; só a
/// dica de uma delas aparece, por cima dele.
#[derive(Clone, Copy, Debug)]
pub struct Gate { pub dialogs_open: bool, pub popup: Option<&'static [&'static str]>, pub window_visible: bool, pub server_read: bool, pub now: Duration }

impl Gate {
    fn free(&self) -> bool { !self.dialogs_open && self.window_visible && self.server_read }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Tour, Tip, News }

/// Um passo do tour. As chaves são as de `tr`, sem o `native_`. `since`: a versão da visão geral em que o passo entrou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step { pub id: &'static str, pub anchor: &'static str, pub title_key: &'static str, pub body_key: &'static str, pub since: u8 }

/// A ação real que faz um passo avançar, avisada de onde ela acontece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TourEvent {
    SessionCreated, MenuOpened, GroupClosed, AccountMoved, SearchOpened, NumberedSession, ContextAdded, DictationStarted,
    PermissionCycled, ToursOpened,
}

impl TourEvent {
    #[cfg(test)]
    pub const ALL: [TourEvent; 10] = [TourEvent::SessionCreated, TourEvent::MenuOpened, TourEvent::GroupClosed, TourEvent::AccountMoved,
        TourEvent::SearchOpened, TourEvent::NumberedSession, TourEvent::ContextAdded, TourEvent::DictationStarted,
        TourEvent::PermissionCycled, TourEvent::ToursOpened];

    /// Os ids dos passos que a ação faz, em qualquer tour.
    fn steps(self) -> &'static [&'static str] {
        match self {
            // A parada das abas da visão geral sem conversa aponta o botão de nova sessão: criar a primeira a faz.
            TourEvent::SessionCreated => &["new", "sessions"],
            TourEvent::MenuOpened => &["menu", "sessions"],
            TourEvent::GroupClosed => &["group"],
            TourEvent::AccountMoved => &["account"],
            TourEvent::SearchOpened => &["search"],
            TourEvent::NumberedSession => &["number"],
            TourEvent::ContextAdded => &["attach"],
            TourEvent::DictationStarted => &["dictation"],
            TourEvent::PermissionCycled => &[steps::PERMISSION],
            TourEvent::ToursOpened => &["tours"],
        }
    }

    /// A peça do passo: a novidade presa a ela também é aprendida pela ação.
    fn anchor(self) -> &'static str {
        match self {
            TourEvent::SessionCreated => anchors::NEW_SESSION,
            TourEvent::MenuOpened | TourEvent::GroupClosed | TourEvent::NumberedSession => anchors::SESSION_ROW,
            TourEvent::AccountMoved => anchors::COMPOSER_ACCOUNT,
            TourEvent::SearchOpened => anchors::TOPBAR_SEARCH,
            TourEvent::ContextAdded => anchors::COMPOSER,
            TourEvent::DictationStarted => anchors::DICTATION_TOGGLE,
            TourEvent::PermissionCycled => anchors::CTL_MODE,
            TourEvent::ToursOpened => anchors::TOPBAR_TOURS,
        }
    }
}

/// Dica ou novidade esperando a vez, com a âncora e os textos já prontos.
#[derive(Clone, Debug, PartialEq)]
pub struct Note { pub id: String, pub anchor: String, pub title: String, pub body: String }

/// O balão deste quadro.
#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    pub kind: Kind,
    pub id: String,
    pub anchor: String,
    pub title: String,
    pub body: String,
    /// No tour: este passo e o total, contando de 1.
    pub progress: Option<(usize, usize)>,
    /// O passo acabou de ser feito: a comemoração começou aqui.
    pub celebrating: Option<Instant>,
    /// Quem já viu a visão geral recebe só os passos novos: o balão diz que são novos.
    pub fresh: bool,
    /// Há passo antes deste na volta (o Voltar fica ativo).
    pub can_back: bool,
}

/// Botão do balão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice { Skip, Back, SkipTour, Later, TipOk, TipsOff, Close }

pub struct Tour {
    pub seen: Seen,
    steps: Vec<Step>,
    /// Passo na tela; `None` com o tour encerrado, adiado ("Ver depois") ou já visto.
    current: Option<usize>,
    /// Algum passo desta volta foi feito pela ação, não pulado: o fim grava `done`.
    done_any: bool,
    celebrated: Option<(usize, Instant)>,
    tips: VecDeque<Note>,
    /// A novidade do "Mostrar no app" e, feita a ação da peça dela, desde quando comemora.
    news: Option<(Note, Option<Instant>)>,
    /// O primeiro servidor respondeu ou falhou na leitura do visto: antes disso o tour abriria sem saber que outro
    /// aparelho já o mostrou.
    pub server_read: bool,
    /// Um passo desta volta já apareceu, ou a pessoa pediu "Ver o tour de novo": o visto que chega do servidor não o tira
    /// da tela.
    keep_open: bool,
    /// Onde o balão apareceu por último: a comemoração continua ali quando a peça some com a própria ação.
    pub last_target: Option<(String, Bounds<Pixels>)>,
    generation: u64,
    /// `tour.json` existe mas não foi lido: gravar agora apagaria o que já foi visto.
    pub read_failed: bool,
    /// O balão do último desenho, fora da comemoração: o Esc o fecha pelo teclado.
    pub shown: Option<(String, Kind)>,
    /// A dica de dentro do painel suspenso aberto na tela, e desde quando.
    popup_tip: Option<(String, Duration)>,
    /// O tour da volta: só a visão geral grava o visto.
    pub which: TourId,
    /// A volta da visão geral leva só os passos novos para quem já a viu.
    news_only: bool,
    /// O passo cuja peça não está na tela, e desde quando (`stalled`).
    missing: Option<(String, Duration)>,
    /// O último "Entendi" de dica (`TIP_GAP`).
    tip_ok_at: Option<Duration>,
}

impl Tour {
    pub fn new(seen: Seen) -> Self {
        Self { seen, steps: Vec::new(), current: None, done_any: false, celebrated: None, tips: VecDeque::new(), news: None,
            server_read: false, keep_open: false, last_target: None, generation: 0, read_failed: false, shown: None, popup_tip: None,
            which: TourId::Overview, news_only: false, missing: None, tip_ok_at: None }
    }

    /// O Esc no balão vale o botão que só fecha: "Ver depois", "Entendi" ou "Fechar".
    pub fn escape_choice(&self) -> Option<(String, Choice)> {
        let (id, kind) = self.shown.clone()?;
        Some((id, match kind { Kind::Tour => Choice::Later, Kind::Tip => Choice::TipOk, Kind::News => Choice::Close }))
    }

    /// O que muda o balão na tela: quem chama compara antes e depois para não redesenhar à toa.
    pub fn visible_state(&self) -> (Option<usize>, Option<usize>, Option<(String, bool)>) {
        (self.current, self.celebrated.map(|c| c.0), self.news.as_ref().map(|(n, d)| (n.id.clone(), d.is_some())))
    }

    #[cfg(test)]
    pub fn with_steps(seen: Seen, steps: Vec<Step>) -> Self {
        let mut tour = Self::new(seen);
        tour.set_steps(steps);
        tour
    }

    /// A visão geral: entra quando a lista é lida, e de novo no "Ver o tour de novo". Nunca vista: os passos que ainda não
    /// passaram; vista numa versão anterior: só os passos que entraram depois dela.
    pub fn set_steps(&mut self, steps: Vec<Step>) {
        let version = self.seen.version();
        self.news_only = !self.keep_open && self.seen.tour.is_some();
        // Reaberto no meio do tour: o que já passou não volta; "Ver o tour de novo" (keep_open) mostra tudo.
        let steps: Vec<Step> = if self.keep_open { steps }
            else if self.news_only { steps.into_iter().filter(|step| step.since > version).collect() }
            else { steps.into_iter().filter(|step| !self.seen.tips.contains(&steps::tip_id(step))).collect() };
        self.which = TourId::Overview;
        self.current = (!steps.is_empty()).then_some(0);
        (self.steps, self.done_any, self.celebrated, self.missing) = (steps, false, None, None);
    }

    /// Um tour de área, pedido no menu: mostra tudo e não grava nada.
    pub fn start(&mut self, which: TourId, steps: Vec<Step>) {
        (self.which, self.news_only, self.keep_open) = (which, false, true);
        self.current = (!steps.is_empty()).then_some(0);
        (self.steps, self.done_any, self.celebrated, self.missing) = (steps, false, None, None);
    }

    /// A peça do passo `id` não está na tela: diz se faz `STALL` que ela sumiu (aí o passo é pulado). `None` = achada.
    pub fn stalled(&mut self, id: Option<&str>, now: Duration) -> bool {
        let Some(id) = id else { self.missing = None; return false };
        match &self.missing {
            Some((missing, since)) if missing == id => now.saturating_sub(*since) >= STALL,
            _ => { self.missing = Some((id.to_owned(), now)); false }
        }
    }

    /// A peça do passo `id` já está sendo esperada (`stalled`).
    pub fn is_missing(&self, id: &str) -> bool { self.missing.as_ref().is_some_and(|(missing, _)| missing == id) }

    /// O visto da visão geral ao fim da volta: `done` ou `skipped` e a versão atual.
    fn finish_overview(&mut self) {
        self.seen.tour = self.seen.tour.max(Some(if self.done_any { Outcome::Done } else { Outcome::Skipped }));
        self.seen.tips.insert(state::version_mark(steps::OVERVIEW_VERSION));
    }

    /// O que gravar: o estado e a geração desta gravação (`state::save`); nada com a leitura falha.
    pub fn to_save(&mut self) -> Option<(Seen, u64)> {
        if self.read_failed { return None; }
        self.generation += 1;
        Some((self.seen.clone(), self.generation))
    }

    /// Um balão por vez: a novidade que a pessoa pediu, a comemoração, o passo do tour, e só depois a dica. Com um painel
    /// suspenso aberto, só a dica de uma peça dele, mesmo no meio do tour.
    pub fn next_surface(&self, gate: &Gate) -> Option<Surface> {
        if !gate.free() { return None; }
        // O painel suspenso fica abaixo do balão e cobre o resto: por cima dele só cabe a dica de uma peça de dentro dele.
        // A novidade de uma peça de dentro dele também: o "Mostrar no app" abre o painel para apontá-la.
        let news = self.news.as_ref().filter(|(news, done)| done.is_none_or(|at| at.elapsed() < CELEBRATION)
            && gate.popup.is_none_or(|inside| inside.contains(&news.anchor.as_str())));
        if let Some((news, done)) = news { return Some(Surface { celebrating: *done, ..note(Kind::News, news) }); }
        if let Some(inside) = gate.popup { return self.queued_tip(|anchor| inside.contains(&anchor)); }
        if let Some((step, at)) = self.celebrated.filter(|(_, at)| at.elapsed() < CELEBRATION) { return Some(self.step_surface(step, Some(at))); }
        if let Some(step) = self.current { return Some(self.step_surface(step, None)); }
        // ponytail: o intervalo só acaba num desenho seguinte; a raiz redesenha a cada evento da lista, sem timer próprio.
        if self.tip_ok_at.is_some_and(|at| gate.now.saturating_sub(at) < TIP_GAP) { return None; }
        // A dica de dentro de um painel suspenso só aparece com ele aberto: na saída dele a peça ainda é desenhada por alguns
        // quadros, e o balão piscaria sem dar tempo de ser lido.
        self.queued_tip(|anchor| !anchors::in_popup(anchor))
    }

    /// A primeira dica da fila cuja peça passa em `fits`.
    fn queued_tip(&self, fits: impl Fn(&str) -> bool) -> Option<Surface> {
        // Desligadas noutro aparelho depois de entrar na fila: não aparecem.
        if self.seen.tips_off() { return None; }
        self.tips.iter().find(|tip| fits(&tip.anchor)).map(|tip| note(Kind::Tip, tip))
    }

    fn step_surface(&self, index: usize, celebrating: Option<Instant>) -> Surface {
        let step = self.steps[index];
        Surface { kind: Kind::Tour, id: step.id.to_owned(), anchor: step.anchor.to_owned(), title: crate::i18n::tr(step.title_key),
            body: crate::i18n::tr(step.body_key), progress: Some((index + 1, self.steps.len())), celebrating, fresh: self.news_only,
            can_back: index > 0 }
    }

    /// O botão pertence ao balão `id`: o passo na tela, uma dica da fila (com um painel suspenso aberto, a de dentro dele
    /// pode não ser a da frente) ou a novidade.
    fn owns(&self, id: &str, choice: Choice) -> bool {
        match choice {
            Choice::Skip | Choice::Back | Choice::SkipTour | Choice::Later => self.current.is_some_and(|index| self.steps[index].id == id),
            Choice::TipOk | Choice::TipsOff => self.tips.iter().any(|tip| tip.id == id),
            Choice::Close => self.news.as_ref().is_some_and(|(news, done)| done.is_none() && news.id == id),
        }
    }

    /// `id` é o do balão clicado: clique que chega depois de o balão mudar (duplo clique, ação que avançou o passo) não
    /// vale para o seguinte. Diz se o visto mudou e precisa ser gravado.
    pub fn choose(&mut self, id: &str, choice: Choice) -> bool {
        if !self.owns(id, choice) { return false; }
        match choice {
            Choice::Skip => self.advance(false),
            // Volta um passo sem desfazer nada do visto.
            Choice::Back => {
                if let Some(index) = self.current.filter(|index| *index > 0) { (self.current, self.celebrated, self.missing) = (Some(index - 1), None, None); }
                false
            }
            // Quem já conhece o app encerra de uma vez: não volta sozinho, só pelo menu de tours. O de área não grava nada.
            Choice::SkipTour => {
                (self.current, self.celebrated) = (None, None);
                if self.which != TourId::Overview { return false; }
                self.finish_overview();
                true
            }
            // Não grava: o tour volta na próxima abertura.
            Choice::Later => { self.current = None; self.celebrated = None; false }
            Choice::TipOk => {
                self.tips.retain(|tip| tip.id != id);
                self.seen.tips.insert(id.to_owned())
            }
            Choice::TipsOff => {
                self.tips.clear();
                self.seen.tips_switch = Some(Switch::now(true));
                true
            }
            Choice::Close => { self.news = None; false }
        }
    }

    /// A ação real aconteceu: avança só se é a do passo na tela. Diz se o visto mudou.
    pub fn tour_event(&mut self, event: TourEvent) -> bool {
        // A novidade não grava nada: só comemora e sai.
        if let Some((news, done)) = &mut self.news && done.is_none() && news.anchor == event.anchor() { *done = Some(Instant::now()); }
        match self.current {
            Some(index) if event.steps().contains(&self.steps[index].id) => self.advance(true),
            _ => false,
        }
    }

    fn advance(&mut self, done: bool) -> bool {
        let Some(index) = self.current else { return false };
        if done {
            self.done_any = true;
            self.celebrated = Some((index, Instant::now()));
        }
        self.missing = None;
        let overview = self.which == TourId::Overview;
        // Passo da visão geral que já passou não volta ao reabrir o app no meio dela. Os de área não gravam nada.
        let marked = overview && self.seen.tips.insert(steps::tip_id(&self.steps[index]));
        if index + 1 < self.steps.len() {
            self.current = Some(index + 1);
            return marked;
        }
        self.current = None;
        if overview { self.finish_overview(); }
        overview
    }

    /// O visto de um servidor chegou. Tour que ainda não apareceu e que o servidor diz visto não abre. Diz se o visto mudou.
    pub fn absorb(&mut self, server: Seen) -> bool {
        let before = self.seen.clone();
        self.seen.merge(server);
        // Visão geral ainda não mostrada que outro aparelho já viu: fica só o que entrou depois da versão que ele viu.
        if self.seen.tour.is_some() && !self.keep_open && self.which == TourId::Overview {
            let version = self.seen.version();
            self.steps.retain(|step| step.since > version);
            self.news_only = true;
            self.current = (!self.steps.is_empty()).then_some(0);
        }
        self.seen != before
    }

    /// O balão deste quadro foi desenhado.
    pub fn showing(&mut self, surface: &Surface, now: Duration) {
        if surface.kind == Kind::Tour { self.keep_open = true; }
        let popup = surface.kind == Kind::Tip && anchors::in_popup(&surface.anchor);
        if !popup { self.popup_tip = None; }
        else if self.popup_tip.as_ref().is_none_or(|(id, _)| *id != surface.id) { self.popup_tip = Some((surface.id.clone(), now)); }
    }

    /// "Ver o tour de novo" (menu de tours, Configurações › Sobre): mostra a visão geral inteira; quem chama refaz os passos
    /// (`set_steps`). O visto fica: a volta pedida não muda o que já foi visto.
    pub fn restart(&mut self) { self.keep_open = true; }

    /// Dica que ainda não foi vista entra na fila; espera o tour acabar, salvo a de dentro de um painel suspenso aberto.
    pub fn offer_tip(&mut self, tip: Note) {
        if !self.may_offer(&tip.id) { return; }
        self.tips.push_back(tip);
    }

    /// A pessoa pediu "Mostrar no app" de uma novidade desta peça e o balão ainda não foi fechado.
    pub fn shows_news_at(&self, anchor: &str) -> bool { self.news.as_ref().is_some_and(|(news, _)| news.anchor == anchor) }

    /// A dica ainda pode aparecer (pode já estar na fila): é o que decide desenhar a âncora dela.
    pub fn tip_pending(&self, id: &str) -> bool {
        !self.seen.tips_off() && !self.seen.tips.contains(id)
    }

    /// A dica entraria agora na fila.
    pub fn may_offer(&self, id: &str) -> bool { self.tip_pending(id) && !self.tips.iter().any(|t| t.id == id) }

    pub fn queued_tips(&self) -> usize { self.tips.len() }

    /// A dica cuja peça não está na tela vai para o fim, para não segurar as outras.
    pub fn defer_tip(&mut self, id: &str) {
        if let Some(at) = self.tips.iter().position(|tip| tip.id == id) && let Some(tip) = self.tips.remove(at) { self.tips.push_back(tip); }
    }

    /// Um "Entendi" de dica em `at`: a próxima espera `TIP_GAP`.
    pub fn rest_tips(&mut self, at: Duration) { self.tip_ok_at = Some(at); }

    /// O "Mostrar dicas" das Configurações. Diz se o visto mudou.
    pub fn set_tips(&mut self, on: bool) -> bool {
        if self.seen.tips_off() != on { return false; }
        if !on { self.tips.clear(); }
        self.seen.tips_switch = Some(Switch::now(!on));
        true
    }

    /// O painel suspenso fechou: com a dica de uma peça dele na tela por `POPUP_TIP_READ`, fechar vale o "Entendi", porque
    /// sem o painel a peça não existe e a dica voltaria a cada abertura. Diz se o visto mudou.
    pub fn popup_closed(&mut self, now: Duration) -> bool {
        let Some((id, since)) = self.popup_tip.take() else { return false };
        let on_screen = self.shown.as_ref().is_some_and(|(shown, kind)| *kind == Kind::Tip && *shown == id);
        on_screen && now.saturating_sub(since) >= POPUP_TIP_READ && self.choose(&id, Choice::TipOk)
    }

    /// "Mostrar no app" de uma novidade: aparece na hora, por cima do tour.
    pub fn show_news(&mut self, news: Note) { self.news = Some((news, None)); }

    /// Dispensa uma novidade pendente quando a página da âncora sai da tela.
    pub fn dismiss_news_for(&mut self, anchor: &str) {
        if self.news.as_ref().is_some_and(|(n, _)| n.anchor == anchor) {
            self.news = None;
        }
    }
}

fn note(kind: Kind, note: &Note) -> Surface {
    Surface { kind, id: note.id.clone(), anchor: note.anchor.clone(), title: note.title.clone(), body: note.body.clone(), progress: None,
        celebrating: None, fresh: false, can_back: false }
}

/// O retrato de aparelhos da lista do dono traz algum celular: é quando a dica do celular faz sentido. Ela segue a regra das
/// outras dicas (vista uma vez, não volta): o mesmo celular ganha id novo a cada instalação do app.
pub fn has_phone(devices: &serde_json::Value) -> bool {
    devices.as_array().is_some_and(|list| list.iter().any(|device| device.get("id").and_then(|id| id.as_str()).is_some()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FREE: Gate = Gate { dialogs_open: false, popup: None, window_visible: true, server_read: true, now: Duration::ZERO };
    const HEALTH_OPEN: Gate = Gate { popup: Some(anchors::HEALTH_POPOVER), ..FREE };

    fn steps() -> Vec<Step> {
        ["new", "search", "menu"].map(|id| Step { id, anchor: anchors::COMPOSER, title_key: "tour_later", body_key: "tour_later", since: 1 }).to_vec()
    }

    #[test]
    fn escape_only_closes_the_balloon_on_screen() {
        let mut tour = Tour::new(Seen::default());
        assert_eq!(tour.escape_choice(), None, "sem balão, o Esc segue para quem vem depois");
        for (kind, choice) in [(Kind::Tour, Choice::Later), (Kind::Tip, Choice::TipOk), (Kind::News, Choice::Close)] {
            tour.shown = Some(("x".to_owned(), kind));
            assert_eq!(tour.escape_choice(), Some(("x".to_owned(), choice)));
        }
    }

    fn tip(id: &str) -> Note { Note { id: id.to_owned(), anchor: anchors::QUEUE_PANEL.to_owned(), title: "t".into(), body: "b".into() } }

    fn machines_tip() -> Note { Note { anchor: anchors::HEALTH_MACHINES.to_owned(), ..tip("health-machines") } }

    #[test]
    fn popup_tip_shows_over_the_open_popup_and_closing_it_marks_the_tip_seen() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        tour.offer_tip(tip("fila"));
        tour.offer_tip(machines_tip());
        let surface = tour.next_surface(&HEALTH_OPEN).unwrap();
        assert_eq!(surface.id, "health-machines", "com o popover aberto, a dica de dentro dele passa na frente do tour e das outras dicas");
        let at = Duration::from_secs(10);
        let draw = |tour: &mut Tour| { tour.showing(&surface, at); tour.shown = Some((surface.id.clone(), Kind::Tip)); };
        draw(&mut tour);
        assert!(!tour.popup_closed(at + POPUP_TIP_READ / 2), "aberto e fechado logo: a dica não foi lida e volta");
        assert_eq!(tour.next_surface(&HEALTH_OPEN).map(|s| s.id), Some("health-machines".to_owned()));
        draw(&mut tour);
        assert!(tour.popup_closed(at + POPUP_TIP_READ), "fechar o popover depois de ver a dica vale o Entendi");
        assert!(tour.seen.tips.contains("health-machines"));
        assert!(!tour.may_offer("health-machines"), "não volta ao abrir o popover de novo");
        assert_eq!(tour.next_surface(&HEALTH_OPEN), None);
    }

    #[test]
    fn popup_tip_never_shows_with_the_popup_closed() {
        let mut tour = Tour::new(Seen::default());
        tour.offer_tip(machines_tip());
        assert_eq!(tour.next_surface(&FREE), None, "na saída do popover a peça ainda existe: o balão piscaria");
        tour.offer_tip(tip("fila"));
        assert_eq!(tour.next_surface(&FREE).map(|s| s.id), Some("fila".to_owned()), "e não segura as outras dicas");
        assert_eq!(tour.next_surface(&Gate { popup: Some(&[]), ..FREE }), None, "outro painel aberto segura todas");
    }

    #[test]
    fn tips_and_news_of_the_new_session_dialog_show_over_it() {
        const CREATE_OPEN: Gate = Gate { popup: Some(anchors::CREATE_DIALOG), ..FREE };
        let mut tour = Tour::new(Seen::default());
        tour.offer_tip(Note { anchor: anchors::NEW_FOLDER.to_owned(), ..tip("new-folder") });
        assert_eq!(tour.next_surface(&FREE), None, "fora do diálogo a peça não existe");
        assert_eq!(tour.next_surface(&CREATE_OPEN).map(|s| s.id), Some("new-folder".to_owned()));
        tour.show_news(Note { anchor: anchors::NEW_FOLDER.to_owned(), ..tip("nova-pasta-e-raiz") });
        assert_eq!(tour.next_surface(&CREATE_OPEN).map(|s| (s.id, s.kind)), Some(("nova-pasta-e-raiz".to_owned(), Kind::News)),
            "o Mostrar no app aponta a peça com o diálogo aberto");
        // A pílula da conta do Antigravity também mora no compositor da conversa nova, sem diálogo.
        let mut tour = Tour::new(Seen::default());
        tour.offer_tip(Note { anchor: anchors::CREATE_AGY_ACCOUNT.to_owned(), ..tip("agy-account") });
        assert_eq!(tour.next_surface(&FREE).map(|s| s.id), Some("agy-account".to_owned()));
        assert_eq!(tour.next_surface(&CREATE_OPEN).map(|s| s.id), Some("agy-account".to_owned()));
    }

    #[test]
    fn popup_tip_ok_marks_it_even_with_another_tip_ahead() {
        let mut tour = Tour::new(Seen::default());
        tour.offer_tip(tip("fila"));
        tour.offer_tip(machines_tip());
        assert!(tour.choose("health-machines", Choice::TipOk), "o Entendi vale para a dica clicada, não para a da frente");
        assert!(!tour.may_offer("health-machines"));
        assert_eq!(tour.next_surface(&FREE).map(|s| s.id), Some("fila".to_owned()));
    }

    /// Clique no balão que está na vez.
    pub(crate) fn pick(tour: &mut Tour, choice: Choice) -> bool {
        let id = match choice {
            Choice::Skip | Choice::Back | Choice::SkipTour | Choice::Later => tour.current.map(|index| tour.steps[index].id.to_owned()),
            Choice::TipOk | Choice::TipsOff => tour.tips.front().map(|tip| tip.id.clone()),
            Choice::Close => tour.news.as_ref().map(|(news, _)| news.id.clone()),
        }.unwrap_or_default();
        tour.choose(&id, choice)
    }

    #[test]
    fn open_dialog_holds_the_tour() {
        let tour = Tour::with_steps(Seen::default(), steps());
        assert_eq!(tour.next_surface(&Gate { dialogs_open: true, ..FREE }), None);
        assert!(tour.next_surface(&FREE).is_some());
    }

    #[test]
    fn hidden_window_or_unread_state_holds_everything() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        tour.offer_tip(tip("fila"));
        assert_eq!(tour.next_surface(&Gate { window_visible: false, ..FREE }), None);
        assert_eq!(tour.next_surface(&Gate { server_read: false, ..FREE }), None);
    }

    #[test]
    fn tour_comes_before_a_pending_tip_and_the_tip_follows_the_end() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        tour.offer_tip(tip("fila"));
        let shown = tour.next_surface(&FREE).unwrap();
        assert_eq!((shown.kind, shown.id.as_str(), shown.progress), (Kind::Tour, "new", Some((1, 3))));
        pick(&mut tour, Choice::Later);
        let shown = tour.next_surface(&FREE).unwrap();
        assert_eq!((shown.kind, shown.id.as_str()), (Kind::Tip, "fila"));
    }

    #[test]
    fn skipping_the_tour_ends_it_for_good_until_asked_again() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        assert!(pick(&mut tour, Choice::SkipTour), "grava");
        assert_eq!(tour.seen.tour, Some(Outcome::Skipped));
        assert_eq!(tour.next_surface(&FREE), None);
        let reopened = Tour::with_steps(tour.seen.clone(), steps());
        assert_eq!(reopened.next_surface(&FREE), None, "não volta sozinho na próxima abertura");
        let mut asked = Tour::with_steps(tour.seen.clone(), steps());
        asked.restart();
        asked.set_steps(steps());
        assert_eq!(asked.next_surface(&FREE).unwrap().id, "new", "\"Ver o tour de novo\" traz de volta");
    }

    #[test]
    fn skipping_every_step_records_skipped() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        assert!(pick(&mut tour, Choice::Skip), "o passo pulado não volta como dica");
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "search");
        assert!(pick(&mut tour, Choice::Skip));
        assert!(pick(&mut tour, Choice::Skip), "o fim grava");
        assert_eq!(tour.seen.tour, Some(Outcome::Skipped));
        assert!(tour.seen.tips.contains("tour-search"));
        assert_eq!(tour.next_surface(&FREE), None);
    }

    #[test]
    fn one_step_done_by_the_action_records_done_and_celebrates() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        assert!(!tour.tour_event(TourEvent::SearchOpened), "o passo na tela é outro");
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "new");
        pick(&mut tour, Choice::Skip);
        assert!(tour.tour_event(TourEvent::SearchOpened), "o passo feito não volta como dica");
        let shown = tour.next_surface(&FREE).unwrap();
        assert_eq!(shown.id, "search", "a comemoração fica no passo feito");
        assert!(shown.celebrating.is_some());
        assert!(pick(&mut tour, Choice::Skip));
        assert_eq!(tour.seen.tour, Some(Outcome::Done));
    }

    #[test]
    fn later_closes_without_recording_and_seen_tour_does_not_start() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        assert!(!pick(&mut tour, Choice::Later));
        assert_eq!(tour.seen, Seen::default());
        assert_eq!(tour.next_surface(&FREE), None);
        let done = Tour::with_steps(Seen { tour: Some(Outcome::Skipped), ..Default::default() }, steps());
        assert_eq!(done.next_surface(&FREE), None);
    }

    #[test]
    fn restart_shows_the_whole_tour_and_keeps_what_was_seen() {
        let seen = Seen { tour: Some(Outcome::Done), tips: ["fila".to_owned()].into(), ..Default::default() };
        let mut tour = Tour::with_steps(seen, steps());
        tour.restart();
        tour.set_steps(steps());
        assert_eq!(tour.seen.tour, Some(Outcome::Done));
        assert!(tour.seen.tips.contains("fila"));
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "new");
    }

    #[test]
    fn reopening_mid_tour_skips_the_steps_already_passed() {
        let seen = Seen { tips: ["tour-new".to_owned()].into(), ..Default::default() };
        let tour = Tour::with_steps(seen, steps());
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "search", "o passo feito antes de fechar não volta");
    }

    #[test]
    fn seen_tip_or_tips_off_never_queue() {
        let mut tour = Tour::new(Seen { tips: ["fila".to_owned()].into(), ..Default::default() });
        tour.offer_tip(tip("fila"));
        assert_eq!(tour.next_surface(&FREE), None);
        tour.offer_tip(tip("citar"));
        assert!(pick(&mut tour, Choice::TipsOff));
        tour.offer_tip(tip("abas"));
        assert_eq!(tour.next_surface(&FREE), None);
    }

    #[test]
    fn click_from_a_balloon_that_already_left_is_ignored() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        tour.offer_tip(tip("fila"));
        tour.offer_tip(tip("citar"));
        tour.choose("new", Choice::Later);
        assert!(tour.choose("fila", Choice::TipOk));
        assert!(!tour.choose("fila", Choice::TipOk), "o segundo clique era da dica que já saiu");
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "citar");

        let mut tour = Tour::with_steps(Seen::default(), steps());
        tour.tour_event(TourEvent::SessionCreated);
        assert!(!tour.choose("new", Choice::Skip), "o Pular era do passo que a ação já fez");
        assert_eq!(tour.steps[tour.current.unwrap()].id, "search");
    }

    #[test]
    fn unreadable_state_is_never_saved() {
        let mut tour = Tour::new(Seen::default());
        assert!(tour.to_save().is_some());
        tour.read_failed = true;
        assert_eq!(tour.to_save(), None);
    }

    #[test]
    fn seen_on_the_server_cancels_only_a_tour_not_yet_shown_nor_asked_for() {
        let done = || Seen { tour: Some(Outcome::Done), ..Default::default() };
        let mut waiting = Tour::with_steps(Seen::default(), steps());
        assert!(waiting.absorb(done()));
        assert_eq!(waiting.next_surface(&FREE), None);

        let mut on_screen = Tour::with_steps(Seen::default(), steps());
        on_screen.showing(&on_screen.next_surface(&FREE).unwrap(), Duration::ZERO);
        on_screen.absorb(done());
        assert_eq!(on_screen.next_surface(&FREE).unwrap().id, "new");

        let mut asked = Tour::with_steps(Seen { tour: Some(Outcome::Done), ..Default::default() }, steps());
        asked.restart();
        asked.set_steps(steps());
        asked.absorb(done());
        assert_eq!(asked.seen.tour, Some(Outcome::Done));
        assert_eq!(asked.next_surface(&FREE).unwrap().id, "new", "o tour pedido pela pessoa continua");

        let mut nothing_new = Tour::new(Seen::default());
        assert!(!nothing_new.absorb(Seen::default()));
    }

    #[test]
    fn hidden_tip_goes_to_the_back_and_the_next_one_shows() {
        let mut tour = Tour::new(Seen::default());
        tour.offer_tip(tip("fila"));
        tour.offer_tip(tip("citar"));
        tour.defer_tip("fila");
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "citar");
        assert!(pick(&mut tour, Choice::TipOk), "o Entendi vale para a que está na tela");
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "fila");
        assert!(!tour.may_offer("citar") && !tour.may_offer("fila"), "vista e na fila não entram de novo");
        assert!(tour.tip_pending("fila"), "a da fila ainda desenha a âncora");
    }

    #[test]
    fn tips_switch_turns_them_off_and_back_on() {
        let mut tour = Tour::new(Seen::default());
        tour.offer_tip(tip("fila"));
        assert!(tour.set_tips(false));
        assert!(!tour.set_tips(false), "já desligadas");
        assert_eq!(tour.next_surface(&FREE), None);
        assert!(!tour.tip_pending("citar"));
        assert!(tour.set_tips(true));
        assert_eq!(tour.seen.tips_switch.as_ref().map(|s| s.on), Some(false));
        tour.offer_tip(tip("citar"));
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "citar");
    }

    #[test]
    fn tips_turned_off_elsewhere_drop_the_queued_one() {
        let mut tour = Tour::new(Seen::default());
        tour.offer_tip(tip("fila"));
        tour.seen.tips_switch = Some(Switch::now(true));
        assert_eq!(tour.next_surface(&FREE), None);
    }

    fn devices(ids: &[&str]) -> serde_json::Value {
        serde_json::Value::Array(ids.iter()
            .map(|id| serde_json::json!({"id": id, "kind": "android", "first_seen": "2026-11-30T12:00:00Z"})).collect())
    }

    #[test]
    fn only_a_list_with_a_phone_calls_for_the_phone_tip() {
        assert!(!has_phone(&devices(&[])), "retrato vazio não dispara");
        assert!(!has_phone(&serde_json::json!({"id": "x"})), "formato estranho não dispara");
        assert!(has_phone(&devices(&["a"])));
    }

    #[test]
    fn the_phone_tip_once_seen_does_not_come_back_with_a_new_phone() {
        let mut tour = Tour::new(Seen::default());
        assert!(tour.may_offer(steps::PRESENCE));
        tour.offer_tip(Note { id: steps::PRESENCE.to_owned(), ..tip("x") });
        assert!(pick(&mut tour, Choice::TipOk));
        // O mesmo Android reinstalado chega com outro id.
        assert!(has_phone(&devices(&["a", "b"])));
        assert!(!tour.may_offer(steps::PRESENCE));
        assert!(!Tour::new(tour.seen.clone()).may_offer(steps::PRESENCE), "nem na próxima abertura");
    }

    #[test]
    fn a_phone_tip_that_never_showed_comes_back_on_the_next_opening() {
        let mut tour = Tour::new(Seen::default());
        tour.offer_tip(Note { id: steps::PRESENCE.to_owned(), ..tip("x") });
        // O app fecha com a dica na fila, sem aparecer: nada vai ao visto.
        assert!(Tour::new(tour.seen.clone()).may_offer(steps::PRESENCE));
    }

    #[test]
    fn news_shows_over_the_tour_and_closes_without_recording() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        tour.show_news(tip("novidade"));
        assert_eq!(tour.next_surface(&FREE).unwrap().kind, Kind::News);
        assert!(!pick(&mut tour, Choice::Close));
        assert_eq!(tour.next_surface(&FREE).unwrap().kind, Kind::Tour);
    }

    #[test]
    fn news_learned_by_the_action_on_its_piece_celebrates_and_leaves() {
        let mut tour = Tour::new(Seen::default());
        tour.show_news(Note { anchor: anchors::TOPBAR_SEARCH.to_owned(), ..tip("novidade") });
        assert!(!tour.tour_event(TourEvent::DictationStarted));
        assert!(tour.next_surface(&FREE).unwrap().celebrating.is_none(), "a ação de outra peça não conta");
        assert!(!tour.tour_event(TourEvent::SearchOpened), "a novidade não grava nada");
        let shown = tour.next_surface(&FREE).unwrap();
        assert_eq!(shown.kind, Kind::News);
        assert!(shown.celebrating.is_some());
        assert!(!tour.choose("novidade", Choice::Close), "comemorando, o Fechar já não vale");
        tour.news = Some((tip("novidade"), Instant::now().checked_sub(CELEBRATION)));
        assert_eq!(tour.next_surface(&FREE), None, "acabada a comemoração, o balão sai");
    }

    /// A peça de cada evento é a de um passo dele: a novidade presa a ela avança com a mesma ação.
    #[test]
    fn every_event_points_at_the_piece_of_its_step() {
        use steps::{Agent, Snapshot, TourId};
        let full = Snapshot { sessions: 2, accounts: Some(2), codex: true, transcription: Some(true), open: Some(Agent::Claude) };
        let empty = Snapshot { sessions: 0, ..full };
        let all: Vec<Step> = [full, empty].iter()
            .flat_map(|s| [TourId::Overview].into_iter().chain(TourId::AREAS).flat_map(move |which| steps::plan(which, s))).collect();
        for event in TourEvent::ALL {
            assert!(all.iter().any(|step| event.steps().contains(&step.id) && step.anchor == event.anchor()), "{event:?}");
        }
    }

    fn versioned() -> Vec<Step> {
        let mut steps = steps();
        steps.push(Step { id: "tours", since: 2, ..steps[0] });
        steps
    }

    #[test]
    fn who_saw_an_older_overview_gets_only_the_new_step_marked_as_new() {
        let old = Seen { tour: Some(Outcome::Skipped), ..Default::default() };
        let mut tour = Tour::with_steps(old, versioned());
        let shown = tour.next_surface(&FREE).unwrap();
        assert_eq!((shown.id.as_str(), shown.progress, shown.fresh), ("tours", Some((1, 1)), true));
        assert!(pick(&mut tour, Choice::Skip), "o fim grava a versão nova");
        assert_eq!(tour.seen.version(), steps::OVERVIEW_VERSION);
        assert_eq!(Tour::with_steps(tour.seen.clone(), versioned()).next_surface(&FREE), None, "não volta");
        let first = Tour::with_steps(Seen::default(), versioned());
        assert!(!first.next_surface(&FREE).unwrap().fresh, "quem nunca viu vê tudo, sem a etiqueta");
    }

    #[test]
    fn back_returns_one_step_without_recording() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        assert!(!tour.next_surface(&FREE).unwrap().can_back);
        pick(&mut tour, Choice::Skip);
        assert!(tour.next_surface(&FREE).unwrap().can_back);
        let seen = tour.seen.clone();
        assert!(!pick(&mut tour, Choice::Back));
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "new");
        assert_eq!(tour.seen, seen);
        assert!(!pick(&mut tour, Choice::Back), "no primeiro passo o Voltar não faz nada");
        assert_eq!(tour.next_surface(&FREE).unwrap().id, "new");
    }

    #[test]
    fn area_tour_never_records_and_closes_on_skip() {
        let mut tour = Tour::new(Seen::default());
        tour.start(steps::TourId::Conversation, steps());
        assert!(!pick(&mut tour, Choice::Skip) && !pick(&mut tour, Choice::Skip) && !pick(&mut tour, Choice::Skip));
        assert_eq!(tour.seen, Seen::default(), "nem passo marcado nem visão geral vista");
        assert_eq!(tour.next_surface(&FREE), None);
        tour.start(steps::TourId::List, steps());
        assert!(!pick(&mut tour, Choice::SkipTour));
        assert_eq!(tour.seen, Seen::default());
    }

    #[test]
    fn a_step_whose_piece_is_gone_stalls_after_the_wait() {
        let mut tour = Tour::with_steps(Seen::default(), steps());
        let at = Duration::from_secs(10);
        assert!(!tour.stalled(Some("new"), at));
        assert!(!tour.stalled(Some("new"), at + STALL / 2));
        assert!(tour.stalled(Some("new"), at + STALL));
        assert!(!tour.stalled(None, at + STALL), "achada a peça, a conta recomeça");
        assert!(!tour.stalled(Some("new"), at + STALL * 2));
    }

    #[test]
    fn tips_rest_after_a_got_it() {
        let mut tour = Tour::new(Seen::default());
        tour.offer_tip(tip("fila"));
        let at = Duration::from_secs(10);
        tour.rest_tips(at);
        assert_eq!(tour.next_surface(&Gate { now: at + TIP_GAP / 2, ..FREE }), None, "logo depois de um Entendi a próxima espera");
        assert_eq!(tour.next_surface(&Gate { now: at + TIP_GAP, ..FREE }).unwrap().id, "fila");
    }
}
