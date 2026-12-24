//! Provedores do OpenCode (`/api/opencode/providers`): a chave e o login ficam no serviço dele, no servidor; o Hangar só os mostra e
//! repassa. Aqui moram as linhas da lista de contas e o diálogo que lista os provedores, recebe a chave e acompanha o login
//! aberto no navegador deste aparelho.
use super::*;
use super::keys::{field, help, initials, logo_badge};
use crate::app::integrations::safe_authorize_url;
use gpui_kit::component::{IndexPath, dialog::DialogId, searchable_list::SearchableVec, select::{Select, SelectEvent, SelectState}, switch::Switch};
use serde_json::Map;

/// O pedido pode ter de subir o serviço do OpenCode antes.
const WAIT: u64 = 60;

#[derive(Clone, Deserialize)]
struct Rule { key: String, op: String, value: Value }

#[derive(Clone, Deserialize)]
struct Choice { value: String, label: Option<String>, description: Option<String> }

/// Campo extra de uma forma de entrar, como o provedor o descreve.
#[derive(Clone, Deserialize)]
struct Field {
    #[serde(default)] key: String,
    #[serde(rename = "type")] kind: String,
    title: Option<String>,
    description: Option<String>,
    #[serde(default)] required: bool,
    #[serde(default)] when: Vec<Rule>,
    placeholder: Option<String>,
    default: Option<Value>,
    #[serde(default)] options: Vec<Choice>,
    /// Com `options`: aceita também um valor fora da lista.
    #[serde(default)] custom: bool,
    url: Option<String>,
    /// Não se desenha: só o padrão dele vai no envio.
    #[serde(default)] hidden: bool,
}

#[derive(Clone, Deserialize)]
struct Method { #[serde(rename = "type")] kind: String, id: Option<String>, label: Option<String>, #[serde(default)] fields: Vec<Field> }

/// `id` vazio é a variável de ambiente do servidor, que não se desconecta por aqui.
#[derive(Clone, Deserialize)]
struct Connection {
    id: Option<String>,
    #[serde(rename = "type")] kind: Option<String>,
    label: Option<String>,
    problem: Option<String>,
    /// Onde resolver o problema sem entrar de novo: a credencial continua valendo.
    problem_url: Option<String>,
    /// Nome do login que outros provedores e servidores MCP também usam: desconectar tira todos.
    shared: Option<String>,
}

#[derive(Clone, Deserialize)]
pub(super) struct Provider {
    id: String,
    name: String,
    #[serde(default)] popular: bool,
    #[serde(default)] methods: Vec<Method>,
    #[serde(default)] connections: Vec<Connection>,
}

#[derive(Deserialize)]
struct Listing { #[serde(default)] installed: bool, providers: Vec<Provider> }

#[derive(Deserialize)]
struct Started {
    #[serde(default)] done: bool,
    #[serde(default)] kind: String,
    attempt: Option<String>,
    url: Option<String>,
    instructions: Option<String>,
    /// A página mostra um código para colar aqui.
    #[serde(default)] code: bool,
    /// Com o navegador noutra máquina a volta automática não chega: o endereço final serve no lugar do código.
    #[serde(default)] paste: bool,
    notice: Option<String>,
}

#[derive(Deserialize)]
struct Progress { status: String, message: Option<String> }

/// O que a página de Contas guarda dos provedores do OpenCode.
#[derive(Default)]
pub(super) struct OpenCodeAccounts {
    pub(super) list: Remote<Vec<Provider>>,
    /// Falha da última leitura; só vai à tela sem linhas da anterior.
    pub(super) notice: Option<String>,
    /// Linha sendo desconectada.
    pub(super) removing: Option<String>,
}

pub(in crate::app) enum OpenCodeReply { List(u64, Result<Value, Failure>), Removed(Result<Value, Failure>) }

/// A conta do OpenCode por trás de uma linha da lista.
pub(super) struct Linked { provider: String, pub(super) credential: Option<String>, pub(super) change_key: bool, pub(super) sign_in: bool, url: Option<String>, shared: Option<String> }

/// A conta da lista que troca de chave ou entra de novo.
pub(super) struct Target { provider: Provider, credential: String, change_key: bool }

impl Field {
    fn label(&self) -> String { self.title.clone().unwrap_or_else(|| self.key.clone()) }
    fn numeric(&self) -> bool { matches!(self.kind.as_str(), "number" | "integer") }
    /// O texto no tipo do campo. Número que não se lê segue como texto, e `collect` o recusa.
    fn parse(&self, text: &str) -> Value {
        let text = text.trim();
        match self.kind.as_str() {
            "integer" => text.parse::<i64>().map_or_else(|_| Value::from(text), Value::from),
            "number" => text.parse::<f64>().ok().filter(|n| n.is_finite()).map_or_else(|| Value::from(text), Value::from),
            _ => Value::from(text),
        }
    }
}

/// O valor que vale para o campo: o respondido, senão o padrão do provedor.
fn value_of<'a>(field: &'a Field, typed: &'a HashMap<String, Value>) -> Option<&'a Value> { typed.get(&field.key).or(field.default.as_ref()) }

/// 3 e 3.0 são o mesmo número, e o JSON os guarda diferentes.
fn same(a: &Value, b: &Value) -> bool { a == b || a.as_f64().is_some_and(|x| b.as_f64() == Some(x)) }

/// Os campos que se aplicam ao que já foi respondido, com a regra do OpenCode: sem resposta, ou escondido por outra
/// condição, o campo de que este depende não satisfaz nenhuma das duas operações.
fn active<'a>(fields: &'a [Field], typed: &HashMap<String, Value>) -> Vec<&'a Field> {
    let mut answered: HashMap<&str, &Value> = HashMap::new();
    fields.iter().filter(|one| {
        let applies = one.when.iter().all(|rule| answered.get(rule.key.as_str()).is_some_and(|value| same(value, &rule.value) == (rule.op == "eq")));
        if applies && let Some(value) = value_of(one, typed).filter(|value| filled(value)) { answered.insert(&one.key, value); }
        applies
    }).collect()
}

fn filled(value: &Value) -> bool { value.as_str().is_none_or(|text| !text.trim().is_empty()) }

/// As respostas para o envio, ou o campo que falta. O link conta depois de aberto: o OpenCode recusa o envio sem ele.
fn collect<'a>(fields: &'a [Field], typed: &HashMap<String, Value>) -> Result<Map<String, Value>, &'a Field> {
    let mut answer = Map::new();
    for one in active(fields, typed) {
        match value_of(one, typed).filter(|value| filled(value)) {
            Some(Value::String(_)) if one.numeric() => return Err(one),
            Some(value) => { answer.insert(one.key.clone(), value.clone()); }
            None if one.required || one.kind == "external" => return Err(one),
            None => {}
        }
    }
    Ok(answer)
}

