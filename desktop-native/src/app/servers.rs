//! Vários servidores ao mesmo tempo, como o web (`cp_servers` + `sessionsStore`): a lista de cada máquina chega pelo SSE
//! dela, e abrir uma sessão de outra máquina troca o servidor ativo sem perguntar.
use super::*;
use crate::api::sse::Update;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub(crate) struct ServerEntry {
    pub id: String,
    pub label: String,
    pub address: String,
    pub token: String,
    #[serde(default)]
    pub disabled: bool,
    /// Servidor que só existe por um convite: nenhuma chamada geral do servidor, e 410 é "compartilhamento encerrado".
    #[serde(default)]
    pub invite: bool,
    /// Rede local aprendida pelo endereço salvo; ausente = nunca perguntado.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan: Option<api::route::Lan>,
    /// Terceiro caminho, só quando a rede local e o endereço salvo falham. `token` continua sendo a senha do dono.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<api::route::ConnectRoute>,
    /// O dono revogou a credencial do Connect: não se pede outra sozinho.
    #[serde(default)]
    pub connect_refused: bool,
    /// Entrada só do par externo: refeita da lista de pares a cada abertura, nunca gravada.
    #[serde(skip, default)]
    pub ephemeral: bool,
}

/// Marca do aviso de que o arquivo das máquinas ainda não foi lido.
struct SavedMachinesToast;
const SAVED_MACHINES_TOAST: &str = "saved-machines";

pub(crate) enum RemoteUpdate { Sessions(Result<Vec<SessionInfo>, Failure>), Stream(Update) }

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct RemoteScope {
    address: String,
    token: String,
    invite: bool,
    connect: Option<api::route::ConnectRoute>,
    connect_refused: bool,
}

impl RemoteScope {
    fn from_entry(entry: &ServerEntry) -> Self {
        Self {
            address: entry.address.clone(),
            token: entry.token.clone(),
            invite: entry.invite,
            connect: entry.connect.clone(),
            connect_refused: entry.connect_refused,
        }
    }
}

/// A lista de uma máquina que não é a ativa. Fora do ar, fica a última lista boa, como no web.
/// `api` é a conexão guardada da máquina: as ações das linhas dela não montam um cliente HTTP a cada gesto.
/// `live_terms`: os terminais de atalho vivos dela (evento `shortcut_terminals`); some quando o stream cai.
/// `unreachable`: a última falha foi sem resposta nenhuma (rede ou prazo); erro HTTP, como login recusado, não conta.
#[derive(Default)]
pub(crate) struct RemoteList { pub sessions: Vec<SessionInfo>, pub loaded: bool, pub online: bool, pub error: Option<String>, pub api: Option<Api>, pub(super) live_terms: Vec<super::terminal::LiveTerm>, pub(super) unreachable: bool, pub(super) scope: Option<RemoteScope> }

/// O `connection.json` lido. `servers` é `None` no arquivo de antes da lista (ou sem arquivo): ainda não houve escolha de
/// máquinas. `unread`: as máquinas que não deu para ler, como estão no arquivo.
#[derive(Default)]
pub(super) struct SavedMachines { pub active: Option<(String, String)>, pub servers: Option<Vec<ServerEntry>>, pub unread: Vec<Value> }

pub(super) fn read_saved() -> Result<SavedMachines, String> {
    saved_connection_path().map_or_else(|| Ok(SavedMachines::default()), |path| read_saved_at(&path))
}

/// `Err` é o arquivo inteiro sem leitura; uma máquina só com problema vai para `unread` e as outras seguem.
pub(super) fn read_saved_at(path: &std::path::Path) -> Result<SavedMachines, String> {
    let Some(value) = crate::appearance::read_json::<Value>(path)? else { return Ok(SavedMachines::default()) };
    let unknown = || format!("{}: {}", path.display(), tr("saved_machines_format"));
    if !value.is_object() { return Err(unknown()); }
    let active = value["address"].as_str().zip(value["token"].as_str()).filter(|(a, t)| !a.is_empty() && !t.is_empty())
        .map(|(a, t)| (a.to_owned(), t.to_owned()));
    let list = match value.get("servers") {
        None | Some(Value::Null) => return Ok(SavedMachines { active, ..Default::default() }),
        Some(list) => list.as_array().ok_or_else(unknown)?,
    };
    let (mut servers, mut unread) = (Vec::new(), Vec::new());
    for raw in list {
        match <ServerEntry as serde::Deserialize>::deserialize(raw) {
            Ok(mut entry) => { mend_label(&mut entry); servers.push(entry) }
            Err(_) => unread.push(raw.clone()),
        }
    }
    Ok(SavedMachines { active, servers: Some(servers), unread })
}

/// O que vai ao arquivo. A máquina não lida só sai se a pessoa a adicionou de novo (`readded`): a entrada que o app cria
/// sozinho no mesmo endereço não tem o que só ela guarda. Convite não toma o lugar de máquina própria.
pub(super) fn saved_body(address: &str, token: &str, servers: &[ServerEntry], unread: Vec<Value>, readded: &HashSet<String>) -> Value {
    let mut list: Vec<Value> = servers.iter().map(|s| json!(s)).collect();
    list.extend(unread.into_iter().filter(|raw| !raw["address"].as_str().map(norm).is_some_and(|key| readded.contains(&key)
        && servers.iter().any(|s| norm(&s.address) == key && (!s.invite || raw["invite"] == true)))));
    json!({"address": address, "token": token, "servers": list})
}

/// Junta o arquivo lido tarde com o que entrou na memória enquanto isso. Em endereço repetido fica a entrada do arquivo,
/// com o token de agora e o que faltar nela.
fn rejoin(mut saved: Vec<ServerEntry>, known: Vec<ServerEntry>) -> Vec<ServerEntry> {
    for entry in known {
        let Some(found) = saved.iter_mut().find(|s| norm(&s.address) == norm(&entry.address)) else { saved.push(entry); continue };
        // Token de convidado nunca toma o lugar do token do dono.
        if entry.ephemeral || (entry.invite && !found.invite) { continue; }
        if found.token != entry.token {
            clear_connect_refusal(found);
            found.token = entry.token;
        }
        (found.invite, found.disabled) = (entry.invite, entry.disabled);
        found.lan = found.lan.take().or(entry.lan);
        if found.connect.is_none() && entry.connect.is_some() { (found.connect, found.connect_refused) = (entry.connect, false); }
    }
    saved
}

/// Um aviso por máquina não lida: qual é e os campos com problema.
pub(super) fn unread_notes(unread: &[Value]) -> Vec<String> {
    unread.iter().map(|raw| {
        let name = ["label", "address"].into_iter().find_map(|field| raw[field].as_str().filter(|s| !s.is_empty()).map(str::to_owned))
            .unwrap_or_else(|| tr("saved_machine_unnamed"));
        let fields = raw.as_object().map(|raw| api::dto::split_fields::<ServerEntry>(raw, &["id", "label", "address", "token"]).1)
            .filter(|fields| !fields.is_empty()).unwrap_or_else(|| "?".into());
        tr("saved_machine_unread").replace("{nome}", &name).replace("{campo}", &fields)
    }).collect()
}

pub(super) fn show_unread(notes: Vec<String>, window: &mut Window, cx: &mut App) {
    for note in notes { window.push_notification(Notification::warning(note).autohide(false), cx); }
}

/// A conexão ativa que a lista ainda não tem entra na frente.
pub(super) fn include_active(list: &mut Vec<ServerEntry>, (address, token): &(String, String)) {
    if list.iter().any(|s| norm(&s.address) == norm(address)) { return; }
    list.insert(0, ServerEntry { id: new_id(), label: default_label(address), address: address.clone(), token: token.clone(), ..Default::default() });
}

/// Mesma máquina escrita de dois jeitos (barra final, maiúsculas) é o mesmo servidor.
pub(crate) fn norm(address: &str) -> String { address.trim().trim_end_matches('/').to_ascii_lowercase() }

