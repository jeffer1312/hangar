//! Decisão e envio pelos dois canais, Web Push e Expo:
//! mudo por sessão, horário de silêncio, convidado escondido e dono no PC seguram todo tipo de aviso; com a Nova coordenação, a filha
//! só deixa de mandar o que chega sozinho à coordenadora;
//! "aguardando" quase juntos viram um aviso só.
use crate::coordination_beta::{ChildNotice, speaks_through_parent};
use super::{store, webpush};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Janela em que vários "aguardando" viram um aviso agregado.
pub const COALESCE: Duration = Duration::from_secs(2);
/// Tag constante: o service worker troca o card agregado em vez de empilhar.
pub const COALESCE_TAG: &str = "cp-awaiting-coalesced";
const ASSISTANT_SESSION: &str = "assistant";
/// Tag própria: o aviso do Assistente troca o anterior dele, nunca o de uma sessão chamada "assistant".
const ASSISTANT_TAG: &str = "cp-assistant";
const BENCH_SESSION: &str = "bench";
/// O fim da rodada seguinte troca o aviso da anterior.
const BENCH_TAG: &str = "cp-bench";
const NIGHT_SESSION: &str = "night";
const NIGHT_TAG: &str = "cp-night";

/// As frases do `push._MSG`; idioma desconhecido cai no pt (inscrição antiga).
pub fn msg(locale: &str, key: &str) -> &'static str {
    let en = locale == "en";
    match key {
        "aguardando" => {
            if en {
                "Awaiting your reply"
            } else {
                "Aguardando sua resposta"
            }
        }
        "terminou" => {
            if en {
                "Finished"
            } else {
                "Terminou"
            }
        }
        "caiu" => {
            if en {
                "Died"
            } else {
                "Caiu"
            }
        }
        "travada" => {
            if en {
                "May be stuck"
            } else {
                "Pode estar travada"
            }
        }
        "limite" => {
            if en {
                "Usage limit reached"
            } else {
                "Limite de uso atingido"
            }
        }
        "volta" => {
            if en {
                "resets {reset}"
            } else {
                "volta {reset}"
            }
        }
        "sessoes" => {
            if en {
                "{n} sessions waiting"
            } else {
                "{n} sessões aguardando"
            }
        }
        "loop_done" => {
            if en {
                "loop finished: {reason}"
            } else {
                "loop concluído: {reason}"
            }
        }
        "loop_done_claimed" => {
            if en {
                "Claude declared done — confirm?"
            } else {
                "Claude declarou pronto — confirmar?"
            }
        }
        "loop_stopped" => {
            if en {
                "loop stopped: {reason}"
            } else {
                "loop parado: {reason}"
            }
        }
        "loop_exhausted" => {
            if en {
                "loop exhausted its iterations: {reason}"
            } else {
                "loop esgotou as iterações: {reason}"
            }
        }
        "loop_failed" => {
            if en {
                "loop failed: {reason}"
            } else {
                "loop falhou: {reason}"
            }
        }
        "cofre" => if en { "Password vault" } else { "Cofre de senhas" },
        "cofre_pedido" => if en { "{origin} asks for {label}" } else { "{origin} pede {label}" },
        "whatsapp" => "WhatsApp",
        "whatsapp_draft" => if en { "WhatsApp draft awaiting approval" } else { "Rascunho de WhatsApp aguardando aprovação" },
        "assistente" => if en { "Assistant" } else { "Assistente" },
        "bancada" => if en { "Agent bench" } else { "Bancada" },
        "bancada_terminou" => if en { "Bench finished." } else { "Bancada terminou." },
        "duel_ready" => if en { "Your duel is ready to vote." } else { "Duelo pronto. Já dá para votar." },
        "request_ready" => if en { "The answers are ready. Pick your favorite." } else { "As respostas ficaram prontas. Já dá para escolher." },
        "bancada_parada" => if en { "Bench stopped." } else { "Bancada parada." },
        "bancada_interrompida" => if en { "Bench interrupted" } else { "Bancada interrompida" },
        "bancada_sem_motivo" => if en { "unknown reason" } else { "motivo desconhecido" },
        "bancada_venceu" => if en { "{a} beat {b} by {points} points in {n} cases" } else { "{a} venceu {b} por {points} pontos em {n} casos" },
        "bancada_empate_exato" => if en { "Exact tie between {a} and {b} in the {n} cases" } else { "Empate exato entre {a} e {b} nos {n} casos" },
        "bancada_empate" => if en { "Tie between {a} and {b}: the {points}-point difference is within the {margin} margin" } else { "Empate entre {a} e {b}: a diferença de {points} pontos cabe na margem de {margin}" },
        "bancada_empate_um_caso" => if en { "Tie between {a} and {b}: a single case does not decide" } else { "Empate entre {a} e {b}: um caso só não decide" },
        "bancada_sem_comparacao" => if en { "No comparison: no case has a score from two competitors" } else { "Sem comparação: falta nota de dois competidores no mesmo caso" },
        "noite" => if en { "Night mode" } else { "Modo noite" },
        "noite_acabou" => if en { "Good morning. See what got done and what is waiting for you." } else { "Bom dia. Veja o que terminou e o que espera por você." },
        "tarefa_aviso" => if en { "Scheduled task needs your attention" } else { "Tarefa agendada precisa da sua atenção" },
        _ => "",
    }
}

