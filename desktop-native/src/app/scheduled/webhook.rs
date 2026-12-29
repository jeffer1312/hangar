//! O gatilho por webhook na tarefa: formulário, avisos recebidos e credenciais. A regra repete `packages/core/src/webhookTrigger.ts`.
use super::editor::field;
use super::*;

const EVENT: &str = "headers.x-github-event";
const RESULT: &str = "body.workflow_run.conclusion";
const BRANCH: &str = "body.workflow_run.head_branch";
const ORIGIN: &str = "body.workflow_run.event";
const LINK: &str = "body.workflow_run.html_url";
const COMMIT: &str = "body.workflow_run.head_sha";
const WORKFLOW: &str = "body.workflow_run.name";
const WHOLE: &str = "body";
/// Os campos do aviso do GitHub Actions que as telas chamam pelo nome; os quatro primeiros são os das condições prontas.
const FIELDS: [(&str, &str); 8] = [
    (EVENT, "scheduled_webhook_field_event"),
    (RESULT, "scheduled_webhook_field_result"),
    (BRANCH, "scheduled_webhook_field_branch"),
    (ORIGIN, "scheduled_webhook_field_origin"),
    (LINK, "scheduled_webhook_field_link"),
    (COMMIT, "scheduled_webhook_field_commit"),
    (WORKFLOW, "scheduled_webhook_field_workflow"),
    (WHOLE, "scheduled_webhook_field_whole"),
];
const OPS: [(&str, &str); 5] = [
    ("eq", "scheduled_webhook_op_eq"),
    ("ne", "scheduled_webhook_op_ne"),
    ("in", "scheduled_webhook_op_in"),
    ("starts_with", "scheduled_webhook_op_starts_with"),
    ("exists", "scheduled_webhook_op_exists"),
];
const MAX_CONDITIONS: usize = 16;

/// Se a máquina recebe avisos agora; servidor antigo não manda.
#[derive(Clone, Deserialize)]
pub(super) struct Capability {
    pub(super) available: bool,
    pub(super) reason: Option<String>,
}

/// Saem uma vez só. `url` nula: o endereço continua o mesmo, e só o segredo é novo.
#[derive(Deserialize)]
pub(super) struct Credentials {
    url: Option<String>,
    secret: Option<String>,
}

#[derive(Deserialize)]
struct Delivery {
    id: i64,
    received_at: String,
    outcome: String,
    reason: Option<String>,
    detail: Option<String>,
    count: u64,
    event: Option<String>,
    session: Option<String>,
}

pub(super) fn ci_failed() -> Value {
    json!({
        "source": "github",
        "signature": signature(),
        "filters": [
            {"path": EVENT, "op": "eq", "value": "workflow_run"},
            {"path": RESULT, "op": "in", "value": ["failure", "timed_out", "startup_failure"]},
            {"path": BRANCH, "op": "eq", "value": "main"},
            {"path": ORIGIN, "op": "eq", "value": "push"},
        ],
        "coalesce": {"key": COMMIT, "minutes": 2},
        "replay_key": "headers.x-github-delivery",
    })
}

fn other() -> Value {
    json!({"source": "other", "signature": signature(), "filters": [], "coalesce": null, "replay_key": null})
}

fn signature() -> Value {
    json!({"header": "x-hub-signature-256", "prefix": "sha256=", "encoding": "hex"})
}

fn filters(trigger: &Value) -> &[Value] {
    trigger["filters"].as_array().map_or(&[], Vec::as_slice)
}

/// O valor como a pessoa o escreve: a lista de "é um de" separada por vírgula.
fn filter_text(filter: &Value) -> String {
    match &filter["value"] {
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
        value => value.as_str().unwrap_or_default().to_owned(),
    }
}

fn filter_from(path: &str, op: &str, text: &str) -> Value {
    match op {
        "exists" => json!({"path": path, "op": op}),
        "in" => {
            let items: Vec<_> = text.split(',').map(str::trim).filter(|item| !item.is_empty()).collect();
            json!({"path": path, "op": op, "value": items})
        }
        _ => json!({"path": path, "op": op, "value": text}),
    }
}

fn is_ci_failed(trigger: &Value) -> bool {
    let same = |a: &Value, b: &Value| a["path"] == b["path"] && a["op"] == b["op"] && filter_text(a) == filter_text(b);
    let preset = ci_failed();
    let (mine, ready) = (filters(trigger), filters(&preset));
    trigger["source"] == "github" && mine.len() == ready.len() && mine.iter().zip(ready).all(|(a, b)| same(a, b))
}

