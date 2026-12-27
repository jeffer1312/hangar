//! Quanto uma operação espera as travas das contas.
use std::time::{Duration, Instant};

/// Quanto as travas esperam: cada uma até `Each` (o comando e a criação), ou todas dentro do prazo de quem chama
/// (`Within`), que, passado, não deixa a reconciliação começar: a abertura já recusou.
#[derive(Clone, Copy, Debug)]
pub enum Wait { Each(Duration), Within { limit: Duration, deadline: Instant } }

impl Wait {
    pub fn within(limit: Duration) -> Self { Wait::Within { limit, deadline: Instant::now() + limit } }

    /// Até quando esperar a próxima trava.
    pub(super) fn deadline(self) -> Instant {
        match self { Wait::Each(each) => Wait::within(each).deadline(), Wait::Within { deadline, .. } => deadline }
    }

    /// Quanto a próxima trava ainda pode esperar.
    pub(super) fn left(self) -> Duration { self.deadline().saturating_duration_since(Instant::now()) }
}