/// Este computador, pelo endereço de loopback.
pub(crate) fn is_this_computer(address: &str) -> bool {
    url::Url::parse(address.trim()).is_ok_and(|url| crate::api::is_loopback(&url))
}

/// O nome que a máquina ganha sozinha: o deste computador no loopback, o IP inteiro, ou o primeiro pedaço do host.
pub(crate) fn default_label(address: &str) -> String {
    if is_this_computer(address) && let Some(name) = super::invite::computer_name() { return name; }
    let Ok(url) = url::Url::parse(address.trim()) else { return address.to_owned() };
    match url.host() {
        Some(url::Host::Domain(name)) => name.split('.').next().unwrap_or(name).to_owned(),
        Some(ip) => ip.to_string(),
        None => address.to_owned(),
    }
}

/// Rótulo gravado quando o nome automático era o primeiro pedaço até de um IP ("127", "192"): ganha o de agora.
fn mend_label(entry: &mut ServerEntry) {
    let ip = url::Url::parse(entry.address.trim()).ok().and_then(|u| match u.host() { Some(url::Host::Ipv4(ip)) => Some(ip), _ => None });
    if ip.is_some_and(|ip| ip.octets()[0].to_string() == entry.label) { entry.label = default_label(&entry.address); }
}

/// Entra na lista ou atualiza o de mesmo endereço; o rótulo existente fica quando o novo vem vazio.
pub(crate) fn upsert(list: &mut Vec<ServerEntry>, entry: ServerEntry) {
    match list.iter_mut().find(|s| norm(&s.address) == norm(&entry.address)) {
        Some(found) => {
            if !entry.label.is_empty() { found.label = entry.label; }
            if found.token != entry.token { clear_connect_refusal(found); }
            found.token = entry.token;
            found.disabled = entry.disabled;
            // Entrada só do par vira a de quem chegou (servidor próprio ou convite) e passa a ser gravada; nas demais o
            // upsert da primeira conexão chega sem a marca de convite: ela só entra, nunca sai por aqui.
            found.invite = if found.ephemeral { entry.invite } else { found.invite | entry.invite };
            found.ephemeral = entry.ephemeral;
        }
        None => list.push(entry),
    }
}

/// Máquina que entrou pela conta do Connect. A já salva por outro caminho (Tailscale, rede local), achada pelo
/// identificador em `connect`, ganha o Connect na mesma entrada, como o `addConnected` do Expo: o endereço e a senha do
/// dono ficam, e a credencial de aparelho só vai ao endereço do Connect. Devolve a entrada que ficou na lista.
pub(crate) fn add_connected(list: &mut Vec<ServerEntry>, entry: ServerEntry, connect: Option<api::route::ConnectRoute>) -> ServerEntry {
    let address = norm(&entry.address);
    let saved = connect.as_ref().and_then(|c| list.iter_mut().find(|s| !s.invite && !s.ephemeral && norm(&s.address) != address
        && s.lan.as_ref().is_some_and(|lan| !lan.id.is_empty() && lan.id == c.id)));
    match (saved, connect) {
        (Some(saved), Some(connect)) => {
            saved.connect = Some(connect);
            saved.disabled = false;
            clear_connect_refusal(saved);
            saved.clone()
        }
        _ => {
            upsert(list, entry.clone());
            entry
        }
    }
}

/// O dono trocou o endereço ou o token da máquina: a recusa do Connect deixa de valer, aqui e na tabela de rotas.
pub(crate) fn clear_connect_refusal(entry: &mut ServerEntry) {
    entry.connect_refused = false;
    api::route::reset_refused(&entry.address);
}

/// O que vai ao arquivo: a entrada só do par é refeita a cada abertura e nunca é gravada.
/// Máquina que vira seção na barra: ligada e não só de par (a sessão de fora mora dentro do grupo).
pub(super) fn has_section(s: &ServerEntry) -> bool { !s.disabled && !s.ephemeral }

pub(crate) fn persistable(list: &[ServerEntry]) -> Vec<ServerEntry> { list.iter().filter(|s| !s.ephemeral).cloned().collect() }

pub(crate) fn new_id() -> String {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("srv-{:08x}", (stamp as u64) ^ std::process::id() as u64)
}

/// As chaves do mapa que `keep` não segura mais.
fn leaving<T>(map: &HashMap<String, T>, keep: impl Fn(&str) -> bool) -> Vec<String> {
    map.keys().filter(|key| !keep(key)).cloned().collect()
}

/// Remove e invalida aprovações de máquinas removidas, desativadas ou com credenciais/escopo alterados.
fn drop_stale_remote_integrations(
    remote: &HashMap<String, RemoteList>,
    integrations: &mut HashMap<String, Entity<super::integration_requests::IntegrationRequests>>,
    active: &str,
    wanted: &[ServerEntry],
    cx: &mut App,
) {
    for key in leaving(integrations, |key| key == active || wanted.iter().any(|s| norm(&s.address) == key)) {
        super::integration_requests::drop_requests(integrations, &key, cx);
    }
    for entry in wanted {
        let key = norm(&entry.address);
        let scope = RemoteScope::from_entry(entry);
        let changed = remote.get(&key).and_then(|list| list.scope.as_ref()) != Some(&scope);
        if changed {
            super::integration_requests::drop_requests(integrations, &key, cx);
        }
    }
}

async fn run_list(api: Api, key: String, generation: u64, tx: async_channel::Sender<Envelope>) {
    let send = |update| Envelope { connection: 0, selection: None, payload: Payload::Remote(generation, key.clone(), update) };
    api::route::ensure(&api).await;
    let first = api.sessions().await;
    let fatal = first.as_ref().err().is_some_and(|e| matches!(e.status, Some(401 | 403 | 410)));
    if tx.send(send(RemoteUpdate::Sessions(first))).await.is_err() || fatal { return; }
    let (updates, rx) = async_channel::bounded(128);
    let producer = async { api::sse::run(api, None, updates.clone()).await; updates.close(); };
    let consumer = async { while let Ok(update) = rx.recv().await {
        if tx.send(send(RemoteUpdate::Stream(update))).await.is_err() { break; }
    } };
    tokio::pin!(producer, consumer);
    tokio::select! { _ = &mut producer => { consumer.await; } _ = &mut consumer => {} }
}

