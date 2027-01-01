//! O que o quadro do Assistente decide sem desenhar: a ordem das peças, as sessões que nenhuma pendência já mostra, a fila de
//! gravação da aparência e a mistura das cores.
use hangar_assistant_look::{Colors, Look, Patch, Piece, Side};
use serde_json::{Value, json};
use std::collections::HashSet;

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

/// As sessões esperando que nenhuma pendência à vista já cita: a linha da pendência traz a resposta pronta, e a mesma sessão
/// não aparece duas vezes. `home` é a máquina e o nome.
pub(super) fn sessions_left<T>(waiting: Vec<T>, home: impl Fn(&T) -> (String, String), cited: &HashSet<(String, String)>) -> Vec<T> {
    waiting.into_iter().filter(|session| !cited.contains(&home(session))).collect()
}

/// Mudança nenhuma, para quem diz só o campo que trocou. O `rev` é posto no envio.
pub(super) fn no_change() -> Patch {
    Patch { rev: String::new(), character: None, accent: None, surface: None, background: None, personality: None, pieces: None }
}

/// As duas mudanças numa só; no mesmo campo vale a de depois.
fn join(first: Patch, later: Patch) -> Patch {
    Patch {
        rev: String::new(),
        character: later.character.or(first.character),
        accent: later.accent.or(first.accent),
        surface: later.surface.or(first.surface),
        background: later.background.or(first.background),
        personality: later.personality.or(first.personality),
        pieces: later.pieces.or(first.pieces),
    }
}

fn body(patch: &Patch, rev: &str) -> Value {
    let mut body = json!({ "rev": rev });
    let fields = [
        ("character", patch.character.as_ref().map(|v| json!(v))),
        ("accent", patch.accent.as_ref().map(|v| json!(v))),
        ("surface", patch.surface.map(|v| json!(v))),
        ("background", patch.background.as_ref().map(|v| json!(v))),
        ("personality", patch.personality.map(|v| json!(v))),
        ("pieces", patch.pieces.as_ref().map(|v| json!(v))),
    ];
    for (name, value) in fields {
        if let Some(value) = value { body[name] = value; }
    }
    body
}

/// As mudanças que ainda não estão no servidor. Uma gravação por vez: o que se toca no meio dela se junta e vai na seguinte,
/// então a última escolha nunca se perde nem chega antes de outra mais velha.
#[derive(Default)]
pub(super) struct Queue {
    sending: Option<Patch>,
    waiting: Option<Patch>,
    /// A mudança em curso já foi recusada uma vez porque outro aparelho gravou antes.
    again: bool,
}

impl Queue {
    pub(super) fn push(&mut self, patch: Patch) {
        self.waiting = Some(match self.waiting.take() { Some(first) => join(first, patch), None => patch });
    }

    pub(super) fn sending(&self) -> bool { self.sending.is_some() }

    /// O corpo da próxima gravação; nenhum com uma em curso ou sem mudança.
    pub(super) fn next(&mut self, rev: &str) -> Option<Value> {
        if self.sending.is_some() { return None; }
        let patch = self.waiting.take()?;
        let body = body(&patch, rev);
        self.sending = Some(patch);
        Some(body)
    }

    pub(super) fn saved(&mut self) { (self.sending, self.again) = (None, false); }

    /// A gravação não entrou: a mudança volta para a frente do que se tocou depois e espera ser mandada de novo.
    pub(super) fn refused(&mut self) {
        let Some(first) = self.sending.take() else { return };
        self.waiting = Some(match self.waiting.take() { Some(later) => join(first, later), None => first });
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
        for patch in [&self.sending, &self.waiting].into_iter().flatten() { look.apply(patch.clone()); }
    }
}

