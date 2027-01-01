//! A memória da máquina ativa: a configuração do `/api/memory/config` (quem anota, como buscam, a pasta) e a importação
//! das memórias do Claude Code. A página Memória desenha os cartões; aqui ficam o estado confirmado e os pedidos.
/// A equipe de um projeto (rascunho, publicação e quem vê), aberta pela página Memória.
pub(in crate::app::settings) mod team;

use serde::Deserialize;

use super::super::vault::muted;
use super::*;

#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct SummaryFallbackConfig {
    pub(in crate::app::settings) provider: String,
    #[serde(default)]
    pub(in crate::app::settings) model: Option<String>,
}

/// Um modelo do Claude como o servidor oferece. `latest`: apelido que segue a versão mais nova; falso, versão fixa.
#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct ClaudeModel {
    pub(in crate::app::settings) id: String,
    pub(in crate::app::settings) name: String,
    pub(in crate::app::settings) latest: bool,
    #[serde(default)]
    pub(in crate::app::settings) efforts: Vec<String>,
}

/// O modelo e o esforço gravados para um uso do Claude (anotar ou sonhar), com o que dá para escolher.
#[derive(Clone)]
pub(in crate::app::settings) struct ClaudePick {
    pub(in crate::app::settings) models: Vec<ClaudeModel>,
    pub(in crate::app::settings) current: ClaudeModel,
    pub(in crate::app::settings) effort: Option<String>,
    pub(in crate::app::settings) default: &'static str,
}

/// O que muda numa escolha; esforço vazio volta ao padrão do modelo.
pub(in crate::app::settings) struct ClaudeChange {
    pub(in crate::app::settings) model: Option<String>,
    pub(in crate::app::settings) effort: Option<String>,
}

impl ClaudePick {
    /// `None` com servidor antigo, que manda só `id` e `label` e não guarda o esforço.
    pub(in crate::app::settings) fn new(models: &Value, model: &str, effort: Option<&str>, default: &'static str) -> Option<Self> {
        let models: Vec<ClaudeModel> = serde_json::from_value(models.clone()).ok().filter(|m: &Vec<ClaudeModel>| !m.is_empty())?;
        // O que saiu da lista é versão fixa e aceita qualquer nível.
        let current = models.iter().find(|m| m.id == model).cloned().unwrap_or_else(|| ClaudeModel {
            id: model.to_owned(), name: crate::status::model_label(model), latest: false,
            efforts: crate::app::create::choices::CLAUDE_EFFORTS.map(str::to_owned).to_vec(),
        });
        Some(Self { models, current, effort: effort.map(str::to_owned), default })
    }

    /// Trocar o modelo devolve ao padrão o esforço que o novo não aceita.
    pub(in crate::app::settings) fn to_model(&self, model: &ClaudeModel) -> ClaudeChange {
        let lost = self.effort.as_ref().is_some_and(|e| !model.efforts.contains(e));
        ClaudeChange { model: Some(model.id.clone()), effort: lost.then(String::new) }
    }
}

#[derive(Deserialize)]
pub(in crate::app::settings) struct Config {
    pub(in crate::app::settings) enabled: bool,
    pub(in crate::app::settings) summary: Value,
    #[serde(default)]
    summary_model: Option<String>,
    #[serde(default)]
    effective_summary_model: Option<String>,
    #[serde(default)]
    summary_effort: Option<String>,
    #[serde(default)]
    pub(in crate::app::settings) summary_fallback: Option<SummaryFallbackConfig>,
    #[serde(default)]
    effective_summary_fallback_model: Option<String>,
    #[serde(default)]
    summary_models: Value,
    #[serde(default)]
    dream_api_available: bool,
    #[serde(default)]
    openrouter_available: bool,
    #[serde(default)]
    claude_harness_available: Option<bool>,
    #[serde(default)]
    codex_harness_available: Option<bool>,
    #[serde(default)]
    api_available: bool,
    api_id: Option<String>,
    api_label: Option<String>,
    #[serde(default)]
    pub(in crate::app::settings) storage_dir: Option<String>,
    #[serde(default)]
    pub(in crate::app::settings) effective_storage_dir: Option<String>,
    #[serde(default)]
    pub(in crate::app::settings) semantic: bool,
    #[serde(default)]
    pub(in crate::app::settings) semantic_available: bool,
    #[serde(default)]
    pub(in crate::app::settings) first_prompt: bool,
    /// Ausente num servidor anterior à busca a cada mensagem.
    #[serde(default)]
    pub(in crate::app::settings) each_message: Option<bool>,
}

