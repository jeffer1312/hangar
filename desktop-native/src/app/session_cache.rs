//! Cache LRU em memória de conversas recentes no desktop nativo, com teto rígido de sessões, memória e `TextViewState`,
//! além de pré-busca leve no hover para aberturas frias.
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::{ListAlignment, ListState, px};
use serde_json::Value;

use super::*;

/// Máximo de conversas completas mantidas em cache na troca de sessão.
const MAX_SESSIONS: usize = 12;
/// Teto aproximado de memória para eventos e textos preparados somados no cache.
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// Quantas conversas mais recentes do cache preservam `TextViewState` já parseados.
const MAX_RICH_SESSIONS: usize = 6;
/// Máximo de `TextViewState` retidos por conversa inativa (cobre a janela visível sem acumular tasks).
const MAX_RICH_PER_SESSION: usize = 12;
/// Pré-busca no hover: no máximo 4 respostas curtas (`FIRST_PAGE`) e validade curta.
const MAX_PREFETCH: usize = 4;
const PREFETCH_TTL: Duration = Duration::from_secs(15);
/// Soma estimada das pré-buscas guardadas: `FIRST_PAGE` limita eventos, não o tamanho deles.
const PREFETCH_MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) struct SessionCacheKey {
    pub key: SessionKey,
    pub provider: String,
    pub lifecycle_id: Option<String>,
    pub transfer_id: Option<String>,
    pub tracked: Option<bool>,
}

impl SessionCacheKey {
    pub(super) fn of(server: &str, session: &SessionInfo) -> Option<Self> {
        let key = SessionKey::new(server, session)?;
        Some(Self {
            key,
            provider: session.provider.clone(),
            lifecycle_id: session.lifecycle_id.clone(),
            transfer_id: session.transfer_id.clone(),
            tracked: session.tracked,
        })
    }
}

/// Retrato dos ajustes de aparência que afetam a projeção ou as alturas medidas na lista.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AppearanceStamp {
    pub tool_look: appearance::ToolLook,
    pub thinking_tools: appearance::ThinkingTools,
    pub task_list: bool,
    pub table_chart: bool,
    pub reading: appearance::Reading,
    pub font: appearance::Font,
    pub column: u16,
    pub theme_id: Option<appearance::ThemeId>,
}

impl AppearanceStamp {
    pub(super) fn current() -> Self {
        let a = appearance::get();
        Self {
            tool_look: a.tool_look,
            thinking_tools: a.thinking_tools,
            task_list: a.task_list,
            table_chart: a.table_chart,
            reading: a.effective_reading(),
            font: a.font,
            column: a.column,
            theme_id: a.theme_id.clone(),
        }
    }

    pub(super) fn needs_resync(&self, other: &Self) -> bool {
        self.tool_look != other.tool_look
            || self.thinking_tools != other.thinking_tools
            || self.task_list != other.task_list
            || self.table_chart != other.table_chart
    }

    pub(super) fn needs_remeasure(&self, other: &Self) -> bool {
        self.reading != other.reading
            || self.font != other.font
            || self.column != other.column
            || self.theme_id != other.theme_id
    }
}

