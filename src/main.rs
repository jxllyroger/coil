mod db;
mod hotkey;
mod sshconfig;
mod terminal;
mod themes;
mod views;

use crate::db::{
    apply_bootstrap, get_oneliners, get_recipes, get_setting,
    init_db, save_setting, toggle_pin,
};
use crate::sshconfig::parse_ssh_config;
use crate::terminal::SplitTab;
use crate::views::{build_oneliners_view, build_recipes_view, build_settings_view, build_ssh_view};
use gtk::gdk::{EventMask, ModifierType};
use gtk::glib;
use gtk::prelude::*;
use regex::Regex;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

const VERSION: &str = include_str!("../VERSION");

fn sock_path() -> PathBuf {
    db::db_dir().join("coil.sock")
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

fn resolve_variables_dialog(parent: &gtk::Window, command: &str) -> Option<String> {
    let re = Regex::new(r"\{\{(\w+)\}\}").unwrap();
    let mut vars: Vec<String> = Vec::new();
    for cap in re.captures_iter(command) {
        let v = cap[1].to_string();
        if !vars.contains(&v) {
            vars.push(v);
        }
    }
    if vars.is_empty() {
        return Some(command.to_string());
    }

    let dlg = gtk::Dialog::with_buttons(
        Some("Fill in variables"),
        Some(parent),
        gtk::DialogFlags::MODAL,
        &[("Cancel", gtk::ResponseType::Cancel), ("Run", gtk::ResponseType::Ok)],
    );
    dlg.set_default_size(400, 110 + (vars.len() as i32) * 46);

    let grid = gtk::Grid::new();
    grid.set_row_spacing(10);
    grid.set_column_spacing(10);
    grid.set_border_width(14);

    let mut entries: Vec<(String, gtk::Entry)> = Vec::new();
    for (i, var) in vars.iter().enumerate() {
        grid.attach(&gtk::Label::builder().label(&format!("{var}:")).xalign(0.0).build(), 0, i as i32, 1, 1);
        let entry = gtk::Entry::builder().hexpand(true).build();
        {
            let d = dlg.clone();
            entry.connect_activate(move |_| d.response(gtk::ResponseType::Ok));
        }
        grid.attach(&entry, 1, i as i32, 1, 1);
        entries.push((var.clone(), entry));
    }

    dlg.content_area().add(&grid);
    dlg.show_all();
    entries[0].1.grab_focus();

    if dlg.run() != gtk::ResponseType::Ok {
        dlg.close();
        return None;
    }

    let mut filled = command.to_string();
    for (var, entry) in entries {
        filled = filled.replace(&format!("{{{{{var}}}}}"), entry.text().trim());
    }
    dlg.close();
    Some(filled)
}

struct AppState {
    win: gtk::Window,
    stack: gtk::Stack,
    sidebar: gtk::Box,
    search_entry: gtk::SearchEntry,
    store: gtk::TreeStore,
    tree: gtk::TreeView,
    ssh_sidebar: gtk::Box,
    ssh_search: gtk::SearchEntry,
    ssh_store: gtk::ListStore,
    notebook: gtk::Notebook,
    broadcast_btn: gtk::ToggleButton,
    tabs: RefCell<Vec<Rc<SplitTab>>>,
    sidebar_open: Cell<bool>,
    ssh_sidebar_open: Cell<bool>,
    dropdown_active: Cell<bool>,
}

impl AppState {
    fn current_tab(&self) -> Option<Rc<SplitTab>> {
        let idx = self.notebook.current_page()?;
        let page = self.notebook.nth_page(Some(idx))?;
        self.tabs.borrow().iter().find(|t| t.container.upcast_ref::<gtk::Widget>() == &page).cloned()
    }

    fn add_terminal_tab(self: &Rc<Self>, title: &str, cmd: Option<&str>) -> Rc<SplitTab> {
        let state_weak = Rc::downgrade(self);
        let tab = SplitTab::new(
            title,
            cmd,
            Box::new(move |closing| {
                if let Some(st) = state_weak.upgrade() {
                    st.close_tab(closing);
                }
            }),
        );
        let header = tab.build_tab_header(&self.win);
        let n_pages = self.notebook.n_pages();
        let insert_pos = if n_pages > 0 { Some(n_pages - 1) } else { None };
        let idx = self.notebook.insert_page(&tab.container, Some(&header), insert_pos);
        self.notebook.set_tab_reorderable(&tab.container, true);
        self.tabs.borrow_mut().push(tab.clone());
        self.notebook.show_all();
        self.notebook.set_current_page(Some(idx));
        tab.focus_active();
        tab
    }

    fn close_tab(self: &Rc<Self>, target: &Rc<SplitTab>) {
        let page_idx = self.notebook.page_num(&target.container);
        self.tabs.borrow_mut().retain(|t| !Rc::ptr_eq(t, target));
        if let Some(idx) = page_idx {
            self.notebook.remove_page(Some(idx));
            let rem = self.tabs.borrow().len();
            if rem > 0 {
                let target_idx = idx.min((rem - 1) as u32);
                self.notebook.set_current_page(Some(target_idx));
                if let Some(t) = self.current_tab() {
                    t.focus_active();
                }
            }
        }
        if self.tabs.borrow().is_empty() {
            self.add_terminal_tab("local", None);
        }
    }

    fn reload_ssh_sidebar(&self) {
        let q = self.ssh_search.text().trim().to_lowercase();
        self.ssh_store.clear();
        for h in parse_ssh_config() {
            if h.host.contains('*') || h.host.contains('?') {
                continue;
            }
            let user = h.options.iter().find(|(k, _)| k.eq_ignore_ascii_case("user")).map(|(_, v)| v.as_str()).unwrap_or("");
            let hostname = h.options.iter().find(|(k, _)| k.eq_ignore_ascii_case("hostname")).map(|(_, v)| v.as_str()).unwrap_or(&h.host);
            let detail = if user.is_empty() { hostname.to_string() } else { format!("{user}@{hostname}") };
            if !q.is_empty()
                && !h.host.to_lowercase().contains(&q)
                && !detail.to_lowercase().contains(&q)
            {
                continue;
            }
            let markup = format!("▸ {}", glib::markup_escape_text(&h.host));
            let esc_tip = glib::markup_escape_text(&detail);
            let it = self.ssh_store.append();
            self.ssh_store.set(&it, &[
                (0, &markup),
                (1, &h.host),
                (2, &esc_tip.as_str()),
            ]);
        }
    }

    fn apply_dropdown_mode(&self, force: bool) {
        let enabled = force || get_setting("dropdown_mode").as_deref() == Some("true");
        let was_active = self.dropdown_active.get();
        self.dropdown_active.set(enabled);
        let realized = self.win.is_realized();

        if realized && enabled != was_active {
            self.win.hide();
            self.win.unrealize();
        }

        if enabled {
            let pct: i32 = get_setting("dropdown_height")
                .and_then(|s| s.parse().ok())
                .unwrap_or(50)
                .clamp(20, 95);
            self.win.set_decorated(false);
            self.notebook.set_tab_pos(gtk::PositionType::Bottom);
            self.win.set_keep_above(true);
            self.win.set_skip_taskbar_hint(true);
            self.win.stick();
            if let Some(display) = gtk::gdk::Display::default() {
                if let Some(mon) = display.primary_monitor().or_else(|| display.monitor(0)) {
                    let geom = mon.geometry();
                    let h = (geom.height() as f64 * (pct as f64 / 100.0)) as i32;
                    self.win.resize(geom.width(), h);
                    self.win.move_(geom.x(), geom.y());
                }
            }
        } else {
            self.win.set_decorated(true);
            self.notebook.set_tab_pos(gtk::PositionType::Top);
            self.win.set_keep_above(false);
            self.win.set_skip_taskbar_hint(false);
            self.win.unstick();
            if was_active {
                self.win.resize(1180, 720);
                self.win.set_position(gtk::WindowPosition::Center);
            }
        }

        if realized && enabled != was_active {
            self.win.show_all();
            self.sidebar.set_visible(self.sidebar_open.get());
            self.ssh_sidebar.set_visible(self.ssh_sidebar_open.get());
            self.win.present();
        }
    }

    fn toggle_visor(&self) {
        if self.win.is_visible() {
            self.win.hide();
        } else {
            if self.dropdown_active.get() {
                self.apply_dropdown_mode(true);
            }
            self.win.show_all();
            self.sidebar.set_visible(self.sidebar_open.get());
            self.ssh_sidebar.set_visible(self.ssh_sidebar_open.get());
            self.win.present();
            if let Some(t) = self.current_tab() {
                t.focus_active();
            }
        }
    }

    fn toggle_sidebar(&self) {
        let next = !self.sidebar.is_visible();
        self.sidebar_open.set(next);
        self.sidebar.set_visible(next);
        save_setting("sidebar_visible", if next { "true" } else { "false" });
    }

    fn toggle_ssh_sidebar(&self) {
        let next = !self.ssh_sidebar.is_visible();
        self.ssh_sidebar_open.set(next);
        self.ssh_sidebar.set_visible(next);
        save_setting("ssh_sidebar_visible", if next { "true" } else { "false" });
    }
}

impl AppState {
    fn reload_library(&self) {
        let mut expanded: HashSet<String> = HashSet::new();
        self.store.foreach(|model, path, iter| {
            let is_folder = model.value(iter, 2).get::<Option<String>>().ok().flatten().as_deref() == Some("folder");
            if is_folder && self.tree.row_expanded(path) {
                if let Ok(Some(name)) = model.value(iter, 1).get::<Option<String>>() {
                    expanded.insert(name);
                }
            }
            false
        });
        if expanded.is_empty() {
            expanded.insert("★ Pinned".to_string());
            expanded.insert("Recipes".to_string());
        }

        let q = self.search_entry.text().trim().to_lowercase();
        self.store.clear();

        let recipes = get_recipes();
        let oneliners = get_oneliners();

        let matches = |name: &str, cat: &str, desc: &str| -> bool {
            q.is_empty()
                || name.to_lowercase().contains(&q)
                || cat.to_lowercase().contains(&q)
                || desc.to_lowercase().contains(&q)
        };

        let add_leaf = |parent: &gtk::TreeIter, name: &str, item_type: &str, tip: &str, pinned: bool| {
            let prefix = if item_type == "recipe" { "▸ " } else { "• " };
            let markup = format!("{}{}", prefix, glib::markup_escape_text(name));
            let esc_tip = glib::markup_escape_text(tip);
            let it = self.store.append(Some(parent));
            self.store.set(&it, &[
                (0, &markup),
                (1, &name),
                (2, &item_type),
                (3, &esc_tip.as_str()),
                (4, &pinned),
            ]);
        };

        // 1. Pinned items
        let mut pinned_list: Vec<(&str, &str, &str)> = Vec::new();
        for r in &recipes {
            if r.pinned != 0 && matches(&r.name, "Recipes", "") {
                pinned_list.push((&r.name, "recipe", "Pinned recipe"));
            }
        }
        for ol in &oneliners {
            let cat = if ol.category.trim().is_empty() { "Uncategorized" } else { ol.category.trim() };
            if ol.pinned != 0 && matches(&ol.name, cat, &ol.description) {
                let tip = if ol.description.is_empty() { &ol.command } else { &ol.description };
                pinned_list.push((&ol.name, "oneliner", tip));
            }
        }
        if !pinned_list.is_empty() {
            let p_it = self.store.append(None);
            let lbl = format!("<b>★ Pinned ({})</b>", pinned_list.len());
            self.store.set(&p_it, &[(0, &lbl), (1, &"★ Pinned"), (2, &"folder"), (3, &"Pinned favorites"), (4, &false)]);
            for (name, itype, tip) in pinned_list {
                add_leaf(&p_it, name, itype, tip, true);
            }
        }

        // 2. Recipes
        let rec_filtered: Vec<_> = recipes.iter().filter(|r| matches(&r.name, "Recipes", "")).collect();
        if !rec_filtered.is_empty() {
            let r_it = self.store.append(None);
            let lbl = format!("<b>Recipes ({})</b>", rec_filtered.len());
            self.store.set(&r_it, &[(0, &lbl), (1, &"Recipes"), (2, &"folder"), (3, &"Multi-step recipes"), (4, &false)]);
            for r in rec_filtered {
                let steps = r.oneliners.join(" -> ");
                add_leaf(&r_it, &r.name, "recipe", &steps, r.pinned != 0);
            }
        }

        // 3. One-Liner categories
        let mut cats: Vec<String> = oneliners
            .iter()
            .map(|ol| {
                if ol.category.trim().is_empty() {
                    "Uncategorized".to_string()
                } else {
                    ol.category.trim().to_string()
                }
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        cats.sort();

        for cat in cats {
            let items: Vec<_> = oneliners
                .iter()
                .filter(|ol| {
                    let c = if ol.category.trim().is_empty() { "Uncategorized" } else { ol.category.trim() };
                    c == cat && matches(&ol.name, &cat, &ol.description)
                })
                .collect();
            if !items.is_empty() {
                let c_it = self.store.append(None);
                let lbl = format!("<b>{} ({})</b>", glib::markup_escape_text(&cat), items.len());
                let c_tip = format!("{} one-liners", glib::markup_escape_text(&cat));
                self.store.set(&c_it, &[(0, &lbl), (1, &cat), (2, &"folder"), (3, &c_tip), (4, &false)]);
                for ol in items {
                    let tip = if ol.description.is_empty() { &ol.command } else { &ol.description };
                    add_leaf(&c_it, &ol.name, "oneliner", tip, ol.pinned != 0);
                }
            }
        }

        if let Some(iter) = self.store.iter_first() {
            loop {
                if let Ok(Some(fname)) = self.store.value(&iter, 1).get::<Option<String>>() {
                    if !q.is_empty() || expanded.contains(&fname) {
                        if let Some(path) = self.store.path(&iter) {
                            self.tree.expand_row(&path, false);
                        }
                    }
                }
                if !self.store.iter_next(&iter) {
                    break;
                }
            }
        }
    }

    fn execute_by_name(self: &Rc<Self>, name: &str) {
        let oneliners = get_oneliners();
        let recipes = get_recipes();

        let raw_cmd = if let Some(ol) = oneliners.iter().find(|o| o.name == name) {
            Some(ol.command.clone())
        } else if let Some(rec) = recipes.iter().find(|r| r.name == name) {
            let ol_map: HashMap<String, String> = oneliners.into_iter().map(|o| (o.name, o.command)).collect();
            let mut steps = Vec::new();
            for step_name in &rec.oneliners {
                if let Some(c) = ol_map.get(step_name) {
                    let safe_lbl = step_name.replace('\'', "'\\''");
                    steps.push(format!("printf '\\n=== %s ===\\n' '{safe_lbl}'\n{c}"));
                }
            }
            if steps.is_empty() { None } else { Some(steps.join("\n")) }
        } else {
            None
        };

        let Some(cmd) = raw_cmd else { return };
        let boot_cmd = apply_bootstrap(&cmd);
        let needs_vars = if boot_cmd.contains("PANEL=") { &boot_cmd } else { &cmd };
        let Some(resolved) = resolve_variables_dialog(&self.win, needs_vars) else { return };
        let plain_resolved = if boot_cmd.contains("PANEL=") {
            resolve_variables_dialog(&self.win, &cmd).unwrap_or_else(|| resolved.clone())
        } else {
            resolved.clone()
        };

        if self.broadcast_btn.is_active() && !self.tabs.borrow().is_empty() {
            for t in self.tabs.borrow().iter() {
                for p in t.panes.borrow().iter() {
                    if !p.bootstrapped.get() && boot_cmd.contains("PANEL=") {
                        p.send_command(&resolved);
                        p.bootstrapped.set(true);
                    } else {
                        p.send_command(&plain_resolved);
                    }
                }
            }
        } else {
            let tab = match self.current_tab() {
                Some(t) => t,
                None => self.add_terminal_tab("local", None),
            };
            if !tab.is_active_bootstrapped() && boot_cmd.contains("PANEL=") {
                tab.send_command(&resolved);
                tab.set_active_bootstrapped(true);
            } else {
                tab.send_command(&plain_resolved);
            }
        }
    }
}
fn start_ipc_listener(state: &Rc<AppState>) {
    let path = sock_path();
    let _ = fs::create_dir_all(db::db_dir());
    let _ = fs::remove_file(&path);
    let Ok(listener) = UnixListener::bind(&path) else { return };

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut s = stream;
            let mut buf = [0u8; 256];
            if let Ok(n) = s.read(&mut buf) {
                if n > 0 {
                    let msg = String::from_utf8_lossy(&buf[..n]).trim().to_string();
                    let _ = tx.send(msg);
                }
            }
        }
    });

    let st_weak = Rc::downgrade(state);
    glib::timeout_add_local(Duration::from_millis(40), move || {
        let Some(st) = st_weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        while let Ok(msg) = rx.try_recv() {
            if msg == "TOGGLE" {
                st.toggle_visor();
            } else if let Some(target) = msg.strip_prefix("RUN:") {
                st.stack.set_visible_child_name("terminal");
                st.execute_by_name(target.trim());
            }
        }
        glib::ControlFlow::Continue
    });
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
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

    let force_dropdown = args.iter().any(|a| a == "--dropdown");
    let start_hidden = args.iter().any(|a| a == "--hidden");

    gtk::init().expect("Failed to initialize GTK3");
    let _ = init_db();

    let win = gtk::Window::new(gtk::WindowType::Toplevel);
    win.set_title(&format!("Coil v{}", VERSION.trim()));
    win.set_default_size(1180, 720);
    win.set_position(gtk::WindowPosition::Center);
    win.add_events(EventMask::KEY_PRESS_MASK);
    win.connect_delete_event(|w, _| {
        if get_setting("dropdown_mode").as_deref() == Some("true") {
            w.hide();
            return glib::Propagation::Stop;
        }
        gtk::main_quit();
        glib::Propagation::Proceed
    });

    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::SlideLeftRight);
    stack.set_transition_duration(160);
    win.add(&stack);



    let btn_sidebar = gtk::Button::from_icon_name(Some("starred-symbolic"), gtk::IconSize::Button);
    btn_sidebar.set_relief(gtk::ReliefStyle::None);
    btn_sidebar.set_tooltip_text(Some("Toggle Playbook Sidebar (Ctrl+B)"));
    btn_sidebar.show_all();

    let btn_new_tab = gtk::Button::from_icon_name(Some("tab-new-symbolic"), gtk::IconSize::Button);
    btn_new_tab.set_relief(gtk::ReliefStyle::None);
    btn_new_tab.set_tooltip_text(Some("New Terminal Tab (Ctrl+Shift+T)"));



    let broadcast_btn = gtk::ToggleButton::with_label("Broadcast: OFF");
    broadcast_btn.set_tooltip_text(Some("Run playbooks across ALL open tabs & panes"));
    let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
    paned.set_position(300);

    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 6);
    sidebar.set_border_width(8);
    sidebar.set_no_show_all(true);
    paned.pack1(&sidebar, false, false);

    let search_entry = gtk::SearchEntry::builder().placeholder_text("Filter playbooks...").build();
    sidebar.pack_start(&search_entry, false, false, 0);

    let store = gtk::TreeStore::new(&[
        String::static_type(),
        String::static_type(),
        String::static_type(),
        String::static_type(),
        bool::static_type(),
    ]);
    let tree = gtk::TreeView::with_model(&store);
    tree.set_headers_visible(false);
    tree.set_tooltip_column(3);
    tree.set_enable_tree_lines(true);
    let col = gtk::TreeViewColumn::new();
    let cell = gtk::CellRendererText::new();
    cell.set_property("ellipsize", gtk::pango::EllipsizeMode::End);
    gtk::prelude::TreeViewColumnExt::pack_start(&col, &cell, true);
    gtk::prelude::TreeViewColumnExt::add_attribute(&col, &cell, "markup", 0);
    tree.append_column(&col);

    let scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
    scroll.add(&tree);
    sidebar.pack_start(&scroll, true, true, 0);

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let btn_ol = gtk::Button::with_label("One-Liners");
    let btn_rec = gtk::Button::with_label("Recipes");
    bar.pack_start(&broadcast_btn, true, true, 0);
    bar.pack_start(&btn_ol, false, false, 0);
    bar.pack_start(&btn_rec, false, false, 0);
    sidebar.pack_start(&bar, false, false, 0);

    let notebook = gtk::Notebook::new();
    notebook.set_scrollable(true);
    let btn_ssh_sidebar = gtk::Button::from_icon_name(Some("view-list-symbolic"), gtk::IconSize::Button);
    btn_ssh_sidebar.set_relief(gtk::ReliefStyle::None);
    btn_ssh_sidebar.set_tooltip_text(Some("Toggle SSH Hosts Sidebar (Ctrl+Shift+H)"));
    btn_ssh_sidebar.show_all();
    notebook.set_action_widget(&btn_sidebar, gtk::PackType::Start);
    notebook.set_action_widget(&btn_ssh_sidebar, gtk::PackType::End);

    let plus_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    plus_page.show_all();
    btn_new_tab.show_all();
    notebook.append_page(&plus_page, Some(&btn_new_tab));

    let right_paned = gtk::Paned::new(gtk::Orientation::Horizontal);
    right_paned.pack1(&notebook, true, false);

    let ssh_sidebar = gtk::Box::new(gtk::Orientation::Vertical, 6);
    ssh_sidebar.set_border_width(8);
    ssh_sidebar.set_size_request(250, -1);
    ssh_sidebar.set_no_show_all(true);

    let ssh_search = gtk::SearchEntry::builder().placeholder_text("Filter SSH hosts...").build();
    ssh_sidebar.pack_start(&ssh_search, false, false, 0);

    let ssh_store = gtk::ListStore::new(&[
        String::static_type(),
        String::static_type(),
        String::static_type(),
    ]);
    let ssh_tree = gtk::TreeView::with_model(&ssh_store);
    ssh_tree.set_headers_visible(false);
    ssh_tree.set_tooltip_column(2);
    let scol = gtk::TreeViewColumn::new();
    let scell = gtk::CellRendererText::new();
    scell.set_property("ellipsize", gtk::pango::EllipsizeMode::End);
    gtk::prelude::TreeViewColumnExt::pack_start(&scol, &scell, true);
    gtk::prelude::TreeViewColumnExt::add_attribute(&scol, &scell, "markup", 0);
    ssh_tree.append_column(&scol);

    let sscroll = gtk::ScrolledWindow::builder().vexpand(true).build();
    sscroll.add(&ssh_tree);
    ssh_sidebar.pack_start(&sscroll, true, true, 0);

    let sbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let btn_ssh_cfg = gtk::Button::with_label("SSH Config");
    let btn_settings = gtk::Button::with_label("Settings");
    sbar.pack_start(&btn_ssh_cfg, true, true, 0);
    sbar.pack_start(&btn_settings, true, true, 0);
    ssh_sidebar.pack_start(&sbar, false, false, 0);

    right_paned.pack2(&ssh_sidebar, false, false);
    paned.pack2(&right_paned, true, false);

    stack.add_named(&paned, "terminal");

    let sb_open = get_setting("sidebar_visible").as_deref().unwrap_or("true") == "true";
    let ssh_sb_open = get_setting("ssh_sidebar_visible").as_deref().unwrap_or("false") == "true";
    let state = Rc::new(AppState {
        win: win.clone(),
        stack: stack.clone(),
        sidebar: sidebar.clone(),
        search_entry: search_entry.clone(),
        store: store.clone(),
        tree: tree.clone(),
        ssh_sidebar: ssh_sidebar.clone(),
        ssh_search: ssh_search.clone(),
        ssh_store: ssh_store.clone(),
        notebook: notebook.clone(),
        broadcast_btn: broadcast_btn.clone(),
        tabs: RefCell::new(Vec::new()),
        sidebar_open: Cell::new(sb_open),
        ssh_sidebar_open: Cell::new(ssh_sb_open),
        dropdown_active: Cell::new(false),
    });

    let go_back: Rc<dyn Fn()> = {
        let st = state.clone();
        Rc::new(move || {
            st.stack.set_visible_child_name("terminal");
            if let Some(t) = st.current_tab() {
                t.focus_active();
            }
        })
    };

    let (ol_view, refresh_ol) = build_oneliners_view(&win, go_back.clone(), {
        let st = state.clone();
        Rc::new(move || st.reload_library())
    });
    stack.add_named(&ol_view, "oneliners");

    let (rec_view, refresh_rec) = build_recipes_view(&win, go_back.clone(), {
        let st = state.clone();
        Rc::new(move || st.reload_library())
    });
    stack.add_named(&rec_view, "recipes");

    let (ssh_view, refresh_ssh) = build_ssh_view(&win, go_back.clone(), {
        let st = state.clone();
        Rc::new(move || st.reload_ssh_sidebar())
    });
    stack.add_named(&ssh_view, "ssh");

    let (set_view, refresh_set) = build_settings_view(
        &win,
        go_back,
        {
            let st = state.clone();
            Rc::new(move || {
                st.apply_dropdown_mode(false);
                hotkey::reload_x11_hotkey(|| { let _ = send_ipc("TOGGLE"); });
                for t in st.tabs.borrow().iter() {
                    t.apply_preferences();
                }
            })
        },
        {
            let st = state.clone();
            Rc::new(move || st.reload_library())
        },
    );
    stack.add_named(&set_view, "settings");
    { let st = state.clone(); btn_ssh_sidebar.connect_clicked(move |_| st.toggle_ssh_sidebar()); }
    { let (st, rf) = (state.clone(), refresh_ssh.clone()); btn_ssh_cfg.connect_clicked(move |_| { rf(); st.stack.set_visible_child_name("ssh"); }); }
    { let (st, rf) = (state.clone(), refresh_set.clone()); btn_settings.connect_clicked(move |_| { rf(); st.stack.set_visible_child_name("settings"); }); }
    { let st = state.clone(); ssh_search.connect_changed(move |_| st.reload_ssh_sidebar()); }
    {
        let st = state.clone();
        ssh_search.connect_activate(move |_| {
            if let Some(it) = st.ssh_store.iter_first() {
                if let Ok(Some(host)) = st.ssh_store.value(&it, 1).get::<Option<String>>() {
                    st.add_terminal_tab(&host, Some(&format!("ssh {host}")));
                }
            }
        });
    }
    {
        let st = state.clone();
        ssh_tree.connect_row_activated(move |_, path, _| {
            if let Some(it) = st.ssh_store.iter(path) {
                if let Ok(Some(host)) = st.ssh_store.value(&it, 1).get::<Option<String>>() {
                    st.add_terminal_tab(&host, Some(&format!("ssh {host}")));
                }
            }
        });
    }

    { let st = state.clone(); btn_sidebar.connect_clicked(move |_| st.toggle_sidebar()); }
    { let st = state.clone(); btn_new_tab.connect_clicked(move |_| { st.add_terminal_tab("local", None); }); }
    { let (st, rf) = (state.clone(), refresh_ol.clone()); btn_ol.connect_clicked(move |_| { rf(); st.stack.set_visible_child_name("oneliners"); }); }
    { let (st, rf) = (state.clone(), refresh_rec.clone()); btn_rec.connect_clicked(move |_| { rf(); st.stack.set_visible_child_name("recipes"); }); }

    broadcast_btn.connect_toggled(|b| {
        if b.is_active() {
            b.set_label("Broadcast: ON");
            b.style_context().add_class("destructive-action");
        } else {
            b.set_label("Broadcast: OFF");
            b.style_context().remove_class("destructive-action");
        }
    });

    { let st = state.clone(); search_entry.connect_changed(move |_| st.reload_library()); }
    {
        let st = state.clone();
        search_entry.connect_activate(move |_| {
            if let Some(folder) = st.store.iter_first() {
                if let Some(child) = st.store.iter_children(Some(&folder)) {
                    st.tree.selection().select_iter(&child);
                    if let Ok(Some(name)) = st.store.value(&child, 1).get::<Option<String>>() {
                        st.execute_by_name(&name);
                    }
                }
            }
        });
    }
    {
        let st = state.clone();
        tree.connect_row_activated(move |tr, path, _| {
            if let Some(iter) = st.store.iter(path) {
                let itype = st.store.value(&iter, 2).get::<Option<String>>().ok().flatten().unwrap_or_default();
                if itype == "folder" {
                    if tr.row_expanded(path) { tr.collapse_row(path); } else { tr.expand_row(path, false); }
                } else if let Ok(Some(name)) = st.store.value(&iter, 1).get::<Option<String>>() {
                    st.execute_by_name(&name);
                }
            }
        });
    }
    {
        let st = state.clone();
        tree.connect_button_press_event(move |tr, ev| {
            if ev.button() != 3 { return glib::Propagation::Proceed; }
            let (x, y) = ev.position();
            if let Some((Some(path), _, _, _)) = tr.path_at_pos(x as i32, y as i32) {
                tr.selection().select_path(&path);
                if let Some(iter) = st.store.iter(&path) {
                    let itype = st.store.value(&iter, 2).get::<Option<String>>().ok().flatten().unwrap_or_default();
                    if itype == "folder" { return glib::Propagation::Stop; }
                    let name = st.store.value(&iter, 1).get::<Option<String>>().ok().flatten().unwrap_or_default();
                    let pinned = st.store.value(&iter, 4).get::<bool>().unwrap_or(false);

                    let menu = gtk::Menu::new();
                    let mi_pin = gtk::MenuItem::with_label(if pinned { "Unpin from Top" } else { "★ Pin to Top" });
                    {
                        let (st2, n2, t2) = (st.clone(), name.clone(), itype.clone());
                        mi_pin.connect_activate(move |_| { toggle_pin(&n2, &t2); st2.reload_library(); });
                    }
                    menu.append(&mi_pin);

                    let mi_run = gtk::MenuItem::with_label("Run in Active Tab");
                    {
                        let st2 = st.clone();
                        mi_run.connect_activate(move |_| st2.execute_by_name(&name));
                    }
                    menu.append(&mi_run);

                    menu.show_all();
                    menu.popup_at_pointer(Some(ev));
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
    }

    {
        let (st, rf) = (state.clone(), refresh_set.clone());
        win.connect_key_press_event(move |_, ev| {
            let flags = ev.state();
            let ctrl = flags.contains(ModifierType::CONTROL_MASK);
            let shift = flags.contains(ModifierType::SHIFT_MASK);
            if ctrl && !shift {
                match ev.keyval().to_unicode().map(|c| c.to_ascii_lowercase()) {
                    Some('b') => { st.toggle_sidebar(); return glib::Propagation::Stop; }
                    Some(',') => { rf(); st.stack.set_visible_child_name("settings"); return glib::Propagation::Stop; }
                    _ => {}
                }
            } else if ctrl && shift {
                match ev.keyval().to_unicode().map(|c| c.to_ascii_uppercase()) {
                    Some('T') => { st.add_terminal_tab("local", None); return glib::Propagation::Stop; }
                    Some('H') => { st.toggle_ssh_sidebar(); return glib::Propagation::Stop; }
                    _ => {}
                }
            }
            glib::Propagation::Proceed
        });
    }

    state.reload_library();
    state.reload_ssh_sidebar();
    state.add_terminal_tab("local", None);
    for child in sidebar.children() {
        child.show_all();
    }
    for child in ssh_sidebar.children() {
        child.show_all();
    }
    sidebar.set_visible(sb_open);
    ssh_sidebar.set_visible(ssh_sb_open);
    state.apply_dropdown_mode(force_dropdown);
    start_ipc_listener(&state);
    hotkey::reload_x11_hotkey(|| { let _ = send_ipc("TOGGLE"); });

    if !start_hidden {
        win.show_all();
        sidebar.set_visible(state.sidebar_open.get());
        ssh_sidebar.set_visible(state.ssh_sidebar_open.get());
    }



    {
        let st = state.clone();
        let pp = plus_page.clone();
        state.notebook.connect_switch_page(move |nb, page, _| {
            if page == &pp && !st.tabs.borrow().is_empty() {
                let st2 = st.clone();
                let nb2 = nb.clone();
                glib::idle_add_local_once(move || {
                    let last = st2.tabs.borrow().len().saturating_sub(1) as u32;
                    nb2.set_current_page(Some(last));
                });
            }
        });
    }

    gtk::main();
}
