mod db;
mod hotkey;
mod sshconfig;
mod terminal;
mod themes;
mod ui;
mod views;

use crate::db::{
    apply_bootstrap, db_dir, get_oneliners, get_recipes, get_setting, init_db, save_setting, toggle_pin,
};
use crate::sshconfig::parse_ssh_config;
use crate::terminal::{close_pane, Node, Pane, Rect};
use crate::themes::{get_theme, ThemeSpec};
use crate::ui::{blend, draw_text, fill_rect, hit, load_fonts, stroke_rect, GlyphCache};
use crate::views::{
    extract_vars, handle_overlay_click, handle_overlay_key, render_overlay, OverlayAction, Screen,
    VarPrompt, ViewState,
};
use arboard::{Clipboard, GetExtLinux, LinuxClipboardKind, SetExtLinux};
use fontdue::Font;
use softbuffer::{Context, Surface};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    io::{Read, Write},
    num::NonZeroU32,
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    rc::Rc,
    sync::{
        mpsc::{self, SyncSender},
        OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize},
    event::{ElementState, Modifiers, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

const VERSION: &str = include_str!("../VERSION");
const TOP_BAR_H: usize = 30;
const SIDEBAR_W: usize = 270;

fn sock_path() -> PathBuf {
    db_dir().join("coil.sock")
}

fn send_ipc(msg: &str) -> bool {
    let path = sock_path();
    if !path.exists() {
        return false;
    }
    if let Ok(mut stream) = UnixStream::connect(&path) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
        if stream.write_all(msg.as_bytes()).is_ok() {
            return true;
        }
    }
    let _ = fs::remove_file(&path);
    false
}

fn set_clip(selection: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    static CLIP_TX: OnceLock<SyncSender<(LinuxClipboardKind, String)>> = OnceLock::new();
    let tx = CLIP_TX.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<(LinuxClipboardKind, String)>(8);
        thread::spawn(move || {
            if let Ok(mut cb) = Clipboard::new() {
                while let Ok((kind, val)) = rx.recv() {
                    let _ = cb.set().clipboard(kind).text(val);
                }
            }
        });
        tx
    });
    let kind = if selection == "primary" {
        LinuxClipboardKind::Primary
    } else {
        LinuxClipboardKind::Clipboard
    };
    let _ = tx.try_send((kind, text.to_string()));
}

fn paste_to_pane(pane: &mut Pane, data: &[u8]) {
    let bracketed = pane.state.lock().unwrap().bracketed_paste;
    if bracketed {
        let mut buf = Vec::with_capacity(data.len() + 12);
        buf.extend_from_slice(b"\x1b[200~");
        buf.extend(data.iter().copied().filter(|&b| b != 0x1b));
        buf.extend_from_slice(b"\x1b[201~");
        pane.write_bytes(&buf);
    } else {
        pane.write_bytes(data);
    }
}

fn get_clip(selection: &str) -> Option<Vec<u8>> {
    let kind = if selection == "primary" {
        LinuxClipboardKind::Primary
    } else {
        LinuxClipboardKind::Clipboard
    };
    let mut cb = Clipboard::new().ok()?;
    cb.get().clipboard(kind).text().ok().map(|s| s.into_bytes())
}

fn parse_font_size(font_str: &str) -> f32 {
    font_str
        .split_whitespace()
        .last()
        .and_then(|s| s.parse::<f32>().ok())
        .map(|sz| (sz * 1.35).clamp(9.0, 42.0))
        .unwrap_or(15.0)
}

#[derive(Clone)]
struct SidebarRow {
    label: String,
    name: String,
    kind: &'static str, // "folder" | "oneliner" | "recipe"
}

struct Tab {
    root: Node,
    active_id: usize,
    title: String,
    custom_title: Option<String>,
    pinned: bool,
}

struct App {
    proxy: EventLoopProxy<(usize, bool)>,
    fonts: Vec<Font>,
    glyph_cache: GlyphCache,
    theme: ThemeSpec,
    font_size: f32,
    scrollback_cap: usize,
    cell_w: usize,
    cell_h: usize,
    tabs: Vec<Tab>,
    active_tab: usize,
    next_id: usize,
    sidebar_open: bool,
    sidebar_filter: String,
    sidebar_scroll: usize,
    sidebar_focus_filter: bool,
    expanded_folders: HashSet<String>,
    sidebar_rows: Vec<SidebarRow>,
    broadcast: bool,
    ssh_menu_open: bool,
    right_menu_open: bool,
    context_menu: Option<(usize, usize)>,
    context_url: Option<String>,
    renaming_tab: Option<usize>,
    renaming_selected: bool,
    dragging_tab: Option<usize>,
    last_tab_click: Option<(usize, std::time::Instant)>,
    dropdown_mode: bool,
    start_hidden: bool,
    visible: bool,
    mods: Modifiers,
    cursor_px: (usize, usize),
    selecting: bool,
    last_click: Option<(Instant, usize, usize, u8)>,
    views: ViewState,
    window: Option<Rc<Window>>,
    surface: Option<Surface<Rc<Window>, Rc<Window>>>,
}

impl App {
    fn rebuild_sidebar(&mut self) {
        let q = self.sidebar_filter.trim().to_lowercase();
        self.sidebar_rows.clear();
        let oneliners = get_oneliners();
        let recipes = get_recipes();

        let matches = |name: &str, cat: &str, desc: &str| {
            q.is_empty()
                || name.to_lowercase().contains(&q)
                || cat.to_lowercase().contains(&q)
                || desc.to_lowercase().contains(&q)
        };

        let mut pinned = Vec::new();
        for r in &recipes {
            if r.pinned != 0 && matches(&r.name, "Recipes", "") {
                pinned.push((r.name.clone(), "recipe"));
            }
        }
        for ol in &oneliners {
            let cat = if ol.category.trim().is_empty() { "Uncategorized" } else { ol.category.trim() };
            if ol.pinned != 0 && matches(&ol.name, cat, &ol.description) {
                pinned.push((ol.name.clone(), "oneliner"));
            }
        }
        if !pinned.is_empty() {
            let open = !q.is_empty() || self.expanded_folders.contains("★ Pinned");
            self.sidebar_rows.push(SidebarRow {
                label: format!("{} ★ Pinned ({})", if open { "▾" } else { "▸" }, pinned.len()),
                name: "★ Pinned".into(),
                kind: "folder",
            });
            if open {
                for (name, kind) in pinned {
                    let pfx = if kind == "recipe" { "  ▸ " } else { "  • " };
                    self.sidebar_rows.push(SidebarRow { label: format!("{pfx}{name}"), name, kind });
                }
            }
        }

        let recs: Vec<_> = recipes.iter().filter(|r| matches(&r.name, "Recipes", "")).collect();
        if !recs.is_empty() {
            let open = !q.is_empty() || self.expanded_folders.contains("Recipes");
            self.sidebar_rows.push(SidebarRow {
                label: format!("{} Recipes ({})", if open { "▾" } else { "▸" }, recs.len()),
                name: "Recipes".into(),
                kind: "folder",
            });
            if open {
                for r in recs {
                    self.sidebar_rows.push(SidebarRow {
                        label: format!("  ▸ {}", r.name),
                        name: r.name.clone(),
                        kind: "recipe",
                    });
                }
            }
        }

        let mut cats: Vec<String> = oneliners
            .iter()
            .map(|o| if o.category.trim().is_empty() { "Uncategorized".into() } else { o.category.trim().into() })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        cats.sort();
        for cat in cats {
            let items: Vec<_> = oneliners
                .iter()
                .filter(|o| {
                    let c = if o.category.trim().is_empty() { "Uncategorized" } else { o.category.trim() };
                    c == cat && matches(&o.name, &cat, &o.description)
                })
                .collect();
            if !items.is_empty() {
                let open = !q.is_empty() || self.expanded_folders.contains(&cat);
                self.sidebar_rows.push(SidebarRow {
                    label: format!("{} {} ({})", if open { "▾" } else { "▸" }, cat, items.len()),
                    name: cat.clone(),
                    kind: "folder",
                });
                if open {
                    for ol in items {
                        self.sidebar_rows.push(SidebarRow {
                            label: format!("  • {}", ol.name),
                            name: ol.name.clone(),
                            kind: "oneliner",
                        });
                    }
                }
            }
        }
    }

