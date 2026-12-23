//! A cédula do duelo: quem enfrenta quem, de que lado, e os votos. Só a regra: a semente e a hora vêm de quem chama.
use hangar_core::ids::sha256_hex;
use serde::{Deserialize, Serialize};

const ID_CHARS: usize = 16;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Ballot {
    /// Refaz o mesmo sorteio. Fica no disco: com ela, o id de uma página diz a execução.
    pub seed: String,
    pub pages: Vec<Page>,
    pub matches: Vec<Match>,
    /// Na ordem em que foram dados: só o último se desfaz.
    #[serde(default)]
    pub votes: Vec<Vote>,
    #[serde(default)]
    pub revealed_ts: Option<f64>,
}

/// Uma página na votação. O id é só dela: um apelido por agente ligaria um pedido ao outro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Page {
    pub id: String,
    pub exec_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Match {
    pub id: String,
    pub ask: String,
    pub a: String,
    pub b: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Vote {
    #[serde(rename = "match")]
    pub match_id: String,
    pub choice: Choice,
    pub ts: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Choice {
    A,
    B,
    Tie,
}

impl Choice {
    /// O que o voto foi para o lado A e para o B: ganhou, perdeu ou empatou (nulo).
    pub(crate) const fn sides(self) -> [Option<bool>; 2] {
        match self {
            Self::A => [Some(true), Some(false)],
            Self::B => [Some(false), Some(true)],
            Self::Tie => [None, None],
        }
    }
}

/// Por que a votação recusou o pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A rodada ainda não terminou de criar as páginas.
    NotReady,
    /// O duelo não é da cédula de agora.
    Unknown,
    /// Outro aparelho já votou diferente.
    VoteConflict,
    Revealed,
    NotLastVote,
    VotesMissing(usize),
    /// A cédula mudou depois da revisão que o pedido viu.
    Stale,
    NotRevealed,
}

/// Vitórias, empates e derrotas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub wins: u32,
    pub ties: u32,
    pub losses: u32,
}

impl Tally {
    pub(crate) const fn count(&mut self, won: Option<bool>) {
        match won {
            Some(true) => self.wins += 1,
            Some(false) => self.losses += 1,
            None => self.ties += 1,
        }
    }

    /// Os pontos em dobro (vitória 2, empate 1), para comparar sem fração.
    pub(crate) const fn half_points(self) -> u32 {
        self.wins * 2 + self.ties
    }

    pub(crate) const fn matches(self) -> u32 {
        self.wins + self.ties + self.losses
    }
}

/// Todas as páginas de um pedido entre si, com a ordem dos pedidos, dos pares e dos lados sorteada pela semente.
/// `valid`: as execuções com página de cada pedido.
pub(crate) fn draw(valid: &[(String, Vec<String>)], seed: &str) -> Ballot {
    let lot = |what: &str, item: &str| sha256_hex(format!("{seed}|{what}|{item}").as_bytes());
    let id = |prefix: &str, what: &str, item: &str| format!("{prefix}-{}", &lot(what, item)[..ID_CHARS]);
    let mut asks: Vec<&(String, Vec<String>)> = valid.iter().collect();
    asks.sort_by_key(|entry| lot("ask", &entry.0));
    let (mut pages, mut matches) = (Vec::new(), Vec::new());
    for (ask, execs) in asks {
        let mut own: Vec<Page> = execs.iter().map(|exec| Page { id: id("pg", "page", exec), exec_id: exec.clone() }).collect();
        own.sort_by(|a, b| a.id.cmp(&b.id));
        let mut pairs: Vec<(String, Match)> = Vec::new();
        for (at, first) in own.iter().enumerate() {
            for second in &own[at + 1..] {
                let pair = format!("{}|{}", first.id, second.id);
                let (a, b) = if lot("side", &pair).as_bytes()[0] % 2 == 0 { (first, second) } else { (second, first) };
                pairs.push((lot("order", &pair), Match { id: id("mt", "match", &pair), ask: ask.clone(), a: a.id.clone(), b: b.id.clone() }));
            }
        }
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        matches.extend(pairs.into_iter().map(|(_, pair)| pair));
        pages.append(&mut own);
    }
    Ballot { seed: seed.to_owned(), pages, matches, votes: Vec::new(), revealed_ts: None }
}

