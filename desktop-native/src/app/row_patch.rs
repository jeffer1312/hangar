use std::{collections::HashMap, ops::Range};
use crate::{api::dto::ChatEvent, conversation::{Item, Tool}};

/// Recebe somente o sufixo invalidado; os índices devolvidos pertencem à lista inteira.
pub(super) struct RowPatch {
    pub remove: Range<usize>,
    pub insert: Range<usize>,
    pub resized: Vec<usize>,
}

impl RowPatch {
    pub fn between(from: usize, old: &[String], old_signatures: &[String], new: &[String], signatures: &[String], dirty: usize) -> Self {
        let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take_while(|(a, b)| a == b).count();
        let previous: HashMap<_, _> = old.iter().zip(old_signatures).collect();
        let resized = new.iter().zip(signatures).enumerate().filter_map(|(i, (id, signature))| {
            previous.get(id).filter(|old| i < dirty || *old != &signature).map(|_| from + i)
        }).collect();
        Self { remove: from + prefix..from + old.len() - suffix, insert: prefix..new.len() - suffix, resized }
    }
}

/// Chegada que entra animada: poucas linhas novas numa conversa já na tela, tirando no máximo linhas ao vivo
/// (`live`). Troca de linha gravada, histórico carregando e páginas antigas aparecem direto.
pub(super) fn arriving(prefix: usize, removed: &[&str], added: usize, live: &[&str]) -> bool {
    prefix > 0 && (1..=4).contains(&added) && removed.iter().all(|id| live.contains(id))
}

/// A resposta gravada continua a prévia que estava na tela: começa pelo mesmo texto e a prévia já mostrava pelo
/// menos metade dele. Menos que isso, a troca mostraria quase tudo de uma vez no lugar de um começo.
pub(super) fn continues(preview: &str, recorded: &str) -> bool {
    recorded.starts_with(preview) && preview.len() * 2 >= recorded.len()
}

/// `sync_tail_rows` só pode mexer na cauda se `self.chat.events` continua alinhado à projeção de `conversation`
/// e se `row_ids`, `row_signatures` e `row_assets` cobrem exatamente o prefixo atual de itens (ex.: quando
/// `Item::Tasks` sai da barra de rodapé para a conversa no fim do turno, ou quando um lote SSE removeu evento
/// antes de um quadro de estado).
pub(super) fn tail_needs_full_sync(
    prefix_items: usize,
    row_ids_len: usize,
    row_signatures_len: usize,
    row_assets_len: usize,
    chat_unsynced: usize,
    events_len: usize,
    conversation_cursor: usize,
) -> bool {
    chat_unsynced < events_len
        || events_len != conversation_cursor
        || row_ids_len < prefix_items
        || row_signatures_len < prefix_items
        || row_assets_len != prefix_items
}

/// Índice de partida do sufixo a reconstruir: nunca ultrapassa `items` nem os vetores paralelos
/// (`row_ids`, `row_signatures`, `row_assets`), evitando pânico em `drain(from..)` e slices `[from..]`.
pub(super) fn suffix_from(
    delta_from: Option<usize>,
    items: usize,
    row_ids_len: usize,
    row_signatures_len: usize,
    row_assets_len: usize,
) -> usize {
    delta_from.unwrap_or(items).min(items).min(row_ids_len).min(row_signatures_len).min(row_assets_len)
}

pub(super) fn reset_rows(
    ids: &mut Vec<String>,
    arrived: &mut HashMap<String, std::time::Instant>,
    folds: &mut HashMap<String, (bool, Option<std::time::Instant>)>,
) {
    ids.clear();
    arrived.clear();
    folds.clear();
}

/// As chaves pertencem à linha, permitindo descartar só seus caches ao reconstruí-la.
#[derive(Default)]
pub(super) struct RowAssets {
    pub prepared: Vec<String>,
    pub parts: Vec<String>,
}