pub(super) struct CachedConversation {
    pub chat: Chat,
    pub conversation: conversation::incremental::Incremental,
    pub row_ids: Vec<String>,
    pub row_signatures: Vec<String>,
    pub row_assets: Vec<row_patch::RowAssets>,
    pub rail_rows: Vec<(usize, usize)>,
    pub prepared: HashMap<String, Prepared>,
    pub cites: CiteCheck,
    pub tree_parts: HashSet<String>,
    pub tables: HashMap<String, (String, std::rc::Rc<[crate::tables::Table]>)>,
    pub orq_days: HashSet<String>,
    pub last_message: Option<usize>,
    pub rich: HashMap<String, RichText>,
    pub list_state: ListState,
    pub follow: follow::Follow,
    pub etag: Option<String>,
    pub tail_etag: Option<String>,
    pub history_limit: usize,
    pub has_older: bool,
    pub force_resync: bool,
    pub sse_cursor: Option<String>,
    pub stats: Option<Stats>,
    pub plugin_band: Value,
    pub plugin_tasks: Vec<crate::plugin_ui::PluginTaskList>,
    pub plugin_context_cards: Vec<crate::plugin_ui::ContextCardSpec>,
    pub plugin_panes: Vec<Value>,
    pub plugin_shown: Option<Option<String>>,
    pub plugin_columns: Option<f64>,
    pub plugin_source: Option<crate::plugin_ui::UiSource>,
    pub plugin_caps: Vec<String>,
    pub viewport_width: f32,
    pub appearance: AppearanceStamp,
    pub chat_bytes: usize,
    pub approx_bytes: usize,
    pub touched: u64,
}

fn approx_map_bytes(map: &serde_json::Map<String, Value>) -> usize {
    48 + map.iter().map(|(k, v)| 24 + k.len() + approx_json_bytes(v)).sum::<usize>()
}

fn approx_event_bytes(e: &ChatEvent) -> usize {
    let mut total = std::mem::size_of::<ChatEvent>()
        + e.id.len()
        + e.text.as_deref().map_or(0, str::len)
        + e.result.as_deref().map_or(0, str::len)
        + e.tool_name.as_deref().map_or(0, str::len)
        + e.tool_use_id.as_deref().map_or(0, str::len)
        + e.hook_error.as_deref().map_or(0, str::len)
        + e.bg_agent_id.as_deref().map_or(0, str::len);
    if let Some(handoff) = &e.handoff {
        total += [&handoff.from_provider, &handoff.from_model, &handoff.to_provider, &handoff.to_model, &handoff.to_effort]
            .into_iter()
            .map(|field| field.as_deref().map_or(0, str::len))
            .sum::<usize>();
    }
    if let Some(input) = &e.tool_input {
        total += approx_map_bytes(input);
    }
    if let Some(patch) = &e.patch {
        total += patch.iter().map(|h| {
            std::mem::size_of_val(h) + h.lines.iter().map(|l| 24 + l.len()).sum::<usize>()
        }).sum::<usize>();
    }
    if let Some(blocks) = &e.commit_blocks {
        total += blocks.iter().map(|b| 24 + b.len()).sum::<usize>();
    }
    for map in [&e.notice_meta, &e.skill, &e.orq].into_iter().flatten() {
        total += approx_map_bytes(map);
    }
    total
}

fn approx_json_bytes(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => 16,
        Value::String(s) => 24 + s.len(),
        Value::Array(items) => 24 + items.iter().map(approx_json_bytes).sum::<usize>(),
        Value::Object(map) => approx_map_bytes(map),
    }
}

impl CachedConversation {
    pub(super) fn estimate_chat_bytes(chat: &Chat) -> usize {
        chat.events.iter().map(approx_event_bytes).sum()
    }

    pub(super) fn estimate_aux_bytes(
        prepared: &HashMap<String, Prepared>,
        tables: &HashMap<String, (String, std::rc::Rc<[crate::tables::Table]>)>,
        plugin_band: &Value,
        plugin_panes: &[Value],
    ) -> usize {
        let prep_bytes: usize = prepared.values().map(|p| match p {
            Prepared::Message { markdown, .. } => 96 + markdown.len(),
            Prepared::Lines(_) => 16,
            Prepared::Detail { fenced, full, .. } => 96 + fenced.len() + full.len(),
            Prepared::Memory(card) => 96 + card.as_ref().map_or(0, |card| card.bytes()),
            Prepared::Saved(_) => 16,
        }).sum();
        let tables_bytes: usize = tables.values().map(|(src, _)| 64 + src.len()).sum();
        let plugin_bytes = approx_json_bytes(plugin_band)
            + plugin_panes.iter().map(approx_json_bytes).sum::<usize>();
        prep_bytes
            .saturating_add(tables_bytes)
            .saturating_add(plugin_bytes)
    }

