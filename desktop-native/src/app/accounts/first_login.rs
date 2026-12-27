//! O login de quem está começando, no passo "Sua conta" do assistente e no cartão da nova conversa: o estado de cada
//! assistente numa linha e o mesmo painel de login de Contas, sem abrir Configurações.
use super::*;

/// Os assistentes em que o Hangar abre o login; nos outros a pessoa entra pelo próprio programa.
const SIGNS_IN_HERE: [&str; 3] = ["claude", "codex", "antigravity"];

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum FirstLogin {
    Reading,
    Failed(String),
    SignedOut,
    /// O login está aberto; o painel dele diz o que falta.
    Waiting,
    Connected { plan: Option<String> },
    OwnProgram,
}

pub(in crate::app) fn signs_in_here(provider: &str) -> bool { SIGNS_IN_HERE.contains(&provider) }

/// Pela lista do servidor: uma conta do provedor já entrou, nenhuma entrou, ou o login não pôde ser conferido.
fn of_list(provider: &str, list: &[Credential]) -> FirstLogin {
    let logged = |c: &Credential| if provider == "antigravity" { agy_signed(c) } else { c.logged_in() };
    let own = || list.iter().filter(|c| c.kind == provider);
    if let Some(c) = own().find(|c| logged(c) == Some(true)) {
        return FirstLogin::Connected { plan: c.login.as_ref().and_then(|l| l.plan.clone()).filter(|p| !p.is_empty()) };
    }
    match own().find(|c| logged(c).is_none()) {
        Some(c) if !own().any(|c| logged(c) == Some(false)) => {
            let absent = c.login.as_ref().and_then(|l| l.reason.as_deref()) == Some("cli-ausente");
            FirstLogin::Failed(if absent { tr("accounts_codex_cli_missing") }
                else { login_unchecked(c.login.as_ref()).unwrap_or_else(|| tr("setup_account_unchecked")) })
        }
        _ => FirstLogin::SignedOut,
    }
}

/// O login que acabou de ser confirmado não some porque a releitura seguinte não conseguiu conferi-lo.
pub(super) fn keep_confirmed(old: &[Credential], new: &mut [Credential]) {
    for c in new.iter_mut().filter(|c| c.logged_in().is_none()) {
        if let Some(known) = old.iter().find(|o| o.id == c.id && o.logged_in() == Some(true)) { c.login = known.login.clone(); }
    }
}

/// O login de uma conta nova é na padrão; sem ela na lista, na primeira do provedor.
fn default_of<'a>(provider: &str, list: &'a [Credential]) -> Option<&'a Credential> {
    list.iter().filter(|c| c.kind == provider).min_by_key(|c| !c.active)
}

/// O navegador do login sem perguntar: o padrão da máquina do servidor, ou o único que ela tem. Com vários perfis e nenhum
/// padrão, a pessoa escolhe.
pub(super) fn only_browser(machine: &str, targets: &[Value]) -> Option<Value> {
    let here: Vec<&Value> = targets.iter().filter(|target| target["machine"] == machine).collect();
    here.iter().find(|target| target["kind"] != "chrome_profile").copied()
        .or_else(|| (here.len() == 1).then(|| here[0])).cloned()
}

impl Hangar {
    /// Lê as contas uma vez; a leitura que falhou só volta pelo botão.
    /// A do Antigravity só com ele na lista: o servidor pergunta ao agy, que demora.
    pub(in crate::app) fn first_login_load(&mut self, again: bool, agy: bool, cx: &mut Context<Self>) {
        if !self.accounts.list.loading && (again || self.accounts.list.value.is_none()) { self.load_accounts(false, cx); }
        if agy && !self.accounts.agy.loading && (again || self.accounts.agy.value.is_none()) { self.load_agy_accounts(cx); }
    }

    /// Nenhuma leitura pedida ainda: a conexão nova começa sem lista.
    pub(in crate::app) fn first_login_unread(&self, agy: bool) -> bool {
        (self.accounts.list.value.is_none() && !self.accounts.list.loading) || (agy && self.accounts.agy.value.is_none() && !self.accounts.agy.loading)
    }

    pub(in crate::app) fn first_login(&self, provider: &str) -> FirstLogin {
        if !signs_in_here(provider) { return FirstLogin::OwnProgram; }
        if self.first_login_alive(provider) { return FirstLogin::Waiting; }
        let Some(list) = self.accounts.list.ok() else {
            return self.accounts.list.failed().map_or(FirstLogin::Reading, FirstLogin::Failed);
        };
        if provider == "antigravity" {
            if self.accounts.agy.loading { return FirstLogin::Reading; }
            if let Some(error) = self.accounts.agy.failed() { return FirstLogin::Failed(error); }
            if self.accounts.agy.ok().is_some_and(|l| !l.installed) { return FirstLogin::Failed(tr("accounts_agy_missing")); }
        }
        // Só o Antigravity depende da outra lista: a junção copia todas as contas.
        if provider != "antigravity" { return of_list(provider, list); }
        let agy = self.accounts.agy.ok().map(|l| l.accounts.as_slice()).unwrap_or_default();
        of_list(provider, &antigravity::merge(list, agy))
    }

    /// Nenhuma conta do provedor entrou; com um login da segunda conta andando, a primeira continua valendo.
    pub(in crate::app) fn first_login_missing(&self, provider: &str) -> bool {
        self.accounts.list.ok().is_some_and(|list| of_list(provider, list) == FirstLogin::SignedOut)
    }

    /// Há uma tentativa andando; a que falhou deixa o painel aberto, mas não espera mais ninguém.
    fn first_login_alive(&self, provider: &str) -> bool {
        let accounts = &self.accounts;
        match provider {
            "claude" => accounts.sign_in.as_ref().is_some_and(SignIn::alive),
            "codex" => accounts.codex.as_ref().is_some_and(CodexFlow::alive),
            _ => accounts.antigravity.as_ref().is_some_and(AgyFlow::alive),
        }
    }

