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

/// A conta com que o provedor já entrou, se há alguma, pela lista do servidor.
fn signed_in<'a>(provider: &str, list: &'a [Credential]) -> Option<&'a Credential> {
    list.iter().filter(|c| c.kind == provider)
        .find(|c| if provider == "antigravity" { agy_signed(c) } else { c.logged_in() } == Some(true))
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
        if self.first_login_panel_of() == Some(provider) { return FirstLogin::Waiting; }
        let Some(list) = self.accounts.list.ok() else {
            return self.accounts.list.failed().map_or(FirstLogin::Reading, FirstLogin::Failed);
        };
        if provider == "antigravity" {
            if self.accounts.agy.loading { return FirstLogin::Reading; }
            if let Some(error) = self.accounts.agy.failed() { return FirstLogin::Failed(error); }
        }
        let agy = self.accounts.agy.ok().map(|l| l.accounts.as_slice()).unwrap_or_default();
        match signed_in(provider, &antigravity::merge(list, agy)) {
            Some(c) => FirstLogin::Connected { plan: c.login.as_ref().and_then(|l| l.plan.clone()).filter(|p| !p.is_empty()) },
            None => FirstLogin::SignedOut,
        }
    }

    /// De quem é o login aberto agora.
    pub(in crate::app) fn first_login_panel_of(&self) -> Option<&'static str> {
        let accounts = &self.accounts;
        if accounts.sign_in.is_some() { Some("claude") } else if accounts.codex.is_some() { Some("codex") }
            else if accounts.antigravity.is_some() || accounts.terms.is_some() { Some("antigravity") } else { None }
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
    use super::{default_of, only_browser, signed_in};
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
        assert_eq!(signed_in("claude", &rows).map(|c| c.id.as_str()), Some("claude:/h/.claude-b"));
        // Leitura que não terminou bem não prova login.
        assert!(signed_in("codex", &rows).is_none());
        assert_eq!(default_of("claude", &rows).map(|c| c.id.as_str()), Some("claude:/h/.claude"));
        assert!(default_of("antigravity", &rows).is_none());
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
