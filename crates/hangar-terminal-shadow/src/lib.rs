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
    index::{Column, Line, Point},
    term::{Config, Term, TermMode, cell::{Cell, Flags}},
    vte::ansi::{Color, NamedColor, Processor},
};

/// Histórico padrão mantido acima do viewport, alinhado a `capture-pane -S -200`.
pub const DEFAULT_SCROLLBACK: usize = 200;

/// Limite de marcas combinantes por célula e em toda a grade retida (scrollback + viewport)
/// para impedir crescimento ilimitado de `zerowidth` em memória.
const MAX_ZEROWIDTH_PER_CELL: usize = 32;
const MAX_GRID_ZEROWIDTH: usize = 16_384;

const ATTR_BOLD: u8 = 1 << 0;
const ATTR_DIM: u8 = 1 << 1;
const ATTR_ITALIC: u8 = 1 << 2;
const ATTR_UNDERLINE: u8 = 1 << 3;
const ATTR_INVERSE: u8 = 1 << 4;
const ATTR_HIDDEN: u8 = 1 << 5;
const ATTR_STRIKEOUT: u8 = 1 << 6;

/// Modos e região de rolagem lidos do tmux no instante da semeadura.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeedModes {
    /// Modo de origem (`DECOM`, `?6h`).
    pub origin: bool,
    /// Região de rolagem (`DECSTBM`), linhas 0-based inclusivas `(upper, lower)`.
    pub scroll_region: Option<(usize, usize)>,
    /// Modo de inserção (`IRM`, `4h`).
    pub insert: bool,
    /// Quebra automática de linha (`DECAWM`, `?7h`, ligada por padrão).
    pub wrap: bool,
}

impl Default for SeedModes {
    fn default() -> Self {
        Self {
            origin: false,
            scroll_region: None,
            insert: false,
            wrap: true,
        }
    }
}