impl Hangar {
    /// Um SSE de lista por servidor ligado que não é o ativo. Refeito a cada conexão: o ativo muda de lugar com os outros.
    pub(super) fn start_remote_lists(&mut self, cx: &mut Context<Self>) {
        for (_, task) in self.remote_tasks.drain(..) { task.abort(); }
        self.remote_gen += 1;
        let active = self.server.as_deref().map(norm).unwrap_or_default();
        let wanted: Vec<ServerEntry> = self.servers.iter().filter(|s| !s.disabled && norm(&s.address) != active).cloned().collect();
        self.remote.retain(|key, _| wanted.iter().any(|s| &norm(&s.address) == key));
        // Máquina desligada ou removida não deixa o aviso do chaveiro para trás.
        self.keyring.retain(|key, _| *key == active || wanted.iter().any(|s| &norm(&s.address) == key));
        self.login_expiring.retain(|key, _| *key == active || wanted.iter().any(|s| &norm(&s.address) == key));
        self.sync_login_expiring_redraw(cx);
        self.vault.retain(|key, _| *key == active || wanted.iter().any(|s| &norm(&s.address) == key));
        self.drop_own_requests(|key| key == active || wanted.iter().any(|s| norm(&s.address) == key));
        // Invalida também quando a credencial ou o escopo de acesso muda antes de a nova lista abrir SSE.
        drop_stale_remote_integrations(&self.remote, &mut self.integrations, &active, &wanted, cx);
        // Tirar do mapa não basta: o diálogo aberto segura um clone e seguiria com o cartão e o relógio.
        for key in leaving(&self.whatsapp_outbox, |key| key == active || wanted.iter().any(|s| norm(&s.address) == key)) {
            super::whatsapp_outbox::drop_outbox(&mut self.whatsapp_outbox, &key, cx);
        }
        self.tags.retain(|key, _| *key == active || wanted.iter().any(|s| &norm(&s.address) == key));
        // A janela de plugin de máquina que saiu, ou cuja credencial mudou, ficaria na tela com botões que não alcançam
        // ninguém; a lista nova a reenvia.
        let remote = &self.remote;
        self.ext_floats.retain(|key, _| *key == active || wanted.iter().any(|s| &norm(&s.address) == key
            && remote.get(key).and_then(|list| list.scope.as_ref()) == Some(&RemoteScope::from_entry(s))));
        self.input_history.retain(|target, _| target.server == active || wanted.iter().any(|s| norm(&s.address) == target.server));
        for s in &self.servers { api::route::seed(&s.address, s.invite, s.lan.as_ref(), s.connect.as_ref(), s.connect_refused); }
        for entry in wanted {
            let key = norm(&entry.address);
            let scope = RemoteScope::from_entry(&entry);
            let list = self.remote.entry(key.clone()).or_default();
            let api = match Api::new(&entry.address, &entry.token) {
                Ok(api) => api,
                // A conexão antiga não pode seguir servindo as ações de uma entrada que já não abre.
                Err(error) => {
                    list.error = Some(Self::failure(&error));
                    list.api = None;
                    list.scope = Some(scope);
                    super::integration_requests::drop_requests(&mut self.integrations, &key, cx);
                    continue;
                }
            };
            list.api = Some(api.clone());
            list.scope = Some(scope);
            let loopback = api.is_loopback();
            if self.window_tray.hidden && !loopback {
                self.window_tray.remote_paused = true;
                continue;
            }
            self.remote_tasks.push((loopback, self.runtime.spawn(run_list(api, key, self.remote_gen, self.tx.clone()))));
        }
        // Máquina nova ou reconectada já conta como "No PC" sem esperar o próximo sinal.
        self.presence_beat();
        self.main_machine_list_changed(cx);
        // A lista desta máquina que saiu aqui não passa pelo `Offline`, que é quem tira o cartão do player.
        self.music_source_check(cx);
        self.status_ensure();
    }

    /// Lista boa da máquina `key`; devolve o mesmo que `receive_remote`.
    fn receive_list(&mut self, key: &str, sessions: Vec<SessionInfo>) -> (bool, Vec<String>, Vec<String>) {
        let sessions = self.settings_ui.bench.split_sessions(key, sessions).0;
        let Some(list) = self.remote.get_mut(key) else { return Default::default() };
        let super::linked_subagents::ListSplit { sessions, gone, parents } = self.linked.split(key, &list.sessions, sessions);
        // Lista igual à de antes não redesenha.
        let changed = !parents.is_empty() || !list.loaded || list.error.is_some() || list.sessions != sessions;
        list.sessions = sessions; list.loaded = true; list.error = None; list.unreachable = false;
        (changed, gone, parents)
    }

    /// Devolve se a lista (ou o estado dela) mudou, as sessões que saíram dela, que quem chama esquece depois de acertar
    /// a sessão aberta (`forget_closed`), e os pais cujos subagentes mudaram.
    pub(super) fn receive_remote(&mut self, generation: u64, key: String, update: RemoteUpdate, cx: &mut Context<Self>) -> (bool, Vec<String>, Vec<String>) {
        if generation != self.remote_gen { return Default::default(); }
        let invite = self.server_entry(&key).is_some_and(|s| s.invite);
        // 401 só é "encerrado" num convite; nos outros continua sendo login perdido.
        let ended = |error: &Failure| error.status == Some(410) || (invite && super::invite::ends_invite(error.status));
        let Some(list) = self.remote.get_mut(&key) else { return Default::default() };
        match &update {
            RemoteUpdate::Sessions(Ok(_)) | RemoteUpdate::Stream(Update::Online) => { self.account.credential_answered(key.clone(), false); }
            RemoteUpdate::Sessions(Err(error)) | RemoteUpdate::Stream(Update::Offline(error)) if error.status == Some(401) => {
                self.account.credential_answered(key.clone(), true);
            }
            _ => {}
        }
        // Ping e lista igual à de antes não redesenham: cada aviso aqui acordava todas as áreas.
        let mut changed = true;
        let (mut gone, mut parents) = (Vec::new(), Vec::new());
        match update {
            RemoteUpdate::Sessions(Ok(sessions)) => (changed, gone, parents) = self.receive_list(&key, sessions),
            RemoteUpdate::Sessions(Err(error)) if ended(&error) => {
                self.invite_ended.insert(key.clone());
                // Convite encerrado não volta: as sessões dele saem como as fechadas.
                gone = std::mem::take(&mut list.sessions).into_iter().map(|s| s.name).chain(self.linked.forget(&key)).collect();
                list.error = Some(tr_shared("convite_encerrado", &[]));
            }
            RemoteUpdate::Sessions(Err(error)) => {
                list.unreachable = error.status.is_none();
                list.error = Some(Self::failure(&error));
                // Recusada, a lista termina sem stream, e sem a queda que tiraria o cartão do player.
                if matches!(error.status, Some(401 | 403 | 410)) { self.clear_music(&key, cx); }
            }
            // Voltou: o erro da queda sai do cabeçalho.
            RemoteUpdate::Stream(Update::Online) => {
                changed = !list.online || list.error.is_some();
                list.online = true; list.error = None; list.unreachable = false;
            }
            // Só o stream de uma sessão avisa; o da lista nunca chega aqui com isto.
            RemoteUpdate::Stream(Update::CaughtUp) => {}
            RemoteUpdate::Stream(Update::Frames(batch)) => { let _ = batch.applied.send(true); }
            RemoteUpdate::Stream(Update::Offline(error)) => {
                let before = (list.online, list.sessions.len(), list.error.take());
                list.online = false;
                list.unreachable = error.status.is_none() && !ended(&error);
                list.live_terms.clear();
                list.error = Some(if ended(&error) {
                    self.invite_ended.insert(key.clone());
                    gone = std::mem::take(&mut list.sessions).into_iter().map(|s| s.name).chain(self.linked.forget(&key)).collect();
                    tr_shared("convite_encerrado", &[])
                } else { Self::failure(&error) });
                // Máquina fora é tentada sem parar: a mesma queda de antes não redesenha.
                changed = before.0 || before.1 != list.sessions.len() || before.2 != list.error;
                if self.clear_music(&key, cx) { changed = true; }
            }
            RemoteUpdate::Stream(Update::Frame(frame)) => {
                let applied = match frame.event.as_str() {
                    "sessions" => match read_sessions(&frame.data) {
                        Some(sessions) => { (changed, gone, parents) = self.receive_list(&key, sessions); true }
                        None => { list.error = Some(tr("invalid_response")); false }
                    },
                    "list_error" => {
                        changed = super::apply_list_error(!list.sessions.is_empty(), &mut list.error, &frame.data, crate::log_line);
                        true
                    }
                    // Quem o mostra (chip, blocos, painel) é acertado por `live_changed`, na volta desta função.
                    "shortcut_terminals" => { list.live_terms = super::terminal::parse_live_terms(&frame.data); changed = false; true }
                    // O player desta máquina, com outra ativa: só a lista de loopback o traz.
                    "music" => {
                        let here = Self::is_this_machine(list.api.as_ref());
                        changed = false;
                        if self.receive_music(&key, here, &frame.data, cx) { self.redraw_music(cx); }
                        true
                    }
                    "tags" => {
                        let stored = super::tags::store(&mut self.tags, &key, &frame.data);
                        changed = stored == Some(true);
                        stored.is_some()
                    }
                    "notice_ignores" => {
                        let stored = super::notice_line::store(&mut self.notice_ignores, &key, &frame.data);
                        // Não mexe na barra de sessões: só a conversa aberta nessa máquina muda.
                        changed = false;
                        if stored == Some(true) { self.notice_ignores_changed(&key, cx); }
                        stored.is_some()
                    }
                    "hide_children" => {
                        let read = self.hide_children_event(&key, &frame.data, cx);
                        changed = read == Some(true);
                        read.is_some()
                    }
                    // O chip das linhas dessa máquina e a seção da sessão aberta nela.
                    "work_reviews" => {
                        let stored = super::work_review::store(&mut self.work_reviews, &key, &frame.data);
                        changed = stored == Some(true);
                        if changed { self.work_reviews_changed(&key, cx); }
                        stored.is_some()
                    }
                    // Valida o snapshot de aprovações antes de confirmar `applied`, espelhando a conexão ativa.
                    "integrations_approvals" => {
                        let valid = super::integration_requests::parse(&frame.data).is_some();
                        changed = valid && self.set_integration_requests(&key, Some(&frame.data), cx);
                        valid
                    }
                    // O botão do Assistente na barra: a contagem dos cartões abertos dessa máquina.
                    "assistant" => { changed = false; self.assistant_event(&key, &frame.data, cx).is_some() }
                    // `nav` é aberto por quem chama, que tem a janela: a lista não muda.
                    _ => { changed = false; true }
                };
                let _ = frame.applied.send(applied);
            }
        }
        (changed, gone, parents)
    }