    /// Um painel de login está aberto: os outros Entrar esperam ele fechar.
    pub(in crate::app) fn first_login_open(&self) -> bool {
        let accounts = &self.accounts;
        accounts.sign_in.is_some() || accounts.codex.is_some() || accounts.antigravity.is_some() || accounts.terms.is_some()
    }

    /// Sair da etapa: a tentativa aberta fecha no servidor, para não ficar como se ainda esperasse a pessoa.
    pub(in crate::app) fn first_login_leave(&mut self, cx: &mut Context<Self>) {
        if self.first_login_open() { self.leave_accounts(); cx.notify(); }
    }

    /// Abre o login da conta padrão do provedor.
    pub(in crate::app) fn first_login_start(&mut self, provider: &str, window: &mut Window, cx: &mut Context<Self>) {
        let account = self.accounts.list.ok().and_then(|list| default_of(provider, list)).cloned();
        match (provider, account) {
            ("claude", Some(c)) => self.start_sign_in(c.id, window, cx),
            ("codex", account) => self.start_codex_login(account.and_then(|c| c.codex_account), window, cx),
            ("antigravity", account) => self.start_agy(Some(antigravity::route_id(account.as_ref().and_then(|c| c.path.as_deref()))), window, cx),
            _ => self.first_login_load(true, provider == "antigravity", cx),
        }
    }

    /// O painel de Contas com o login aberto.
    pub(in crate::app) fn first_login_panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        self.render_sign_in(window, cx).or_else(|| self.render_codex(cx)).or_else(|| self.render_agy_terms(cx)).or_else(|| self.render_agy(cx))
    }

    /// O assistente está na tela: o login que termina fecha o painel sozinho, e a linha da conta diz que entrou.
    pub(super) fn first_login_here(&self) -> bool { self.setup.is_some() }

    /// O servidor já confirmou: a linha muda agora, e a releitura traz o resto.
    pub(super) fn mark_signed_in(&mut self, is_account: impl Fn(&Credential) -> bool, email: Option<String>, plan: Option<String>) {
        let Some(Ok(list)) = self.accounts.list.value.as_mut() else { return };
        for c in list.iter_mut().filter(|c| is_account(c)) {
            c.login = Some(Login { state: "ok".into(), logged_in: Some(true), email: email.clone(), plan: plan.clone(), reason: None, refresh_expires_at: None });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FirstLogin, default_of, keep_confirmed, of_list, only_browser};
    use super::Credential;
    use serde_json::{Value, json};

    fn list(rows: Value) -> Vec<Credential> { serde_json::from_value(rows).expect("contas do teste") }

    #[test]
    fn any_signed_in_account_of_the_provider_counts() {
        let rows = list(json!([
            {"id": "claude:/h/.claude", "tipo": "claude", "nome": "Claude", "ativa": true, "login": {"estado": "ok", "loggedIn": false}},
            {"id": "claude:/h/.claude-b", "tipo": "claude", "nome": "b", "login": {"estado": "ok", "loggedIn": true, "plano": "pro"}},
            {"id": "codex:/h/.codex", "tipo": "codex", "nome": "Codex", "login": {"estado": "erro", "loggedIn": true}},
        ]));
        assert_eq!(of_list("claude", &rows), FirstLogin::Connected { plan: Some("pro".into()) });
        assert_eq!(of_list("antigravity", &rows), FirstLogin::SignedOut);
        // Leitura que não terminou bem não prova nem que entrou nem que saiu.
        assert!(matches!(of_list("codex", &rows), FirstLogin::Failed(_)));
        let absent = list(json!([{"id": "codex:/h/.codex", "tipo": "codex", "nome": "Codex", "login": {"estado": "indisponivel", "loggedIn": null, "motivo": "cli-ausente"}}]));
        assert_eq!(of_list("codex", &absent), FirstLogin::Failed(super::tr("accounts_codex_cli_missing")));
        assert_eq!(default_of("claude", &rows).map(|c| c.id.as_str()), Some("claude:/h/.claude"));
        assert!(default_of("antigravity", &rows).is_none());
    }

    #[test]
    fn an_unchecked_reread_does_not_undo_a_confirmed_login() {
        let row = |logged: Value| list(json!([{"id": "codex:/h/.codex", "tipo": "codex", "nome": "Codex", "login": logged}]));
        let old = row(json!({"estado": "ok", "loggedIn": true}));
        let mut late = row(json!({"estado": "indisponivel", "loggedIn": null, "motivo": "prazo"}));
        keep_confirmed(&old, &mut late);
        assert_eq!(of_list("codex", &late), FirstLogin::Connected { plan: None });
        let mut out = row(json!({"estado": "ok", "loggedIn": false}));
        keep_confirmed(&old, &mut out);
        assert_eq!(of_list("codex", &out), FirstLogin::SignedOut);
    }

    #[test]
    fn the_browser_is_chosen_alone_only_without_doubt() {
        let profile = |machine: &str, dir: &str| json!({"machine": machine, "kind": "chrome_profile", "profile": dir});
        let system = json!({"machine": "pc", "kind": "default"});
        assert_eq!(only_browser("pc", &[profile("pc", "A"), system.clone(), profile("pc", "B")]), Some(system));
        assert_eq!(only_browser("pc", &[profile("pc", "A"), profile("casa", "B")]), Some(profile("pc", "A")));
        assert_eq!(only_browser("pc", &[profile("pc", "A"), profile("pc", "B")]), None);
        assert_eq!(only_browser("pc", &[profile("casa", "A")]), None);
    }
}
