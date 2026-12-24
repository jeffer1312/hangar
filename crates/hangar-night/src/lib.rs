//! Modo noite: o estado gravado em `~/.hangar/night`, o diário da noite e o relatório da volta. O servidor grava; os
//! hooks dos agentes leem o estado e anotam no diário sem depender dele no ar.
#![forbid(unsafe_code)]

mod choice;
mod report;
mod store;

use std::path::Path;

pub use choice::{lettered, marked, pick};
pub use report::{Finish, OpenAsk, Outcome, build, rejoin};
pub use store::{Event, Journal, Kind, Member, Night, Reading, ReportStore, member, read, told, valid_id};

/// O dono volta antes disto: limite do mostrador e do pedido.
pub const MAX_HOURS: f64 = 12.0;

const RULE_PREFIX: &str = "[hangar] Modo noite ligado";

/// A regra chega à sessão como mensagem, mas não é a pessoa escrevendo.
pub fn is_rule(text: &str) -> bool { text.starts_with(RULE_PREFIX) }

/// A regra que a sessão recebe em texto. O que o servidor barra está aqui também: a sessão que sabe não tenta.
pub fn rule(can_merge: bool) -> String {
    let merge = if can_merge { "Merge do seu PR está liberado, com o CI verde e a revisão tratada." }
        else { "Merge não está liberado: deixe o PR pronto." };
    format!("{RULE_PREFIX}: o dono está dormindo e não responde. Não pare em pergunta de rotina: siga a opção \
recomendada (ou a mais segura e fácil de desfazer) e diga na resposta final o que escolheu. Termine só o que já foi aprovado, \
abra o PR e acompanhe CI e revisão. {merge} Esperam por ele: reiniciar ou atualizar o servidor, abrir janela ou programa na tela, \
apagar arquivo, branch ou dado, push forçado, build EAS, mensagem em nome dele, produção, senha ou token, mudança de escopo e tela \
sem mock aprovado. Se esbarrar num desses, não procure outro caminho: anote e siga com outra parte.")
}

/// O fim do modo, para a sessão que recebeu a regra.
pub const ENDED: &str = "[hangar] O modo noite acabou: volte a perguntar ao dono o que for dele.";

/// O que acompanha o pedido desta sessão: a regra enquanto o modo vale e, uma vez depois dele, o fim.
pub fn notice(home: &Path, key: Option<&str>, name: Option<&str>, now: f64) -> Option<String> {
    let current = match read(home) {
        // A trava segue barrando com o estado ilegível: dizer que o modo acabou seria o contrário dela.
        Reading::Unreadable => return None,
        Reading::On(night) => member(&night, key, name, now).map(|(_, member)| rule(member.can_merge)),
        Reading::Off => None,
    };
    let Some(key) = key else { return current };
    if current.is_some() { told(home, key); return current; }
    store::untold(home, key).then(|| ENDED.to_owned())
}

const DETAIL_CHARS: usize = 200;

/// Anota a ação barrada no diário da noite; `false` quando a linha não foi gravada.
pub fn block(home: &Path, night: &Night, (key, member): (String, Member), what: &str, detail: &str, target: Option<&str>, now: f64) -> bool {
    // A credencial sai antes do corte, que a deixaria irreconhecível pela metade.
    let clean = |text: &str| -> String { hangar_core::secrets::scrub(text).chars().take(DETAIL_CHARS).collect() };
    let kind = Kind::Blocked { what: what.to_owned(), detail: clean(detail), target: target.map(clean) };
    let event = Event { at: now, key, session: member.name, kind };
    let written = Journal::new(home, &night.id).append(&event);
    if let Err(error) = &written { tracing::warn!(code = "night_journal_failed", session = %event.session, %error, "modo noite: a ação barrada não foi anotada"); }
    written.is_ok()
}

/// O que a sessão lê na recusa, depois do motivo de quem barrou.
pub fn refusal(why: &str, noted: bool) -> String {
    let noted = if noted { "Já está anotado no relatório da volta" } else { "NÃO consegui anotar no relatório: diga isto na sua resposta final" };
    format!("{why}. {noted}. Não procure outro caminho: siga com uma parte do trabalho que não dependa disto.")
}

const ANSWER: &str = "[hangar] Resposta do modo noite, não do dono; não libera o que espera por ele: ";

/// Sem a marca, a sessão leria a escolha como ordem do dono (merge incluído), e o resultado da filha não voltaria ao pai.
pub fn answer(reply: &str) -> String { format!("{ANSWER}{reply}") }

pub fn is_answer(text: &str) -> bool { text.trim_start().starts_with(ANSWER) }

/// O que a sessão lê quando a pergunta dela não tem opção recomendada.
pub const DECIDE: &str = "Modo noite: o dono está dormindo e não vai responder. Se for decisão de rotina, escolha a opção mais segura e \
fácil de desfazer, siga e diga na resposta final o que escolheu. Se só ele puder decidir (escopo, produção, senha, apagar, reiniciar, \
tela sem mock aprovado), não faça: anote a pergunta na resposta final e siga com outra parte.";