fn valid_path(path: &str) -> bool {
    let mut parts = path.split('.');
    let root = matches!(parts.next(), Some("body" | "headers" | "query"));
    let mut rest = parts.peekable();
    root && rest.peek().is_some()
        && rest.all(|part| part.chars().next().is_some_and(|c| !c.is_whitespace()) && !part.contains(['{', '}']))
}

/// A tela não mostra o campo: escolher o aviso pronto de novo não o apaga.
fn keep_continue_by(mut preset: Value, continue_by: &Value) -> Value {
    if !continue_by.is_null() {
        preset["continue_by"] = continue_by.clone();
    }
    preset
}

/// Numa sessão que já existe todo aviso já cai na mesma conversa, e o servidor recusa o campo.
pub(super) fn for_target(mut trigger: Value, target: &Value) -> Value {
    if target["kind"] == "session" && let Some(trigger) = trigger.as_object_mut() {
        trigger.remove("continue_by");
    }
    trigger
}

/// A chave do texto que diz o que falta preencher.
pub(super) fn invalid(trigger: &Value) -> Option<&'static str> {
    let filters = filters(trigger);
    let incomplete = |f: &Value| {
        !valid_path(f["path"].as_str().unwrap_or_default()) || (f["op"] != "exists" && filter_text(f).is_empty())
    };
    if filters.len() > MAX_CONDITIONS || filters.iter().any(incomplete) {
        return Some("scheduled_webhook_invalid_conditions");
    }
    if let Some(header) = trigger["signature"]["header"].as_str()
        && !((1..=128).contains(&header.len()) && header.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    {
        return Some("scheduled_webhook_invalid_signature");
    }
    let join = &trigger["coalesce"];
    let joins = join.is_null()
        || (valid_path(join["key"].as_str().unwrap_or_default())
            && join["minutes"].as_u64().is_some_and(|n| (1..=60).contains(&n)));
    (!joins).then_some("scheduled_webhook_invalid_join")
}

/// Os eventos a marcar no GitHub; sem condição de evento, todos.
fn events_text(trigger: &Value) -> String {
    let event = filters(trigger).iter().find(|f| {
        f["path"].as_str().is_some_and(|path| path.eq_ignore_ascii_case(EVENT)) && matches!(f["op"].as_str(), Some("eq" | "in"))
    });
    let name = |event: &str| if event == "workflow_run" { t("scheduled_webhook_event_workflow_run") } else { event.to_owned() };
    event.map_or_else(|| t("scheduled_webhook_event_all"), |f| filter_text(f).split(", ").map(name).collect::<Vec<_>>().join(", "))
}

fn field_name(path: &str) -> String {
    FIELDS.iter().find(|(known, _)| *known == path).map_or_else(|| path.to_owned(), |(_, key)| t(key))
}

/// O pedido na lista, com o nome do campo no lugar de `{{campo}}`.
pub(super) fn prompt_text(prompt: &str) -> String {
    let (mut out, mut rest) = (String::new(), prompt);
    while let Some((before, tail)) = rest.split_once("{{") {
        let Some((path, after)) = tail.split_once("}}").filter(|(path, _)| !path.is_empty() && !path.contains(['{', '}'])) else {
            out.push_str(before);
            out.push_str("{{");
            rest = tail;
            continue;
        };
        out.push_str(before);
        out.push_str(&field_name(path.trim()));
        rest = after;
    }
    out + rest
}

pub(super) fn default_prompt() -> String {
    tr_shared(
        "scheduled_webhook_default_prompt",
        &[("link", &format!("{{{{{LINK}}}}}")), ("commit", &format!("{{{{{COMMIT}}}}}"))],
    )
}

pub(super) fn schedule_text(trigger: &Value) -> String {
    if trigger["source"] != "github" {
        return t("scheduled_webhook");
    }
    let github = t("scheduled_webhook_schedule_github");
    if is_ci_failed(trigger) { format!("{github} · {}", t("scheduled_webhook_ci")) } else { github }
}

/// Por que a máquina não recebe avisos; motivo que este app não conhece aparece cru.
pub(super) fn capability_text(reason: Option<&str>) -> String {
    t(match reason {
        Some("connect_unlinked" | "connect_off" | "machine_refused") => "scheduled_webhook_off_connect",
        Some("machine_pending") => "scheduled_webhook_off_pending",
        Some("service_old") => "scheduled_webhook_off_old",
        Some("automation_off") => "scheduled_automatic_off",
        Some("keyring_locked") => "scheduled_webhook_off_locked",
        Some("keyring_lost") => "scheduled_webhook_off_lost",
        Some("keyring_unsupported") => "scheduled_webhook_off_unsupported",
        _ => return tr_shared("scheduled_webhook_off_service", &[("reason", reason.unwrap_or_default())]),
    })
}