/// O fim da bancada no idioma da inscrição; nomes e motivo vêm do servidor como estão.
fn bench_body(locale: &str, end: &hangar_bench::Finished) -> String {
    use hangar_bench::{Headline, Kind, Phase};
    match end.state {
        Phase::Done => {
            // O duelo não tem placar no fim da rodada: o resultado sai dos votos.
            match end.kind {
                Some(Kind::Duel) => return msg(locale, "duel_ready").to_owned(),
                Some(Kind::Request) => return msg(locale, "request_ready").to_owned(),
                None => {}
            }
            let Some(headline) = &end.headline else { return msg(locale, "bancada_terminou").to_owned() };
            let sentence = match headline {
                Headline::Win { winner, loser, points, cases } => fill_template(
                    msg(locale, "bancada_venceu"),
                    &[("a", winner.as_str()), ("b", loser.as_str()), ("points", format!("{points:.1}").as_str()), ("n", cases.to_string().as_str())],
                ),
                Headline::Exact { a, b, cases } => fill_template(msg(locale, "bancada_empate_exato"), &[("a", a.as_str()), ("b", b.as_str()), ("n", cases.to_string().as_str())]),
                Headline::Tie { a, b, points, margin: Some(margin) } => fill_template(
                    msg(locale, "bancada_empate"),
                    &[("a", a.as_str()), ("b", b.as_str()), ("points", format!("{points:.1}").as_str()), ("margin", format!("{margin:.1}").as_str())],
                ),
                Headline::Tie { a, b, margin: None, .. } => fill_template(msg(locale, "bancada_empate_um_caso"), &[("a", a.as_str()), ("b", b.as_str())]),
                Headline::NoComparison => msg(locale, "bancada_sem_comparacao").to_owned(),
            };
            format!("{} {sentence}", msg(locale, "bancada_terminou"))
        }
        Phase::Stopped => msg(locale, "bancada_parada").to_owned(),
        _ => format!("{}: {}", msg(locale, "bancada_interrompida"), end.error.as_deref().unwrap_or_else(|| msg(locale, "bancada_sem_motivo"))),
    }
}

