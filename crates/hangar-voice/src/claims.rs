//! O que a voz diz que fez com uma sessão, contra o que foi feito de fato. Aviso falso irrita mais que aviso que falta: frase
//! que deixa dúvida não conta como afirmação.
use super::organizer::squash;
use std::time::Duration;

/// Quanto depois da fala dela uma ferramenta ainda pode cumprir o que ela disse.
pub const SETTLE: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act { Close, Interrupt, Open, Send }

/// Algo que rodou na chamada. `act: None`: comando, clique ou rota, que pode ser qualquer coisa. `recent`: depois da fala dele
/// que a voz respondia.
#[derive(Clone, Copy, Debug)]
pub struct Ran<'a> { pub act: Option<Act>, pub session: Option<&'a str>, pub ok: bool, pub recent: bool }

/// `session`: posição na lista de nomes; `None` quando ela não disse qual ou o nome serve a mais de uma. `doing`: "fechando", não "fechei".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Claim { pub act: Act, pub session: Option<usize>, pub doing: bool }

impl Ran<'_> {
    fn covers(&self, claim: &Claim, session: Option<&str>) -> bool {
        let Some(act) = self.act else { return self.ok && self.recent };
        // A tentativa que falhou cobre o "fechando": a falha a voz conta depois.
        if act != claim.act || !(self.ok || claim.doing) { return false; }
        match (self.session, session) { (Some(done), Some(said)) => done == said, _ => self.recent }
    }
}

const VERBS: [(Act, &[&str], &[&str]); 4] = [
    (Act::Close, &["fechei", "encerrei"], &["fechando", "encerrando"]),
    (Act::Interrupt, &["interrompi", "parei"], &["interrompendo", "parando"]),
    (Act::Open, &["abri", "reabri", "criei", "troquei", "mudei"], &["abrindo", "reabrindo", "criando", "trocando", "mudando"]),
    (Act::Send, &["mandei", "enviei", "encaminhei", "repassei"], &["mandando", "enviando", "encaminhando", "repassando"]),
];
/// Ela conta que não deu.
const ADMITS: [&str; 9] = ["nao consegui", "nao deu", "nao foi possivel", "nao pude", "nao achei", "nao encontrei", "falhou", "deu erro", "deu errado"];
/// Negação, ou algo feito noutra hora.
const DOUBT: [&str; 9] = ["nao", "nada", "nunca", "nenhuma", "antes", "ontem", "cedo", "pouco", "anteontem"];
/// Antes do verbo: ela repete o que outro disse, ou conta uma condição.
const REPORTED: [&str; 8] = ["que", "disse", "se", "quando", "ele", "ela", "eles", "elas"];
/// O que cabe antes de "fechando" quando quem fecha é ela; com sujeito antes, é outro.
const LEAD: [&str; 19] = ["ok", "certo", "beleza", "pronto", "ta", "tudo", "bem", "bom", "entao", "agora", "ja", "estou", "to", "claro",
    "perfeito", "combinado", "feito", "e", "sim"];
const FILLERS: [&str; 22] = ["a", "as", "o", "uma", "essa", "esta", "aquela", "sua", "nova", "ja", "la", "aqui", "agora", "para", "pra", "voce",
    "na", "tela", "de", "da", "do", "volta"];
/// Sessão é feminina: "fechei a site" é a sessão; "fechei o site", outra coisa.
const ARTICLES: [&str; 6] = ["a", "as", "na", "da", "para", "pra"];
const STOPS: [&str; 13] = ["que", "e", "com", "como", "conforme", "mas", "porque", "pois", "no", "na", "em", "dentro", "enquanto"];
const TRAIL: [&str; 15] = ["agora", "ja", "voce", "para", "pra", "entao", "por", "favor", "aqui", "mesmo", "tambem", "sim", "nova", "novo", "de"];
const LINKS: [&str; 4] = ["de", "do", "da", "chamada"];

struct Sentence { words: Vec<String>, question: bool }

fn sentences(text: &str) -> Vec<Sentence> {
    text.split_inclusive(['.', '!', '?', ';', '\n']).map(|part| Sentence {
        words: part.split(|c: char| !c.is_alphanumeric()).map(squash).filter(|w| !w.is_empty()).collect(),
        question: part.trim_end().ends_with('?'),
    }).filter(|s| !s.words.is_empty()).collect()
}

