//! O que o quadro do Assistente decide sem desenhar: a ordem das peças, a pergunta que uma pendência já mostra, o que ainda espera
//! a pessoa, a fila de gravação da aparência e a mistura das cores.
use super::super::super::questions::question_id;
use super::norm;
use crate::{api::dto::SessionInfo, theme};
use hangar_api::assistant::{AGENDA_API, Pending, PendingAsk};
use hangar_assistant_look::{Accent, Character, Colors, Look, Patch, Personality, Piece, Side, View};
use std::collections::HashSet;

/// A peça dos compromissos de hoje, que só a dona a partir de `AGENDA_API` lê.
pub(super) const AGENDA: &str = "agenda";
/// As peças que esta tela sabe desenhar; a desconhecida continua no arquivo e não aparece.
static KNOWN: [&str; 4] = ["needs_you", "to_open", "reply", AGENDA];
pub(super) type Known = &'static [&'static str];

/// As peças que aparecem com uma dona deste nível de API.
pub(super) fn known_at(level: Option<u32>) -> Known { if level.is_some_and(|level| level >= AGENDA_API) { &KNOWN } else { &KNOWN[..3] } }

fn shown(piece: &Piece, known: Known) -> bool { piece.on && known.contains(&piece.id.as_str()) }

/// As peças à vista de um lado; sem `side`, a coluna única, em que o lado não conta.
pub(super) fn column(pieces: &[Piece], known: Known, side: Option<Side>) -> impl Iterator<Item = &Piece> {
    pieces.iter().filter(move |piece| shown(piece, known) && side.is_none_or(|side| piece.side == side))
}

/// Onde a peça fica: o lado (nenhum na coluna única) e quantas das outras à vista vêm antes dela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place { pub side: Option<Side>, pub index: usize }

/// A lista com a peça em `place`. As escondidas e as desconhecidas continuam entre as mesmas vizinhas.
pub(super) fn place_piece(pieces: &[Piece], known: Known, id: &str, place: Place) -> Vec<Piece> {
    let mut list = pieces.to_vec();
    let Some(at) = list.iter().position(|piece| piece.id == id) else { return list };
    let mut piece = list.remove(at);
    if let Some(side) = place.side { piece.side = side; }
    let spots: Vec<usize> = (0..list.len()).filter(|&i| shown(&list[i], known) && place.side.is_none_or(|side| list[i].side == side)).collect();
    let to = spots.get(place.index).copied().unwrap_or_else(|| spots.last().map_or(at, |last| last + 1));
    list.insert(to, piece);
    list
}

/// Um passo do menu "Mover".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step { Up, Down, Across }

/// O lugar de agora da peça à vista.
pub(super) fn place_of(pieces: &[Piece], known: Known, id: &str, single: bool) -> Option<Place> {
    let side = (!single).then_some(pieces.iter().find(|piece| piece.id == id)?.side);
    Some(Place { side, index: column(pieces, known, side).position(|piece| piece.id == id)? })
}

/// O lugar depois do passo; `None` quando não há para onde ir.
pub(super) fn step_place(pieces: &[Piece], known: Known, id: &str, step: Step, single: bool) -> Option<Place> {
    let Place { side, index } = place_of(pieces, known, id, single)?;
    match step {
        Step::Up => index.checked_sub(1).map(|index| Place { side, index }),
        Step::Down => (index + 1 < column(pieces, known, side).count()).then_some(Place { side, index: index + 1 }),
        Step::Across => {
            let side = Some(match side? { Side::Left => Side::Right, Side::Right => Side::Left });
            Some(Place { side, index: index.min(column(pieces, known, side).count()) })
        }
    }
}

/// A peça mudou de lugar entre uma lista e outra: trocou de lado, ou passou por uma que está ao lado dela nas duas.
fn moved(seen: &[Piece], now: &[Piece], id: &str, single: bool) -> bool {
    let at = |list: &[Piece], id: &str| list.iter().position(|piece| piece.id == id);
    let (Some(before), Some(after)) = (at(seen, id), at(now, id)) else { return true };
    let side = now[after].side;
    seen[before].side != side || seen.iter().enumerate().filter(|(i, _)| *i != before).any(|(i, piece)| at(now, &piece.id)
        .is_some_and(|j| (single || piece.side == side && now[j].side == side) && (i < before) != (j < after)))
}

fn in_menu(session: &SessionInfo) -> bool { session.state == "awaiting_input" || session.pending_questions > 0 || session.ask_form.is_some() }

/// A última resposta da sessão, como o servidor a escreve em `PendingAsk::reply`.
fn reply_of(session: &SessionInfo) -> Option<String> { session.last_reply_at.map(|at| format!("{at:.3}")) }

/// A pendência traz a pergunta em que a sessão está parada agora: `PendingAsk::reply` é a hora da última resposta dela. Num menu ou
/// formulário a resposta pronta não vale, e a sessão aparece por ela mesma.
pub(super) fn asks_now(ask: &PendingAsk, session: &SessionInfo) -> bool {
    !in_menu(session) && reply_of(session).is_some_and(|reply| reply == ask.reply)
}

