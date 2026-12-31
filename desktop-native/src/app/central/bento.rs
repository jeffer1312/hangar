//! Motor de layout Bento 2D para a Central (Beta): posiciona cartões de `col_span × row_span`
//! variáveis numa grade adaptativa, permitindo misturar cartões altos (2–4 linhas) com cartões
//! compactos empilhados ao lado e adaptando automaticamente os spans conforme a largura da janela.
use hangar_api::central::WidgetSpan;
use std::collections::BTreeMap;

pub(super) const ROW_HEIGHT: f32 = 166.;
/// Sem caixa em volta, é o vão que separa um bloco do outro.
pub(super) fn grid_gap() -> f32 { if crate::theme::sheet_layout() { 28. } else { 12. } }
pub(super) const MAX_ROWS: u8 = 4;
/// Largura em que CPU, memória e disco cabem lado a lado; empilhados, o disco ficava fora do cartão.
pub(super) const MACHINE_WIDE: f32 = 360.;

/// Cartão já posicionado em células e coordenadas em pixels no palco da grade Bento 2D.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PlacedCard {
    pub id: String,
    pub col: usize,
    pub row: usize,
    pub col_span: usize,
    pub row_span: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct BentoLayout {
    pub cols: usize,
    pub col_pitch: f32,
    pub row_pitch: f32,
    pub stage_height: f32,
    pub placed: Vec<PlacedCard>,
}

/// Tamanho padrão inicial de cada cartão quando o perfil não salvou um span específico.
pub(super) fn default_span(id: &str) -> WidgetSpan {
    match id {
        "scheduled" => WidgetSpan::new(2, 1),
        _ => WidgetSpan::new(2, 2),
    }
}

/// Número efetivo de colunas para a largura disponível, respeitando a preferência do perfil (`0` = auto).
pub(super) fn effective_columns(avail_w: f32, preferred: u8) -> usize {
    let max_for_width = if avail_w >= 1460. {
        8
    } else if avail_w >= 1020. {
        6
    } else if avail_w >= 680. {
        4
    } else if avail_w >= 460. {
        2
    } else {
        1
    };
    let auto_cols = if avail_w >= 1020. {
        6
    } else if avail_w >= 680. {
        4
    } else if avail_w >= 460. {
        2
    } else {
        1
    };
    match preferred {
        4 | 6 | 8 => (preferred as usize).min(max_for_width),
        _ => auto_cols,
    }
}