fn has(list: &[&str], word: &str) -> bool { list.contains(&word) }

fn verb(word: &str) -> Option<(Act, bool)> {
    VERBS.iter().find_map(|(act, past, doing)| if has(past, word) { Some((*act, false)) } else { has(doing, word).then_some((*act, true)) })
}

fn without_links(words: &[String]) -> String { words.iter().filter(|w| !has(&LINKS, w)).map(String::as_str).collect() }

/// O nome inteiro, com ou sem os "de" que a fala põe no meio. `Err`: nenhuma sessão se chama assim.
fn named(words: &[String], sessions: &[&str]) -> Result<Option<usize>, ()> {
    let end = words.iter().position(|w| has(&STOPS, w) || verb(w).is_some()).unwrap_or(words.len());
    let mut name = &words[..end];
    while let Some((last, rest)) = name.split_last() && has(&TRAIL, last) { name = rest; }
    if name.is_empty() { return Ok(None); }
    let (whole, short) = (name.concat(), without_links(name));
    let hits: Vec<usize> = (0..sessions.len()).filter(|&i| {
        let tokens = super::organizer::name_tokens(sessions[i]);
        let joined = tokens.concat();
        !joined.is_empty() && (joined == whole || without_links(&tokens) == short)
    }).collect();
    match hits.as_slice() { [] => Err(()), [one] => Ok(Some(*one)), _ => Ok(None) }
}

/// Depois de "sessão": o nome, ou nada.
fn after_noun(words: &[String], sessions: &[&str]) -> Option<Option<usize>> {
    let skip = usize::from(words.first().is_some_and(|w| has(&LINKS, w)));
    named(&words[skip..], sessions).ok()
}

/// De qual sessão o verbo fala; `None` quando não é de sessão ou não dá para saber.
fn target(act: Act, words: &[String], sessions: &[&str]) -> Option<Option<usize>> {
    let noun = |w: &String| w == "sessao" || w == "sessoes";
    let bare = |at: usize| words.get(at..).and_then(|rest| named(rest, sessions).ok().flatten()).map(Some);
    if act != Act::Send {
        let start = words.iter().position(|w| !has(&FILLERS, w)).unwrap_or(words.len());
        if words.get(start).is_some_and(noun) { return after_noun(&words[start + 1..], sessions); }
        return if start > 0 && has(&ARTICLES, &words[start - 1]) { bare(start) } else { None };
    }
    // "Mandei o pedido para a X", "mandei à X": o destino vem depois do "para".
    let to = |at: usize| at > 0 && match words[at - 1].as_str() {
        "para" | "pra" => true,
        "a" | "essa" | "sua" => at == 1 || matches!(words[at - 2].as_str(), "para" | "pra"),
        _ => false,
    };
    (1..words.len()).filter(|&at| to(at)).find_map(|at| if noun(&words[at]) { after_noun(&words[at + 1..], sessions) } else { bare(at) })
}