impl Ballot {
    /// `voting`, `counted` ou `revealed` do contrato.
    pub(crate) fn stage(&self) -> &'static str {
        match self.revealed_ts {
            Some(_) => "revealed",
            None if self.votes.len() < self.matches.len() => "voting",
            None => "counted",
        }
    }

    pub(crate) fn exec_of(&self, page_id: &str) -> Option<&str> {
        self.pages.iter().find(|page| page.id == page_id).map(|page| page.exec_id.as_str())
    }

    pub(crate) fn vote_on(&self, match_id: &str) -> Option<Choice> {
        self.votes.iter().find(|vote| vote.match_id == match_id).map(|vote| vote.choice)
    }

    fn known(&self, match_id: &str) -> Result<(), Refusal> {
        if self.matches.iter().any(|pair| pair.id == match_id) { Ok(()) } else { Err(Refusal::Unknown) }
    }

    /// `Ok(false)`: o mesmo voto já estava dado, como no pedido repetido porque a resposta se perdeu.
    pub(crate) fn vote(&mut self, match_id: &str, choice: Choice, ts: f64) -> Result<bool, Refusal> {
        self.known(match_id)?;
        let given = self.vote_on(match_id);
        if given == Some(choice) {
            return Ok(false);
        }
        if self.revealed_ts.is_some() {
            return Err(Refusal::Revealed);
        }
        if given.is_some() {
            return Err(Refusal::VoteConflict);
        }
        self.votes.push(Vote { match_id: match_id.to_owned(), choice, ts });
        Ok(true)
    }

    /// Desfaz o último voto; `Ok(false)`: o duelo já estava sem voto.
    pub(crate) fn undo(&mut self, match_id: &str) -> Result<bool, Refusal> {
        self.known(match_id)?;
        let Some(at) = self.votes.iter().position(|vote| vote.match_id == match_id) else { return Ok(false) };
        if self.revealed_ts.is_some() {
            return Err(Refusal::Revealed);
        }
        if at + 1 != self.votes.len() {
            return Err(Refusal::NotLastVote);
        }
        self.votes.pop();
        Ok(true)
    }

    pub(crate) fn reveal(&mut self, ts: f64) -> Result<bool, Refusal> {
        if self.revealed_ts.is_some() {
            return Ok(false);
        }
        let missing = self.matches.len().saturating_sub(self.votes.len());
        if missing > 0 {
            return Err(Refusal::VotesMissing(missing));
        }
        self.revealed_ts = Some(ts);
        Ok(true)
    }

    /// Cada voto com as execuções dos lados A e B.
    pub(crate) fn outcomes(&self) -> impl Iterator<Item = (&str, &str, Choice)> {
        self.votes.iter().filter_map(move |vote| {
            let pair = self.matches.iter().find(|pair| pair.id == vote.match_id)?;
            Some((self.exec_of(&pair.a)?, self.exec_of(&pair.b)?, vote.choice))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn valid(asks: &[(&str, usize)]) -> Vec<(String, Vec<String>)> {
        asks.iter().map(|(ask, pages)| ((*ask).to_owned(), (0..*pages).map(|side| format!("{ask}__{side}")).collect())).collect()
    }

    #[test]
    fn the_seed_decides_the_draw_and_every_pair_meets_once() {
        let pages = valid(&[("x", 4), ("y", 3), ("z", 1), ("w", 0)]);
        let ballot = draw(&pages, "semente");
        assert_eq!(draw(&pages, "semente"), ballot);
        let count = |ask: &str| ballot.matches.iter().filter(|pair| pair.ask == ask).count();
        assert_eq!((count("x"), count("y"), count("z"), count("w"), ballot.pages.len()), (6, 3, 0, 0, 8));
        let pairs: BTreeSet<[&str; 2]> = ballot
            .matches
            .iter()
            .map(|pair| {
                let mut sides = [ballot.exec_of(&pair.a).unwrap(), ballot.exec_of(&pair.b).unwrap()];
                sides.sort_unstable();
                assert!(sides[0] != sides[1] && sides.iter().all(|side| side.starts_with(&pair.ask)), "{sides:?}");
                sides
            })
            .collect();
        assert_eq!(pairs.len(), 9);
        let order: Vec<&str> = ballot.matches.iter().map(|pair| pair.ask.as_str()).collect();
        assert_eq!(order.windows(2).filter(|pair| pair[0] != pair[1]).count(), 1, "os duelos de um pedido vêm juntos: {order:?}");

        let other = draw(&pages, "outra");
        let ids = |ballot: &Ballot| ballot.pages.iter().map(|page| page.id.clone()).collect::<BTreeSet<_>>();
        assert!(ids(&ballot).is_disjoint(&ids(&other)), "um sorteio novo não reaproveita id");
        let first_on_a = |seed: &str| {
            let ballot = draw(&valid(&[("x", 2)]), seed);
            ballot.exec_of(&ballot.matches[0].a).unwrap().to_owned()
        };
        assert_eq!((0..40).map(|seed| first_on_a(&seed.to_string())).collect::<BTreeSet<_>>().len(), 2, "o lado também é sorteado");
    }

    #[test]
    fn votes_repeat_conflict_and_undo_only_from_the_end() {
        let mut ballot = draw(&valid(&[("x", 3)]), "s");
        let ids: Vec<String> = ballot.matches.iter().map(|pair| pair.id.clone()).collect();
        assert_eq!(ballot.vote("mt-nada", Choice::A, 1.0), Err(Refusal::Unknown));
        assert_eq!((ballot.vote(&ids[0], Choice::A, 1.0), ballot.vote(&ids[0], Choice::A, 2.0)), (Ok(true), Ok(false)));
        assert_eq!(ballot.vote(&ids[0], Choice::Tie, 2.0), Err(Refusal::VoteConflict));
        assert_eq!((ballot.votes.len(), ballot.votes[0].ts, ballot.stage()), (1, 1.0, "voting"), "o voto dado fica como estava");
        assert_eq!(ballot.vote(&ids[1], Choice::B, 3.0), Ok(true));
        assert_eq!(ballot.undo(&ids[0]), Err(Refusal::NotLastVote));
        assert_eq!((ballot.undo(&ids[1]), ballot.undo(&ids[1]), ballot.votes.len()), (Ok(true), Ok(false), 1));
        assert_eq!(ballot.reveal(4.0), Err(Refusal::VotesMissing(2)));

        for id in &ids[1..] {
            assert_eq!(ballot.vote(id, Choice::Tie, 5.0), Ok(true));
        }
        assert_eq!(ballot.stage(), "counted");
        assert_eq!((ballot.reveal(6.0), ballot.reveal(7.0), ballot.revealed_ts), (Ok(true), Ok(false), Some(6.0)));
        assert_eq!(ballot.stage(), "revealed");
        assert_eq!((ballot.vote(&ids[0], Choice::B, 8.0), ballot.undo(&ids[2])), (Err(Refusal::Revealed), Err(Refusal::Revealed)));
        assert_eq!(ballot.vote(&ids[0], Choice::A, 8.0), Ok(false), "o pedido repetido depois da revelação não muda nada");
    }

    #[test]
    fn without_a_pair_there_is_nothing_to_vote() {
        let mut ballot = draw(&valid(&[("x", 1)]), "s");
        assert_eq!((ballot.stage(), ballot.reveal(1.0), ballot.stage()), ("counted", Ok(true), "revealed"));
    }
}