pub(super) fn problem_text(problem: &str) -> String {
    t(match problem {
        "hook_quota" => "scheduled_webhook_problem_quota",
        "secret_unreadable" => "scheduled_webhook_problem_secret",
        _ => "scheduled_webhook_problem_address",
    })
}

/// O texto da chave, ou o valor cru quando o servidor é mais novo que o app.
fn known(key: String, raw: &str) -> String {
    let text = t(&key);
    if text == key { raw.to_owned() } else { text }
}

/// O servidor manda "caminho op valor"; o que este app não reconhece aparece cru.
fn condition_text(detail: &str) -> String {
    let mut parts = detail.splitn(3, ' ');
    let (Some(path), Some(op)) = (parts.next(), parts.next()) else { return detail.to_owned() };
    let Some((_, key)) = OPS.iter().find(|(known, _)| *known == op) else { return detail.to_owned() };
    let value = parts.next().map(|value| format!(" {value}")).unwrap_or_default();
    format!("{} {}{value}", field_name(path), t(key))
}

fn delivery_text(row: &Delivery) -> String {
    let outcome = match row.outcome.as_str() {
        "waiting" | "ignored" | "lost" => t(&format!("scheduled_webhook_outcome_{}", row.outcome)),
        other => known(format!("scheduled_status_{other}"), other),
    };
    let reason = match row.reason.as_deref() {
        Some("filter") => Some(tr_shared("scheduled_webhook_reason_filter", &[("condition", &condition_text(row.detail.as_deref().unwrap_or_default()))])),
        Some(reason) => Some(known(format!("scheduled_webhook_reason_{reason}"), reason)),
        None => row.detail.clone().filter(|_| matches!(row.outcome.as_str(), "failed" | "uncertain")),
    };
    let count = if row.count > 1 { format!("{} × ", row.count) } else { String::new() };
    format!("{count}{outcome}{}", reason.map(|why| format!(": {why}")).unwrap_or_default())
}

/// A sessão que cadastra o webhook, na pasta e com o agente da tarefa. Só de leitura não roda o comando que cadastra.
fn agent_session(launch: &Value, prompt: &str, suffix: &str) -> Value {
    let mut body = launch.clone();
    if let Some(fields) = body.as_object_mut() {
        fields.remove("code_mode");
        fields.remove("read_only");
    }
    body["name"] = json!(format!("webhook-{suffix}"));
    body["initial_prompt"] = json!(prompt);
    body
}

struct Condition {
    /// Condição pronta: o nome no lugar do caminho.
    known: Option<&'static str>,
    path: Entity<InputState>,
    op: &'static str,
    value: Entity<InputState>,
}

pub(super) struct Form {
    pub(super) github: bool,
    conditions: Vec<Condition>,
    signed: bool,
    header: Entity<InputState>,
    prefix: Entity<InputState>,
    encoding: &'static str,
    minutes: Entity<InputState>,
    key: Entity<InputState>,
    replay_key: Value,
    /// Sem controle na tela: quem agenda por agente o escolhe, e a edição o devolve como veio.
    continue_by: Value,
}

fn input(value: &str, placeholder: String, window: &mut Window, cx: &mut Context<Editor>) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(value.to_owned()).placeholder(placeholder));
    cx.subscribe(&input, |_: &mut Editor, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); }).detach();
    input
}

fn condition(filter: &Value, window: &mut Window, cx: &mut Context<Editor>) -> Condition {
    let path = filter["path"].as_str().unwrap_or_default();
    Condition {
        known: FIELDS[..4].iter().find(|(known, _)| *known == path).map(|(_, key)| *key),
        path: input(path, t("scheduled_webhook_condition_field_hint"), window, cx),
        op: OPS.iter().find(|(op, _)| filter["op"] == *op).map_or("eq", |(op, _)| *op),
        value: input(&filter_text(filter), t("scheduled_webhook_condition_value"), window, cx),
    }
}

impl Form {
    pub(super) fn new(trigger: &Value, window: &mut Window, cx: &mut Context<Editor>) -> Self {
        let signed = !trigger["signature"].is_null();
        let look = if signed { trigger["signature"].clone() } else { signature() };
        let join = &trigger["coalesce"];
        let github = trigger["source"] == "github";
        let key = join["key"].as_str().unwrap_or(if github { COMMIT } else { "" });
        Self {
            github,
            conditions: filters(trigger).iter().map(|filter| condition(filter, window, cx)).collect(),
            signed,
            header: input(look["header"].as_str().unwrap_or_default(), String::new(), window, cx),
            prefix: input(look["prefix"].as_str().unwrap_or_default(), String::new(), window, cx),
            encoding: if look["encoding"] == "base64" { "base64" } else { "hex" },
            minutes: input(&join["minutes"].as_u64().unwrap_or(0).to_string(), String::new(), window, cx),
            key: input(key, "body.id".into(), window, cx),
            replay_key: trigger["replay_key"].clone(),
            continue_by: trigger["continue_by"].clone(),
        }
    }