    pub(super) fn server_entry(&self, key: &str) -> Option<&ServerEntry> { self.servers.iter().find(|s| norm(&s.address) == key) }

    /// Sessões que saíram de uma lista boa da máquina `server`: lista de comandos, histórico enviado e navegadores saem. A
    /// aberta nessa máquina fica, porque trocando de conta ela some da lista e volta; a de mesmo nome em outra não a segura.
    pub(super) fn forget_closed(&mut self, server: &str, gone: &[String], cx: &mut Context<Self>) {
        if gone.is_empty() { return; }
        let open = self.selected.as_ref().filter(|_| self.open_server() == server).map(|s| s.name.clone());
        let closed = |key: &String| commands_of_closed(key, server, gone, open.as_deref());
        self.commands.retain(|key, _| !closed(key));
        self.commands_latest.retain(|key, _| !closed(key));
        let moving = &self.sidebar.moving;
        let renaming = &self.sidebar.renaming;
        self.input_history.retain(|target, _| !history_of_closed(target, server, gone, open.as_deref(), moving.contains_key(target), renaming.contains(target)));
        for name in gone {
            if open.as_deref() != Some(name.as_str()) {
                self.session_cache.evict_session(server, name);
            }
        }
        self.forget_closed_browsers(server, gone, cx);
    }

    /// Clique numa sessão de outra máquina: abre nela sem trocar o servidor ativo; lista ainda não lida abre quando chegar.
    pub(super) fn open_remote(&mut self, key: &str, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_remote = None;
        let (loaded, error) = self.remote.get(key).map_or((false, None), |l| (l.loaded, l.error.clone()));
        if loaded { self.open_listed(key, &name, window, cx); }
        else if error.is_some() { self.remote_open_failed(&name, error, window, cx); }
        else { self.pending_remote = Some((key.to_owned(), name)); }
    }

    /// Abre a sessão `name` da máquina `key`, de lista já lida; fora dela, avisa.
    fn open_listed(&mut self, key: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = super::sidebar::Target::new(key, name);
        if self.target_session(&target).is_some() { self.open_target(&target, window, cx); } else { self.remote_open_failed(name, None, window, cx); }
    }

    /// O clique numa sessão de outra máquina que não abre avisa, em vez de ficar esperando calado.
    fn remote_open_failed(&mut self, name: &str, error: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let text = match error {
            Some(error) => tr("remote_open_failed").replace("{name}", name).replace("{erro}", &error),
            None => tr("search_session_gone").replace("{name}", name),
        };
        window.push_notification(Notification::warning(text), cx);
    }

    /// Chave da máquina da sessão aberta quando ela não é a ativa.
    pub(super) fn open_key(&self) -> Option<String> { self.open_api.as_ref().map(|api| norm(&api.identity())) }

    /// Chave (endereço normalizado) da máquina ativa; vazia sem conexão.
    pub(super) fn active_key(&self) -> String { self.server.as_deref().map(norm).unwrap_or_default() }

    /// Chave da máquina da conversa aberta; sem sessão de outra máquina, a ativa.
    pub(super) fn open_server(&self) -> String { self.open_key().unwrap_or_else(|| self.active_key()) }

    pub(super) fn is_active_key(&self, key: &str) -> bool { self.server.as_deref().is_some_and(|s| norm(s) == key) }

    /// Conexão da máquina `key`: a ativa, a da sessão aberta ou a guardada com a lista dela.
    pub(super) fn machine_api(&self, key: &str) -> Option<Api> {
        if self.is_active_key(key) { return self.api.clone(); }
        if self.open_key().as_deref() == Some(key) { return self.open_api.clone(); }
        self.remote.get(key).and_then(|list| list.api.clone())
    }

    /// Por que a máquina `key` está sem conexão: a falha da lista dela, que diz mais que o genérico.
    pub(super) fn machine_error(&self, key: &str) -> String {
        self.remote.get(key).and_then(|list| list.error.clone()).unwrap_or_else(|| tr("connection_failed"))
    }

    /// Lista de outra máquina mudou: a sessão aberta dela acompanha, e a que esperava por ela abre.
    pub(super) fn remote_changed(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.pair_access.dirty = true;
        let waiting = self.pending_remote.as_ref().is_some_and(|(want, _)| want == key);
        let Some(list) = self.remote.get(key).filter(|l| l.loaded).map(|l| l.sessions.clone()) else {
            // Lista que falhou antes de chegar: o pedido pendente desiste com o motivo.
            if waiting && let Some(error) = self.remote.get(key).and_then(|l| l.error.clone())
                && let Some((_, name)) = self.pending_remote.take() {
                self.remote_open_failed(&name, Some(error), window, cx);
                self.notify_all(cx);
            }
            return;
        };
        if self.open_key().as_deref() == Some(key) {
            let selected_before = self.selected.clone();
            let selection_before = self.selection;
            self.follow_open(&list, window, cx);
            self.refresh_group_sheet(window, cx);
            if self.selected != selected_before || self.selection != selection_before {
                self.notify_all(cx);
            }
        }
        self.machine_move_follow(window, cx);
        // Lista lida sem a sessão esperada: desiste, em vez de esperar a próxima para sempre.
        if waiting && let Some((_, name)) = self.pending_remote.take() {
            self.open_listed(key, &name, window, cx);
            self.notify_all(cx);
        }
    }

    /// Troca o servidor ativo sem diálogo, como o `selectServer` do web. A sessão aberta continua aberta, na máquina dela.
    pub(super) fn activate_server(&mut self, entry: ServerEntry, window: &mut Window, cx: &mut Context<Self>) {
        let target = norm(&entry.address);
        self.ready_sessions = self.remote.get(&target).filter(|l| l.loaded).map(|l| self.linked.join(&target, self.settings_ui.bench.join_sessions(&target, l.sessions.clone())));
        let draft = self.selected.is_none().then(|| self.composer.read(cx).value().to_string()).filter(|d| !d.is_empty());
        self.address.update(cx, |input, cx| input.set_value(entry.address, window, cx));
        self.token.update(cx, |input, cx| input.set_value(entry.token, window, cx));
        self.connect(window, cx);
        if let Some(draft) = draft { self.composer.update(cx, |input, cx| input.set_value(draft, window, cx)); }
    }

    /// Servidores trazidos de fora (o app Electron): entram na lista, gravada junto da conexão.
    pub(super) fn merge_servers(&mut self, incoming: Vec<ServerEntry>, cx: &mut Context<Self>) {
        for entry in incoming { upsert(&mut self.servers, entry); }
        self.merged(cx);
    }

