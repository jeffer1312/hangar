use alacritty_terminal::{
    event::VoidListener,
    grid::{Dimensions, Grid},
    index::{Column, Line},
    term::{Term, TermMode, cell::{Cell, Flags}},
    vte::ansi::{
        Attr, CharsetIndex, ClearMode, CursorShape, CursorStyle, Handler, Hyperlink,
        KeyboardModes, KeyboardModesApplyBehavior, LineClearMode, Mode, ModifyOtherKeys,
        PrivateMode, Rgb, ScpCharPath, ScpUpdateMode, StandardCharset, TabulationClearMode,
    },
};

use crate::{MAX_GRID_ZEROWIDTH, MAX_ZEROWIDTH_PER_CELL};

/// Wrapper de `vte::ansi::Handler` sobre `Term<VoidListener>` que impõe o orçamento de
/// caracteres combinantes em O(1) durante o próprio parsing (inclusive dentro de `CSI Ps b`/`REP`,
/// com qualquer parâmetro ou controle aceito pelo `vte`) e observa exatamente todas as transições
/// de tela alternativa disparadas pelo parser.
pub(crate) struct ShadowHandler<'a> {
    pub(crate) term: &'a mut Term<VoidListener>,
    pub(crate) seeded_in_alternate: &'a mut bool,
    pub(crate) alt_screen_has_history: &'a mut bool,
    pub(crate) zerowidth_hint: &'a mut usize,
    pub(crate) needs_resync: bool,
    pub(crate) budget_exceeded: bool,
    #[cfg(test)]
    pub(crate) input_calls: usize,
}

impl<'a> ShadowHandler<'a> {
    pub(crate) fn new(
        term: &'a mut Term<VoidListener>,
        seeded_in_alternate: &'a mut bool,
        alt_screen_has_history: &'a mut bool,
        zerowidth_hint: &'a mut usize,
    ) -> Self {
        Self {
            term,
            seeded_in_alternate,
            alt_screen_has_history,
            zerowidth_hint,
            needs_resync: false,
            budget_exceeded: false,
            #[cfg(test)]
            input_calls: 0,
        }
    }

    fn track_alt_transition(&mut self, f: impl FnOnce(&mut Term<VoidListener>)) {
        if self.budget_exceeded {
            return;
        }
        let was_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        let prev_history = self.term.grid().history_size();
        f(self.term);
        let now_alt = self.term.mode().contains(TermMode::ALT_SCREEN);
        if !was_alt && now_alt {
            *self.alt_screen_has_history = prev_history > 0;
        } else if was_alt && !now_alt {
            *self.alt_screen_has_history = false;
            if *self.seeded_in_alternate {
                *self.seeded_in_alternate = false;
                self.needs_resync = true;
            }
        }
    }
}

macro_rules! delegate {
    ($(fn $name:ident(&mut self $(, $arg:ident : $ty:ty)*);)*) => {
        $(
            fn $name(&mut self $(, $arg: $ty)*) {
                if !self.budget_exceeded {
                    self.term.$name($($arg),*);
                }
            }
        )*
    };
}

