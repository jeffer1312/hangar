//! Interface esperada por uma sessão do Hangar, como a bancada abre os competidores, mas fora do runner: nada vai
//! para `runs/` nem para o histórico da estimativa. A sessão trabalha numa cópia da partida com os testes
//! escondidos e o diff da solução ao lado, e só devolve o texto; quem grava o `interface.md` é o gerador.
use std::path::Path;
use std::time::Duration;

use hangar_costs::pricing::{Pricing, custo};

use super::draft::{self, DraftInfo, InterfaceInfo};
use crate::copy;
use crate::driver::{self, BenchEnv, Driver, OpenSpec};
use crate::runner::{self, AgentEnd, Timing};
use crate::suite::{Case, Competitor};
use crate::usage;

/// Pasta, dentro da cópia, com o que a sessão lê e o caso não entrega ao competidor.
const SIDE: &str = "_interface";
const HEADING: &str = "## Interface esperada";
const AGENT_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Resposta típica de uma seção de interface: base da estimativa mínima.
const OUTPUT_TOKENS: i64 = 2_000;

pub(crate) fn prompt() -> String {
    format!(
        "Escreva a seção \"Interface esperada\" de uma tarefa de programação. O código desta pasta é o de antes da tarefa. \
Em {SIDE}/tests/ estão os testes que vão avaliar quem fizer a tarefa e em {SIDE}/solution.patch, a solução de referência.\n\n\
Liste só os nomes que os testes usam e que a tarefa cria ou muda: rotas (método e caminho), campos de entrada e saída, \
funções, classes, componentes, constantes e arquivos, com o arquivo onde cada um fica e o tipo quando o teste depende dele.\n\n\
Não diga o que os testes conferem (valores esperados, regras, mensagens), não copie trechos da solução nem dos testes, \
não cite a pasta {SIDE} e não altere arquivos. Responda só com o markdown, começando por \"{HEADING}\"."
    )
}

/// Estimativa mínima: tudo que a sessão precisa ler, uma vez, mais uma resposta típica, pela tabela de custos.
/// Leitura repetida e cache ficam de fora: o custo real costuma ser maior.
pub(crate) fn minimum_usd(case: &Case, patch_bytes: usize, model: &str, pricing: &Pricing) -> Option<f64> {
    let hidden: u64 = case.hidden.iter().filter_map(|path| std::fs::metadata(case.dir.join("hidden").join(path)).ok()).map(|meta| meta.len()).sum();
    #[allow(clippy::cast_possible_wrap, reason = "tamanho de arquivos de teste, muito abaixo de i64::MAX")]
    let input = ((hidden as usize + patch_bytes + prompt().len()) / 4) as i64;
    pricing.rate_for(model).map(|rate| custo(&rate, input, OUTPUT_TOKENS, 0, 0).iter().sum())
}

/// Média do custo real das interfaces já geradas nesta suíte.
pub(crate) fn previous_mean(suite: &crate::suite::Suite) -> Option<(f64, usize)> {
    let costs: Vec<f64> = super::review::drafts(suite)
        .into_iter()
        .filter_map(|(_, info)| info.ok()?.interface?.cost_usd)
        .collect();
    #[allow(clippy::cast_precision_loss, reason = "poucos rascunhos")]
    (!costs.is_empty()).then(|| (costs.iter().sum::<f64>() / costs.len() as f64, costs.len()))
}

/// Roda a sessão e grava `interface.md` e o custo no `draft.toml`.
///
/// # Errors
///
/// Cópia, abertura, sessão que não termina ou resposta fora do formato.
/// Nome da sessão da interface de um caso: quem interrompe fecha por ele.
pub(crate) fn session_name(case: &Case) -> String {
    format!("bench-iface-{}", crate::record::session_safe(&case.id))
}

#[allow(clippy::too_many_arguments, reason = "um passo só, chamado de um lugar")]
pub(crate) async fn generate<D: Driver>(
    driver: &D,
    clone: &Path,
    case: &Case,
    info: &mut DraftInfo,
    competitor: &Competitor,
    pricing: &Pricing,
    forbidden: &[String],
    work: &Path,
) -> Result<(), String> {
    let copy = copy::prepare(clone, case, &work.join("agent")).await.map_err(|error| error.to_string())?;
    let side = copy.dir.join(SIDE).join("tests");
    std::fs::create_dir_all(&side).map_err(|error| format!("{}: {error}", side.display()))?;
    copy::overlay(&case.dir.join("hidden"), &case.hidden, &copy.dir.join(SIDE).join("tests")).map_err(|error| error.to_string())?;
    let patch = case.solution_patch();
    std::fs::copy(&patch, copy.dir.join(SIDE).join("solution.patch")).map_err(|error| format!("{}: {error}", patch.display()))?;
    let name = session_name(case);
    let cwd = copy.dir.to_string_lossy().into_owned();
    let prompt = prompt();
    let body = driver::open_body(&OpenSpec { name: &name, cwd: &cwd, competitor, env: BenchEnv::Clean, prompt: &prompt });
    let opened = driver.open(body).await.map_err(|error| format!("abertura da sessão: {error}"))?;
    let mut jsonl = opened.jsonl.clone();
    let end = runner::wait(driver, &opened.name, AGENT_TIMEOUT, &Timing::REAL, &mut jsonl).await;
    runner::settle_transcript(driver, &opened.name, &Timing::REAL, &mut jsonl).await;
    let history = driver.history(&opened.name).await;
    let _ = driver.close(&opened.name).await;
    if !matches!(end, AgentEnd::Done) {
        return Err(format!("a sessão não terminou normalmente: {}", end.label()));
    }
    let reply = driver::last_reply(&history.map_err(|error| format!("conversa da sessão: {error}"))?);
    let text = reply.trim();
    let Some(at) = text.find(HEADING) else { return Err(format!("a resposta não traz \"{HEADING}\"")) };
    let text = &text[at..];
    if text.contains(SIDE) {
        return Err(format!("a resposta cita a pasta {SIDE}; rode de novo ou escreva à mão"));
    }
    if let Some(term) = forbidden.iter().find(|term| text.contains(term.as_str())) {
        return Err(format!("a resposta contém {term:?}, proibido por forbidden_in_prompt; rode de novo ou escreva à mão"));
    }
    let file = case.dir.join("interface.md");
    std::fs::write(&file, format!("{text}\n")).map_err(|error| format!("{}: {error}", file.display()))?;
    let cost = match jsonl {
        Some(transcript) => usage::read(competitor.harness, Path::new(&transcript), competitor.engine.is_some(), pricing).map_err(|error| format!("transcript ilegível: {error}")),
        None => Err("a sessão não mostrou o transcript".to_owned()),
    };
    info.interface = Some(match cost {
        Ok(usage) => InterfaceInfo { competitor: competitor.id.clone(), model: usage.effective.model, cost_usd: usage.cost.usd, cost_error: None },
        Err(error) => InterfaceInfo { competitor: competitor.id.clone(), model: None, cost_usd: None, cost_error: Some(error) },
    });
    draft::write_info(&case.dir, info)
}