/// Troca só os `{nome}` do modelo, numa passada: nome de competidor com `{b}` dentro fica como veio.
fn fill_template(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        let hit = values.iter().find_map(|&(key, value)| tail.strip_prefix(key)?.strip_prefix('}').map(|after| (value, after)));
        match hit {
            Some((value, after)) => {
                out.push_str(value);
                rest = after;
            }
            None => {
                out.push('{');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Pergunta longa estoura o payload do Web Push (~4 KB) e o aviso some: corta como o `summary`.
fn clip(text: &str) -> String {
    if text.chars().count() <= 160 {
        return text.to_owned();
    }
    format!("{}…", text.chars().take(159).collect::<String>().trim_end())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    Awaiting(Option<String>),
    Finished(Option<String>),
    Dead,
    Stalled,
    Limited(Option<String>),
    /// Desfecho do loop: a frase fixa no idioma da inscrição, o motivo como veio.
    Loop {
        status: String,
        reason: String,
    },
    /// Pedido do cofre esperando o dono; `label` é o nome da senha ou o rótulo do cadastro, nunca o valor.
    VaultRequest { server_id: String, request_id: String, origin: String, label: String },
    /// A frase do Assistente ao fim da rodada.
    Assistant(String),
    /// Aviso de uma tarefa agendada oculta que pediu atenção do dono.
    Scheduled(Option<String>),
}

impl Notice {
    /// O fim do trabalho volta sozinho à coordenadora; queda, travada e limite, não.
    fn reaches_parent(&self) -> bool { matches!(self, Self::Finished(_)) }

    pub fn body(&self, locale: &str) -> String {
        match self {
            Self::Awaiting(Some(q)) => clip(q),
            Self::Awaiting(None) => msg(locale, "aguardando").to_owned(),
            Self::Finished(Some(r)) => format!("{}: {r}", msg(locale, "terminou")),
            Self::Finished(None) => msg(locale, "terminou").to_owned(),
            Self::Dead => msg(locale, "caiu").to_owned(),
            Self::Stalled => msg(locale, "travada").to_owned(),
            Self::Limited(Some(reset)) => format!(
                "{} · {}",
                msg(locale, "limite"),
                msg(locale, "volta").replace("{reset}", reset)
            ),
            Self::Limited(None) => msg(locale, "limite").to_owned(),
            Self::Loop { status, reason } => match msg(locale, &format!("loop_{status}")) {
                "" => reason.clone(),
                text => text.replace("{reason}", reason),
            },
            Self::VaultRequest { origin, label, .. } => clip(&msg(locale, "cofre_pedido").replace("{origin}", origin).replace("{label}", label)),
            Self::Assistant(text) => clip(&plain(text)),
            Self::Scheduled(Some(reason)) => clip(reason),
            Self::Scheduled(None) => msg(locale, "tarefa_aviso").to_owned(),
        }
    }
}

/// O texto do Assistente é markdown: o aviso mostra o título do cartão no lugar do link, sem negrito nem marcador
/// de lista.
fn plain(text: &str) -> String {
    static CARD_LINK: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\[([^\]]*)\]\(assistant-card:[^)]*\)").unwrap());
    let text = CARD_LINK.replace_all(text, "$1").replace("**", "");
    text.lines()
        .map(|line| {
            let line = line.trim();
            let line = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).unwrap_or(line);
            match line.split_once(". ") {
                Some((n, rest)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => rest,
                _ => line,
            }
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// O cartão que o aviso abre no app, com o id da máquina que o criou.
#[derive(Clone, Debug, PartialEq)]
pub enum Opens {
    Vault { server_id: String, request_id: String },
    WhatsAppDraft { server_id: String, draft_id: String },
    Assistant { server_id: String, message_id: String },
    /// O fim de uma rodada da bancada: o app abre a página da bancada da máquina.
    Bench { server_id: String, run_id: String },
    /// O relatório do modo noite.
    Night { server_id: String, report_id: String },
}

impl Opens {
    /// A chave do id no `data` do aviso, a que o app lê.
    pub fn data_key(&self) -> &'static str {
        match self {
            Self::Vault { .. } => "request_id",
            Self::WhatsAppDraft { .. } => "whatsapp_draft_id",
            Self::Assistant { .. } => "assistant_message_id",
            Self::Bench { .. } => "bench_run_id",
            Self::Night { .. } => "night_report_id",
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Vault { request_id: id, .. }
            | Self::WhatsAppDraft { draft_id: id, .. }
            | Self::Assistant { message_id: id, .. }
            | Self::Bench { run_id: id, .. }
            | Self::Night { report_id: id, .. } => id,
        }
    }

    fn server_id(&self) -> &str {
        match self {
            Self::Vault { server_id, .. }
            | Self::WhatsAppDraft { server_id, .. }
            | Self::Assistant { server_id, .. }
            | Self::Bench { server_id, .. }
            | Self::Night { server_id, .. } => server_id,
        }
    }
}

/// Um aviso pronto para os canais: o que muda por idioma é calculado por inscrição.
pub struct Outgoing {
    pub session: String,
    pub body: Box<dyn Fn(&str) -> String + Send + Sync>,
    pub title: Option<Box<dyn Fn(&str) -> String + Send + Sync>>,
    pub tag: Option<&'static str>,
    pub url: Option<String>,
    pub opens: Option<Opens>,
}

impl Outgoing {
    pub fn single(session: &str, notice: Notice) -> Self {
        Self {
            session: session.to_owned(),
            body: Box::new(move |l| notice.body(l)),
            title: None,
            tag: None,
            url: None,
            opens: None,
        }
    }

    /// Pedido do cofre: título fixo e `url` `/` (o Expo abre a lista, onde o cartão está).
    pub fn vault_request(session: &str, server_id: String, request_id: String, origin: String, label: String) -> Self {
        let notice = Notice::VaultRequest { server_id: server_id.clone(), request_id: request_id.clone(), origin, label };
        Self { session: session.to_owned(), body: Box::new(move |l| notice.body(l)), title: Some(Box::new(|l| msg(l, "cofre").to_owned())),
            tag: None, url: Some("/".to_owned()), opens: Some(Opens::Vault { server_id, request_id }) }
    }

    /// Rascunho de WhatsApp: frase fixa, sem conversa, número nem texto (passa por Expo e Web Push); `url` `/`, onde o
    /// cartão está.
    pub fn whatsapp_draft(session: &str, server_id: String, draft_id: String) -> Self {
        Self { session: session.to_owned(), body: Box::new(|l| msg(l, "whatsapp_draft").to_owned()),
            title: Some(Box::new(|l| msg(l, "whatsapp").to_owned())), tag: None, url: Some("/".to_owned()),
            opens: Some(Opens::WhatsAppDraft { server_id, draft_id }) }
    }

    /// Mensagem do Assistente: sem sessão; a `tag` fixa faz o aviso novo trocar o anterior no service worker.
    pub fn assistant(server_id: String, message_id: String, text: String) -> Self {
        let notice = Notice::Assistant(text);
        Self { session: ASSISTANT_SESSION.to_owned(), body: Box::new(move |l| notice.body(l)),
            title: Some(Box::new(|l| msg(l, "assistente").to_owned())), tag: Some(ASSISTANT_TAG), url: Some("/".to_owned()),
            opens: Some(Opens::Assistant { server_id, message_id }) }
    }

    /// Fim da rodada da bancada, sem sessão; o app abre a página da bancada pelo `bench_run_id`.
    pub fn bench(server_id: String, end: hangar_bench::Finished) -> Self {
        let run_id = end.run_id.clone();
        Self { session: BENCH_SESSION.to_owned(), body: Box::new(move |l| clip(&bench_body(l, &end))), title: Some(Box::new(|l| msg(l, "bancada").to_owned())),
            tag: Some(BENCH_TAG), url: Some("/".to_owned()), opens: Some(Opens::Bench { server_id, run_id }) }
    }

    /// Fim do modo noite, sem sessão e sem conteúdo: o app abre o relatório pelo id.
    pub fn night(server_id: String, report_id: String) -> Self {
        Self { session: NIGHT_SESSION.to_owned(), body: Box::new(|l| msg(l, "noite_acabou").to_owned()), title: Some(Box::new(|l| msg(l, "noite").to_owned())),
            tag: Some(NIGHT_TAG), url: Some("/".to_owned()), opens: Some(Opens::Night { server_id, report_id }) }
    }

    /// Várias sessões no mesmo ciclo: "N sessões aguardando: a, b", abre a lista.
    pub fn coalesced(names: &BTreeSet<String>) -> Self {
        let joined = names.iter().cloned().collect::<Vec<_>>().join(", ");
        let n = names.len().to_string();
        let (n2, j2) = (n.clone(), joined.clone());
        Self {
            session: joined,
            body: Box::new(move |l| format!("{}: {j2}", msg(l, "sessoes").replace("{n}", &n2))),
            title: Some(Box::new(move |l| msg(l, "sessoes").replace("{n}", &n))),
            tag: Some(COALESCE_TAG),
            url: Some("/".to_owned()),
            opens: None,
        }
    }

    pub fn title_suffix(&self, locale: &str) -> String {
        self.title
            .as_ref()
            .map_or_else(|| self.session.clone(), |t| t(locale))
    }

    /// O JSON que o service worker lê.
    pub fn payload(&self, entry: &Value) -> Result<Value, &'static str> {
        use crate::orchestration::{codec::python_string, truthy};
        let object = entry.as_object().ok_or("push_subscription_invalid")?;
        let locale_value = object.get("locale").filter(|value| truthy(value));
        if locale_value.is_some_and(|value| value.is_array() || value.is_object()) {
            return Err("push_subscription_invalid");
        }
        let label = object
            .get("label")
            .filter(|value| truthy(value))
            .map(python_string)
            .unwrap_or_else(|| "claude".into());
        let locale = locale_value.and_then(Value::as_str).unwrap_or("pt");
        let url = self.url.clone().unwrap_or_else(|| {
            format!(
                "/?server={}&session={}",
                object
                    .get("serverId")
                    .map(python_string)
                    .unwrap_or_default(),
                self.session
            )
        });
        let mut p = json!({"title": format!("{label} · {}", self.title_suffix(locale)), "body": (self.body)(locale), "session": self.session, "url": url});
        if let Some(tag) = self.tag {
            p["tag"] = json!(tag);
        }
        if let Some(opens) = &self.opens {
            // O id que o cliente conhece para esta máquina é o da inscrição.
            let server = entry["serverId"].as_str().filter(|s| !s.is_empty()).unwrap_or(opens.server_id());
            if let Opens::Vault { request_id, .. } = opens {
                p["url"] = json!(format!("/?server={server}&vault_request={request_id}"));
            }
            p["server_id"] = json!(server);
            p[opens.data_key()] = json!(opens.id());
        }
        Ok(p)
    }
}

/// No binário de teste o pedido do cofre nunca chega ao celular real do dono, que o
/// `AccountEnvironment` capturado do ambiente aponta.
fn test_binary() -> bool {
    cfg!(test) || hangar_core::process::cargo_test_binary()
}

/// O que o modo noite faz com um aviso de quem espera o dono.
#[derive(Clone, Copy, PartialEq)]
enum AtNight {
    Passes,
    /// Da máquina, sem sessão: guarda com o modo ligado.
    Machine,
    /// De uma sessão: guarda se ela está no modo.
    Task,
    /// Como `Task`, mas descarta: o cartão segue no app, e o aviso de manhã abriria um pedido já vencido.
    Card,
}

/// O que segura um aviso, lido na hora (arquivo de preferências, convidados e presença).
#[derive(Default)]
pub struct Gate {
    pub muted: bool,
    pub quiet: bool,
    pub hidden_guest: bool,
    pub owner_at_pc: bool,
}

impl Gate {
    pub fn suppressed(&self) -> bool {
        self.muted || self.quiet || self.hidden_guest || self.owner_at_pc
    }
}

pub struct Sender {
    st: Arc<crate::routes::AppState>,
    env: BTreeMap<String, String>,
    dir: PathBuf,
    pending: Mutex<Option<BTreeMap<String, Option<String>>>>,
}

impl Sender {
    pub fn from_state(st: Arc<crate::routes::AppState>) -> Result<Arc<Self>, &'static str> {
        let config = super::config::Frozen::from_state(&st)?;
        Ok(Arc::new(Self {
            st,
            env: config.env,
            dir: config.dir,
            pending: Mutex::new(None),
        }))
    }
    #[cfg(test)]
    pub fn new(st: Arc<crate::routes::AppState>, env: BTreeMap<String, String>) -> Arc<Self> {
        let config = super::config::Frozen::from_state(&st).expect("configuração isolada de prova");
        Arc::new(Self {
            st,
            env,
            dir: config.dir,
            pending: Mutex::new(None),
        })
    }
    fn dir(&self) -> PathBuf {
        self.dir.clone()
    }

    /// O convidado escondido é decidido pela vida da sessão, como na lista: o pedido velho de um
    /// convidado não cala a sessão nova do dono com o mesmo nome.
    pub async fn gate(&self, session: &str) -> Gate {
        let blocked = || {
            self.st.diag.report(
                "rust.push_gate_failed",
                session,
                "push_gate_invalid",
                "preferências incompatíveis; aviso segurado",
            );
            Gate { muted: true, ..Gate::default() }
        };
        // Com o modo noite ligado, o aviso fica para o relatório da volta.
        if crate::night::holds_notices(&self.st, Some(session)).await {
            return Gate { muted: true, quiet: false, hidden_guest: false, owner_at_pc: false };
        }
        let dir = self.dir();
        let prefs = match tokio::task::spawn_blocking(move || store::prefs(&dir)).await {
            Ok(Ok(value)) => value,
            _ => return blocked(),
        };
        let muted = store::is_muted(&prefs, session);
        if !matches!(muted, Ok(false)) {
            crate::orchestration::codec::discard(prefs);
            return if muted.is_err() {
                blocked()
            } else {
                Gate { muted: true, ..Gate::default() }
            };
        }
        let quiet = store::in_quiet_hours(&prefs, chrono::Local::now().time());
        crate::orchestration::codec::discard(prefs);
        if !matches!(quiet, Ok(false)) {
            return if quiet.is_err() {
                blocked()
            } else {
                Gate { quiet: true, ..Gate::default() }
            };
        }
        let service = self.st.login_guests.clone();
        let name = session.to_owned();
        let claimed = tokio::task::spawn_blocking(move || {
            service
                .store
                .snapshot(true)
                .map(|doc| {
                    let claimed = doc["sessions"].get(&name).is_some();
                    crate::orchestration::codec::discard(doc);
                    claimed
                })
                .unwrap_or(false)
        })
        .await
        .unwrap_or(false);
        let life = if claimed {
            crate::login_guests::gate::session_life(&self.st, session).await
        } else {
            None
        };
        let service = self.st.login_guests.clone();
        let name = session.to_owned();
        let hidden_guest = tokio::task::spawn_blocking(move || {
            service
                .store
                .owner(&name, life.as_deref(), true)
                .is_some_and(|guest| !guest.owner_sees)
        })
        .await
        .unwrap_or(true);
        Gate {
            muted: false,
            quiet: false,
            hidden_guest,
            owner_at_pc: !hidden_guest && crate::presence::present(&self.st),
        }
    }

    /// Todo aviso que não é "aguardando".
    pub fn notify(self: &Arc<Self>, session: &str, notice: Notice) { self.single(session, notice, false); }

    /// O fim da filha quando a entrega dele à coordenadora falhou de vez.
    pub fn parent_missed(self: &Arc<Self>, session: &str) { self.single(session, Notice::Finished(None), true); }

    fn single(self: &Arc<Self>, session: &str, notice: Notice, parent_missed: bool) {
        let (me, session) = (self.clone(), session.to_owned());
        tokio::spawn(async move {
            if me.gate(&session).await.suppressed() { return; }
            if !parent_missed && notice.reaches_parent() && speaks_through_parent(&me.st, &session, ChildNotice::Ending).await { return; }
            me.broadcast(Outgoing::single(&session, notice)).await
        });
    }

    /// Pedido do cofre esperando o dono.
    pub fn vault_request(self: &Arc<Self>, session: &str, server_id: String, request_id: String, origin: String, label: String) {
        self.st.scheduled_tasks.reveal_if_tracked(&self.st, session);
        self.urgent(Outgoing::vault_request(session, server_id, request_id, origin, label), AtNight::Card, "preferências incompatíveis; aviso do cofre segurado");
    }

    /// Rascunho de WhatsApp esperando o dono.
    pub fn whatsapp_draft(self: &Arc<Self>, session: &str, server_id: String, draft_id: String) {
        self.st.scheduled_tasks.reveal_if_tracked(&self.st, session);
        self.urgent(Outgoing::whatsapp_draft(session, server_id, draft_id), AtNight::Card, "preferências incompatíveis; aviso do rascunho de WhatsApp segurado");
    }

    /// Tarefa agendada oculta que precisou falar com o dono: respeita o horário de silêncio e abre a conversa no app.
    pub fn scheduled_notice(self: &Arc<Self>, session: &str, reason: Option<String>) {
        self.urgent(Outgoing::single(session, Notice::Scheduled(reason)), AtNight::Task, "preferências incompatíveis; aviso da tarefa agendada segurado");
    }

    /// Mensagem do Assistente ao fim da rodada.
    pub fn assistant(self: &Arc<Self>, server_id: &str, message_id: &str, text: &str) {
        let out = Outgoing::assistant(server_id.to_owned(), message_id.to_owned(), text.to_owned());
        self.urgent(out, AtNight::Machine, "preferências incompatíveis; aviso do Assistente segurado");
    }

    /// Fim da rodada da bancada.
    pub fn bench(self: &Arc<Self>, server_id: &str, end: hangar_bench::Finished) {
        self.urgent(Outgoing::bench(server_id.to_owned(), end), AtNight::Machine, "preferências incompatíveis; aviso da bancada segurado");
    }

    /// Fim do modo noite.
    pub fn night(self: &Arc<Self>, server_id: &str, report_id: &str) {
        self.urgent(Outgoing::night(server_id.to_owned(), report_id.to_owned()), AtNight::Passes, "preferências incompatíveis; aviso do modo noite segurado");
    }

    /// O horário de silêncio vale agora. Preferência ilegível fica para o envio, que a relata.
    pub(crate) async fn quiet(&self) -> bool {
        let dir = self.dir();
        tokio::task::spawn_blocking(move || store::prefs(&dir).is_ok_and(|prefs| {
            let quiet = store::in_quiet_hours(&prefs, chrono::Local::now().time()).unwrap_or(false);
            crate::orchestration::codec::discard(prefs);
            quiet
        })).await.unwrap_or(false)
    }

    /// Aviso que o modo noite guardou, com a noite já fechada.
    pub(crate) fn release(self: &Arc<Self>, out: Outgoing) {
        self.urgent(out, AtNight::Passes, "preferências incompatíveis; aviso guardado pelo modo noite segurado");
    }

    /// Aviso de quem está parado esperando o dono: o horário de silêncio e o modo noite seguram; o mudo da sessão que pediu, não.
    /// Não depende de app aberto nem do dono no PC. `what` é a frase do diário quando as preferências não se leem.
    fn urgent(self: &Arc<Self>, out: Outgoing, at_night: AtNight, what: &'static str) {
        if test_binary() { return; }
        let (me, session) = (self.clone(), out.session.clone());
        tokio::spawn(async move {
            let held = || me.st.diag.report("rust.push_gate_failed", &session, "push_gate_invalid", what);
            let holds = match at_night {
                AtNight::Passes => false,
                AtNight::Machine => crate::night::holds_notices(&me.st, None).await,
                AtNight::Task | AtNight::Card => crate::night::holds_notices(&me.st, Some(&session)).await,
            };
            if holds {
                return if at_night == AtNight::Card { crate::night::dropped(&session) } else { crate::night::hold(&me.st, out) };
            }
            let dir = me.dir();
            let Ok(Ok(prefs)) = tokio::task::spawn_blocking(move || store::prefs(&dir)).await else { return held() };
            let quiet = store::in_quiet_hours(&prefs, chrono::Local::now().time());
            crate::orchestration::codec::discard(prefs);
            match quiet {
                Ok(false) => {}
                // O modo noite costuma acabar dentro do silêncio: o aviso dele sai quando o silêncio acabar.
                Ok(true) if at_night == AtNight::Passes => return crate::night::hold(&me.st, out),
                Ok(true) => return tracing::info!(code = "push_quiet_hours", session, "horário de silêncio: aviso não saiu"),
                Err(_) => return held(),
            }
            me.broadcast(out).await
        });
    }

    /// "Aguardando": entra na janela de 2 s; quem chega nela sai junto.
    pub fn awaiting(self: &Arc<Self>, session: &str, question: Option<String>) {
        let (me, session) = (self.clone(), session.to_owned());
        tokio::spawn(async move {
            if me.gate(&session).await.suppressed() || speaks_through_parent(&me.st, &session, ChildNotice::Question).await {
                return;
            }
            let first = {
                let mut pending = me.pending.lock().unwrap_or_else(|e| e.into_inner());
                let first = pending.is_none();
                pending
                    .get_or_insert_with(BTreeMap::new)
                    .insert(session, question);
                first
            };
            if first {
                tokio::time::sleep(COALESCE).await;
                me.flush().await;
            }
        });
    }

    pub async fn flush(&self) {
        let Some(buf) = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        else {
            return;
        };
        let out = match buf.len() {
            0 => return,
            1 => {
                let (name, body) = buf.into_iter().next().unwrap();
                Outgoing::single(&name, Notice::Awaiting(body))
            }
            _ => Outgoing::coalesced(&buf.into_keys().collect()),
        };
        self.broadcast(out).await;
    }

    /// Expo primeiro e por conta própria (não depende do VAPID); depois cada inscrição do Web Push,
    /// podando as mortas.
    pub async fn broadcast(&self, out: Outgoing) {
        let pick = |f: &dyn Fn(&str) -> String| (f("pt"), f("en"));
        crate::push_expo::send(
            &self.st,
            &out.session,
            pick(&|l| out.title_suffix(l)),
            pick(&*out.body),
            out.url.as_deref() == Some("/"),
            out.opens.clone(),
        );
        let Some(vapid) = webpush::vapid(&self.env) else {
            // Sem chave o Web Push está desligado; chave pública presente e par inválido é falha.
            if !webpush::public_key(&self.env).is_empty() {
                self.st.diag.report(
                    "rust.push_web_failed",
                    "push",
                    "push_vapid_invalid",
                    "chave VAPID inválida; Web Push não saiu",
                );
            }
            return;
        };
        let delivery = store::delivery_lock().await;
        let dir = self.dir();
        let read_dir = dir.clone();
        let subs = match tokio::task::spawn_blocking(move || store::subs(&read_dir))
            .await
            .unwrap_or(Err("push_store_unreadable"))
        {
            Ok(subs) => subs,
            Err(code) => {
                self.st.diag.report(
                    "rust.push_web_failed",
                    "push",
                    code,
                    "inscrições ilegíveis; Web Push não saiu",
                );
                return;
            }
        };
        if subs.is_empty() {
            return;
        }
        static CLIENT: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
        let Some(client) = CLIENT.get_or_init(|| {
            crate::http_client()
                .timeout(Duration::from_secs(10))
                .build()
                .ok()
        }) else {
            crate::orchestration::codec::discard(Value::Array(subs));
            self.st.diag.report(
                "rust.push_web_failed",
                "push",
                "push_client_invalid",
                "cliente Web Push indisponível; inscrições preservadas",
            );
            return;
        };
        let mut dead = Vec::new();
        let mut invalid = None;
        for entry in &subs {
            let value = match out.payload(entry) {
                Ok(value) => value,
                Err(code) => {
                    invalid = Some(code);
                    break;
                }
            };
            let payload = crate::orchestration::codec::dumps_utf8(&value);
            crate::orchestration::codec::discard(value);
            let payload = match payload {
                Ok(payload) => payload,
                Err(_) => {
                    self.st.diag.report(
                        "rust.push_web_failed",
                        "push",
                        "push_encoding_invalid",
                        "aviso incompatível com UTF-8; inscrição preservada",
                    );
                    continue;
                }
            };
            match webpush::send(client, &vapid, &entry["subscription"], payload.as_bytes()).await {
                webpush::Sent::Ok => {}
                webpush::Sent::Gone => dead.extend(
                    entry["subscription"]["endpoint"]
                        .as_str()
                        .map(str::to_owned),
                ),
                webpush::Sent::Failed(code) => self.st.diag.report(
                    "rust.push_web_failed",
                    "push",
                    code,
                    "aviso Web Push não saiu; a inscrição fica",
                ),
            }
        }
        crate::orchestration::codec::discard(Value::Array(subs));
        if let Some(code) = invalid {
            self.st.diag.report(
                "rust.push_web_failed",
                "push",
                code,
                "inscrição incompatível; poda não aplicada",
            );
            return;
        }

        if !dead.is_empty() {
            let dir2 = dir.clone();
            if !matches!(
                tokio::task::spawn_blocking(move || store::prune_locked(&delivery, &dir2, &dead)).await,
                Ok(Ok(()))
            ) {
                self.st.diag.report(
                    "rust.push_web_failed",
                    "push",
                    "push_store_unwritable",
                    "inscrição morta não saiu do arquivo",
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "send_tests.rs"]
mod tests;