/// A primeira ação que a voz afirmou em `said` e que nada em `ran` explica. `sessions`: os nomes abertos.
pub fn unfulfilled(said: &str, ran: &[Ran<'_>], sessions: &[&str]) -> Option<Claim> {
    let sentences = sentences(said);
    let spaced = |s: &Sentence| format!(" {} ", s.words.join(" "));
    if sentences.iter().map(spaced).any(|s| ADMITS.iter().any(|phrase| s.contains(&format!(" {phrase} ")))) { return None; }
    sentences.iter().filter(|s| !s.question && !s.words.iter().any(|w| has(&DOUBT, w))).find_map(|s| {
        (0..s.words.len()).find_map(|at| {
            let (act, doing) = verb(&s.words[at])?;
            let before = &s.words[..at];
            let hers = if doing { before.iter().all(|w| has(&LEAD, w)) } else { !before.iter().any(|w| has(&REPORTED, w)) };
            if !hers { return None; }
            let claim = Claim { act, session: target(act, &s.words[at + 1..], sessions)?, doing };
            let session = claim.session.map(|i| sessions[i]);
            (!ran.iter().any(|r| r.covers(&claim, session))).then_some(claim)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: [&str; 5] = ["teste", "assistente-voz", "backup", "hangar", "hangar-site"];

    fn claimed(said: &str, ran: &[Ran<'_>]) -> Option<(Act, Option<&'static str>)> {
        unfulfilled(said, ran, &OPEN).map(|c| (c.act, c.session.map(|i| OPEN[i])))
    }
    fn did(act: Act, session: Option<&str>) -> Ran<'_> { Ran { act: Some(act), session, ok: true, recent: true } }

    #[test]
    fn an_action_told_and_not_done_is_found_with_its_session() {
        for (said, act, session) in [
            ("Fechando a sessão de teste", Act::Close, Some("teste")),
            ("Pronto, fechei a backup.", Act::Close, Some("backup")),
            ("Certo. Já fechei a sessão backup para você!", Act::Close, Some("backup")),
            ("Fechei a sessão.", Act::Close, None),
            ("Abri a sessão do assistente de voz.", Act::Open, Some("assistente-voz")),
            ("Agora estou mudando para a sessão hangar site.", Act::Open, Some("hangar-site")),
            ("Mandei o pedido para a sessão hangar.", Act::Send, Some("hangar")),
            ("Enviei para a backup.", Act::Send, Some("backup")),
            ("Interrompi a hangar.", Act::Interrupt, Some("hangar")),
        ] {
            assert_eq!(claimed(said, &[]), Some((act, session)), "{said}");
        }
    }

    #[test]
    fn a_sentence_that_leaves_doubt_says_nothing() {
        for said in ["Quer que eu feche a sessão teste?", "Fechei a sessão teste?", "Não fechei a sessão teste.", "Vou fechar a sessão teste.",
            "Posso fechar a teste.", "Fechei a sessão teste ontem.", "A hangar está fechando a sessão teste.", "Ela disse que fechei a sessão teste.",
            "Fechei o PR e mandei o commit.", "Abri o site.", "Abri a janela de ajustes.", "Fechei a sessão da loja.", "Fechei a hangar voz.",
            "Mandei o resumo da sessão teste.", "Parei de acompanhar a sessão teste.", "A sessão teste está fechada.",
            "Fechando a sessão teste. Não consegui, ela não respondeu.", "Você tem três sessões abertas.", ""] {
            assert_eq!(claimed(said, &[]), None, "{said}");
        }
    }

    #[test]
    fn what_ran_explains_what_was_told() {
        let told = "Fechei a sessão teste.";
        assert_eq!(claimed(told, &[did(Act::Close, Some("teste"))]), None);
        assert_eq!(claimed(told, &[Ran { recent: false, ..did(Act::Close, Some("teste")) }]), None, "fechada antes na mesma chamada");
        assert_eq!(claimed(told, &[Ran { act: None, session: None, ok: true, recent: true }]), None, "um comando pode ter fechado");
        let other = Some((Act::Close, Some("teste")));
        assert_eq!(claimed(told, &[did(Act::Close, Some("backup"))]), other, "fechou outra");
        assert_eq!(claimed(told, &[did(Act::Send, Some("teste"))]), other, "fez outra coisa");
        assert_eq!(claimed(told, &[Ran { recent: false, ..did(Act::Close, None) }]), other, "de outra fala, sem saber qual");
        let failed = Ran { ok: false, ..did(Act::Close, None) };
        assert_eq!(claimed(told, &[failed]), other, "falhou e ela disse que fez");
        assert_eq!(claimed("Fechando a sessão teste.", &[failed]), None, "anunciou e a ferramenta foi chamada");
    }

    #[test]
    fn of_two_actions_told_the_missing_one_is_found() {
        let said = "Mandei o pedido para a sessão hangar e fechei a sessão teste.";
        assert_eq!(claimed(said, &[did(Act::Send, Some("hangar"))]), Some((Act::Close, Some("teste"))));
        assert_eq!(claimed(said, &[did(Act::Send, Some("hangar")), did(Act::Close, Some("teste"))]), None);
    }

    #[test]
    fn the_same_name_on_two_machines_has_no_sure_session() {
        let found = unfulfilled("Fechei a sessão teste.", &[], &["teste", "teste"]);
        assert_eq!(found, Some(Claim { act: Act::Close, session: None, doing: false }));
    }
}