    fn reload_prefs(&mut self) {
        self.theme = get_theme(&get_setting("theme").unwrap_or_else(|| "Coil Dark".into()));
        self.font_size = parse_font_size(&get_setting("font").unwrap_or_else(|| "Monospace 11".into()));
        self.scrollback_cap = get_setting("scrollback_lines").and_then(|s| s.parse().ok()).unwrap_or(10_000);
        self.glyph_cache.clear();
        let (m, _) = self.fonts[0].rasterize('M', self.font_size);
        self.cell_w = m.advance_width.ceil() as usize;
        self.cell_h = (self.font_size * 1.25).ceil() as usize;
        for tab in &self.tabs {
            let mut panes = Vec::new();
            tab.root.collect_panes(&mut panes);
            for p in panes {
                let mut st = p.state.lock().unwrap();
                let (old_fg, old_bg) = (st.theme.fg, st.theme.bg);
                for row in &mut st.grid {
                    for c in row {
                        if c.fg == old_fg { c.fg = self.theme.fg; }
                        if c.bg == old_bg { c.bg = self.theme.bg; }
                    }
                }
                if st.fg == old_fg { st.fg = self.theme.fg; }
                if st.bg == old_bg { st.bg = self.theme.bg; }
                st.scrollback_cap = self.scrollback_cap;
                st.theme = self.theme;
            }
        }
        self.apply_dropdown_mode(false);
        self.relayout();
    }

    fn apply_dropdown_mode(&mut self, force: bool) {
        let enabled = force || get_setting("dropdown_mode").as_deref() == Some("true");
        self.dropdown_mode = enabled;
        let Some(win) = &self.window else { return };
        if enabled {
            let pct: f64 = get_setting("dropdown_height").and_then(|s| s.parse().ok()).unwrap_or(50.0f64).clamp(20.0, 95.0);
            win.set_decorations(false);
            win.set_window_level(winit::window::WindowLevel::AlwaysOnTop);
            if let Some(mon) = win.current_monitor().or_else(|| win.primary_monitor()) {
                let sz = mon.size();
                let pos = mon.position();
                let h = ((sz.height as f64) * (pct / 100.0)) as u32;
                let _ = win.request_inner_size(winit::dpi::PhysicalSize::new(sz.width, h));
                win.set_outer_position(pos);
            }
        } else {
            win.set_decorations(true);
            win.set_window_level(winit::window::WindowLevel::Normal);
        }
    }

    fn toggle_visor(&mut self) {
        self.visible = !self.visible;
        if let Some(win) = &self.window {
            win.set_visible(self.visible);
        }
        if self.visible {
            if self.dropdown_mode {
                self.apply_dropdown_mode(true);
            }
            if let Some(win) = &self.window {
                win.focus_window();
                win.request_redraw();
            }
        }
    }

    fn add_tab(&mut self, title: &str, cmd: Option<&str>) {
        let (w, h) = self.window.as_ref().map(|w| (w.inner_size().width as usize, w.inner_size().height as usize)).unwrap_or((1180, 720));
        let x0 = if self.sidebar_open { SIDEBAR_W } else { 0 };
        let cols = (w.saturating_sub(x0 + 16) / self.cell_w).max(2);
        let rows = (h.saturating_sub(TOP_BAR_H + 16) / self.cell_h).max(2);
        let id = self.next_id;
        self.next_id += 1;
        let pane = Pane::spawn(id, cols, rows, self.scrollback_cap, self.theme, cmd, self.proxy.clone());
        self.tabs.push(Tab { root: Node::Leaf(pane), active_id: id, title: title.into(), custom_title: None, pinned: false });
        self.active_tab = self.tabs.len() - 1;
        self.relayout();
    }

    fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() || self.tabs[idx].pinned { return; }
        self.tabs.remove(idx);
        if idx < self.active_tab { self.active_tab -= 1; }
        self.renaming_tab = None;
        self.dragging_tab = None;
        self.last_tab_click = None;
        if self.tabs.is_empty() {
            self.add_tab("local", None);
            return;
        }
        if self.active_tab >= self.tabs.len() { self.active_tab = self.tabs.len() - 1; }
        self.relayout();
    }

    fn split_active(&mut self, vertical: bool) {
        let nid = self.next_id;
        self.next_id += 1;
        let (sb, th, px) = (self.scrollback_cap, self.theme, self.proxy.clone());
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if tab.root.split_pane(tab.active_id, vertical, nid, sb, th, &px) {
                tab.active_id = nid;
            }
        }
        self.relayout();
        if let Some(w) = &self.window { w.request_redraw(); }
    }

    fn close_active_pane(&mut self) {
        let count = self.tabs.get(self.active_tab).map(|t| {
            let mut panes = Vec::new();
            t.root.collect_panes(&mut panes);
            panes.len()
        }).unwrap_or(0);
        if count <= 1 {
            self.close_tab(self.active_tab); // no-op for pinned tabs
            return;
        }
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let old = std::mem::replace(&mut tab.root, Node::Empty);
            if let (Some(root), _) = close_pane(old, tab.active_id) {
                tab.active_id = root.first_id();
                tab.root = root;
            }
        }
        self.relayout();
    }

    fn zoom(&mut self, delta: f32) {
        self.font_size = (self.font_size + delta).clamp(9.0, 42.0);
        self.glyph_cache.clear();
        let (m, _) = self.fonts[0].rasterize('M', self.font_size);
        self.cell_w = m.advance_width.ceil() as usize;
        self.cell_h = (self.font_size * 1.25).ceil() as usize;
        self.relayout();
        if let Some(w) = &self.window { w.request_redraw(); }
    }

    fn bar_y(&self, h: usize) -> usize { if self.dropdown_mode { h.saturating_sub(TOP_BAR_H) } else { 0 } }
    fn content_y(&self) -> usize { if self.dropdown_mode { 0 } else { TOP_BAR_H } }
    fn relayout(&mut self) {
        let Some(win) = &self.window else { return };
        let sz = win.inner_size();
        let x0 = if self.sidebar_open { SIDEBAR_W } else { 0 };
        let r = Rect { x: x0, y: self.content_y(), w: (sz.width as usize).saturating_sub(x0), h: (sz.height as usize).saturating_sub(TOP_BAR_H) };
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.root.layout(r, 8, self.cell_w, self.cell_h);
        }
    }

    fn execute_playbook(&mut self, name: &str) {
        let oneliners = get_oneliners();
        let recipes = get_recipes();
        let raw = if let Some(ol) = oneliners.iter().find(|o| o.name == name) {
            Some(ol.command.clone())
        } else if let Some(rec) = recipes.iter().find(|r| r.name == name) {
            let map: HashMap<String, String> = oneliners.into_iter().map(|o| (o.name, o.command)).collect();
            let mut steps = Vec::new();
            for s in &rec.oneliners {
                if let Some(c) = map.get(s) {
                    steps.push(format!("printf '\\n=== {} ===\\n'\n{c}", s.replace('\'', "'\\''")));
                }
            }
            if steps.is_empty() { None } else { Some(steps.join("\n")) }
        } else {
            None
        };
        let Some(cmd) = raw else { return };
        let vars = extract_vars(&cmd);
        if !vars.is_empty() {
            self.views.var_prompt = Some(VarPrompt { raw_cmd: cmd, values: vec![String::new(); vars.len()], vars, active_idx: 0 });
            return;
        }
        self.dispatch_command(&cmd);
    }

    fn dispatch_command(&mut self, raw_cmd: &str) {
        if self.tabs.is_empty() { self.add_tab("local", None); }
        let boot_cmd = apply_bootstrap(raw_cmd);
        let has_boot = boot_cmd != raw_cmd;
        if self.broadcast {
            for tab in &mut self.tabs {
                let mut panes = Vec::new();
                tab.root.collect_panes_mut(&mut panes);
                for p in panes {
                    if has_boot && !p.bootstrapped {
                        p.send_command(&boot_cmd);
                        p.bootstrapped = true;
                    } else {
                        p.send_command(raw_cmd);
                    }
                }
            }
        } else if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if let Some(p) = tab.root.find_mut(tab.active_id) {
                if has_boot && !p.bootstrapped {
                    p.send_command(&boot_cmd);
                    p.bootstrapped = true;
                } else {
                    p.send_command(raw_cmd);
                }
            }
        }
    }
}

