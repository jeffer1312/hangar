//! As respostas das rotas da página Memória (`/api/memory/places`, `place`, `stats`, `activity` e `/api/dream/runs`), como o
//! servidor manda, e as de `/api/memory/team` que o explorador usa. O nativo não usa o `packages/core`: estes tipos são a
//! cópia em Rust do contrato, só com os campos que a tela lê.
use super::super::memory_dream::NoteCounts;
use super::super::private_memory::team::Draft;
use serde::Deserialize;

/// `GET /api/memory/places`: as camadas, a equipe e os projetos, do movimento mais novo para o mais velho.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Places {
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub team: Team,
    pub projects: Vec<Project>,
    pub storage_dir: String,
    #[serde(default)]
    pub team_supported: bool,
    #[serde(default)]
    pub sync_supported: bool,
    /// A busca pelo sentido somando os projetos; `None` em servidor de antes.
    #[serde(default)]
    pub semantic: Option<Semantic>,
}

/// `state`: o da maior parte dos projetos (`indexing`, `ready`, `off`, `no_key`...).
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Semantic {
    pub state: String,
    #[serde(default)]
    pub indexed: u64,
    #[serde(default)]
    pub total: u64,
    /// Algum projeto ainda no preparo, mesmo com o estado geral pronto.
    #[serde(default)]
    pub indexing: bool,
    /// Os nomes dos projetos com a busca falhando.
    #[serde(default)]
    pub failing: Vec<String>,
    /// A tentativa mais próxima entre os que falham.
    #[serde(default)]
    pub retry_at: Option<String>,
}

/// `pessoal` ou `conhecimento`.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Layer {
    pub id: String,
    pub count: u64,
    #[serde(default)]
    pub unreadable: Vec<Unreadable>,
    #[serde(default)]
    pub refused: Vec<Refused>,
}

/// Nota que o servidor deixou fora da lista e da busca porque o arquivo não pôde ser lido.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Unreadable { pub id: String }

/// Versão de outra máquina que o servidor recusou; a nota pode abrir normal na versão de antes.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Refused { pub id: String, pub reason: String }

#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Team {
    pub drafts: u64,
    /// Uma por memória da empresa vinculada nesta máquina.
    #[serde(default)]
    pub orgs: Vec<TeamOrg>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct TeamOrg { pub org: String, pub org_name: String, pub name: String }

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Project {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub path: Option<String>,
    /// Pasta dos .md na máquina do servidor.
    pub dir: String,
    pub count: u64,
    /// Vazio em servidor de antes.
    #[serde(default)]
    pub unreadable: Vec<Unreadable>,
    #[serde(default)]
    pub refused: Vec<Refused>,
}

/// Uma nota como a página mostra.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Note {
    pub id: String,
    pub revision: u64,
    pub title: String,
    pub body: String,
    pub kind: String,
    pub validity: String,
    pub pinned: bool,
    pub updated_at: String,
    #[serde(default)]
    pub evidence: Option<String>,
}

/// O uso de uma nota pelos agentes: `reads` = leitura e acerto da consulta automática. `last_at` em segundos Unix.
#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Uses {
    pub reads: u64,
    pub last_at: Option<i64>,
    pub last_provider: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct ListedNote {
    #[serde(flatten)]
    pub note: Note,
    #[serde(default)]
    pub uses: Uses,
}

/// Ação `list` do `POST /api/memory/place`.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct PlaceList {
    pub notes: Vec<ListedNote>,
    pub total: u64,
    #[serde(default)]
    pub next_offset: Option<u64>,
    #[serde(default)]
    pub paused: Option<bool>,
    /// Com texto, a busca para num teto: `total` é um mínimo.
    #[serde(default)]
    pub total_capped: bool,
}

/// Ação `read`: a nota, o caminho do .md na máquina do servidor e o uso, com os 7 dias do mais velho para hoje.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct PlaceRead {
    pub note: Note,
    pub file: String,
    pub uses: ReadUses,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct ReadUses {
    #[serde(flatten)]
    pub uses: Uses,
    #[serde(default)]
    pub days: Vec<u32>,
}

/// Ação `history`: as versões anteriores da nota, da mais nova para a mais velha.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct PlaceHistory {
    pub notes: Vec<Note>,
    /// Versões que o servidor não conseguiu ler; o antigo não manda.
    #[serde(default)]
    pub unreadable: Vec<u64>,
}

/// O vínculo de um projeto com a memória da empresa; `project` é o do cartão, não o id local.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct TeamBinding {
    pub name: String,
    pub org: String,
    pub project: String,
}

/// `POST /api/memory/team` com `drafts`: o rascunho de cada projeto. `draft` volta inteiro na publicação.
#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct TeamDrafts { pub drafts: Vec<TeamDraftItem> }

#[derive(Clone, Debug, Deserialize)]
pub(super) struct TeamDraftItem {
    /// Id local do projeto.
    pub project: String,
    pub label: String,
    #[serde(default)]
    pub binding: Option<TeamBinding>,
    pub draft: Draft,
    /// O agente que preparou; `None`, o próprio dono.
    #[serde(default)]
    pub source: Option<String>,
}