/// Uma pendência com pergunta que a pessoa respondeu, adiou ou resolveu neste aparelho. A lista de sessões ainda mostra a sessão
/// parada, que não volta ao quadro enquanto a pergunta e a atividade dela forem estas.
#[derive(Clone, Debug)]
pub(in crate::app) struct Decided { pending: String, server: String, session: String, ask: PendingAsk, activity: Option<f64>,
    /// O envio com Desfazer que a decidiu.
    batch: Option<u64> }

impl Decided {
    /// Nenhuma quando a sessão já está noutra pergunta: a decisão não foi sobre ela.
    pub(super) fn new(pending: &str, ask: &PendingAsk, server: &str, session: &SessionInfo) -> Option<Self> {
        asks_now(ask, session).then(|| Self { pending: pending.to_owned(), server: norm(server), session: session.name.clone(), ask: ask.clone(), activity: session.last_activity, batch: None })
    }

    pub(in crate::app) fn in_batch(self, batch: u64) -> Self { Self { batch: Some(batch), ..self } }

    fn hides(&self, server: &str, session: &SessionInfo) -> bool {
        self.session == session.name && self.server == norm(server) && self.activity == session.last_activity && asks_now(&self.ask, session)
    }
}

#[derive(Default)]
pub(in crate::app) struct Decisions(Vec<Decided>);

impl Decisions {
    pub(in crate::app) fn add(&mut self, decided: Decided) {
        self.0.retain(|old| (&old.server, &old.session) != (&decided.server, &decided.session));
        self.0.push(decided);
    }

    /// O cartão que a decidiu voltou a aberto.
    pub(in crate::app) fn cancel(&mut self, pending: &str) { self.0.retain(|decided| decided.pending != pending); }

    /// O envio `batch` foi desfeito ou não entrou. A decisão que outra ação tomou depois dele fica.
    pub(in crate::app) fn undo(&mut self, pending: &str, batch: u64) { self.0.retain(|decided| decided.pending != pending || decided.batch != Some(batch)); }

    pub(super) fn hides(&self, server: &str, session: &SessionInfo) -> bool { self.0.iter().any(|decided| decided.hides(server, session)) }
}

/// O que espera a pessoa, um nome por coisa: a pendência ou, havendo pergunta, a sessão com ela, seja quem for que a mostre.
/// `home`: a máquina e o nome da sessão que a pendência cita.
pub(super) fn waiting_keys<'a>(pendings: impl Iterator<Item = &'a Pending>, sessions: &[(String, SessionInfo)], home: impl Fn(&str) -> Option<(String, String)>) -> HashSet<String> {
    let asked = |server: &str, name: &str, question: &str| format!("{}::{name}?{question}", norm(server));
    pendings.map(|pending| match &pending.ask {
        Some(ask) => home(&ask.session).map_or_else(|| format!("{}?{}", pending.id, ask.reply), |(server, name)| asked(&server, &name, &ask.reply)),
        None => pending.id.clone(),
    }).chain(sessions.iter().map(|(server, session)| {
        let question = reply_of(session).filter(|_| !in_menu(session)).unwrap_or_else(|| question_id(session));
        asked(server, &session.name, &question)
    })).collect()
}

/// Quantas sessões esperam a pessoa, cada uma uma vez só: a de um PR aparece pela pendência e por ela mesma. `home`: como em `waiting_keys`.
pub(super) fn asking_sessions<'a>(pendings: impl Iterator<Item = &'a Pending>, sessions: &[(String, SessionInfo)], home: impl Fn(&str) -> Option<(String, String)>) -> usize {
    pendings.filter_map(|pending| pending.ask.as_ref())
        .map(|ask| home(&ask.session).map_or_else(|| (String::new(), ask.session.clone()), |(server, name)| (norm(&server), name)))
        .chain(sessions.iter().map(|(server, session)| (norm(server), session.name.clone()))).collect::<HashSet<_>>().len()
}

/// O que a pessoa pediu num toque. Vale sobre a aparência lida por último, que outro aparelho pode ter mudado. `known`: as peças à
/// vista quando se contou `place`.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Change { Character(Character), Accent(Accent), Personality(Personality), Show { id: String, on: bool }, Move { id: String, place: Place, known: Known }, Default }

impl Change {
    /// Com a de agora, a anterior não faz diferença.
    fn replaces(&self, old: &Self) -> bool {
        matches!((self, old), (Self::Default, _) | (Self::Character(_), Self::Character(_)) | (Self::Accent(_), Self::Accent(_))
            | (Self::Personality(_), Self::Personality(_)))
    }
}

/// Um pedido e a aparência conhecida no toque; nenhuma quando ainda não se conhecia a desta dona.
struct Intent { change: Change, seen: Option<Look> }

