//! Recado que não pede ação não acorda a sessão: fica com os recados guardados (`child_hold`), aparece na conversa na hora em
//! que chega e vai junto da próxima mensagem que abrir um turno. Quem espera justamente por ele não dorme para sempre:
//! passado `MAX_HELD`, os guardados abrem um turno, todos juntos.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;

use axum::http::StatusCode;
use hangar_api::chat::HELD_NOTICE;
use hangar_delegation::coord_marker::{parse_group_header, parse_peer_header};
use serde_json::{Value, json};

use super::child_hold::{self, Held, Outcome};
use super::link_state::blocking;
use crate::routes::AppState;
use crate::state::monitor::wall_now;

/// Quanto um aviso espera sozinho, em segundos.
pub(super) const MAX_HELD: f64 = 900.0;
/// A resposta que chega à mãe até isto depois de um recado da própria filha, sem nada novo para ela no meio, conta o mesmo.
const REPEAT: f64 = 120.0;
/// Os apps levam `[painel: …]` à aba Avisos; o `link_return` não o toma por pedido de alguém.
const PREFIX: &str = "[painel: avisos guardados]";
/// Entregue no meio de um turno, que segue sendo de quem o pediu.
const IN_TURN: &str = "[painel: avisos guardados] Chegaram durante o trabalho.";

pub(super) fn is_flush(text: &str) -> bool { text.trim_start().starts_with(PREFIX) }

/// Abriu um turno só para os avisos.
pub(super) fn opens_turn(text: &str) -> bool { is_flush(text) && !text.trim_start().starts_with(IN_TURN) }

/// O que chegou às sessões há pouco, na hora do servidor. Some no reinício: sem ele, a resposta acorda a mãe, como antes.
#[derive(Default)]
struct Heard {
    /// Quando cada sessão recebeu texto pela última vez.
    wrote: HashMap<String, f64>,
    /// O último recado que a sessão recebeu de cada remetente, e se ele contava um resultado.
    told: HashMap<(String, String), (f64, bool)>,
}

static HEARD: LazyLock<Mutex<Heard>> = LazyLock::new(Default::default);

fn regex(pattern: &str) -> regex::Regex { regex::Regex::new(pattern).unwrap() }

/// Alguém escreveu a `name`, que pode ser de outra máquina (`servidor::sessao`): a resposta seguinte dela é nova.
pub(crate) fn wrote_to(name: &str) {
    let now = wall_now();
    let mut heard = HEARD.lock().unwrap_or_else(PoisonError::into_inner);
    heard.wrote.retain(|_, at| now - *at < REPEAT);
    heard.wrote.insert(name.to_owned(), now);
}

/// Texto que uma sessão ou pessoa mandou pela rota. Retorno automático e pergunta repassada não passam aqui.
pub(crate) fn heard(name: &str, text: &str) {
    wrote_to(name);
    let Some((sender, body)) = parse_peer_header(text) else { return };
    let (now, result) = (wall_now(), tells_result(body));
    let mut heard = HEARD.lock().unwrap_or_else(PoisonError::into_inner);
    heard.told.retain(|_, (at, _)| now - *at < REPEAT);
    heard.told.insert((name.to_owned(), sender.to_owned()), (now, result));
}

/// O recado não entrou: o que a filha contou não chegou à mãe, e a resposta dela não repete nada.
pub(crate) fn refused(name: &str, text: &str) {
    if let Some((sender, _)) = parse_peer_header(text) {
        HEARD.lock().unwrap_or_else(PoisonError::into_inner).told.remove(&(name.to_owned(), sender.to_owned()));
    }
}

/// O recado já traz o resultado, em vez de avisar que o trabalho começou ou segue. Na dúvida, não traz.
fn tells_result(text: &str) -> bool {
    // Em minúsculas, "review" é o pedido de revisão, e não o marcador do recado.
    static DONE: LazyLock<regex::Regex> = LazyLock::new(|| regex(concat!(
        r"\b(?:(?i:pront[oa]s?|termin(?:ei|ou|ad[oa]s?)|conclu[ií]\w*|feit[oa]s?|aprovad[oa]s?|publicad[oa]s?|publiquei|mesclad[oa]s?|mesclei|corrigi\w*",
        r"|aplicad[oa]s?|entregue|resolvid[oa]s?|resultados?|relat[oó]rio|done|finished|merged)|REVIEW)\b")));
    static GOING: LazyLock<regex::Regex> = LazyLock::new(|| regex(
        r"(?i)\b(comecei|começou|começando|iniciei|iniciando|vou|sigo|seguindo|faço agora|ainda|faltam?|em andamento|aguard\w*|esper(o|a|ando|amos)|não (terminei|terminou|acabei|acabou|conclu\w+)|not (done|finished))\b"));
    DONE.is_match(text) && !GOING.is_match(text) && !needs_answer(text)
}

