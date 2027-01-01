//! O que o quadro do Assistente decide sem desenhar: a ordem das peças, a pergunta que uma pendência já mostra, a fila de
//! gravação da aparência e a mistura das cores.
use crate::{api::dto::SessionInfo, theme};
use hangar_api::assistant::PendingAsk;
use hangar_assistant_look::{Accent, Character, Colors, Look, Patch, Piece, Side, View};

/// As peças que esta tela sabe desenhar; a desconhecida continua no arquivo e não aparece.
pub(super) const KNOWN: [&str; 3] = ["needs_you", "to_open", "reply"];

fn shown(piece: &Piece) -> bool { piece.on && KNOWN.contains(&piece.id.as_str()) }

/// As peças à vista de um lado; sem `side`, a coluna única, em que o lado não conta.
pub(super) fn column(pieces: &[Piece], side: Option<Side>) -> impl Iterator<Item = &Piece> {
    pieces.iter().filter(move |piece| shown(piece) && side.is_none_or(|side| piece.side == side))
}

/// Onde a peça fica: o lado (nenhum na coluna única) e quantas das outras à vista vêm antes dela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place { pub side: Option<Side>, pub index: usize }

/// A lista com a peça em `place`. As escondidas e as desconhecidas continuam entre as mesmas vizinhas.
pub(super) fn place_piece(pieces: &[Piece], id: &str, place: Place) -> Vec<Piece> {
    let mut list = pieces.to_vec();
    let Some(at) = list.iter().position(|piece| piece.id == id) else { return list };
    let mut piece = list.remove(at);
    if let Some(side) = place.side { piece.side = side; }
    let spots: Vec<usize> = (0..list.len()).filter(|&i| shown(&list[i]) && place.side.is_none_or(|side| list[i].side == side)).collect();
    let to = spots.get(place.index).copied().unwrap_or_else(|| spots.last().map_or(at, |last| last + 1));
    list.insert(to, piece);
    list
}

/// Um passo do menu "Mover".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step { Up, Down, Across }

/// O lugar de agora da peça à vista.
pub(super) fn place_of(pieces: &[Piece], id: &str, single: bool) -> Option<Place> {
    let side = (!single).then_some(pieces.iter().find(|piece| piece.id == id)?.side);
    Some(Place { side, index: column(pieces, side).position(|piece| piece.id == id)? })
}

/// O lugar depois do passo; `None` quando não há para onde ir.
pub(super) fn step_place(pieces: &[Piece], id: &str, step: Step, single: bool) -> Option<Place> {
    let Place { side, index } = place_of(pieces, id, single)?;
    match step {
        Step::Up => index.checked_sub(1).map(|index| Place { side, index }),
        Step::Down => (index + 1 < column(pieces, side).count()).then_some(Place { side, index: index + 1 }),
        Step::Across => {
            let side = Some(match side? { Side::Left => Side::Right, Side::Right => Side::Left });
            Some(Place { side, index: index.min(column(pieces, side).count()) })
        }
    }
}

/// A pendência traz a pergunta em que a sessão está parada agora: `PendingAsk::reply` é a hora da última resposta dela. Num menu ou
/// formulário a resposta pronta não vale, e a sessão aparece por ela mesma.
pub(super) fn asks_now(ask: &PendingAsk, session: &SessionInfo) -> bool {
    session.state != "awaiting_input" && session.pending_questions == 0 && session.ask_form.is_none()
        && session.last_reply_at.is_some_and(|at| format!("{at:.3}") == ask.reply)
}

/// O que a pessoa pediu num toque. Vale sobre a aparência lida por último, que outro aparelho pode ter mudado.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Change { Character(Character), Accent(Accent), Show { id: String, on: bool }, Move { id: String, place: Place }, Default }

impl Change {
    /// Com a de agora, a anterior não faz diferença.
    fn replaces(&self, old: &Self) -> bool {
        matches!((self, old), (Self::Default, _) | (Self::Character(_), Self::Character(_)) | (Self::Accent(_), Self::Accent(_)))
    }