impl App {
    fn render(&mut self) {
        let (Some(win), Some(surf)) = (&self.window, &mut self.surface) else { return };
        let sz = win.inner_size();
        let (w, h) = (sz.width as usize, sz.height as usize);
        if w == 0 || h == 0 { return; }
        let (Some(nw), Some(nh)) = (NonZeroU32::new(sz.width), NonZeroU32::new(sz.height)) else { return };
        let _ = surf.resize(nw, nh);
        let Ok(mut buf) = surf.buffer_mut() else { return };
        buf.fill(0x18181b);

        let by = if self.dropdown_mode { h.saturating_sub(TOP_BAR_H) } else { 0 };
        let cy = if self.dropdown_mode { 0 } else { TOP_BAR_H };
        let ch_avail = h.saturating_sub(TOP_BAR_H);

        fill_rect(&mut buf, w, h, 0, by, w, TOP_BAR_H, 0x18181b);
        fill_rect(&mut buf, w, h, 0, if self.dropdown_mode { by } else { by + TOP_BAR_H - 1 }, w, 1, 0x3f3f46);

        fill_rect(&mut buf, w, h, 4, by + 3, 28, 24, if self.sidebar_open { 0x2563eb } else { 0x27272a });
        draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, 12, by + 20, 30, 14.0, 0xffffff, "★");