    fn trim_rich(rich: &mut HashMap<String, RichText>) {
        // Não retém prévia ao vivo nem visões fora da lista (`__…__`) entre sessões.
        rich.retain(|key, item| key != PREVIEW && !item.row.starts_with("__"));
        if rich.len() <= MAX_RICH_PER_SESSION {
            return;
        }
        let mut by_age: Vec<(u64, String)> = rich.iter().map(|(k, v)| (v.touched, k.clone())).collect();
        by_age.sort_unstable_by_key(|(touched, _)| *touched);
        let drop_count = rich.len() - MAX_RICH_PER_SESSION;
        for (_, key) in by_age.into_iter().take(drop_count) {
            rich.remove(&key);
        }
    }
}

pub(super) struct PrefetchedHistory {
    pub history: api::History,
    pub limit: usize,
    pub fetched_at: Instant,
    approx_bytes: usize,
}

#[derive(Default)]
pub(super) struct SessionCache {
    tick: u64,
    prefetch_seq: u64,
    entries: HashMap<SessionCacheKey, CachedConversation>,
    prefetch: HashMap<SessionCacheKey, PrefetchedHistory>,
    prefetch_flight: Option<(u64, SessionCacheKey, tokio::task::AbortHandle)>,
}

impl SessionCache {
    pub(super) fn put(&mut self, key: SessionCacheKey, mut entry: CachedConversation) {
        // Entrada única acima do teto de 32 MiB (ex.: "Carregar tudo") não fica retida nem expulsa conversas menores.
        if entry.approx_bytes > MAX_BYTES {
            self.entries.remove(&key);
            return;
        }
        self.tick = self.tick.saturating_add(1);
        entry.touched = self.tick;
        CachedConversation::trim_rich(&mut entry.rich);
        self.entries.insert(key, entry);
        self.enforce_limits();
    }

    pub(super) fn take(&mut self, key: &SessionCacheKey) -> Option<CachedConversation> {
        self.entries.remove(key)
    }

    pub(super) fn contains(&self, key: &SessionCacheKey) -> bool {
        self.entries.contains_key(key)
    }

    pub(super) fn evict(&mut self, key: &SessionCacheKey) {
        self.entries.remove(key);
        self.prefetch.remove(key);
    }

    pub(super) fn evict_session(&mut self, server: &str, name: &str) {
        let target = super::servers::norm(server);
        self.entries.retain(|k, _| !(super::servers::norm(&k.key.server) == target && k.key.name == name));
        self.prefetch.retain(|k, _| !(super::servers::norm(&k.key.server) == target && k.key.name == name));
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.prefetch.clear();
        if let Some((_, _, handle)) = self.prefetch_flight.take() {
            handle.abort();
        }
    }

    /// Quando o parse assíncrono de um `TextViewState` termina com a sessão inativa no cache, remede a linha dela.
    pub(super) fn remeasure_row(&mut self, session_key: Option<&SessionKey>, owner: &str) {
        let Some(session_key) = session_key else { return };
        for (key, entry) in &mut self.entries {
            if &key.key == session_key
                && let Some(i) = entry.row_ids.iter().position(|id| id == owner)
            {
                entry.list_state.remeasure_items(i..i + 1);
            }
        }
    }

    pub(super) fn has_fresh_prefetch(&self, key: &SessionCacheKey) -> bool {
        self.prefetch
            .get(key)
            .is_some_and(|p| p.fetched_at.elapsed() <= PREFETCH_TTL)
    }

    pub(super) fn prefetch_in_flight_for(&self, key: &SessionCacheKey) -> bool {
        self.prefetch_flight
            .as_ref()
            .is_some_and(|(_, k, handle)| k == key && !handle.is_finished())
    }

    pub(super) fn next_prefetch_id(&mut self) -> u64 {
        self.prefetch_seq = self.prefetch_seq.saturating_add(1);
        self.prefetch_seq
    }