/// A marca de quem anota: um texto curto ou o logo do agente.
#[derive(Clone, Copy)]
pub(in crate::app::settings) enum Mark { Text(&'static str), Provider(&'static str) }

/// Uma escolha de "Quem anota": o modo que vai ao servidor, a marca, o nome, a frase e se dá para escolher agora.
#[derive(Clone)]
pub(in crate::app::settings) struct Summarizer {
    pub(in crate::app::settings) mode: Value,
    pub(in crate::app::settings) mark: Mark,
    pub(in crate::app::settings) name: String,
    pub(in crate::app::settings) detail: String,
    pub(in crate::app::settings) available: bool,
}

/// As escolhas de uma lista do servidor (modelos), com a que vale agora.
pub(in crate::app::settings) struct Choices {
    pub(in crate::app::settings) items: Vec<(String, String)>,
    pub(in crate::app::settings) active: String,
}

impl Choices {
    pub(in crate::app::settings) fn label(&self) -> String {
        self.items.iter().find(|(id, _)| *id == self.active).or(self.items.first()).map(|(_, l)| l.clone()).unwrap_or_default()
    }
}

impl Config {
    /// Quem pode anotar, na ordem do desenho. A API própria e a conta fixa de antes só aparecem quando existem.
    pub(in crate::app::settings) fn summarizers(&self, accounts: &[(String, Value)]) -> Vec<Summarizer> {
        let pick = |mode: Value, mark, name: &str, detail: &str, available| Summarizer { mode, mark, name: tr(name), detail: tr(detail), available };
        let mut list = vec![
            pick(json!("dream_api"), Mark::Text("A\\"), "memory_page_sum_anthropic", "memory_page_sum_anthropic_sub", self.dream_api_available),
            pick(json!("openrouter"), Mark::Text("OR"), "memory_page_sum_openrouter", "memory_page_sum_openrouter_sub", self.openrouter_available),
        ];
        if self.api_available && let Some(label) = self.api_label.as_deref().filter(|l| !l.trim().is_empty())
            && self.api_id.as_ref().is_some_and(|id| !id.is_empty()) {
            list.push(Summarizer { mode: json!("api"), mark: Mark::Text("API"), name: label.to_owned(), detail: tr("memory_page_sum_api_sub"), available: true });
        }
        list.push(pick(json!({"harness": {"provider": "claude"}}), Mark::Provider("claude"), "memory_page_sum_claude", "memory_page_sum_local_sub",
            self.claude_harness_available != Some(false)));
        list.push(pick(json!({"harness": {"provider": "codex"}}), Mark::Provider("codex"), "memory_page_sum_codex", "memory_page_sum_local_sub",
            self.codex_harness_available != Some(false)));
        list.push(pick(json!("session"), Mark::Text("↺"), "memory_page_sum_session", "memory_page_sum_session_sub", true));
        // Conta fixa só de configuração antiga: fica à vista enquanto estiver escolhida.
        if self.summary.get("account").is_some() {
            let name = accounts.iter().find(|(_, mode)| *mode == self.summary).map(|(l, _)| l.clone()).unwrap_or_else(|| tr("memory_page_sum_account"));
            list.push(Summarizer { mode: self.summary.clone(), mark: Mark::Text("@"), name, detail: tr("memory_page_sum_account_sub"), available: true });
        }
        list.push(pick(json!("manual"), Mark::Text("✎"), "memory_page_sum_manual", "memory_page_sum_manual_sub", true));
        list
    }

    /// O pedido que troca quem anota; a API própria leva o id dela.
    pub(in crate::app::settings) fn summary_change(&self, mode: &Value) -> Value {
        let mut change = json!({"enabled": self.enabled, "summary": mode});
        if *mode == "api" { change["api_id"] = json!(self.api_id); }
        change
    }