/// `POST /api/memory/team` com `published`: as decisões de cada vínculo.
#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct TeamPublished { pub items: Vec<TeamPublishedItem> }

#[derive(Clone, Debug, Deserialize)]
pub(super) struct TeamPublishedItem {
    pub project: String,
    pub org_name: String,
    pub name: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub decisions: Vec<TeamDecision>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct TeamDecision {
    pub id: String,
    pub revision: u64,
    pub author: String,
    #[serde(default)]
    pub can_revise: bool,
    pub updated_at: String,
    pub title: String,
    pub body: String,
}

/// A resposta de um comando da equipe de um projeto (`status`, `preview`, `publish`, `draft`, `withdraw`).
#[derive(Clone, Debug, Deserialize)]
pub(super) struct TeamStatus {
    #[serde(default)]
    pub binding: Option<TeamBinding>,
    #[serde(default)]
    pub registry: Option<TeamRegistry>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct TeamRegistry {
    #[serde(default)]
    pub audience: Vec<serde_json::Value>,
    #[serde(default)]
    pub preview: Option<TeamPreview>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct TeamPreview { pub draft: serde_json::Value, pub token: String }

/// `GET /api/memory/stats?days=7`. O Sonho e o mês da resposta ficam de fora: a tela os lê da máquina que sonha.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Stats {
    pub notes: NoteStats,
    pub uses: UseStats,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct NoteStats { pub total: u64, pub new_week: u64 }

/// `search` soma a busca do agente e a consulta automática.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct UseStats { pub search: u64, pub read: u64, pub empty: u64 }

/// `GET /api/memory/activity`.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Activity {
    pub items: Vec<ActivityItem>,
    #[serde(default)]
    pub dream_unavailable: bool,
}

/// `kind`: `dream`, `agent_read`, `agent_search`, `agent_save`, `agent_forget`, `agent_recall`, `owner_taught`,
/// `owner_imported` ou `owner_forgot`. `at` em segundos Unix. A rodada do Sonho traz os projetos e as notas dela; servidor
/// de antes, não.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct ActivityItem {
    pub at: i64,
    pub kind: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub project_label: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub hits: Option<u64>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub projects: Option<u64>,
    #[serde(default)]
    pub notes: Option<NoteCounts>,
}

/// `GET /api/dream/runs?since=<unix>`, da máquina que sonha, a mais nova primeiro.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct Runs { pub runs: Vec<Run> }

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Run {
    pub run_id: String,
    /// Segundos Unix.
    pub at: i64,
    pub projects: u64,
    pub cost_usd: f64,
    #[serde(default)]
    pub notes: Option<NoteCounts>,
}

#[cfg(test)]
mod tests {
    use super::super::super::memory_dream::RunDetail;
    use super::{Activity, PlaceList, PlaceRead, Places, Runs, Semantic, Stats, TeamDrafts, TeamPublished, TeamStatus};
    use serde_json::json;