impl Intent {
    /// `false`: depois do toque outro aparelho deu outro valor ao mesmo campo, e é o dele que fica. `own`: o que saiu daqui sem
    /// resposta certa e pode ter entrado.
    fn stands(&self, now: &Look, own: &[Look]) -> bool {
        let Some(seen) = &self.seen else { return true };
        let mut known = std::iter::once(seen).chain(own);
        match &self.change {
            Change::Character(to) => now.character == *to || known.any(|look| now.character == look.character),
            Change::Accent(to) => now.accent == *to || known.any(|look| now.accent == look.accent),
            Change::Personality(to) => now.personality == *to || known.any(|look| now.personality == look.personality),
            Change::Show { id, on } => {
                let shown = |look: &Look| look.pieces.iter().find(|piece| piece.id == *id).map(|piece| piece.on);
                shown(now) == Some(*on) || known.any(|look| shown(now) == shown(look))
            }
            Change::Move { id, place, .. } => known.any(|look| !moved(&look.pieces, &now.pieces, id, place.side.is_none())),
            // Cada campo responde por si, em `apply`.
            Change::Default => true,
        }
    }

    /// `now`: a aparência lida, antes de qualquer pedido da fila. `own`: como em `stands`.
    fn apply(&self, now: &Look, own: &[Look], look: &mut Look) {
        match &self.change {
            Change::Character(character) => look.character = character.clone(),
            Change::Accent(accent) => look.accent = accent.clone(),
            Change::Personality(personality) => look.personality = *personality,
            Change::Show { id, on } => if let Some(piece) = look.pieces.iter_mut().find(|piece| piece.id == *id) { piece.on = *on; },
            Change::Move { id, place, known } => look.pieces = place_piece(&look.pieces, *known, id, *place),
            Change::Default => {
                let Look { character, accent, surface, background, personality, pieces, .. } = Look::default();
                let seen = self.seen.as_ref().unwrap_or(now);
                let known = |same: fn(&Look, &Look) -> bool| same(now, seen) || own.iter().any(|look| same(now, look));
                look.apply(Patch {
                    character: known(|a, b| a.character == b.character).then_some(character),
                    accent: known(|a, b| a.accent == b.accent).then_some(accent),
                    surface: known(|a, b| a.surface == b.surface).then_some(surface),
                    background: known(|a, b| a.background == b.background).then_some(background),
                    personality: known(|a, b| a.personality == b.personality).then_some(personality),
                    pieces: known(|a, b| a.pieces == b.pieces).then_some(pieces),
                    ..Patch::default()
                });
            }
        }
    }
}

/// Os campos que `changes` muda em `view`; `None` quando ela já está assim.
fn patch(changes: &[Intent], own: &[Look], view: &View) -> Option<Patch> {
    let (mut look, before) = (view.look.clone(), &view.look);
    for change in changes { change.apply(before, own, &mut look); }
    if look == *before { return None; }
    Some(Patch {
        rev: view.rev.clone(),
        character: (look.character != before.character).then_some(look.character),
        accent: (look.accent != before.accent).then_some(look.accent),
        surface: (look.surface != before.surface).then_some(look.surface),
        background: (look.background != before.background).then_some(look.background),
        personality: (look.personality != before.personality).then_some(look.personality),
        pieces: (look.pieces != before.pieces).then_some(look.pieces),
    })
}

/// As mudanças que ainda não estão no servidor, na ordem dos toques. Uma gravação por vez: o que se toca no meio dela vai na
/// seguinte, então a última escolha nunca se perde nem chega antes de outra mais velha.
#[derive(Default)]
pub(super) struct Queue {
    sending: Vec<Intent>,
    waiting: Vec<Intent>,
    /// Como a aparência fica com a última gravação mandada.
    sent: Option<Look>,
    /// As gravações que ficaram sem resposta certa: o valor delas no servidor é desta fila, e não de outro aparelho.
    unsure: Vec<Look>,
    /// Nenhuma leitura chegou depois da última gravação sem resposta certa: a aparência daqui não diz se ela entrou.
    stale: bool,
    /// A mudança em curso já foi recusada uma vez porque outro aparelho gravou antes.
    again: bool,
}

impl Queue {
    /// `seen`: a aparência lida da dona, sem o que ainda está nesta fila; nenhuma com uma leitura por chegar, que é mais velha que o toque.
    pub(super) fn push(&mut self, change: Change, seen: Option<Look>) { self.enqueue(Intent { change, seen }); }

    fn enqueue(&mut self, intent: Intent) {
        self.waiting.retain(|old| !intent.change.replaces(&old.change));
        self.waiting.push(intent);
    }

    /// Chegou uma aparência: sai da fila o que outro aparelho já decidiu de outro jeito e o que ela já traz. `true`: saiu tudo o que
    /// esperava.
    pub(super) fn settle(&mut self, view: &View) -> bool {
        self.stale = false;
        if self.waiting.is_empty() { return false; }
        self.waiting.retain(|intent| intent.stands(&view.look, &self.unsure));
        if patch(&self.waiting, &self.unsure, view).is_none() { (self.waiting, self.unsure) = (Vec::new(), Vec::new()); }
        for intent in &mut self.waiting { intent.seen.get_or_insert_with(|| view.look.clone()); }
        self.waiting.is_empty()
    }

    pub(super) fn sending(&self) -> bool { !self.sending.is_empty() }

    pub(super) fn waiting(&self) -> bool { !self.waiting.is_empty() }

    /// Só grava depois de ler de novo.
    pub(super) fn stale(&self) -> bool { self.stale }

