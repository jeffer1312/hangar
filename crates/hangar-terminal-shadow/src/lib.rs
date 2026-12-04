//! Tela-sombra VT100 em memória para leitura sem `capture-pane` a cada rodada.
//!
//! Mantém apenas o viewport visível mais um orçamento fixo de scrollback, sem responder
//! a consultas ANSI do PTY (`VoidListener`), e serializa texto puro ou com atributos SGR
//! no formato de `tmux capture-pane -p [-e] [-J]`.
#![forbid(unsafe_code)]

use std::fmt::Write as _;

use alacritty_terminal::{
    event::VoidListener,
    grid::Dimensions,
    index::{Column, Line},
    term::{Config, Term, TermMode, cell::{Cell, Flags}},
    vte::ansi::{Color, NamedColor, Processor},
};

/// Histórico padrão mantido acima do viewport, alinhado a `capture-pane -S -200`.
pub const DEFAULT_SCROLLBACK: usize = 200;

struct GridSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// Decodifica o payload octal de `%output` / `%extended-output` do modo de controle do tmux.
///
/// O tmux escapa bytes `< 0x20`, `\` (`0x5c`) e `>= 0x7f` como `\NNN` (3 dígitos octais).
/// Sequências malformadas são preservadas literalmente sem entrar em pânico.
pub fn unescape_tmux_output(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'\\' && i + 3 < raw.len() {
            let (a, b, c) = (raw[i + 1], raw[i + 2], raw[i + 3]);
            if (b'0'..=b'3').contains(&a) && (b'0'..=b'7').contains(&b) && (b'0'..=b'7').contains(&c) {
                let value = ((a - b'0') << 6) | ((b - b'0') << 3) | (c - b'0');
                out.push(value);
                i += 4;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

/// Resultado da aplicação de um delta de bytes na tela-sombra.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeedOutcome {
    /// Verdadeiro quando bytes não vazios foram processados.
    pub changed: bool,
    /// Verdadeiro quando o buffer principal precisa de nova semeadura (ex.: saída da tela alternativa
    /// após uma semeadura feita já dentro da tela alternativa).
    pub needs_resync: bool,
}

/// Grade VT100 em RAM alimentada por seed inicial e deltas de bytes do PTY.
pub struct ShadowScreen {
    term: Term<VoidListener>,
    parser: Processor,
    cols: usize,
    rows: usize,
    scrollback: usize,
    revision: u64,
    /// Semeada dentro da tela alternativa: o buffer principal está vazio até sair e re-semear.
    seeded_in_alternate: bool,
}

impl ShadowScreen {
    pub fn new(cols: usize, rows: usize, scrollback: usize) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let size = GridSize { cols, rows };
        let config = Config {
            scrolling_history: scrollback,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, VoidListener),
            parser: Processor::new(),
            cols,
            rows,
            scrollback,
            revision: 0,
            seeded_in_alternate: false,
        }
    }

    /// Reinicializa a grade a partir de um snapshot `capture-pane -p -e -J` e da geometria atual do pane.
    pub fn seed(
        &mut self,
        cols: usize,
        rows: usize,
        cursor_x: usize,
        cursor_y: usize,
        alternate: bool,
        history_styled: &str,
    ) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let size = GridSize { cols, rows };
        let config = Config {
            scrolling_history: self.scrollback,
            ..Config::default()
        };
        self.term = Term::new(config, &size, VoidListener);
        self.parser = Processor::new();
        self.cols = cols;
        self.rows = rows;
        self.seeded_in_alternate = alternate;

        if alternate {
            self.parser.advance(&mut self.term, b"\x1b[?1049h");
        }
        let body = history_styled.strip_suffix('\n').unwrap_or(history_styled);
        if !body.is_empty() {
            let mut lines = body.split('\n').peekable();
            while let Some(line) = lines.next() {
                if !line.is_empty() {
                    self.parser.advance(&mut self.term, line.as_bytes());
                }
                if lines.peek().is_some() {
                    // Preserva SGR carregado entre linhas de `capture-pane -p -e -J` (ex.: DIM multi-linha),
                    // mas limpa `bg` temporariamente no `\r\n` para não vazar BCE numa rolagem.
                    let saved_bg = self.term.grid().cursor.template.bg;
                    if saved_bg != Color::Named(NamedColor::Background) {
                        self.term.grid_mut().cursor.template.bg = Color::Named(NamedColor::Background);
                    }
                    self.parser.advance(&mut self.term, b"\r\n");
                    if saved_bg != Color::Named(NamedColor::Background) {
                        self.term.grid_mut().cursor.template.bg = saved_bg;
                    }
                }
            }
        }
        let target_row = cursor_y.min(rows.saturating_sub(1)) + 1;
        let target_col = cursor_x.min(cols.saturating_sub(1)) + 1;
        let cursor_seq = format!("\x1b[0m\x1b[{target_row};{target_col}H");
        self.parser.advance(&mut self.term, cursor_seq.as_bytes());
        self.revision = self.revision.saturating_add(1);
    }

    /// Aplica bytes crus do PTY à grade VT100.
    pub fn feed(&mut self, bytes: &[u8]) -> FeedOutcome {
        if bytes.is_empty() {
            return FeedOutcome { changed: false, needs_resync: false };
        }
        let was_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        self.parser.advance(&mut self.term, bytes);
        let now_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        let needs_resync = if self.seeded_in_alternate && was_alt && !now_alt {
            self.seeded_in_alternate = false;
            true
        } else {
            false
        };
        self.revision = self.revision.saturating_add(1);
        FeedOutcome { changed: true, needs_resync }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(GridSize { cols, rows });
        self.revision = self.revision.saturating_add(1);
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// Exporta até `history_lines` linhas de histórico mais o viewport visível,
    /// com a mesma convenção de `tmux capture-pane -p [-e] [-J] -S -<history_lines>`.
    pub fn render(&self, history_lines: u32, colors: bool, join: bool) -> String {
        let grid = self.term.grid();
        let history = grid.history_size().min(history_lines as usize);
        let screen_lines = grid.screen_lines();
        let cols = grid.columns();
        let total_rows = history + screen_lines;
        let mut out = String::with_capacity(total_rows * (cols.min(120) + 1));
        let mut style = ActiveStyle::default();

        for offset in 0..total_rows {
            let line_idx = Line(offset as i32 - history as i32);
            let row = &grid[line_idx];
            let wrapped = cols > 0 && row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);

            let limit = if wrapped {
                cols
            } else {
                let mut end = cols;
                while end > 0 && is_empty_cell(&row[Column(end - 1)], colors) {
                    end -= 1;
                }
                end
            };

            for col in 0..limit {
                let cell = &row[Column(col)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER)
                    || cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                if colors {
                    let next = ActiveStyle::from_cell(cell);
                    emit_style_diff(&mut out, &mut style, next);
                }
                out.push(cell.c);
                if let Some(extra) = cell.zerowidth() {
                    for &ch in extra {
                        out.push(ch);
                    }
                }
            }

            if !(join && wrapped) {
                let last_row = offset + 1 == total_rows;
                if colors && !style.is_default() && (!join || last_row || style.attrs != 0) {
                    emit_style_diff(&mut out, &mut style, ActiveStyle::default());
                }
                out.push('\n');
            }
        }
        if colors && !style.is_default() {
            emit_style_diff(&mut out, &mut style, ActiveStyle::default());
        }
        out
    }
}