/// A filha acabou de contar isto à mãe por recado, e nada chegou a ela depois: o recado trazia o resultado, ou é a própria
/// resposta que diz que já avisou a mãe.
fn repeats(heard: &Heard, parent: &str, child: &str, reply: &str, now: f64) -> bool {
    // O recado ou a mãe têm de ser o objeto do verbo: "enviei o commit e está pronto" é o resultado.
    static SAID: LazyLock<regex::Regex> = LazyLock::new(|| regex(concat!(
        r"\b(?:(?i:avisei|informei)\s+(?i:(?:a|à|o|ao)\s+)?(?i:coordenador\w*|mãe|você)",
        r"|(?i:mandei|enviei|repassei|reportei|entreguei)\s+(?i:(?:o|a|um|uma|esse|este|esta|seu)\s+){0,2}[`*\x22]*(?:(?i:recado|aviso|relatório)|PRONTO|REVIEW|PUBLICADO|ANDAMENTO|DECISAO|BLOQUEIO)",
        r"|(?i:mandei|enviei|repassei|reportei|entreguei|avisei)\b[^.,;\n]{0,50}\s(?i:à|ao|para a|para o)\s+(?i:coordenador\w*|mãe))\b")));
    let Some((told, result)) = heard.told.get(&(parent.to_owned(), child.to_owned())).filter(|(at, _)| now - at < REPEAT) else { return false };
    (*result || SAID.is_match(reply)) && heard.wrote.get(child).is_none_or(|asked| asked < told)
}