/// Resultado da aplicação de um delta de bytes na tela-sombra.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeedOutcome {
    /// Verdadeiro quando bytes não vazios foram processados.
    pub changed: bool,
    /// Verdadeiro quando o buffer principal precisa de nova semeadura (ex.: saída da tela alternativa
    /// após uma semeadura feita já dentro da tela alternativa).
    pub needs_resync: bool,
    /// Verdadeiro quando os caracteres combinantes da célula ou do viewport ultrapassaram o orçamento
    /// de memória e a sombra deve ser descartada em favor da captura direta.
    pub budget_exceeded: bool,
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
    /// Tela alternativa ativa enquanto o tmux ainda mantém linhas no scrollback da tela principal
    /// (a grade alternativa do Alacritty não guarda esse histórico).
    alt_screen_has_history: bool,
    /// Verdadeiro quando algum byte `>= 0x80` já entrou na grade desde a última semeadura.
    has_non_ascii: bool,
    /// Verdadeiro quando o delta anterior terminou dentro de um introdutor/parâmetro CSI incompleto.
    trailing_csi: bool,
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
            alt_screen_has_history: false,
            has_non_ascii: false,
            trailing_csi: false,
        }
    }

    /// Reinicializa a grade a partir de um snapshot `capture-pane -p -e -J`, geometria, cursor e modos.
    ///
    /// Devolve `false` quando o conteúdo semeado ultrapassa o orçamento de caracteres combinantes;
    /// nesse caso o chamador deve descartar a sombra e seguir com captura direta.
    #[allow(clippy::too_many_arguments)]
    pub fn seed(
        &mut self,
        cols: usize,
        rows: usize,
        cursor_x: usize,
        cursor_y: usize,
        alternate: bool,
        modes: SeedModes,
        history_styled: &str,
    ) -> bool {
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
        self.has_non_ascii = history_styled.bytes().any(|b| b >= 0x80);
        self.trailing_csi = false;

        if alternate {
            self.parser.advance(&mut self.term, b"\x1b[?1049h");
        }
        let body = history_styled.strip_suffix('\n').unwrap_or(history_styled);
        self.alt_screen_has_history = alternate && !body.is_empty() && body.split('\n').count() > rows;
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
        self.parser.advance(&mut self.term, b"\x1b[0m");
        if let Some((upper, lower)) = modes.scroll_region {
            let top = upper.min(rows - 1);
            let bottom = lower.min(rows - 1);
            if top < bottom && (top != 0 || bottom + 1 != rows) {
                let seq = format!("\x1b[{};{}r", top + 1, bottom + 1);
                self.parser.advance(&mut self.term, seq.as_bytes());
            }
        }
        if modes.origin {
            self.parser.advance(&mut self.term, b"\x1b[?6h");
        }
        if modes.insert {
            self.parser.advance(&mut self.term, b"\x1b[4h");
        }
        if !modes.wrap {
            self.parser.advance(&mut self.term, b"\x1b[?7l");
        }
        // Posiciona o cursor diretamente em coordenadas absolutas (como `#{cursor_x}`/`#{cursor_y}` do tmux)
        // para que `DECOM` não desloque a linha, e restaura a quebra pendente quando `cursor_x == cols`.
        let grid = self.term.grid_mut();
        grid.cursor.point = Point::new(
            Line(cursor_y.min(rows - 1) as i32),
            Column(cursor_x.min(cols - 1)),
        );
        grid.cursor.input_needs_wrap = modes.wrap && cursor_x >= cols;
        self.revision = self.revision.saturating_add(1);
        !exceeds_zerowidth_budget(&self.term)
    }

    /// Aplica bytes crus do PTY à grade VT100.
    pub fn feed(&mut self, bytes: &[u8]) -> FeedOutcome {
        if bytes.is_empty() {
            return FeedOutcome {
                changed: false,
                needs_resync: false,
                budget_exceeded: false,
            };
        }
        let was_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        let mut last_primary_history = if was_alt { 0 } else { self.term.grid().history_size() };
        if bytes.iter().any(|&b| b >= 0x80) {
            self.has_non_ascii = true;
        }
        let trailing_csi = self.trailing_csi;
        self.trailing_csi = ends_with_open_csi(bytes, trailing_csi);
        let mut dirty_zw = false;
        let mut start = 0;
        let mut i = 0;
        while i < bytes.len() {
            if is_alt_screen_csi(bytes, i) {
                if i > start {
                    let slice = &bytes[start..i];
                    if slice.iter().any(|&b| b >= 0x80) {
                        dirty_zw = true;
                    }
                    self.parser.advance(&mut self.term, slice);
                    if !self.term.mode().contains(TermMode::ALT_SCREEN) {
                        last_primary_history = self.term.grid().history_size();
                    }
                    if dirty_zw {
                        if exceeds_zerowidth_budget(&self.term) {
                            self.revision = self.revision.saturating_add(1);
                            return FeedOutcome {
                                changed: true,
                                needs_resync: false,
                                budget_exceeded: true,
                            };
                        }
                        dirty_zw = false;
                    }
                    start = i;
                }
            } else if self.has_non_ascii && is_csi_rep_end(bytes, i, trailing_csi) {
                self.parser.advance(&mut self.term, &bytes[start..=i]);
                if !self.term.mode().contains(TermMode::ALT_SCREEN) {
                    last_primary_history = self.term.grid().history_size();
                }
                if exceeds_zerowidth_budget(&self.term) {
                    self.revision = self.revision.saturating_add(1);
                    return FeedOutcome {
                        changed: true,
                        needs_resync: false,
                        budget_exceeded: true,
                    };
                }
                dirty_zw = false;
                start = i + 1;
            }
            i += 1;
        }
        if start < bytes.len() {
            let tail = &bytes[start..];
            if tail.iter().any(|&b| b >= 0x80) {
                dirty_zw = true;
            }
            self.parser.advance(&mut self.term, tail);
        }
        let now_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        let budget_exceeded = (dirty_zw || (self.has_non_ascii && was_alt && !now_alt))
            && exceeds_zerowidth_budget(&self.term);
        if !was_alt && now_alt {
            self.alt_screen_has_history = last_primary_history > 0;
        } else if was_alt && !now_alt {
            self.alt_screen_has_history = false;
        }
        let needs_resync = if self.seeded_in_alternate && was_alt && !now_alt {
            self.seeded_in_alternate = false;
            true
        } else {
            false
        };
        self.revision = self.revision.saturating_add(1);
        FeedOutcome {
            changed: true,
            needs_resync,
            budget_exceeded,
        }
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

    pub fn history_size(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Verdadeiro quando o pedido exige linhas de histórico na tela alternativa mas a grade
    /// alternativa do Alacritty não guarda o scrollback mantido pelo tmux.
    pub fn missing_alt_history(&self, requested_lines: u32) -> bool {
        requested_lines > 0
            && self.term.mode().contains(TermMode::ALT_SCREEN)
            && self.alt_screen_has_history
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct ActiveStyle {
    fg: Color,
    bg: Color,
    attrs: u8,
}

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

fn is_alt_screen_csi(bytes: &[u8], i: usize) -> bool {
    let p = if bytes[i] == 0x1b && i + 2 < bytes.len() && bytes[i + 1] == b'[' && bytes[i + 2] == b'?' {
        i + 3
    } else if bytes[i] == 0x9b && i + 1 < bytes.len() && bytes[i + 1] == b'?' {
        i + 2
    } else {
        return false;
    };
    let mut end = p;
    while end < bytes.len() && matches!(bytes[end], b'0'..=b'9' | b';' | b':') {
        end += 1;
    }
    if end == bytes.len() {
        return true;
    }
    if !matches!(bytes[end], b'h' | b'l') {
        return false;
    }
    bytes[p..end].split(|&b| b == b';').any(|param| {
        let primary = param.split(|&b| b == b':').next().unwrap_or(param);
        matches!(primary, b"47" | b"1047" | b"1049")
    })
}

fn is_csi_rep_end(bytes: &[u8], i: usize, trailing_csi: bool) -> bool {
    if bytes[i] != b'b' {
        return false;
    }
    let mut j = i;
    while j > 0 && matches!(bytes[j - 1], b'0'..=b'9' | b';' | b':') {
        j -= 1;
    }
    (j >= 2 && bytes[j - 2] == 0x1b && bytes[j - 1] == b'[')
        || (j >= 1 && bytes[j - 1] == 0x9b)
        || (j == 0 && trailing_csi)
}

fn ends_with_open_csi(bytes: &[u8], prev_trailing_csi: bool) -> bool {
    if bytes.is_empty() {
        return prev_trailing_csi;
    }
    if bytes.ends_with(&[0x1b]) {
        return true;
    }
    let mut j = bytes.len();
    while j > 0 && matches!(bytes[j - 1], b'0'..=b'9' | b';' | b':' | b'?') {
        j -= 1;
    }
    (j >= 2 && bytes[j - 2] == 0x1b && bytes[j - 1] == b'[')
        || (j >= 1 && bytes[j - 1] == 0x9b)
        || (j == 0 && prev_trailing_csi)
}

fn exceeds_zerowidth_budget(term: &Term<VoidListener>) -> bool {
    let grid = term.grid();
    let cols = grid.columns();
    let history = grid.history_size() as i32;
    let screen_lines = grid.screen_lines() as i32;
    let mut total = 0usize;
    for row_idx in -history..screen_lines {
        let row = &grid[Line(row_idx)];
        for col in 0..cols {
            if let Some(extra) = row[Column(col)].zerowidth() {
                if extra.len() > MAX_ZEROWIDTH_PER_CELL {
                    return true;
                }
                total = total.saturating_add(extra.len());
                if total > MAX_GRID_ZEROWIDTH {
                    return true;
                }
            }
        }
    }
    false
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
        assert!(shadow.seed(20, 4, 0, 2, false, SeedModes::default(), initial));
        assert_eq!(shadow.render(200, false, false), "olá dim\nital\n\n\n");
        assert_eq!(
            shadow.render(200, true, false),
            "\x1b[31molá\x1b[39m \x1b[2mdim\x1b[0m\n\x1b[3m\x1b[38;2;136;136;136mital\x1b[0m\n\n\n"
        );
        // Com `join: true`, cor sem atributo carrega para o início da linha seguinte (como `capture-pane -e -J`).
        let mut sgr_join = ShadowScreen::new(20, 3, 10);
        assert!(sgr_join.seed(20, 3, 0, 2, false, SeedModes::default(), "\x1b[31molá\x1b[0m\nwrap\n\n"));
        assert_eq!(sgr_join.render(200, true, false), "\x1b[31molá\x1b[39m\nwrap\n\n");
        assert_eq!(sgr_join.render(200, true, true), "\x1b[31molá\n\x1b[39mwrap\n\n");

        // Delta no cursor (linha 2, col 0) aparece imediatamente em memória.
        assert_eq!(
            shadow.feed(b"> oi"),
            FeedOutcome { changed: true, needs_resync: false, budget_exceeded: false }
        );
        assert_eq!(shadow.render(200, false, false), "olá dim\nital\n> oi\n\n");

        // Linha longa que quebra preserva a união no `join: true`.
        let mut wrapped = ShadowScreen::new(10, 4, 10);
        assert!(wrapped.seed(10, 4, 0, 3, false, SeedModes::default(), "0123456789abcdefgh\n\n"));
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
        assert!(shadow.seed(20, 4, 0, 0, false, SeedModes::default(), "ready\n\n\n\n"));
        shadow.feed(b"\x1b[6n");
        assert_eq!(shadow.render(200, false, false), "ready\n\n\n\n");
    }

    #[test]
    fn seed_preserves_multiline_dim_and_sgr_across_lines() {
        let mut shadow = ShadowScreen::new(30, 3, DEFAULT_SCROLLBACK);
        // `capture-pane -p -e -J` carrega SGR entre linhas consecutivas sem reemitir na segunda.
        assert!(shadow.seed(30, 3, 0, 2, false, SeedModes::default(), "\x1b[2msugestão linha 1\nsugestão linha 2\x1b[0m\n"));
        let styled = shadow.render(200, true, false);
        assert_eq!(styled, "\x1b[2msugestão linha 1\x1b[0m\n\x1b[2msugestão linha 2\x1b[0m\n\n");
    }

    #[test]
    fn leaving_alt_screen_after_alt_seed_flags_needs_resync() {
        let mut shadow = ShadowScreen::new(20, 3, DEFAULT_SCROLLBACK);
        assert!(shadow.seed(20, 3, 0, 0, true, SeedModes::default(), "fullscreen\n\n\n"));
        assert_eq!(
            shadow.feed(b"x"),
            FeedOutcome { changed: true, needs_resync: false, budget_exceeded: false }
        );
        assert_eq!(
            shadow.feed(b"\x1b[?1049l"),
            FeedOutcome { changed: true, needs_resync: true, budget_exceeded: false }
        );
        // Após marcar uma vez, o próximo delta não repete `needs_resync`.
        assert_eq!(
            shadow.feed(b"y"),
            FeedOutcome { changed: true, needs_resync: false, budget_exceeded: false }
        );
    }

    #[test]
    fn render_join_colors_resets_before_final_newline() {
        let mut shadow = ShadowScreen::new(20, 2, DEFAULT_SCROLLBACK);
        assert!(shadow.seed(20, 2, 0, 1, false, SeedModes::default(), "ok\n\x1b[31mfim\n"));
        assert_eq!(shadow.render(200, true, true), "ok\n\x1b[31mfim\x1b[39m\n");
    }

    #[test]
    fn seed_restores_scroll_region_and_origin_mode() {
        let mut shadow = ShadowScreen::new(10, 6, DEFAULT_SCROLLBACK);
        let modes = SeedModes {
            origin: true,
            scroll_region: Some((2, 4)),
            insert: false,
            wrap: true,
        };
        assert!(shadow.seed(10, 6, 0, 2, false, modes, "r0\nr1\nr2\nr3\nr4\nr5"));
        // Com DECOM + região 3..5 (0-based 2..4), CSI 1;1H escreve na linha 2 (terceira linha).
        shadow.feed(b"\x1b[1;1HXX");
        assert_eq!(shadow.render(0, false, false), "r0\nr1\nXX\nr3\nr4\nr5\n");
    }

    #[test]
    fn seed_preserves_pending_wrap_when_cursor_x_equals_cols() {
        let mut pending = ShadowScreen::new(4, 2, DEFAULT_SCROLLBACK);
        assert!(pending.seed(4, 2, 4, 0, false, SeedModes::default(), "ABCD\n"));
        pending.feed(b"E");
        assert_eq!(pending.render(0, false, false), "ABCD\nE\n");

        let mut last_col = ShadowScreen::new(4, 2, DEFAULT_SCROLLBACK);
        assert!(last_col.seed(4, 2, 3, 0, false, SeedModes::default(), "ABCD\n"));
        last_col.feed(b"E");
        assert_eq!(last_col.render(0, false, false), "ABCE\n\n");
    }

    #[test]
    fn excessive_combining_marks_flag_budget_exceeded() {
        let mut shadow = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        assert!(shadow.seed(10, 2, 0, 0, false, SeedModes::default(), "\n"));
        // Composição normal fica abaixo do teto.
        let normal = shadow.feed("e\u{0301}".as_bytes());
        assert!(!normal.budget_exceeded);
        assert_eq!(shadow.render(0, false, false), "e\u{0301}\n\n");
        // Enxurrada de marcas combinantes na mesma célula estoura o orçamento.
        let mut bomb = String::from("a");
        for _ in 0..(MAX_ZEROWIDTH_PER_CELL + 8) {
            bomb.push('\u{0301}');
        }
        let outcome = shadow.feed(bomb.as_bytes());
        assert!(outcome.budget_exceeded);

        // Excesso que já rolou para o scrollback no mesmo `feed()` também estoura o orçamento.
        let mut scrolled = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        assert!(scrolled.seed(10, 2, 0, 0, false, SeedModes::default(), "\n"));
        let mut rolled_bomb = bomb.clone();
        rolled_bomb.push_str("\r\nlinha1\r\nlinha2\r\nlinha3");
        assert!(scrolled.feed(rolled_bomb.as_bytes()).budget_exceeded);

        // Excesso já presente no scrollback durante `seed()` também falha o orçamento.
        let mut seeded = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        let seed_with_history = format!("{bomb}\nlinha1\nlinha2\nlinha3");
        assert!(!seeded.seed(10, 2, 0, 1, false, SeedModes::default(), &seed_with_history));

        // `CSI Ps b` (`REP`) em chunk puramente ASCII repetindo marca combinante também é detectado.
        let mut rep = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        assert!(rep.seed(10, 2, 0, 0, false, SeedModes::default(), "\n"));
        assert!(!rep.feed("a\u{0301}".as_bytes()).budget_exceeded);
        let rep_cmd = format!("\x1b[{}b", MAX_ZEROWIDTH_PER_CELL + 4);
        assert!(rep.feed(rep_cmd.as_bytes()).budget_exceeded);

        // Vários `CSI Ps b` (inclusive com subparâmetro `:`) interrompem no primeiro estouro.
        for seq in ["\x1b[100b", "\x1b[100:b"] {
            let mut multi_rep = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
            assert!(multi_rep.seed(10, 2, 0, 0, false, SeedModes::default(), "\n"));
            let mut storm = String::from("a\u{0301}");
            for _ in 0..1_000 {
                storm.push_str(seq);
            }
            storm.push_str("TAIL_NEVER_REACHED");
            assert!(multi_rep.feed(storm.as_bytes()).budget_exceeded, "seq={seq:?}");
            assert!(!multi_rep.render(0, false, false).contains("TAIL_NEVER_REACHED"), "seq={seq:?}");
        }

        // Excesso seguido de entrada na tela alternativa no mesmo delta e saída em delta ASCII separado.
        let mut alt_bomb = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        assert!(alt_bomb.seed(10, 2, 0, 0, false, SeedModes::default(), "\n"));
        let mut same_delta = bomb.clone();
        same_delta.push_str("\x1b[?1049hALT");
        assert!(alt_bomb.feed(same_delta.as_bytes()).budget_exceeded);
        // Após `feed()` interromper antes de `\x1b[?1049h`, um retorno em delta separado com excesso
        // na grade principal também é verificado (ex.: caso a entrada tenha ocorrido antes do estouro).
        let mut alt_return = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        assert!(alt_return.seed(10, 2, 0, 0, false, SeedModes::default(), "\n"));
        assert!(alt_return.feed(bomb.as_bytes()).budget_exceeded);
        alt_return.feed(b"\x1b[?1049hALT");
        assert!(alt_return.feed(b"\x1b[?1049l").budget_exceeded);
    }

    #[test]
    fn missing_alt_history_flags_only_alt_screen_with_scrollback_and_history_request() {
        // Semeadura em tela alternativa sem histórico não precisa de fallback.
        let mut clean_alt = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        assert!(clean_alt.seed(10, 2, 0, 0, true, SeedModes::default(), "alt1\nalt2"));
        assert!(!clean_alt.missing_alt_history(200));
        assert!(!clean_alt.missing_alt_history(0));

        // Semeadura em tela alternativa com histórico acima do viewport sinaliza fallback para `lines > 0`,
        // mas mantém a leitura somente do viewport (`lines == 0`) em memória.
        let mut seeded_alt = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        assert!(seeded_alt.seed(10, 2, 0, 0, true, SeedModes::default(), "h0\nh1\nalt1\nalt2"));
        assert!(seeded_alt.missing_alt_history(200));
        assert!(!seeded_alt.missing_alt_history(0));

        // Entrada na tela alternativa via delta após gerar scrollback também sinaliza fallback até sair.
        let mut delta_alt = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        assert!(delta_alt.seed(10, 2, 0, 1, false, SeedModes::default(), "h0\nh1\nv0\nv1"));
        assert!(delta_alt.history_size() >= 2);
        delta_alt.feed(b"\x1b[?1049hALT");
        assert!(delta_alt.missing_alt_history(200));
        assert!(!delta_alt.missing_alt_history(0));
        delta_alt.feed(b"\x1b[?1049l");
        assert!(!delta_alt.missing_alt_history(200));

        // Rolagem por quebra automática (sem `\n`) antes de `\x1b[?1049h` no mesmo delta.
        let mut wrap_alt = ShadowScreen::new(4, 2, DEFAULT_SCROLLBACK);
        assert!(wrap_alt.seed(4, 2, 0, 0, false, SeedModes::default(), "\n"));
        wrap_alt.feed(b"abcdefghijklmnopq\x1b[?1049hALT");
        assert!(wrap_alt.missing_alt_history(200));
        assert!(!wrap_alt.missing_alt_history(0));

        // Outro `CSI ?` (ex.: bracketed paste `\x1b[?2004l`) antes das linhas e `\x1b[?1049h` no mesmo delta.
        let mut csi_before_alt = ShadowScreen::new(10, 2, DEFAULT_SCROLLBACK);
        assert!(csi_before_alt.seed(10, 2, 0, 0, false, SeedModes::default(), "\n"));
        csi_before_alt.feed(b"\x1b[?2004ll1\r\nl2\r\nl3\r\nl4\x1b[?1049hALT");
        assert!(csi_before_alt.missing_alt_history(200));
    }
}