/// Empacota cartões numa grade 2D densa (first-fit de cima para baixo, esquerda para direita).
pub(super) fn pack_bento(
    items: &[(String, WidgetSpan)],
    cols: usize,
    avail_w: f32,
    row_h: f32,
    gap: f32,
) -> BentoLayout {
    let cols = cols.max(1);
    let col_w = ((avail_w - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(120.);
    let col_pitch = col_w + gap;
    let row_pitch = row_h + gap;

    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let mut placed = Vec::with_capacity(items.len());
    let mut total_rows = 0usize;

    for (id, raw_span) in items {
        let w = (raw_span.cols as usize).clamp(1, cols);
        let h = (raw_span.rows as usize).clamp(1, MAX_ROWS as usize);
        let (row, col) = find_first_fit(&occupied, cols, w, h);

        let needed_rows = row + h;
        if occupied.len() < needed_rows {
            occupied.resize_with(needed_rows, || vec![false; cols]);
        }
        for r in row..needed_rows {
            for c in col..(col + w) {
                occupied[r][c] = true;
            }
        }
        total_rows = total_rows.max(needed_rows);

        placed.push(PlacedCard {
            id: id.clone(),
            col,
            row,
            col_span: w,
            row_span: h,
            x: col as f32 * col_pitch,
            y: row as f32 * row_pitch,
            width: w as f32 * col_w + (w.saturating_sub(1)) as f32 * gap,
            height: h as f32 * row_h + (h.saturating_sub(1)) as f32 * gap,
        });
    }

    let stage_height = if total_rows == 0 {
        0.
    } else {
        total_rows as f32 * row_h + (total_rows.saturating_sub(1)) as f32 * gap
    };

    BentoLayout {
        cols,
        col_pitch,
        row_pitch,
        stage_height,
        placed,
    }
}

/// Divide a altura entre dois cartões da mesma coluna sem mover a linha seguinte.
pub(super) fn balance_pairs(layout: &mut BentoLayout, pending: usize, saved: &BTreeMap<String, WidgetSpan>) {
    for i in 0..layout.placed.len() {
        let (first, rest) = layout.placed.split_at_mut(i + 1);
        let card = &mut first[i];
        if card.row != 0 || card.row_span != 2 || saved.contains_key(&card.id) {
            continue;
        }
        let target = match card.id.as_str() {
            "quotas" => 310.,
            "machine" if card.width >= 410. => 262.,
            // Mais estreito, a legenda de cada medida quebra em duas linhas.
            "machine" if card.width >= MACHINE_WIDE => 294.,
            "attention-inbox" => 148. + 64. * pending.min(3) as f32,
            _ => continue,
        };
        let Some(next) = rest.iter_mut().find(|other| {
            other.col == card.col && other.col_span == card.col_span && other.row == card.row_span
        }) else { continue };
        if saved.contains_key(&next.id) { continue; }
        // Ao redimensionar, o cartão volta à grade. Ceder menos de um passo mantém o sentido do primeiro gesto.
        let freed = (card.height - target).max(0.).min((layout.row_pitch - grid_gap()).max(0.));
        card.height -= freed;
        next.y -= freed;
        next.height += freed;
    }
}

fn find_first_fit(occupied: &[Vec<bool>], cols: usize, w: usize, h: usize) -> (usize, usize) {
    let mut row = 0usize;
    loop {
        for col in 0..=(cols - w) {
            let mut fits = true;
            'check: for r in row..(row + h) {
                if let Some(line) = occupied.get(r) {
                    for &cell in &line[col..(col + w)] {
                        if cell {
                            fits = false;
                            break 'check;
                        }
                    }
                }
            }
            if fits {
                return (row, col);
            }
        }
        row += 1;
    }
}

/// Move `dragged_id` para a posição de `target_id` dentro de `order`.
pub(super) fn reorder_widget(order: &[String], dragged_id: &str, target_id: &str) -> Option<Vec<String>> {
    if dragged_id == target_id {
        return None;
    }
    let from = order.iter().position(|x| x == dragged_id)?;
    let to = order.iter().position(|x| x == target_id)?;
    let mut next = order.to_vec();
    let item = next.remove(from);
    next.insert(to, item);
    Some(next)
}

/// Reordena `dragged_id` em direção a `target_id` garantindo que o empacotamento Bento 2D
/// realmente mude as células visíveis. Preserva a reordenação simples para cartões do mesmo
/// tamanho e retorna `None` se nenhuma inserção alterar a grade.
pub(super) fn reorder_widget_in_bento(
    order: &[String],
    spans: &BTreeMap<String, WidgetSpan>,
    visible_ids: &[String],
    cols: usize,
    dragged_id: &str,
    target_id: &str,
) -> Option<Vec<String>> {
    let base = reorder_widget(order, dragged_id, target_id)?;
    let pack_cells = |ord: &[String]| -> Vec<(String, usize, usize)> {
        let items: Vec<(String, WidgetSpan)> = ord
            .iter()
            .filter(|id| visible_ids.iter().any(|v| v == *id))
            .map(|id| {
                let span = spans.get(id).copied().unwrap_or_else(|| default_span(id));
                (id.clone(), span)
            })
            .collect();
        let mut cells: Vec<(String, usize, usize)> = pack_bento(&items, cols, 1200., ROW_HEIGHT, grid_gap())
            .placed
            .into_iter()
            .map(|c| (c.id, c.row, c.col))
            .collect();
        cells.sort_by(|a, b| a.0.cmp(&b.0));
        cells
    };

    let before = pack_cells(order);
    let after_base = pack_cells(&base);
    if after_base != before {
        return Some(base);
    }

    // Quando spans mistos fazem o first-fit manter as mesmas células após `reorder_widget`
    // (ex.: A=3x1, B=2x1, C=1x1 soltando C sobre B), testa inserções alternativas por proximidade
    // até a célula alvo e escolhe a primeira que move efetivamente os cartões na grade.
    let target_cell = before
        .iter()
        .find(|(id, _, _)| id == target_id)
        .map(|(_, r, c)| (*r as isize, *c as isize));
    let from = order.iter().position(|x| x == dragged_id)?;
    let to = order.iter().position(|x| x == target_id)?;

    let mut best: Option<(isize, usize, Vec<String>)> = None;
    for insert_at in 0..order.len() {
        if insert_at == from || insert_at == to {
            continue;
        }
        let mut cand = order.to_vec();
        let item = cand.remove(from);
        cand.insert(insert_at, item);
        let cells = pack_cells(&cand);
        if cells == before {
            continue;
        }
        let dist = target_cell
            .and_then(|(tr, tc)| {
                cells
                    .iter()
                    .find(|(id, _, _)| id == dragged_id)
                    .map(|(_, r, c)| (*r as isize - tr).abs() + (*c as isize - tc).abs())
            })
            .unwrap_or(0);
        let idx_dist = insert_at.abs_diff(to);
        if best
            .as_ref()
            .is_none_or(|(bd, bi, _)| (dist, idx_dist) < (*bd, *bi))
        {
            best = Some((dist, idx_dist, cand));
        }
    }
    best.map(|(_, _, ord)| ord)
}

/// Calcula o novo `WidgetSpan` durante o arraste da alça de redimensionamento com snap na grade.
pub(super) fn resize_delta_to_span(
    start: WidgetSpan,
    dx: f32,
    dy: f32,
    col_pitch: f32,
    row_pitch: f32,
    max_cols: usize,
) -> WidgetSpan {
    let max_c = (max_cols.clamp(1, 8)) as f32;
    let cols = (start.cols as f32 + dx / col_pitch.max(40.)).round().clamp(1., max_c) as u8;
    let rows = (start.rows as f32 + dy / row_pitch.max(40.)).round().clamp(1., MAX_ROWS as f32) as u8;
    WidgetSpan::new(cols, rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attention_gives_unused_height_to_the_next_card_without_touching_saved_sizes() {
        let cards = ["attention-inbox", "machine", "memory-map", "usage", "other"]
            .map(|id| (id.to_owned(), default_span(id)));
        let original = pack_bento(&cards, 4, 940., ROW_HEIGHT, grid_gap());
        let saved = BTreeMap::from([cards[3].clone()]);
        let mut empty = original.clone();
        balance_pairs(&mut empty, 0, &saved);
        let mut pending = original.clone();
        balance_pairs(&mut pending, 1, &saved);
        assert!(pending.placed[0].height > empty.placed[0].height);
        for layout in [empty, pending] {
            let below = &layout.placed[2];
            assert_eq!(layout.placed[0].height + grid_gap(), below.y);
            assert_eq!(below.y + below.height + grid_gap(), layout.placed[4].y);
            for i in [1, 3, 4] { assert_eq!(layout.placed[i], original.placed[i]); }
        }
    }

    #[test]
    fn first_resize_moves_both_sides_of_an_automatic_pair_in_the_requested_direction() {
        for row_height in [146., ROW_HEIGHT] {
            let cards = ["quotas", "machine", "attention-inbox", "usage", "usage-breakdown", "memory-map"]
                .map(|id| (id.to_owned(), default_span(id)));
            let mut auto = pack_bento(&cards, 6, 1360., row_height, grid_gap());
            balance_pairs(&mut auto, 0, &BTreeMap::new());
            for i in [2, 5] {
                for direction in [-1., 1.] {
                    let mut manual = cards.clone();
                    manual[i].1 = resize_delta_to_span(cards[i].1, 0., direction * auto.row_pitch, auto.col_pitch, auto.row_pitch, 6);
                    let mut resized = pack_bento(&manual, 6, 1360., row_height, grid_gap());
                    balance_pairs(&mut resized, 0, &BTreeMap::from([manual[i].clone()]));
                    let delta = resized.placed[i].height - auto.placed[i].height;
                    assert!(delta * direction > 0., "card {i}, height {row_height}, delta {delta}");
                }
            }
        }
    }

    #[test]
    fn tall_card_packs_alongside_stacked_compact_cards() {
        // Um cartão 2x3 na esquerda convivendo com três cartões 2x1 empilhados ao lado (e um 2x3 na direita).
        let items = vec![
            ("quotas".into(), WidgetSpan::new(2, 3)),
            ("a".into(), WidgetSpan::new(2, 1)),
            ("b".into(), WidgetSpan::new(2, 1)),
            ("c".into(), WidgetSpan::new(2, 1)),
            ("d".into(), WidgetSpan::new(2, 1)),
        ];
        let layout = pack_bento(&items, 6, 1200., ROW_HEIGHT, grid_gap());
        assert_eq!(layout.stage_height, 3. * ROW_HEIGHT + 2. * grid_gap());
        assert_eq!((layout.placed[0].col, layout.placed[0].row, layout.placed[0].row_span), (0, 0, 3));
        assert_eq!((layout.placed[1].col, layout.placed[1].row), (2, 0));
        assert_eq!((layout.placed[2].col, layout.placed[2].row), (4, 0));
        assert_eq!((layout.placed[3].col, layout.placed[3].row), (2, 1));
        assert_eq!((layout.placed[4].col, layout.placed[4].row), (4, 1));
    }

    #[test]
    fn responsive_columns_clamp_wide_spans_on_narrow_windows() {
        assert_eq!(effective_columns(1600., 0), 6);
        assert_eq!(effective_columns(1600., 8), 8);
        assert_eq!(effective_columns(900., 8), 4);
        assert_eq!(effective_columns(500., 6), 2);
        assert_eq!(effective_columns(380., 4), 1);

        let items = vec![
            ("wide".into(), WidgetSpan::new(6, 2)),
            ("side".into(), WidgetSpan::new(3, 1)),
        ];
        let narrow = pack_bento(&items, effective_columns(500., 6), 500., ROW_HEIGHT, grid_gap());
        assert_eq!(narrow.cols, 2);
        assert_eq!(narrow.placed[0].col_span, 2);
        assert_eq!(narrow.placed[1].col_span, 2);
        assert_eq!(narrow.placed[1].row, 2);
    }

    #[test]
    fn reorder_widget_moves_card_to_target_position() {
        let order: Vec<String> = ["a", "b", "c", "d"].into_iter().map(str::to_owned).collect();
        assert_eq!(
            reorder_widget(&order, "d", "b").unwrap(),
            vec!["a", "d", "b", "c"]
        );
        assert_eq!(
            reorder_widget(&order, "a", "c").unwrap(),
            vec!["b", "c", "a", "d"]
        );
        assert!(reorder_widget(&order, "b", "b").is_none());
    }

    #[test]
    fn reorder_widget_in_bento_changes_visible_cells_for_mixed_spans() {
        let order: Vec<String> = ["a", "b", "c"].into_iter().map(str::to_owned).collect();
        let mut spans = BTreeMap::new();
        spans.insert("a".into(), WidgetSpan::new(3, 1));
        spans.insert("b".into(), WidgetSpan::new(2, 1));
        spans.insert("c".into(), WidgetSpan::new(1, 1));

        // Em 4 colunas, [a, b, c] e [a, c, b] empacotam nas mesmas células (a=(0,0), c=(0,3), b=(1,0)).
        let next = reorder_widget_in_bento(&order, &spans, &order, 4, "c", "b").unwrap();
        assert_ne!(next, vec!["a", "c", "b"]);
        assert_eq!(next, vec!["c", "a", "b"]);
    }

    #[test]
    fn resize_delta_snaps_and_clamps() {
        let next = resize_delta_to_span(WidgetSpan::new(2, 2), 210., 180., 200., 178., 6);
        assert_eq!(next, WidgetSpan::new(3, 3));
        let clamped = resize_delta_to_span(WidgetSpan::new(2, 2), -900., 900., 200., 178., 6);
        assert_eq!(clamped, WidgetSpan::new(1, 4));
    }
}