impl RowAssets {
    pub fn of(item: &Item, events: &[ChatEvent], paired: &HashMap<usize, usize>) -> Self {
        let mut assets = Self::default();
        let mut tools = Vec::new();
        match item {
            Item::Event(i) => assets.prepared.push(events[*i].id.clone()),
            Item::Orphan(i) => assets.prepared.push(format!("{}:result", events[*i].id)),
            Item::Tool(tool) => tools.push(*tool),
            Item::Agents { tools: batch, .. } => tools.extend(batch),
            Item::Group { tools: group, .. } => {
                assets.parts.extend(group.iter().map(|tool| events[tool.call].id.clone()));
                tools.extend(group.iter().copied().filter(|tool| events[tool.call].kind != "thinking"));
            }
            Item::Thinking { parts, .. } => tools.extend(parts.iter().filter(|&&i| events[i].kind != "thinking")
                .map(|&call| Tool { call, result: paired.get(&call).copied() })),
            Item::Tasks { .. } => {}
        }
        for tool in tools {
            assets.prepared.push(format!("{}:input", events[tool.call].id));
            assets.prepared.push(format!("{}:result", events[tool.call].id));
            assets.prepared.push(super::memory_card::memory_key(&events[tool.call].id));
            if let Some(result) = tool.result {
                assets.prepared.push(format!("{}:lines", events[result].id));
                assets.prepared.push(super::memory_card::saved_key(&events[result].id));
            }
        }
        assets
    }
}

#[cfg(test)]
mod tests {
    use super::RowPatch;

    fn strings(values: &[&str]) -> Vec<String> { values.iter().map(|s| (*s).into()).collect() }

    #[test]
    fn a_recorded_row_replacing_a_live_one_still_arrives() {
        let live = ["__tool__", "__preview__"];
        assert!(super::arriving(3, &[], 1, &live));
        assert!(super::arriving(3, &["__tool__"], 2, &live));
        assert!(!super::arriving(3, &["pending-1"], 1, &live), "o envio virando a mensagem real aparece direto");
        assert!(!super::arriving(0, &[], 2, &live), "conversa abrindo não anima");
        assert!(!super::arriving(3, &[], 5, &live), "lote grande não anima");
    }

    #[test]
    fn only_a_preview_that_showed_most_of_the_answer_is_continued() {
        assert!(super::continues("Olá, tudo", "Olá, tudo bem?"));
        assert!(!super::continues("Olá", "Olá, tudo bem? Segue a resposta inteira."), "três letras de prévia não são a resposta");
        assert!(!super::continues("**Olá**", "**Olá, tudo bem?**"), "marcação fechada na prévia não é começo do texto gravado");
    }

    #[test]
    fn reset_releases_folds_and_arrivals_before_old_ids_are_lost() {
        use std::{collections::HashMap, time::Instant};
        let mut ids = strings(&["old", "group"]);
        let mut arrived = HashMap::from([("old".into(), Instant::now())]);
        let mut folds = HashMap::from([("group".into(), (true, Some(Instant::now())))]);
        super::reset_rows(&mut ids, &mut arrived, &mut folds);
        assert!(ids.is_empty());
        assert!(arrived.is_empty());
        assert!(folds.is_empty());
    }

    #[test]
    fn row_assets_track_late_results_and_group_parts_for_suffix_cleanup() {
        use crate::{appearance::ThinkingTools, conversation::{View, incremental::Incremental}};
        use serde_json::json;
        let mut events: Vec<crate::api::dto::ChatEvent> = [
            json!({"id":"message","kind":"assistant_msg","text":"Mensagem"}),
            json!({"id":"think","kind":"thinking","text":"Analisar"}),
            json!({"id":"call","kind":"tool_use","tool_use_id":"tool","tool_name":"Read"}),
        ].into_iter().map(|value| serde_json::from_value(value).unwrap()).collect();
        let view = View { merge_thinking: true, thinking: ThinkingTools::All, ..View::default() };
        let mut state = Incremental::default();
        state.update(&events, 0, view);
        let old = super::RowAssets::of(&state.items[1], &events, &state.paired);
        assert_eq!(old.parts, vec!["think", "call"]);
        assert_eq!(old.prepared, vec!["call:input", "call:result", "call:memory"]);
        events.push(serde_json::from_value(json!({"id":"out","kind":"tool_result","tool_use_id":"tool","result":"Saída"})).unwrap());
        let delta = state.update(&events, 3, view);
        assert_eq!(delta.from, 1);
        let new = super::RowAssets::of(&state.items[1], &events, &state.paired);
        assert_eq!(new.prepared, vec!["call:input", "call:result", "call:memory", "out:lines", "out:saved"]);
    }