    /// A próxima gravação, sobre a aparência lida agora; nenhuma com uma em curso, sem nada a mudar ou antes de reler.
    pub(super) fn next(&mut self, view: &View) -> Option<Patch> {
        if self.sending() || self.stale { return None; }
        self.settle(view);
        let Some(patch) = patch(&self.waiting, &self.unsure, view) else { self.again = false; return None };
        self.sending = std::mem::take(&mut self.waiting);
        self.sent.insert(view.look.clone()).apply(patch.clone());
        Some(patch)
    }

    /// `view`: a resposta da gravação. O que se tocou no meio dela passa a valer sobre o que acabou de entrar daqui.
    pub(super) fn saved(&mut self, view: &View) {
        (self.sending, self.unsure, self.again) = (Vec::new(), Vec::new(), false);
        for intent in &mut self.waiting { intent.seen = Some(view.look.clone()); }
    }

    /// A gravação não entrou: a mudança volta para a frente do que se tocou depois e espera ser mandada de novo.
    pub(super) fn refused(&mut self) {
        let later = std::mem::replace(&mut self.waiting, std::mem::take(&mut self.sending));
        for intent in later { self.enqueue(intent); }
        self.again = false;
    }

    /// A gravação ficou sem resposta certa: pode ter entrado.
    pub(super) fn lost(&mut self) {
        self.unsure.extend(self.sent.take());
        self.stale = true;
        self.refused();
    }

    /// Outro aparelho gravou antes. `true`: reler e tentar de novo, uma vez só.
    pub(super) fn overtaken(&mut self) -> bool {
        let first = !self.again;
        self.refused();
        self.again = first;
        first
    }

    pub(super) fn clear(&mut self) { *self = Self::default(); }

    /// A aparência lida com o que ainda não foi gravado por cima: é o que a tela mostra.
    pub(super) fn over(&self, look: &mut Look) {
        let now = look.clone();
        for intent in self.sending.iter().chain(&self.waiting) { intent.apply(&now, &self.unsure, look); }
    }
}

/// De `from` a `to`, cor por cor.
pub(crate) fn mix_colors(from: Colors, to: Colors, t: f32) -> Colors {
    let mix = |a, b| theme::mix(a, b, t);
    Colors { background: mix(from.background, to.background), border: mix(from.border, to.border), text: mix(from.text, to.text), muted: mix(from.muted, to.muted),
        button: mix(from.button, to.button), button_text: mix(from.button_text, to.button_text), warning: mix(from.warning, to.warning) }
}

#[cfg(test)]
mod tests {
    use super::{AGENDA_API, Change, Decided, Decisions, Known, PendingAsk, Place, Queue, SessionInfo, Step, View, asks_now, column, known_at, mix_colors};
    use hangar_assistant_look::{Accent, Character, Colors, Look, Personality, Piece, Side, Tone};
    use serde_json::json;

    fn pieces(list: &[(&str, bool, Side)]) -> Vec<Piece> {
        list.iter().map(|(id, on, side)| serde_json::from_value(json!({ "id": id, "on": on, "side": side })).expect("peça válida")).collect()
    }

    fn ids_at(pieces: &[Piece], known: Known, side: Option<Side>) -> Vec<&str> { column(pieces, known, side).map(|piece| piece.id.as_str()).collect() }

    // Sem outra menção, a dona é a de antes da Agenda.
    fn ids(pieces: &[Piece], side: Option<Side>) -> Vec<&str> { ids_at(pieces, known_at(None), side) }

    fn place_piece(pieces: &[Piece], id: &str, place: Place) -> Vec<Piece> { super::place_piece(pieces, known_at(None), id, place) }

    fn place_of(pieces: &[Piece], id: &str, single: bool) -> Option<Place> { super::place_of(pieces, known_at(None), id, single) }

    fn step_place(pieces: &[Piece], id: &str, step: Step, single: bool) -> Option<Place> { super::step_place(pieces, known_at(None), id, step, single) }

    fn sample() -> Vec<Piece> {
        pieces(&[("needs_you", true, Side::Left), ("agenda", true, Side::Left), ("to_open", true, Side::Right), ("nova", true, Side::Right), ("reply", true, Side::Right)])
    }

    #[test]
    fn the_agenda_takes_a_place_only_where_the_machine_reads_it() {
        let (before, now) = (known_at(Some(AGENDA_API - 1)), known_at(Some(AGENDA_API)));
        assert_eq!(ids_at(&sample(), before, Some(Side::Left)), ["needs_you"]);
        assert_eq!(ids_at(&sample(), now, Some(Side::Left)), ["needs_you", "agenda"]);
        assert_eq!(super::step_place(&sample(), before, "needs_you", Step::Down, false), None, "não há vizinha à vista");
        let down = super::step_place(&sample(), now, "needs_you", Step::Down, false).expect("a Agenda vem depois");
        let mut queue = Queue::default();
        queue.push(Change::Move { id: "needs_you".into(), place: down, known: now }, None);
        let mut look = Look { pieces: sample(), ..Look::default() };
        queue.over(&mut look);
        assert_eq!(ids_at(&look.pieces, now, Some(Side::Left)), ["agenda", "needs_you"]);
    }