/// Faz uma pergunta ou diz que travou: quem recebe tem o que fazer.
pub(super) fn needs_answer(text: &str) -> bool {
    static ASKS: LazyLock<regex::Regex> = LazyLock::new(|| regex(r#"\?["')*_`\]]*(\s|$)"#));
    static STUCK: LazyLock<regex::Regex> = LazyLock::new(|| regex(
        r"(?i)\b(não consegui|bloquead[oa]s?|travad[oa]s?|impedid[oa]s?|sem acesso|blocked|stuck)\b"));
    ASKS.is_match(text) || STUCK.is_match(text) || !hangar_api::lettered::parse(text).is_empty()
}

/// O texto sem o que nega ou encerra uma falha ("0 falharam", "nada quebrou", "sem erros", "corrigi o erro").
fn without_non_failures(text: &str) -> std::borrow::Cow<'_, str> {
    // Só o que vem colado à palavra: "no CI falhou" e "não sei por que falhou" contam a falha.
    static NONE_FAILED: LazyLock<regex::Regex> = LazyLock::new(|| regex(concat!(
        r"(?i)(?:^|[^\w.,])(?:(?:(?:0|zero)(?: (?:de|of|em) \d+)?(?: testes?| tests?)?|nenhum\w*(?: \w+)?|nada|não|no tests?|none|nothing)",
        r" (?:falhou|falharam|quebrou|quebrad[oa]s?|failed|broken)",
        r"|(?:0|zero|sem|nenhum\w*|no|without|corrig(?:i|iu|id[oa]s?))(?: \w+)? (?:erros?|falhas?|errors?|failures?)(?: (?:ou|nem|e|or) (?:erros?|falhas?))?",
        r"|(?:erros?|falhas?) (?:já )?(?:corrigid|resolvid)[oa]s?)\b")));
    NONE_FAILED.replace_all(text, "")
}

/// Conta uma falha: acorda sempre. "Erro" e "falha" soltos não bastam: quase sempre descrevem o trabalho ("o revisor de erros").
pub(super) fn tells_failure(text: &str) -> bool {
    static FAILED: LazyLock<regex::Regex> = LazyLock::new(|| regex(concat!(
        r"(?im)\b(?:falhou|falharam|quebrou|quebrad[oa]s?|vermelh[oa]s?|urgente|failed|failing|broken",
        r"|(?:com|deu|deram|teve|tiveram|houve|with) (?:(?:[1-9]\d*|uma?|dois|duas|vári[oa]s) )?(?:erros?|falhas?|errors?|failures?)|[1-9]\d* (?:erros?|falhas?|errors?|failures?))\b",
        r"|(?:^|[.;:!\]] ?)\W*(?:erros?|falhas?) (?:n[oa]s?|ao|em|de)\b")));
    FAILED.is_match(text) && FAILED.is_match(&without_non_failures(text))
}

/// Marco de grupo que só conta o que foi feito: cada trecho traz uma palavra de marco, e nenhum pede nem fala de erro. O resto
/// acorda, porque um pedido se escreve de muitos jeitos e quase nunca com "?".
fn tells_milestone(text: &str) -> bool {
    static STEP: LazyLock<regex::Regex> = LazyLock::new(|| regex(concat!(
        r"(?i)\b(?:pront[oa]s?|(?:termin|come[cç]|inici|mescl|cri|envi|aprov|aplic|atualiz|adicion|mud|instal|entreg|liber|fech|pass)(?:ei|ou|aram|ad[oa]s?)",
        r"|public(?:ou|aram|ad[oa]s?)|publiquei|apliquei|troquei|conclu[ií](?:u|d[oa]s?)?|corrigi(?:u|d[oa]s?)?|resolvi(?:d[oa]s?)?|feit[oa]s?|abri|abert[oa]s?|subi(?:u|ram)?",
        r"|entregues?|verdes?|(?:0|nenhum\w*(?: \w+)?) (?:falh\w+|erros?)|no ar|done|finished|started|merged|published|deployed|updated|passed|green)\b")));
    static ASKED: LazyLock<regex::Regex> = LazyLock::new(|| regex(concat!(
        r"(?i)\b(?:me|não|falt\w+|precis\w+|favor|pod(?:e|em|er|eria\w*)|dev(?:e|em|er|eria\w*)|algu[ée]m|quem|vocês?|todos|aguard\w+|esper\w+|depend\w+|erros?|falha\w*",
        r"|faç\w+|faz(?:er)?|vejam?|ver|sig(?:a|am)|corrij(?:a|am)|sub(?:a|am|ir)|respond(?:a|am|er?)|devolv(?:a|am|er?)|confir(?:a|am|ir|m[ae]\w*)|confer(?:e|ir)|verifi(?:que|quem|car?)",
        r"|publi(?:que|quem|car)|(?:revis|olh|us|rod|mand|avis|ajust|atualiz|mescl|par|evit|deix|continu|test|adapt|troc|mud|baix|instal|aprov|valid|compil)(?:em|ar)",
        r"|(?:revis|olh|us|rod|mand|avis|atualiz|mescl|par|evit|deix|continu|adapt|mud|baix|instal|aprov|valid|compil)[ea]|please|need|must|should|can|wait|review|check|run|pull|use)\b")));
    // "https://x.dev" não acaba uma frase.
    let mut parts = text.split([',', ';', '!', '\n']).flat_map(|part| part.split(". ")).filter(|part| part.chars().any(char::is_alphanumeric)).peekable();
    parts.peek().is_some() && !ASKED.is_match(&without_non_failures(text)) && parts.all(|part| STEP.is_match(part))
}

/// Aviso por escolha de quem manda (`declared`), marco de grupo (`[grupo: …]`) ou resposta que repete o recado recém-mandado.
fn is_notice(name: &str, text: &str, automatic: bool, declared: bool) -> bool {
    if declared { return true; }
    // Quase toda mensagem para aqui: as regras de texto só leem o que pode ser aviso.
    let (group, reply) = (parse_group_header(text), parse_peer_header(text).filter(|(_, reply)| automatic && !super::link_return::is_cut(reply)));
    if group.is_none() && reply.is_none() || needs_answer(text) || tells_failure(text) { return false; }
    group.is_some_and(|(_, body)| tells_milestone(body)) || reply.is_some_and(|(child, reply)| repeats(&HEARD.lock().unwrap_or_else(PoisonError::into_inner), name, child, reply, wall_now()))
}

/// Guarda o aviso e o mostra na conversa; `None` = não é aviso, ou não deu para guardar e mostrar: segue o caminho comum.
pub(crate) async fn hold(st: &AppState, name: &str, text: &str, automatic: bool, counted: bool, declared: bool) -> Option<((StatusCode, Value), String)> {
    if text.trim_start().starts_with('/') || !is_notice(name, text, automatic, declared) { return None; }
    let text = &*hangar_core::handoff::quote_notices(text);
    let Ok(Ok(Some(row))) = tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, st.list.find_row(name)).await else { return None };
    // Na orquestração cada papel anda pelo recado que recebe.
    if crate::list::reply::orq_role(&row, &crate::list::hub::current_orq_groups(st)) { return None; }
    let held = Held::notice(text, automatic, counted, &row, wall_now());
    let (dir, to, id) = (st.hangar_dir.clone(), name.to_owned(), held.id.clone());
    if let Err(error) = blocking(move || child_hold::park(&dir, &to, held, true)).await {
        child_hold::failed(st, name, "notice_hold_store_failed", "o aviso não pôde ser guardado e entrou na hora", &child_hold::kind(&error));
        return None;
    }
    // Sem a nota o dono não veria o aviso: ele volta ao caminho comum.
    let note = format!("{HELD_NOTICE}{id}");
    if let Err(code) = crate::notice_actions::note(st, name, &note, &format!("note:{id}"), text, Value::Null).await {
        child_hold::failed(st, name, &code, "o aviso guardado não apareceu na conversa e entrou na hora", "");
        let (dir, gone) = (st.hangar_dir.clone(), id.clone());
        return match blocking(move || child_hold::withdraw(&dir, &gone)).await {
            Ok(true) => None,
            Ok(false) => Some((answer(), id)),
            Err(error) => {
                child_hold::failed(st, name, "child_hold_store_failed", "o aviso que entrou na hora ainda não saiu do arquivo", &child_hold::kind(&error));
                None
            }
        };
    }
    Some((answer(), id))
}