    #[test]
    fn append_only_splices_new_rows_and_preserves_tail() {
        let old = strings(&["preview", "working"]);
        let new = strings(&["message", "preview", "working"]);
        let patch = RowPatch::between(1000, &old, &strings(&["", ""]), &new, &strings(&["", "", ""]), 1);
        assert_eq!(patch.remove, 1000..1000);
        assert_eq!(patch.insert, 0..1);
        assert!(patch.resized.is_empty());
    }

    #[test]
    fn dirty_content_remeasures_even_with_identical_id_and_signature() {
        let ids = strings(&["same", "working"]);
        let signatures = strings(&["", ""]);
        let patch = RowPatch::between(20, &ids, &signatures, &ids, &signatures, 1);
        assert_eq!(patch.remove, 22..22);
        assert_eq!(patch.resized, vec![20]);
    }

    #[test]
    fn replaced_row_and_changed_tail_get_correct_global_indices() {
        let patch = RowPatch::between(8, &strings(&["old", "live"]), &strings(&["", "before"]),
            &strings(&["new", "live"]), &strings(&["", "after"]), 1);
        assert_eq!(patch.remove, 8..9);
        assert_eq!(patch.insert, 0..1);
        assert_eq!(patch.resized, vec![9]);
    }

    #[test]
    fn empty_suffix_and_tail_only_update_do_not_invalidate_prefix() {
        let ids = strings(&["preview"]);
        let signatures = strings(&[""]);
        let patch = RowPatch::between(12000, &ids, &signatures, &ids, &signatures, 0);
        assert!(patch.resized.is_empty());
        assert_eq!(patch.remove, 12001..12001);
        let patch = RowPatch::between(12000, &[], &[], &[], &[], 0);
        assert_eq!(patch.remove, 12000..12000);
        assert!(patch.insert.is_empty());
    }

    #[test]
    fn tail_sync_forces_full_rebuild_and_suffix_clamps_to_row_assets_when_tasks_leave_footer() {
        // Caso real do pânico: 44 itens em `row_assets` enquanto `Item::Tasks` (índice 44) estava na barra,
        // `row_ids` com 45+ por causa de linhas ao vivo na cauda; ao virar `idle`, `prefix_items` sobe para 45.
        assert!(super::tail_needs_full_sync(45, 45, 45, 44, 100, 100, 100));
        assert!(super::tail_needs_full_sync(45, 46, 46, 44, 100, 100, 100));
        // Direção inversa (`idle` → `working`): `Item::Tasks` volta para a barra e `prefix_items` cai para 44.
        assert!(super::tail_needs_full_sync(44, 45, 45, 45, 100, 100, 100));
        // Lote SSE alterou ou encolheu `chat.events` antes do `sync_rows` do fim do lote.
        assert!(super::tail_needs_full_sync(44, 46, 46, 44, 99, 100, 100));
        assert!(super::tail_needs_full_sync(44, 46, 46, 44, 99, 99, 100));
        // Alinhado com cauda viva: pode atualizar só a cauda.
        assert!(!super::tail_needs_full_sync(44, 46, 46, 44, 100, 100, 100));
        // `suffix_from` nunca excede `row_assets_len` mesmo quando `delta.from == 45` e `row_ids_len >= 45`.
        assert_eq!(super::suffix_from(Some(45), 45, 45, 45, 44), 44);
        assert_eq!(super::suffix_from(Some(45), 46, 46, 46, 44), 44);
        assert_eq!(super::suffix_from(None, 45, 46, 46, 44), 44);
        assert_eq!(super::suffix_from(Some(42), 45, 46, 46, 44), 42);
    }
}
