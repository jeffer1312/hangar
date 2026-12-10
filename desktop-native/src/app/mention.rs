use super::*;
use gpui_kit::component::input::{Rope, RopeExt};
use std::ops::Range;

/// Identidade da menção sob o cursor sem clonar o texto inteiro do compositor.
type TokenSnapshot = (u64, u64, Range<usize>, String);

#[derive(Debug, PartialEq, Eq)]
struct MentionSync {
    redraw: bool,
    search: Option<(u64, String)>,
}

#[derive(Default)]
pub(super) struct Mention {
    snapshot: Option<TokenSnapshot>,
    range: Option<Range<usize>>,
    serial: u64,
    task: Option<JoinHandle<()>>,
    result: Option<Result<Vec<String>, Failure>>,
    pick: usize,
}

impl Mention {
    pub fn close(&mut self) {
        self.serial += 1;
        self.range = None;
        self.result = None;
        if let Some(task) = self.task.take() { task.abort(); }
    }

    /// Atualiza o estado do popup a partir do token `@...` sob o cursor.
    /// Sem `@` e com o popup fechado, não agenda busca nem pede redesenho.
    fn sync_token(&mut self, connection: u64, selection: u64, token: Option<(Range<usize>, String)>, has_target: bool) -> MentionSync {
        let was_open = self.range.is_some();
        let Some((range, query)) = token else {
            self.snapshot = None;
            if was_open {
                self.close();
                self.pick = 0;
                return MentionSync { redraw: true, search: None };
            }
            return MentionSync { redraw: false, search: None };
        };
        let next = (connection, selection, range.clone(), query);
        if self.snapshot.as_ref() == Some(&next) {
            return MentionSync { redraw: false, search: None };
        }
        self.close();
        let query = next.3.clone();
        self.snapshot = Some(next);
        self.pick = 0;
        if !has_target {
            return MentionSync { redraw: was_open, search: None };
        }
        self.range = Some(range);
        let search = (!query.is_empty()).then_some((self.serial, query));
        MentionSync { redraw: true, search }
    }
}

impl Drop for Mention {
    fn drop(&mut self) { self.close(); }
}

/// Extrai `@consulta` sob o cursor diretamente do `Rope` sem clonar o texto inteiro quando não há `@` na linha.
fn mention_query_in_rope(rope: &Rope, selected: &Range<usize>) -> Option<(Range<usize>, String)> {
    if !selected.is_empty() || selected.end == 0 || selected.end > rope.len() {
        return None;
    }
    let point = rope.offset_to_point(selected.end);
    let line_start = rope.line_start_offset(point.row);
    let line = rope.slice_line(point.row);
    let before = line.slice(..point.column.min(line.len()));
    if !before.chunks().any(|chunk| chunk.contains('@')) {
        return None;
    }
    let before_text = before.to_string();
    let (range, query) = composer::mention_query(&before_text, before_text.len())?;
    Some(((line_start + range.start)..(line_start + range.end), query.to_owned()))
}

#[derive(serde::Deserialize)]
struct Search { hits: Vec<Hit> }
#[derive(serde::Deserialize)]
struct Hit { path: String }

impl Hangar {
    fn mention_token_snapshot(&self, cx: &App) -> Option<TokenSnapshot> {
        let input = self.composer.read(cx);
        let selected = input.selected_range();
        let (range, query) = mention_query_in_rope(input.text(), &selected)?;
        Some((self.connection, self.selection, range, query))
    }