    /// A lista de modelos do servidor para `bucket`, com o ativo à frente quando ela não o traz.
    fn models(&self, bucket: &str, active: String) -> Choices {
        let mut items: Vec<(String, String)> = self.summary_models.get(bucket).and_then(Value::as_array).map(|items| {
            items.iter().filter_map(|item| {
                let id = item.get("id").and_then(Value::as_str)?;
                let label = match (item.get("name").and_then(Value::as_str), item.get("latest").and_then(Value::as_bool)) {
                    (Some(name), Some(true)) => format!("{name} · {}", tr("memory_page_model_follows")),
                    _ => item.get("label").and_then(Value::as_str).unwrap_or(id).to_owned(),
                };
                Some((id.to_owned(), label))
            }).collect()
        }).unwrap_or_default();
        if !active.is_empty() && !items.iter().any(|(id, _)| *id == active) { items.insert(0, (active.clone(), active.clone())); }
        Choices { items, active }
    }

    /// Modelo e esforço do Claude, quando é ele quem anota pela conta e o servidor guarda os dois.
    pub(in crate::app::settings) fn claude_pick(&self) -> Option<ClaudePick> {
        if self.bucket()? != "claude" { return None; }
        let model = self.effective_summary_model.as_deref().or(self.summary_model.as_deref()).unwrap_or("haiku");
        ClaudePick::new(self.summary_models.get("claude")?, model, self.summary_effort.as_deref(), "haiku")
    }

    pub(in crate::app::settings) fn claude_change(&self, change: ClaudeChange) -> Value {
        let mut body = json!({"enabled": self.enabled, "summary": self.summary});
        if let Some(model) = change.model { body["summary_model"] = json!(model); }
        if let Some(effort) = change.effort { body["summary_effort"] = json!(effort); }
        body
    }

    /// A lista de modelos de quem anota; "Ninguém" e a conta da sessão não têm.
    fn bucket(&self) -> Option<&str> {
        if self.summary == "manual" || self.summary == "session" { return None; }
        Some(match self.summary.as_str() {
            Some(mode @ ("dream_api" | "openrouter" | "api")) => mode,
            _ if self.summary.pointer("/harness/provider").or_else(|| self.summary.pointer("/account/provider")).and_then(Value::as_str) == Some("codex") => "codex",
            _ => "claude",
        })
    }

    pub(in crate::app::settings) fn summary_models(&self) -> Option<Choices> {
        let bucket = self.bucket()?;
        let active = self.effective_summary_model.clone().or_else(|| self.summary_model.clone()).unwrap_or_default();
        Some(self.models(bucket, active)).filter(|c| !c.items.is_empty())
    }

    pub(in crate::app::settings) fn model_change(&self, id: &str) -> Value {
        let mut change = json!({"enabled": self.enabled, "summary": self.summary, "summary_model": id});
        if self.summary == "api" { change["api_id"] = json!(self.api_id); }
        change
    }

    /// Quem anota pela API: o que fazer quando ela falha.
    pub(in crate::app::settings) fn uses_api(&self) -> bool { matches!(self.summary.as_str(), Some("dream_api" | "openrouter" | "api")) }

    /// As reservas: nenhuma e os agentes desta máquina que respondem.
    pub(in crate::app::settings) fn fallbacks(&self) -> Choices {
        let mut items = vec![(String::new(), tr("memory_page_fallback_none"))];
        if self.claude_harness_available != Some(false) { items.push(("claude".into(), tr("memory_page_fallback_claude"))); }
        if self.codex_harness_available != Some(false) { items.push(("codex".into(), tr("memory_page_fallback_codex"))); }
        let active = self.summary_fallback.as_ref().map(|f| f.provider.clone()).unwrap_or_default();
        // A reserva gravada continua valendo com o agente fora do ar: "Não anotar" a esconderia.
        if !active.is_empty() && !items.iter().any(|(id, _)| *id == active) { items.push((active.clone(), tr("claude_provider_unavailable"))); }
        Choices { items, active }
    }

    pub(in crate::app::settings) fn fallback_models(&self) -> Option<Choices> {
        let fallback = self.summary_fallback.as_ref().filter(|f| !f.provider.is_empty())?;
        let bucket = if fallback.provider == "codex" { "codex" } else { "claude" };
        let active = self.effective_summary_fallback_model.clone().or_else(|| fallback.model.clone()).unwrap_or_default();
        Some(self.models(bucket, active)).filter(|c| !c.items.is_empty())
    }