fn answer() -> (StatusCode, Value) {
    (StatusCode::OK, json!({"ok": true, "delivered": false, "steered": false, "native": false, "held": true, "notice": true}))
}

/// Os avisos que foram no fim de uma mensagem. Sem `delivered` (recusada, ou o cliente desligou no meio), voltam a esperar:
/// repetir um aviso é melhor que o prender até o servidor reiniciar.
#[derive(Default)]
pub(crate) struct Carried { dir: PathBuf, ids: Vec<String>, block: String }

impl Drop for Carried {
    fn drop(&mut self) {
        if self.ids.is_empty() { return; }
        if let Err(error) = child_hold::return_notices(&self.dir, &self.ids) { tracing::warn!(%error, "avisos guardados não voltaram à espera"); }
    }
}

impl Carried {
    pub(crate) fn is_empty(&self) -> bool { self.ids.is_empty() }

    /// Havendo linha na fila, vale o que ela leva: a recusada depois de gravada ainda sai, com os avisos, e o id repetido é aceito
    /// pela linha da primeira tentativa, que não tem os de agora.
    pub(crate) fn went_in(&self, row: Option<&Value>, accepted: bool) -> bool {
        row.map_or(accepted, |row| row["text"].as_str().is_some_and(|text| text.contains(self.block.trim())))
    }

    /// A mensagem entrou, ou pode ter entrado.
    pub(crate) async fn delivered(mut self, st: &AppState, name: &str) {
        let (dir, ids) = (std::mem::take(&mut self.dir), std::mem::take(&mut self.ids));
        if ids.is_empty() { return; }
        if let Err(error) = blocking(move || child_hold::drop_notices(&dir, &ids)).await {
            child_hold::failed(st, name, "child_hold_store_failed", "avisos entregues ainda não saíram do arquivo", &child_hold::kind(&error));
        }
    }
}

/// Os textos que o servidor montou e está entregando: o começo deles, qualquer um digita.
static FLUSHING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Junta à mensagem os avisos guardados da sessão. Comando de barra e de shell (`!`) não levam nada.
pub(crate) async fn attach(st: &AppState, name: &str, text: &str) -> (String, Carried) {
    // O turno só dos avisos já vem com eles.
    if is_flush(text) && FLUSHING.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|own| own == text) { return (text.to_owned(), Carried::default()); }
    let text = hangar_core::handoff::quote_notices(text).into_owned();
    if text.trim().is_empty() || text.trim_start().starts_with(['/', '!']) { return (text, Carried::default()); }
    let (dir, to) = (st.hangar_dir.clone(), name.to_owned());
    match blocking(move || child_hold::has_notices(&dir, &to)).await {
        Ok(true) => with_notices(st, name, text).await,
        Ok(false) => (text, Carried::default()),
        Err(error) => unreadable(st, name, text, &error),
    }
}