/// Conectados, populares e o resto, já com a busca.
fn group<'a>(list: &'a [Provider], term: &str) -> [Vec<&'a Provider>; 3] {
    let term = fold(term.trim());
    let mut groups = [Vec::new(), Vec::new(), Vec::new()];
    for one in list.iter().filter(|one| fold(&one.name).contains(&term) || fold(&one.id).contains(&term)) {
        groups[if !one.connections.is_empty() { 0 } else if one.popular { 1 } else { 2 }].push(one);
    }
    groups
}

/// O logo que o app já tem para o provedor.
fn logo(id: &str) -> &'static str {
    match id {
        "openai" => "codex",
        "anthropic" => "claude",
        _ if id.starts_with("opencode") => "opencode",
        _ if id.contains("kimi") => "kimi",
        _ => "",
    }
}

fn via(connection: &Connection) -> String {
    match connection.kind.as_deref() {
        Some("key") => tr_shared("opencode_providers_via_key", &[]),
        Some("env") => tr_shared("opencode_providers_via_env", &[("name", connection.label.as_deref().unwrap_or_default())]),
        Some("external") => tr_shared("opencode_providers_via_external", &[]),
        _ => tr_shared("opencode_providers_via_oauth", &[]),
    }
}

fn connect_title(provider: &Provider) -> String { tr_shared("opencode_providers_connect_title", &[("name", &provider.name)]) }

/// Uma linha por conta conectada, para o grupo Outros.
pub(super) fn rows(list: &[Provider]) -> Vec<Row> {
    list.iter().flat_map(|provider| provider.connections.iter().map(move |connection| row(provider, connection))).collect()
}

fn row(provider: &Provider, connection: &Connection) -> Row {
    let (key, env) = (connection.kind.as_deref() == Some("key"), connection.kind.as_deref() == Some("env"));
    let mut line = tr_shared("opencode_providers_row", &[("how", &via(connection))]);
    let mut marks = Vec::new();
    if connection.problem.is_some() {
        line.push_str(" · ");
        let start = line.len();
        line.push_str(&tr_shared("opencode_providers_needs_auth", &[]));
        marks.push((start..line.len(), Tone::Warn));
    }
    Row {
        id: format!("opencode:{}:{}", provider.id, connection.id.as_deref().or(connection.label.as_deref()).unwrap_or_default()),
        name: provider.name.clone(), label: String::new(), natural: provider.name.clone(), alias: String::new(), active: false, filter: Filter::Other,
        // Duas contas no mesmo provedor só se distinguem pelo nome que o OpenCode deu a cada uma.
        email: connection.label.clone().filter(|label| !env && !label.is_empty() && provider.connections.len() > 1),
        glyph: (logo(&provider.id), initials(&provider.name)), subtitle: (line, marks), login_note: None, chips: Vec::new(), plan: None,
        login_days: None, resets: Some(0), quota: QuotaView::Nothing, codex: None, agy: None, agy_terms: None, reset: None, edit: None, cookie: None,
        sign_in: None, sign_out: None, remove: None,
        opencode: Some(Linked { provider: provider.id.clone(), credential: connection.id.clone(),
            change_key: key && provider.methods.iter().any(|method| method.kind == "key"), sign_in: connection.id.is_some() && connection.problem.is_some(),
            url: connection.problem_url.clone(), shared: connection.shared.clone() }),
    }
}

/// A recusa do OpenCode já traz a frase e o motivo; o 502 num envio cairia na frase de envio incerto.
fn failure(error: &Failure) -> String {
    if error.code.as_deref().is_some_and(|code| code.starts_with("opencode_")) { error.detail.clone() } else { Hangar::setting_failure(error) }
}

/// O pedido deu certo e só o corpo não se lê: o registro das falhas HTTP não vê.
fn unreadable(runtime: &tokio::runtime::Handle, api: &Api, route: &str) {
    let _runtime = runtime.enter();
    crate::api::diary::screen_line(api, json!({"evento": "leitura", "nivel": "aviso", "codigo": "json_invalido", "detalhe": route}));
}

impl Hangar {
    /// Só o que já está conectado: `start=0` não sobe o serviço parado do OpenCode.
    pub(super) fn load_opencode(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let seq = self.accounts.opencode.list.start();
        let done = self.accounts_send_later();
        self.runtime.spawn(async move {
            done(AccountsReply::OpenCode(OpenCodeReply::List(seq, api.server_read(&["opencode", "providers"], &[("start", "0")], WAIT).await))).await
        });
        cx.notify();
    }

    pub(super) fn receive_opencode(&mut self, reply: OpenCodeReply, cx: &mut Context<Self>) {
        match reply {
            OpenCodeReply::List(seq, result) => {
                let state = &mut self.accounts.opencode;
                let parsed = match result {
                    Ok(value) => serde_json::from_value::<Listing>(value).map(|listing| listing.providers).map_err(|_| {
                        crate::log_line("lista dos provedores do OpenCode ilegível");
                        if let Some(api) = &self.api { unreadable(self.runtime.handle(), api, "GET /api/opencode/providers"); }
                        tr("invalid_response")
                    }),
                    // Servidor de antes desta rota: a página segue sem as linhas.
                    Err(error) if error.status == Some(404) => Ok(Vec::new()),
                    Err(error) => Err(failure(&error)),
                };
                match parsed {
                    Ok(list) => { if state.list.finish(seq, Ok(list)) { state.notice = None; } }
                    Err(error) => if seq == state.list.seq {
                        state.list.loading = false;
                        state.notice = Some(error);
                    },
                }
            }
            OpenCodeReply::Removed(result) => {
                self.accounts.opencode.removing = None;
                if let Err(error) = result { self.accounts.outcome = Some((failure(&error), true)); }
                self.load_opencode(cx);
            }
        }
    }

    pub(super) fn confirm_opencode_disconnect(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.accounts_busy() { return; }
        let Some(row) = self.find_row(&id) else { return };
        let Some(linked) = row.opencode.as_ref() else { return };
        let Some(credential) = linked.credential.clone() else { return };
        let title = tr_shared("opencode_providers_disconnect_ask", &[("name", &row.name)]);
        let shared = linked.shared.as_deref().map(|name| tr_shared("opencode_providers_disconnect_shared", &[("name", name)]));
        let note = std::iter::once(tr_shared("opencode_providers_disconnect_note", &[])).chain(shared).collect::<Vec<_>>().join("\n\n");
        let this = cx.entity().downgrade();
        chrome::confirm_alert(window, cx, title, note, tr_shared("opencode_providers_disconnect", &[]),
            ButtonVariant::Danger, move |_, cx| {
                let _ = this.update(cx, |this, cx| this.disconnect_opencode(id.clone(), credential.clone(), cx));
                true
            });
    }