impl Handler for ShadowHandler<'_> {
    fn input(&mut self, c: char) {
        #[cfg(test)]
        {
            self.input_calls = self.input_calls.saturating_add(1);
        }
        if self.budget_exceeded {
            return;
        }
        if c.is_ascii() {
            self.term.input(c);
            return;
        }
        let cursor_before = {
            let grid = self.term.grid();
            (grid.cursor.point, grid.cursor.input_needs_wrap)
        };
        let (line, col) = zerowidth_target(self.term.grid());
        let before = self.term.grid()[line][col].zerowidth().map_or(0, |z| z.len());
        self.term.input(c);
        let cursor_after = {
            let grid = self.term.grid();
            (grid.cursor.point, grid.cursor.input_needs_wrap)
        };
        if cursor_after == cursor_before {
            let after = self.term.grid()[line][col].zerowidth().map_or(0, |z| z.len());
            if after > before {
                if after > MAX_ZEROWIDTH_PER_CELL {
                    self.budget_exceeded = true;
                    return;
                }
                *self.zerowidth_hint = self.zerowidth_hint.saturating_add(after - before);
                if *self.zerowidth_hint > MAX_GRID_ZEROWIDTH {
                    let actual = count_grid_zerowidth(self.term);
                    *self.zerowidth_hint = actual;
                    if actual > MAX_GRID_ZEROWIDTH {
                        self.budget_exceeded = true;
                    }
                }
            }
        }
    }

    fn set_private_mode(&mut self, mode: PrivateMode) {
        self.track_alt_transition(|term| term.set_private_mode(mode));
    }

    fn unset_private_mode(&mut self, mode: PrivateMode) {
        self.track_alt_transition(|term| term.unset_private_mode(mode));
    }

    fn reset_state(&mut self) {
        self.track_alt_transition(|term| term.reset_state());
        if !self.budget_exceeded {
            *self.zerowidth_hint = 0;
        }
    }

    delegate! {
        fn set_title(&mut self, title: Option<String>);
        fn set_cursor_style(&mut self, style: Option<CursorStyle>);
        fn set_cursor_shape(&mut self, shape: CursorShape);
        fn goto(&mut self, line: i32, col: usize);
        fn goto_line(&mut self, line: i32);
        fn goto_col(&mut self, col: usize);
        fn insert_blank(&mut self, count: usize);
        fn move_up(&mut self, count: usize);
        fn move_down(&mut self, count: usize);
        fn identify_terminal(&mut self, intermediate: Option<char>);
        fn device_status(&mut self, arg: usize);
        fn move_forward(&mut self, col: usize);
        fn move_backward(&mut self, col: usize);
        fn move_down_and_cr(&mut self, row: usize);
        fn move_up_and_cr(&mut self, row: usize);
        fn put_tab(&mut self, count: u16);
        fn backspace(&mut self);
        fn carriage_return(&mut self);
        fn linefeed(&mut self);
        fn bell(&mut self);
        fn substitute(&mut self);
        fn newline(&mut self);
        fn set_horizontal_tabstop(&mut self);
        fn scroll_up(&mut self, count: usize);
        fn scroll_down(&mut self, count: usize);
        fn insert_blank_lines(&mut self, count: usize);
        fn delete_lines(&mut self, count: usize);
        fn erase_chars(&mut self, count: usize);
        fn delete_chars(&mut self, count: usize);
        fn move_backward_tabs(&mut self, count: u16);
        fn move_forward_tabs(&mut self, count: u16);
        fn save_cursor_position(&mut self);
        fn restore_cursor_position(&mut self);
        fn clear_line(&mut self, mode: LineClearMode);
        fn clear_screen(&mut self, mode: ClearMode);
        fn clear_tabs(&mut self, mode: TabulationClearMode);
        fn set_tabs(&mut self, interval: u16);
        fn reverse_index(&mut self);
        fn terminal_attribute(&mut self, attr: Attr);
        fn set_mode(&mut self, mode: Mode);
        fn unset_mode(&mut self, mode: Mode);
        fn report_mode(&mut self, mode: Mode);
        fn report_private_mode(&mut self, mode: PrivateMode);
        fn set_scrolling_region(&mut self, top: usize, bottom: Option<usize>);
        fn set_keypad_application_mode(&mut self);
        fn unset_keypad_application_mode(&mut self);
        fn set_active_charset(&mut self, index: CharsetIndex);
        fn configure_charset(&mut self, index: CharsetIndex, charset: StandardCharset);
        fn set_color(&mut self, index: usize, color: Rgb);
        fn dynamic_color_sequence(&mut self, prefix: String, index: usize, terminator: &str);
        fn reset_color(&mut self, index: usize);
        fn clipboard_store(&mut self, clipboard: u8, base64: &[u8]);
        fn clipboard_load(&mut self, clipboard: u8, terminator: &str);
        fn decaln(&mut self);
        fn push_title(&mut self);
        fn pop_title(&mut self);
        fn text_area_size_pixels(&mut self);
        fn text_area_size_chars(&mut self);
        fn set_hyperlink(&mut self, hyperlink: Option<Hyperlink>);
        fn report_keyboard_mode(&mut self);
        fn push_keyboard_mode(&mut self, mode: KeyboardModes);
        fn pop_keyboard_modes(&mut self, to_pop: u16);
        fn set_keyboard_mode(&mut self, mode: KeyboardModes, behavior: KeyboardModesApplyBehavior);
        fn set_modify_other_keys(&mut self, mode: ModifyOtherKeys);
        fn report_modify_other_keys(&mut self);
        fn set_scp(&mut self, char_path: ScpCharPath, update_mode: ScpUpdateMode);
    }
}

pub(crate) fn count_grid_zerowidth(term: &Term<VoidListener>) -> usize {
    let grid = term.grid();
    let cols = grid.columns();
    let history = grid.history_size() as i32;
    let screen_lines = grid.screen_lines() as i32;
    let mut total = 0usize;
    for row_idx in -history..screen_lines {
        let row = &grid[Line(row_idx)];
        for col in 0..cols {
            if let Some(extra) = row[Column(col)].zerowidth() {
                total = total.saturating_add(extra.len());
            }
        }
    }
    total
}

fn zerowidth_target(grid: &Grid<Cell>) -> (Line, Column) {
    let line = grid.cursor.point.line;
    let mut column = grid.cursor.point.column;
    if !grid.cursor.input_needs_wrap {
        column.0 = column.0.saturating_sub(1);
    }
    if grid[line][column].flags.contains(Flags::WIDE_CHAR_SPACER) {
        column.0 = column.0.saturating_sub(1);
    }
    (line, column)
}