    #[test]
    fn a_dropped_piece_lands_where_it_was_shown() {
        let crossed = place_piece(&sample(), "reply", Place { side: Some(Side::Left), index: 0 });
        assert_eq!(ids(&crossed, Some(Side::Left)), ["reply", "needs_you"]);
        assert_eq!(ids(&crossed, Some(Side::Right)), ["to_open"]);
        let end = place_piece(&sample(), "needs_you", Place { side: Some(Side::Right), index: 2 });
        assert_eq!(ids(&end, Some(Side::Right)), ["to_open", "reply", "needs_you"]);
        let alone = place_piece(&crossed, "to_open", Place { side: Some(Side::Left), index: 1 });
        assert_eq!(ids(&alone, Some(Side::Left)), ["reply", "to_open", "needs_you"]);
        let empty = place_piece(&alone, "reply", Place { side: Some(Side::Right), index: 0 });
        assert_eq!(ids(&empty, Some(Side::Right)), ["reply"], "coluna vazia recebe a peça");
    }

    #[test]
    fn moving_a_piece_loses_none_of_the_others() {
        let moved = place_piece(&sample(), "to_open", Place { side: Some(Side::Right), index: 1 });
        assert_eq!(moved.len(), 5);
        assert_eq!(moved.iter().find(|piece| piece.id == "agenda").map(|piece| piece.side), Some(Side::Left));
        assert!(moved.iter().any(|piece| piece.id == "nova"), "a que esta tela não conhece continua no arquivo");
        assert_eq!(place_piece(&sample(), "sumida", Place { side: None, index: 0 }), sample());
    }

    #[test]
    fn the_same_place_changes_nothing() {
        for id in ["needs_you", "to_open", "reply"] {
            let place = place_of(&sample(), id, false).expect("à vista");
            let same = place_piece(&sample(), id, place);
            for side in [Side::Left, Side::Right] { assert_eq!(ids(&same, Some(side)), ids(&sample(), Some(side)), "{id}"); }
        }
    }

    #[test]
    fn the_move_menu_only_offers_steps_that_exist() {
        let list = sample();
        assert_eq!(step_place(&list, "to_open", Step::Up, false), None);
        assert_eq!(step_place(&list, "to_open", Step::Down, false), Some(Place { side: Some(Side::Right), index: 1 }));
        assert_eq!(step_place(&list, "reply", Step::Down, false), None);
        assert_eq!(step_place(&list, "reply", Step::Across, false), Some(Place { side: Some(Side::Left), index: 1 }));
        let hidden = pieces(&[("needs_you", false, Side::Left), ("reply", true, Side::Left)]);
        assert_eq!(step_place(&hidden, "reply", Step::Up, false), None, "a desligada não conta como vizinha");
        assert_eq!(step_place(&hidden, "needs_you", Step::Down, false), None);
    }

    #[test]
    fn in_one_column_the_list_order_is_the_screen_order() {
        let list = sample();
        assert_eq!(ids(&list, None), ["needs_you", "to_open", "reply"]);
        assert_eq!(step_place(&list, "to_open", Step::Across, true), None);
        let up = place_piece(&list, "to_open", step_place(&list, "to_open", Step::Up, true).expect("há uma antes"));
        assert_eq!(ids(&up, None), ["to_open", "needs_you", "reply"]);
        assert_eq!(up.iter().find(|piece| piece.id == "to_open").map(|piece| piece.side), Some(Side::Right), "o lado do computador largo fica");
    }

    fn session(fields: serde_json::Value) -> SessionInfo {
        let mut body = json!({ "name": "portal-web", "state": "idle", "last_reply_at": 1_766_000_000.25 });
        body.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        serde_json::from_value(body).expect("sessão válida")
    }

    #[test]
    fn a_pending_stands_for_a_session_only_with_its_question_of_now() {
        let ask = serde_json::from_value(json!({ "session": "portal-web", "question": "Aprova?", "answers": ["Aprovo"], "reply": "1766000000.250" })).expect("pergunta válida");
        assert!(asks_now(&ask, &session(json!({}))));
        assert!(!asks_now(&ask, &session(json!({ "last_reply_at": 1_766_000_060.0 }))), "a sessão já respondeu outra coisa");
        assert!(!asks_now(&ask, &session(json!({ "state": "awaiting_input" }))), "parada num menu, a resposta pronta não vale");
        assert!(!asks_now(&ask, &session(json!({ "pending_questions": 1 }))));
    }

    fn view(rev: &str, look: Look) -> View {
        View { look, rev: rev.into(), error: None, characters: Vec::new(), images: Vec::new(), own_characters: Vec::new(), undo: None }
    }

    fn accent(hex: &str) -> Change { Change::Accent(Accent::parse(hex).expect("cor válida")) }

    fn body(queue: &mut Queue, view: &View) -> Option<serde_json::Value> { queue.next(view).map(|patch| json!(patch)) }

