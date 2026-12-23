//! Atalhos da Central: ler as escolhas da nova conversa para salvá-las e aplicar uma combinação salva (máquina, pasta,
//! agente, conta, modelo, esforço e modo) pelos mesmos caminhos dos menus.
use super::*;
use hangar_api::central::CentralShortcut;

/// O que do atalho espera as listas da máquina: conta, depois modelo e esforço do catálogo dela.
#[derive(Clone, Debug, Default)]
pub(super) struct Wish {
    account: Option<String>,
    /// O atalho não guarda conta: a padrão do agente (Codex, Antigravity), não a que estava escolhida.
    default_account: bool,
    model: Option<String>,
    effort: Option<String>,
    subagent: Option<String>,
    service_tier: Option<String>,
    /// Alguma parte não existe mais aqui: o aviso sai quando o resto assentar.
    missed: bool,
    /// A chave do aviso de parte que faltou: a do atalho ou a do cartão do Assistente.
    partial: &'static str,
}

fn filled(value: &str) -> Option<String> { Some(value.trim().to_owned()).filter(|v| !v.is_empty()) }

impl Wish {
    fn waits_catalog(&self) -> bool { [&self.model, &self.effort, &self.subagent, &self.service_tier].iter().any(|v| v.is_some()) }
}

impl NewSession {
    /// Ainda chegando a lista de contas, o catálogo ou o resto de um atalho: o retrato da tela não é o final.
    pub(in crate::app) fn choices_settling(&self) -> bool {
        self.wish.is_some() || self.models.loading || self.configs.loading || self.codex.loading || self.agy.loading
            || self.providers.loading || self.engines.loading || self.headless_unread()
    }

    /// O que foi escolhido à mão, para voltar depois de a conta automática trocar e reler o catálogo.
    pub(super) fn kept_choice(&self) -> Option<Wish> {
        if self.is_transfer() || self.scheduled { return None; }
        let touched = |value: &str| filled(value).filter(|_| self.model_choice_touched);
        let kept = Wish { model: touched(&self.model), effort: touched(&self.effort), subagent: touched(&self.subagent),
            service_tier: self.service_tier.clone(), partial: "create_kept_partial", ..Default::default() };
        kept.waits_catalog().then_some(kept)
    }

    /// Com motor do Claude a conta é a do motor, que o atalho não guarda: essa combinação não vira atalho.
    pub(in crate::app) fn engine_active(&self) -> bool { self.provider == "claude" && !self.engine.is_empty() }

    /// As escolhas da tela como atalho; sem pasta escolhida não há o que salvar.
    pub(in crate::app) fn current_shortcut(&self) -> Option<CentralShortcut> {
        let cwd = self.picked.clone().filter(|p| p != NO_PROJECT_CWD && !p.trim().is_empty())?;
        let account = match self.provider {
            // Com motor, a conta é a do motor, que o atalho não guarda.
            "claude" if self.engine.is_empty() => self.config.clone(),
            "codex" => filled(&self.codex_account),
            "antigravity" => filled(&self.agy_account),
            _ => None,
        };
        Some(CentralShortcut {
            id: String::new(),
            name: basename(&cwd).to_owned(),
            machine: Some(self.here_key()),
            provider: self.provider.to_owned(),
            account,
            model: filled(&self.model),
            effort: filled(&self.effort),
            surface: has_surfaces(self.provider).then(|| if self.headless_on() { "headless" } else { "terminal" }.to_owned()),
            cwd,
        })
    }

    /// Aplica o atalho como se cada escolha fosse feita à mão. Máquina que não está na lista ou fora do ar não muda nada e
    /// diz por quê; conta ou modelo que não existem mais ficam no padrão, com aviso.
    pub(in crate::app) fn apply_shortcut(&mut self, shortcut: &CentralShortcut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.compact || self.creating || self.account_busy || self.baton.is_some() { return; }
        let key = shortcut.machine.as_deref().map(crate::app::servers::norm).filter(|k| !k.is_empty()).unwrap_or_else(|| self.here_key());
        if key != self.here_key() {
            let choice = self.servers.ok().and_then(|list| list.iter().find(|c| c.key == key)).cloned();
            match choice {
                None => { self.error = Some(tr("central_shortcut_machine_missing")); cx.notify(); return; }
                Some(choice) if choice.offline => {
                    self.error = Some(tr("central_shortcut_machine_offline").replace("{machine}", &choice.label));
                    cx.notify();
                    return;
                }
                Some(_) => {}
            }
            self.pick_machine(key.clone(), window, cx);
            // A troca recusou (criação em voo, endereço inválido): o erro dela já está na tela.
            if key != self.here_key() { cx.notify(); return; }
        }
        let mut wish = Wish { model: shortcut.model.clone(), effort: shortcut.effort.clone(), partial: "central_shortcut_partial", ..Default::default() };
        match PROVIDERS.iter().copied().find(|p| *p == shortcut.provider) {
            Some(provider) => self.wish_agent(&mut wish, provider, shortcut.account.clone(), true, window, cx),
            None => wish.missed = true,
        }
        if let Some(surface) = shortcut.surface.as_deref().filter(|_| has_surfaces(self.provider)) {
            // Direto, como a tarefa agendada: o modo vale mesmo antes de o padrão do servidor ser lido.
            self.headless = surface == "headless";
            self.headless_touched = true;
            self.settle_agy_account(window, cx);
            self.restore_saved_permission();
            self.build_permission_pick(window, cx);
        }
        if self.picked.as_deref() != Some(shortcut.cwd.as_str()) { self.pick(shortcut.cwd.clone(), window, cx); }
        self.wish = Some(wish);
        self.settle_wish(window, cx);
        cx.notify();
    }