    pub(super) fn trigger(&self, cx: &App) -> Value {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let filters: Vec<_> = self.conditions.iter().map(|c| filter_from(&text(&c.path), c.op, &text(&c.value))).collect();
        let signature = self.signed.then(|| {
            json!({"header": text(&self.header), "prefix": self.prefix.read(cx).value().to_string(), "encoding": self.encoding})
        });
        let minutes = text(&self.minutes);
        // O que não é número segue como texto, e `invalid` recusa.
        let coalesce = match minutes.parse::<u64>() {
            Ok(0) => None,
            _ if minutes.is_empty() => None,
            Ok(n) => Some(json!({"key": text(&self.key), "minutes": n})),
            Err(_) => Some(json!({"key": text(&self.key), "minutes": minutes})),
        };
        let mut trigger = json!({
            "source": if self.github { "github" } else { "other" },
            "signature": signature,
            "filters": filters,
            "coalesce": coalesce,
            "replay_key": self.replay_key,
        });
        // Servidor anterior recusa o campo que não conhece, mesmo nulo.
        if !self.continue_by.is_null() {
            trigger["continue_by"] = self.continue_by.clone();
        }
        trigger
    }

    /// As partes do aviso que entram no pedido, no lugar do cursor.
    pub(super) fn chips(&self, off: bool, cx: &mut Context<Editor>) -> Div {
        let fields: &[&'static str] = if self.github { &[LINK, COMMIT, WORKFLOW, WHOLE] } else { &[WHOLE] };
        div().flex().flex_wrap().gap(px(6.)).children(fields.iter().map(|&path| {
            Button::new(SharedString::from(format!("scheduled-webhook-insert-{path}")))
                .outline()
                .small()
                .icon(IconName::Plus)
                .label(field_name(path))
                .disabled(off)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.prompt.update(cx, |prompt, cx| prompt.insert(format!("{{{{{path}}}}}"), window, cx));
                }))
        }))
    }

    pub(super) fn render(&self, capability: Option<&Capability>, off: bool, cx: &mut Context<Editor>) -> Div {
        let source = div().flex().gap_2().children([(true, "scheduled_webhook_github"), (false, "scheduled_webhook_other")].map(|(github, key)| {
            Button::new(key)
                .outline()
                .small()
                .flex_1()
                .label(t(key))
                .selected(self.github == github)
                .disabled(off)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.webhook.github != github {
                        this.webhook = Form::new(&if github { ci_failed() } else { other() }, window, cx);
                        this.fill_example(window, cx);
                        cx.notify();
                    }
                }))
        }));
        div()
            .flex()
            .flex_col()
            .gap_4()
            .when_some(capability.filter(|c| !c.available), |el, c| {
                el.child(settings_alert_banner(theme::Alert::Warning, capability_text(c.reason.as_deref())).id("scheduled-webhook-off").role(Role::Alert))
            })
            .child(field("scheduled_webhook_source", source.into_any_element()))
            .when(self.github, |el| el.child(field("scheduled_webhook_notice", self.notice_picker(off, cx))))
            .child(self.conditions(off, cx))
            .child(self.signature(off, cx))
            .child(self.join(off))
            .child(muted(t("scheduled_webhook_kept_hint")))
    }

    fn notice_picker(&self, off: bool, cx: &mut Context<Editor>) -> AnyElement {
        let ready = is_ci_failed(&self.trigger(cx));
        let editor = cx.entity().downgrade();
        Button::new("scheduled-webhook-notice")
            .outline()
            .w_full()
            .label(t(if ready { "scheduled_webhook_ci" } else { "scheduled_webhook_custom" }))
            .dropdown_caret(true)
            .disabled(off)
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                let editor = editor.clone();
                let menu = sidebar::menu_style(menu).item(
                    PopupMenuItem::new(t("scheduled_webhook_ci")).checked(ready).on_click(move |_, window, cx| {
                        let _ = editor.update(cx, |this, cx| {
                            let preset = keep_continue_by(ci_failed(), &this.webhook.continue_by);
                            this.webhook = Form::new(&preset, window, cx);
                            cx.notify();
                        });
                    }),
                );
                if ready { menu } else { menu.item(PopupMenuItem::new(t("scheduled_webhook_custom")).checked(true)) }
            })
            .into_any_element()
    }

    fn conditions(&self, off: bool, cx: &mut Context<Editor>) -> Div {
        let rows: Vec<_> = self.conditions.iter().map(|row| self.condition_row(row, off, cx)).collect();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(t("scheduled_webhook_only_when")))
            .children(rows)
            .when(self.conditions.is_empty(), |el| el.child(muted(t("scheduled_webhook_condition_none"))))
            .child(
                Button::new("scheduled-webhook-condition-add")
                    .ghost()
                    .small()
                    .self_start()
                    .icon(IconName::Plus)
                    .label(t("scheduled_webhook_condition_add"))
                    .disabled(off || self.conditions.len() >= MAX_CONDITIONS)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let row = condition(&json!({"path": "", "op": "eq", "value": ""}), window, cx);
                        this.webhook.conditions.push(row);
                        cx.notify();
                    })),
            )
            .child(muted(t("scheduled_webhook_conditions_hint")))
    }

    fn condition_row(&self, row: &Condition, off: bool, cx: &mut Context<Editor>) -> Div {
        let (id, op) = (row.value.entity_id(), row.op);
        let name = row.known.map_or_else(|| row.path.read(cx).value().to_string(), t);
        let editor = cx.entity().downgrade();
        let op_name = OPS.iter().find(|(known, _)| *known == op).map_or_else(String::new, |(_, key)| t(key));
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(match row.known {
                Some(key) => div().w(px(170.)).flex_shrink_0().text_sm().child(t(key)),
                None => div().w(px(170.)).flex_shrink_0().child(
                    Input::new(&row.path).disabled(off).aria_label(t("scheduled_webhook_condition_field")),
                ),
            })
            .child(
                Button::new(SharedString::from(format!("scheduled-webhook-op-{id}")))
                    .outline()
                    .w(px(130.))
                    .flex_shrink_0()
                    .accessibility_label(format!("{}: {op_name}", t("scheduled_webhook_condition_op")))
                    .label(op_name)
                    .dropdown_caret(true)
                    .disabled(off)
                    .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
                        OPS.iter().fold(sidebar::menu_style(menu), |menu, &(choice, key)| {
                            let editor = editor.clone();
                            menu.item(PopupMenuItem::new(t(key)).checked(choice == op).on_click(move |_, _, cx| {
                                let _ = editor.update(cx, |this, cx| {
                                    if let Some(row) = this.webhook.conditions.iter_mut().find(|row| row.value.entity_id() == id) {
                                        row.op = choice;
                                    }
                                    cx.notify();
                                });
                            }))
                        })
                    }),
            )
            .child(div().flex_1().min_w_0().when(op != "exists", |el| {
                el.child(Input::new(&row.value).disabled(off).aria_label(format!("{}: {name}", t("scheduled_webhook_condition_value"))))
                    .when(op == "in", |el| el.child(div().text_xs().text_color(theme::muted()).child(t("scheduled_webhook_condition_values_hint"))))
            }))
            .child(
                Button::new(SharedString::from(format!("scheduled-webhook-condition-remove-{id}")))
                    .ghost()
                    .small()
                    .icon(IconName::Close)
                    .accessibility_label(format!("{}: {name}", t("scheduled_webhook_condition_remove")))
                    .disabled(off)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.webhook.conditions.retain(|row| row.value.entity_id() != id);
                        cx.notify();
                    })),
            )
    }

    fn signature(&self, off: bool, cx: &mut Context<Editor>) -> Div {
        let hint = if self.signed { "scheduled_webhook_signature_hint" } else { "scheduled_webhook_signature_off" };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                Checkbox::new("scheduled-webhook-signature")
                    .label(t("scheduled_webhook_signature"))
                    .checked(self.signed)
                    .disabled(off)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.webhook.signed = *checked;
                        cx.notify();
                    })),
            )
            .child(muted(t(hint)))
            .when(self.signed && !self.github, |el| {
                let text = |input: &Entity<InputState>, key: &'static str| {
                    div().flex_1().child(field(key, Input::new(input).disabled(off).aria_label(t(key)).into_any_element()))
                };
                let format = div().flex().gap_2().children(
                    [("hex", "scheduled_webhook_signature_hex"), ("base64", "scheduled_webhook_signature_base64")].map(|(value, key)| {
                        Button::new(key)
                            .outline()
                            .small()
                            .flex_1()
                            .label(t(key))
                            .selected(self.encoding == value)
                            .disabled(off)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.webhook.encoding = value;
                                cx.notify();
                            }))
                    }),
                );
                el.child(
                    div()
                        .flex()
                        .gap_3()
                        .child(text(&self.header, "scheduled_webhook_signature_header"))
                        .child(text(&self.prefix, "scheduled_webhook_signature_prefix")),
                )
                .child(field("scheduled_webhook_signature_format", format.into_any_element()))
            })
    }

    fn join(&self, off: bool) -> Div {
        let hint = if self.github { "scheduled_webhook_join_hint" } else { "scheduled_webhook_join_other_hint" };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(t("scheduled_webhook_join_for"))
                    .child(div().w(px(64.)).child(Input::new(&self.minutes).disabled(off).aria_label(t("scheduled_webhook_join_for"))))
                    .child(t("scheduled_minutes")),
            )
            .when(!self.github, |el| {
                let key = "scheduled_webhook_join_field";
                el.child(field(key, Input::new(&self.key).disabled(off).aria_label(t(key)).into_any_element()))
            })
            .child(muted(t(hint)))
    }
}