fn unreadable(st: &AppState, name: &str, text: String, error: &std::io::Error) -> (String, Carried) {
    child_hold::failed(st, name, "child_hold_unreadable", "avisos guardados ilegíveis; a mensagem foi sem eles", &child_hold::kind(error));
    (text, Carried::default())
}

/// Sem a linha da sessão não se sabe se os avisos são dela ou de outra que teve o nome: ficam para a próxima.
async fn with_notices(st: &AppState, name: &str, text: String) -> (String, Carried) {
    let Ok(Ok(Some(row))) = tokio::time::timeout(crate::locate::LOCATE_TIMEOUT, st.list.find_row(name)).await else { return (text, Carried::default()) };
    let (dir, to) = (st.hangar_dir.clone(), name.to_owned());
    let taken = blocking(move || child_hold::take_notices(&dir, &to, &row).map(|held|
        (Carried { dir, ids: held.iter().map(|item| item.id.clone()).collect(), block: String::new() }, held))).await;
    match taken {
        Ok((carried, held)) if held.is_empty() => (text, carried),
        Ok((mut carried, held)) => {
            let lines: Vec<String> = held.iter().map(|item| format!("[{}] {}", clock(item.at), item.text)).collect();
            carried.block = hangar_core::handoff::notices_block(&lines);
            (format!("{text}{}", carried.block), carried)
        }
        Err(error) => unreadable(st, name, text, &error),
    }
}

fn clock(at: f64) -> String {
    chrono::DateTime::from_timestamp(at as i64, 0).map_or_else(String::new, |at| at.with_timezone(&chrono::Local).format("%d/%m %H:%M").to_string())
}

/// Por que os avisos saem sem esperar outra mensagem.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Flush { Working, Overdue }

/// `turn`: há um turno aberto que aceita mensagem no meio.
pub(super) fn flush_for(notices: &[Held], turn: bool, now: f64) -> Option<Flush> {
    let oldest = notices.iter().filter(|item| !item.leaving).map(|item| item.at.max(item.since)).min_by(f64::total_cmp)?;
    if turn { return Some(Flush::Working); }
    (now - oldest >= MAX_HELD).then_some(Flush::Overdue)
}

/// Turno aberto agora, no Claude, no Codex e no OpenCode: nos outros a mensagem esperaria na fila e abriria outro turno. A linha
/// da lista não serve: com subagente em segundo plano ela diz `working` sem turno nenhum.
pub(super) async fn in_turn(st: &AppState, name: &str) -> bool {
    let Some(runtime) = st.state.runtime.get() else { return false };
    let Some(target) = runtime.writable(name).await.filter(|target| matches!(target.provider.as_str(), "claude" | "codex" | "opencode")) else { return false };
    tokio::time::timeout(Duration::from_secs(1), target.handle.snapshot()).await.ok().and_then(Result::ok)
        .is_some_and(|snapshot| crate::runtime::protocol::turn_marker(&snapshot["view"]).is_some())
}

/// Entrega os guardados numa mensagem só; `false` = não entrou, e a próxima volta tenta de novo.
pub(super) async fn flush(st: &AppState, name: &str, why: Flush) -> bool {
    let text = match why {
        Flush::Working => format!("{IN_TURN} Siga com o que está fazendo."),
        Flush::Overdue => format!("{PREFIX} Nada mais chegou em {} min. Se você esperava por algum deles, siga o trabalho; senão, encerre em uma linha.",
            (MAX_HELD / 60.0) as u32),
    };
    let (text, carried) = with_notices(st, name, text).await;
    if carried.is_empty() { return true; }
    FLUSHING.lock().unwrap_or_else(PoisonError::into_inner).push(text.clone());
    let entered = child_hold::enter(st, name, &text, false, false, &crate::mods::state::random_hex(16)).await == Outcome::Done;
    FLUSHING.lock().unwrap_or_else(PoisonError::into_inner).retain(|own| *own != text);
    if entered { carried.delivered(st, name).await; }
    entered
}

#[cfg(test)]
mod tests {
    use hangar_api::session::SessionRow;

    use super::*;

