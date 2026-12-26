//! Fatos do estado: a leitura do plugin no `plugin::Store` do Rust (`plugin_reading`).
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

/// `vivo` no Python: long-poll aberto ou batida há menos disto (`ESPERA_S + 10`).
pub const ALIVE: Duration = Duration::from_secs(35);
/// Estado anunciado pelo plugin sem long-poll aberto (`VALIDADE_ESTADO_S`).
pub const PLUGIN_STATE: Duration = Duration::from_secs(90);
/// Releitura do retrato: abaixo dos 30 s em que o interesse vence no Python.
pub const SNAPSHOT_REFRESH: Duration = Duration::from_secs(25);
/// `problema` do estado quando o retrato não veio: fica o último valor, nunca estado inventado.
pub const UNAVAILABLE: &str = "state_facts_unavailable";

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PluginState { pub state: String, pub reason: Option<String>, pub age_ms: u64 }

/// Leitura do Store compartilhado; o vínculo vem do dono, nunca do pedido ou do poll.
#[derive(Clone, Debug, Deserialize)]
pub struct PluginFacts {
    pub plugin_state: Option<PluginState>,
    pub waiter_open: bool,
    pub heartbeat_age_ms: Option<u64>,
    pub questions: Vec<Value>,
    pub suggestion: String,
}

impl PluginFacts {
    pub fn alive(&self) -> bool {
        self.waiter_open || self.heartbeat_age_ms.is_some_and(|age| Duration::from_millis(age) < ALIVE)
    }

    /// Plugin vivo segura o último estado sem prazo: entre um `/pull` e o seguinte o long-poll fica fechado por
    /// um instante, e um `idle` antigo sumir ali deixa a tela valer.
    pub fn state(&self) -> Option<String> {
        self.plugin_state.as_ref().filter(|state| self.alive() || Duration::from_millis(state.age_ms) <= PLUGIN_STATE)
            .map(|state| state.state.clone())
    }

    /// Há quanto tempo o plugin mandou o estado que `state` devolve.
    pub fn state_age(&self) -> Option<Duration> {
        self.plugin_state.as_ref().filter(|state| self.alive() || Duration::from_millis(state.age_ms) <= PLUGIN_STATE)
            .map(|state| Duration::from_millis(state.age_ms))
    }
}

pub fn plugin_surfaces(questions: &[Value]) -> Result<(Option<&Value>, Option<&Value>), String> {
    let (mut selector, mut form) = (None, None);
    for question in questions {
        let id = question["id"].as_str().filter(|id| !id.is_empty()).ok_or("plugin_question_invalid")?;
        question["interaction_id"].as_str().filter(|id| !id.is_empty()).ok_or("plugin_question_invalid")?;
        // Permissões seguradas juntas saem uma de cada vez, na ordem estável do Store: respondida a primeira,
        // a seguinte aparece (o app faz tudo, nada fica para o terminal).
        if id.starts_with("perm:") {
            selector.get_or_insert(question);
            continue;
        }
        if question["questions"].as_array().is_none_or(Vec::is_empty) { return Err("plugin_question_invalid".into()); }
        // Formulários também: o Claude Code roda juntas as chamadas do turno, e o terminal as mostra na ordem.
        form.get_or_insert(question);
    }
    Ok((selector, form))
}

/// As superfícies são independentes: erro no seletor não retira o formulário confirmado.
pub fn project_plugin_state(state: &mut hangar_api::state::StateEvent, questions: &[Value]) -> Result<(), String> {
    let (selectors, forms): (Vec<_>, Vec<_>) = questions.iter().cloned()
        .partition(|question| question["id"].as_str().is_some_and(|id| id.starts_with("perm:")));
    let mut error = None;
    match plugin_surfaces(&forms) {
        Ok((_, Some(question))) => {
            if state.codex_question.as_ref().is_some_and(|current| current.get("interaction_id") != question.get("interaction_id")) {
                error = Some("erro_interacao_indisponivel".to_owned());
            } else {
                let mut payload = question.as_object().cloned().ok_or("plugin_question_invalid")?;
                if forms.len() > 1 { payload.insert("more_after".into(), json!(forms.len() - 1)); }
                payload.insert("request_id".into(), question["id"].clone());
                payload.insert("provider".into(), json!("claude"));
                state.codex_question = Some(payload);
                state.state = "awaiting_input".into();
            }
        }
        Err(code) => error = Some(code),
        _ => {},
    }
    match plugin_surfaces(&selectors) {
        Ok((Some(question), _)) => {
            let shown = hangar_core::terminal_state::held_question(question).ok_or("plugin_question_invalid")?;
            if state.interaction_id.as_deref().is_some_and(|id| Some(id) != question["interaction_id"].as_str())
                || state.question.is_some() && (state.question != shown.question || state.options.as_ref() != Some(&shown.options)) {
                error = Some("erro_interacao_indisponivel".into());
            } else {
                state.state = "awaiting_input".into();
                state.label = None;
                state.question = shown.question;
                state.options = Some(shown.options);
                state.interaction_id = question["interaction_id"].as_str().map(str::to_owned);
            }
        }
        Err(code) => error = Some(code),
        _ => {},
    }
    error.map_or(Ok(()), Err)
}

