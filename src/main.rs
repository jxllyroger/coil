mod db;
mod hotkey;
mod sshconfig;
mod terminal;
mod themes;
mod views;

use crate::db::{
    apply_bootstrap, export_json_file, get_oneliners, get_recipes, get_setting, import_json_file,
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
    main_vbox: gtk::Box,
    header_bar: gtk::ActionBar,
    sidebar: gtk::Box,
    search_entry: gtk::SearchEntry,
    store: gtk::TreeStore,
    tree: gtk::TreeView,
    notebook: gtk::Notebook,
    ssh_btn: gtk::MenuButton,
    broadcast_btn: gtk::ToggleButton,
    tabs: RefCell<Vec<Rc<SplitTab>>>,
    sidebar_open: Cell<bool>,
    dropdown_active: Cell<bool>,
}

impl AppState {
    fn current_tab(&self) -> Option<Rc<SplitTab>> {
        let idx = self.notebook.current_page()?;
        self.tabs.borrow().get(idx as usize).cloned()
    }

    fn add_terminal_tab(self: &Rc<Self>, title: &str, cmd: Option<&str>) -> Rc<SplitTab> {
        let state_weak = Rc::downgrade(self);
        let state_weak2 = Rc::downgrade(self);
        let tab = SplitTab::new(
            title,
            cmd,
            Box::new(move |closing| {
                if let Some(st) = state_weak.upgrade() {
                    st.close_tab(closing);
                }
            }),
            Box::new(move |target| {
                if let Some(st) = state_weak2.upgrade() {
                    st.execute_by_name(target);
                }
            }),
        );
        let header = tab.build_tab_header(&self.win);
        let idx = self.notebook.append_page(&tab.container, Some(&header));
        self.notebook.set_tab_reorderable(&tab.container, true);
        self.tabs.borrow_mut().push(tab.clone());
        self.notebook.show_all();
        self.notebook.set_current_page(Some(idx));
        tab.focus_active();
        tab
    }

    fn close_tab(self: &Rc<Self>, target: &Rc<SplitTab>) {
        let pos = self.tabs.borrow().iter().position(|t| Rc::ptr_eq(t, target));
        if let Some(idx) = pos {
            self.tabs.borrow_mut().remove(idx);
            self.notebook.remove_page(Some(idx as u32));
        }
        if self.tabs.borrow().is_empty() {
            self.add_terminal_tab("local", None);
        }
    }

