//! Modo noite: o estado gravado em `~/.hangar/night`, o diário da noite e o relatório da volta. O servidor grava; os
//! hooks dos agentes leem o estado e anotam no diário sem depender dele no ar.
#![forbid(unsafe_code)]

mod choice;
mod report;
mod store;

pub use choice::{Pick, lettered, marked, pick};
pub use report::{Finish, Outcome, build};
pub use store::{Event, Journal, Kind, Member, Night, Reading, ReportStore, member, read, valid_id};

/// O dono volta antes disto: limite do mostrador e do pedido.
pub const MAX_HOURS: f64 = 12.0;

/// A regra que a sessão recebe em texto. O que o servidor barra está aqui também: a sessão que sabe não tenta.
pub fn rule(can_merge: bool) -> String {
    let merge = if can_merge { "Merge do seu PR está liberado, com o CI verde e a revisão tratada." }
        else { "Merge não está liberado: deixe o PR pronto." };
    format!("[hangar] Modo noite ligado: o dono está dormindo e não responde. Não pare em pergunta de rotina: siga a opção \
recomendada (ou a mais segura e fácil de desfazer) e diga na resposta final o que escolheu. Termine só o que já foi aprovado, \
abra o PR e acompanhe CI e revisão. {merge} Esperam por ele: reiniciar ou atualizar o servidor, abrir janela ou programa na tela, \
apagar arquivo, branch ou dado, push forçado, build EAS, mensagem em nome dele, produção, senha ou token, mudança de escopo e tela \
sem mock aprovado. Se esbarrar num desses, não procure outro caminho: anote e siga com outra parte.")
}

/// O que a sessão lê quando a pergunta dela não tem opção recomendada.
pub const DECIDE: &str = "Modo noite: o dono está dormindo e não vai responder. Se for decisão de rotina, escolha a opção mais segura e \
fácil de desfazer, siga e diga na resposta final o que escolheu. Se só ele puder decidir (escopo, produção, senha, apagar, reiniciar, \
tela sem mock aprovado), não faça: anote a pergunta na resposta final e siga com outra parte.";