/// De `from` a `to`, canal por canal.
pub(crate) fn mix_colors(from: Colors, to: Colors, t: f32) -> Colors {
    let mix = |a: u32, b: u32| [16, 8, 0].into_iter().fold(0, |out, shift| {
        let (a, b) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        out | (((a + (b - a) * t).round() as u32) << shift)
    });
    Colors { background: mix(from.background, to.background), border: mix(from.border, to.border), text: mix(from.text, to.text),
        muted: mix(from.muted, to.muted), button: mix(from.button, to.button), button_text: mix(from.button_text, to.button_text) }
}

#[cfg(test)]
mod tests {
    use super::{Place, Queue, Step, column, mix_colors, no_change, place_of, place_piece, sessions_left, step_place};
    use hangar_assistant_look::{Accent, Colors, Look, Patch, Piece, Side, Tone};
    use serde_json::json;
    use std::collections::HashSet;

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
            assert_eq!(ids(&place_piece(&sample(), id, place), Some(Side::Right)), ids(&sample(), Some(Side::Right)));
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

    #[test]
    fn a_session_named_by_a_pending_shows_once() {
        let home = |name: &&str| ("casa".to_owned(), (*name).to_owned());
        let cited = HashSet::from([("casa".to_owned(), "portal-web".to_owned()), ("notebook".to_owned(), "loja-app".to_owned())]);
        assert_eq!(sessions_left(vec!["portal-web", "loja-app"], home, &cited), ["loja-app"], "a de mesmo nome em outra máquina é outra sessão");
    }

    fn accent(hex: &str) -> Patch { Patch { accent: Accent::parse(hex), ..no_change() } }

    #[test]
    fn a_burst_of_taps_is_saved_in_order_and_keeps_the_last() {
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"));
        assert_eq!(queue.next("r1"), Some(json!({ "rev": "r1", "accent": "#ff7a59" })));
        queue.push(accent("#2ec4b6"));
        queue.push(accent("#f0b429"));
        queue.push(Patch { pieces: Some(pieces(&[("reply", false, Side::Right)])), ..no_change() });
        assert_eq!(queue.next("r1"), None, "uma gravação por vez");
        let mut look = Look::default();
        queue.over(&mut look);
        assert_eq!(look.accent.as_str(), "#f0b429", "a tela mostra a última antes de gravar");
        queue.saved();
        let body = queue.next("r2").expect("o que se tocou no meio");
        assert_eq!((&body["rev"], &body["accent"], &body["pieces"][0]["on"]), (&json!("r2"), &json!("#f0b429"), &json!(false)));
        queue.saved();
        assert_eq!(queue.next("r3"), None);
    }

    #[test]
    fn another_device_first_means_one_more_try_and_then_the_error() {
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"));
        assert!(queue.next("r1").is_some());
        queue.push(Patch { background: Some(None), ..no_change() });
        assert!(queue.overtaken());
        assert_eq!(queue.next("r2"), Some(json!({ "rev": "r2", "accent": "#ff7a59", "background": null })), "a mudança volta junto da que veio depois");
        assert!(!queue.overtaken(), "na segunda a tela diz o erro");
        assert!(queue.next("r3").is_some(), "e Tentar de novo ainda tem o que mandar");
    }

    #[test]
    fn a_refused_change_does_not_undo_a_newer_one() {
        let mut queue = Queue::default();
        queue.push(accent("#ff7a59"));
        assert!(queue.next("r1").is_some());
        queue.push(accent("#2ec4b6"));
        queue.refused();
        assert!(!queue.sending());
        assert_eq!(queue.next("r1").map(|body| body["accent"].clone()), Some(json!("#2ec4b6")));
    }

    #[test]
    fn the_color_change_starts_and_ends_on_the_exact_colors() {
        let of = |hex: &str, tone| Colors::of(&Accent::parse(hex).expect("cor válida"), tone);
        let (from, to) = (of("#7c87e8", Tone::Dark), of("#2ec4b6", Tone::Light));
        assert_eq!(mix_colors(from, to, 0.), from);
        assert_eq!(mix_colors(from, to, 1.), to);
    }
}