        fill_rect(&mut buf, w, h, 36, by + 3, 56, 24, if self.ssh_menu_open { 0x2563eb } else { 0x27272a });
        draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, 43, by + 20, 90, 12.5, 0xffffff, if self.dropdown_mode { "SSH ▴" } else { "SSH ▾" });

        let menu_btn_x = w.saturating_sub(34);
        fill_rect(&mut buf, w, h, menu_btn_x, by + 3, 30, 24, if self.right_menu_open { 0x2563eb } else { 0x27272a });
        draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, menu_btn_x + 9, by + 20, w, 14.0, 0xffffff, "☰");

        let mut tx = 98usize;
        let max_tab_area = menu_btn_x.saturating_sub(34);
        let tab_w = if self.tabs.is_empty() { 120 } else { (max_tab_area.saturating_sub(tx) / self.tabs.len()).clamp(80, 180) };
        for (i, tab) in self.tabs.iter().enumerate() {
            if tx + 40 >= max_tab_area { break; }
            let x1 = (tx + tab_w).min(max_tab_area);
            let act = i == self.active_tab;
            fill_rect(&mut buf, w, h, tx, by + 3, x1 - tx, 26, if act { self.theme.bg } else { 0x1e2028 });
            stroke_rect(&mut buf, w, h, tx, by + 3, x1 - tx, 26, 0x3f3f46);
            if act { fill_rect(&mut buf, w, h, tx, if self.dropdown_mode { by + 27 } else { by + 3 }, x1 - tx, 2, 0x60a5fa); }
            if self.renaming_tab == Some(i) && self.renaming_selected && !tab.title.is_empty() {
                let sel_w = (tab.title.chars().count() * 8).min(x1.saturating_sub(tx + 24));
                fill_rect(&mut buf, w, h, tx + 7, by + 6, sel_w + 2, 18, 0x2563eb);
            }
            let mut has_bell = false;
            let mut tpanes = Vec::new();
            tab.root.collect_panes(&mut tpanes);
            let now = Instant::now();
            for tp in tpanes {
                if tp.state.lock().unwrap().bell_until.map(|t| now < t).unwrap_or(false) { has_bell = true; }
            }
            let base_title = tab.title.clone();
            let tab_lbl = if self.renaming_tab == Some(i) { format!("{}|", tab.title) } else if has_bell && !act { format!("! {}", base_title) } else { base_title };
            let right_pad = if tab.pinned { 8 } else { 20 };
            draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, tx + 8, by + 20, x1.saturating_sub(right_pad), 12.5, if act { 0xffffff } else { 0xa1a1aa }, &tab_lbl);
            if !tab.pinned {
                draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, x1.saturating_sub(15), by + 19, x1, 12.0, 0x9ca3af, "x");
            }
            tx = x1 + 3;
        }
        fill_rect(&mut buf, w, h, tx, by + 4, 24, 22, 0x27272a);
        draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, tx + 7, by + 20, tx + 22, 14.0, 0xffffff, "+");

        if self.sidebar_open {
            fill_rect(&mut buf, w, h, 0, cy, SIDEBAR_W, ch_avail, 0x18181b);
            fill_rect(&mut buf, w, h, SIDEBAR_W - 1, cy, 1, ch_avail, 0x3f3f46);
            let fy = cy + 8;
            fill_rect(&mut buf, w, h, 8, fy, SIDEBAR_W - 16, 26, 0x27272a);
            stroke_rect(&mut buf, w, h, 8, fy, SIDEBAR_W - 16, 26, if self.sidebar_focus_filter { 0x60a5fa } else { 0x3f3f46 });
            let flbl = if self.sidebar_filter.is_empty() && !self.sidebar_focus_filter {
                "Filter playbooks...".into()
            } else if self.sidebar_focus_filter {
                format!("{}|", self.sidebar_filter)
            } else {
                self.sidebar_filter.clone()
            };
            draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, 14, fy + 18, SIDEBAR_W - 14, 12.5, if self.sidebar_filter.is_empty() { 0x9ca3af } else { 0xffffff }, &flbl);

            let list_y = fy + 34;
            let bot_bar_y = cy + ch_avail.saturating_sub(36);
            let max_vis = bot_bar_y.saturating_sub(list_y) / 24;
            if self.sidebar_scroll > self.sidebar_rows.len().saturating_sub(max_vis) {
                self.sidebar_scroll = self.sidebar_rows.len().saturating_sub(max_vis);
            }
            for (i, row) in self.sidebar_rows.iter().skip(self.sidebar_scroll).enumerate() {
                let ry = list_y + i * 24;
                if ry + 22 > bot_bar_y { break; }
                if hit(self.cursor_px.0, self.cursor_px.1, 4, ry, SIDEBAR_W - 8, 22) {
                    fill_rect(&mut buf, w, h, 4, ry, SIDEBAR_W - 8, 22, 0x27272a);
                }
                let col = if row.kind == "folder" { 0x60a5fa } else { 0xe5e7eb };
                draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, 10, ry + 16, SIDEBAR_W - 10, 12.5, col, &row.label);
            }

            fill_rect(&mut buf, w, h, 8, bot_bar_y, 92, 26, if self.broadcast { 0xdc2626 } else { 0x27272a });
            draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, 14, bot_bar_y + 18, 98, 11.5, 0xffffff, if self.broadcast { "Bcast: ON" } else { "Bcast: OFF" });
            fill_rect(&mut buf, w, h, 104, bot_bar_y, 82, 26, 0x27272a);
            draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, 110, bot_bar_y + 18, 184, 11.5, 0xffffff, "One-Liners");
            fill_rect(&mut buf, w, h, 190, bot_bar_y, 72, 26, 0x27272a);
            draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, 198, bot_bar_y + 18, 260, 11.5, 0xffffff, "Recipes");
        }
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let mut panes = Vec::new();
            tab.root.collect_panes_mut(&mut panes);
            let multi = panes.len() > 1;
            for p in panes {
                let r = p.rect;
                let act = p.id == tab.active_id;
                fill_rect(&mut buf, w, h, r.x, r.y, r.w, r.h, self.theme.bg);
                let mut st = p.state.lock().unwrap();
                let ringing = st.bell_until.map(|t| Instant::now() < t).unwrap_or(false);
                if ringing {
                    stroke_rect(&mut buf, w, h, r.x, r.y, r.w, r.h, 0xfacc15);
                    stroke_rect(&mut buf, w, h, r.x + 1, r.y + 1, r.w.saturating_sub(2), r.h.saturating_sub(2), 0xfacc15);
                } else if multi {
                    stroke_rect(&mut buf, w, h, r.x, r.y, r.w, r.h, if act { 0x60a5fa } else { 0x3f3f46 });
                }
                let hover_url = if hit(self.cursor_px.0, self.cursor_px.1, r.x, r.y, r.w, r.h) {
                    let hc = (self.cursor_px.0.saturating_sub(r.x + 8) / self.cell_w).min(st.cols.saturating_sub(1));
                    let hr = (self.cursor_px.1.saturating_sub(r.y + 8) / self.cell_h).min(st.rows.saturating_sub(1));
                    st.url_at(hc, hr).map(|(_, a, b)| (a, b))
                } else { None };
                if st.scrollback_dropped > 0 {
                    let d = st.scrollback_dropped;
                    st.scrollback_dropped = 0;
                    if let (Some(a), Some(b)) = (p.sel_start, p.sel_end) {
                        p.sel_start = Some((a.0, a.1.saturating_sub(d)));
                        p.sel_end = Some((b.0, b.1.saturating_sub(d)));
                    }
                }
                for row in 0..st.rows {
                    let Some(line) = st.visible_line(row) else { continue };
                    let abs_r = st.visible_to_abs(row);
                    for col in 0..st.cols.min(line.len()) {
                        let cell = line[col];
                        let sel = if let (Some(a), Some(b)) = (p.sel_start, p.sel_end) {
                            if a != b {
                                let (s, e) = if (a.1, a.0) <= (b.1, b.0) { (a, b) } else { (b, a) };
                                (abs_r, col) >= (s.1, s.0) && (abs_r, col) <= (e.1, e.0)
                            } else { false }
                        } else { false };
                        let is_cur = act && st.cursor_visible && st.scroll_offset == 0 && row == st.cy && col == st.cx;
                        let bg = if sel { 0x52525b } else if is_cur { self.theme.cursor } else { cell.bg };
                        let mut base_fg = cell.fg;
                        if (cell.attrs & 1) != 0 {
                            if let Some(idx) = self.theme.palette[..8].iter().position(|&c| c == base_fg) {
                                base_fg = self.theme.palette[idx + 8];
                            }
                        }
                        if (cell.attrs & 2) != 0 {
                            base_fg = blend(bg, base_fg, 140);
                        }
                        let fg = if sel { 0xffffff } else if is_cur { self.theme.bg } else { base_fg };
                        let px0 = r.x + 8 + col * self.cell_w;
                        let py0 = r.y + 8 + row * self.cell_h;
                        if bg != self.theme.bg {
                            fill_rect(&mut buf, w, h, px0, py0, self.cell_w, self.cell_h, bg);
                        }
                        if cell.ch != ' ' && cell.ch != '\0' {
                            let mut utf = [0u8; 4];
                            let s = cell.ch.encode_utf8(&mut utf);
                            draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, px0, py0 + self.cell_h - 4, r.x + r.w, self.font_size, fg, &s);
                        }
                        let in_url = matches!(hover_url, Some((ua, ub)) if (abs_r, col) >= (ua.1, ua.0) && (abs_r, col) <= (ub.1, ub.0));
                        if (cell.attrs & 4) != 0 || in_url {
                            fill_rect(&mut buf, w, h, px0, py0 + self.cell_h.saturating_sub(2), self.cell_w, 1, fg);
                        }
                        if (cell.attrs & 8) != 0 {
                            fill_rect(&mut buf, w, h, px0, py0 + self.cell_h / 2, self.cell_w, 1, fg);
                        }
                    }
                }
                if st.alt_grid.is_none() && !st.scrollback.is_empty() && r.w > 12 && r.h > 16 {
                    let sb_len = st.scrollback.len();
                    let total = sb_len + st.rows;
                    let track_h = r.h.saturating_sub(8);
                    let thumb_h = ((st.rows * track_h) / total).max(18).min(track_h);
                    let pos_from_top = sb_len.saturating_sub(st.scroll_offset);
                    let thumb_y = r.y + 4 + ((pos_from_top * track_h.saturating_sub(thumb_h)) / sb_len.max(1));
                    let sb_x = r.x + r.w.saturating_sub(6);
                    fill_rect(&mut buf, w, h, sb_x, r.y + 4, 4, track_h, 0x27272a);
                    fill_rect(&mut buf, w, h, sb_x, thumb_y, 4, thumb_h, 0x60a5fa);
                }
            }
        }

        if self.ssh_menu_open {
            let hosts: Vec<_> = parse_ssh_config().into_iter().filter(|h| !h.host.contains('*') && !h.host.contains('?')).collect();
            let mw = 240usize;
            let mh = (hosts.len().max(1) * 26 + 8).min(ch_avail.saturating_sub(16));
            let my = if self.dropdown_mode { by.saturating_sub(mh) } else { TOP_BAR_H };
            fill_rect(&mut buf, w, h, 36, my, mw, mh, 0x18181b);
            stroke_rect(&mut buf, w, h, 36, my, mw, mh, 0x60a5fa);
            if hosts.is_empty() {
                draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, 44, my + 18, 36 + mw - 8, 12.5, 0x9ca3af, "No hosts in ~/.ssh/config");
            } else {
                for (i, host) in hosts.iter().enumerate() {
                    let ry = my + 4 + i * 26;
                    if ry + 24 > my + mh { break; }
                    if hit(self.cursor_px.0, self.cursor_px.1, 38, ry, mw - 4, 24) {
                        fill_rect(&mut buf, w, h, 38, ry, mw - 4, 24, 0x3f3f46);
                    }
                    draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, 46, ry + 17, 36 + mw - 8, 13.0, 0xffffff, &format!("▸ {}", host.host));
                }
            }
        }

        if self.right_menu_open {
            let mw = 160usize;
            let mx = w.saturating_sub(mw + 4);
            let my = if self.dropdown_mode { by.saturating_sub(84) } else { TOP_BAR_H };
            fill_rect(&mut buf, w, h, mx, my, mw, 84, 0x18181b);
            stroke_rect(&mut buf, w, h, mx, my, mw, 84, 0x60a5fa);
            for (idx, lbl) in ["SSH Config", "Settings", "About"].iter().enumerate() {
                let ry = my + 3 + idx * 26;
                if hit(self.cursor_px.0, self.cursor_px.1, mx + 2, ry, mw - 4, 24) {
                    fill_rect(&mut buf, w, h, mx + 2, ry, mw - 4, 24, 0x3f3f46);
                }
                draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, mx + 12, ry + 17, mx + mw - 8, 13.0, 0xffffff, lbl);
            }
        }

        if let Some((cx, cy)) = self.context_menu {
            let mw = 215usize;
            let mut items: Vec<&str> = Vec::new();
            if self.context_url.is_some() {
                items.push("Open Link");
                items.push("Copy Link");
            }
            items.extend_from_slice(&[
                "Copy (Ctrl+Shift+C)",
                "Paste (Ctrl+Shift+V)",
                "Split Right (Ctrl+Shift+E)",
                "Split Down (Ctrl+Shift+O)",
                "Close Split (Ctrl+Shift+W)",
            ]);
            let mh = items.len() * 26 + 6;
            let mx = cx.min(w.saturating_sub(mw + 2));
            let my = cy.min(h.saturating_sub(mh + 2));
            fill_rect(&mut buf, w, h, mx, my, mw, mh, 0x18181b);
            stroke_rect(&mut buf, w, h, mx, my, mw, mh, 0x60a5fa);
            for (i, lbl) in items.iter().enumerate() {
                let ry = my + 3 + i * 26;
                if hit(self.cursor_px.0, self.cursor_px.1, mx + 2, ry, mw - 4, 24) {
                    fill_rect(&mut buf, w, h, mx + 2, ry, mw - 4, 24, 0x3f3f46);
                }
                draw_text(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, mx + 10, ry + 17, mx + mw - 6, 12.5, 0xffffff, lbl);
            }
        }

        render_overlay(&mut buf, w, h, &self.fonts, &mut self.glyph_cache, &self.views);
        let _ = buf.present();
    }
}