/// O passo depois de criar ou trocar: as credenciais só existem aqui e somem com o diálogo.
struct Connect {
    api: Api,
    runtime: Arc<Runtime>,
    host: WeakEntity<Hangar>,
    machine: String,
    task: Task,
    credentials: Credentials,
    copied: Option<&'static str>,
    busy: bool,
    error: Option<String>,
}

impl Connect {
    fn ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let prompt = tr_shared("scheduled_webhook_ask_agent_prompt", &[("name", &self.task.name), ("id", &self.task.id)]);
        let (api, target) = (self.api.clone(), self.task.target.clone());
        run(
            &self.runtime,
            async move {
                if let (true, Some(name)) = (target["kind"] == "session", target["name"].as_str()) {
                    api.send(name, &prompt).await?;
                    return Ok(json!({"name": name}));
                }
                let id = crate::app::accounts::idempotency_key();
                let body = agent_session(&target["launch"], &prompt, &id[..6]);
                api.server_send(reqwest::Method::POST, &["sessions"], Some(body), 120).await
            },
            window,
            cx,
            |this, result, window, cx| {
                this.busy = false;
                match result {
                    Ok(session) => {
                        window.close_dialog(cx);
                        let name = session["name"].as_str().unwrap_or_default().to_owned();
                        open_session(&this.host, &this.machine, &name, serde_json::from_value(session).ok(), window, cx);
                    }
                    Err(error) => this.error = Some(failure(&error)),
                }
            },
        );
        cx.notify();
    }

    fn copy_row(&self, key: &'static str, shown: String, value: String, cx: &mut Context<Self>) -> AnyElement {
        let label = if self.copied == Some(key) { "scheduled_webhook_copied" } else { "scheduled_webhook_copy" };
        field(
            key,
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::inset())
                        .font_family(theme::MONO)
                        .text_size(px(12.))
                        .truncate()
                        .child(shown),
                )
                .child(
                    Button::new(SharedString::from(format!("{key}-copy")))
                        .outline()
                        .small()
                        .icon(IconName::Copy)
                        .label(t(label))
                        .accessibility_label(format!("{}: {}", t(label), t(key)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                            this.copied = Some(key);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}

impl Render for Connect {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let github = self.task.schedule["source"] == "github";
        let hint = match (&self.credentials.url, github) {
            (None, _) => "scheduled_webhook_secret_only_hint",
            (_, true) => "scheduled_webhook_connect_github_hint",
            _ => "scheduled_webhook_connect_other_hint",
        };
        let (url, secret) = (self.credentials.url.clone(), self.credentials.secret.clone());
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(muted(t(hint)))
            .children(url.map(|url| self.copy_row("scheduled_webhook_address", url.clone(), url, cx)))
            .children(secret.map(|secret| {
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(self.copy_row("scheduled_webhook_secret", "•".repeat(24), secret, cx))
                    .child(muted(t("scheduled_webhook_secret_hint")))
            }))
            .when(github, |el| {
                el.child(field("scheduled_webhook_event", div().text_sm().child(events_text(&self.task.schedule)).into_any_element()))
            })
            .when_some(self.error.clone(), |el, error| el.child(alert("scheduled-webhook-connect-error", error)))
            .child(
                div()
                    .pt_3()
                    .border_t_1()
                    .border_color(theme::border())
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(github, |el| {
                        el.child(
                            Button::new("scheduled-webhook-ask")
                                .outline()
                                .label(t("scheduled_webhook_ask_agent"))
                                .loading(self.busy)
                                .disabled(self.busy)
                                .on_click(cx.listener(|this, _, window, cx| this.ask(window, cx))),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("scheduled-webhook-done")
                            .primary()
                            .label(t("scheduled_webhook_done"))
                            .disabled(self.busy)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
            .when(github, |el| el.child(muted(t("scheduled_webhook_ask_agent_hint"))))
    }
}

struct Deliveries {
    api: Api,
    runtime: Arc<Runtime>,
    host: WeakEntity<Hangar>,
    machine: String,
    timezone: String,
    task: String,
    name: String,
    rows: Option<Vec<Delivery>>,
    loading: bool,
    error: Option<String>,
}

impl Deliveries {
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.error = None;
        let (api, id) = (self.api.clone(), self.task.clone());
        run(
            &self.runtime,
            async move {
                let mut reply = api.server_read(&["scheduled-tasks", &id, "webhook", "deliveries"], &[], 20).await?;
                serde_json::from_value::<Vec<Delivery>>(reply["deliveries"].take()).map_err(|_| Failure::local(tr("invalid_response")))
            },
            window,
            cx,
            |this, result, _, _| {
                this.loading = false;
                match result {
                    Ok(rows) => this.rows = Some(rows),
                    Err(error) => this.error = Some(failure(&error)),
                }
            },
        );
        cx.notify();
    }

    fn row(&self, row: &Delivery) -> Div {
        let when = [Some(display_time(&row.received_at, &self.timezone)), row.event.clone()];
        let open = row.session.clone().map(|name| {
            let (host, machine) = (self.host.clone(), self.machine.clone());
            Button::new(SharedString::from(format!("scheduled-webhook-open-{}", row.id)))
                .outline()
                .small()
                .label(t("scheduled_last_session"))
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    open_session(&host, &machine, &name, None, window, cx);
                })
        });
        div()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().whitespace_normal().child(delivery_text(row)))
                    .child(div().text_xs().text_color(theme::muted()).child(when.into_iter().flatten().collect::<Vec<_>>().join(" · "))),
            )
            .children(open)
    }
}