    pub(super) fn set_prefetch_flight(&mut self, id: u64, key: SessionCacheKey, handle: tokio::task::AbortHandle) {
        if let Some((_, _, prev)) = self.prefetch_flight.replace((id, key, handle)) {
            prev.abort();
        }
    }

    pub(super) fn store_prefetch(&mut self, id: u64, key: SessionCacheKey, limit: usize, history: api::History) {
        if self.prefetch_flight.as_ref().is_some_and(|(cur, _, _)| *cur == id) {
            self.prefetch_flight = None;
        }
        let now = Instant::now();
        self.prefetch.retain(|_, p| now.saturating_duration_since(p.fetched_at) <= PREFETCH_TTL);
        let approx_bytes = history.events.as_ref().map_or(0, |events| events.iter().map(approx_event_bytes).sum());
        if approx_bytes > PREFETCH_MAX_BYTES {
            api::open_trace(|| format!("prefetch skipped bytes={approx_bytes}"));
            return;
        }
        self.prefetch.remove(&key);
        let mut total: usize = self.prefetch.values().map(|p| p.approx_bytes).sum();
        while self.prefetch.len() >= MAX_PREFETCH || total + approx_bytes > PREFETCH_MAX_BYTES {
            let Some(oldest) = self.prefetch.iter().min_by_key(|(_, p)| p.fetched_at).map(|(k, _)| k.clone()) else { break };
            if let Some(removed) = self.prefetch.remove(&oldest) { total -= removed.approx_bytes; }
        }
        self.prefetch.insert(key, PrefetchedHistory { history, limit, fetched_at: now, approx_bytes });
    }

    pub(super) fn clear_prefetch_flight(&mut self, id: u64) {
        if self.prefetch_flight.as_ref().is_some_and(|(cur, _, _)| *cur == id) {
            self.prefetch_flight = None;
        }
    }

    pub(super) fn take_prefetch(&mut self, key: &SessionCacheKey) -> Option<PrefetchedHistory> {
        let entry = self.prefetch.remove(key)?;
        (entry.fetched_at.elapsed() <= PREFETCH_TTL).then_some(entry)
    }

    fn enforce_limits(&mut self) {
        // Primeiro derruba `rich` (TextViewState) das sessões mais antigas além de `MAX_RICH_SESSIONS`.
        let mut with_rich: Vec<(u64, SessionCacheKey)> = self
            .entries
            .iter()
            .filter(|(_, e)| !e.rich.is_empty())
            .map(|(k, e)| (e.touched, k.clone()))
            .collect();
        if with_rich.len() > MAX_RICH_SESSIONS {
            with_rich.sort_unstable_by_key(|(touched, _)| *touched);
            let excess = with_rich.len() - MAX_RICH_SESSIONS;
            for (_, key) in with_rich.into_iter().take(excess) {
                if let Some(entry) = self.entries.get_mut(&key) {
                    entry.rich.clear();
                }
            }
        }
        let mut total_bytes: usize = self.entries.values().map(|e| e.approx_bytes).sum();
        while self.entries.len() > MAX_SESSIONS || total_bytes > MAX_BYTES {
            let Some(victim) = self.entries.iter().min_by_key(|(_, e)| e.touched).map(|(k, _)| k.clone()) else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim) {
                total_bytes = total_bytes.saturating_sub(removed.approx_bytes);
            }
        }
    }
}

impl Hangar {
    pub(super) fn current_cache_key(&self) -> Option<SessionCacheKey> {
        let server = self.session_server()?;
        let session = self.selected.as_ref()?;
        SessionCacheKey::of(&server, session)
    }