    pub(in crate::app::settings) fn fallback_change(&self, provider: &str, model: Option<&str>) -> Value {
        let mut fallback = json!({"provider": provider});
        if let Some(model) = model { fallback["model"] = json!(model); }
        json!({"enabled": self.enabled, "summary_fallback": fallback})
    }

    /// A pasta que o campo mostra: a escolhida ou, sem escolha, a que vale.
    pub(in crate::app::settings) fn shown_storage(&self) -> String {
        self.storage_dir.clone().filter(|s| !s.trim().is_empty()).or_else(|| self.effective_storage_dir.clone()).unwrap_or_default()
    }
}

#[derive(Clone, Deserialize)]
struct ClaudeGlobalSource {
    source_id: String,
    #[serde(default)]
    account: String,
}

#[derive(Clone, Deserialize)]
pub(in crate::app::settings) struct ClaudeGlobalGroup {
    pub(in crate::app::settings) project_id: String,
    pub(in crate::app::settings) project_label: String,
    pub(in crate::app::settings) total_notes: usize,
    pub(in crate::app::settings) existing_notes: usize,
    sources: Vec<ClaudeGlobalSource>,
}

impl ClaudeGlobalGroup {
    /// As contas do Claude Code de onde vêm as notas, sem repetir; a padrão (`.claude`) fica de fora do nome.
    pub(in crate::app::settings) fn accounts(&self) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for source in &self.sources {
            let name = source.account.trim_start_matches(".claude-").to_owned();
            if !name.is_empty() && source.account != ".claude" && !seen.contains(&name) { seen.push(name); }
        }
        seen
    }
}

#[derive(Deserialize)]
struct ClaudeGlobalSourcesReply {
    groups: Vec<ClaudeGlobalGroup>,
}

#[derive(Deserialize)]
struct ClaudeGlobalProjectResult {
    project_label: String,
    #[serde(default)]
    failed_sources: Vec<String>,
    #[serde(default)]
    skipped_notes: Vec<ClaudeSkippedNote>,
    #[serde(default)]
    error: Option<String>,
}

/// Nota que ficou fora da importação; `reason` é um código curto.
#[derive(Deserialize)]
struct ClaudeSkippedNote {
    /// Pasta de origem; vazia quando quem não abriu foi o lugar no destino.
    #[serde(default)]
    source: String,
    file: String,
    reason: String,
}

const SKIPPED_MAX: usize = 5;

/// "Ficaram de fora: .claude/-home-hangar/a.md (grande demais)."; `None` sem nenhum ou em servidor antigo.
/// Contas diferentes têm arquivos de mesmo nome no mesmo projeto: a pasta de origem diz qual é.
fn skipped_text(projects: &[ClaudeGlobalProjectResult]) -> Option<String> {
    let all: Vec<String> = projects.iter().flat_map(|p| p.skipped_notes.iter().map(move |note| {
        let key = format!("memory_claude_skipped_{}", note.reason);
        let reason = t(&key);
        // Motivo de um servidor mais novo sai como veio.
        let from = if note.source.is_empty() { &p.project_label } else { &note.source };
        format!("{from}/{} ({})", note.file, if reason == key { &note.reason } else { &reason })
    })).collect();
    if all.is_empty() { return None; }
    let mut files = all[..all.len().min(SKIPPED_MAX)].join(", ");
    if all.len() > SKIPPED_MAX {
        files = tr_shared("memory_claude_skipped_more", &[("files", &files), ("n", &(all.len() - SKIPPED_MAX).to_string())]);
    }
    Some(tr_shared("memory_claude_skipped", &[("files", &files)]))
}

/// O mesmo aviso para a importação num lugar só.
pub(super) fn skipped_in(label: &str, reply: &serde_json::Value) -> Option<String> {
    let skipped_notes = serde_json::from_value(reply["skipped_notes"].clone()).unwrap_or_default();
    skipped_text(&[ClaudeGlobalProjectResult { project_label: label.to_owned(), failed_sources: Vec::new(), skipped_notes, error: None }])
}

#[derive(Deserialize)]
struct ClaudeGlobalImportReply {
    imported_notes: usize,
    projects: Vec<ClaudeGlobalProjectResult>,
    #[serde(default)]
    missing_sources: Vec<String>,
}