    /// `mae` ouviu de `filha` aos 100 s; `asked`: quando alguém escreveu à filha.
    fn told(result: bool, asked: Option<f64>) -> Heard {
        Heard { wrote: asked.map(|at| ("filha".to_owned(), at)).into_iter().collect(), told: [(("mae".to_owned(), "filha".to_owned()), (100.0, result))].into() }
    }

    #[test]
    fn the_return_right_after_the_childs_own_message_is_a_repeat() {
        let result = told(true, None);
        assert!(repeats(&result, "mae", "filha", "o relatório está pronto", 150.0));
        assert!(!repeats(&result, "mae", "outra", "x", 150.0));
        assert!(!repeats(&result, "mae", "filha", "x", 100.0 + REPEAT), "passou tempo: pode ser outro resultado");
        assert!(!repeats(&told(true, Some(110.0)), "mae", "filha", "x", 150.0), "a mãe respondeu no meio: a resposta é nova");
        assert!(repeats(&told(true, Some(90.0)), "mae", "filha", "x", 150.0));
        let started = told(false, None);
        assert!(!repeats(&started, "mae", "filha", "90 testes passaram", 150.0), "o recado só dizia que começou");
        assert!(!repeats(&started, "mae", "filha", "90 testes passaram e enviei o commit para a branch", 150.0), "enviou outra coisa");
        for reply in ["90 testes passaram, enviei o commit e está tudo pronto", "Corrigi o erro e enviei o PR para review", "enviei o commit que você pediu"] {
            assert!(!repeats(&started, "mae", "filha", reply, 150.0), "{reply}");
        }
        for reply in ["Mandei o relatório à coordenadora", "Já mandei o `PRONTO`.", "Avisei a coordenadora, que faz o merge."] {
            assert!(repeats(&started, "mae", "filha", reply, 150.0), "{reply}");
        }
    }

    #[test]
    fn a_start_or_a_question_is_not_a_result() {
        for (text, result) in [("PRONTO relatorio.md", true), ("REVIEW api aprovado", true), ("comecei, vou rodar os testes", false),
            ("parte A pronta, vou para a B", false), ("ainda não terminei, faltam 2 testes", false), ("review começou", false), ("abri o PR para review", false), ("achei dois caminhos prontos, qual uso?", false), ("ANDAMENTO T1 e T2 em paralelo", false)] {
            assert_eq!(tells_result(text), result, "{text}");
        }
    }

    #[test]
    fn a_count_of_zero_failures_is_not_a_failure() {
        for (text, fails) in [("90 testes passaram, 0 falharam", false), ("90 passed; 0 failed", false), ("0 de 90 falharam", false), ("Nenhum teste falhou", false),
            ("nada quebrou", false), ("A build falhou; sigo aguardando a suíte.", true), ("Nenhum teste passou e 3 falharam", true),
            ("Não rodou porque a build falhou", true), ("a build no CI falhou", true), ("não sei por que falhou", true), ("0 ignorados e 3 falharam", true),
            ("a versão 4.0 falhou", true), ("nenhuma build falhou", false), ("no tests failed", false),
            ("Os testes terminaram com erro", true), ("Falha na compilação", true), ("deu erro no deploy", true), ("a suíte acabou com 2 falhas", true), ("a rodada achou 41 falhas", true), ("Falta só o revisor de erros engolidos", false), ("quando dá erro 500, a tela avisa", false),
            ("0 erros", false), ("terminei sem erros nem falhas", false), ("nenhuma falha", false), ("Corrigi o erro da tela", false), ("falha corrigida", false),
            ("no errors", false), ("corrigi o erro, mas a build falhou", true)] {
            assert_eq!(tells_failure(text), fails, "{text}");
        }
    }