pub fn preserve_cards(state: &mut hangar_api::state::StateEvent, previous: &hangar_api::state::StateEvent) {
    if state.codex_question.is_none() { state.codex_question = previous.codex_question.clone(); }
    if state.interaction_id.is_none() && previous.interaction_id.is_some() {
        state.interaction_id = previous.interaction_id.clone();
        state.question = previous.question.clone();
        state.options = previous.options.clone();
        state.claude_plan_pending = previous.claude_plan_pending.clone();
    }
    if state.codex_question.is_some() || state.interaction_id.is_some() { state.state = "awaiting_input".into(); }
}

/// Resposta de `session.dead`.
#[derive(Debug, PartialEq, Eq)]
pub enum Dead { Ok, InTransfer }

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(age_ms: u64, heartbeat_age_ms: Option<u64>) -> PluginFacts {
        PluginFacts { plugin_state: Some(PluginState { state: "working".into(), reason: None, age_ms }), waiter_open: false,
            heartbeat_age_ms, questions: vec![], suggestion: String::new() }
    }

    #[test]
    fn the_plugin_state_expires_unless_the_plugin_is_alive() {
        assert!(facts(80_000, Some(30_000)).alive());
        assert!(!facts(86_000, Some(36_000)).alive(), "batida de 36 s passa dos 35 s");
        assert_eq!(facts(86_000, Some(36_000)).state().as_deref(), Some("working"), "ainda dentro dos 90 s");
        assert_eq!(facts(86_000, Some(36_000)).state_age(), Some(Duration::from_secs(86)));
        assert_eq!((facts(91_000, Some(41_000)).state(), facts(91_000, Some(41_000)).state_age()), (None, None));
        let open = PluginFacts { waiter_open: true, ..facts(3_600_000, Some(3_600_000)) };
        assert!(open.alive() && open.state().is_some(), "long-poll aberto não tem prazo");
    }

    #[test]
    fn a_live_plugin_keeps_its_old_state_between_two_polls() {
        // Sessão parada há 10 min: o long-poll fecha por um instante entre um `/pull` e o seguinte.
        let state = Some(PluginState { state: "idle".into(), reason: None, age_ms: 600_000 });
        let local = PluginFacts { plugin_state: state, waiter_open: false, heartbeat_age_ms: Some(2_000), questions: vec![], suggestion: String::new() };
        assert_eq!(local.state().as_deref(), Some("idle"));
        // Plugin que sumiu (sem batida recente): o estado velho deixa de valer.
        let gone = PluginFacts { heartbeat_age_ms: Some(60_000), ..local };
        assert_eq!(gone.state(), None);
    }

    #[test]
    fn selector_conflict_does_not_discard_an_independent_form() {
        let mut state = hangar_api::state::StateEvent { state: "awaiting_input".into(),
            question: Some("Menu do terminal".into()), ..Default::default() };
        let questions = vec![json!({"id":"perm:a","interaction_id":"selector-a","questions":[],"tool":"Bash","resumo":"cmd"}),
            json!({"id":"ask:b","interaction_id":"form-b","questions":[{"question":"Pasta?","options":[]}]})];
        assert!(project_plugin_state(&mut state, &questions).is_err());
        assert_eq!(state.codex_question.as_ref().unwrap()["interaction_id"], "form-b");
        assert!(state.interaction_id.is_none());
    }

    /// O Claude Code roda as chamadas do AskUserQuestion de um turno ao mesmo tempo: o cartão mostra a
    /// primeira que chegou e diz quantas esperam depois dela; nunca o problema no lugar do cartão.
    #[test]
    fn held_forms_come_one_at_a_time_with_the_rest_counted() {
        let form = |id: &str| json!({"id":format!("ask:{id}"),"interaction_id":id,"questions":[{"question":"Pasta?","options":[]}]});
        let mut state = hangar_api::state::StateEvent::default();
        project_plugin_state(&mut state, &[form("c"), form("a"), form("b")]).unwrap();
        let shown = state.codex_question.unwrap();
        assert_eq!((shown["interaction_id"].as_str(), shown["more_after"].as_u64()), (Some("c"), Some(2)));
        let mut state = hangar_api::state::StateEvent::default();
        project_plugin_state(&mut state, &[form("a")]).unwrap();
        assert!(state.codex_question.unwrap().get("more_after").is_none(), "pergunta sozinha não fala de fila");
    }

    /// Decisão do usuário (P21): duas permissões seguradas saem uma de cada vez; respondida a primeira,
    /// a segunda aparece. Nunca o problema no lugar do cartão.
    #[test]
    fn held_permissions_come_one_at_a_time() {
        let both = vec![json!({"id":"perm:a","interaction_id":"a"}), json!({"id":"perm:b","interaction_id":"b"})];
        assert_eq!(plugin_surfaces(&both).unwrap().0.unwrap()["interaction_id"], "a");
        assert_eq!(plugin_surfaces(&both[1..]).unwrap().0.unwrap()["interaction_id"], "b");
    }
}
