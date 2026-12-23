//! O duelo ou o pedido aberto e a ação dele, um só mecanismo para os dois: a versão do servidor vale sobre a da tela, e
//! outro aparelho pode mudá-la. As recusas e o que fazer com uma releitura que falha são de cada tela.
use super::*;
use crate::api::bench_request::Request;

/// O que o servidor devolve inteiro a cada leitura e a cada ação, com a versão dele.
pub(super) trait Versioned {
    fn run_id(&self) -> &str;
    fn revision(&self) -> u64;
}

impl Versioned for Duel {
    fn run_id(&self) -> &str { &self.run_id }
    fn revision(&self) -> u64 { self.revision }
}

impl Versioned for Request {
    fn run_id(&self) -> &str { &self.run_id }
    fn revision(&self) -> u64 { self.revision }
}

#[derive(Default)]
pub(super) struct Ballot<T> {
    /// O que está aberto; sem ele, a aba mostra as telas de começar.
    pub(super) open: Option<String>,
    pub(super) read: Remote<Rc<T>>,
    read_for: Option<String>,
    /// A revisão avisada pelo servidor que já motivou uma leitura.
    read_mark: u64,
    /// O que muda a versão do servidor (votar, escolher, revelar), um por vez.
    pub(super) action: Remote<()>,
}

impl<T: Versioned> Ballot<T> {
    pub(super) fn open(&mut self, run_id: Option<String>) {
        (self.open, self.read_for, self.read_mark) = (run_id, None, 0);
        self.read.reset();
        self.action.reset();
    }

    /// O que se leu pode ser de antes: a próxima vez na tela relê.
    pub(super) fn stale(&mut self) { self.read_for = None; }

    /// O que está aberto, quando a resposta que chegou é dele.
    pub(super) fn shown(&self) -> Option<&Rc<T>> { self.read.ok().filter(|shown| Some(shown.run_id()) == self.open.as_deref()) }

    /// Falta ler o que está aberto, ou outro aparelho o mudou depois da versão mostrada. Com uma ação daqui em voo, a
    /// resposta dela já o traz inteiro.
    pub(super) fn must_read(&self, heard: Option<&DuelMark>) -> bool {
        let Some(id) = &self.open else { return false };
        if self.read.loading || self.action.loading { return false; }
        if self.read_for.as_ref() != Some(id) { return true; }
        let shown = self.shown().map_or(0, |shown| shown.revision());
        heard.is_some_and(|mark| &mark.run_id == id && mark.revision > shown.max(self.read_mark))
    }

    pub(super) fn start_read(&mut self, heard: Option<&DuelMark>) -> Option<(String, u64)> {
        let id = self.open.clone()?;
        self.read_for = Some(id.clone());
        self.read_mark = heard.filter(|mark| mark.run_id == id).map_or(0, |mark| mark.revision);
        Some((id, self.read.start()))
    }

    /// A leitura respondeu. Uma que falha não tira o que já está na tela: devolve o erro para a tela decidir.
    pub(super) fn receive(&mut self, seq: u64, result: Result<T, String>) -> Option<String> {
        match result {
            Err(error) if seq == self.read.seq && self.shown().is_some() => {
                self.read.loading = false;
                return Some(error);
            }
            Ok(read) if self.shown().is_some_and(|shown| shown.revision() > read.revision()) => if seq == self.read.seq { self.read.loading = false; },
            result => { self.read.finish(seq, result.map(Rc::new)); }
        }
        None
    }

    /// A versão que uma ação devolveu. Uma mais velha que a mostrada não volta.
    pub(super) fn adopt(&mut self, now: T) {
        if Some(now.run_id()) != self.open.as_deref() || self.shown().is_some_and(|shown| shown.revision() > now.revision()) { return; }
        self.read.set(Ok(Rc::new(now)));
    }

    /// Uma recusa: a versão de agora, quando veio junto, já vale; sem ela, a próxima leitura a traz. Com `notice`, quem
    /// mudou foi outro aparelho, e ele volta para virar aviso; sem ele, a falha fica como erro na tela.
    pub(super) fn refused(&mut self, seq: u64, refusal: Refusal<T>, notice: Option<String>, failure: fn(&Failure) -> String) -> Option<String> {
        if !self.action.finish(seq, if notice.is_some() { Ok(()) } else { Err(failure(&refusal.failure)) }) { return None; }
        match refusal.duel { Some(now) => self.adopt(now), None => self.stale() }
        notice
    }
}