    #[test]
    fn the_server_replies_parse() {
        let places: Places = serde_json::from_value(json!({
            "layers": [{"id": "pessoal", "count": 3, "unreadable": [{"id": "notes/x", "reason": "no_header"}]}, {"id": "conhecimento", "count": 0}], "team": {"drafts": 1},
            "projects": [{"id": "p1", "label": "hangar", "path": "/src/hangar", "dir": "/m/p1", "count": 318, "paused": false, "last_at": null,
                "refused": [{"id": "notes/y", "reason": "taken"}]}],
            "storage_dir": "/m", "team_supported": true, "sync_supported": false,
        })).unwrap();
        assert_eq!((places.layers.len(), places.team.drafts, places.projects[0].count), (2, 1, 318));
        assert_eq!(places.layers[0].unreadable[0].id, "notes/x");
        assert_eq!((places.projects[0].refused[0].id.as_str(), places.layers[0].refused.len()), ("notes/y", 0));
        assert!(places.layers[1].unreadable.is_empty() && places.projects[0].unreadable.is_empty());
        let semantic: Semantic = serde_json::from_value(json!({"state": "ready", "indexed": 5, "total": 7, "retry_at": "2030-01-02T03:00:00Z",
            "failing": ["app"]})).unwrap();
        assert_eq!((semantic.failing[0].as_str(), semantic.retry_at.is_some()), ("app", true));
        let old: Semantic = serde_json::from_value(json!({"state": "suspended"})).unwrap();
        assert!(old.failing.is_empty() && old.retry_at.is_none());

        let note = json!({"id": "n", "revision": 2, "title": "t", "body": "b", "kind": "decision", "validity": "current", "pinned": false,
            "updated_at": "2026-12-16T00:00:00Z", "evidence": null});
        let mut listed = note.clone();
        listed["uses"] = json!({"reads": 4, "shown": 1, "last_at": 1797000000, "last_provider": "claude"});
        let list: PlaceList = serde_json::from_value(json!({"notes": [listed], "total": 40, "next_offset": 30, "search_mode": "text"})).unwrap();
        assert_eq!((list.notes[0].uses.reads, list.notes[0].note.kind.as_str(), list.next_offset), (4, "decision", Some(30)));

        let read: PlaceRead = serde_json::from_value(json!({"note": note, "file": "/m/p1/decisions/t.md",
            "uses": {"reads": 0, "shown": 0, "last_at": null, "last_provider": null, "days": [0, 0, 1, 0, 0, 0, 2]}})).unwrap();
        assert_eq!(read.uses.days.iter().sum::<u32>(), 3);

        let stats: Stats = serde_json::from_value(json!({
            "notes": {"total": 414, "new_week": 23, "daily": [1, 2, 3, 4, 5, 6, 2]},
            "uses": {"search": 52, "read": 34, "empty": 9, "daily": [1, 2, 3, 4, 5, 6, 7]},
            "dreams": null, "month": {"key_usd": 3.4, "account_usd": 0.0, "cap_known": true, "cap_usd": 20.0, "daily": [0, 0, 0, 0, 0, 1.2, 2.2]},
        })).unwrap();
        assert_eq!((stats.notes.total, stats.notes.new_week, stats.uses.search, stats.uses.empty), (414, 23, 52, 9));

        let activity: Activity = serde_json::from_value(json!({"items": [{"at": 1, "kind": "dream", "run_id": "r", "projects": 3, "cost_usd": 0.42,
            "notes": {"new": 3, "changed": 5, "removed": 0}},
            {"at": 2, "kind": "agent_search", "provider": "codex", "title": "token", "hits": 2}], "dream_unavailable": true})).unwrap();
        assert_eq!((activity.items[1].hits, activity.dream_unavailable), (Some(2), true));
        assert_eq!((activity.items[0].projects, activity.items[0].notes.map(|n| n.changed)), (Some(3), Some(5)));

        let runs: Runs = serde_json::from_value(json!({"runs": [{"run_id": "r", "at": 1797000000, "projects": 3, "cost_usd": 0.42,
            "notes": {"new": 3, "changed": 5, "removed": 0}}], "month": {"month": "2026-12", "key_usd": 3.4, "account_usd": 0.0}, "month_cap_usd": null})).unwrap();
        assert_eq!((runs.runs[0].run_id.as_str(), runs.runs[0].projects, runs.runs[0].notes.map(|n| n.changed)), ("r", 3, Some(5)));

        let detail: RunDetail = serde_json::from_value(json!({"run_id": "r", "projects": [{"run_id": "r", "project": "memory:p1", "at": "2026-12-16T00:00:00Z",
            "cost_usd": 0.2, "places": [{"machine": "notebook", "root": "memory:p1", "dir": null, "before": {"a.md": "x"}, "after": {"a.md": "y"},
            "written": true, "error": null}]}]})).unwrap();
        assert_eq!((detail.projects[0].project.as_str(), detail.projects[0].places[0].written), ("memory:p1", true));
        assert!(detail.projects[0].dropped.is_empty(), "servidor de antes não manda as recusas");
        let refused: RunDetail = serde_json::from_value(json!({"projects": [{"project": "memory:p1", "places": [], "dropped": ["Descartada (merge) — motivo"]}]})).unwrap();
        assert_eq!(refused.projects[0].dropped, ["Descartada (merge) — motivo"]);

        let drafts: TeamDrafts = serde_json::from_value(json!({"drafts": [{"project": "p1", "label": "hangar",
            "binding": {"name": "Web", "org": "pmedico", "project": "c1", "hosted": true, "card": "x"},
            "draft": {"id": null, "expected_revision": 0, "title": "t", "body": "b", "rationale": "", "applies_to": ""}, "source": null}],
            "unreadable": []})).unwrap();
        assert_eq!((drafts.drafts[0].binding.as_ref().map(|b| b.project.as_str()), drafts.drafts[0].draft.content.title.as_str()), (Some("c1"), "t"));

        let published: TeamPublished = serde_json::from_value(json!({"items": [{"project": "p1", "label": "hangar", "org": "pmedico",
            "org_name": "PMédico", "name": "Web", "online": true, "next_before": null, "decisions": [{"id": "d", "revision": 1, "author": "a",
            "editor": "a", "can_revise": true, "updated_at": "2026-12-02T00:00:00Z", "title": "t", "body": "b", "rationale": "r", "applies_to": ""}]}]})).unwrap();
        assert_eq!(published.items[0].decisions[0].revision, 1);

        let status: TeamStatus = serde_json::from_value(json!({"online": true, "binding": null, "draft": null, "members": [],
            "registry": {"audience": [{"account": "a", "role": "reader"}], "preview": {"draft": {"title": "t"}, "token": "k"}}})).unwrap();
        assert_eq!(status.registry.and_then(|r| r.preview).map(|p| p.token), Some("k".into()));
    }
}