    fn disconnect_opencode(&mut self, id: String, credential: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        if self.accounts_busy() { return; }
        (self.accounts.opencode.removing, self.accounts.outcome) = (Some(id), None);
        let done = self.accounts_send_later();
        self.runtime.spawn(async move {
            done(AccountsReply::OpenCode(OpenCodeReply::Removed(api.server_delete(&["opencode", "credentials", &credential], &[], WAIT).await))).await
        });
        cx.notify();
    }

    /// Entrar de novo. Com endereço, a conta continua valendo: outro login deixaria duas.
    pub(super) fn sign_in_opencode_row(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let url = self.find_row(&id).and_then(|row| row.opencode.as_ref()?.url.as_deref().and_then(safe_authorize_url));
        match url { Some(url) => cx.open_url(&url), None => self.open_opencode_row(id, window, cx) }
    }

    /// Trocar a chave ou entrar de novo na conta da linha.
    pub(super) fn open_opencode_row(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(linked) = self.find_row(&id).and_then(|row| row.opencode.as_ref()) else { return };
        let provider = self.accounts.opencode.list.ok().and_then(|list| list.iter().find(|one| one.id == linked.provider)).cloned();
        let (Some(provider), Some(credential)) = (provider, linked.credential.clone()) else { return };
        let target = Target { provider, credential, change_key: linked.change_key };
        self.open_opencode(Some(target), window, cx);
    }

    /// Sem `target`, o diálogo começa pela lista de provedores.
    pub(super) fn open_opencode(&mut self, target: Option<Target>, window: &mut Window, cx: &mut Context<Self>) {
        if self.accounts_busy() { return; }
        let Some(api) = self.api.clone() else { return };
        let (hangar, runtime, connection) = (cx.entity().downgrade(), self.runtime.handle().clone(), self.connection);
        self.accounts.outcome = None;
        let dialog = cx.new(|cx| {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr_shared("opencode_providers_search", &[])));
            let searched = cx.subscribe_in(&search, window, |_: &mut OpenCodeDialog, _, event: &InputEvent, _, cx| if matches!(event, InputEvent::Change) { cx.notify(); });
            let mut dialog = OpenCodeDialog { hangar, api, runtime, connection, id: None, from_row: None, change_key: false, list: None, search,
                step: Step::List, busy: false, error: None, task: None, _searched: searched };
            dialog.start(target, window, cx);
            dialog
        });
        // O título do diálogo sai do desenho do Hangar e muda com o passo.
        cx.observe(&dialog, |_, _, cx| cx.notify()).detach();
        let shown = dialog.clone();
        let id = window.open_dialog(cx, move |surface, _, cx| {
            let (title, saving) = { let dialog = shown.read(cx); (dialog.title(), dialog.saving_key()) };
            // Gravando a chave, o diálogo não fecha: a recusa precisa de onde aparecer.
            popup::dialog(surface).w(px(540.)).title(title).child(shown.clone()).keyboard(!saving).overlay_closable(!saving).close_button(!saving)
                .on_ok(crate::app::machines::enter_to_focused)
        });
        dialog.update(cx, |dialog, _| dialog.id = Some(id));
        cx.notify();
    }
}

/// Onde a tentativa mora no servidor.
#[derive(Clone)]
struct Place { provider: String, kind: String, attempt: String }

impl Place {
    fn path(&self) -> [&str; 6] { ["opencode", "providers", &self.provider, "login", &self.kind, &self.attempt] }
}

/// Tentativa aberta no serviço do OpenCode. Largá-la por qualquer caminho (voltar, fechar o diálogo, desistir antes da
/// resposta) a cancela lá.
struct Attempt { api: Api, runtime: tokio::runtime::Handle, place: Place, open: bool }

impl Drop for Attempt {
    fn drop(&mut self) {
        if !self.open { return; }
        let (api, place) = (self.api.clone(), self.place.clone());
        self.runtime.spawn(async move {
            if let Err(error) = api.server_delete(&place.path(), &[], WAIT).await {
                eprintln!("login do OpenCode sem tela não foi fechado no servidor: {:?} {:?}", error.status, error.code);
            }
        });
    }
}

type Picker = Entity<SelectState<SearchableVec<ModelChoice>>>;

struct Form {
    provider: Provider,
    method: Method,
    key: Entity<InputState>,
    texts: HashMap<String, Entity<InputState>>,
    picks: HashMap<String, Picker>,
    /// O que se responde sem digitar: interruptores e listas.
    answers: HashMap<String, Value>,
    _subscriptions: Vec<Subscription>,
}

struct Login {
    title: String,
    attempt: Attempt,
    /// O endereço que o navegador deste aparelho abre: só página da web.
    url: Option<String>,
    instructions: Option<String>,
    notice: Option<String>,
    /// O que o programa do provedor escreveu até agora, como o endereço e o código que ele pede.
    output: Option<String>,
    code: bool,
    paste: bool,
    input: Entity<InputState>,
    sending: Option<Task<()>>,
    /// O passo que começou o login, com o que foi digitado nele.
    back: Box<Step>,
    _typed: Subscription,
}

enum Step { List, Methods(Provider), Form(Form), Login(Login) }

/// O diálogo "Provedor para o OpenCode". É uma entidade própria pelo mesmo motivo do `AddAccount`.
struct OpenCodeDialog {
    hangar: WeakEntity<Hangar>,
    api: Api,
    runtime: tokio::runtime::Handle,
    /// A conexão do app quando o diálogo abriu.
    connection: u64,
    id: Option<DialogId>,
    /// Credencial da linha que abriu o diálogo: a chave nova a substitui.
    from_row: Option<String>,
    change_key: bool,
    list: Option<Listing>,
    search: Entity<InputState>,
    step: Step,
    busy: bool,
    error: Option<String>,
    /// O pedido em voo ou a leitura do andamento: trocá-la descarta a resposta da anterior.
    task: Option<Task<()>>,
    _searched: Subscription,
}

/// No próximo quadro: o campo ainda não está na tela, e o diálogo toma o foco ao abrir.
fn focus_soon(input: &Entity<InputState>, window: &mut Window) {
    let input = input.clone();
    window.on_next_frame(move |window, cx| input.update(cx, |input, cx| input.focus(window, cx)));
}