    /// Máquina vinda da conta do Connect (`add_connected`). Juntada a uma já salva, a rota dela é decidida de novo, já com
    /// a credencial de aparelho. A credencial que ela já tinha dado fica: revogá-la levaria junto os aparelhos que ela
    /// aprovou, às vezes a própria credencial nova.
    pub(super) fn merge_connected(&mut self, entry: ServerEntry, connect: Option<api::route::ConnectRoute>, cx: &mut Context<Self>) -> ServerEntry {
        self.readded.insert(norm(&entry.address));
        let kept = add_connected(&mut self.servers, entry, connect);
        self.merged(cx);
        if kept.connect.is_some() { api::route::reroute(&kept.address); }
        kept
    }

    fn merged(&mut self, cx: &mut Context<Self>) {
        self.servers_rev += 1;
        self.persist_servers();
        self.start_remote_lists(cx);
        self.sync_updater(cx);
    }

    /// A conexão aponta para o servidor desta máquina (loopback).
    pub(super) fn is_this_machine(api: Option<&Api>) -> bool { api.is_some_and(Api::is_loopback) }

    /// O servidor desta máquina (loopback), ativo ou não.
    pub(super) fn this_machine_api(&self) -> Option<Api> {
        self.api.as_ref().filter(|api| api.is_loopback()).cloned()
            .or_else(|| self.servers.iter().filter(|s| !s.disabled).find_map(|s| Api::new(&s.address, &s.token).ok().filter(Api::is_loopback)))
    }

    /// Dá ao atualizador o servidor ativo (aviso de desatualizado) e o desta máquina ("Atualizar tudo"), este só loopback:
    /// sem o recuo para o servidor ativo do `desktop_api`, que atualizaria outra máquina com o rótulo "desta máquina".
    pub(super) fn sync_updater(&self, cx: &mut Context<Self>) {
        let local = self.this_machine_api();
        let active = self.api.clone().filter(|_| !self.active_invite());
        let Some(updater) = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) else { return };
        updater.update(cx, |updater, cx| {
            let changed = updater.set_update_all_servers(self.servers.clone(), cx);
            updater.set_servers(local, active, cx);
            if changed { updater.refresh_machine_updates(cx); }
        });
        self.sync_updater_offline(cx);
    }

    /// As outras máquinas que não respondem nada: o "Atualizar todas" as deixa de fora sem esperar o prazo de cada uma.
    /// A ativa e erro HTTP (login recusado) passam pela identificação, que mostra a causa.
    pub(super) fn sync_updater_offline(&self, cx: &mut Context<Self>) {
        let offline = self.servers.iter()
            .filter(|s| self.remote.get(&norm(&s.address)).is_some_and(|list| !list.online && list.unreachable))
            .map(|s| s.id.clone()).collect();
        let Some(updater) = cx.try_global::<crate::update::Handle>().map(|handle| handle.0.clone()) else { return };
        updater.update(cx, |updater, _| updater.set_update_all_offline(offline));
    }

    /// Só as máquinas do app Electron; a aparência é o Importar das configurações que traz.
    pub(super) fn adopt_electron_servers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base = crate::appearance::get();
        let (done, result) = tokio::sync::oneshot::channel();
        self.runtime.spawn_blocking(move || { let _ = done.send(crate::electron::load(base).map(|imported| imported.servers)); });
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await.unwrap_or_else(|_| Err(crate::electron::Failure::Read(tr("electron_import_stopped"))));
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(list) => this.merge_servers(list, cx),
                    // Sem app Electron neste computador não há o que adotar.
                    Err(crate::electron::Failure::Missing) => {}
                    Err(crate::electron::Failure::Read(reason)) => window.push_notification(
                        Notification::warning(tr("electron_import_failed").replace("{reason}", &reason)), cx),
                }
                cx.notify();
            });
        }).detach();
    }

    /// Rede local nova de uma máquina (`api::route`): fica na entrada para a próxima abertura já nascer nela.
    pub(super) fn remember_lan(&mut self, address: &str, lan: api::route::Lan) {
        let Some(entry) = self.servers.iter_mut().find(|s| norm(&s.address) == norm(address)) else { return };
        if entry.lan.as_ref() == Some(&lan) { return; }
        entry.lan = Some(lan);
        self.persist_servers();
    }

    /// Endereço do Connect e credencial de aparelho aprendidos na decisão da rota (`api::route`).
    pub(super) fn remember_connect(&mut self, address: &str, connect: api::route::ConnectRoute) {
        let Some(entry) = self.servers.iter_mut().find(|s| norm(&s.address) == norm(address)) else { return };
        if entry.connect.as_ref() == Some(&connect) { return; }
        entry.connect = Some(connect);
        self.persist_servers();
    }

    /// 401 pelo Connect: a credencial sai e a máquina reconecta pelos outros caminhos. Sem reconectar, o 401 que vem
    /// atrás abriria o diálogo de senha, e a senha do dono continua valendo. A credencial nova vem da conta (`add_missing`), se
    /// ela libera este app.
    pub(super) fn connect_refused(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.servers.iter_mut().find(|s| norm(&s.address) == norm(address)) else { return };
        if entry.connect.is_none() && entry.connect_refused { return; }
        entry.connect = None;
        entry.connect_refused = true;
        let entry = entry.clone();
        self.persist_servers();
        if self.is_active_key(&norm(address)) { self.activate_server(entry, window, cx); }
        else { self.start_remote_lists(cx); }
    }

    /// Relê o arquivo das máquinas que não se leu na abertura, até conseguir; aí elas entram e a gravação volta. O aviso só
    /// aparece se a primeira releitura também falhar, e sai quando não há mais o que esperar.
    pub(super) fn retry_saved_machines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut waits = [2, 5, 15, 30].into_iter();
            let mut warned = false;
            let stored = loop {
                cx.background_executor().timer(Duration::from_secs(waits.next().unwrap_or(60))).await;
                if !this.update(cx, |this, _| this.saved_unread.is_some()).unwrap_or(false) { break None; }
                match cx.background_executor().spawn(async { read_saved() }).await {
                    Ok(stored) => break Some(stored),
                    Err(reason) if !warned => {
                        warned = true;
                        let note = Notification::warning(tr("saved_machines_unread").replace("{reason}", &reason))
                            .id1::<SavedMachinesToast>(SAVED_MACHINES_TOAST).autohide(false);
                        let _ = this.update_in(cx, |_, window, cx| window.push_notification(note, cx));
                    }
                    Err(_) => {}
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                window.remove_notification1::<SavedMachinesToast>(SAVED_MACHINES_TOAST, cx);
                let Some(stored) = stored else { return };
                this.saved_unread = None;
                show_unread(unread_notes(&stored.unread), window, cx);
                let mut found = stored.servers.unwrap_or_default();
                if let Some(active) = &stored.active { include_active(&mut found, active); }
                this.servers = rejoin(found, std::mem::take(&mut this.servers));
                this.apply_external_pairs(cx);
                this.merged(cx);
                if let Some((address, _)) = stored.active.filter(|_| this.api.is_none())
                    && let Some(entry) = this.servers.iter().find(|s| norm(&s.address) == norm(&address)).cloned() {
                    this.activate_server(entry, window, cx);
                }
            });
        }).detach();
    }

    pub(super) fn persist_servers(&self) {
        let active = Some((self.server.clone().unwrap_or_default(), self.active_token.clone())).filter(|(a, t)| !a.is_empty() && !t.is_empty());
        let servers = persistable(&self.servers);
        let (connection, tx) = (self.connection, self.tx.clone());
        let (unread, readded, ticket) = (self.saved_unread.clone(), self.readded.clone(), save_ticket());
        self.runtime.spawn(async move {
            let saved = tokio::task::spawn_blocking(move || {
                if let Some(reason) = unread { return Err(reason); }
                let path = saved_connection_path().ok_or("sem pasta de configuração")?;
                save_in_order(&LAST_SAVE, ticket, || {
                    // Sem conexão ativa a lista grava do mesmo jeito, mantendo a conexão que o arquivo já tinha.
                    let (address, token) = active.or_else(load_connection).unwrap_or_default();
                    save_connection(&path, &address, &token, &servers, &readded).map_err(|e| e.to_string())
                })
            }).await;
            if let Err(error) = saved.map_err(|e| e.to_string()).and_then(|r| r) {
                let _ = tx.send(Envelope { connection, selection: None, payload: Payload::ConnectionNotSaved(error) }).await;
            }
        });
    }

    /// As máquinas ligadas, para os seletores de máquina da Nova sessão.
    pub(super) fn server_choices(&self) -> Vec<super::create::ServerChoice> {
        // Servidor de convite (e o par, que é um) não cria sessão: a máquina é do outro.
        self.servers.iter().filter(|s| !s.disabled && !s.invite).map(|s| {
            let key = norm(&s.address);
            let offline = self.remote.get(&key).is_some_and(|l| l.error.is_some());
            super::create::ServerChoice { key, label: s.label.clone(), address: s.address.clone(), token: s.token.clone(), offline, id: s.id.clone() }
        }).collect()
    }

    /// Paleta e papel de parede são desta máquina, como no web (o Hangar da própria origem): com outra máquina ativa, pede ao
    /// servidor local da lista.
    pub(super) fn desktop_api(&self) -> Option<Api> {
        if let Some(api) = self.api.as_ref().filter(|api| api.is_loopback()) { return Some(api.clone()); }
        self.servers.iter().filter(|s| !s.disabled).find_map(|s| Api::new(&s.address, &s.token).ok().filter(Api::is_loopback))
            // Nunca cai num servidor de convite: paleta e papel de parede são rotas do servidor inteiro.
            .or_else(|| self.api.clone().filter(|_| !self.active_invite()))
    }

    /// Cabeçalho do bloco de uma máquina, como o do web: seta, ponto na cor da máquina, nome em caixa alta e a contagem numa
    /// pílula. Clicar recolhe; a falha vem por extenso embaixo. O clique direito e o arrasto mudam a ordem das máquinas.
    pub(super) fn render_server_header(&self, id: &str, key: &str, label: &str, count: usize, awaiting: usize, invite: bool, error: Option<String>, cx: &mut Context<Self>) -> AnyElement {
        let group = format!("server:{key}");
        let awaiting = (awaiting > 0).then(|| format!("{awaiting} {}", tr("sidebar_awaiting_short")));
        let open = !self.sidebar.is_collapsed(&group);
        let shown = self.sidebar_machine_keys();
        let header = div().id(SharedString::from(format!("server-header-{key}"))).flex_shrink_0().mt(px(8.)).px(px(8.)).py(px(4.)).rounded(px(8.))
            .flex().flex_col().gap(px(2.)).cursor_pointer().text_color(theme::faint()).hover(|el| el.text_color(theme::muted()))
            .role(Role::Button).aria_expanded(open).aria_label([Some(format!("{label} · {count}")), awaiting.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · "))
            .child(div().flex().items_center().gap(px(8.))
                .child(chrome::small_icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::faint()))
                .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(theme::server_color(id)))
                .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).font_weight(FontWeight::BOLD).child(label.to_uppercase()))
                .when(invite, |el| el.child(div().flex_shrink_0().px(px(6.)).rounded_full().bg(theme::accent_dim())
                    .text_size(px(10.5)).text_color(theme::accent_text()).child(tr("invite_badge"))))
                .children(awaiting.map(|text| div().flex_shrink_0().text_size(px(11.)).text_color(theme::warning()).child(text)))
                .when(count > 0, |el| el.child(div().flex_shrink_0().min_w(px(18.)).px(px(6.)).rounded_full().bg(theme::inset())
                    .flex().justify_center().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).child(count.to_string()))))
            .when_some(error, |el, text| el.child(div().pl(px(24.)).text_xs().text_color(theme::warning()).truncate().child(text)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(group.clone(), cx)));
        self.machine_header_drag(header, key, label, shown.clone(), cx)
            .context_menu(super::machine_order::machine_menu(cx.entity().downgrade(), key.to_owned(), shown))
            .into_any_element()
    }

    /// Com mais de uma máquina, a barra separa por servidor (o "Servidor" padrão do web); a ativa vem na ordem escolhida.
    /// Entrada só de par não conta: a sessão dela vai dentro do grupo, não numa seção.
    pub(super) fn multi_server(&self) -> bool {
        self.remote.keys().any(|key| self.servers.iter().any(|s| has_section(s) && norm(&s.address) == *key))
    }
}