    #[test]
    fn a_burst_of_taps_is_saved_in_order_and_keeps_the_last() {
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"), None);
        assert_eq!(body(&mut queue, &view("r1", Look::default())), Some(json!({ "rev": "r1", "accent": "#ff7a59" })));
        queue.push(accent("#2ec4b6"), None);
        queue.push(accent("#f0b429"), None);
        queue.push(Change::Show { id: "reply".into(), on: false }, None);
        assert_eq!(body(&mut queue, &view("r1", Look::default())), None, "uma gravação por vez");
        let mut look = Look::default();
        queue.over(&mut look);
        assert_eq!(look.accent.as_str(), "#f0b429", "a tela mostra a última antes de gravar");
        queue.saved(&view("r2", Look::default()));
        let sent = queue.next(&view("r2", Look::default())).expect("o que se tocou no meio");
        assert_eq!((sent.rev.as_str(), sent.accent.as_ref().map(Accent::as_str)), ("r2", Some("#f0b429")));
        assert!(sent.pieces.is_some_and(|pieces| pieces.iter().any(|piece| piece.id == "reply" && !piece.on)));
        queue.saved(&view("r2", Look::default()));
        assert_eq!(body(&mut queue, &view("r3", Look::default())), None);
    }

    #[test]
    fn a_change_lands_on_the_list_another_device_left() {
        let mut queue = Queue::default();
        queue.push(Change::Show { id: "needs_you".into(), on: false }, None);
        queue.push(Change::Move { id: "reply".into(), place: Place { side: Some(Side::Left), index: 0 }, known: known_at(None) }, None);
        assert!(queue.next(&view("r1", Look { pieces: sample(), ..Look::default() })).is_some());
        assert!(queue.overtaken());
        let other = pieces(&[("to_open", false, Side::Left), ("needs_you", true, Side::Right), ("nova", true, Side::Right), ("reply", true, Side::Right)]);
        let sent = queue.next(&view("r2", Look { pieces: other, ..Look::default() })).and_then(|patch| patch.pieces).expect("a lista com os dois pedidos");
        let of = |id: &str| sent.iter().find(|piece| piece.id == id).map(|piece| (piece.on, piece.side));
        assert_eq!((of("needs_you"), of("reply")), (Some((false, Side::Right)), Some((true, Side::Left))), "o que se pediu aqui");
        assert_eq!((of("to_open"), of("nova")), (Some((false, Side::Left)), Some((true, Side::Right))), "o que o outro aparelho deixou");
    }

    #[test]
    fn the_choice_of_another_device_after_a_failure_is_kept() {
        let look = |hex: &str, character: &str| Look { accent: Accent::parse(hex).expect("cor válida"), character: Character::parse(character).expect("pronto"), pieces: sample(), ..Look::default() };
        let seen = look("#7c87e8", "orb");
        let failed = || {
            let mut queue = Queue::default();
            queue.push(accent("#ff7a59"), Some(seen.clone()));
            assert!(queue.next(&view("r1", seen.clone())).is_some());
            queue.refused();
            queue
        };
        let mut queue = failed();
        assert!(queue.settle(&view("r2", look("#2ec4b6", "orb"))), "a fila esvaziou, e o aviso sai com ela");
        let mut shown = look("#2ec4b6", "orb");
        queue.over(&mut shown);
        assert_eq!(shown.accent.as_str(), "#2ec4b6", "a tela mostra o que veio");

        let mut queue = failed();
        assert!(!queue.settle(&view("r2", look("#7c87e8", "owl"))), "outro campo mudou: a cor pedida continua de pé");
        assert_eq!(body(&mut queue, &view("r2", look("#7c87e8", "owl"))), Some(json!({ "rev": "r2", "accent": "#ff7a59" })));

        let mut queue = failed();
        assert!(queue.settle(&view("r2", look("#ff7a59", "orb"))), "a gravação sem resposta tinha entrado");
    }

    #[test]
    fn a_choice_after_a_save_without_answer_wins_over_that_save() {
        let (seen, orange) = (Look::default(), Look { accent: Accent::parse("#ff7a59").expect("cor válida"), ..Look::default() });
        let lost = || {
            let mut queue = Queue::default();
            queue.push(accent("#ff7a59"), Some(seen.clone()));
            assert!(queue.next(&view("r1", seen.clone())).is_some());
            queue.lost();
            queue
        };
        for (hex, why) in [("#2ec4b6", "outra cor"), ("#7c87e8", "de volta à de antes")] {
            let mut queue = lost();
            queue.push(accent(hex), Some(seen.clone()));
            assert_eq!(body(&mut queue, &view("r1", seen.clone())), None, "{why}: sem reler não se sabe se a laranja entrou");
            assert!(!queue.settle(&view("r2", orange.clone())), "{why}");
            assert_eq!(body(&mut queue, &view("r2", orange.clone())), Some(json!({ "rev": "r2", "accent": hex })), "{why}");
        }
        let mut queue = lost();
        queue.push(accent("#7c87e8"), Some(seen.clone()));
        assert!(queue.settle(&view("r1", seen.clone())), "a laranja não tinha entrado: nada a gravar");

        let mut queue = lost();
        queue.push(Change::Default, Some(seen.clone()));
        assert!(!queue.settle(&view("r2", orange.clone())));
        assert_eq!(body(&mut queue, &view("r2", orange)), Some(json!({ "rev": "r2", "accent": "#7c87e8" })), "o padrão também desfaz a laranja");

        let mut queue = lost();
        queue.push(accent("#2ec4b6"), Some(seen.clone()));
        let other = Look { accent: Accent::parse("#f0b429").expect("cor válida"), ..seen.clone() };
        assert!(queue.settle(&view("r2", other)), "a cor que não saiu daqui é de outro aparelho");
    }

