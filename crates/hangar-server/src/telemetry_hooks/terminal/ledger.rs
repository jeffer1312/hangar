//! A mesma escrita pode aparecer no arquivo antes ou depois do recibo da fila.

use std::collections::{HashSet, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::sync::LazyLock;

static HASH: LazyLock<RandomState> = LazyLock::new(RandomState::new);

#[derive(Default)]
pub(super) struct Ledger {
    pending: VecDeque<Reservation>,
    seen: HashSet<u64>,
    receipts: Vec<(u64, Option<u64>)>,
    exhausted: bool,
    uncertain: VecDeque<u64>,
}

struct Reservation {
    key: u64,
    offset: u64,
    text: u64,
    abandoned: bool,
}

pub(super) fn fingerprint(text: &str) -> u64 {
    HASH.hash_one(text.trim())
}

impl Ledger {
    // Durante a pausa só a chave da operação em voo liga um despacho ao seu recibo.
    pub(super) fn forget(&mut self) {
        let mut uncertain = std::mem::take(&mut self.uncertain);
        uncertain.extend(self.pending.iter().filter(|p| !p.abandoned).map(|p| p.key));
        *self = Self { uncertain, ..Self::default() };
    }

    pub(super) fn untracked(&mut self, key: u64) {
        self.cancel(key);
        self.uncertain.push_back(key);
    }

    pub(super) fn completed_while_paused(&mut self) {
        self.uncertain.pop_front();
    }

    pub(super) fn reserve(&mut self, key: u64, offset: u64, text: u64) {
        self.cancel(key);
        if self.pending.len() == 1024 { self.exhausted = true; }
        if !self.exhausted { self.pending.push_back(Reservation { key, offset, text, abandoned: false }); }
    }

    // Resposta não tem linha na fila para expirar a reserva.
    pub(super) fn finish_answer(&mut self, key: u64, may_have_written: bool) {
        if may_have_written { self.abandon(key); } else { self.cancel(key); }
    }

    // A prova atrasada ainda vale para a entrega que a fila desistiu de esperar.
    pub(super) fn abandon(&mut self, key: u64) {
        self.uncertain.retain(|&id| id != key);
        if let Some(pending) = self.pending.iter_mut().find(|p| p.key == key) {
            pending.abandoned = true;
        }
    }

    pub(super) fn cancel(&mut self, key: u64) {
        self.uncertain.retain(|&id| id != key);
        self.pending.retain(|pending| pending.key != key);
    }

    pub(super) fn receipt(&mut self, key: u64, offset: u64) {
        let pending = self.pending.iter().find(|pending| pending.key == key && pending.offset <= offset);
        if self.uncertain.contains(&key) || pending.is_some() {
            self.receipts.push((offset, pending.map(|p| p.text)));
            self.cancel(key);
        }
    }

    pub(super) fn historical(&mut self, id: &str, text: Option<u64>) {
        if self.seen.len() >= 65536 || !self.seen.insert(fingerprint(id)) { return; }
        if let Some(i) = self.pending.iter().position(|p| Some(p.text) == text) {
            self.pending.remove(i);
        }
    }

    pub(super) fn direct(&mut self, id: &str, offset: u64, keys: &[u64]) -> bool {
        self.count(id, offset, None, [keys]) == 1
    }

    pub(super) fn merged(&mut self, id: &str, offset: u64, whole: u64, blocks: &[Vec<u64>]) -> usize {
        self.count(id, offset, Some(whole), blocks.iter().map(Vec::as_slice))
    }

    fn count<'a>(&mut self, id: &str, offset: u64, whole: Option<u64>, blocks: impl IntoIterator<Item = &'a [u64]>) -> usize {
        // Releitura repete o registro inteiro, inclusive os blocos com texto igual.
        if self.exhausted || self.seen.len() >= 65536 || !self.seen.insert(fingerprint(id)) { return 0; }
        self.receipts.retain(|(point, _)| *point >= offset);
        // A fila do Hangar pode ter enviado um lote como um único pedido.
        if let Some(whole) = whole && self.echo(offset, &[whole]) { return 0; }
        let mut candidates = 0usize;
        for keys in blocks {
            if !self.echo(offset, keys) { candidates += 1; }
        }
        // Um recibo sem marca de texto ainda prova uma entrega nesta linha.
        self.receipts.retain(|(point, _)| {
            if *point == offset { candidates = candidates.saturating_sub(1); }
            *point != offset
        });
        let untracked = candidates.min(self.uncertain.len());
        self.uncertain.drain(..untracked);
        if self.pending.iter().any(|p| !p.abandoned && p.offset <= offset) { return 0; }
        candidates - untracked
    }

    fn echo(&mut self, offset: u64, keys: &[u64]) -> bool {
        if let Some(i) = self.receipts.iter().position(|(point, mark)| *point == offset && mark.is_some_and(|m| keys.contains(&m))) {
            self.receipts.swap_remove(i);
            true
        } else if let Some(i) = self.pending.iter().position(|p| p.offset <= offset && keys.contains(&p.text)) {
            self.pending.remove(i);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_source_terminal_one_echo_two_identical_inputs_both_orders() {
        for receipt_first in [true, false] {
            let mut ledger = Ledger::default();
            let keys = [fingerprint("[de: eu] oi")];
            let mut count = 1;
            ledger.reserve(3, 40, keys[0]);
            if receipt_first { ledger.receipt(3, 42); }
            assert!(!ledger.direct("echo", 42, &keys));
            if !receipt_first { ledger.receipt(3, 42); }
            for (id, pos) in [("msg1", 46), ("msg2", 52)] {
                count += usize::from(ledger.direct(id, pos, &keys));
                assert!(!ledger.direct(id, pos, &keys));
            }
            assert_eq!(count, 3);
        }
    }

    #[test]
    fn message_source_terminal_cursor_and_cancelled_dispatch() {
        let mut ledger = Ledger::default();
        let keys = [fingerprint("a\nb")];
        ledger.reserve(1, 10, keys[0]);
        assert!(ledger.direct("earlier", 2, &keys));
        assert!(!ledger.direct("batch", 10, &keys));
        ledger.reserve(2, 20, keys[0]);
        ledger.cancel(2);
        assert!(ledger.direct("next", 30, &keys));
    }

    #[test]
    fn message_source_terminal_echo_while_collection_changes() {
        let mut ledger = Ledger::default();
        let keys = [fingerprint("mensagem")];
        ledger.reserve(1, 0, keys[0]);
        ledger.forget();
        assert!(ledger.pending.is_empty());
        ledger.untracked(2);
        assert!(!ledger.direct("old", 0, &keys));
        assert!(!ledger.direct("paused", 1, &keys));
        assert!(ledger.direct("new", 2, &keys));
    }

    #[test]
    fn message_source_terminal_codex_history_is_not_a_live_event() {
        let mut ledger = Ledger::default();
        let keys = [fingerprint("primeiro")];
        ledger.reserve(0, 0, keys[0]);
        ledger.historical("unrelated", Some(fingerprint("anterior")));
        assert_eq!(ledger.pending.len(), 1);
        ledger.historical("old", Some(keys[0]));
        assert!(!ledger.direct("old", 0, &keys));
        assert!(ledger.direct("next", 0, &keys));
    }

    #[test]
    fn message_source_terminal_abandoned_does_not_block_other_text() {
        let mut ledger = Ledger::default();
        ledger.reserve(4, 3, fingerprint("eco"));
        ledger.abandon(4);
        assert!(ledger.direct("other", 5, &[fingerprint("nova")]));
        assert!(!ledger.direct("late", 10, &[fingerprint("eco")]));
        assert!(ledger.direct("typed", 15, &[fingerprint("eco")]));
    }

    #[test]
    fn message_source_terminal_answer_releases_direct_input_and_only_skips_possible_echo() {
        let reply = [fingerprint("resposta")];
        for may_have_written in [false, true] {
            let mut ledger = Ledger::default();
            ledger.reserve(7, 0, reply[0]);
            ledger.finish_answer(7, may_have_written);
            assert!(ledger.direct("other", 1, &[fingerprint("outra")]));
            assert_eq!(ledger.direct("same", 2, &reply), !may_have_written);
            assert!(ledger.direct("again", 3, &reply));
        }
        let mut ledger = Ledger::default();
        ledger.reserve(7, 0, reply[0]);
        assert!(!ledger.direct("early", 1, &reply));
        ledger.finish_answer(7, true);
        assert!(ledger.direct("typed", 2, &reply));
    }

    #[test]
    fn message_source_terminal_completed_while_paused() {
        for codex in [false, true] {
            let mut ledger = Ledger::default();
            for id in 1..=2 {
                ledger.untracked(id);
                if codex { ledger.completed_while_paused(); } else { ledger.cancel(id); }
            }
            ledger.forget();
            assert!(ledger.direct("one", 11, &[fingerprint("primeira")]));
            assert!(ledger.direct("two", 12, &[fingerprint("segunda")]));
        }
    }

    #[test]
    fn message_source_terminal_codex_resume_reconciles_queued_prompt_once() {
        let mut ledger = Ledger::default();
        let text = fingerprint("texto");
        ledger.reserve(5, 0, text);
        ledger.historical("queued", Some(text));
        assert!(!ledger.direct("queued", 0, &[text]));
        assert!(ledger.direct("after", 0, &[text]));
        ledger.reserve(6, 0, text);
        ledger.historical("queued", Some(text));
        assert!(!ledger.direct("another", 0, &[text]));
    }

    #[test]
    fn message_source_terminal_merged_claude_entries_reconcile_per_block() {
        let a = fingerprint("a");
        let b = fingerprint("b");
        let whole = fingerprint("a\nb");
        for first in [true, false] {
            for (reservations, expected) in [(vec![], 2), (vec![a], 1), (vec![b], 1), (vec![a,b], 0), (vec![whole], 0)] {
                let mut ledger = Ledger::default();
                for (i, &text) in reservations.iter().enumerate() {
                    ledger.reserve(i as u64, 0, text);
                    if first { ledger.receipt(i as u64, 20); }
                }
                let blocks = [vec![a], vec![b]];
                assert_eq!(ledger.merged("merged", 20, whole, &blocks), expected);
                if !first {
                    for i in 0..reservations.len() { ledger.receipt(i as u64, 20); }
                }
                assert_eq!(ledger.merged("merged", 20, whole, &blocks), 0);
                assert!(ledger.direct("next", 30, &[b]));
            }
        }
        let mut ledger = Ledger::default();
        ledger.reserve(3, 0, a);
        ledger.receipt(3, 20);
        assert_eq!(ledger.merged("same", 20, fingerprint("a\na"), &[vec![a], vec![a]]), 1);
    }
}