    fn apply(&self, look: &mut Look) {
        match self {
            Self::Character(character) => look.character = character.clone(),
            Self::Accent(accent) => look.accent = accent.clone(),
            Self::Show { id, on } => if let Some(piece) = look.pieces.iter_mut().find(|piece| piece.id == *id) { piece.on = *on; },
            Self::Move { id, place } => look.pieces = place_piece(&look.pieces, id, *place),
            // A personalidade não é da tela.
            Self::Default => {
                let Look { character, accent, surface, background, pieces, .. } = Look::default();
                look.apply(Patch { character: Some(character), accent: Some(accent), surface: Some(surface), background: Some(background), pieces: Some(pieces), ..Patch::default() });
            }
        }
    }
}

/// Os campos que `changes` muda em `view`; `None` quando ela já está assim.
fn patch(changes: &[Change], view: &View) -> Option<Patch> {
    let (mut look, before) = (view.look.clone(), &view.look);
    for change in changes { change.apply(&mut look); }
    if look == *before { return None; }
    Some(Patch {
        rev: view.rev.clone(),
        character: (look.character != before.character).then_some(look.character),
        accent: (look.accent != before.accent).then_some(look.accent),
        surface: (look.surface != before.surface).then_some(look.surface),
        background: (look.background != before.background).then_some(look.background),
        personality: None,
        pieces: (look.pieces != before.pieces).then_some(look.pieces),
    })
}

/// As mudanças que ainda não estão no servidor, na ordem dos toques. Uma gravação por vez: o que se toca no meio dela vai na
/// seguinte, então a última escolha nunca se perde nem chega antes de outra mais velha.
#[derive(Default)]
pub(super) struct Queue {
    sending: Vec<Change>,
    waiting: Vec<Change>,
    /// A mudança em curso já foi recusada uma vez porque outro aparelho gravou antes.
    again: bool,
}

impl Queue {
    pub(super) fn push(&mut self, change: Change) {
        self.waiting.retain(|old| !change.replaces(old));
        self.waiting.push(change);
    }

    pub(super) fn sending(&self) -> bool { !self.sending.is_empty() }

    /// A próxima gravação, sobre a aparência lida agora; nenhuma com uma em curso ou sem nada a mudar.
    pub(super) fn next(&mut self, view: &View) -> Option<Patch> {
        if self.sending() { return None; }
        let changes = std::mem::take(&mut self.waiting);
        let Some(patch) = patch(&changes, view) else { self.again = false; return None };
        self.sending = changes;
        Some(patch)
    }

    pub(super) fn saved(&mut self) { (self.sending, self.again) = (Vec::new(), false); }