fn is_empty_cell(cell: &Cell, colors: bool) -> bool {
    if cell.c != ' ' || cell.zerowidth().is_some_and(|z| !z.is_empty()) {
        return false;
    }
    if cell.flags.contains(Flags::WIDE_CHAR_SPACER)
        || cell.flags.contains(Flags::LEADING_WIDE_CHAR_SPACER)
    {
        return false;
    }
    if !colors {
        return true;
    }
    ActiveStyle::from_cell(cell).is_default()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ActiveStyle {
    fg: Color,
    bg: Color,
    attrs: u8,
}

const ATTR_BOLD: u8 = 1 << 0;
const ATTR_DIM: u8 = 1 << 1;
const ATTR_ITALIC: u8 = 1 << 2;
const ATTR_UNDERLINE: u8 = 1 << 3;
const ATTR_INVERSE: u8 = 1 << 4;
const ATTR_HIDDEN: u8 = 1 << 5;
const ATTR_STRIKEOUT: u8 = 1 << 6;

impl Default for ActiveStyle {
    fn default() -> Self {
        Self {
            fg: Color::Named(NamedColor::Foreground),
            bg: Color::Named(NamedColor::Background),
            attrs: 0,
        }
    }
}

impl ActiveStyle {
    fn is_default(self) -> bool {
        self == Self::default()
    }

    fn from_cell(cell: &Cell) -> Self {
        let mut attrs = 0u8;
        if cell.flags.contains(Flags::BOLD) { attrs |= ATTR_BOLD; }
        if cell.flags.contains(Flags::DIM) { attrs |= ATTR_DIM; }
        if cell.flags.contains(Flags::ITALIC) { attrs |= ATTR_ITALIC; }
        if cell.flags.intersects(Flags::ALL_UNDERLINES) { attrs |= ATTR_UNDERLINE; }
        if cell.flags.contains(Flags::INVERSE) { attrs |= ATTR_INVERSE; }
        if cell.flags.contains(Flags::HIDDEN) { attrs |= ATTR_HIDDEN; }
        if cell.flags.contains(Flags::STRIKEOUT) { attrs |= ATTR_STRIKEOUT; }
        let (fg, extra_dim) = normalize_fg(cell.fg);
        if extra_dim {
            attrs |= ATTR_DIM;
        }
        Self {
            fg,
            bg: normalize_bg(cell.bg),
            attrs,
        }
    }
}

fn normalize_fg(color: Color) -> (Color, bool) {
    match color {
        Color::Named(NamedColor::DimBlack) => (Color::Named(NamedColor::Black), true),
        Color::Named(NamedColor::DimRed) => (Color::Named(NamedColor::Red), true),
        Color::Named(NamedColor::DimGreen) => (Color::Named(NamedColor::Green), true),
        Color::Named(NamedColor::DimYellow) => (Color::Named(NamedColor::Yellow), true),
        Color::Named(NamedColor::DimBlue) => (Color::Named(NamedColor::Blue), true),
        Color::Named(NamedColor::DimMagenta) => (Color::Named(NamedColor::Magenta), true),
        Color::Named(NamedColor::DimCyan) => (Color::Named(NamedColor::Cyan), true),
        Color::Named(NamedColor::DimWhite) => (Color::Named(NamedColor::White), true),
        Color::Named(NamedColor::DimForeground) => (Color::Named(NamedColor::Foreground), true),
        Color::Named(NamedColor::BrightForeground) => (Color::Named(NamedColor::Foreground), false),
        other => (other, false),
    }
}

fn normalize_bg(color: Color) -> Color {
    match color {
        Color::Named(NamedColor::DimBlack) => Color::Named(NamedColor::Black),
        Color::Named(NamedColor::DimRed) => Color::Named(NamedColor::Red),
        Color::Named(NamedColor::DimGreen) => Color::Named(NamedColor::Green),
        Color::Named(NamedColor::DimYellow) => Color::Named(NamedColor::Yellow),
        Color::Named(NamedColor::DimBlue) => Color::Named(NamedColor::Blue),
        Color::Named(NamedColor::DimMagenta) => Color::Named(NamedColor::Magenta),
        Color::Named(NamedColor::DimCyan) => Color::Named(NamedColor::Cyan),
        Color::Named(NamedColor::DimWhite) => Color::Named(NamedColor::White),
        other => other,
    }
}

fn emit_style_diff(out: &mut String, current: &mut ActiveStyle, target: ActiveStyle) {
    if *current == target {
        return;
    }
    // Se algum atributo desligou, reseta com `\x1b[0m` (igual ao `grid_string_cells_code` do tmux).
    let cleared_attrs = current.attrs & !target.attrs;
    if cleared_attrs != 0 {
        out.push_str("\x1b[0m");
        *current = ActiveStyle::default();
    }
    let added_attrs = target.attrs & !current.attrs;
    for (bit, code) in [
        (ATTR_BOLD, "1"),
        (ATTR_DIM, "2"),
        (ATTR_ITALIC, "3"),
        (ATTR_UNDERLINE, "4"),
        (ATTR_INVERSE, "7"),
        (ATTR_HIDDEN, "8"),
        (ATTR_STRIKEOUT, "9"),
    ] {
        if added_attrs & bit != 0 {
            let _ = write!(out, "\x1b[{code}m");
        }
    }
    if current.fg != target.fg {
        emit_fg(out, target.fg);
    }
    if current.bg != target.bg {
        emit_bg(out, target.bg);
    }
    *current = target;
}

fn emit_fg(out: &mut String, color: Color) {
    match color {
        Color::Named(NamedColor::Foreground) => out.push_str("\x1b[39m"),
        Color::Named(NamedColor::Black) => out.push_str("\x1b[30m"),
        Color::Named(NamedColor::Red) => out.push_str("\x1b[31m"),
        Color::Named(NamedColor::Green) => out.push_str("\x1b[32m"),
        Color::Named(NamedColor::Yellow) => out.push_str("\x1b[33m"),
        Color::Named(NamedColor::Blue) => out.push_str("\x1b[34m"),
        Color::Named(NamedColor::Magenta) => out.push_str("\x1b[35m"),
        Color::Named(NamedColor::Cyan) => out.push_str("\x1b[36m"),
        Color::Named(NamedColor::White) => out.push_str("\x1b[37m"),
        Color::Named(NamedColor::BrightBlack) => out.push_str("\x1b[90m"),
        Color::Named(NamedColor::BrightRed) => out.push_str("\x1b[91m"),
        Color::Named(NamedColor::BrightGreen) => out.push_str("\x1b[92m"),
        Color::Named(NamedColor::BrightYellow) => out.push_str("\x1b[93m"),
        Color::Named(NamedColor::BrightBlue) => out.push_str("\x1b[94m"),
        Color::Named(NamedColor::BrightMagenta) => out.push_str("\x1b[95m"),
        Color::Named(NamedColor::BrightCyan) => out.push_str("\x1b[96m"),
        Color::Named(NamedColor::BrightWhite) => out.push_str("\x1b[97m"),
        Color::Indexed(i) if i < 8 => { let _ = write!(out, "\x1b[{}m", 30 + i); }
        Color::Indexed(i) if i < 16 => { let _ = write!(out, "\x1b[{}m", 90 + (i - 8)); }
        Color::Indexed(i) => { let _ = write!(out, "\x1b[38;5;{i}m"); }
        Color::Spec(rgb) => { let _ = write!(out, "\x1b[38;2;{};{};{}m", rgb.r, rgb.g, rgb.b); }
        _ => out.push_str("\x1b[39m"),
    }
}

fn emit_bg(out: &mut String, color: Color) {
    match color {
        Color::Named(NamedColor::Background) => out.push_str("\x1b[49m"),
        Color::Named(NamedColor::Black) => out.push_str("\x1b[40m"),
        Color::Named(NamedColor::Red) => out.push_str("\x1b[41m"),
        Color::Named(NamedColor::Green) => out.push_str("\x1b[42m"),
        Color::Named(NamedColor::Yellow) => out.push_str("\x1b[43m"),
        Color::Named(NamedColor::Blue) => out.push_str("\x1b[44m"),
        Color::Named(NamedColor::Magenta) => out.push_str("\x1b[45m"),
        Color::Named(NamedColor::Cyan) => out.push_str("\x1b[46m"),
        Color::Named(NamedColor::White) => out.push_str("\x1b[47m"),
        Color::Named(NamedColor::BrightBlack) => out.push_str("\x1b[100m"),
        Color::Named(NamedColor::BrightRed) => out.push_str("\x1b[101m"),
        Color::Named(NamedColor::BrightGreen) => out.push_str("\x1b[102m"),
        Color::Named(NamedColor::BrightYellow) => out.push_str("\x1b[103m"),
        Color::Named(NamedColor::BrightBlue) => out.push_str("\x1b[104m"),
        Color::Named(NamedColor::BrightMagenta) => out.push_str("\x1b[105m"),
        Color::Named(NamedColor::BrightCyan) => out.push_str("\x1b[106m"),
        Color::Named(NamedColor::BrightWhite) => out.push_str("\x1b[107m"),
        Color::Indexed(i) if i < 8 => { let _ = write!(out, "\x1b[{}m", 40 + i); }
        Color::Indexed(i) if i < 16 => { let _ = write!(out, "\x1b[{}m", 100 + (i - 8)); }
        Color::Indexed(i) => { let _ = write!(out, "\x1b[48;5;{i}m"); }
        Color::Spec(rgb) => { let _ = write!(out, "\x1b[48;2;{};{};{}m", rgb.r, rgb.g, rgb.b); }
        _ => out.push_str("\x1b[49m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_tmux_output_decodes_octal_utf8_and_controls() {
        let raw = b"ol\\303\\241\\134\\033[31m\\015\\012tail\\99";
        let decoded = unescape_tmux_output(raw);
        assert_eq!(decoded, b"ol\xc3\xa1\\\x1b[31m\r\ntail\\99");
        assert_eq!(unescape_tmux_output(b"abc\\12"), b"abc\\12");
    }

    #[test]
    fn shadow_seed_and_feed_preserve_sgr_wrap_and_history_cap() {
        let mut shadow = ShadowScreen::new(20, 4, 10);
        let initial = "\x1b[31molá\x1b[39m \x1b[2mdim\x1b[0m\n\x1b[3m\x1b[38;2;136;136;136mital\x1b[0m\n\n\n";
        shadow.seed(20, 4, 0, 2, false, initial);
        assert_eq!(shadow.render(200, false, false), "olá dim\nital\n\n\n");
        assert_eq!(
            shadow.render(200, true, false),
            "\x1b[31molá\x1b[39m \x1b[2mdim\x1b[0m\n\x1b[3m\x1b[38;2;136;136;136mital\x1b[0m\n\n\n"
        );
        // Com `join: true`, cor sem atributo carrega para o início da linha seguinte (como `capture-pane -e -J`).
        let mut sgr_join = ShadowScreen::new(20, 3, 10);
        sgr_join.seed(20, 3, 0, 2, false, "\x1b[31molá\x1b[0m\nwrap\n\n");
        assert_eq!(sgr_join.render(200, true, false), "\x1b[31molá\x1b[39m\nwrap\n\n");
        assert_eq!(sgr_join.render(200, true, true), "\x1b[31molá\n\x1b[39mwrap\n\n");

        // Delta no cursor (linha 2, col 0) aparece imediatamente em memória.
        assert_eq!(shadow.feed(b"> oi"), FeedOutcome { changed: true, needs_resync: false });
        assert_eq!(shadow.render(200, false, false), "olá dim\nital\n> oi\n\n");

        // Linha longa que quebra preserva a união no `join: true`.
        let mut wrapped = ShadowScreen::new(10, 4, 10);
        wrapped.seed(10, 4, 0, 3, false, "0123456789abcdefgh\n\n");
        assert_eq!(wrapped.render(200, false, false), "0123456789\nabcdefgh\n\n\n");
        assert_eq!(wrapped.render(200, false, true), "0123456789abcdefgh\n\n\n");

        // Orçamento fixo de scrollback descarta linhas além do teto.
        let mut bounded = ShadowScreen::new(20, 3, 5);
        for i in 0..30 {
            bounded.feed(format!("linha-{i}\r\n").as_bytes());
        }
        let plain = bounded.render(200, false, false);
        assert!(plain.lines().count() <= 8, "scrollback 5 + 3 visíveis: {}", plain.lines().count());
        assert!(!plain.contains("linha-0"));
        assert!(plain.contains("linha-29"));
    }

    #[test]
    fn ansi_queries_never_panic_or_corrupt_the_grid() {
        let mut shadow = ShadowScreen::new(20, 4, DEFAULT_SCROLLBACK);
        shadow.seed(20, 4, 0, 0, false, "ready\n\n\n\n");
        shadow.feed(b"\x1b[6n");
        assert_eq!(shadow.render(200, false, false), "ready\n\n\n\n");
    }

    #[test]
    fn seed_preserves_multiline_dim_and_sgr_across_lines() {
        let mut shadow = ShadowScreen::new(30, 3, DEFAULT_SCROLLBACK);
        // `capture-pane -p -e -J` carrega SGR entre linhas consecutivas sem reemitir na segunda.
        shadow.seed(30, 3, 0, 2, false, "\x1b[2msugestão linha 1\nsugestão linha 2\x1b[0m\n");
        let styled = shadow.render(200, true, false);
        assert_eq!(styled, "\x1b[2msugestão linha 1\x1b[0m\n\x1b[2msugestão linha 2\x1b[0m\n\n");
    }

    #[test]
    fn leaving_alt_screen_after_alt_seed_flags_needs_resync() {
        let mut shadow = ShadowScreen::new(20, 3, DEFAULT_SCROLLBACK);
        shadow.seed(20, 3, 0, 0, true, "fullscreen\n\n\n");
        assert_eq!(shadow.feed(b"x"), FeedOutcome { changed: true, needs_resync: false });
        assert_eq!(shadow.feed(b"\x1b[?1049l"), FeedOutcome { changed: true, needs_resync: true });
        // Após marcar uma vez, o próximo delta não repete `needs_resync`.
        assert_eq!(shadow.feed(b"y"), FeedOutcome { changed: true, needs_resync: false });
    }

    #[test]
    fn render_join_colors_resets_before_final_newline() {
        let mut shadow = ShadowScreen::new(20, 2, DEFAULT_SCROLLBACK);
        shadow.seed(20, 2, 0, 1, false, "ok\n\x1b[31mfim\n");
        assert_eq!(shadow.render(200, true, true), "ok\n\x1b[31mfim\x1b[39m\n");
    }
}
