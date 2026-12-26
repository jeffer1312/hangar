//! `GET /api/agent-models`: os modelos que cada conta dos agentes oferece. A resposta sai da memória; o que falta ou
//! venceu é lido por trás, uma leitura por conta. Somente do dono (`gate` + `not_owner`), nunca na porta 8766.
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use hangar_api::agent_models::{AgentAccount, AgentModel, AgentModels, AgentPending};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, watch};

use crate::accounts::credentials::{Listed, Origin, listed_ids};
use crate::accounts::{AccountService, antigravity, quotas};
use crate::provider_models::ModelError;
use crate::routes::{AppState, gate};
use crate::session_write::{detail_body, json_response, not_owner};

/// Os catálogos do Claude, Codex, Pi e omp já têm cache próprio: reler aqui quase sempre só confere o deles.
const FRESH: Duration = Duration::from_secs(60);
/// O `agy models` sobe um processo a cada leitura, e a do OpenCode sobe o serviço dele quando está parado.
const FRESH_SPAWN: Duration = Duration::from_secs(600);
const RETRY: Duration = Duration::from_secs(60);
const MAX_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone)]
enum Reader {
    Cli(&'static str, PathBuf),
    Catalog(&'static str),
    Antigravity(String),
    OpenCode,
}

impl Reader {
    fn fresh_for(&self) -> Duration {
        if matches!(self, Self::Antigravity(_) | Self::OpenCode) { FRESH_SPAWN } else { FRESH }
    }

    async fn read(self, st: &Arc<AppState>) -> Result<Vec<Value>, String> {
        match self {
            // A vaga é da própria leitura: o catálogo recusa em vez de esperar, e quem limita aqui é `Store::slots`.
            Self::Cli(provider, home) => st.dictation_models.get(&st.accounts, &Semaphore::new(1), provider, &home, false).await
                .map(|(models, _)| models).map_err(str::to_owned),
            Self::Catalog(provider) => crate::provider_models::catalog(provider).await.map_err(|error| code_of(&error)),
            Self::Antigravity(id) => crate::provider_models::antigravity_catalog(st, Some(&id)).await
                .map(|catalog| catalog["models"].as_array().cloned().unwrap_or_default()).map_err(|error| code_of(&error)),
            Self::OpenCode => match crate::provider_models::opencode_catalog(st).await {
                // O serviço que acabou de subir pode responder vazio: publicada, a lista vazia valeria até a próxima leitura.
                Ok(catalog) => catalog["models"].as_array().filter(|models| !models.is_empty()).cloned().ok_or_else(|| "opencode_models_empty".to_owned()),
                // O Hangar só abre sessão no OpenCode 2: na versão anterior não há o que listar, e não é falha.
                Err(error) if code_of(&error) == "opencode_old_version" => Ok(vec![]),
                Err(error) => Err(code_of(&error)),
            },
        }
    }
}

fn code_of(error: &ModelError) -> String {
    error.detail["code"].as_str().unwrap_or("agent_models_failed").to_owned()
}

struct Cell {
    at: Instant,
    models: Vec<Value>,
    error: Option<String>,
}

pub struct Store {
    cells: Mutex<HashMap<String, Cell>>,
    reading: Mutex<HashSet<String>>,
    done: watch::Sender<()>,
    slots: Semaphore,
}

impl Default for Store {
    fn default() -> Self {
        Self { cells: Mutex::default(), reading: Mutex::default(), done: watch::Sender::new(()), slots: Semaphore::new(3) }
    }
}

/// A leitura em voo de uma conta; largada (fim, erro ou pânico), libera a próxima e avisa quem espera.
struct Claim { store: Arc<Store>, key: String }

impl Drop for Claim {
    fn drop(&mut self) {
        self.store.reading.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        self.store.done.send_replace(());
    }
}

impl Store {
    fn cells(&self) -> MutexGuard<'_, HashMap<String, Cell>> { self.cells.lock().unwrap_or_else(|e| e.into_inner()) }

    fn due(&self, key: &str, fresh_for: Duration) -> bool {
        self.cells().get(key).is_none_or(|cell| cell.at.elapsed() >= if cell.error.is_some() { RETRY } else { fresh_for })
    }

    fn claim(self: &Arc<Self>, key: &str) -> Option<Claim> {
        self.reading.lock().unwrap_or_else(|e| e.into_inner()).insert(key.to_owned())
            .then(|| Claim { store: self.clone(), key: key.to_owned() })
    }

    /// Falha conserva a última lista que veio.
    fn publish(&self, key: &str, read: Result<Vec<Value>, String>) {
        let mut cells = self.cells();
        let cell = cells.entry(key.to_owned()).or_insert_with(|| Cell { at: Instant::now(), models: vec![], error: None });
        cell.at = Instant::now();
        match read {
            Ok(models) => (cell.models, cell.error) = (models, None),
            Err(code) => cell.error = Some(code),
        }
    }

    fn renew(self: &Arc<Self>, st: &Arc<AppState>, key: &str, reader: &Reader) {
        if !self.due(key, reader.fresh_for()) { return; }
        let Some(claim) = self.claim(key) else { return };
        let (st, reader) = (st.clone(), reader.clone());
        tokio::spawn(async move {
            let _slot = claim.store.slots.acquire().await;
            let read = reader.read(&st).await;
            if let Err(code) = &read { tracing::warn!(code, account = claim.key, "modelos da conta não lidos; vale a última lista"); }
            claim.store.publish(&claim.key, read);
        });
    }
}

/// Uma conta da máquina e de onde vêm os modelos dela.
struct Source {
    row: AgentAccount,
    /// `None`: `row.models` já veio pronto do arquivo do agente.
    read: Option<(String, Reader)>,
}

/// As contas dos agentes instalados, e o que não deu para listar.
fn sources(service: &AccountService, config: &quotas::other::Config) -> (Vec<Source>, Vec<AgentPending>) {
    let agents = crate::placement::facts::installed_agents(&service.env);
    let installed = |agent: &str| agents.contains(&agent);
    let (listed, problems) = listed_ids(service, config);
    let mut failed: Vec<AgentPending> = problems.into_iter()
        .map(|(provider, code)| AgentPending { provider: provider.as_str().into(), label: provider.as_str().into(), code: Some(code.into()) }).collect();
    let name = |id: &str, natural: &Value| config.aliases.get(id).unwrap_or(natural).as_str().unwrap_or_default().to_owned();
    let mut out: Vec<Source> = listed.into_iter().filter_map(|Listed { id, natural, origin }| {
        let label = name(&id, &natural);
        let (provider, account, reader) = match origin {
            Origin::Claude(row, account) => ("claude", row["path"].as_str()?.to_owned(), Reader::Cli("claude", account.home)),
            Origin::Codex(account) => ("codex", account.id, Reader::Cli("codex", account.home)),
            Origin::Antigravity(account) => {
                let conta = antigravity::id_of(&account);
                ("antigravity", conta.clone(), Reader::Antigravity(conta))
            }
            _ => return None,
        };
        installed(provider).then(|| Source {
            row: AgentAccount { provider: provider.into(), account: Some(account), label, credential: Some(id.clone()), ..Default::default() },
            read: Some((id, reader)),
        })
    }).collect();
    if installed("kimi") {
        let table = config.kimi_text.as_deref().and_then(|text| text.parse().ok());
        match crate::provider_models::kimi_catalog(&service.env.home) {
            Some(catalog) => out.extend(by_provider("kimi", catalog["models"].as_array().map(Vec::as_slice).unwrap_or_default()).into_iter()
                .flat_map(|row| kimi_accounts(table.as_ref(), row)).map(|mut row| {
                    row.label = name(row.credential.as_deref().unwrap_or_default(), &json!(row.label));
                    Source { row, read: None }
                })),
            None if crate::provider_models::kimi_unreadable(&service.env.home) =>
                failed.push(AgentPending { provider: "kimi".into(), label: "kimi".into(), code: Some("kimi_config_invalid".into()) }),
            None => {}
        }
    }
    for (provider, reader) in [("pi", Reader::Catalog("pi")), ("omp", Reader::Catalog("omp")), ("opencode", Reader::OpenCode)].into_iter().filter(|(cli, _)| installed(cli)) {
        out.push(Source {
            row: AgentAccount { provider: provider.into(), label: provider.into(), ..Default::default() },
            read: Some((provider.into(), reader)),
        });
    }
    (out, failed)
}

/// A conta do Kimi é o provedor do `config.toml`, que nem sempre é o começo do alias (`managed:kimi-code` em `kimi-code/k3`).
fn kimi_accounts(table: Option<&toml::Table>, row: AgentAccount) -> Vec<AgentAccount> {
    let mut out: Vec<AgentAccount> = vec![];
    for model in &row.models {
        let id = table.and_then(|table| hangar_limit_switch::kimi_provider_for_alias(table, &model.id))
            .unwrap_or_else(|| format!("kimi:{}", row.label));
        match out.iter_mut().find(|known| known.credential.as_ref() == Some(&id)) {
            Some(known) => known.models.push(model.clone()),
            None => out.push(AgentAccount { credential: Some(id), models: vec![model.clone()], ..row.clone() }),
        }
    }
    out
}

/// Kimi, Pi, omp e OpenCode não têm conta: cada provedor configurado neles é uma linha.
fn by_provider(agent: &str, models: &[Value]) -> Vec<AgentAccount> {
    let mut out: Vec<(&str, AgentAccount)> = vec![];
    for model in models {
        // O id do OpenCode já vem `provedor/modelo`.
        let provider = model["provider"].as_str().or_else(|| model["id"].as_str()?.split_once('/').map(|(provider, _)| provider)).unwrap_or_default();
        let at = out.iter().position(|(id, _)| *id == provider).unwrap_or_else(|| {
            // Só o OpenCode diz o nome de exibição do provedor.
            let label = model["offer"]["provider_name"].as_str().filter(|name| !name.is_empty()).unwrap_or(provider);
            out.push((provider, AgentAccount { provider: agent.into(), label: label.into(), ..Default::default() }));
            out.len() - 1
        });
        out[at].1.models.push(model_row(agent, model));
    }
    // Nome repetido, ou igual ao de outro já com o id: o id diz qual é qual.
    let with_id = |(id, row): &(&str, AgentAccount)| format!("{} · {id}", row.label);
    let taken: Vec<String> = out.iter().map(|(_, row)| row.label.clone()).chain(out.iter().map(with_id)).collect();
    out.into_iter().map(|mut entry| {
        if taken.iter().filter(|name| **name == entry.1.label).count() > 1 { entry.1.label = with_id(&entry); }
        entry.1
    }).collect()
}

fn model_row(agent: &str, model: &Value) -> AgentModel {
    let own = model["id"].as_str().unwrap_or_default();
    let id = match agent {
        "kimi" => model["alias"].as_str().unwrap_or(own).to_owned(),
        // O mesmo id se repete entre provedores do Pi e do omp.
        "pi" | "omp" => format!("{}/{own}", model["provider"].as_str().unwrap_or_default()),
        _ => own.to_owned(),
    };
    AgentModel {
        name: model["name"].as_str().filter(|name| !name.is_empty()).unwrap_or(own).to_owned(),
        efforts: model["efforts"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
        offer: serde_json::from_value(model["offer"].clone()).unwrap_or_default(),
        id,
    }
}

/// As linhas de uma conta a partir do que o catálogo dela devolveu.
fn rows(row: &AgentAccount, models: &[Value]) -> Vec<AgentAccount> {
    if matches!(row.provider.as_str(), "pi" | "omp" | "opencode") { return by_provider(&row.provider, models); }
    // O seletor do Claude repete o id nas versões antigas: escolher a segunda abriria a primeira.
    let mut seen = HashSet::new();
    let models: Vec<AgentModel> = models.iter().map(|model| model_row(&row.provider, model))
        .filter(|model| !model.id.is_empty() && model.id != "default" && seen.insert(model.id.clone())).collect();
    if models.is_empty() { vec![] } else { vec![AgentAccount { models, ..row.clone() }] }
}

/// Os modelos de todas as contas. `wait` espera só a primeira leitura de cada uma; lista vencida sai como está.
pub async fn collect(st: &Arc<AppState>, wait: Duration) -> Result<AgentModels, tokio::task::JoinError> {
    let service = st.accounts.clone();
    let ((sources, failed), config) = tokio::task::spawn_blocking(move || {
        let config = quotas::other::load(&service.env);
        (sources(&service, &config), Arc::new(config))
    }).await?;
    let store = &st.agent_models;
    let keys: Vec<&(String, Reader)> = sources.iter().filter_map(|source| source.read.as_ref()).collect();
    store.cells().retain(|key, _| keys.iter().any(|(known, _)| known == key));
    let mut done = store.done.subscribe();
    for (key, reader) in &keys { store.renew(st, key, reader); }
    let ready = || { let cells = store.cells(); keys.iter().all(|(key, _)| cells.contains_key(key)) };
    // Prazo estourado não é erro: quem falta sai em `loading`.
    let _in_time = tokio::time::timeout(wait.min(MAX_WAIT), async { while !ready() && done.changed().await.is_ok() {} }).await.is_ok();

    let mut out = AgentModels { failed, ..Default::default() };
    {
        let cells = store.cells();
        for source in &sources {
            let Some((key, _)) = &source.read else { out.agents.push(source.row.clone()); continue };
            let pending = |code| AgentPending { provider: source.row.provider.clone(), label: source.row.label.clone(), code };
            let Some(cell) = cells.get(key) else { out.loading.push(pending(None)); continue };
            if let Some(code) = &cell.error { out.failed.push(pending(Some(code.clone()))); }
            out.agents.extend(rows(&source.row, &cell.models));
        }
    }
    match st.accounts.quotas_with(None, false, true, Some(config)).await {
        Ok(quotas) => for row in &mut out.agents {
            row.used_pct = quotas.as_array().into_iter().flatten().find(|quota| row.credential.as_deref().is_some_and(|id| quota["id"] == id))
                .and_then(|quota| hangar_quota_priority::general_usage(quota["janelas"].as_array()?, quotas::now()));
        },
        Err(error) => tracing::warn!(code = error.code, "uso das contas indisponível; os modelos saem sem ele"),
    }
    Ok(out)
}

/// Handler de `GET /api/agent-models?wait_ms=N`.
pub async fn list(State(state): State<Arc<AppState>>, ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request) -> Response {
    match gate(&state, peer, &request).await {
        Ok((_, true)) => {}
        Ok((_, false)) => return not_owner(&state, peer, request).await,
        Err(error) => return crate::auth::unavailable(error),
    }
    let wait = form_urlencoded::parse(request.uri().query().unwrap_or("").as_bytes())
        .find(|(key, _)| key == "wait_ms").and_then(|(_, value)| value.parse().ok()).unwrap_or(0);
    match collect(&state, Duration::from_millis(wait)).await {
        Ok(models) => json_response(StatusCode::OK, json!(models)),
        Err(error) => {
            tracing::warn!(code = "agent_models_unavailable", error = &error as &dyn std::error::Error, "leitura das contas dos agentes interrompida");
            json_response(StatusCode::SERVICE_UNAVAILABLE, detail_body("agent_models_unavailable", "não foi possível listar os modelos dos agentes", json!({})))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(provider: &str) -> AgentAccount {
        AgentAccount { provider: provider.into(), account: Some("casa".into()), label: "casa".into(), ..Default::default() }
    }

    #[test]
    fn claude_keeps_the_first_of_each_id_and_drops_the_default_entry() {
        let models = [json!({"id": "default", "name": "Padrão"}), json!({"id": "opus", "name": "Opus novo"}), json!({"id": "opus", "name": "Opus antigo"})];
        let rows = rows(&account("claude"), &models);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].account.as_deref(), Some("casa"));
        assert_eq!(rows[0].models.iter().map(|m| (m.id.as_str(), m.name.as_str())).collect::<Vec<_>>(), [("opus", "Opus novo")]);
    }

    #[test]
    fn pi_has_one_row_per_provider_and_the_id_names_it() {
        let models = [json!({"provider": "a", "id": "m"}), json!({"provider": "b", "id": "m"}), json!({"provider": "a", "id": "n"})];
        let rows = rows(&account("pi"), &models);
        let ids: Vec<Vec<&str>> = rows.iter().map(|row| row.models.iter().map(|m| m.id.as_str()).collect()).collect();
        assert_eq!(ids, [vec!["a/m", "a/n"], vec!["b/m"]]);
        assert!(rows.iter().all(|row| row.account.is_none()));
    }

    #[test]
    fn opencode_has_one_row_per_provider_and_opens_by_the_whole_id() {
        let models = [json!({"id": "openai/gpt-x", "name": "GPT X", "efforts": ["high"]}), json!({"id": "router/meta/small", "name": "Small"}), json!({"id": "openai/gpt-y"})];
        let rows = rows(&account("opencode"), &models);
        let ids: Vec<(&str, Vec<&str>)> = rows.iter().map(|row| (row.label.as_str(), row.models.iter().map(|m| m.id.as_str()).collect())).collect();
        assert_eq!(ids, [("openai", vec!["openai/gpt-x", "openai/gpt-y"]), ("router", vec!["router/meta/small"])]);
        assert!(rows.iter().all(|row| row.account.is_none()));
    }

    #[test]
    fn opencode_rows_show_the_provider_name_and_the_id_only_when_it_repeats() {
        let model = |id: &str, name: &str| json!({"id": id, "offer": {"provider": id.split('/').next(), "provider_name": name, "same": "m"}});
        let rows = rows(&account("opencode"), &[model("venice/m", "Venice AI"), model("a/m", "Igual"), model("b/m", "Igual"), model("c/m", "Igual · a")]);
        assert_eq!(rows.iter().map(|row| (row.label.as_str(), row.models[0].id.as_str())).collect::<Vec<_>>(),
            [("Venice AI", "venice/m"), ("Igual · a", "a/m"), ("Igual · b", "b/m"), ("Igual · a · c", "c/m")]);
    }

    #[test]
    fn kimi_opens_by_the_alias() {
        let rows = by_provider("kimi", &[json!({"alias": "casa/k", "provider": "casa", "id": "k-longo", "name": "K", "efforts": ["high"]})]);
        assert_eq!((rows[0].models[0].id.as_str(), rows[0].models[0].name.as_str(), rows[0].models[0].efforts.len()), ("casa/k", "K", 1));
    }

    #[test]
    fn kimi_credential_is_the_provider_of_the_config() {
        let table: toml::Table = "[models.\"casa/k\"]\nprovider = \"managed:casa\"\n[models.\"casa/n\"]\nprovider = \"casa\"\n".parse().unwrap();
        let row = by_provider("kimi", &[json!({"alias": "casa/k", "provider": "casa", "id": "k"}), json!({"alias": "casa/n", "provider": "casa", "id": "n"})]).remove(0);
        let accounts = |table| kimi_accounts(table, row.clone()).into_iter().map(|a| (a.credential.unwrap(), a.models.len())).collect::<Vec<_>>();
        assert_eq!(accounts(Some(&table)), [("kimi:managed:casa".to_owned(), 1), ("kimi:casa".to_owned(), 1)]);
        assert_eq!(accounts(None), [("kimi:casa".to_owned(), 2)]);
    }

    #[test]
    fn kimi_without_models_is_not_a_failure() {
        let home = tempfile::tempdir().unwrap();
        let unreadable = || crate::provider_models::kimi_unreadable(home.path());
        assert!(!unreadable(), "instalado e nunca configurado");
        std::fs::create_dir(home.path().join(".kimi-code")).unwrap();
        let config = home.path().join(".kimi-code/config.toml");
        std::fs::write(&config, "[models]\n").unwrap();
        assert!(!unreadable(), "sem modelo");
        std::fs::write(&config, "[models").unwrap();
        assert!(unreadable());
    }

    #[test]
    fn a_failed_read_keeps_the_last_list_and_a_second_reader_waits_its_turn() {
        let store = Arc::new(Store::default());
        assert!(store.due("claude:/a", FRESH));
        store.publish("claude:/a", Ok(vec![json!({"id": "opus"})]));
        assert!(!store.due("claude:/a", FRESH));
        store.publish("claude:/a", Err("dictation_catalog_unavailable".into()));
        let cells = store.cells();
        assert_eq!((cells["claude:/a"].models.len(), cells["claude:/a"].error.as_deref()), (1, Some("dictation_catalog_unavailable")));
        drop(cells);

        let claim = store.claim("claude:/a").expect("livre");
        assert!(store.claim("claude:/a").is_none());
        drop(claim);
        assert!(store.claim("claude:/a").is_some());
    }
}