impl ApplicationHandler<(usize, bool)> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let attrs = Window::default_attributes()
                .with_title(&format!("Coil v{}", VERSION.trim()))
                .with_inner_size(LogicalSize::new(1180.0, 720.0))
                .with_visible(!self.start_hidden);
            let win = Rc::new(event_loop.create_window(attrs).unwrap());
            let ctx = Context::new(win.clone()).unwrap();
            let surf = Surface::new(&ctx, win.clone()).unwrap();
            self.window = Some(win);
            self.surface = Some(surf);
            if self.dropdown_mode {
                self.apply_dropdown_mode(true);
            } else {
                self.add_tab("local", None);
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, (id, exited): (usize, bool)) {
        if id == usize::MAX - 10 {
            self.toggle_visor();
            return;
        }
        if id == usize::MAX - 11 {
            if let Ok(target) = fs::read_to_string(db_dir().join("ipc_run.tmp")) {
                let _ = fs::remove_file(db_dir().join("ipc_run.tmp"));
                self.execute_playbook(target.trim());
            }
            return;
        }
        if exited {
            let ti = self.tabs.iter().position(|t| {
                let mut ps = Vec::new();
                t.root.collect_panes(&mut ps);
                ps.iter().any(|p| p.id == id)
            });
            if let Some(ti) = ti {
                let old_root = std::mem::replace(&mut self.tabs[ti].root, Node::Empty);
                let (next_root, _) = close_pane(old_root, id);
                match next_root {
                    Some(nr) => {
                        if self.tabs[ti].active_id == id { self.tabs[ti].active_id = nr.first_id(); }
                        self.tabs[ti].root = nr;
                        self.relayout();
                    }
                    None => { if ti < self.tabs.len() { self.tabs[ti].pinned = false; } self.close_tab(ti); }
                }
            }
        } else if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if tab.custom_title.is_none() {
                if let Some(p) = tab.root.find_mut(tab.active_id) {
                    if let Some(t) = p.state.lock().unwrap().title.clone() {
                        tab.title = t.chars().take(24).collect();
                    }
                }
            }
        }
        if let Some(w) = &self.window { w.request_redraw(); }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                if self.dropdown_mode {
                    self.visible = false;
                    if let Some(w) = &self.window { w.set_visible(false); }
                } else {
                    event_loop.exit();
                }
            }
            WindowEvent::Focused(true) => {
                if self.dropdown_mode {
                    self.apply_dropdown_mode(true);
                }
            }
            WindowEvent::ModifiersChanged(m) => { self.mods = m; if let Some(w) = &self.window { w.request_redraw(); } }
            WindowEvent::Resized(sz) => {
                if self.tabs.is_empty() {
                    let target_w = self.window.as_ref()
                        .and_then(|w| w.current_monitor().or_else(|| w.primary_monitor()))
                        .map(|m| m.size().width)
                        .unwrap_or(sz.width);
                    if !self.dropdown_mode || sz.width >= target_w.saturating_sub(20) {
                        self.add_tab("local", None);
                    }
                } else {
                    self.relayout();
                }
                if let Some(w) = &self.window { w.request_redraw(); }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (px, py) = (position.x.max(0.0) as usize, position.y.max(0.0) as usize);
                self.cursor_px = (px, py);
                if let (Some(from), Some(win)) = (self.dragging_tab, &self.window) {
                    let w = win.inner_size().width as usize;
                    let max_tab_area = w.saturating_sub(68);
                    if !self.tabs.is_empty() && px >= 98 && px < max_tab_area {
                        let tab_w = (max_tab_area.saturating_sub(98) / self.tabs.len()).clamp(80, 180);
                        let to = ((px - 98) / (tab_w + 3)).min(self.tabs.len() - 1);
                        if from != to {
                            self.tabs.swap(from, to);
                            self.active_tab = to;
                            self.dragging_tab = Some(to);
                        }
                    }
                }
                if self.selecting {
                    let (cw, ch) = (self.cell_w, self.cell_h);
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        if let Some(p) = tab.root.find_mut(tab.active_id) {
                            let mut st = p.state.lock().unwrap();
                            if st.alt_grid.is_none() {
                                if py < p.rect.y + 8 {
                                    let step = ((p.rect.y + 8 - py) / ch).max(1);
                                    st.scroll_offset = (st.scroll_offset + step).min(st.scrollback.len());
                                } else if py >= p.rect.y + p.rect.h.saturating_sub(8) {
                                    let step = ((py - (p.rect.y + p.rect.h.saturating_sub(8))) / ch).max(1);
                                    st.scroll_offset = st.scroll_offset.saturating_sub(step);
                                }
                            }
                            let c = (px.saturating_sub(p.rect.x + 8) / cw).min(st.cols - 1);
                            let r = (py.saturating_sub(p.rect.y + 8) / ch).min(st.rows - 1);
                            p.sel_end = Some((c, st.visible_to_abs(r)));
                        }
                    }
                }
                if let Some(w) = &self.window { w.request_redraw(); }
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => {
                let (px, py) = self.cursor_px;
                let w = self.window.as_ref().map(|w| w.inner_size().width as usize).unwrap_or(1180);
                let h = self.window.as_ref().map(|w| w.inner_size().height as usize).unwrap_or(720);

                if let Some((cx, cy)) = self.context_menu.take() {
                    let ctx_url = self.context_url.take();
                    let extra = if ctx_url.is_some() { 2 } else { 0 };
                    let mw = 215usize;
                    let mh = (5 + extra) * 26 + 6;
                    let mx = cx.min(w.saturating_sub(mw + 2));
                    let my = cy.min(h.saturating_sub(mh + 2));
                    if hit(px, py, mx, my, mw, mh) {
                        let raw_idx = (py.saturating_sub(my + 3)) / 26;
                        if let Some(url) = ctx_url {
                            if raw_idx == 0 { let _ = std::process::Command::new("xdg-open").arg(&url).spawn(); if let Some(win) = &self.window { win.request_redraw(); } return; }
                            if raw_idx == 1 { set_clip("clipboard", &url); if let Some(win) = &self.window { win.request_redraw(); } return; }
                        }
                        let idx = raw_idx.saturating_sub(extra);
                        match idx {
                            0 => {
                                if let Some(tab) = self.tabs.get(self.active_tab) {
                                    let mut ps = Vec::new();
                                    tab.root.collect_panes(&mut ps);
                                    if let Some(p) = ps.into_iter().find(|p| p.id == tab.active_id) {
                                        if let (Some(a), Some(b)) = (p.sel_start, p.sel_end) {
                                            if a != b { set_clip("clipboard", &p.state.lock().unwrap().extract_selection(a, b)); }
                                        }
                                    }
                                }
                            }
                            1 => {
                                if let Some(data) = get_clip("clipboard") {
                                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                                        if let Some(p) = tab.root.find_mut(tab.active_id) { paste_to_pane(p, &data); }
                                    }
                                }
                            }
                            2 => self.split_active(true),
                            3 => self.split_active(false),
                            4 => self.close_active_pane(),
                            _ => {}
                        }
                    }
                    if let Some(win) = &self.window { win.request_redraw(); }
                    return;
                }

                if button == MouseButton::Middle {
                    if self.views.var_prompt.is_some() || self.views.screen != Screen::Terminal { return; }
                    if let Some(data) = get_clip("primary") {
                        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                            if let Some(p) = tab.root.find_mut(tab.active_id) { paste_to_pane(p, &data); }
                        }
                    }
                    return;
                }

                let by = self.bar_y(h);
                let cy = self.content_y();
                let ch_avail = h.saturating_sub(TOP_BAR_H);
                if self.right_menu_open {
                    self.right_menu_open = false;
                    let mx = w.saturating_sub(164);
                    let my = if self.dropdown_mode { by.saturating_sub(84) } else { TOP_BAR_H };
                    if hit(px, py, mx, my, 160, 28) {
                        self.views.screen = Screen::SshConfig;
                        self.views.selected_idx = 0;
                        self.views.form = None;
                    } else if hit(px, py, mx, my + 28, 160, 28) {
                        self.views.open_settings();
                    } else if hit(px, py, mx, my + 56, 160, 28) {
                        self.views.screen = Screen::About;
                        self.views.form = None;
                        self.views.status_msg = None;
                    }
                    if let Some(win) = &self.window { win.request_redraw(); }
                    return;
                }
                if self.ssh_menu_open {
                    self.ssh_menu_open = false;
                    let hosts: Vec<_> = parse_ssh_config().into_iter().filter(|h| !h.host.contains('*') && !h.host.contains('?')).collect();
                    let mh = (hosts.len().max(1) * 26 + 8).min(ch_avail.saturating_sub(16));
                    let my = if self.dropdown_mode { by.saturating_sub(mh) } else { TOP_BAR_H };
                    if px >= 36 && px < 276 && py >= my + 4 && py < my + mh {
                        let idx = (py - (my + 4)) / 26;
                        if let Some(host) = hosts.get(idx) {
                            self.views.screen = Screen::Terminal;
                            let alias = host.host.split_whitespace().next().unwrap_or("");
                            self.add_tab(alias, Some(&format!("ssh {alias}")));
                        }
                    }
                    if let Some(win) = &self.window { win.request_redraw(); }
                    return;
                }
                if py >= by && py < by + TOP_BAR_H {
                    self.sidebar_focus_filter = false;
self.renaming_tab = None;
self.renaming_selected = false;
                    if hit(px, py, 4, by + 3, 28, 24) {
                        self.sidebar_open = !self.sidebar_open;
                        save_setting("sidebar_visible", if self.sidebar_open { "true" } else { "false" });
                        self.relayout();
                    } else if hit(px, py, 36, by + 3, 56, 24) {
                        self.ssh_menu_open = true;
                    } else if hit(px, py, w.saturating_sub(34), by + 3, 30, 24) {
                        self.right_menu_open = true;
                    } else {
                        let menu_btn_x = w.saturating_sub(34);
                        let max_tab_area = menu_btn_x.saturating_sub(34);
                        let mut tx = 98usize;
                        let tab_w = if self.tabs.is_empty() { 120 } else { (max_tab_area.saturating_sub(tx) / self.tabs.len()).clamp(80, 180) };
                        let mut clicked_tab = false;
                        for i in 0..self.tabs.len() {
                            if tx + 40 >= max_tab_area { break; }
                            let x1 = (tx + tab_w).min(max_tab_area);
                            if px >= tx && px < x1 {
                                clicked_tab = true;
                                if button == MouseButton::Right {
                                    let now_pinned = !self.tabs[i].pinned;
                                    self.tabs[i].pinned = now_pinned;
                                    let tab = self.tabs.remove(i);
                                    let pos = if now_pinned {
                                        self.tabs.iter().position(|t| !t.pinned).unwrap_or(self.tabs.len())
                                    } else {
                                        self.tabs.iter().rposition(|t| t.pinned).map(|p| p + 1).unwrap_or(0)
                                    };
                                    self.tabs.insert(pos, tab);
                                    self.active_tab = pos;
                                    self.relayout();
                                } else if !self.tabs[i].pinned && px >= x1.saturating_sub(18) {
                                    self.renaming_tab = None;
                                    self.close_tab(i);
                                } else {
                                    let now = Instant::now();
                                    let is_dbl = matches!(self.last_tab_click, Some((prev_i, t)) if prev_i == i && now.duration_since(t).as_millis() < 400);
                                    self.last_tab_click = Some((i, now));
                                    self.active_tab = i;
                                    if !is_dbl && button == MouseButton::Left { self.dragging_tab = Some(i); }
                                    self.views.screen = Screen::Terminal;
                                    if is_dbl && self.renaming_tab != Some(i) {
                                        self.renaming_tab = Some(i);
                                        self.renaming_selected = true;
                                    } else {
                                        self.renaming_tab = None;
                                        self.renaming_selected = false;
                                    }
                                    self.relayout();
                                }
                                break;
                            }
                            tx = x1 + 3;
                        }
                        if !clicked_tab && hit(px, py, tx, by + 4, 24, 22) {
                            self.views.screen = Screen::Terminal;
                            self.add_tab("local", None);
                        }
                    }
                    if let Some(win) = &self.window { win.request_redraw(); }
                    return;
                }
                // Overlay screens (OneLiners, Recipes, SshConfig, Settings)
                match handle_overlay_click(&mut self.views, px, py) {
                    OverlayAction::Redraw => { if let Some(win) = &self.window { win.request_redraw(); } return; }
                    OverlayAction::ApplySettings => { self.reload_prefs(); if let Some(win) = &self.window { win.request_redraw(); } return; }
                    _ => {}
                }
                if self.views.var_prompt.is_some() || self.views.screen != Screen::Terminal { return; }

                // Left Playbook Sidebar clicks
                if self.sidebar_open && px < SIDEBAR_W {
                    let fy = cy + 8;
                    let bot_bar_y = cy + ch_avail.saturating_sub(36);
                    self.sidebar_focus_filter = hit(px, py, 8, fy, SIDEBAR_W - 16, 26);
                    if hit(px, py, 8, bot_bar_y, 92, 26) {
                        self.broadcast = !self.broadcast;
                    } else if hit(px, py, 104, bot_bar_y, 82, 26) {
                        self.views.screen = Screen::OneLiners;
                        self.views.selected_idx = 0;
                        self.views.form = None;
                    } else if hit(px, py, 190, bot_bar_y, 72, 26) {
                        self.views.screen = Screen::Recipes;
                        self.views.selected_idx = 0;
                        self.views.form = None;
                    } else if py >= fy + 34 && py < bot_bar_y && fy + 34 + ((py - (fy + 34)) / 24) * 24 + 22 <= bot_bar_y {
                        let idx = self.sidebar_scroll + (py - (fy + 34)) / 24;
                        if let Some(row) = self.sidebar_rows.get(idx).cloned() {
                            if button == MouseButton::Right && row.kind != "folder" {
                                toggle_pin(&row.name, row.kind);
                                self.rebuild_sidebar();
                            } else if row.kind == "folder" {
                                if !self.expanded_folders.remove(&row.name) {
self.expanded_folders.insert(row.name);
}
self.rebuild_sidebar();
} else {
self.views.screen = Screen::Terminal;
self.execute_playbook(&row.name);
}
}
}
if let Some(win) = &self.window { win.request_redraw(); }
return;
}
self.sidebar_focus_filter = false;
let (cw, ch) = (self.cell_w, self.cell_h);
if let Some(tab) = self.tabs.get_mut(self.active_tab) {
let mut panes = Vec::new();
tab.root.collect_panes(&mut panes);
if let Some(hit_id) = panes.iter().find(|p| hit(px, py, p.rect.x, p.rect.y, p.rect.w, p.rect.h)).map(|p| p.id) {
tab.active_id = hit_id;
                        if self.mods.state().control_key() {
                            if let Some(url) = tab.root.find_mut(hit_id).and_then(|pane| {
                                let st = pane.state.lock().unwrap();
                                st.url_at(
                                    (px.saturating_sub(pane.rect.x + 8) / cw).min(st.cols - 1),
                                    (py.saturating_sub(pane.rect.y + 8) / ch).min(st.rows - 1),
                                ).map(|(u, _, _)| u)
                            }) {
                                if button == MouseButton::Left {
                                    let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
                                } else if button == MouseButton::Right {
                                    set_clip("clipboard", &url);
                                }
                                if let Some(win) = &self.window { win.request_redraw(); }
                                return;
                            }
                        }
                        if button == MouseButton::Right {
                            self.context_menu = Some((px, py));
                            self.context_url = tab.root.find_mut(hit_id).and_then(|pane| {
                                let st = pane.state.lock().unwrap();
                                st.url_at(
                                    (px.saturating_sub(pane.rect.x + 8) / cw).min(st.cols - 1),
                                    (py.saturating_sub(pane.rect.y + 8) / ch).min(st.rows - 1),
                                ).map(|(u, _, _)| u)
                            });
                            if let Some(win) = &self.window { win.request_redraw(); }
                            return;
                        }
if let Some(p) = tab.root.find_mut(hit_id) {
let st = p.state.lock().unwrap();
let c = (px.saturating_sub(p.rect.x + 8) / cw).min(st.cols - 1);
let r = (py.saturating_sub(p.rect.y + 8) / ch).min(st.rows - 1);
let now = Instant::now();
let cnt = match self.last_click {
Some((t, lc, lr, n)) if now.duration_since(t).as_millis() < 400 && lc == c && lr == r => (n % 3) + 1,
_ => 1,
};
self.last_click = Some((now, c, r, cnt));
if cnt == 2 {
if let Some((a, b)) = st.word_bounds(c, r) {
let a = (a.0, st.visible_to_abs(a.1));
let b = (b.0, st.visible_to_abs(b.1));
p.sel_start = Some(a);
p.sel_end = Some(b);
set_clip("primary", &st.extract_selection(a, b));
}
} else if cnt == 3 {
if let Some((a, b)) = st.line_bounds(r) {
p.sel_start = Some(a);
p.sel_end = Some(b);
set_clip("primary", &st.extract_selection(a, b));
}
} else {
self.selecting = true;
let pos = (c, st.visible_to_abs(r));
p.sel_start = Some(pos);
p.sel_end = Some(pos);
}
}
}
}
if let Some(win) = &self.window { win.request_redraw(); }
}
WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => {
self.dragging_tab = None;
self.selecting = false;
if let Some(tab) = self.tabs.get_mut(self.active_tab) {
if let Some(p) = tab.root.find_mut(tab.active_id) {
if let (Some(a), Some(b)) = (p.sel_start, p.sel_end) {
if a != b {
let txt = p.state.lock().unwrap().extract_selection(a, b);
set_clip("primary", &txt);
}
}
}
}
}
WindowEvent::MouseWheel { delta, .. } => {
                if self.context_menu.is_some() || self.ssh_menu_open || self.right_menu_open {
                    self.context_menu = None;
                    self.ssh_menu_open = false;
                    self.right_menu_open = false;
                    if let Some(win) = &self.window { win.request_redraw(); }
                    return;
                }
let lines = match delta {
MouseScrollDelta::LineDelta(_, y) => y as isize * 3,
MouseScrollDelta::PixelDelta(p) => (p.y / 12.0) as isize,
};
if self.sidebar_open && self.cursor_px.0 < SIDEBAR_W {
    let step = lines.unsigned_abs().max(1);
    if lines > 0 {
        self.sidebar_scroll = self.sidebar_scroll.saturating_sub(step);
    } else if lines < 0 {
        self.sidebar_scroll = self.sidebar_scroll.saturating_add(step);
    }
    if let Some(win) = &self.window { win.request_redraw(); }
    return;
}
if let Some(tab) = self.tabs.get_mut(self.active_tab) {
if let Some(p) = tab.root.find_mut(tab.active_id) {
let mut st = p.state.lock().unwrap();
if st.alt_grid.is_none() {
let max_sb = st.scrollback.len() as isize;
st.scroll_offset = (st.scroll_offset as isize + lines).clamp(0, max_sb) as usize;
}
}
}
if let Some(win) = &self.window { win.request_redraw(); }
}
WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if event.logical_key == Key::Named(NamedKey::Escape)
                    && (self.context_menu.is_some() || self.ssh_menu_open || self.right_menu_open)
                {
                    self.context_menu = None;
                    self.ssh_menu_open = false;
                    self.right_menu_open = false;
                    if let Some(w) = &self.window { w.request_redraw(); }
                    return;
                }