/// Nomes que estavam na lista de antes e não vieram na nova.
pub(super) fn left_list(before: &[SessionInfo], now: &[SessionInfo]) -> Vec<String> {
    before.iter().filter(|old| !now.iter().any(|s| s.name == old.name)).map(|old| old.name.clone()).collect()
}

/// A chave de `Hangar.commands` (`servidor|provider|nome`) é de uma sessão fechada da máquina `server`?
fn commands_of_closed(key: &str, server: &str, gone: &[String], open: Option<&str>) -> bool {
    let mut parts = key.rsplitn(3, '|');
    let (Some(name), Some(_), Some(owner)) = (parts.next(), parts.next(), parts.next()) else { return false };
    norm(owner) == server && Some(name) != open && gone.iter().any(|g| g == name)
}

/// O histórico de mensagens enviadas pertence a uma sessão que realmente encerrou na máquina `server`?
/// Sessão aberta, trocando de conta/modo (`moving`) ou renomeando (`renaming`) conserva o histórico.
fn history_of_closed(target: &super::sidebar::Target, server: &str, gone: &[String], open: Option<&str>, moving: bool, renaming: bool) -> bool {
    target.server == server && !moving && !renaming && Some(target.name.as_str()) != open && gone.iter().any(|g| g == &target.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob pode trazer o `test` da gpui, que colide com o atributo padrão; o nome explícito vence o glob.
    use core::prelude::v1::test;

    #[test]
    fn commands_leave_only_for_a_closed_session_of_that_machine() {
        let (server, gone) = (norm("http://127.0.0.1:8765"), vec!["api".to_owned(), "web".to_owned()]);
        let closed = |key: &str, open| commands_of_closed(key, &server, &gone, open);
        assert!(closed("http://127.0.0.1:8765/|claude|api", None));
        assert!(!closed("http://127.0.0.1:8765/|claude|docs", None), "sessão viva fica");
        assert!(!closed("https://notebook.ts.net/|claude|api", None), "mesmo nome em outra máquina fica");
        assert!(!closed("http://127.0.0.1:8765/|claude|web", Some("web")), "a aberta fica");
        assert!(!closed("sem-separador", None));
    }

    #[test]
    fn input_history_leaves_only_for_a_truly_closed_session_of_that_machine() {
        use crate::app::sidebar::Target;
        let (server, gone) = (norm("http://127.0.0.1:8765"), vec!["agy".to_owned(), "codex".to_owned()]);
        let local = |name: &str| Target::new(&server, name);
        let remote = Target::new(&norm("https://notebook.ts.net"), "agy");
        assert!(history_of_closed(&local("agy"), &server, &gone, None, false, false));
        assert!(!history_of_closed(&local("viva"), &server, &gone, None, false, false), "sessão viva fica");
        assert!(!history_of_closed(&remote, &server, &gone, None, false, false), "outra máquina fica");
        assert!(!history_of_closed(&local("agy"), &server, &gone, Some("agy"), false, false), "a aberta fica");
        assert!(!history_of_closed(&local("agy"), &server, &gone, None, true, false), "troca de conta/modo fica");
        assert!(!history_of_closed(&local("agy"), &server, &gone, None, false, true), "renomear em voo fica");
    }

    /// A máquina desligada ou removida sai pela lista de `leaving`, que é por onde os rascunhos de WhatsApp dela são esvaziados.
    #[test]
    fn leaving_lists_only_the_keys_no_longer_kept() {
        let map = HashMap::from([("ativa".to_owned(), 0), ("ligada".to_owned(), 1), ("desligada".to_owned(), 2), ("removida".to_owned(), 3)]);
        let mut gone = leaving(&map, |key| key == "ativa" || key == "ligada");
        gone.sort();
        assert_eq!(gone, ["desligada", "removida"]);
        assert!(leaving(&map, |_| true).is_empty());
    }

    #[test]
    fn new_chat_commands_are_keyed_by_choice_and_never_taken_for_a_closed_session() {
        use crate::app::create::new_chat_commands_key as key;
        let (server, gone) = (norm("http://127.0.0.1:8765"), vec!["api".to_owned()]);
        let tricky = key("http://127.0.0.1:8765/", None, Some("/p/a|claude|api"), false);
        assert!(!commands_of_closed(&tricky, &server, &gone, None), "pasta com `|` não vira sessão fechada");
        let base = key("m", Some("/home/u/.claude"), Some("/p"), false);
        assert_ne!(base, key("m", Some("/home/u/.claude-b"), Some("/p"), false), "outra conta, outra lista");
        assert_ne!(base, key("m", Some("/home/u/.claude"), None, false), "sem pasta, a lista da conta");
        assert_ne!(base, key("m", Some("/home/u/.claude"), Some("/p"), true), "sem terminal some o que é da TUI");
        assert_ne!(base, key("n", Some("/home/u/.claude"), Some("/p"), false), "outra máquina");
    }

    /// Pasta temporária com o `connection.json` dado.
    fn saved_file(content: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connection.json");
        std::fs::write(&path, content).unwrap();
        (dir, path)
    }

    #[test]
    fn one_unreadable_machine_keeps_the_others_and_its_own_data_through_a_save() {
        let broken = json!({"id": "nb", "label": "Notebook", "address": "https://nb.test", "token": "nb-token", "disabled": "talvez", "lan": 7, "future": 1});
        let (_dir, path) = saved_file(&json!({"address": "https://pc.test", "token": "pc-token", "servers": [
            {"id": "pc", "label": "PC", "address": "https://pc.test", "token": "pc-token"}, broken]}).to_string());
        let stored = read_saved_at(&path).unwrap();
        assert_eq!(stored.active, Some(("https://pc.test".into(), "pc-token".into())));
        let mut servers = stored.servers.unwrap();
        assert_eq!(servers.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["pc"]);
        let notes = unread_notes(&stored.unread);
        assert!(notes.len() == 1 && notes[0].contains("Notebook") && notes[0].contains("disabled, lan"), "diz qual e os campos");
        assert!(unread_notes(&[json!({"label": "VPS", "address": "https://vps.test", "id": "vps"})])[0].contains("token"), "campo que falta também");
        assert!(!notes[0].contains("nb-token") && !notes[0].contains("talvez"), "o valor não vai à tela");

        let mut readded = HashSet::new();
        save_connection(&path, "https://pc.test", "pc-token", &servers, &readded).unwrap();
        let kept = read_saved_at(&path).unwrap();
        assert_eq!((kept.servers.unwrap().len(), kept.unread), (1, vec![broken.clone()]), "a gravação devolve a máquina como estava");

        // A ativa que o app põe na lista sozinho está no mesmo endereço, e mesmo assim a original fica.
        include_active(&mut servers, &("https://NB.test/".into(), "nb-token".into()));
        save_connection(&path, "https://nb.test", "nb-token", &servers, &readded).unwrap();
        let kept = read_saved_at(&path).unwrap();
        assert_eq!((kept.servers.unwrap().len(), kept.unread), (2, vec![broken.clone()]));

        // Convite aceito no endereço dela não vale como adicionar a máquina de novo.
        readded.insert(norm("https://nb.test"));
        let invite = ServerEntry { id: "i".into(), address: "https://nb.test".into(), token: "guest".into(), invite: true, ..Default::default() };
        assert_eq!(saved_body("", "", &[invite], vec![broken.clone()], &readded)["servers"].as_array().unwrap().len(), 2);

        // Adicionada de novo pela pessoa: a entrada boa toma o lugar.
        save_connection(&path, "https://pc.test", "pc-token", &servers, &readded).unwrap();
        let fixed = read_saved_at(&path).unwrap();
        assert_eq!((fixed.servers.unwrap().len(), fixed.unread.len()), (2, 0));
    }

    #[test]
    fn a_late_read_keeps_the_saved_entry_and_takes_only_what_is_newer() {
        let connect = api::route::ConnectRoute { url: "https://pc.jeff.hangar.dev.br".into(), id: "pc".into(), device_id: "d1".into(), token: "device".into() };
        let saved = vec![
            ServerEntry { id: "pc".into(), label: "Casa".into(), address: "https://late-pc.invalid".into(), token: "old".into(),
                lan: Some(api::route::Lan { url: String::new(), id: "pc".into() }), ..Default::default() },
            ServerEntry { id: "vps".into(), label: "VPS".into(), address: "https://late-vps.invalid".into(), token: "owner".into(), ..Default::default() },
        ];
        let known = vec![
            ServerEntry { id: "srv-1".into(), label: "late-pc".into(), address: "https://LATE-pc.invalid/".into(), token: "new".into(), connect: Some(connect.clone()), ..Default::default() },
            ServerEntry { id: "srv-2".into(), address: "https://late-vps.invalid".into(), token: "guest".into(), invite: true, ephemeral: true, ..Default::default() },
            ServerEntry { id: "srv-3".into(), address: "https://late-new.invalid".into(), token: "t".into(), ..Default::default() },
        ];
        let list = rejoin(saved.clone(), known);
        assert_eq!(list.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["pc", "vps", "srv-3"]);
        assert_eq!(list[0], ServerEntry { token: "new".into(), connect: Some(connect), ..saved[0].clone() });
        assert_eq!(list[1], saved[1], "o token de convidado não entra na máquina própria");
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_overwritten() {
        for content in ["{\"address\": \"https://pc.test\", \"tok", "[]", "{\"servers\": {\"id\": \"pc\"}}"] {
            let (_dir, path) = saved_file(content);
            assert!(read_saved_at(&path).is_err(), "{content}");
            assert!(save_connection(&path, "https://new.test", "t", &[], &HashSet::new()).is_err(), "{content}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        }
    }

    #[test]
    fn a_missing_file_or_one_without_the_list_is_a_first_launch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("connection.json");
        let first = read_saved_at(&path).unwrap();
        assert!(first.active.is_none() && first.servers.is_none() && first.unread.is_empty());
        std::fs::write(&path, r#"{"address": "http://127.0.0.1:8765", "token": "t"}"#).unwrap();
        let installed = read_saved_at(&path).unwrap();
        assert!(installed.active.is_some() && installed.servers.is_none());
        save_connection(&path, "http://127.0.0.1:8765", "t", &[], &HashSet::new()).unwrap();
        assert_eq!(read_saved_at(&path).unwrap().servers, Some(Vec::new()));
    }

    #[test]
    fn upsert_matches_same_machine_and_keeps_label() {
        let entry = |label: &str, address: &str, token: &str| ServerEntry { id: "x".into(), label: label.into(), address: address.into(), token: token.into(), disabled: false, invite: false, lan: None, ephemeral: false, ..Default::default() };
        let mut list = vec![entry("PC", "http://127.0.0.1:8765", "a")];
        upsert(&mut list, entry("", "http://127.0.0.1:8765/", "b"));
        upsert(&mut list, entry("notebook", "https://notebook.ts.net", "c"));
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].label.as_str(), list[0].token.as_str()), ("PC", "b"));
        assert_eq!(default_label("https://notebook-jefferson.tailcac351.ts.net"), "notebook-jefferson");
    }

    #[test]
    fn ip_addresses_never_become_a_piece_of_a_name() {
        assert_eq!(default_label("http://192.168.15.28:8765"), "192.168.15.28");
        let here = default_label("http://127.0.0.1:8765");
        assert_ne!(here, "127");
        assert_eq!(default_label("http://localhost:8765/"), super::super::invite::computer_name().unwrap_or_else(|| "localhost".into()));
        assert!(is_this_computer("http://[::1]:8765") && !is_this_computer("http://192.168.15.28:8765"));
        // O nome curto gravado antes se conserta; o que a pessoa escolheu fica.
        let entry = |label: &str, address: &str| ServerEntry { label: label.into(), address: address.into(), ..Default::default() };
        let mended = |mut e: ServerEntry| { mend_label(&mut e); e.label };
        assert_eq!(mended(entry("127", "http://127.0.0.1:8765")), here);
        assert_eq!(mended(entry("192", "http://192.168.15.28:8765")), "192.168.15.28");
        assert_eq!(mended(entry("casa", "http://192.168.15.28:8765")), "casa");
    }

    #[test]
    fn connect_sign_in_joins_the_machine_already_saved_by_another_path() {
        let saved = ServerEntry { id: "ts".into(), label: "casa".into(), address: "https://casa-join.tail1.ts.net".into(), token: "owner".into(),
            lan: Some(api::route::Lan { url: String::new(), id: "casa".into() }), connect_refused: true, ..Default::default() };
        let mut list = vec![saved];
        let entered = ServerEntry { id: "srv-new".into(), label: "casa".into(), address: "https://casa.jeff.hangar.dev.br".into(), token: "device".into(), ..Default::default() };
        let connect = api::route::ConnectRoute { url: "https://casa.jeff.hangar.dev.br".into(), id: "casa".into(), device_id: "d1".into(), token: "device".into() };
        let kept = add_connected(&mut list, entered, Some(connect.clone()));
        assert_eq!(list.len(), 1, "a mesma máquina não ganha segunda entrada");
        assert_eq!((kept.id.as_str(), kept.address.as_str(), kept.token.as_str()), ("ts", "https://casa-join.tail1.ts.net", "owner"),
            "o endereço e a senha do dono ficam");
        assert_eq!(kept.connect, Some(connect), "a credencial de aparelho fica só no caminho do Connect");
        assert!(!kept.connect_refused);
        assert_eq!(list[0], kept);
        // Outra máquina, ou sem o identificador lido, entra como entrada nova.
        let other = ServerEntry { id: "srv-2".into(), address: "https://vps.jeff.hangar.dev.br".into(), token: "d2".into(), ..Default::default() };
        assert_eq!(add_connected(&mut list, other.clone(), None), other);
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn new_token_from_the_owner_lifts_the_connect_refusal() {
        let refused = |token: &str| ServerEntry { address: "https://refusal-test.invalid".into(), token: token.into(), connect_refused: true, ..Default::default() };
        let mut list = vec![refused("old")];
        // Reconectar com o mesmo token não é ação do dono: a recusa fica.
        upsert(&mut list, refused("old"));
        assert!(list[0].connect_refused);
        upsert(&mut list, refused("new"));
        assert!(!list[0].connect_refused);
    }

    #[test]
    fn invite_flag_survives_the_plain_upsert_of_the_first_connection() {
        let mut list = vec![ServerEntry { id: "i".into(), label: "Convite · Jefferson".into(), address: "https://h:8443".into(),
            token: "g".into(), disabled: false, invite: true, lan: None, ephemeral: false, ..Default::default() }];
        // O `Sessions(Ok)` da conexão faz upsert sem a marca: ela não pode cair.
        upsert(&mut list, ServerEntry { id: "x".into(), label: String::new(), address: "https://h:8443/".into(),
            token: "g".into(), disabled: false, invite: false, lan: None, ephemeral: false, ..Default::default() });
        assert!(list[0].invite);
        let old: ServerEntry = serde_json::from_str(r#"{"id":"a","label":"PC","address":"http://127.0.0.1:8765","token":"t"}"#).unwrap();
        assert!(!old.invite);
        assert!(old.connect.is_none() && !old.connect_refused, "arquivo de antes do Connect carrega sem o terceiro caminho");
    }

    #[test]
    fn pair_only_entry_never_becomes_a_section() {
        let entry = |invite, ephemeral, disabled| ServerEntry { invite, ephemeral, disabled, ..Default::default() };
        assert!(!has_section(&entry(true, true, false)), "a entrada só do par fica fora da barra");
        assert!(has_section(&entry(true, false, false)), "convite de compartilhar segue com a seção dele");
        assert!(has_section(&entry(false, false, false)) && !has_section(&entry(false, false, true)));
    }

    #[::gpui::test]
    fn credential_or_scope_change_drops_remote_integration_requests(cx: &mut gpui::TestAppContext) {
        let runtime = Arc::new(Runtime::new().unwrap());
        let entry_unchanged = ServerEntry {
            id: "s1".into(),
            address: "https://unchanged.invalid".into(),
            token: "tok-1".into(),
            ..Default::default()
        };
        let entry_reauthed = ServerEntry {
            id: "s2".into(),
            address: "https://reauthed.invalid".into(),
            token: "tok-new".into(),
            ..Default::default()
        };
        let entry_scope_changed = ServerEntry {
            id: "s3".into(),
            address: "https://scope.invalid".into(),
            token: "tok-3".into(),
            invite: true,
            ..Default::default()
        };

        let key_unchanged = norm(&entry_unchanged.address);
        let key_reauthed = norm(&entry_reauthed.address);
        let key_scope = norm(&entry_scope_changed.address);
        let key_removed = norm("https://removed.invalid");

        let remote = HashMap::from([
            (
                key_unchanged.clone(),
                RemoteList {
                    scope: Some(RemoteScope::from_entry(&entry_unchanged)),
                    ..Default::default()
                },
            ),
            (
                key_reauthed.clone(),
                RemoteList {
                    scope: Some(RemoteScope {
                        address: entry_reauthed.address.clone(),
                        token: "tok-old".into(),
                        invite: false,
                        connect: None,
                        connect_refused: false,
                    }),
                    ..Default::default()
                },
            ),
            (
                key_scope.clone(),
                RemoteList {
                    scope: Some(RemoteScope {
                        address: entry_scope_changed.address.clone(),
                        token: "tok-3".into(),
                        invite: false,
                        connect: None,
                        connect_refused: false,
                    }),
                    ..Default::default()
                },
            ),
        ]);

        let api = Api::new("http://127.0.0.1:8765", "tok").unwrap();
        let req_unchanged = cx.update(|cx| super::integration_requests::IntegrationRequests::for_test(runtime.clone(), Some(api.clone()), cx));
        let req_reauthed = cx.update(|cx| super::integration_requests::IntegrationRequests::for_test(runtime.clone(), Some(api.clone()), cx));
        let req_scope = cx.update(|cx| super::integration_requests::IntegrationRequests::for_test(runtime.clone(), Some(api.clone()), cx));
        let req_removed = cx.update(|cx| super::integration_requests::IntegrationRequests::for_test(runtime, Some(api), cx));

        let mut integrations = HashMap::from([
            (key_unchanged.clone(), req_unchanged.clone()),
            (key_reauthed.clone(), req_reauthed.clone()),
            (key_scope.clone(), req_scope.clone()),
            (key_removed.clone(), req_removed.clone()),
        ]);

        let wanted = vec![entry_unchanged, entry_reauthed, entry_scope_changed];
        cx.update(|cx| drop_stale_remote_integrations(&remote, &mut integrations, "", &wanted, cx));

        assert!(integrations.contains_key(&key_unchanged));
        assert!(!integrations.contains_key(&key_reauthed));
        assert!(!integrations.contains_key(&key_scope));
        assert!(!integrations.contains_key(&key_removed));

        req_unchanged.update(cx, |r, _| {
            assert_eq!(r.count(), 1);
            assert!(r.has_api());
        });
        for dropped in [&req_reauthed, &req_scope, &req_removed] {
            dropped.update(cx, |r, _| {
                assert_eq!(r.count(), 0);
                assert!(!r.has_api());
            });
        }
    }
}