pub(super) struct Panel {
    owner: WeakEntity<Hangar>,
    api: Api,
    runtime: Arc<Runtime>,
    pub(in crate::app::settings) config: Option<Config>,
    error: Option<String>,
    pub(in crate::app::settings) storage_error: Option<String>,
    /// A última gravação falhou. Fica fora do `error`, que a releitura da volta à página apaga: senão a configuração
    /// recuperada viraria a confirmação de uma gravação que não aconteceu.
    pub(in crate::app::settings) write_failed: bool,
    saving: bool,
    pub(in crate::app::settings) accounts: Vec<(String, Value)>,
    pub(in crate::app::settings) catalog_error: bool,
    pub(in crate::app::settings) storage_input: Entity<InputState>,
    /// Os projetos do Claude Code achados nesta máquina; `None` antes de procurar.
    pub(in crate::app::settings) claude_groups: Option<Vec<ClaudeGlobalGroup>>,
    pub(in crate::app::settings) claude_selected: HashSet<String>,
    pub(in crate::app::settings) claude_busy: bool,
    /// O que a última importação trouxe (ou por que falhou), no lugar da contagem.
    pub(in crate::app::settings) claude_status: Option<String>,
    claude_failed: bool,
    // Muda com o acervo: a consulta feita no anterior não seleciona fontes para o novo.
    claude_epoch: u64,
}

impl Hangar {
    /// O painel da memória da máquina ativa; sem ele (sem conexão, convite, outra credencial), o que aparece no lugar.
    pub(super) fn private_memory_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<Entity<Panel>, AnyElement> {
        let Some(api) = self.api.clone() else {
            return Err(muted(tr("settings_offline")).into_any_element());
        };
        if self.servers.iter().any(|entry| self.is_active_key(&servers::norm(&entry.address)) && (entry.invite || entry.ephemeral)) {
            return Err(div().into_any_element());
        }
        // Troca de conexão descarta também os campos de edição; sair da página, não.
        let connection = self.connection;
        let owner = cx.entity().downgrade();
        let panel = Self::kept_page(&self.settings_ui.memory_page.panel, &connection).unwrap_or_else(|| cx.new(|cx| {
            let mut panel = Panel {
                owner,
                api: api.clone(),
                runtime: self.runtime.clone(),
                config: None,
                error: None,
                storage_error: None,
                write_failed: false,
                saving: false,
                accounts: Vec::new(),
                catalog_error: false,
                storage_input: cx.new(|cx| InputState::new(window, cx)),
                claude_groups: None,
                claude_selected: HashSet::new(),
                claude_busy: false,
                claude_status: None,
                claude_failed: false,
                claude_epoch: 0,
            };
            panel.configure(None, window, cx);
            panel
        }));
        self.settings_ui.memory_page.panel = Some((connection, panel.clone()));
        if std::mem::take(&mut self.settings_ui.memory_page.reread) { panel.update(cx, |panel, cx| panel.reopened(window, cx)); }
        if !panel.read(cx).api.same_credential(&api) {
            return Err(muted(t("memory_beta_failed")).into_any_element());
        }
        Ok(panel)
    }
}

impl Panel {
    /// Ligada em todas as máquinas, pelo que o servidor confirmou; `None` antes da leitura ou com ela falhando.
    pub(super) fn enabled(&self) -> Option<bool> { self.config.as_ref().map(|c| c.enabled) }

    /// Uma leitura ou gravação no ar: o interruptor espera a resposta.
    pub(super) fn busy(&self) -> bool { self.saving }

    /// O erro da última leitura ou gravação, como o painel mostra.
    pub(super) fn failure(&self) -> Option<&str> { self.error.as_deref() }

    /// Liga ou desliga em todas as máquinas, pelo mesmo `configure` do painel.
    pub(super) fn set_enabled(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.configure(Some(json!({"enabled": on})), window, cx);
    }