    #[test]
    fn only_messages_that_ask_nothing_are_notices() {
        for (text, automatic, declared, notice) in [
            ("[grupo: api] terminei minha parte", false, false, true),
            ("[grupo: vps::api] contrato atualizado", false, false, true),
            ("[grupo: api] alguém sabe a porta do proxy? preciso dela para subir o web", false, false, false),
            ("[grupo: api] publiquei em https://x.dev/p?id=1", false, false, true),
            ("[grupo: api] a develop quebrou no meu merge", false, false, false),
            ("[grupo: api] 90 testes passaram, 0 falharam", false, false, true),
            ("[grupo: api] mesclei o #12, build verde. Contrato atualizado", false, false, true),
            ("[grupo: api] revise o arquivo X e me devolva", false, false, false),
            ("[grupo: api] contrato atualizado, adapta o cliente", false, false, false),
            ("[grupo: api] terminei a rota. Agora o cliente", false, false, false),
            ("[grupo: api] PR aprovado e não mesclem a main até as 18h", false, false, false),
            ("[grupo: api] os testes terminaram com erro", false, false, false),
            ("[grupo: api] publiquei, o erro da tela continua", false, false, false),
            ("[grupo: api] corrigi o erro da tela", false, false, true),
            ("[de: api] build verde", false, true, true),
            ("[de: api] qual porta você usa", false, false, false),
            ("[de: filha-sem-recado] [filha] pronto", true, false, false),
            ("[painel: vigia T1] a sessão está ociosa", false, false, false),
            ("[de fora: ana] faz o deploy", false, false, false),
            ("pode seguir", false, false, false),
        ] { assert_eq!(is_notice("mae-regra", text, automatic, declared), notice, "{text}"); }
    }

    #[test]
    fn a_question_or_a_block_always_wakes() {
        heard("mae-pergunta", "[de: filha] PRONTO relatorio.md");
        refused("mae-pergunta", "[de: filha] PRONTO relatorio.md");
        assert!(!is_notice("mae-pergunta", "[de: filha] [filha] Mandei o relatório.", true, false), "o recado não entrou");
        heard("mae-pergunta", "[de: filha] PRONTO relatorio.md");
        assert!(!is_notice("mae-pergunta", "[de: filha] [filha] O deploy falhou.", true, false), "falha nova não repete o PRONTO");
        assert!(is_notice("mae-pergunta", "[de: filha] [filha] Mandei o relatório.", true, false));
        for text in ["[de: filha] [filha] Feito.\n\nPosso publicar?", "[de: filha] [filha] Feito. **Posso publicar?** O diff está na branch.",
            "[de: filha] [filha] Estou bloqueada: falta a senha."] {
            assert!(!is_notice("mae-pergunta", text, true, false), "{text}");
        }
    }

    #[test]
    fn the_queued_row_says_whether_the_notices_went_in() {
        let carried = Carried { dir: PathBuf::new(), ids: Vec::new(), block: hangar_core::handoff::notices_block(&["[10:00] mesclei".into()]) };
        let (with, without) = (json!({"text": format!("dossiê\n\noi{}\n\nregra", carried.block)}), json!({"text": "oi"}));
        assert!(carried.went_in(Some(&with), false), "recusada depois de gravada, a fila ainda a entrega");
        assert!(!carried.went_in(Some(&without), true), "o id repetido foi aceito pela linha de antes");
        assert!(carried.went_in(None, true) && !carried.went_in(None, false));
    }

    #[test]
    fn a_cut_reply_is_never_a_repeat() {
        heard("mae-corte", "[de: filha] PRONTO relatorio.md");
        assert!(is_notice("mae-corte", "[de: filha] [filha] Mandei o relatório.", true, false));
        assert!(!is_notice("mae-corte", "[de: filha] [filha] Mandei o relatório.\n(cortado; o resto pela tool child_status, offset 8000, answer_key k)", true, false));
    }

    #[test]
    fn held_notices_leave_in_a_turn_or_at_the_deadline() {
        let row: SessionRow = serde_json::from_value(json!({"name": "mae", "provider": "claude", "state": "idle"})).unwrap();
        let item = |at: f64| Held::notice("[grupo: api] x", false, false, &row, at);
        let held = [item(100.0), item(500.0)];
        assert_eq!(flush_for(&held, false, 600.0), None, "parada, espera a próxima mensagem");
        assert_eq!(flush_for(&held, true, 600.0), Some(Flush::Working));
        assert_eq!(flush_for(&held, false, 100.0 + MAX_HELD), Some(Flush::Overdue), "o prazo é o do mais antigo");
        let mut reopened = [item(100.0)];
        reopened[0].since = 5_000.0;
        assert_eq!(flush_for(&reopened, false, 5_001.0), None, "a conversa reaberta espera a primeira mensagem");
        assert_eq!(flush_for(&reopened, false, 5_000.0 + MAX_HELD), Some(Flush::Overdue));
        assert_eq!(flush_for(&[], true, 600.0), None);
    }
}
