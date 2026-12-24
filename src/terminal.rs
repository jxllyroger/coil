use crate::themes::ThemeSpec;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::{
    collections::VecDeque,
    env,
    io::{Read, Write},
    sync::{
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use vte::{Params, Parser, Perform};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Copy)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

#[derive(Clone, Copy)]
pub struct Cell {
    pub ch: char,
    pub fg: u32,
    pub bg: u32,
    pub attrs: u8,
}

fn color_256(idx: u16, ansi: &[u32; 16]) -> u32 {
    match idx {
        0..=15 => ansi[idx as usize],
        16..=231 => {
            let n = idx - 16;
            let r = if n / 36 == 0 { 0 } else { (n / 36) * 40 + 55 } as u32;
            let g = if (n % 36) / 6 == 0 { 0 } else { ((n % 36) / 6) * 40 + 55 } as u32;
            let b = if n % 6 == 0 { 0 } else { (n % 6) * 40 + 55 } as u32;
            (r << 16) | (g << 8) | b
        }
        232..=255 => {
            let v = ((idx - 232) * 10 + 8) as u32;
            (v << 16) | (v << 8) | v
        }
        _ => ansi[7],
    }
}

fn rgb_u32(r: u16, g: u16, b: u16) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

pub fn char_width(ch: char) -> usize {
    let u = ch as u32;
    if u < 0x1100 {
        return 1;
    }
    if matches!(
        u,
        0x1100..=0x115F
            | 0x231A..=0x231B
            | 0x2329..=0x232A
            | 0x23E9..=0x23FA
            | 0x25FD..=0x25FE
            | 0x2600..=0x27BF
            | 0x2934..=0x2935
            | 0x2B05..=0x2B07
            | 0x2B1B..=0x2B1C
            | 0x2B50
            | 0x2B55
            | 0x2E80..=0x303E
            | 0x3040..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F000..=0x1FAFF
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    ) {
        2
    } else {
        1
    }
}

pub struct TermState {
    pub cols: usize,
    pub rows: usize,
    pub grid: Vec<Vec<Cell>>,
    pub wrapped: Vec<bool>,
    pub saved_wrapped: Vec<bool>,
    pub alt_grid: Option<Vec<Vec<Cell>>>,
    pub saved_cursor: (usize, usize),
    pub scroll_top: usize,
    pub scroll_bottom: usize,
    pub scrollback: VecDeque<Vec<Cell>>,
    pub scrollback_wrapped: VecDeque<bool>,
    pub scrollback_cap: usize,
    pub scrollback_dropped: usize,
    pub scroll_offset: usize,
    pub cx: usize,
    pub cy: usize,
    pub fg: u32,
    pub bg: u32,
    pub inverse: bool,
    pub attrs: u8,
    pub bracketed_paste: bool,
    pub app_cursor: bool,
    pub last_char: char,
    pub cursor_visible: bool,
    pub title: Option<String>,
    pub bell_until: Option<Instant>,
    pub theme: ThemeSpec,
}

fn fit(grid: &mut Vec<Vec<Cell>>, cols: usize, rows: usize, blank: Cell) {
    for row in grid.iter_mut() {
        row.resize(cols, blank);
    }
    grid.resize(rows, vec![blank; cols]);
}

impl TermState {

    pub fn blank(&self) -> Cell {
        Cell { ch: ' ', fg: self.theme.fg, bg: self.theme.bg, attrs: 0 }
    }

    pub fn new(cols: usize, rows: usize, scrollback_cap: usize, theme: ThemeSpec) -> Self {
        let blank = Cell { ch: ' ', fg: theme.fg, bg: theme.bg, attrs: 0 };
        Self {
            cols,
            rows,
            grid: vec![vec![blank; cols]; rows],
            wrapped: vec![false; rows],
            saved_wrapped: Vec::new(),
            alt_grid: None,
            saved_cursor: (0, 0),
            scroll_top: 0,
            scroll_bottom: rows.saturating_sub(1),
            scrollback: VecDeque::new(),
            scrollback_wrapped: VecDeque::new(),
            scrollback_cap,
            scrollback_dropped: 0,
            scroll_offset: 0,
            cx: 0,
            cy: 0,
            fg: theme.fg,
            bg: theme.bg,
            inverse: false,
            attrs: 0,
            bracketed_paste: false,
            app_cursor: false,
            last_char: ' ',
            cursor_visible: true,
            title: None,
            bell_until: None,
            theme,
        }
    }

    pub fn visible_to_abs(&self, vis_row: usize) -> usize {
        let sb = if self.alt_grid.is_some() { 0 } else { self.scrollback.len() };
        (sb + vis_row).saturating_sub(self.scroll_offset)
    }

    pub fn abs_line(&self, abs_row: usize) -> Option<&Vec<Cell>> {
        if self.alt_grid.is_some() {
            self.grid.get(abs_row)
        } else if abs_row < self.scrollback.len() {
            self.scrollback.get(abs_row)
        } else {
            self.grid.get(abs_row - self.scrollback.len())
        }
    }

    pub fn visible_line(&self, r: usize) -> Option<&Vec<Cell>> {
        if self.alt_grid.is_some() || self.scroll_offset == 0 {
            self.grid.get(r)
        } else if r < self.scroll_offset {
            self.scrollback
                .len()
                .checked_sub(self.scroll_offset - r)
                .and_then(|idx| self.scrollback.get(idx))
        } else {
            self.grid.get(r - self.scroll_offset)
        }
    }

    pub fn url_at(&self, col: usize, row: usize) -> Option<(String, (usize, usize), (usize, usize))> {
        let ((_, r0), (_, r1)) = self.line_bounds(row)?;
        let abs_target = self.visible_to_abs(row);
        let (mut chars, mut coords) = (Vec::new(), Vec::new());
        let mut target_idx = None;
        for r in r0..=r1 {
            let line = self.abs_line(r)?;
            for (c, cell) in line.iter().enumerate() {
                if cell.ch == '\0' { continue; }
                if r == abs_target && c == col { target_idx = Some(chars.len()); }
                chars.push(cell.ch);
                coords.push((c, r));
            }
        }
        let idx = target_idx?;
        let is_url_ch = |ch: char| !ch.is_whitespace() && !"<>{}|\\^`\"'".contains(ch);
        if !is_url_ch(chars[idx]) { return None; }
        let (mut a, mut b) = (idx, idx);
        while a > 0 && is_url_ch(chars[a - 1]) { a -= 1; }
        while b + 1 < chars.len() && is_url_ch(chars[b + 1]) { b += 1; }
        while b > a && ".,;:!?)]".contains(chars[b]) { b -= 1; }
        let s: String = chars[a..=b].iter().collect();
        if s.starts_with("http://") || s.starts_with("https://") {
            Some((s, coords[a], coords[b]))
        } else {
            None
        }
    }

    pub fn word_bounds(&self, col: usize, row: usize) -> Option<((usize, usize), (usize, usize))> {
        let line = self.visible_line(row)?;
        if col >= line.len() {
            return None;
        }
        let is_word = |ch: char| ch.is_alphanumeric() || "_-./~:@".contains(ch);
        if !is_word(line[col].ch) {
            return Some(((col, row), (col, row)));
        }
        let mut c0 = col;
        while c0 > 0 && is_word(line[c0 - 1].ch) {
            c0 -= 1;
        }
        let mut c1 = col;
        while c1 + 1 < line.len() && is_word(line[c1 + 1].ch) {
            c1 += 1;
        }
        Some(((c0, row), (c1, row)))
    }

    pub fn abs_wrapped(&self, abs_row: usize) -> bool {
        if self.alt_grid.is_some() {
            self.wrapped.get(abs_row).copied().unwrap_or(false)
        } else if abs_row < self.scrollback_wrapped.len() {
            self.scrollback_wrapped.get(abs_row).copied().unwrap_or(false)
        } else {
            self.wrapped.get(abs_row - self.scrollback_wrapped.len()).copied().unwrap_or(false)
        }
    }

    pub fn line_bounds(&self, row: usize) -> Option<((usize, usize), (usize, usize))> {
        let line = self.visible_line(row)?;
        let (mut r0, mut r1) = (self.visible_to_abs(row), self.visible_to_abs(row));
        while r0 > 0 && self.abs_wrapped(r0 - 1) { r0 -= 1; }
        let max_r = if self.alt_grid.is_some() { self.rows } else { self.scrollback.len() + self.rows };
        while r1 + 1 < max_r && self.abs_wrapped(r1) { r1 += 1; }
        let end_col = self.abs_line(r1).map(|l| l.len().saturating_sub(1)).unwrap_or(line.len().saturating_sub(1));
        Some(((0, r0), (end_col, r1)))
    }

    pub fn extract_selection(&self, a: (usize, usize), b: (usize, usize)) -> String {
        let (start, end) = if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) };
        let max_row = if self.alt_grid.is_some() { self.rows } else { self.scrollback.len() + self.rows };
        let mut out = String::new();
        for r in start.1..=end.1.min(max_row.saturating_sub(1)) {
            let Some(line) = self.abs_line(r) else { continue };
            let c0 = if r == start.1 { start.0 } else { 0 };
            let c1 = if r == end.1 { end.0.min(line.len().saturating_sub(1)) } else { line.len().saturating_sub(1) };
            if c0 <= c1 && c0 < line.len() {
                let s: String = line[c0..=c1].iter().filter(|cell| cell.ch != '\0').map(|cell| cell.ch).collect();
                if self.abs_wrapped(r) && r < end.1 { out.push_str(&s); }
                else { out.push_str(s.trim_end()); if r < end.1 { out.push('\n'); } }
            }
        }
        out
    }

    fn push_scrollback(&mut self, line: Vec<Cell>, wrapped: bool) {
        if self.scrollback_cap == 0 {
            return;
        }
        if self.scrollback.len() >= self.scrollback_cap {
            self.scrollback.pop_front();
            self.scrollback_wrapped.pop_front();
            self.scrollback_dropped += 1;
        }
        self.scrollback.push_back(line);
        self.scrollback_wrapped.push_back(wrapped);
        // keep a scrolled-back view anchored while output arrives
        if self.scroll_offset > 0 {
            self.scroll_offset = (self.scroll_offset + 1).min(self.scrollback.len());
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let (cols, rows) = (cols.max(2), rows.max(2));
        if cols == self.cols && rows == self.rows {
            return;
        }
        let blank = self.blank();
        let in_alt = self.alt_grid.is_some();
        let (mut main, mut main_wrapped, mut main_cy) = match self.alt_grid.take() {
            Some(g) => (g, std::mem::take(&mut self.saved_wrapped), self.saved_cursor.1),
            None => (std::mem::take(&mut self.grid), std::mem::take(&mut self.wrapped), self.cy),
        };
        // when shrinking, move top lines to scrollback so the cursor line stays
        let excess = (main_cy + 1).saturating_sub(rows).min(main.len());
        let flags: Vec<bool> = main_wrapped.drain(..excess.min(main_wrapped.len())).collect();
        for (line, w) in main.drain(..excess).zip(flags) {
            self.push_scrollback(line, w);
        }
        main_cy -= excess;
        fit(&mut main, cols, rows, blank);
        main_wrapped.resize(rows, false);
        if in_alt {
            fit(&mut self.grid, cols, rows, blank);
            self.wrapped.resize(rows, false);
            self.alt_grid = Some(main);
            self.saved_wrapped = main_wrapped;
            self.saved_cursor.1 = main_cy;
            self.cy = self.cy.min(rows - 1);
        } else {
            self.grid = main;
            self.wrapped = main_wrapped;
            self.cy = main_cy.min(rows - 1);
        }
        self.cols = cols;
        self.rows = rows;
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
        self.cx = self.cx.min(cols - 1);
    }

    fn newline(&mut self) {
        let bot = self.scroll_bottom.min(self.rows - 1);
        let top_idx = self.scroll_top.min(bot);
        if self.cy == bot {
            let removed = self.grid.remove(top_idx);
            let rem_w = self.wrapped.remove(top_idx);
            if top_idx == 0 && self.alt_grid.is_none() {
                self.push_scrollback(removed, rem_w);
            }
            self.grid.insert(bot, vec![self.blank(); self.cols]);
            self.wrapped.insert(bot, false);
        } else if self.cy + 1 < self.rows {
            self.cy += 1;
        }
    }
}
impl Perform for TermState {
    fn print(&mut self, c: char) {
        self.last_char = c;
        let w = char_width(c);
        if self.cx + w > self.cols {
            if self.cx < self.cols { self.grid[self.cy][self.cx] = self.blank(); }
            self.wrapped[self.cy] = true;
            self.cx = 0;
            self.newline();
        }
        let (fg, bg) = if self.inverse { (self.bg, self.fg) } else { (self.fg, self.bg) };
        self.grid[self.cy][self.cx] = Cell { ch: c, fg, bg, attrs: self.attrs };
        if w == 2 && self.cx + 1 < self.cols {
            self.grid[self.cy][self.cx + 1] = Cell { ch: '\0', fg, bg, attrs: self.attrs };
        }
        self.cx += w;
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => self.bell_until = Some(Instant::now() + Duration::from_millis(120)),
            b'\n' => { self.wrapped[self.cy] = false; self.newline(); },
            b'\r' => self.cx = 0,
            0x08 => self.cx = self.cx.saturating_sub(1),
            b'\t' => self.cx = ((self.cx / 8 + 1) * 8).min(self.cols - 1),
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _: bool, byte: u8) {
        if intermediates.is_empty() {
            match byte {
                b'7' => self.saved_cursor = (self.cx, self.cy),
                b'8' => {
                    self.cx = self.saved_cursor.0.min(self.cols - 1);
                    self.cy = self.saved_cursor.1.min(self.rows - 1);
                }
                b'M' => {
                    let top = self.scroll_top.min(self.rows - 1);
                    let bot = self.scroll_bottom.min(self.rows - 1);
                    if self.cy == top {
                        self.grid.remove(bot);
                        self.grid.insert(top, vec![self.blank(); self.cols]);
                        self.wrapped.remove(bot);
                        self.wrapped.insert(top, false);
                    } else if self.cy > 0 {
                        self.cy -= 1;
                    }
                }
                _ => {}
            }
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _: bool) {
        if params.len() >= 2 && (params[0] == b"0" || params[0] == b"2") {
            if let Ok(t) = std::str::from_utf8(params[1]) {
                self.title = Some(t.to_string());
            }
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _: bool, action: char) {
        let p: Vec<u16> = params.iter().map(|s| s[0]).collect();
        let first = p.first().copied().unwrap_or(0);
        let blank = self.blank();

        if !intermediates.is_empty() && intermediates != [b'?'] {
            return;
        }
        if intermediates == [b'?'] {
            match first {
                1 => match action { 'h' => self.app_cursor = true, 'l' => self.app_cursor = false, _ => {} },
                25 => match action { 'h' => self.cursor_visible = true, 'l' => self.cursor_visible = false, _ => {} },
                2004 => match action { 'h' => self.bracketed_paste = true, 'l' => self.bracketed_paste = false, _ => {} },
                1049 | 47 | 1047 => match action {
                    'h' if self.alt_grid.is_none() => {
                        let old = std::mem::replace(&mut self.grid, vec![vec![blank; self.cols]; self.rows]);
                        self.alt_grid = Some(old);
                        self.saved_wrapped = std::mem::replace(&mut self.wrapped, vec![false; self.rows]);
                        self.saved_cursor = (self.cx, self.cy);
                        self.cx = 0; self.cy = 0; self.scroll_offset = 0;
                    }
                    'l' => if let Some(orig) = self.alt_grid.take() {
                        self.grid = orig;
                        self.wrapped = std::mem::take(&mut self.saved_wrapped);
                        self.cx = self.saved_cursor.0.min(self.cols - 1);
                        self.cy = self.saved_cursor.1.min(self.rows - 1);
                    },
                    _ => {}
                },
                _ => {}
            }
            return;
        }

        match action {
            'A' => self.cy = self.cy.saturating_sub(first.max(1) as usize),
            'B' => self.cy = (self.cy + first.max(1) as usize).min(self.rows - 1),
            'C' => self.cx = (self.cx + first.max(1) as usize).min(self.cols - 1),
            'D' => self.cx = self.cx.saturating_sub(first.max(1) as usize),
            'G' => self.cx = (first.max(1) as usize - 1).min(self.cols - 1),
            'H' | 'f' => {
                self.cy = (p.first().copied().unwrap_or(1).max(1) as usize - 1).min(self.rows - 1);
                self.cx = (p.get(1).copied().unwrap_or(1).max(1) as usize - 1).min(self.cols - 1);
            }
            'J' => match first {
                2 | 3 => {
                    if first == 3 { self.scrollback_dropped += self.scrollback.len(); self.scrollback.clear(); self.scrollback_wrapped.clear(); self.scroll_offset = 0; }
                    self.grid = vec![vec![blank; self.cols]; self.rows];
                    self.wrapped = vec![false; self.rows];
                    self.cx = 0; self.cy = 0;
                }
                0 => {
                    for c in self.cx..self.cols { self.grid[self.cy][c] = blank; }
                    self.wrapped[self.cy] = false;
                    for r in (self.cy + 1)..self.rows { self.grid[r] = vec![blank; self.cols]; self.wrapped[r] = false; }
                }
                _ => {}
            },
            'K' => match first {
                0 => { for c in self.cx..self.cols { self.grid[self.cy][c] = blank; } self.wrapped[self.cy] = false; }
                1 => for c in 0..=self.cx.min(self.cols - 1) { self.grid[self.cy][c] = blank; },
                2 => { self.grid[self.cy] = vec![blank; self.cols]; self.wrapped[self.cy] = false; }
                _ => {}
            },
            'd' => self.cy = (first.max(1) as usize - 1).min(self.rows - 1),
            'r' if intermediates.is_empty() => {
                let top = p.first().copied().unwrap_or(1).max(1) as usize - 1;
                let bot = p.get(1).copied().unwrap_or(self.rows as u16).max(1) as usize - 1;
                if top < bot && bot < self.rows { self.scroll_top = top; self.scroll_bottom = bot; }
                else { self.scroll_top = 0; self.scroll_bottom = self.rows - 1; }
                self.cx = 0; self.cy = 0;
            }
            '@' => {
                let cx = self.cx.min(self.cols - 1);
                let n = (first.max(1) as usize).min(self.cols - cx);
                let row = &mut self.grid[self.cy];
                row.drain((self.cols - n)..self.cols);
                for _ in 0..n { row.insert(cx, blank); }
            }
            'P' => {
                let cx = self.cx.min(self.cols - 1);
                let n = (first.max(1) as usize).min(self.cols - cx);
                let row = &mut self.grid[self.cy];
                row.drain(cx..(cx + n));
                row.resize(self.cols, blank);
            }
            'X' => for c in self.cx..(self.cx + (first.max(1) as usize).min(self.cols - self.cx)) { self.grid[self.cy][c] = blank; },
            'L' => {
                let bot = self.scroll_bottom.min(self.rows - 1);
                if self.cy <= bot {
                    let n = (first.max(1) as usize).min(bot - self.cy + 1);
                    for _ in 0..n {
                        self.grid.remove(bot);
                        self.grid.insert(self.cy, vec![blank; self.cols]);
                        self.wrapped.remove(bot);
                        self.wrapped.insert(self.cy, false);
                    }
                }
            }
            'M' => {
                let bot = self.scroll_bottom.min(self.rows - 1);
                if self.cy <= bot {
                    let n = (first.max(1) as usize).min(bot - self.cy + 1);
                    for _ in 0..n {
                        self.grid.remove(self.cy);
                        self.grid.insert(bot, vec![blank; self.cols]);
                        self.wrapped.remove(self.cy);
                        self.wrapped.insert(bot, false);
                    }
                }
            }
            'b' => {
                let n = (first.max(1) as usize).min(self.cols * self.rows);
                let ch = self.last_char;
                for _ in 0..n { self.print(ch); }
            }
            'S' => {
                let top_idx = self.scroll_top.min(self.rows - 1);
                let bot_idx = self.scroll_bottom.min(self.rows - 1);
                for _ in 0..(first.max(1) as usize).min(bot_idx - top_idx + 1) {
                    let removed = self.grid.remove(top_idx);
                    let rem_w = self.wrapped.remove(top_idx);
                    if top_idx == 0 && self.alt_grid.is_none() {
                        self.push_scrollback(removed, rem_w);
                    }
                    self.grid.insert(bot_idx, vec![blank; self.cols]);
                    self.wrapped.insert(bot_idx, false);
                }
            }
            'T' => {
                let top_idx = self.scroll_top.min(self.rows - 1);
                let bot_idx = self.scroll_bottom.min(self.rows - 1);
                for _ in 0..(first.max(1) as usize).min(bot_idx - top_idx + 1) {
                    self.grid.remove(bot_idx);
                    self.grid.insert(top_idx, vec![blank; self.cols]);
                    self.wrapped.remove(bot_idx);
                    self.wrapped.insert(top_idx, false);
                }
            }
            'm' => {
                if p.is_empty() { self.fg = self.theme.fg; self.bg = self.theme.bg; self.inverse = false; self.attrs = 0; return; }
                let mut i = 0;
                while i < p.len() {
                    match p[i] {
                        0 => { self.fg = self.theme.fg; self.bg = self.theme.bg; self.inverse = false; self.attrs = 0; }
                        1 => self.attrs |= 1,
                        2 => self.attrs |= 2,
                        4 => self.attrs |= 4,
                        7 => self.inverse = true,
                        9 => self.attrs |= 8,
                        22 => self.attrs &= !3,
                        24 => self.attrs &= !4,
                        27 => self.inverse = false,
                        29 => self.attrs &= !8,
                        30..=37 => self.fg = self.theme.palette[(p[i] - 30) as usize],
                        38 if p.get(i + 1) == Some(&5) && p.len() > i + 2 => { self.fg = color_256(p[i + 2], &self.theme.palette); i += 2; }
                        38 if p.get(i + 1) == Some(&2) && p.len() > i + 4 => { self.fg = rgb_u32(p[i + 2], p[i + 3], p[i + 4]); i += 4; }
                        39 => self.fg = self.theme.fg,
                        40..=47 => self.bg = self.theme.palette[(p[i] - 40) as usize],
                        48 if p.get(i + 1) == Some(&5) && p.len() > i + 2 => { self.bg = color_256(p[i + 2], &self.theme.palette); i += 2; }
                        48 if p.get(i + 1) == Some(&2) && p.len() > i + 4 => { self.bg = rgb_u32(p[i + 2], p[i + 3], p[i + 4]); i += 4; }
                        49 => self.bg = self.theme.bg,
                        90..=97 => self.fg = self.theme.palette[(p[i] - 90 + 8) as usize],
                        100..=107 => self.bg = self.theme.palette[(p[i] - 100 + 8) as usize],
                        _ => {}
                    }
                    i += 1;
                }
            }
            _ => {}
        }
    }
}

pub struct Pane {
    pub id: usize,
    pub state: Arc<Mutex<TermState>>,
    pub tx: SyncSender<Vec<u8>>,
    pub master: Box<dyn MasterPty + Send>,
    pub child: Box<dyn Child + Send + Sync>,
    pub rect: Rect,
    pub bootstrapped: bool,
    pub sel_start: Option<(usize, usize)>,
    pub sel_end: Option<(usize, usize)>,
}

impl Pane {
    pub fn spawn(
        id: usize,
        cols: usize,
        rows: usize,
        scrollback_cap: usize,
        theme: ThemeSpec,
        exec_cmd: Option<&str>,
        proxy: EventLoopProxy<(usize, bool)>,
    ) -> Self {
        let pty_sys = native_pty_system();
        let sz = PtySize { rows: rows as u16, cols: cols as u16, pixel_width: 0, pixel_height: 0 };
        let pair = pty_sys.openpty(sz).unwrap();

        let shell = env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());
        let mut cmd = if let Some(c) = exec_cmd {
            let mut b = CommandBuilder::new(&shell);
            b.arg("-lc");
            b.arg(c);
            b
        } else {
            CommandBuilder::new(&shell)
        };
        if let Ok(home) = env::var("HOME") {
            cmd.cwd(home);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        let child = pair.slave.spawn_command(cmd).unwrap();

        let state = Arc::new(Mutex::new(TermState::new(cols, rows, scrollback_cap, theme)));
        let st_bg = state.clone();
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(256);

        thread::spawn(move || {
            while let Ok(chunk) = rx.recv() {
                if writer.write_all(&chunk).is_err() || writer.flush().is_err() {
                    break;
                }
            }
        });

        thread::spawn(move || {
            let mut parser = Parser::new();
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                {
                    let mut st = st_bg.lock().unwrap();
                    for &b in &buf[..n] {
                        parser.advance(&mut *st, b);
                    }
                }
                let _ = proxy.send_event((id, false));
            }
            let _ = proxy.send_event((id, true));
        });

        Self {
            id,
            state,
            tx,
            master: pair.master,
            child,
            rect: Rect { x: 0, y: 0, w: 800, h: 500 },
            bootstrapped: false,
            sel_start: None,
            sel_end: None,
        }
    }

    pub fn write_bytes(&self, data: &[u8]) {
        if !data.is_empty() {
            let _ = self.tx.try_send(data.to_vec());
        }
    }

    pub fn send_command(&self, text: &str) {
        let mut payload = text.trim_end_matches('\n').as_bytes().to_vec();
        payload.push(b'\n');
        self.state.lock().unwrap().scroll_offset = 0;
        self.write_bytes(&payload);
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        // kill before the PTY writer drops, which sends newline + EOF
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub enum Node {
    Empty,
    Leaf(Pane),
    Split {
        vertical: bool,
        ratio: f32,
        a: Box<Node>,
        b: Box<Node>,
    },
}

impl Node {
    pub fn layout(&mut self, r: Rect, pad: usize, cw: usize, ch: usize) {
        match self {
            Node::Empty => {}
            Node::Leaf(p) => {
                p.rect = r;
                let cols = (r.w.saturating_sub(pad * 2) / cw).max(2);
                let rows = (r.h.saturating_sub(pad * 2) / ch).max(2);
                let mut st = p.state.lock().unwrap();
                if st.cols != cols || st.rows != rows {
                    st.resize(cols, rows);
                    let _ = p.master.resize(PtySize {
                        rows: rows as u16,
                        cols: cols as u16,
                        pixel_width: 0,
                        pixel_height: 0,
                    });
                }
            }
            Node::Split { vertical, ratio, a, b } => {
                let gap = 2;
                if *vertical {
                    let avail = r.w.saturating_sub(gap);
                    let w1 = ((avail as f32 * *ratio).round() as usize).clamp(20, avail.saturating_sub(20).max(20));
                    let w2 = avail.saturating_sub(w1);
                    a.layout(Rect { x: r.x, y: r.y, w: w1, h: r.h }, pad, cw, ch);
                    b.layout(Rect { x: r.x + w1 + gap, y: r.y, w: w2, h: r.h }, pad, cw, ch);
                } else {
                    let avail = r.h.saturating_sub(gap);
                    let h1 = ((avail as f32 * *ratio).round() as usize).clamp(20, avail.saturating_sub(20).max(20));
                    let h2 = avail.saturating_sub(h1);
                    a.layout(Rect { x: r.x, y: r.y, w: r.w, h: h1 }, pad, cw, ch);
                    b.layout(Rect { x: r.x, y: r.y + h1 + gap, w: r.w, h: h2 }, pad, cw, ch);
                }
            }
        }
    }

    pub fn find_mut(&mut self, id: usize) -> Option<&mut Pane> {
        match self {
            Node::Leaf(p) if p.id == id => Some(p),
            Node::Empty | Node::Leaf(_) => None,
            Node::Split { a, b, .. } => a.find_mut(id).or_else(|| b.find_mut(id)),
        }
    }

    pub fn collect_panes<'a>(&'a self, out: &mut Vec<&'a Pane>) {
        match self {
            Node::Empty => {}
            Node::Leaf(p) => out.push(p),
            Node::Split { a, b, .. } => {
                a.collect_panes(out);
                b.collect_panes(out);
            }
        }
    }

    pub fn collect_panes_mut<'a>(&'a mut self, out: &mut Vec<&'a mut Pane>) {
        match self {
            Node::Empty => {}
            Node::Leaf(p) => out.push(p),
            Node::Split { a, b, .. } => {
                a.collect_panes_mut(out);
                b.collect_panes_mut(out);
            }
        }
    }

    pub fn split_pane(
        &mut self,
        target: usize,
        vertical: bool,
        new_id: usize,
        scrollback_cap: usize,
        theme: ThemeSpec,
        proxy: &EventLoopProxy<(usize, bool)>,
    ) -> bool {
        if let Node::Leaf(p) = self {
            if p.id == target {
                let old = std::mem::replace(self, Node::Empty);
                let second = Node::Leaf(Pane::spawn(new_id, 80, 24, scrollback_cap, theme, None, proxy.clone()));
                *self = Node::Split { vertical, ratio: 0.5, a: Box::new(old), b: Box::new(second) };
                return true;
            }
            return false;
        }
        if let Node::Split { a, b, .. } = self {
            return a.split_pane(target, vertical, new_id, scrollback_cap, theme, proxy)
                || b.split_pane(target, vertical, new_id, scrollback_cap, theme, proxy);
        }
        false
    }

    pub fn first_id(&self) -> usize {
        match self {
            Node::Empty => 0,
            Node::Leaf(p) => p.id,
            Node::Split { a, .. } => a.first_id(),
        }
    }


}

pub fn close_pane(node: Node, target: usize) -> (Option<Node>, bool) {
    match node {
        Node::Leaf(p) if p.id == target => (None, true),
        Node::Empty => (None, false),
        Node::Leaf(p) => (Some(Node::Leaf(p)), false),
        Node::Split { vertical, ratio, a, b } => {
            let (na, done_a) = close_pane(*a, target);
            if done_a {
                return match na {
                    Some(left) => (Some(Node::Split { vertical, ratio, a: Box::new(left), b }), true),
                    None => (Some(*b), true),
                };
            }
            let (nb, done_b) = close_pane(*b, target);
            if done_b {
                return match nb {
                    Some(right) => (Some(Node::Split { vertical, ratio, a: na.map(Box::new).unwrap(), b: Box::new(right) }), true),
                    None => (na, true),
                };
            }
            match (na, nb) {
                (Some(la), Some(lb)) => (Some(Node::Split { vertical, ratio, a: Box::new(la), b: Box::new(lb) }), false),
                (Some(la), None) => (Some(la), false),
                (None, Some(lb)) => (Some(lb), false),
                (None, None) => (None, false),
            }
        }
    }
}
