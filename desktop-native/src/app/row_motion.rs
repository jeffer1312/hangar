//! O que a lista anima além do deslize: a linha nova aparecendo, o "certo" de quem terminou e a troca do texto da segunda
//! linha. O relógio chega de fora, contado desde a abertura da lista.
use super::*;

/// Entre duas trocas animadas do mesmo texto: a atividade muda várias vezes por segundo, e piscar a cada uma cansa.
const TEXT_GAP: Duration = Duration::from_secs(1);

struct Row { working: bool, text: String, done: Option<Duration>, swapped: Option<Duration> }

/// Quanto do "certo" e do texto novo já apareceu, de 0 a 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Step { pub check: f32, pub text: f32 }

impl Step {
    pub(super) const STILL: Self = Self { check: 1., text: 1. };
}

#[derive(Default)]
pub(super) struct RowMotion {
    rows: HashMap<String, Row>,
    /// As linhas da última passada, com o instante das que entraram agora.
    shown: HashMap<String, Option<Duration>>,
    still: bool,
}

/// Quanto de `spec` já passou, com a curva; `1` terminada ou sem começo.
fn eased(spec: motion::Spec, start: Option<Duration>, now: Duration) -> f32 {
    start.map_or(1., |at| spec.ease(spec.raw_after(now.saturating_sub(at))))
}

impl RowMotion {
    /// Abre um desenho da lista com as chaves dela. Na primeira lista ninguém é novo; com `still`, nada deste desenho anima.
    pub(super) fn pass<'a>(&mut self, keys: impl Iterator<Item = &'a str>, now: Duration, still: bool) {
        let first = self.shown.is_empty();
        self.still = still;
        let mut shown = HashMap::new();
        for key in keys {
            let born = match self.shown.get(key) { Some(born) => *born, None => (!first).then_some(now) };
            shown.insert(key.to_owned(), born.filter(|_| !still));
        }
        self.shown = shown;
    }

    /// Quanto a linha nova já apareceu, de 0 a 1; `None` parada.
    pub(super) fn entering(&self, key: &str, now: Duration) -> Option<f32> {
        let born = (*self.shown.get(key)?)?;
        (now < born + motion::ROW_IN.total()).then(|| eased(motion::ROW_IN, Some(born), now))
    }

    /// Um desenho da linha de `key`. A primeira vez que ela aparece não anima.
    pub(super) fn step(&mut self, key: &str, state: &str, text: &str, now: Duration) -> Step {
        let working = state == "working";
        let Some(row) = self.rows.get_mut(key) else {
            self.rows.insert(key.to_owned(), Row { working, text: text.to_owned(), done: None, swapped: None });
            return Step::STILL;
        };
        if row.working && !working { row.done = (state == "idle").then_some(now); }
        if working || self.still { row.done = None; }
        row.working = working;
        if row.text != text {
            row.text = text.to_owned();
            if row.swapped.is_none_or(|at| now >= at + TEXT_GAP) { row.swapped = Some(now); }
        }
        if self.still { row.swapped = None; }
        Step { check: eased(motion::ROW_CHECK, row.done, now), text: eased(motion::ROW_TEXT, row.swapped, now) }
    }

    /// Esquece as sessões que saíram da lista e, com ela fora da tela, quem estava à vista.
    pub(super) fn retain(&mut self, keep: impl Fn(&str) -> bool) { self.rows.retain(|key, _| keep(key)); }
    pub(super) fn clear(&mut self) { if !self.shown.is_empty() { *self = Self::default(); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const T0: Duration = Duration::from_secs(10);

    #[test]
    fn check_draws_only_when_the_work_ends() {
        let mut rows = RowMotion::default();
        assert_eq!(rows.step("a", "idle", "x", T0), Step::STILL, "já estava parada quando apareceu");
        rows.step("a", "working", "x", T0);
        assert_eq!(rows.step("a", "idle", "x", T0).check, 0.);
        assert_eq!(rows.step("a", "idle", "x", T0 + motion::ROW_CHECK.total()).check, 1.);
        rows.step("a", "working", "x", T0);
        assert_eq!(rows.step("a", "awaiting_input", "x", T0).check, 1., "perguntar não é terminar");
    }

    #[test]
    fn text_swaps_at_most_once_a_second() {
        let mut rows = RowMotion::default();
        rows.step("a", "working", "um", T0);
        assert_eq!(rows.step("a", "working", "dois", T0).text, 0.);
        assert_eq!(rows.step("a", "working", "três", T0 + motion::ROW_TEXT.total()).text, 1.);
        assert_eq!(rows.step("a", "working", "quatro", T0 + TEXT_GAP).text, 0.);
    }

    #[test]
    fn a_still_draw_keeps_the_change_without_animating_it_later() {
        let mut rows = RowMotion::default();
        rows.step("a", "working", "um", T0);
        rows.pass(["a"].into_iter(), T0, true);
        assert_eq!(rows.step("a", "idle", "dois", T0), Step::STILL);
        rows.pass(["a"].into_iter(), T0, false);
        assert_eq!(rows.step("a", "idle", "dois", T0), Step::STILL);
    }

    #[test]
    fn only_a_row_that_joins_a_shown_list_fades_in() {
        let mut rows = RowMotion::default();
        rows.pass(["a"].into_iter(), T0, false);
        assert_eq!(rows.entering("a", T0), None, "a primeira lista já chega inteira");
        rows.pass(["b", "a"].into_iter(), T0, false);
        assert_eq!((rows.entering("b", T0), rows.entering("a", T0)), (Some(0.), None));
        assert_eq!(rows.entering("b", T0 + motion::ROW_IN.total()), None);
        rows.pass(["c", "b", "a"].into_iter(), T0, true);
        assert_eq!(rows.entering("c", T0), None, "passada parada");
    }

    #[test]
    fn list_motion_stays_under_three_hundred_ms() {
        for spec in [motion::REORDER, motion::ROW_IN, motion::ROW_TEXT, motion::ROW_CHECK] { assert!(spec.total() < Duration::from_millis(300)); }
    }
}