let ctrl = self.mods.state().control_key();
let shift = self.mods.state().shift_key();
let alt = self.mods.state().alt_key();
match handle_overlay_key(&mut self.views, &event.logical_key, ctrl) {
OverlayAction::Redraw => { self.rebuild_sidebar(); if let Some(w) = &self.window { w.request_redraw(); } return; }
OverlayAction::RunResolved(cmd) => { self.dispatch_command(&cmd); if let Some(w) = &self.window { w.request_redraw(); } return; }
OverlayAction::ApplySettings => {
self.reload_prefs();
let p = self.proxy.clone();
hotkey::reload_x11_hotkey(move || { let _ = p.send_event((usize::MAX - 10, false)); });
if let Some(w) = &self.window { w.request_redraw(); }
return;
}
OverlayAction::None => {
if self.views.var_prompt.is_some() || self.views.screen != Screen::Terminal { return; }
}
}
if let Some(ti) = self.renaming_tab {
if let Some(tab) = self.tabs.get_mut(ti) {
match &event.logical_key {
Key::Named(NamedKey::Enter | NamedKey::Escape) => {
if tab.title.trim().is_empty() {
tab.title = "local".into();
tab.custom_title = None;
}
self.renaming_tab = None;
self.renaming_selected = false;
}
Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => {
self.renaming_selected = false;
}
Key::Named(NamedKey::Backspace) => {
if ctrl || self.renaming_selected { tab.title.clear(); } else { tab.title.pop(); }
self.renaming_selected = false;
tab.custom_title = if tab.title.is_empty() { None } else { Some(tab.title.clone()) };
}
Key::Named(NamedKey::Space) => {
if self.renaming_selected { tab.title.clear(); self.renaming_selected = false; }
tab.title.push(' ');
tab.custom_title = Some(tab.title.clone());
}
Key::Character(s) if !ctrl => {
if self.renaming_selected { tab.title.clear(); self.renaming_selected = false; }
tab.title.push_str(s.as_str());
tab.custom_title = Some(tab.title.clone());
}
_ => {}
}
} else {
self.renaming_tab = None;
}
if let Some(w) = &self.window { w.request_redraw(); }
return;
}
if self.sidebar_focus_filter {
match &event.logical_key {
Key::Named(NamedKey::Escape) => self.sidebar_focus_filter = false,
Key::Named(NamedKey::Backspace) => { if ctrl { self.sidebar_filter.clear(); } else { self.sidebar_filter.pop(); } self.rebuild_sidebar(); }
Key::Named(NamedKey::Space) => { self.sidebar_filter.push(' '); self.rebuild_sidebar(); }
Key::Named(NamedKey::Enter) => {
if let Some(row) = self.sidebar_rows.iter().find(|r| r.kind != "folder").cloned() {
self.sidebar_focus_filter = false;
self.execute_playbook(&row.name);
}
}
Key::Character(s) if !ctrl => { self.sidebar_filter.push_str(s.as_str()); self.rebuild_sidebar(); }
_ => {}
}
if let Some(w) = &self.window { w.request_redraw(); }
return;
}
if ctrl && !alt {
if let Key::Character(s) = &event.logical_key {
match s.as_str() {
"=" | "+" => { self.zoom(1.5); return; }
"-" if !shift => { self.zoom(-1.5); return; }
_ => {}
}
}
}
if ctrl && !shift && !alt {
if let Key::Character(s) = &event.logical_key {
match s.to_lowercase().as_str() {
"b" => {
self.sidebar_open = !self.sidebar_open;
save_setting("sidebar_visible", if self.sidebar_open { "true" } else { "false" });
self.relayout();
if let Some(w) = &self.window { w.request_redraw(); }
return;
}
"," => {
self.views.open_settings();
if let Some(w) = &self.window { w.request_redraw(); }
return;
}
_ => {}
}
}
}
if ctrl && shift {
if let Key::Character(s) = &event.logical_key {
match s.to_lowercase().as_str() {
"t" => { self.add_tab("local", None); if let Some(w) = &self.window { w.request_redraw(); } return; }
"e" => { self.split_active(true); return; }
"o" => { self.split_active(false); return; }
"w" => { self.close_active_pane(); if let Some(w) = &self.window { w.request_redraw(); } return; }
"c" => {
if let Some(tab) = self.tabs.get(self.active_tab) {
let mut ps = Vec::new();
tab.root.collect_panes(&mut ps);
if let Some(p) = ps.into_iter().find(|p| p.id == tab.active_id) {
if let (Some(a), Some(b)) = (p.sel_start, p.sel_end) {
if a != b { set_clip("clipboard", &p.state.lock().unwrap().extract_selection(a, b)); }
}
}
}
return;
}
"v" => {
if let Some(data) = get_clip("clipboard") {
if let Some(tab) = self.tabs.get_mut(self.active_tab) {
if let Some(p) = tab.root.find_mut(tab.active_id) { paste_to_pane(p, &data); }
}
}
return;
}
_ => {}
}
}
}
let bytes: Option<Vec<u8>> = match &event.logical_key {
Key::Named(NamedKey::Enter) => {
    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
        if let Some(p) = tab.root.find_mut(tab.active_id) {
            let st = p.state.lock().unwrap();
            if let Some(row) = st.grid.get(st.cy) {
                let line: String = row.iter().map(|c| c.ch).collect();
                let trimmed = line.trim();
                if trimmed.contains("ssh ") || trimmed.ends_with("exit") || trimmed.ends_with("logout") {
                    drop(st);
                    p.bootstrapped = false;
                }
            }
        }
    }
    Some(b"\r".to_vec())
}
Key::Named(NamedKey::Backspace) if ctrl => Some(b"\x17".to_vec()),
Key::Named(NamedKey::Backspace) => Some(b"\x7f".to_vec()),
Key::Named(NamedKey::Tab) if shift => Some(b"\x1b[Z".to_vec()),
Key::Named(NamedKey::Tab) => Some(b"\t".to_vec()),
Key::Named(NamedKey::Insert) => Some(b"\x1b[2~".to_vec()),
Key::Named(NamedKey::F1) => Some(b"\x1bOP".to_vec()),
Key::Named(NamedKey::F2) => Some(b"\x1bOQ".to_vec()),
Key::Named(NamedKey::F3) => Some(b"\x1bOR".to_vec()),
Key::Named(NamedKey::F4) => Some(b"\x1bOS".to_vec()),
Key::Named(NamedKey::F5) => Some(b"\x1b[15~".to_vec()),
Key::Named(NamedKey::F6) => Some(b"\x1b[17~".to_vec()),
Key::Named(NamedKey::F7) => Some(b"\x1b[18~".to_vec()),
Key::Named(NamedKey::F8) => Some(b"\x1b[19~".to_vec()),
Key::Named(NamedKey::F9) => Some(b"\x1b[20~".to_vec()),
Key::Named(NamedKey::F10) => Some(b"\x1b[21~".to_vec()),
Key::Named(NamedKey::F11) => Some(b"\x1b[23~".to_vec()),
Key::Named(NamedKey::F12) => Some(b"\x1b[24~".to_vec()),
Key::Named(NamedKey::Space) => Some(b" ".to_vec()),
Key::Named(NamedKey::Escape) => Some(b"\x1b".to_vec()),
Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown | NamedKey::ArrowRight | NamedKey::ArrowLeft) => {
let app_cur = self.tabs.get(self.active_tab).and_then(|t| { let mut ps = Vec::new(); t.root.collect_panes(&mut ps); ps.into_iter().find(|p| p.id == t.active_id).map(|p| p.state.lock().unwrap().app_cursor) }).unwrap_or(false);
let pfx = if app_cur { b"\x1bO" } else { b"\x1b[" };
let code = match &event.logical_key { Key::Named(NamedKey::ArrowUp) => b'A', Key::Named(NamedKey::ArrowDown) => b'B', Key::Named(NamedKey::ArrowRight) => b'C', _ => b'D' };
Some(vec![pfx[0], pfx[1], code])
}
Key::Named(NamedKey::Home) => Some(b"\x1b[H".to_vec()),
Key::Named(NamedKey::End) => Some(b"\x1b[F".to_vec()),
Key::Named(NamedKey::Delete) => Some(b"\x1b[3~".to_vec()),
Key::Named(NamedKey::PageUp) => Some(b"\x1b[5~".to_vec()),
Key::Named(NamedKey::PageDown) => Some(b"\x1b[6~".to_vec()),
Key::Character(s) if ctrl && !shift => {
let b = s.as_bytes().first().copied().unwrap_or(0).to_ascii_lowercase();
if (b'a'..=b'z').contains(&b) { Some(vec![b - b'a' + 1]) } else { None }
}
Key::Character(s) => Some(s.as_bytes().to_vec()),
_ => None,
};
let bytes = if alt {
    bytes.map(|b| if b.first() == Some(&0x1b) { b } else { [vec![0x1b], b].concat() })
} else {
    bytes
};
if let Some(b) = bytes {
if let Some(tab) = self.tabs.get_mut(self.active_tab) {
if let Some(p) = tab.root.find_mut(tab.active_id) {
p.sel_start = None;
p.sel_end = None;
p.state.lock().unwrap().scroll_offset = 0;
p.write_bytes(&b);
}
}
}
}
WindowEvent::RedrawRequested => self.render(),
_ => {}
}
}
}
fn main() {
let args: Vec<String> = env::args().collect();
if args.iter().any(|a| a == "--version" || a == "-v" || a == "-V") {
    println!("Coil v{}", VERSION.trim());
    return;
}
if args.iter().any(|a| a == "--toggle") && send_ipc("TOGGLE") {
return;
}
if let Some(pos) = args.iter().position(|a| a == "--run") {
if let Some(target) = args.get(pos + 1) {
if send_ipc(&format!("RUN:{target}")) {
return;
}
}
}
let _ = init_db();
let force_dropdown = args.iter().any(|a| a == "--dropdown") || get_setting("dropdown_mode").as_deref() == Some("true");
    if force_dropdown && send_ipc("TOGGLE") {
        eprintln!("Coil is already running in visor mode (toggled existing instance).");
        return;
    }
let start_hidden = args.iter().any(|a| a == "--hidden");
let theme = get_theme(&get_setting("theme").unwrap_or_else(|| "Coil Dark".into()));
let font_size = parse_font_size(&get_setting("font").unwrap_or_else(|| "Monospace 11".into()));
let scrollback_cap = get_setting("scrollback_lines").and_then(|s| s.parse().ok()).unwrap_or(10_000);
let fonts = load_fonts();
let (m, _) = fonts[0].rasterize('M', font_size);
let cell_w = m.advance_width.ceil() as usize;
let cell_h = (font_size * 1.25).ceil() as usize;
let event_loop = EventLoop::<(usize, bool)>::with_user_event().build().unwrap();
let proxy = event_loop.create_proxy();
// IPC Unix socket listener
let path = sock_path();
let _ = fs::create_dir_all(db_dir());
if UnixStream::connect(&path).is_err() { let _ = fs::remove_file(&path); }
if let Ok(listener) = UnixListener::bind(&path) {
let ipc_proxy = proxy.clone();
thread::spawn(move || {
for mut stream in listener.incoming().flatten() {
let mut buf = [0u8; 256];
if let Ok(n) = stream.read(&mut buf) {
if n > 0 {
let msg = String::from_utf8_lossy(&buf[..n]).trim().to_string();
if msg == "TOGGLE" { let _ = ipc_proxy.send_event((usize::MAX - 10, false)); }
else if let Some(target) = msg.strip_prefix("RUN:") {
let _ = fs::write(db_dir().join("ipc_run.tmp"), target);
let _ = ipc_proxy.send_event((usize::MAX - 11, false));
}
}
}
}
});
}
let hk_proxy = proxy.clone();
hotkey::reload_x11_hotkey(move || {
let _ = hk_proxy.send_event((usize::MAX - 10, false));
});
let mut app = App {
proxy,
fonts,
glyph_cache: HashMap::new(),
theme,
font_size,
scrollback_cap,
cell_w,
cell_h,
tabs: Vec::new(),
active_tab: 0,
next_id: 1,
sidebar_open: get_setting("sidebar_visible").as_deref() == Some("true"),
sidebar_filter: String::new(),
        sidebar_scroll: 0,
sidebar_focus_filter: false,
expanded_folders: {
            let mut s = HashSet::new();
            s.insert("★ Pinned".to_string());
            s
        },
sidebar_rows: Vec::new(),
broadcast: false,
ssh_menu_open: false,
right_menu_open: false,
        context_menu: None,
        context_url: None,
        renaming_tab: None,
        renaming_selected: false,
        dragging_tab: None,
        last_tab_click: None,
dropdown_mode: force_dropdown,
start_hidden,
visible: !start_hidden,
mods: Modifiers::default(),
cursor_px: (0, 0),
selecting: false,
last_click: None,
views: ViewState::new(),
window: None,
surface: None,
};
app.rebuild_sidebar();
if let Some(pos) = args.iter().position(|a| a == "--run") {
if let Some(target) = args.get(pos + 1) {
let _ = fs::write(db_dir().join("ipc_run.tmp"), target);
let _ = app.proxy.send_event((usize::MAX - 11, false));
}
}
event_loop.run_app(&mut app).unwrap();
}