    /// Guarda a conversa atual no cache LRU antes de trocá-la ou fechá-la (somente quando instalada e íntegra).
    pub(super) fn stash_current_session(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.in_tab_preview
            || !self.history_installed
            || self.replace_on_history
            || self.error.is_some()
            || self.chat.events.is_empty()
            // Sem cursor a volta reabre o SSE com `backfill=16`: não há como saber o que chegou entre o snapshot e a assinatura.
            || self.sse_cursor.is_none()
        {
            return;
        }
        let Some(cache_key) = self.current_cache_key() else { return };
        let fresh_list = ListState::new(0, ListAlignment::Bottom, px(300.));
        Self::watch_user_scroll(&fresh_list, cx);
        let list_state = std::mem::replace(&mut self.list_state, fresh_list);
        let mut follow = std::mem::take(&mut self.follow);
        let mut chat = std::mem::take(&mut self.chat);
        let mut prepared = std::mem::take(&mut self.prepared);
        let mut tables = std::mem::take(&mut self.tables);
        let mut tree_parts = std::mem::take(&mut self.tree_parts);
        let plugin_band = std::mem::replace(&mut self.plugin_band, Value::Null);
        let plugin_panes = std::mem::take(&mut self.plugin_panes);
        let mut chat_bytes = match self.cached_bytes.take() {
            Some((ver, bytes)) if ver == chat.version() => bytes,
            _ => CachedConversation::estimate_chat_bytes(&chat),
        };
        let mut approx_bytes = chat_bytes.saturating_add(
            CachedConversation::estimate_aux_bytes(&prepared, &tables, &plugin_band, &plugin_panes),
        );
        let mut conversation = std::mem::take(&mut self.conversation);
        let mut row_ids = std::mem::take(&mut self.row_ids);
        let mut row_signatures = std::mem::take(&mut self.row_signatures);
        let mut row_assets = std::mem::take(&mut self.row_assets);
        let mut rail_rows = std::mem::take(&mut self.rail_rows);
        let mut etag = self.etag.take();
        let tail_etag = self.tail_etag.take();
        // Expansão em voo ainda não instalou a janela pedida: o cache guarda a que está na tela.
        let (mut history_limit, mut has_older) = self.history_fallback.take().unwrap_or((self.history_limit, self.has_older));
        let mut force_resync = false;
        // Conversa gigante acima do teto (ex.: `Ctrl+F` carregando 50k+ eventos): em vez de descartá-la e
        // causar reload frio com tela preta na volta, retém a cauda quente (`HISTORY_PAGE`) e os `TextViewState`.
        if approx_bytes > MAX_BYTES && chat.events.len() > HISTORY_PAGE {
            // Remove bolhas transitórias antes do corte para que os 400 eventos retidos batam com `tail_etag`.
            chat.clear_transient();
            chat.trim_to_tail(HISTORY_PAGE);
            conversation = Default::default();
            row_ids.clear();
            row_signatures.clear();
            row_assets.clear();
            rail_rows.clear();
            prepared.clear();
            tables.clear();
            tree_parts.clear();
            list_state.reset(0);
            follow = Default::default();
            etag = tail_etag.clone();
            history_limit = HISTORY_PAGE;
            has_older = true;
            force_resync = true;
            chat_bytes = CachedConversation::estimate_chat_bytes(&chat);
            approx_bytes = chat_bytes.saturating_add(
                CachedConversation::estimate_aux_bytes(&prepared, &tables, &plugin_band, &plugin_panes),
            );
        }
        let cites = self.cites.take_confirmed();
        let entry = CachedConversation {
            chat,
            conversation,
            row_ids,
            row_signatures,
            row_assets,
            rail_rows,
            prepared,
            cites,
            tree_parts,
            tables,
            orq_days: std::mem::take(&mut self.orq_days),
            last_message: self.last_message.take(),
            rich: std::mem::take(&mut self.rich),
            list_state,
            follow,
            etag,
            tail_etag,
            history_limit,
            has_older,
            force_resync,
            sse_cursor: self.sse_cursor.take(),
            stats: self.stats.take(),
            plugin_band,
            plugin_tasks: std::mem::take(&mut self.plugin_tasks),
            plugin_context_cards: std::mem::take(&mut self.plugin_context_cards),
            plugin_panes,
            plugin_shown: self.plugin_shown.take(),
            plugin_columns: self.plugin_columns.take(),
            plugin_source: self.plugin_source.take(),
            plugin_caps: std::mem::take(&mut self.plugin_caps),
            viewport_width: f32::from(window.viewport_size().width),
            appearance: AppearanceStamp::current(),
            chat_bytes,
            approx_bytes,
            touched: 0,
        };
        self.session_cache.put(cache_key, entry);
    }