    /// A gravação não entrou: a mudança volta para a frente do que se tocou depois e espera ser mandada de novo.
    pub(super) fn refused(&mut self) {
        let later = std::mem::replace(&mut self.waiting, std::mem::take(&mut self.sending));
        for change in later { self.push(change); }
        self.again = false;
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
        for change in self.sending.iter().chain(&self.waiting) { change.apply(look); }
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
    use super::{Change, Place, Queue, SessionInfo, Step, View, asks_now, column, mix_colors, place_of, place_piece, step_place};
    use hangar_assistant_look::{Accent, Character, Colors, Look, Piece, Side, Tone};
    use serde_json::json;

    fn pieces(list: &[(&str, bool, Side)]) -> Vec<Piece> {
        list.iter().map(|(id, on, side)| serde_json::from_value(json!({ "id": id, "on": on, "side": side })).expect("peça válida")).collect()
    }

    fn ids(pieces: &[Piece], side: Option<Side>) -> Vec<&str> { column(pieces, side).map(|piece| piece.id.as_str()).collect() }

    fn sample() -> Vec<Piece> {
        pieces(&[("needs_you", true, Side::Left), ("agenda", true, Side::Left), ("to_open", true, Side::Right), ("nova", true, Side::Right), ("reply", true, Side::Right)])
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
        View { look, rev: rev.into(), error: None, characters: Vec::new(), images: Vec::new(), undo: None }
    }

    fn accent(hex: &str) -> Change { Change::Accent(Accent::parse(hex).expect("cor válida")) }

    fn body(queue: &mut Queue, view: &View) -> Option<serde_json::Value> { queue.next(view).map(|patch| json!(patch)) }

    #[test]
    fn a_burst_of_taps_is_saved_in_order_and_keeps_the_last() {
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"));
        assert_eq!(body(&mut queue, &view("r1", Look::default())), Some(json!({ "rev": "r1", "accent": "#ff7a59" })));
        queue.push(accent("#2ec4b6"));
        queue.push(accent("#f0b429"));
        queue.push(Change::Show { id: "reply".into(), on: false });
        assert_eq!(body(&mut queue, &view("r1", Look::default())), None, "uma gravação por vez");
        let mut look = Look::default();
        queue.over(&mut look);
        assert_eq!(look.accent.as_str(), "#f0b429", "a tela mostra a última antes de gravar");
        queue.saved();
        let sent = queue.next(&view("r2", Look::default())).expect("o que se tocou no meio");
        assert_eq!((sent.rev.as_str(), sent.accent.as_ref().map(Accent::as_str)), ("r2", Some("#f0b429")));
        assert!(sent.pieces.is_some_and(|pieces| pieces.iter().any(|piece| piece.id == "reply" && !piece.on)));
        queue.saved();
        assert_eq!(body(&mut queue, &view("r3", Look::default())), None);
    }

    #[test]
    fn a_change_lands_on_the_list_another_device_left() {
        let mut queue = Queue::default();
        queue.push(Change::Show { id: "needs_you".into(), on: false });
        queue.push(Change::Move { id: "reply".into(), place: Place { side: Some(Side::Left), index: 0 } });
        assert!(queue.next(&view("r1", Look { pieces: sample(), ..Look::default() })).is_some());
        assert!(queue.overtaken());
        let other = pieces(&[("to_open", false, Side::Left), ("needs_you", true, Side::Right), ("nova", true, Side::Right), ("reply", true, Side::Right)]);
        let sent = queue.next(&view("r2", Look { pieces: other, ..Look::default() })).and_then(|patch| patch.pieces).expect("a lista com os dois pedidos");
        let of = |id: &str| sent.iter().find(|piece| piece.id == id).map(|piece| (piece.on, piece.side));
        assert_eq!((of("needs_you"), of("reply")), (Some((false, Side::Right)), Some((true, Side::Left))), "o que se pediu aqui");
        assert_eq!((of("to_open"), of("nova")), (Some((false, Side::Left)), Some((true, Side::Right))), "o que o outro aparelho deixou");
    }

    #[test]
    fn what_the_other_device_already_did_is_not_sent_again() {
        let mut queue = Queue::default();
        queue.push(accent("#2ec4b6"));
        let done = Look { accent: Accent::parse("#2ec4b6").expect("cor válida"), ..Look::default() };
        assert_eq!(body(&mut queue, &view("r1", done)), None);
        assert!(!queue.sending());
    }

    #[test]
    fn the_default_takes_the_background_out_and_keeps_the_pieces_of_a_newer_hangar() {
        let mut queue = Queue::default();
        queue.push(accent("#2ec4b6"));
        queue.push(Change::Default);
        let image = hangar_assistant_look::ImageName::parse("cidade.png").expect("nome válido");
        let mine = Look { background: Some(image), pieces: sample(), character: Character::parse("owl").expect("pronto"), ..Look::default() };
        let sent = body(&mut queue, &view("r1", mine)).expect("volta ao padrão");
        assert_eq!((&sent["character"], sent.get("background"), sent.get("accent")), (&json!("orb"), Some(&json!(null)), None));
        assert!(sent["pieces"].as_array().is_some_and(|pieces| pieces.iter().any(|piece| piece["id"] == "nova")));
    }

    #[test]
    fn another_device_first_means_one_more_try_and_then_the_error() {
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"));
        assert!(queue.next(&view("r1", Look::default())).is_some());
        queue.push(Change::Character(Character::parse("owl").expect("pronto")));
        assert!(queue.overtaken());
        assert_eq!(body(&mut queue, &view("r2", Look::default())), Some(json!({ "rev": "r2", "character": "owl", "accent": "#ff7a59" })), "a mudança volta junto da que veio depois");
        assert!(!queue.overtaken(), "na segunda a tela diz o erro");
        assert!(queue.next(&view("r3", Look::default())).is_some(), "e Tentar de novo ainda tem o que mandar");
    }

    #[test]
    fn a_refused_change_does_not_undo_a_newer_one() {
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"));
        assert!(queue.next(&view("r1", Look::default())).is_some());
        queue.push(accent("#2ec4b6"));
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