impl Form {
    fn new(provider: Provider, method: Method, window: &mut Window, cx: &mut Context<OpenCodeDialog>) -> Self {
        let key = cx.new(|cx| InputState::new(window, cx).masked(true));
        let (mut texts, mut picks, mut answers, mut subscriptions) = (HashMap::new(), HashMap::new(), HashMap::new(), Vec::new());
        for one in method.fields.iter().filter(|one| !one.hidden) {
            let default = one.default.as_ref().map(|value| value.as_str().map_or_else(|| value.to_string(), str::to_owned));
            match one.kind.as_str() {
                "external" => {}
                // O interruptor desligado já é uma resposta: sem isto o obrigatório pediria para ligar e desligar.
                "boolean" => if one.required && one.default.is_none() { answers.insert(one.key.clone(), Value::Bool(false)); },
                _ if !one.options.is_empty() && !one.custom => {
                    let at = default.and_then(|value| one.options.iter().position(|option| option.value == value)).map(IndexPath::new);
                    let choices: Vec<ModelChoice> = one.options.iter().map(|option| ModelChoice { id: option.value.clone(),
                        label: option.label.clone().unwrap_or_else(|| option.value.clone()), hint: String::new() }).collect();
                    let searchable = choices.len() > 8;
                    let pick = cx.new(|cx| SelectState::new(SearchableVec::new(choices), at, window, cx).searchable(searchable));
                    let owner = one.clone();
                    subscriptions.push(cx.subscribe(&pick, move |this: &mut OpenCodeDialog, _, event: &SelectEvent<SearchableVec<ModelChoice>>, cx| {
                        let SelectEvent::Confirm(Some(value)) = event else { return };
                        if let Step::Form(form) = &mut this.step { form.answers.insert(owner.key.clone(), owner.parse(value)); }
                        cx.notify();
                    }));
                    picks.insert(one.key.clone(), pick);
                }
                _ => {
                    let placeholder = one.placeholder.clone().unwrap_or_default();
                    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(default.unwrap_or_default()));
                    texts.insert(one.key.clone(), input);
                }
            }
        }
        for input in std::iter::once(&key).chain(texts.values()) {
            subscriptions.push(cx.subscribe_in(input, window, |this: &mut OpenCodeDialog, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                _ => {}
            }));
        }
        Self { provider, method, key, texts, picks, answers, _subscriptions: subscriptions }
    }

    fn by_key(&self) -> bool { self.method.kind == "key" }

    fn typed(&self, cx: &App) -> HashMap<String, Value> {
        let mut typed = self.answers.clone();
        for one in &self.method.fields {
            if let Some(input) = self.texts.get(&one.key) { typed.insert(one.key.clone(), one.parse(&input.read(cx).value())); }
        }
        typed
    }
}

impl OpenCodeDialog {
    fn title(&self) -> String {
        match &self.step {
            Step::List => tr_shared("opencode_providers_add", &[]),
            Step::Methods(provider) => connect_title(provider),
            Step::Form(form) => connect_title(&form.provider),
            Step::Login(login) => login.title.clone(),
        }
    }

    fn saving_key(&self) -> bool { self.busy && matches!(&self.step, Step::Form(form) if form.by_key()) }