    #[test]
    fn a_piece_switched_back_after_a_save_without_answer_stays_switched() {
        let seen = Look { pieces: sample(), ..Look::default() };
        let mut queue = Queue::default();
        queue.push(Change::Show { id: "reply".into(), on: false }, Some(seen.clone()));
        let sent = queue.next(&view("r1", seen.clone())).expect("a peça desligada");
        queue.lost();
        queue.push(Change::Show { id: "reply".into(), on: true }, Some(seen.clone()));
        let mut now = seen;
        now.apply(sent);
        assert!(!queue.settle(&view("r2", now.clone())));
        let again = queue.next(&view("r2", now)).and_then(|patch| patch.pieces).expect("a peça ligada de novo");
        assert!(again.iter().any(|piece| piece.id == "reply" && piece.on));
    }

    #[test]
    fn a_choice_made_before_the_look_was_read_starts_from_that_reading() {
        let look = |hex: &str| Look { accent: Accent::parse(hex).expect("cor válida"), ..Look::default() };
        let mut queue = Queue::default();
        queue.push(accent("#2ec4b6"), None);
        assert!(!queue.settle(&view("r2", look("#ff7a59"))), "a troca de ontem no celular não vence o toque de agora");
        assert!(queue.next(&view("r2", look("#ff7a59"))).is_some());
        queue.refused();
        assert!(queue.settle(&view("r3", look("#f0b429"))), "a de depois do toque vence");
    }

    #[test]
    fn a_choice_made_while_another_was_being_saved_is_not_mistaken_for_an_old_one() {
        let seen = Look::default();
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"), Some(seen.clone()));
        assert!(queue.next(&view("r1", seen.clone())).is_some());
        queue.push(accent("#2ec4b6"), Some(seen));
        let saved = view("r2", Look { accent: Accent::parse("#ff7a59").expect("cor válida"), ..Look::default() });
        queue.saved(&saved);
        assert_eq!(body(&mut queue, &saved), Some(json!({ "rev": "r2", "accent": "#2ec4b6" })));
    }

    #[test]
    fn a_piece_the_other_device_moved_or_switched_keeps_what_it_did() {
        let with = |pieces: Vec<Piece>| view("r2", Look { pieces, ..Look::default() });
        let seen = Look { pieces: sample(), ..Look::default() };
        let asked = |change| { let mut queue = Queue::default(); queue.push(change, Some(seen.clone())); queue };
        let up = || Change::Move { id: "reply".into(), place: Place { side: Some(Side::Right), index: 0 }, known: known_at(None) };
        assert!(asked(up()).settle(&with(place_piece(&sample(), "reply", Place { side: Some(Side::Left), index: 0 }))), "ela mudou de lado lá");
        assert!(!asked(up()).settle(&with(place_piece(&sample(), "needs_you", Place { side: Some(Side::Right), index: 0 }))), "só outra peça mudou de lugar");
        let on = Change::Show { id: "reply".into(), on: true };
        let mut off = sample();
        for piece in &mut off { if piece.id == "reply" { piece.on = false; } }
        assert!(asked(on).settle(&with(off)), "ligada aqui e desligada lá: fica desligada");
    }

    #[test]
    fn the_last_personality_is_saved_and_the_one_of_another_device_stays() {
        let of = |personality| Look { personality, ..Look::default() };
        let mut queue = Queue::default();
        queue.push(Change::Personality(Personality::Cheerful), Some(Look::default()));
        queue.push(Change::Personality(Personality::Calm), Some(Look::default()));
        assert_eq!(body(&mut queue, &view("r1", Look::default())), Some(json!({ "rev": "r1", "personality": "calm" })));
        queue.refused();
        assert!(queue.settle(&view("r2", of(Personality::Own))), "escolhida depois em outro aparelho");
    }

    #[test]
    fn the_default_also_brings_the_direct_personality_back() {
        let mut queue = Queue::default();
        let mine = Look { personality: Personality::Own, ..Look::default() };
        queue.push(Change::Default, Some(mine.clone()));
        assert_eq!(body(&mut queue, &view("r1", mine)), Some(json!({ "rev": "r1", "personality": "direct" })));
    }

    #[test]
    fn the_default_leaves_what_the_other_device_chose_meanwhile() {
        let mine = Look { accent: Accent::parse("#ff7a59").expect("cor válida"), character: Character::parse("owl").expect("pronto"), ..Look::default() };
        let mut queue = Queue::default();
        queue.push(Change::Default, Some(mine.clone()));
        let other = Look { accent: Accent::parse("#2ec4b6").expect("cor válida"), ..mine };
        assert_eq!(body(&mut queue, &view("r2", other)), Some(json!({ "rev": "r2", "character": "orb" })));
    }

