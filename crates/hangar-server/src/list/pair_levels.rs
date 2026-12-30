//! O nível dos pares de fora na lista: lê a loja de convites, por isso fica fora dos vínculos (`links`).
use hangar_api::session::SessionRow;

/// Nível de cada sessão sob cada par de fora: o do registro filho dela sob a chave do par; o do
/// par é o da ponta (`local_session`). A pessoa da empresa, quando há, vem do registro do par na loja de convites.
/// Roda a cada tique da lista: as duas lojas são lidas uma vez, e só se alguma linha tem par de fora.
pub fn mark_pair_levels<'a>(rows: impl IntoIterator<Item = &'a mut SessionRow>, share: &crate::share::ShareState) {
    let mut rows = rows.into_iter().filter(|r| r.pair_externals.as_ref().is_some_and(|e| !e.is_empty())).peekable();
    if rows.peek().is_none() { return }
    let store_unreadable = share.store.unreadable();
    let full_by_root = share.store.full_sessions();
    let none = std::collections::HashSet::new();
    // endereço → (raiz, ponta daqui, sessões com acesso completo); o primeiro registro vivo vence.
    let mut by_address = std::collections::HashMap::new();
    for rec in share.pairs.all() {
        if !store_unreadable && !share.store.has_active_pair_root(&rec.share_id) { continue }
        let full = full_by_root.get(&rec.share_id).unwrap_or(&none);
        by_address.entry(rec.address()).or_insert((rec.share_id, rec.local_session, full));
    }
    for row in rows {
        for e in row.pair_externals.iter_mut().flatten() {
            e.down = share.peer_reach.down(&e.address).map(str::to_owned);
            let Some((root, local, full)) = by_address.get(&format!("{}::{}", e.alias, e.session)) else { continue };
            let mine = full.contains(&row.name);
            e.level = if mine { "full" } else { "view" }.into();
            e.pending = !mine && full.contains(local);
            e.requested = !mine && share.access_requests.get(root, &row.name) == Some(crate::share::access_requests::Request::Pending);
            e.person = share.store.person(root);
        }
    }
}