    fn rebuild_ssh_menu(self: &Rc<Self>) {
        let menu = gtk::Menu::new();
        let hosts = parse_ssh_config();
        let concrete: Vec<_> = hosts
            .into_iter()
            .filter(|h| !h.host.contains('*') && !h.host.contains('?'))
            .collect();

        if concrete.is_empty() {
            let empty = gtk::MenuItem::with_label("(No hosts in ~/.ssh/config)");
            empty.set_sensitive(false);
            menu.append(&empty);
        } else {
            for h in concrete {
                let item = gtk::MenuItem::with_label(&h.host);
                let st_weak = Rc::downgrade(self);
                let host_name = h.host.clone();
                item.connect_activate(move |_| {
                    if let Some(st) = st_weak.upgrade() {
                        let tab = st.add_terminal_tab(&host_name, Some(&format!("ssh {host_name}")));
                        let tw = Rc::downgrade(&tab);
                        glib::timeout_add_local_once(Duration::from_millis(900), move || {
                            if let Some(t) = tw.upgrade() {
                                t.send_command(" coil() { printf '\\033]7777;coil;%s\\007' \"$*\"; }");
                            }
                        });
                    }
                });
                menu.append(&item);
            }
        }
        menu.append(&gtk::SeparatorMenuItem::new());
        let manage = gtk::MenuItem::with_label("Manage ~/.ssh/config...");
        {
            let st_weak = Rc::downgrade(self);
            manage.connect_activate(move |_| {
                if let Some(st) = st_weak.upgrade() {
                    st.stack.set_visible_child_name("ssh");
                }
            });
        }
        menu.append(&manage);
        menu.show_all();
        self.ssh_btn.set_popup(Some(&menu));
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
            self.main_vbox.reorder_child(&self.header_bar, 1);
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
            self.main_vbox.reorder_child(&self.header_bar, 1);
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
        let cmd = apply_bootstrap(&cmd);
        let Some(final_cmd) = resolve_variables_dialog(&self.win, &cmd) else { return };

        if self.broadcast_btn.is_active() && !self.tabs.borrow().is_empty() {
            for t in self.tabs.borrow().iter() {
                t.broadcast_command(&final_cmd);
            }
        } else {
            let tab = match self.current_tab() {
                Some(t) => t,
                None => self.add_terminal_tab("local", None),
            };
            tab.send_command(&final_cmd);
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
    } else if args.len() > 1 && !args[1].starts_with("--") {
        let target = args[1..].join(" ");
        if send_ipc(&format!("RUN:{target}")) {
            return;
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
    win.connect_delete_event(|_, _| {
        gtk::main_quit();
        glib::Propagation::Proceed
    });

    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::SlideLeftRight);
    stack.set_transition_duration(160);
    win.add(&stack);

    let main_vbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let header_bar = gtk::ActionBar::new();
    main_vbox.pack_start(&header_bar, false, false, 0);

    let btn_sidebar = gtk::Button::from_icon_name(Some("view-list-symbolic"), gtk::IconSize::Button);
    btn_sidebar.set_tooltip_text(Some("Toggle Playbook Sidebar (Ctrl+B)"));
    header_bar.pack_start(&btn_sidebar);

    let btn_new_tab = gtk::Button::from_icon_name(Some("tab-new-symbolic"), gtk::IconSize::Button);
    btn_new_tab.set_tooltip_text(Some("New Terminal Tab (Ctrl+Shift+T)"));
    header_bar.pack_start(&btn_new_tab);

    let ssh_btn = gtk::MenuButton::new();
    ssh_btn.set_tooltip_text(Some("Open SSH Host in New Tab"));
    let ssh_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    ssh_box.pack_start(&gtk::Image::from_icon_name(Some("network-server-symbolic"), gtk::IconSize::Button), false, false, 0);
    ssh_box.pack_start(&gtk::Label::new(Some("SSH")), false, false, 0);
    ssh_btn.add(&ssh_box);
    header_bar.pack_start(&ssh_btn);

    let broadcast_btn = gtk::ToggleButton::with_label("Broadcast: OFF");
    broadcast_btn.set_tooltip_text(Some("Run playbooks across ALL open tabs & panes"));
    header_bar.pack_end(&broadcast_btn);
    let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
    paned.set_position(300);
    main_vbox.pack_start(&paned, true, true, 0);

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
    let btn_run = gtk::Button::with_label("Run");
    btn_run.style_context().add_class("suggested-action");
    let btn_ol = gtk::Button::with_label("One-Liners");
    let btn_rec = gtk::Button::with_label("Recipes");
    bar.pack_start(&btn_run, true, true, 0);
    bar.pack_start(&btn_ol, false, false, 0);
    bar.pack_start(&btn_rec, false, false, 0);
    sidebar.pack_start(&bar, false, false, 0);

    let notebook = gtk::Notebook::new();
    notebook.set_scrollable(true);
    let menu_btn = gtk::MenuButton::new();
    menu_btn.set_relief(gtk::ReliefStyle::None);
    menu_btn.set_tooltip_text(Some("Manage & Settings"));
    menu_btn.set_image(Some(&gtk::Image::from_icon_name(Some("open-menu-symbolic"), gtk::IconSize::Button)));
    menu_btn.show_all();
    notebook.set_action_widget(&menu_btn, gtk::PackType::End);
    paned.pack2(&notebook, true, false);

    stack.add_named(&main_vbox, "terminal");

    let sb_open = get_setting("sidebar_visible").as_deref().unwrap_or("true") == "true";
    let state = Rc::new(AppState {
        win: win.clone(),
        stack: stack.clone(),
        main_vbox,
        header_bar,
        sidebar: sidebar.clone(),
        search_entry: search_entry.clone(),
        store: store.clone(),
        tree: tree.clone(),
        notebook: notebook.clone(),
        ssh_btn,
        broadcast_btn: broadcast_btn.clone(),
        tabs: RefCell::new(Vec::new()),
        sidebar_open: Cell::new(sb_open),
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
        Rc::new(move || st.rebuild_ssh_menu())
    });
    stack.add_named(&ssh_view, "ssh");

    let (set_view, refresh_set) = build_settings_view(go_back, {
        let st = state.clone();
        Rc::new(move || {
            st.apply_dropdown_mode(false);
            hotkey::reload_x11_hotkey(|| { let _ = send_ipc("TOGGLE"); });
            for t in st.tabs.borrow().iter() {
                t.apply_preferences();
            }
        })
    });
    stack.add_named(&set_view, "settings");
    {
        let pop = gtk::Popover::new(Some(&menu_btn));
        let pbox = gtk::Box::new(gtk::Orientation::Vertical, 4);
        pbox.set_border_width(8);
        pop.add(&pbox);

        let nav_items: &[(&str, &str, &Rc<dyn Fn()>)] = &[
            ("Manage One-Liners", "oneliners", &refresh_ol),
            ("Manage Recipes", "recipes", &refresh_rec),
            ("SSH Config Manager", "ssh", &refresh_ssh),
            ("Settings", "settings", &refresh_set),
        ];
        for (lbl, target, ref_fn) in nav_items {
            let b = gtk::ModelButton::new();
            gtk::prelude::ButtonExt::set_label(&b, lbl);
            let (p, s, t, rf) = (pop.clone(), stack.clone(), target.to_string(), (*ref_fn).clone());
            b.connect_clicked(move |_| {
                p.popdown();
                rf();
                s.set_visible_child_name(&t);
            });
            pbox.pack_start(&b, false, false, 0);
        }

        pbox.pack_start(&gtk::Separator::new(gtk::Orientation::Horizontal), false, false, 4);

        let btn_imp = gtk::ModelButton::new();
        gtk::prelude::ButtonExt::set_label(&btn_imp, "Import Library (JSON)...");
        {
            let (p, st) = (pop.clone(), state.clone());
            btn_imp.connect_clicked(move |_| {
                p.popdown();
                let dlg = gtk::FileChooserDialog::with_buttons(
                    Some("Import Library"),
                    Some(&st.win),
                    gtk::FileChooserAction::Open,
                    &[("Cancel", gtk::ResponseType::Cancel), ("Open", gtk::ResponseType::Ok)],
                );
                if dlg.run() == gtk::ResponseType::Ok {
                    if let Some(path) = dlg.filename() {
                        if let Ok((_, skipped)) = import_json_file(&path, false) {
                            if skipped > 0 {
                                let q = gtk::MessageDialog::new(
                                    Some(&st.win),
                                    gtk::DialogFlags::MODAL,
                                    gtk::MessageType::Question,
                                    gtk::ButtonsType::YesNo,
                                    &format!("Replace {skipped} existing item(s)?"),
                                );
                                if q.run() == gtk::ResponseType::Yes {
                                    let _ = import_json_file(&path, true);
                                }
                                q.close();
                            }
                            st.reload_library();
                        }
                    }
                }
                dlg.close();
            });
        }
        pbox.pack_start(&btn_imp, false, false, 0);

        let btn_exp = gtk::ModelButton::new();
        gtk::prelude::ButtonExt::set_label(&btn_exp, "Export Library (JSON)...");
        {
            let (p, w) = (pop.clone(), win.clone());
            btn_exp.connect_clicked(move |_| {
                p.popdown();
                let dlg = gtk::FileChooserDialog::with_buttons(
                    Some("Export Library"),
                    Some(&w),
                    gtk::FileChooserAction::Save,
                    &[("Cancel", gtk::ResponseType::Cancel), ("Save", gtk::ResponseType::Ok)],
                );
                dlg.set_current_name("coil-library.json");
                if dlg.run() == gtk::ResponseType::Ok {
                    if let Some(path) = dlg.filename() {
                        let _ = export_json_file(&path);
                    }
                }
                dlg.close();
            });
        }
        pbox.pack_start(&btn_exp, false, false, 0);

        pbox.show_all();
        menu_btn.set_popover(Some(&pop));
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
        btn_run.connect_clicked(move |_| {
            if let Some((model, iter)) = st.tree.selection().selected() {
                let itype = model.value(&iter, 2).get::<Option<String>>().ok().flatten().unwrap_or_default();
                if itype != "folder" {
                    if let Ok(Some(name)) = model.value(&iter, 1).get::<Option<String>>() {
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
            } else if ctrl && shift && ev.keyval().to_unicode().map(|c| c.to_ascii_uppercase()) == Some('T') {
                st.add_terminal_tab("local", None);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }

    state.reload_library();
    state.rebuild_ssh_menu();
    state.add_terminal_tab("local", None);
    for child in sidebar.children() {
        child.show_all();
    }
    sidebar.set_visible(sb_open);
    state.apply_dropdown_mode(force_dropdown);
    start_ipc_listener(&state);
    hotkey::reload_x11_hotkey(|| { let _ = send_ipc("TOGGLE"); });

    if !start_hidden {
        win.show_all();
        sidebar.set_visible(state.sidebar_open.get());
    }
    gtk::main();
}