impl Render for Deliveries {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = match &self.rows {
            Some(rows) if rows.is_empty() => muted(t("scheduled_webhook_deliveries_empty")).into_any_element(),
            Some(rows) => div()
                .id("scheduled-webhook-deliveries")
                .max_h(px(420.))
                .overflow_y_scroll()
                .children(rows.iter().map(|row| self.row(row)))
                .into_any_element(),
            None if self.loading => {
                div().id("scheduled-webhook-loading").role(Role::Status).child(muted(t("scheduled_webhook_deliveries_loading"))).into_any_element()
            }
            None => div().into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(muted(format!("{} · {}", self.name, t("scheduled_webhook_deliveries_hint"))))
            .when_some(self.error.clone(), |el, error| el.child(alert("scheduled-webhook-deliveries-error", error)))
            .child(list)
            .child(
                Button::new("scheduled-webhook-refresh")
                    .outline()
                    .small()
                    .self_start()
                    .icon(IconName::RefreshCw)
                    .label(t("scheduled_webhook_refresh"))
                    .loading(self.loading)
                    .disabled(self.loading)
                    .on_click(cx.listener(|this, _, window, cx| this.load(window, cx))),
            )
    }
}

impl TaskPage {
    pub(super) fn show_credentials(&self, task: Task, credentials: Credentials, window: &mut Window, cx: &mut Context<Self>) {
        let title = if task.schedule["source"] == "github" { "scheduled_webhook_connect_github" } else { "scheduled_webhook_connect_other" };
        let (api, runtime, host, machine) = (self.api.clone(), self.runtime.clone(), self.host.clone(), self.key.clone());
        let view = cx.new(|_| Connect { api, runtime, host, machine, task, credentials, copied: None, busy: false, error: None });
        // O diálogo que pediu ainda está fechando.
        window.on_next_frame(move |window, cx| {
            window.open_dialog(cx, move |d, _, _| popup::dialog(d).title(t(title)).w(px(600.)).max_w_full()
                // As credenciais aparecem uma vez só: só o Pronto fecha.
                .overlay_closable(false).keyboard(false).close_button(false).child(view.clone()));
        });
    }