    /// A frase do cartão do Assistente no diálogo do Iniciar, pelos mesmos caminhos do atalho. Conta automática fica na
    /// que o diálogo escolhe.
    pub(in crate::app) fn apply_task_choices(&mut self, choices: TaskChoices, window: &mut Window, cx: &mut Context<Self>) {
        let mut wish = Wish { model: choices.model, effort: choices.effort, partial: "assistant_sug_partial", ..Default::default() };
        if let Some(provider) = choices.provider { self.wish_agent(&mut wish, provider, choices.account, false, window, cx); }
        if let Some(cwd) = choices.cwd.filter(|c| !c.is_empty()) { self.pick(cwd, window, cx); }
        self.wish = Some(wish);
        self.settle_wish(window, cx);
    }

    /// Troca o agente e deixa a conta à espera da lista. `agent_default`: sem conta, a padrão do agente (Codex,
    /// Antigravity), não a que estava escolhida.
    fn wish_agent(&mut self, wish: &mut Wish, provider: &'static str, account: Option<String>, agent_default: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.set_provider(provider, window, cx);
        // A conta própria do Claude: sai do motor, como "Conta própria" no menu dele.
        if provider == "claude" && !self.engine.is_empty() {
            self.engine.clear();
            self.model.clear();
            self.effort.clear();
            self.build_engine_pick(window, cx);
            self.build_engine_account_pick(window, cx);
            self.load_models(window, cx);
        }
        if matches!(provider, "claude" | "codex" | "antigravity") {
            wish.default_account = agent_default && account.is_none() && provider != "claude";
            wish.account = account;
        }
    }

    /// O seletor de conta mostra a que o atalho ou o cartão aplicou fora do clique, a mesma que vai na criação. Depois de
    /// quem chamou, como a troca por cota: o seletor pode estar no meio da própria atualização.
    fn show_wished_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| {
            if let (Some((pick, _)), Some(path)) = (this.config_pick.as_ref(), this.config.clone()) {
                pick.clone().update(cx, |state, cx| state.set_selected_value(&path, window, cx));
            }
            if let Some((pick, _)) = this.codex_pick.as_ref().filter(|_| !this.codex_account.is_empty()) {
                let id = this.codex_account.clone();
                pick.clone().update(cx, |state, cx| state.set_selected_value(&id, window, cx));
            }
        });
    }

    /// Chamado a cada lista que chega (contas, catálogo): aplica o que já dá e guarda o resto para a próxima.
    pub(super) fn settle_wish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut wish) = self.wish.take() else { return };
        if wish.account.is_some() || wish.default_account {
            let account = wish.account.clone();
            match self.provider {
                "claude" => if let Some(account) = account {
                    if self.configs.loading || self.configs.value.is_none() { self.wish = Some(wish); return; }
                    let path = account.strip_prefix("claude:").unwrap_or(&account).to_owned();
                    if self.accounts().any(|c| c.path == path) {
                        // Como o clique no menu: a sugestão de cota que chegar depois não troca a conta.
                        (self.model_choice_touched, self.account_touched) = (true, true);
                        if self.config.as_ref() != Some(&path) { self.pick_account(path, window, cx); self.show_wished_account(window, cx); }
                    } else { wish.missed = true; }
                },
                // Sem conta no atalho, ou com uma que sumiu: a padrão do agente, nunca a que estava escolhida.
                "codex" => {
                    if self.codex.loading || self.codex.value.is_none() { self.wish = Some(wish); return; }
                    let list = self.codex.ok().cloned().unwrap_or_default();
                    let found = account.as_deref().and_then(|wanted| list.iter()
                        .find(|a| a.id == wanted || a.credential_id.as_deref() == Some(wanted))).map(|a| a.id.clone());
                    if account.is_some() && found.is_none() { wish.missed = true; }
                    self.codex_touched = found.is_some();
                    let id = found.or_else(|| choose_codex_account(&list, None).map(|n| list[n].id.clone()));
                    if let Some(id) = id && self.codex_account != id {
                        self.codex_account = id;
                        self.load_models(window, cx);
                        self.show_wished_account(window, cx);
                    }
                }
                "antigravity" => {
                    if self.agy.loading || self.agy.value.is_none() { self.wish = Some(wish); return; }
                    let accounts = self.agy.ok().cloned().unwrap_or_default();
                    let found = account.as_deref().and_then(|wanted| accounts.iter()
                        .find(|a| a.id == wanted || a.folder == wanted || a.credential == wanted)).map(|a| a.id.clone());
                    if account.is_some() && found.is_none() { wish.missed = true; }
                    match found {
                        Some(id) => self.choose_agy_account(id, window, cx),
                        None => { self.agy_touched = false; self.settle_agy_account(window, cx); }
                    }
                }
                _ => {}
            }
            wish.account = None;
            wish.default_account = false;
        }
        if wish.waits_catalog() {
            // O catálogo vale só depois de a conta assentar: cada troca de conta relê o dele.
            if self.models.loading || self.models.value.is_none() || self.configs.loading || self.codex.loading || self.agy.loading {
                self.wish = Some(wish);
                return;
            }
            if !self.apply_wished_model(wish.model.as_deref(), wish.effort.as_deref(), window, cx) { wish.missed = true; }
            if !self.restore_extras(wish.subagent.as_deref(), wish.service_tier.as_deref(), window, cx) { wish.missed = true; }
        }
        if wish.missed { self.error = Some(tr(wish.partial)); }
        cx.notify();
    }
}