    /// Pré-busca a primeira página (`FIRST_PAGE`, com `no_reopen=1`) quando o ponteiro para numa sessão ainda fora do cache.
    pub(super) fn maybe_prefetch_hover(&mut self, target: &sidebar::Target) {
        if self.in_tab_preview || self.window_tray.hidden {
            return;
        }
        if self.selected_target().as_ref() == Some(target) {
            return;
        }
        let Some(session) = self.sessions_of(&target.server).iter().find(|s| s.name == target.name).cloned() else {
            return;
        };
        if !session.readable() || sidebar::fallen(&session) {
            return;
        }
        let Some(api) = (if self.is_active_key(&target.server) {
            self.api.clone()
        } else {
            self.machine_api(&target.server)
        }) else {
            return;
        };
        let Some(cache_key) = SessionCacheKey::of(&api.identity(), &session) else {
            return;
        };
        if self.session_cache.contains(&cache_key)
            || self.session_cache.has_fresh_prefetch(&cache_key)
            || self.session_cache.prefetch_in_flight_for(&cache_key)
        {
            return;
        }
        let name = session.name.clone();
        let connection = self.connection;
        let tx = self.tx.clone();
        let req_id = self.session_cache.next_prefetch_id();
        let key_for_task = cache_key.clone();
        let handle = self.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(35)).await;
            api::route::ensure(&api).await;
            let result = api.history_quiet(&name, FIRST_PAGE, None).await;
            let _ = tx.send(Envelope {
                connection,
                selection: None,
                payload: Payload::PrefetchHistory(req_id, key_for_task, FIRST_PAGE, result),
            }).await;
        }).abort_handle();
        self.session_cache.set_prefetch_flight(req_id, cache_key, handle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // O glob de `gpui_kit::*` traz o `#[test]` da gpui; o nome explícito vence o glob.
    use core::prelude::v1::test;

    fn key(name: &str, jsonl: &str, provider: &str, life: Option<&str>) -> SessionCacheKey {
        SessionCacheKey {
            key: SessionKey { server: "http://127.0.0.1:8765/".into(), name: name.into(), jsonl: jsonl.into() },
            provider: provider.into(),
            lifecycle_id: life.map(str::to_owned),
            transfer_id: None,
            tracked: Some(true),
        }
    }

    fn dummy_entry(bytes: usize) -> CachedConversation {
        CachedConversation {
            chat: Chat::default(),
            conversation: Default::default(),
            row_ids: Vec::new(),
            row_signatures: Vec::new(),
            row_assets: Vec::new(),
            rail_rows: Vec::new(),
            prepared: HashMap::new(),
            cites: CiteCheck::default(),
            tree_parts: HashSet::new(),
            tables: HashMap::new(),
            orq_days: HashSet::new(),
            last_message: None,
            rich: HashMap::new(),
            list_state: ListState::new(0, ListAlignment::Bottom, px(300.)),
            follow: Default::default(),
            etag: Some("\"etag\"".into()),
            tail_etag: Some("\"tail-etag\"".into()),
            history_limit: HISTORY_PAGE,
            has_older: false,
            force_resync: false,
            sse_cursor: Some("stem:100".into()),
            stats: None,
            plugin_band: Value::Null,
            plugin_tasks: Vec::new(),
            plugin_context_cards: Vec::new(),
            plugin_panes: Vec::new(),
            plugin_shown: None,
            plugin_columns: None,
            plugin_source: None,
            plugin_caps: Vec::new(),
            viewport_width: 1280.,
            appearance: AppearanceStamp {
                tool_look: appearance::ToolLook::Chips,
                thinking_tools: appearance::ThinkingTools::None,
                task_list: true,
                table_chart: true,
                reading: appearance::Reading::Auto,
                font: appearance::Font::System,
                column: 100,
                theme_id: None,
            },
            chat_bytes: bytes,
            approx_bytes: bytes,
            touched: 0,
        }
    }

    #[test]
    fn store_prefetch_drops_oversized_pages_and_keeps_total_under_budget() {
        let page = |bytes: usize| api::History {
            events: Some(vec![ChatEvent { id: "e1".into(), text: Some("x".repeat(bytes)), ..Default::default() }]),
            etag: None,
        };
        let mut cache = SessionCache::default();
        let huge = key("huge", "huge.jsonl", "claude", None);
        cache.store_prefetch(1, huge.clone(), 60, page(PREFETCH_MAX_BYTES + 1));
        assert!(!cache.has_fresh_prefetch(&huge));

        let (first, second) = (key("a", "a.jsonl", "claude", None), key("b", "b.jsonl", "claude", None));
        cache.store_prefetch(2, first.clone(), 60, page(5 * 1024 * 1024));
        cache.store_prefetch(3, second.clone(), 60, page(5 * 1024 * 1024));
        assert!(!cache.has_fresh_prefetch(&first));
        assert!(cache.has_fresh_prefetch(&second));
    }

    #[test]
    fn session_cache_evicts_lru_by_count_and_bytes() {
        let mut cache = SessionCache::default();
        for i in 0..(MAX_SESSIONS + 3) {
            cache.put(key(&format!("s{i}"), &format!("/tmp/{i}.jsonl"), "claude", Some("l1")), dummy_entry(1024));
        }
        assert_eq!(cache.entries.len(), MAX_SESSIONS);
        assert!(!cache.contains(&key("s0", "/tmp/0.jsonl", "claude", Some("l1"))));
        assert!(cache.contains(&key(&format!("s{}", MAX_SESSIONS + 2), &format!("/tmp/{}.jsonl", MAX_SESSIONS + 2), "claude", Some("l1"))));

        // Teto de bytes expulsa os mais antigos até caber, mantendo ao menos o mais recente.
        let mut big = SessionCache::default();
        big.put(key("a", "/a", "claude", None), dummy_entry(MAX_BYTES / 2 + 1));
        big.put(key("b", "/b", "claude", None), dummy_entry(MAX_BYTES / 2 + 1));
        assert_eq!(big.entries.len(), 1);
        assert!(!big.contains(&key("a", "/a", "claude", None)));
        assert!(big.contains(&key("b", "/b", "claude", None)));

        // Entrada única acima de MAX_BYTES é descartada sem expulsar conversas menores já em cache.
        big.put(key("huge", "/huge", "claude", None), dummy_entry(MAX_BYTES + 1));
        assert!(!big.contains(&key("huge", "/huge", "claude", None)));
        assert!(big.contains(&key("b", "/b", "claude", None)));

        // `evict_session` casa servidor com ou sem barra final (`Api::identity()` vs `servers::norm`).
        big.evict_session("http://127.0.0.1:8765", "b");
        assert!(!big.contains(&key("b", "/b", "claude", None)));
    }

    #[test]
    fn session_cache_key_isolates_provider_lifecycle_and_jsonl() {
        let mut cache = SessionCache::default();
        let k1 = key("s", "/a.jsonl", "claude", Some("l1"));
        cache.put(k1.clone(), dummy_entry(100));
        assert!(!cache.contains(&key("s", "/b.jsonl", "claude", Some("l1"))));
        assert!(!cache.contains(&key("s", "/a.jsonl", "codex", Some("l1"))));
        assert!(!cache.contains(&key("s", "/a.jsonl", "claude", Some("l2"))));
        assert!(cache.take(&k1).is_some());
    }
}