    pub(super) fn refresh_mention(&mut self, cx: &mut Context<Self>) {
        let token = {
            let input = self.composer.read(cx);
            let selected = input.selected_range();
            mention_query_in_rope(input.text(), &selected)
        };
        let has_target = token.is_some() && self.selected.is_some() && (self.open_api.is_some() || self.api.is_some());
        let sync = self.mention.sync_token(self.connection, self.selection, token, has_target);
        if sync.redraw {
            self.redraw(panes::Area::Bottom, cx);
        }
        let Some((seq, query)) = sync.search else { return };
        let (Some(api), Some(session)) = (self.session_api(), self.selected.as_ref()) else { return };
        let name = session.name.clone();
        let (connection, selection, tx) = (self.connection, self.selection, self.tx.clone());
        self.mention.task = Some(self.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            let result = api.read(&name, &["files", "search"], &[("q", &query), ("mode", "names")], 15).await
                .and_then(|value| serde_json::from_value::<Search>(value).map_err(|_| Failure::local("invalid_response")))
                .map(|search| search.hits.into_iter().take(8).map(|hit| hit.path).collect());
            let _ = tx.send(Envelope { connection, selection: Some(selection), payload: Payload::Mentions(seq, result) }).await;
        }));
    }

    pub(super) fn mention_is_open(&self, cx: &App) -> bool {
        if self.mention.range.is_none() { return false; }
        let Some(expected) = self.mention.snapshot.as_ref() else { return false };
        if expected.0 != self.connection || expected.1 != self.selection { return false; }
        self.mention_token_snapshot(cx).as_ref() == Some(expected)
    }

    pub(super) fn receive_mentions(&mut self, seq: u64, result: Result<Vec<String>, Failure>, cx: &mut Context<Self>) {
        if seq != self.mention.serial || !self.mention_is_open(cx) { return; }
        self.mention.result = Some(result);
        self.redraw(panes::Area::Bottom, cx);
    }

    pub(super) fn move_mention(&mut self, step: isize, cx: &mut Context<Self>) -> bool {
        if !self.mention_is_open(cx) { return false; }
        if let Some(Ok(paths)) = &self.mention.result {
            if !paths.is_empty() { self.mention.pick = (self.mention.pick as isize + step).rem_euclid(paths.len() as isize) as usize; }
        }
        self.redraw(panes::Area::Bottom, cx);
        true
    }

    pub(super) fn accept_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.mention_is_open(cx) { return false; }
        let path = self.mention.result.as_ref().and_then(|r| r.as_ref().ok()).and_then(|paths| paths.get(self.mention.pick)).cloned();
        if let Some(path) = path { self.pick_mention(path, window, cx); }
        true
    }

    fn pick_mention(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mention_is_open(cx) { return; }
        let range = self.mention.range.clone().unwrap();
        self.replace_composer(range, at_mention(&path), window, cx);
        self.mention.snapshot = self.mention_token_snapshot(cx);
        self.mention.close();
        self.redraw(panes::Area::Bottom, cx);
        self.tour_event(crate::tour::TourEvent::ContextAdded, cx);
    }

    pub(super) fn render_mentions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.mention_is_open(cx) { return None; }
        let note = match &self.mention.result {
            None if self.mention.range.as_ref().is_some_and(|range| range.len() == 1) => Some(tr("mention_hint")),
            None => Some(tr("mention_loading")),
            Some(Err(error)) => Some(Self::fetch_failure(error)),
            Some(Ok(paths)) if paths.is_empty() => Some(tr("mention_empty")),
            _ => None,
        };
        let mut panel = div().flex().flex_col().rounded_md().bg(theme::raised()).p_1();
        if let Some(note) = note {
            panel = panel.child(div().px_3().py_2().text_sm().text_color(theme::muted()).child(note));
        } else if let Some(Ok(paths)) = &self.mention.result {
            for (ix, path) in paths.iter().enumerate() {
                let picked = path.clone();
                panel = panel.child(Button::new(SharedString::from(format!("mention-{path}"))).ghost().small().w_full()
                    .selected(ix == self.mention.pick).tab_stop(false).tooltip(path.clone())
                    .child(div().flex_1().min_w_0().truncate().font_family(theme::MONO).child(format!("@{path}")))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_mention(picked.clone(), window, cx))));
            }
        }
        Some(panel.into_any_element())
    }
}

/// O `@` como o autocompletar do Claude Code grava: caminho com espaço entre aspas, senão o leitor o corta no espaço.
pub(super) fn at_mention(path: &str) -> String {
    if path.contains(' ') { format!("@\"{path}\"") } else { format!("@{path}") }
}

#[cfg(test)]
mod tests {
    use super::{Mention, MentionSync, Rope, mention_query_in_rope};

    #[test]
    fn path_with_a_space_goes_quoted() {
        assert_eq!(super::at_mention("src/main.rs"), "@src/main.rs");
        assert_eq!(super::at_mention("docs/Área de trabalho/a.md"), "@\"docs/Área de trabalho/a.md\"");
    }

    #[test]
    fn mention_query_in_rope_matches_plain_text_and_skips_lines_without_at() {
        let plain = Rope::from("primeira linha\nsegunda linha sem arroba");
        assert_eq!(mention_query_in_rope(&plain, &(plain.len()..plain.len())), None);

        let email = Rope::from("contato user@exemplo.com");
        assert_eq!(mention_query_in_rope(&email, &(email.len()..email.len())), None);

        let multiline = Rope::from("olá mundo\nveja @src/app.rs");
        let end = multiline.len();
        let expected = crate::composer::mention_query(&multiline.to_string(), end)
            .map(|(r, q)| (r, q.to_owned()));
        assert_eq!(mention_query_in_rope(&multiline, &(end..end)), expected);
        // Seleção não vazia não abre busca de menção.
        assert_eq!(mention_query_in_rope(&multiline, &(end - 2..end)), None);
    }

    #[test]
    fn mention_sync_fast_path_skips_redraw_when_closed_and_without_mention() {
        let mut mention = Mention::default();
        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: false, search: None });
        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: false, search: None });

        // Abrir com `@` redesenha sem busca de rede.
        let open_hint = mention.sync_token(1, 1, Some((0..1, String::new())), true);
        assert_eq!(open_hint, MentionSync { redraw: true, search: None });
        assert_eq!(mention.range, Some(0..1));

        // Mesmo token repetido não redesenha nem busca de novo.
        assert_eq!(mention.sync_token(1, 1, Some((0..1, String::new())), true), MentionSync { redraw: false, search: None });

        // Digitar consulta dispara busca e redesenha.
        let search = mention.sync_token(1, 1, Some((0..4, "app".into())), true);
        assert!(search.redraw);
        assert_eq!(search.search.map(|(_, q)| q), Some("app".into()));

        // Fechar (Esc / pick) mantém o snapshot do token: repetir o mesmo token não reabre nem redesenha.
        mention.close();
        assert_eq!(mention.sync_token(1, 1, Some((0..4, "app".into())), true), MentionSync { redraw: false, search: None });
        assert!(mention.range.is_none());

        // Sair do token com o popup já fechado não redesenha; voltar ao mesmo token depois reabre.
        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: false, search: None });
        assert!(mention.sync_token(1, 1, Some((0..4, "app".into())), true).redraw);

        // Apagar o `@` com o popup aberto fecha e redesenha uma vez.
        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: true, search: None });
        assert!(mention.range.is_none());
        assert_eq!(mention.sync_token(1, 1, None, true), MentionSync { redraw: false, search: None });
    }
}