    fn start(&mut self, target: Option<Target>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Target { provider, credential, change_key }) = target else { return self.load(window, cx) };
        (self.from_row, self.change_key) = (Some(credential), change_key);
        match provider.methods.iter().find(|method| change_key && method.kind == "key").cloned() {
            Some(method) => self.pick(provider, method, window, cx),
            None => self.open(provider, window, cx),
        }
    }

    /// Um pedido por vez.
    fn ask<T: Send + 'static>(&mut self, request: impl Future<Output = Result<T, Failure>> + Send + 'static, window: &mut Window, cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, Result<T, Failure>, &mut Window, &mut Context<Self>) + 'static) {
        (self.busy, self.error) = (true, None);
        let request = self.runtime.spawn(request);
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = request.await.unwrap_or_else(|_| Err(Failure::local("delivery_uncertain")));
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                done(this, result, window, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn go(&mut self, step: Step, cx: &mut Context<Self>) {
        (self.step, self.busy, self.error, self.task) = (step, false, None, None);
        cx.notify();
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = self.api.clone();
        self.ask(async move { api.server_read(&["opencode", "providers"], &[], WAIT).await }, window, cx, |this, result, window, _| {
            match result.map(serde_json::from_value::<Listing>) {
                Ok(Ok(listing)) => {
                    if listing.installed { focus_soon(&this.search, window); }
                    this.list = Some(listing);
                }
                Ok(Err(_)) => this.error = Some(tr("invalid_response")),
                Err(error) if error.status == Some(404) => this.error = Some(tr("sessions_server_outdated")),
                Err(error) => this.error = Some(failure(&error)),
            }
        });
    }

    /// Com uma forma só de entrar, vai direto para ela.
    fn open(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        let only = match provider.methods.as_slice() { [only] => Some(only.clone()), _ => None };
        match only { Some(method) => self.pick(provider, method, window, cx), None => self.go(Step::Methods(provider), cx) }
    }

    fn open_id(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.list.as_ref().and_then(|listing| listing.providers.iter().find(|one| one.id == id)).cloned();
        if let Some(provider) = provider.filter(|_| !self.busy) { self.open(provider, window, cx); }
    }

    fn pick(&mut self, provider: Provider, method: Method, window: &mut Window, cx: &mut Context<Self>) {
        if method.kind != "key" && method.fields.iter().all(|one| one.hidden) {
            // É aqui que uma recusa do login aparece, com o botão para tentar de novo.
            self.go(Step::Methods(provider.clone()), cx);
            let defaults = collect(&method.fields, &HashMap::new()).unwrap_or_default();
            return self.sign_in(provider, method, defaults, window, cx);
        }
        let form = Form::new(provider, method, window, cx);
        if form.by_key() { focus_soon(&form.key, window); }
        self.go(Step::Form(form), cx);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return; }
        let Step::Form(form) = &self.step else { return };
        let missing = |label: &str| Some(tr_shared("opencode_providers_field_missing", &[("field", label)]));
        let answer = match collect(&form.method.fields, &form.typed(cx)) {
            Ok(answer) => answer,
            Err(field) => {
                self.error = if field.kind == "external" { Some(tr_shared("opencode_providers_link_missing", &[("field", &field.label())])) } else { missing(&field.label()) };
                cx.notify();
                return;
            }
        };
        let provider = form.provider.clone();
        if !form.by_key() {
            let method = form.method.clone();
            return self.sign_in(provider, method, answer, window, cx);
        }
        let (input, key) = (form.key.clone(), form.key.read(cx).value().trim().to_owned());
        if key.is_empty() {
            self.error = missing(&tr_shared("opencode_providers_key_label", &[]));
            cx.notify();
            return;
        }
        let mut body = json!({"key": key});
        if !answer.is_empty() { body["answer"] = Value::Object(answer); }
        if let Some(old) = &self.from_row { body["replace"] = json!(old); }
        let api = self.api.clone();
        self.ask(async move { api.server_send(reqwest::Method::POST, &["opencode", "providers", &provider.id, "key"], Some(body), WAIT).await }, window, cx,
            move |this, result, window, cx| {
                let warning = match result {
                    Ok(_) => None,
                    // A nova entrou; só a antiga não saiu.
                    Err(error) if error.code.as_deref() == Some("opencode_old_key_kept") => Some(failure(&error)),
                    Err(error) => {
                        this.error = Some(failure(&error));
                        // Sem resposta a chave pode ter entrado: a lista relida diz.
                        if error.uncertain { this.reload(None, cx); }
                        return;
                    }
                };
                input.update(cx, |input, cx| input.set_value("", window, cx));
                this.finish(warning, window, cx);
            });
    }

    fn sign_in(&mut self, provider: Provider, method: Method, answer: Map<String, Value>, window: &mut Window, cx: &mut Context<Self>) {
        let mut body = json!({"method": method.id});
        if !answer.is_empty() { body["answer"] = Value::Object(answer); }
        let title = method.label.clone().unwrap_or_else(|| connect_title(&provider));
        let (api, runtime) = (self.api.clone(), self.runtime.clone());
        self.ask(async move {
            let value = api.server_send(reqwest::Method::POST, &["opencode", "providers", &provider.id, "login"], Some(body), WAIT).await?;
            let started: Started = serde_json::from_value(value).map_err(|_| Failure::local("invalid_response"))?;
            // Montada já aqui: com o diálogo fechado antes desta resposta, é o descarte dela que cancela no servidor.
            let attempt = started.attempt.clone().map(|attempt| Attempt { api, runtime, open: true,
                place: Place { provider: provider.id, kind: started.kind.clone(), attempt } });
            Ok::<_, Failure>((started, attempt))
        }, window, cx, move |this, result, window, cx| match result {
            Ok((started, _)) if started.done => this.finish(None, window, cx),
            Ok((started, Some(attempt))) => this.wait(title, started, attempt, window, cx),
            Ok((_, None)) => this.error = Some(tr("invalid_response")),
            Err(error) => this.error = Some(failure(&error)),
        });
    }

    fn wait(&mut self, title: String, started: Started, attempt: Attempt, window: &mut Window, cx: &mut Context<Self>) {
        let url = started.url.as_deref().and_then(safe_authorize_url);
        if started.url.is_some() && url.is_none() {
            self.error = Some(tr("invalid_response"));
            return;
        }
        let placeholder = if started.code { String::new() } else { tr_shared("opencode_providers_paste_hint", &[]) };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let typed = cx.subscribe_in(&input, window, |this: &mut Self, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => this.send_code(window, cx),
            _ => {}
        });
        if let Some(url) = &url { cx.open_url(url); }
        let back = Box::new(std::mem::replace(&mut self.step, Step::List));
        self.step = Step::Login(Login { title, attempt, url, instructions: started.instructions, notice: started.notice, output: None, code: started.code,
            paste: started.paste, input, sending: None, back, _typed: typed });
        self.poll(window, cx);
    }

    /// Lê o andamento a cada segundo. Leitura que falha não encerra o login, que pode estar terminando no navegador.
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Login(login) = &self.step else { return };
        let (api, runtime, place) = (self.api.clone(), self.runtime.clone(), login.attempt.place.clone());
        self.task = Some(cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let (api, place) = (api.clone(), place.clone());
            let read = runtime.spawn(async move { api.server_read(&place.path(), &[], WAIT).await }).await.unwrap_or_else(|_| Err(Failure::local("network_error")));
            if !this.update_in(cx, |this, window, cx| this.progress(read, window, cx)).unwrap_or(false) { break; }
        }));
    }

    /// Falso quando a tentativa acabou e não há mais o que ler.
    fn progress(&mut self, read: Result<Value, Failure>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Step::Login(login) = &mut self.step else { return false };
        // A recusa já foi ao diário no pedido, e a leitura seguinte tenta de novo.
        let Ok(read) = read else { return true };
        let Ok(now) = serde_json::from_value::<Progress>(read) else {
            unreadable(&self.runtime, &self.api, "GET /api/opencode/providers/{id}/login/{kind}/{attempt}");
            return true;
        };
        if now.status == "pending" {
            let output = now.message.filter(|text| !text.trim().is_empty());
            if login.output != output {
                login.output = output;
                cx.notify();
            }
            return true;
        }
        login.attempt.open = false;
        if now.status == "complete" {
            self.finish(None, window, cx);
            return false;
        }
        self.leave_login(cx);
        self.error = Some(match now.message.filter(|_| now.status != "expired") {
            Some(reason) => format!("{} {reason}", tr_shared("opencode_providers_login_failed", &[])),
            None if now.status == "expired" => tr_shared("opencode_providers_login_expired", &[]),
            None => tr_shared("opencode_providers_login_failed", &[]),
        });
        false
    }

    /// O código da página, ou o endereço final dela. A leitura do andamento segue, e é ela que vê o login acabar.
    fn send_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (api, runtime) = (self.api.clone(), self.runtime.clone());
        let Step::Login(login) = &mut self.step else { return };
        let code = login.input.read(cx).value().trim().to_owned();
        if login.sending.is_some() || code.is_empty() { return; }
        let place = login.attempt.place.clone();
        let request = runtime.spawn(async move {
            let path: Vec<&str> = place.path().into_iter().chain(["code"]).collect();
            api.server_send(reqwest::Method::POST, &path, Some(json!({"code": code})), WAIT).await
        });
        login.sending = Some(cx.spawn_in(window, async move |this, cx| {
            let result = request.await.unwrap_or_else(|_| Err(Failure::local("delivery_uncertain")));
            let _ = this.update_in(cx, |this, window, cx| {
                let Step::Login(login) = &mut this.step else { return };
                login.sending = None;
                match result {
                    Ok(_) => login.input.update(cx, |input, cx| input.set_value("", window, cx)),
                    Err(error) => this.error = Some(failure(&error)),
                }
                cx.notify();
            });
        }));
        self.error = None;
        cx.notify();
    }

    /// Volta ao passo que começou o login; a tentativa ainda aberta é cancelada ao ser largada.
    fn leave_login(&mut self, cx: &mut Context<Self>) {
        if let Step::Login(login) = std::mem::replace(&mut self.step, Step::List) { self.go(*login.back, cx); }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = match &self.step {
            Step::Login(_) => return self.leave_login(cx),
            Step::Form(form) if form.provider.methods.len() > 1 && !self.change_key => Some(Step::Methods(form.provider.clone())),
            Step::Methods(_) | Step::Form(_) if self.from_row.is_none() => Some(Step::List),
            _ => None,
        };
        if let Some(step) = previous { return self.go(step, cx); }
        self.close(window, cx);
        // Aberto por uma linha da lista de contas, é para ela que se volta.
        if self.from_row.is_none() { let _ = self.hangar.update(cx, |hangar, cx| hangar.open_add_account(window, cx)); }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.task = None;
        if let Some(id) = self.id { window.close_dialog_by_id(id, cx); }
    }

    /// Conectou: o diálogo sai, e a lista de contas relida mostra a linha.
    fn finish(&mut self, warning: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.reload(warning, cx);
        self.close(window, cx);
    }

    fn reload(&self, warning: Option<String>, cx: &mut Context<Self>) {
        let connection = self.connection;
        let _ = self.hangar.update(cx, |hangar, cx| {
            // Trocou de servidor com o diálogo aberto: a lista na tela é de outra máquina.
            if hangar.connection != connection { return; }
            if let Some(warning) = warning { hangar.accounts.outcome = Some((warning, true)); }
            hangar.load_opencode(cx);
        });
    }

    fn render_list(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(listing) = &self.list else { return div().when(self.busy, |el| el.child(waiting(tr_shared("opencode_providers_loading", &[])))) };
        if !listing.installed {
            return div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr_shared("opencode_providers_missing", &[]));
        }
        let term = self.search.read(cx).value().to_string();
        let [connected, popular, rest] = group(&listing.providers, &term);
        let mut list = div().flex().flex_col();
        if connected.is_empty() && popular.is_empty() && rest.is_empty() {
            list = list.child(div().py(px(12.)).text_size(px(13.)).text_color(theme::muted()).whitespace_normal()
                .child(tr_shared("opencode_providers_search_empty", &[("term", term.trim())])));
        }
        for (key, part) in [("opencode_providers_connected", connected), ("opencode_providers_popular", popular), ("opencode_providers_all", rest)] {
            if part.is_empty() { continue; }
            list = list.child(div().pt(px(12.)).pb(px(4.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::muted()).child(tr_shared(key, &[])))
                .children(part.into_iter().enumerate().map(|(n, provider)| self.provider_line(provider, n == 0, cx)));
        }
        let height = (window.viewport_size().height - px(280.)).max(px(140.)).min(px(420.));
        div().flex().flex_col().gap(px(4.))
            .child(Input::new(&self.search).small().cleanable(true).aria_label(tr_shared("opencode_providers_search", &[]))
                .prefix(chrome::small_icon(IconName::Search, 14., theme::faint())))
            .child(div().id("accounts-opencode-list").max_h(height).overflow_y_scroll().child(list))
    }

    /// O conectado mostra como entrou; os outros, o botão, e também o que só tem a variável de ambiente do servidor.
    fn provider_line(&self, provider: &Provider, first: bool, cx: &mut Context<Self>) -> Div {
        let line = div().flex().items_center().gap(px(12.)).py(px(8.)).when(!first, |el| el.border_t_1().border_color(theme::border()))
            .child(logo_badge(logo(&provider.id), &provider.name, 30.))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(provider.name.clone()));
        let connect = (!provider.methods.is_empty() && provider.connections.iter().all(|one| one.kind.as_deref() == Some("env"))).then(|| {
            let id = provider.id.clone();
            div().flex_shrink_0().child(Button::new(SharedString::from(format!("accounts-opencode-connect-{}", provider.id))).outline().small()
                .icon(IconName::Plus).label(tr_shared("opencode_providers_connect", &[])).accessibility_label(connect_title(provider)).disabled(self.busy)
                .on_click(cx.listener(move |this, _, window, cx| this.open_id(&id, window, cx))))
        });
        line.children(provider.connections.iter().map(|connection| {
            let env = connection.kind.as_deref() == Some("env");
            let text = if env { format!("${}", connection.label.as_deref().unwrap_or_default()) } else { via(connection) };
            div().flex_shrink_0().px(px(6.)).py(px(1.)).rounded(px(5.)).border_1().border_color(theme::border_strong()).text_size(px(11.5))
                .text_color(theme::muted()).when(env, |el| el.font_family(theme::MONO)).child(text)
        })).children(connect)
    }

    fn render_methods(&self, provider: &Provider, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().children(provider.methods.iter().enumerate().map(|(n, method)| {
            let key = method.kind == "key";
            let title = if key { tr_shared("opencode_providers_key_label", &[]) }
                else { method.label.clone().unwrap_or_else(|| tr_shared("opencode_providers_sign_in", &[])) };
            let (provider, chosen) = (provider.clone(), method.clone());
            div().flex().items_center().gap(px(12.)).py(px(10.)).border_t_1().border_color(theme::border())
                .child(div().flex_1().min_w_0().whitespace_normal().font_weight(FontWeight::MEDIUM).child(title))
                .child(div().flex_shrink_0().child(Button::new(SharedString::from(format!("accounts-opencode-method-{n}"))).outline().small()
                    .label(tr_shared(if key { "opencode_providers_use_key" } else { "opencode_providers_sign_in" }, &[])).disabled(self.busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.pick(provider.clone(), chosen.clone(), window, cx)))))
        })).when(self.busy, |el| el.child(waiting(tr_shared("opencode_providers_loading", &[])).pt(px(8.))))
    }

    fn render_form(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let typed = form.typed(cx);
        let mut body = div().flex().flex_col().gap(px(14.));
        if form.by_key() {
            let label = tr_shared("opencode_providers_key_label", &[]);
            body = body.child(field(label.clone(), Input::new(&form.key).mask_toggle().disabled(self.busy).aria_label(label))
                .child(help(tr_shared("opencode_providers_key_stored", &[]))));
        }
        body.children(active(&form.method.fields, &typed).into_iter().filter(|one| !one.hidden).map(|one| self.render_field(form, one, &typed, cx)))
    }

    fn render_field(&self, form: &Form, one: &Field, typed: &HashMap<String, Value>, cx: &mut Context<Self>) -> Div {
        let (label, busy) = (one.label(), self.busy);
        let id = SharedString::from(format!("accounts-opencode-field-{}", one.key));
        let described = |el: Div| el.children(one.description.clone().map(help));
        match one.kind.as_str() {
            "external" => {
                let Some(url) = one.url.as_deref().and_then(safe_authorize_url) else { return div() };
                let key = one.key.clone();
                return described(div().flex().flex_col().items_start().gap(px(6.)).child(Button::new(id).outline().small().icon(IconName::ExternalLink).label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.open_url(&url);
                        if let Step::Form(form) = &mut this.step { form.answers.insert(key.clone(), Value::Bool(true)); }
                        cx.notify();
                    }))));
            }
            "boolean" => {
                let (on, key) = (value_of(one, typed).and_then(Value::as_bool) == Some(true), one.key.clone());
                return described(div().flex().flex_col().gap(px(6.)).child(Switch::new(id).checked(on).disabled(busy).label(label)
                    .on_click(cx.listener(move |this, on: &bool, _, cx| {
                        if let Step::Form(form) = &mut this.step { form.answers.insert(key.clone(), Value::Bool(*on)); }
                        cx.notify();
                    }))));
            }
            _ => {}
        }
        if let Some(pick) = form.picks.get(&one.key) {
            let chosen = value_of(one, typed).and_then(|value| one.options.iter().find(|option| same(value, &one.parse(&option.value))));
            return described(field(label.clone(), Select::new(pick).disabled(busy).placeholder(one.placeholder.clone().unwrap_or_else(|| tr("accounts_add_pick"))).accessibility_label(label)))
                .children(chosen.and_then(|option| option.description.clone()).map(help));
        }
        let Some(input) = form.texts.get(&one.key) else { return div() };
        let control = field(label.clone(), Input::new(input).disabled(busy).aria_label(label));
        described(control.when(!one.options.is_empty(), |el| el.child(div().flex().flex_wrap().gap(px(6.)).children(one.options.iter().enumerate().map(|(n, option)| {
            let (input, value) = (input.clone(), option.value.clone());
            Button::new(SharedString::from(format!("{id}-{n}"))).outline().xsmall().label(option.label.clone().unwrap_or_else(|| option.value.clone())).disabled(busy)
                .on_click(cx.listener(move |_, _, window, cx| {
                    input.update(cx, |input, cx| input.set_value(value.clone(), window, cx));
                    cx.notify();
                }))
        })))))
    }

    fn render_login(&self, login: &Login) -> Div {
        let hint = if login.url.is_some() { "opencode_providers_login_hint" } else { "opencode_providers_command_wait" };
        let again = login.url.clone().map(|url| div().flex_shrink_0().child(Button::new("accounts-opencode-open").outline().small()
            .label(tr_shared("opencode_providers_open_again", &[])).on_click(move |_, _, cx| cx.open_url(&url))));
        let answer = (login.code || login.paste).then(|| {
            let label = tr_shared(if login.code { "opencode_providers_code" } else { "opencode_providers_paste" }, &[]);
            field(label.clone(), Input::new(&login.input).disabled(login.sending.is_some()).aria_label(label))
        });
        div().flex().flex_col().gap(px(14.))
            .child(div().text_size(px(13.)).text_color(theme::muted()).whitespace_normal().child(tr_shared(hint, &[])))
            // As instruções podem trazer o código que a página pede: em bloco de código, dá para selecionar e copiar.
            .children(login.instructions.clone().filter(|text| !text.trim().is_empty()).map(|text| div().min_w_0()
                .child(TextView::markdown("accounts-opencode-instructions", crate::conversation::fenced(&text)).selectable(true).scrollable(false))))
            .children(login.output.clone().map(|text| div().min_w_0()
                .child(TextView::markdown("accounts-opencode-output", crate::conversation::fenced(&text)).selectable(true).scrollable(false))))
            .children(login.notice.clone().map(|text| settings_alert_banner(theme::Alert::Info, text)))
            .child(div().flex().items_center().justify_between().gap(px(12.)).child(waiting(tr_shared("opencode_providers_login_wait", &[]))).children(again))
            .children(answer)
    }

    /// O botão principal do passo, à direita do Voltar.
    fn action(&self, cx: &mut Context<Self>) -> Option<Button> {
        match &self.step {
            Step::List => match &self.list {
                Some(listing) if !listing.installed => Some(Button::new("accounts-opencode-agents").primary().small()
                    .label(tr_shared("opencode_providers_open_agents", &[])).on_click(cx.listener(|this, _, window, cx| {
                        this.close(window, cx);
                        let _ = this.hangar.update(cx, |hangar, cx| hangar.open_settings(Page::Harnesses, window, cx));
                    }))),
                None if !self.busy => Some(Button::new("accounts-opencode-retry").outline().small().label(tr("accounts_retry"))
                    .on_click(cx.listener(|this, _, window, cx| this.load(window, cx)))),
                _ => None,
            },
            Step::Methods(_) => None,
            Step::Form(form) => {
                let key = form.by_key();
                Some(Button::new("accounts-opencode-submit").primary().small()
                    .label(tr_shared(if key { "opencode_providers_connect" } else { "opencode_providers_sign_in" }, &[]))
                    .loading(self.busy).disabled(self.busy || (key && form.key.read(cx).value().trim().is_empty()))
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))))
            }
            Step::Login(login) => (login.code || login.paste).then(|| {
                let sending = login.sending.is_some();
                Button::new("accounts-opencode-send").outline().small()
                    .label(tr_shared(if login.code { "opencode_providers_send_code" } else { "opencode_providers_send_address" }, &[]))
                    .loading(sending).disabled(sending || login.input.read(cx).value().trim().is_empty())
                    .on_click(cx.listener(|this, _, window, cx| this.send_code(window, cx)))
            }),
        }
    }
}