    pub(super) fn show_deliveries(&self, task: &Task, window: &mut Window, cx: &mut Context<Self>) {
        let (api, runtime, host, machine) = (self.api.clone(), self.runtime.clone(), self.host.clone(), self.key.clone());
        let timezone = self.snapshot.as_ref().map(|s| s.timezone.clone()).unwrap_or_default();
        let (id, name) = (task.id.clone(), task.name.clone());
        let view = cx.new(|cx| {
            let mut view = Deliveries { api, runtime, host, machine, timezone, task: id, name, rows: None, loading: false, error: None };
            view.load(window, cx);
            view
        });
        window.open_dialog(cx, move |d, _, _| popup::dialog(d).title(t("scheduled_webhook_deliveries")).w(px(600.)).max_w_full().child(view.clone()));
    }

    pub(super) fn confirm_rotate(&self, task: Task, why: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        confirmation(
            window,
            cx,
            t("scheduled_webhook_rotate_title"),
            vec![task.name.clone(), t(why)],
            "scheduled_cancel",
            "scheduled_webhook_rotate_confirm",
            move |window, cx| {
                let _ = weak.update(cx, |page, cx| page.rotate(task.clone(), window, cx));
            },
        );
    }

    fn rotate(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy.insert(task.id.clone()) {
            return;
        }
        self.error = None;
        self.notice = None;
        let (api, id) = (self.api.clone(), task.id.clone());
        run(
            &self.runtime,
            async move {
                let mut reply = api.server_send(reqwest::Method::POST, &["scheduled-tasks", &id, "webhook", "rotate"], None, 60).await?;
                serde_json::from_value::<Credentials>(reply["credentials"].take()).map_err(|_| Failure::local(tr("invalid_response")))
            },
            window,
            cx,
            move |this, result, window, cx| {
                this.busy.remove(&task.id);
                match result {
                    Ok(credentials) => {
                        this.show_credentials(task, credentials, window, cx);
                        this.load(window, cx);
                    }
                    Err(error) => this.error = Some(failure(&error)),
                }
            },
        );
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    // Sem glob: o `test` da gpui tomaria o lugar do `#[test]`.
    use super::{COMMIT, agent_session, ci_failed, condition_text, field_name, filter_from, for_target, keep_continue_by, invalid, is_ci_failed, other, prompt_text};
    use serde_json::{Value, json};

    #[test]
    fn the_ready_trigger_is_recognized_until_a_condition_changes() {
        let preset = ci_failed();
        assert!(is_ci_failed(&preset) && invalid(&preset).is_none());
        let mut edited = preset;
        edited["filters"][1]["value"] = json!(["failure"]);
        assert!(!is_ci_failed(&edited) && !is_ci_failed(&other()));
    }

    #[test]
    fn choosing_the_ready_notice_again_keeps_the_field_that_joins_the_notices() {
        assert_eq!(keep_continue_by(ci_failed(), &json!("body.id"))["continue_by"], "body.id");
        assert_eq!(keep_continue_by(ci_failed(), &Value::Null), ci_failed(), "servidor anterior recusa o campo, mesmo nulo");
    }

    #[test]
    fn a_task_that_goes_to_a_session_drops_the_field_that_joins_the_notices() {
        let mut trigger = other();
        trigger["continue_by"] = json!("body.id");
        assert_eq!(for_target(trigger.clone(), &json!({"kind": "new"})), trigger);
        assert_eq!(for_target(trigger, &json!({"kind": "session", "name": "s1"})), other());
    }

    #[test]
    fn incomplete_triggers_say_what_is_missing() {
        let with = |key: &str, value: Value| {
            let mut trigger = other();
            trigger[key] = value;
            invalid(&trigger)
        };
        assert_eq!(with("filters", json!([filter_from("status", "eq", "x")])), Some("scheduled_webhook_invalid_conditions"));
        assert_eq!(with("filters", json!([filter_from("body.status", "in", " , ")])), Some("scheduled_webhook_invalid_conditions"));
        assert_eq!(with("filters", json!([filter_from("body.status", "exists", "")])), None);
        assert_eq!(with("signature", json!({"header": "", "prefix": "", "encoding": "hex"})), Some("scheduled_webhook_invalid_signature"));
        assert_eq!(with("coalesce", json!({"key": "body.id", "minutes": "dois"})), Some("scheduled_webhook_invalid_join"));
        assert_eq!(with("coalesce", json!({"key": "body.id", "minutes": 60})), None);
    }

    #[test]
    fn the_prompt_shows_field_names_and_keeps_what_is_not_a_field() {
        assert_eq!(prompt_text("a {{ body.x }} b {{body.y}} c {{"), "a body.x b body.y c {{");
        assert_eq!(prompt_text(&format!("{{{{{COMMIT}}}}}")), field_name(COMMIT));
    }

    #[test]
    fn the_failed_condition_shows_field_names_and_keeps_what_is_unknown() {
        let text = condition_text(&format!("{COMMIT} in a, b"));
        assert!(text.starts_with(&field_name(COMMIT)) && text.ends_with(" a, b"), "{text}");
        assert_eq!(condition_text("body.x novo 1"), "body.x novo 1");
        assert_eq!(condition_text("body.x"), "body.x");
    }

    #[test]
    fn the_agent_that_registers_the_webhook_can_run_commands() {
        let body = agent_session(&json!({"cwd": "/repo", "provider": "claude", "code_mode": "plan", "read_only": true}), "pedido", "abc");
        assert_eq!(body, json!({"cwd": "/repo", "provider": "claude", "name": "webhook-abc", "initial_prompt": "pedido"}));
    }
}