    fn ask(reply: &str) -> PendingAsk {
        serde_json::from_value(json!({ "session": "portal-web", "question": "Aprova?", "answers": ["Aprovo"], "reply": reply })).expect("pergunta válida")
    }

    #[test]
    fn a_session_just_decided_here_stays_out_until_something_changes_in_it() {
        let stopped = session(json!({ "last_activity": 10.0 }));
        let mut decisions = Decisions::default();
        let add = |decisions: &mut Decisions| decisions.add(Decided::new("p1", &ask("1766000000.250"), "http://casa:8765", &stopped).expect("é a pergunta de agora"));
        add(&mut decisions);
        assert!(decisions.hides("http://casa:8765", &stopped));
        assert!(!decisions.hides("http://vps:8765", &stopped), "a de mesmo nome noutra máquina é outra");
        assert!(!decisions.hides("http://casa:8765", &session(json!({ "last_activity": 11.0 }))), "ela andou");
        assert!(!decisions.hides("http://casa:8765", &session(json!({ "last_activity": 10.0, "last_reply_at": 1_766_000_060.0 }))), "pergunta nova");
        assert!(!decisions.hides("http://casa:8765", &session(json!({ "last_activity": 10.0, "state": "awaiting_input" }))), "abriu um menu");
        decisions.cancel("p1");
        assert!(!decisions.hides("http://casa:8765", &stopped), "Desfazer ou falha");
        assert!(Decided::new("p1", &ask("1765000000.000"), "http://casa:8765", &stopped).is_none(), "a decisão era sobre uma pergunta que já passou");
    }

    #[test]
    fn undoing_a_send_keeps_what_was_decided_after_it() {
        let stopped = session(json!({ "last_activity": 10.0 }));
        let decided = || Decided::new("p1", &ask("1766000000.250"), "http://casa:8765", &stopped).expect("é a pergunta de agora");
        let mut decisions = Decisions::default();
        decisions.add(decided().in_batch(7));
        decisions.undo("p1", 8);
        assert!(decisions.hides("http://casa:8765", &stopped), "o desfeito foi outro envio");
        decisions.undo("p1", 7);
        assert!(!decisions.hides("http://casa:8765", &stopped));
        decisions.add(decided().in_batch(7));
        decisions.add(decided());
        decisions.undo("p1", 7);
        assert!(decisions.hides("http://casa:8765", &stopped), "\"Já resolvi\" pelo cartão, com o envio ainda no prazo do Desfazer");
    }

    #[test]
    fn what_the_other_device_already_did_is_not_sent_again() {
        let mut queue = Queue::default();
        queue.push(accent("#2ec4b6"), None);
        let done = Look { accent: Accent::parse("#2ec4b6").expect("cor válida"), ..Look::default() };
        assert_eq!(body(&mut queue, &view("r1", done)), None);
        assert!(!queue.sending());
    }

    #[test]
    fn the_default_takes_the_background_out_and_keeps_the_pieces_of_a_newer_hangar() {
        let mut queue = Queue::default();
        queue.push(accent("#2ec4b6"), None);
        queue.push(Change::Default, None);
        let image = hangar_assistant_look::ImageName::parse("cidade.png").expect("nome válido");
        let mine = Look { background: Some(image), pieces: sample(), character: Character::parse("owl").expect("pronto"), ..Look::default() };
        let sent = body(&mut queue, &view("r1", mine)).expect("volta ao padrão");
        assert_eq!((&sent["character"], sent.get("background"), sent.get("accent")), (&json!("orb"), Some(&json!(null)), None));
        assert!(sent["pieces"].as_array().is_some_and(|pieces| pieces.iter().any(|piece| piece["id"] == "nova")));
    }

    #[test]
    fn another_device_first_means_one_more_try_and_then_the_error() {
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"), None);
        assert!(queue.next(&view("r1", Look::default())).is_some());
        queue.push(Change::Character(Character::parse("owl").expect("pronto")), None);
        assert!(queue.overtaken());
        assert_eq!(body(&mut queue, &view("r2", Look::default())), Some(json!({ "rev": "r2", "character": "owl", "accent": "#ff7a59" })), "a mudança volta junto da que veio depois");
        assert!(!queue.overtaken(), "na segunda a tela diz o erro");
        assert!(queue.next(&view("r3", Look::default())).is_some(), "e Tentar de novo ainda tem o que mandar");
    }

    #[test]
    fn a_refused_change_does_not_undo_a_newer_one() {
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"), None);
        assert!(queue.next(&view("r1", Look::default())).is_some());
        queue.push(accent("#2ec4b6"), None);
        queue.refused();
        assert!(!queue.sending());
        assert_eq!(body(&mut queue, &view("r1", Look::default())), Some(json!({ "rev": "r1", "accent": "#2ec4b6" })));
    }

    #[test]
    fn the_color_change_starts_and_ends_on_the_exact_colors() {
        let of = |hex: &str, tone| Colors::of(&Accent::parse(hex).expect("cor válida"), tone);
        let (from, to) = (of("#7c87e8", Tone::Dark), of("#2ec4b6", Tone::Light));
        assert_eq!(mix_colors(from, to, 0.), from);
        assert_eq!(mix_colors(from, to, 1.), to);
    }
}