fn waiting(text: String) -> Div {
    div().flex().items_center().gap(px(8.)).text_size(px(13.))
        .child(chrome::Spinner::new("accounts-opencode-waiting", IconName::LoaderCircle, px(14.), theme::accent())).child(text)
}

impl Render for OpenCodeDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let login = matches!(self.step, Step::Login(_));
        let back = Button::new("accounts-opencode-back").ghost().small().disabled(self.saving_key())
            .map(|el| if login { el.label(tr("cancel")) } else { el.icon(IconName::ArrowLeft).label(tr("settings_back")) })
            .on_click(cx.listener(|this, _, window, cx| this.back(window, cx)));
        let body = match &self.step {
            Step::List => self.render_list(window, cx),
            Step::Methods(provider) => self.render_methods(provider, cx),
            Step::Form(form) => self.render_form(form, cx),
            Step::Login(login) => self.render_login(login),
        };
        let action = self.action(cx);
        div().flex().flex_col().gap(px(14.)).child(body)
            .children(self.error.clone().map(|text| settings_alert_banner(theme::Alert::Danger, text)))
            .child(div().flex().items_center().justify_between().gap(px(8.)).child(back).children(action))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn fields(value: Value) -> Vec<Field> { serde_json::from_value(value).expect("synthetic fields") }

    fn typed(pairs: &[(&str, Value)]) -> HashMap<String, Value> { pairs.iter().map(|(key, value)| ((*key).to_owned(), value.clone())).collect() }

    fn providers() -> Vec<Provider> {
        serde_json::from_value::<Listing>(json!({"installed": true, "providers": [
            {"id": "openai", "name": "OpenAI", "popular": true, "methods": [{"type": "oauth", "id": "chatgpt", "label": "ChatGPT", "fields": []}],
                "connections": [{"id": "crd_1", "type": "oauth", "label": "ChatGPT", "problem": "sign in again"}]},
            {"id": "opencode-go", "name": "OpenCode Go", "popular": false, "methods": [{"type": "key", "id": null, "label": null, "fields": []}],
                "connections": [{"id": "crd_2", "type": "key", "label": null, "problem": null}, {"id": null, "type": "env", "label": "GO_KEY", "problem": null}]},
            {"id": "anthropic", "name": "Anthropic", "popular": true, "methods": [], "connections": []},
            {"id": "zeta", "name": "Zeta", "popular": false, "methods": [], "connections": []}]})).expect("synthetic listing").providers
    }

    #[test]
    fn a_field_follows_the_answer_or_the_default_of_the_one_it_depends_on() {
        let all = fields(json!([{"key": "mode", "type": "string", "default": "cloud"},
            {"key": "url", "type": "string", "when": [{"key": "mode", "op": "eq", "value": "own"}]},
            {"key": "region", "type": "string", "when": [{"key": "mode", "op": "neq", "value": "own"}]},
            {"key": "level", "type": "number", "default": 3},
            {"key": "deep", "type": "boolean", "when": [{"key": "level", "op": "eq", "value": 3}]}]));
        let shown = |answers: &[(&str, Value)]| active(&all, &typed(answers)).iter().map(|one| one.key.clone()).collect::<Vec<_>>();
        assert_eq!(shown(&[]), ["mode", "region", "level", "deep"]);
        assert_eq!(shown(&[("mode", json!("own")), ("level", json!(4.0))]), ["mode", "url", "level"]);
        assert!(shown(&[("level", json!(3.0))]).contains(&"deep".to_owned()), "3.0 vale como 3");
    }

    #[test]
    fn a_condition_on_an_unanswered_or_hidden_field_never_holds() {
        let all = fields(json!([{"key": "mode", "type": "string"},
            {"key": "region", "type": "string", "when": [{"key": "mode", "op": "neq", "value": "own"}]},
            {"key": "zone", "type": "string", "when": [{"key": "region", "op": "eq", "value": "br"}]}]));
        let shown = |answers: &[(&str, Value)]| active(&all, &typed(answers)).iter().map(|one| one.key.clone()).collect::<Vec<_>>();
        assert_eq!(shown(&[("mode", json!(""))]), ["mode"]);
        assert_eq!(shown(&[("mode", json!("cloud")), ("region", json!("br"))]), ["mode", "region", "zone"]);
        assert_eq!(shown(&[("mode", json!("own")), ("region", json!("br"))]), ["mode"]);
    }

    #[test]
    fn answers_keep_the_type_of_the_field_and_name_the_missing_one() {
        let all = fields(json!([{"key": "url", "type": "string", "title": "Endereço", "required": true}, {"key": "port", "type": "integer"},
            {"key": "note", "type": "string"}, {"key": "from", "type": "string", "hidden": true, "default": "hangar"},
            {"key": "docs", "type": "external", "url": "https://example.com"}]));
        let port = |text: &str| all[1].parse(text);
        let answer = |pairs: &[(&str, Value)]| collect(&all, &typed(pairs)).map(Value::Object).map_err(Field::label);
        assert_eq!(answer(&[("url", all[0].parse(" https://a ")), ("port", port("8080")), ("note", json!("")), ("docs", json!(true))]),
            Ok(json!({"url": "https://a", "port": 8080, "from": "hangar", "docs": true})));
        assert_eq!(answer(&[("url", json!("  "))]), Err("Endereço".to_owned()));
        assert_eq!(answer(&[("url", json!("a")), ("port", port("80a"))]), Err("port".to_owned()));
        assert_eq!(answer(&[("url", json!("a"))]), Err("docs".to_owned()), "o link ainda não foi aberto");
    }

    #[test]
    fn connected_providers_leave_the_other_groups_and_the_search_reads_name_and_id() {
        let list = providers();
        let ids = |term: &str| group(&list, term).map(|part| part.iter().map(|one| one.id.clone()).collect::<Vec<_>>());
        assert_eq!(ids(""), [vec!["openai".to_owned(), "opencode-go".to_owned()], vec!["anthropic".to_owned()], vec!["zeta".to_owned()]]);
        assert_eq!(ids(" CODE-g "), [vec!["opencode-go".to_owned()], Vec::new(), Vec::new()]);
    }

    #[test]
    fn each_connection_is_a_row_and_only_what_opencode_stores_can_be_changed() {
        let rows = rows(&providers());
        assert_eq!(rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["opencode:openai:crd_1", "opencode:opencode-go:crd_2", "opencode:opencode-go:GO_KEY"]);
        let (line, marks) = &rows[0].subtitle;
        assert!(marks.iter().any(|(range, tone)| line[range.clone()] == tr_shared("opencode_providers_needs_auth", &[]) && *tone == Tone::Warn));
        let linked: Vec<&Linked> = rows.iter().filter_map(|row| row.opencode.as_ref()).collect();
        assert!(linked[0].sign_in && !linked[0].change_key);
        assert!(!linked[1].sign_in && linked[1].change_key && linked[1].credential.is_some());
        assert!(linked[2].credential.is_none() && !linked[2].change_key);
        assert!(rows.iter().all(|row| row.filter == Filter::Other && row.resets == Some(0)));
    }
}