    /// Volta à página: relê a configuração se a pasta digitada não tem mudança a perder. A importação em curso e o
    /// resultado da última ficam.
    fn reopened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.storage_input.read(cx).value().to_string();
        match self.config.as_ref().map(|config| config.shown_storage() == typed) {
            Some(true) => self.configure(None, window, cx),
            Some(false) => {}
            // A leitura anterior falhou: relê sem trocar o que já está no campo da pasta.
            None => self.send_config(None, typed.is_empty(), window, cx),
        }
    }

    /// Lê (`None`) ou grava a configuração; a página acompanha pelo `busy` e pelo erro.
    pub(super) fn configure(&mut self, body: Option<Value>, window: &mut Window, cx: &mut Context<Self>) { self.send_config(body, true, window, cx); }

    /// `fill_storage` falso: a leitura não troca o texto do campo da pasta.
    fn send_config(&mut self, body: Option<Value>, fill_storage: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        self.storage_error = None;
        let api = self.api.clone();
        let load_accounts = body.is_none();
        let write = body.is_some();
        if write {
            self.write_failed = false;
        }
        let storage_update = body.as_ref().and_then(|v| v.get("storage_dir")).is_some();
        // Trocar modelo ou reserva não apaga a pasta digitada e ainda não salva.
        let refresh_storage = (body.is_none() && fill_storage) || storage_update;
        run(
            &self.runtime,
            async move {
                let path = &["memory", "config"];
                let raw = match body {
                    Some(body) => api.server_send(reqwest::Method::PUT, path, Some(body), 15).await?,
                    None => api.server_read(path, &[], 15).await?,
                };
                serde_json::from_value::<Config>(raw).map_err(|_| Failure::local("invalid_response"))
            },
            window,
            cx,
            move |this, result, window, cx| {
                this.saving = false;
                match result {
                    Ok(config) => {
                        let moved = this.config.as_ref().is_some_and(|old| old.effective_storage_dir != config.effective_storage_dir);
                        let enabled_changed = this.config.as_ref().is_some_and(|old| old.enabled != config.enabled);
                        let semantic_changed = write && this.config.as_ref().is_some_and(|old| old.semantic != config.semantic);
                        // O que se achou no acervo anterior não vale para o novo.
                        if !config.enabled || moved {
                            this.claude_groups = None;
                            this.claude_selected.clear();
                            this.claude_epoch = this.claude_epoch.wrapping_add(1);
                        }
                        if refresh_storage {
                            let shown = config.shown_storage();
                            this.storage_input.update(cx, |input, cx| input.set_value(shown, window, cx));
                        }
                        this.config = Some(config);
                        if moved || enabled_changed || semantic_changed {
                            // O Sonho troca de acervo quando o modo geral muda; o estado da busca pelo sentido vem de `/api/memory/places`.
                            let _ = this.owner.update(cx, |app, cx| {
                                if moved || enabled_changed {
                                    app.settings_ui.memory_epoch = app.settings_ui.memory_epoch.wrapping_add(1);
                                }
                                if semantic_changed && app.settings == Some(Page::Memory) {
                                    app.load_memory_places(cx);
                                }
                                cx.notify();
                            });
                        }
                        if load_accounts {
                            this.load_accounts(window, cx);
                        }
                    }
                    Err(failure) if storage_update && this.config.is_some() && failure.status == Some(400) => {
                        this.write_failed = true;
                        this.storage_error = Some(t("memory_beta_storage_dir_invalid"));
                    }
                    Err(failure) => {
                        this.write_failed |= write;
                        this.config = None;
                        this.error = Some(t(if matches!(failure.status, Some(404 | 405)) { "memory_beta_old" } else { "memory_beta_failed" }));
                    }
                }
            },
        );
        cx.notify();
    }

    fn load_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.catalog_error = false;
        let api = self.api.clone();
        run(
            &self.runtime,
            async move { Ok(futures::join!(api.server_read(&["claude-configs"], &[], 10), api.server_read(&["codex-contas"], &[], 10))) },
            window,
            cx,
            |this, result, _, _| {
                this.accounts.clear();
                let Ok((claude, codex)) = result else {
                    this.catalog_error = true;
                    return;
                };
                this.catalog_error = claude.is_err() || codex.is_err();
                for (provider, name, rows) in [("claude", "Claude", claude), ("codex", "Codex", codex)] {
                    let Ok(Value::Array(rows)) = rows else { continue };
                    for row in rows {
                        let id = if provider == "claude" {
                            row["path"].as_str().and_then(|p| p.rsplit(['/', '\\']).next()).and_then(|p| p.strip_prefix(".claude-"))
                        } else {
                            row["id"].as_str()
                        };
                        let Some(id) = id.filter(|s| !s.is_empty()) else { continue };
                        let label = row["label"].as_str().unwrap_or(id);
                        this.accounts.push((format!("{name} · {label}"), json!({"account":{"provider":provider,"account":id}})));
                    }
                }
            },
        );
    }

    /// Procura uma vez as memórias do Claude Code desta máquina, para a linha dizer quantas achou.
    pub(super) fn ensure_claude_scanned(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.claude_groups.is_some() || self.claude_busy || self.claude_failed || !self.config.as_ref().is_some_and(|c| c.enabled) {
            return;
        }
        self.scan_claude_global(window, cx);
    }

    fn scan_claude_global(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.claude_busy {
            return;
        }
        self.claude_busy = true;
        let api = self.api.clone();
        let epoch = self.claude_epoch;
        run(
            &self.runtime,
            async move {
                let raw = api.server_read(&["memory", "claude", "sources"], &[], 30).await?;
                serde_json::from_value::<ClaudeGlobalSourcesReply>(raw).map_err(|_| Failure::local("invalid_response"))
            },
            window,
            cx,
            move |this, result, _, cx| {
                this.claude_busy = false;
                if this.claude_epoch != epoch {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(reply) => {
                        this.claude_selected = reply.groups.iter().map(|g| g.project_id.clone()).collect();
                        this.claude_groups = Some(reply.groups);
                    }
                    Err(_) => {
                        this.claude_failed = true;
                        this.claude_status = Some(t("memory_beta_failed"));
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    /// Procura de novo (o botão depois de uma falha).
    pub(super) fn rescan_claude(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.claude_failed, self.claude_status, self.claude_groups) = (false, None, None);
        self.scan_claude_global(window, cx);
    }

    pub(super) fn toggle_claude(&mut self, project: &str, on: bool, cx: &mut Context<Self>) {
        if on { self.claude_selected.insert(project.to_owned()); } else { self.claude_selected.remove(project); }
        cx.notify();
    }

    /// Importa os projetos marcados; `done` recebe quantas notas entraram.
    pub(super) fn import_claude_global(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Com a troca de acervo pendente, a seleção ainda pode ser a do anterior.
        if self.claude_busy || self.saving {
            return;
        }
        let Some(groups) = &self.claude_groups else { return };
        let picked: Vec<&ClaudeGlobalGroup> = groups.iter().filter(|g| self.claude_selected.contains(&g.project_id)).collect();
        let sources: Vec<String> = picked.iter().flat_map(|g| g.sources.iter().map(|s| s.source_id.clone())).collect();
        if sources.is_empty() {
            return;
        }
        let expected = picked.len();
        self.claude_busy = true;
        self.claude_status = None;
        let api = self.api.clone();
        let owner = self.owner.clone();
        run(
            &self.runtime,
            async move {
                let raw = api.server_send(reqwest::Method::POST, &["memory", "claude", "import"], Some(json!({ "sources": sources })), 120).await?;
                serde_json::from_value::<ClaudeGlobalImportReply>(raw).map_err(|_| Failure::local("invalid_response"))
            },
            window,
            cx,
            move |this, result, window, cx| {
                this.claude_busy = false;
                match result {
                    Ok(reply) => {
                        let unread: Vec<&ClaudeGlobalProjectResult> = reply.projects.iter().filter(|p| !p.failed_sources.is_empty()).collect();
                        let failed: Vec<&str> = reply.projects.iter().filter(|p| p.error.is_some()).map(|p| p.project_label.as_str()).collect();
                        let skipped = skipped_text(&reply.projects);
                        let mut parts = Vec::new();
                        if reply.imported_notes > 0 {
                            parts.push(tr("memory_page_claude_imported").replace("{n}", &reply.imported_notes.to_string()));
                        } else if unread.is_empty() && failed.is_empty() && skipped.is_none()
                            // Com pasta sumida fica só o aviso dela: a seleção não veio inteira.
                            && reply.missing_sources.is_empty()
                        {
                            // Servidor anterior omite o projeto que falhou na leitura: não é duplicata.
                            parts.push(if reply.projects.len() < expected { t("memory_beta_claude_global_unreadable") } else { t("memory_beta_claude_global_none_new") });
                        }
                        if !unread.is_empty() {
                            let count: usize = unread.iter().map(|p| p.failed_sources.len()).sum();
                            let labels: Vec<&str> = unread.iter().map(|p| p.project_label.as_str()).collect();
                            parts.push(tr_shared("memory_beta_claude_global_failed_sources", &[("count", &count.to_string()), ("projects", &labels.join(", "))]));
                        }
                        parts.extend(skipped);
                        if !reply.missing_sources.is_empty() {
                            parts.push(tr_shared("memory_beta_claude_global_missing_sources", &[("count", &reply.missing_sources.len().to_string())]));
                        }
                        if !failed.is_empty() {
                            parts.push(tr_shared("memory_beta_claude_global_failed_projects", &[("projects", &failed.join(", "))]));
                        }
                        this.claude_status = Some(parts.join(" "));
                        // Relê as contagens: o que entrou agora já está aqui.
                        this.claude_groups = None;
                        this.claude_selected.clear();
                        this.scan_claude_global(window, cx);
                        let imported = reply.imported_notes;
                        window.on_next_frame(move |_, cx| {
                            let _ = owner.update(cx, |app, cx| app.memory_claude_imported(imported, cx));
                        });
                    }
                    Err(_) => this.claude_status = Some(t("memory_beta_failed")),
                }
                cx.notify();
            },
        );
        cx.notify();
    }
}

fn t(key: &str) -> String {
    tr_shared(key, &[])
}

#[cfg(test)]
mod tests {
    use super::{ClaudeGlobalProjectResult, ClaudePick, skipped_text};
    use serde_json::json;

    #[test]
    fn the_files_left_out_come_with_the_reason_and_stop_at_five() {
        crate::i18n::english_in_this_thread(false);
        let project = |skipped| vec![serde_json::from_value::<ClaudeGlobalProjectResult>(
            json!({"project_label": "hangar", "skipped_notes": skipped})).unwrap()];
        assert_eq!(skipped_text(&project(json!([]))), None);
        let text = skipped_text(&project(json!([{"file": "a.md", "reason": "too_large"}, {"file": "b.md", "reason": "novo"}]))).unwrap();
        assert!(text.contains("hangar/a.md (") && !text.contains("too_large") && text.contains("hangar/b.md (novo)"), "{text}");
        let text = skipped_text(&project(json!([{"source": ".claude/x", "file": "a.md", "reason": "io"}, {"source": ".claude-2/x", "file": "a.md", "reason": "io"},
            {"source": "", "file": "Regra", "reason": "destination_unreadable"}]))).unwrap();
        assert!([".claude/x/a.md (", ".claude-2/x/a.md (", "hangar/Regra ("].iter().all(|name| text.contains(name)) && !text.contains("hangar/a.md"), "{text}");
        let many: Vec<_> = (0..7).map(|n| json!({"file": format!("{n}.md"), "reason": "io"})).collect();
        let text = skipped_text(&project(json!(many))).unwrap();
        assert!(text.contains("4.md") && !text.contains("5.md"), "{text}");
    }

    #[test]
    fn the_claude_choice_needs_versions_from_the_server_and_drops_an_effort_the_model_lacks() {
        assert!(ClaudePick::new(&json!([{"id": "haiku", "label": "Haiku"}]), "haiku", None, "haiku").is_none());

        let models = json!([
            {"id": "sonnet", "name": "Sonnet 5.6", "label": "x", "latest": true, "efforts": ["low", "high"]},
            {"id": "claude-haiku-4-5", "name": "Haiku 4.5", "label": "x", "latest": false, "efforts": []},
        ]);
        let pick = ClaudePick::new(&models, "sonnet", Some("high"), "sonnet").unwrap();
        assert_eq!(pick.current.name, "Sonnet 5.6");
        assert_eq!(pick.to_model(&pick.models[0]).effort, None);
        let change = pick.to_model(&pick.models[1]);
        assert_eq!((change.model.as_deref(), change.effort.as_deref()), (Some("claude-haiku-4-5"), Some("")));

        let gone = ClaudePick::new(&models, "claude-opus-4-1", None, "sonnet").unwrap();
        assert_eq!((gone.current.name.as_str(), gone.current.latest), ("Opus 4.1", false));
    }
}
