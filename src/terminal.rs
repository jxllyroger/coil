use crate::db::get_setting;
use crate::themes::apply_vte_theme;
use gtk::gdk::{EventMask, EventType, ModifierType};
use gtk::glib;
use gtk::pango::FontDescription;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use vte::{Format, PtyFlags, Terminal, TerminalExt};

pub struct TerminalPane {
    pub frame: gtk::Frame,
    pub vte: Terminal,
    pub font_scale: Rc<Cell<f64>>,
}

impl TerminalPane {
    pub fn new(split_tab: &Rc<SplitTab>, cmd: Option<&str>, cwd: Option<&str>) -> Rc<Self> {
        let frame = gtk::Frame::new(None);
        frame.set_shadow_type(gtk::ShadowType::EtchedIn);

        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        frame.add(&scroll);

        let vte = Terminal::new();
        vte.set_scroll_on_output(true);
        vte.set_scroll_on_keystroke(true);
        vte.set_mouse_autohide(true);
        vte.add_events(EventMask::BUTTON_PRESS_MASK | EventMask::KEY_PRESS_MASK);
        scroll.add(&vte);

        let pane = Rc::new(Self {
            frame,
            vte,
            font_scale: Rc::new(Cell::new(1.0)),
        });
        pane.apply_preferences();

        {
            let tw = Rc::downgrade(split_tab);
            let pw = Rc::downgrade(&pane);
            pane.vte.connect_focus_in_event(move |_, _| {
                if let (Some(t), Some(p)) = (tw.upgrade(), pw.upgrade()) {
                    t.set_active_pane(&p);
                }
                glib::Propagation::Proceed
            });
        }

        {
            let tw = Rc::downgrade(split_tab);
            let pw = Rc::downgrade(&pane);
            pane.vte.connect_notify_local(Some("window-title"), move |v, _| {
                if let (Some(t), Some(p)) = (tw.upgrade(), pw.upgrade()) {
                    if let Some(title) = v.property::<Option<String>>("window-title") {
                        t.on_pane_title(&p, title.as_str());
                    }
                }
            });
        }

        {
            let tw = Rc::downgrade(split_tab);
            let pw = Rc::downgrade(&pane);
            pane.vte.connect_child_exited(move |_, _| {
                if let (Some(t), Some(p)) = (tw.upgrade(), pw.upgrade()) {
                    t.close_pane(&p);
                }
            });
        }

        {
            let tw = Rc::downgrade(split_tab);
            let pw = Rc::downgrade(&pane);
            pane.vte.connect_key_press_event(move |vte, ev| {
                let state = ev.state();
                let ctrl = state.contains(ModifierType::CONTROL_MASK);
                let shift = state.contains(ModifierType::SHIFT_MASK);
                let key = ev.keyval();

                if ctrl && shift {
                    match key.to_unicode().map(|c| c.to_ascii_uppercase()) {
                        Some('C') => {
                            vte.copy_clipboard_format(Format::Text);
                            return glib::Propagation::Stop;
                        }
                        Some('V') => {
                            vte.paste_clipboard();
                            return glib::Propagation::Stop;
                        }
                        Some('E') => {
                            if let (Some(t), Some(p)) = (tw.upgrade(), pw.upgrade()) {
                                t.split_pane(&p, gtk::Orientation::Horizontal);
                            }
                            return glib::Propagation::Stop;
                        }
                        Some('O') => {
                            if let (Some(t), Some(p)) = (tw.upgrade(), pw.upgrade()) {
                                t.split_pane(&p, gtk::Orientation::Vertical);
                            }
                            return glib::Propagation::Stop;
                        }
                        Some('W') => {
                            if let (Some(t), Some(p)) = (tw.upgrade(), pw.upgrade()) {
                                t.close_pane(&p);
                            }
                            return glib::Propagation::Stop;
                        }
                        _ => {}
                    }
                }

                if ctrl && !shift {
                    if let Some(p) = pw.upgrade() {
                        match key.to_unicode() {
                            Some('=') | Some('+') => {
                                let next = (p.font_scale.get() + 0.1).min(2.5);
                                p.font_scale.set(next);
                                p.vte.set_font_scale(next);
                                return glib::Propagation::Stop;
                            }
                            Some('-') => {
                                let next = (p.font_scale.get() - 0.1).max(0.5);
                                p.font_scale.set(next);
                                p.vte.set_font_scale(next);
                                return glib::Propagation::Stop;
                            }
                            Some('0') => {
                                p.font_scale.set(1.0);
                                p.vte.set_font_scale(1.0);
                                return glib::Propagation::Stop;
                            }
                            _ => {}
                        }
                    }
                }
                glib::Propagation::Proceed
            });
        }

        {
            let tw = Rc::downgrade(split_tab);
            let pw = Rc::downgrade(&pane);
            pane.vte.connect_button_press_event(move |vte, ev| {
                if ev.button() != 3 {
                    return glib::Propagation::Proceed;
                }
                let menu = gtk::Menu::new();
                let mi_copy = gtk::MenuItem::with_label("Copy (Ctrl+Shift+C)");
                {
                    let v = vte.clone();
                    mi_copy.connect_activate(move |_| v.copy_clipboard_format(Format::Text));
                }
                menu.append(&mi_copy);

                let mi_paste = gtk::MenuItem::with_label("Paste (Ctrl+Shift+V)");
                {
                    let v = vte.clone();
                    mi_paste.connect_activate(move |_| v.paste_clipboard());
                }
                menu.append(&mi_paste);
                menu.append(&gtk::SeparatorMenuItem::new());

                let mi_sr = gtk::MenuItem::with_label("Split Right (Ctrl+Shift+E)");
                {
                    let (t, p) = (tw.clone(), pw.clone());
                    mi_sr.connect_activate(move |_| {
                        if let (Some(t), Some(p)) = (t.upgrade(), p.upgrade()) {
                            t.split_pane(&p, gtk::Orientation::Horizontal);
                        }
                    });
                }
                menu.append(&mi_sr);

                let mi_sd = gtk::MenuItem::with_label("Split Down (Ctrl+Shift+O)");
                {
                    let (t, p) = (tw.clone(), pw.clone());
                    mi_sd.connect_activate(move |_| {
                        if let (Some(t), Some(p)) = (t.upgrade(), p.upgrade()) {
                            t.split_pane(&p, gtk::Orientation::Vertical);
                        }
                    });
                }
                menu.append(&mi_sd);

                let mi_cl = gtk::MenuItem::with_label("Close Split (Ctrl+Shift+W)");
                {
                    let (t, p) = (tw.clone(), pw.clone());
                    mi_cl.connect_activate(move |_| {
                        if let (Some(t), Some(p)) = (t.upgrade(), p.upgrade()) {
                            t.close_pane(&p);
                        }
                    });
                }
                menu.append(&mi_cl);

                menu.show_all();
                menu.popup_at_pointer(Some(ev));
                glib::Propagation::Stop
            });
        }

        {
            let tw = Rc::downgrade(split_tab);
            let osc_buf = Rc::new(RefCell::new(String::new()));
            pane.vte.connect_commit(move |_, text, _| {
                let mut buf = osc_buf.borrow_mut();
                buf.push_str(text);
                while let Some(start) = buf.find("\x1b]7777;coil;") {
                    let rest = &buf[start + 12..];
                    if let Some(end) = rest.find('\x07') {
                        let target = rest[..end].trim().to_string();
                        buf.drain(..start + 12 + end + 1);
                        if !target.is_empty() {
                            if let Some(t) = tw.upgrade() {
                                let tw2 = Rc::downgrade(&t);
                                glib::idle_add_local_once(move || {
                                    if let Some(tab) = tw2.upgrade() {
                                        tab.trigger_osc(&target);
                                    }
                                });
                            }
                        }
                    } else {
                        break;
                    }
                }
                if buf.len() > 2048 {
                    let keep = buf.len() - 512;
                    buf.drain(..keep);
                }
            });
        }

        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
        let home = dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("/"));
        let work_dir = cwd.unwrap_or_else(|| home.to_str().unwrap_or("/"));
        let args: Vec<String> = match cmd {
            Some(c) => vec![shell, "-lc".to_string(), c.to_string()],
            None => vec![shell],
        };
        let argv: Vec<&Path> = args.iter().map(Path::new).collect();

        pane.vte.spawn_async(
            PtyFlags::DEFAULT,
            Some(work_dir),
            &argv,
            &[],
            glib::SpawnFlags::DEFAULT,
            Some(Box::new(|| {})),
            -1,
            gtk::gio::Cancellable::NONE,
            None,
        );
        pane
    }

    pub fn apply_preferences(&self) {
        let font_str = get_setting("font").unwrap_or_else(|| "Monospace 11".to_string());
        let desc = FontDescription::from_string(&font_str);
        self.vte.set_font(Some(&desc));

        let lines: i64 = get_setting("scrollback_lines")
            .and_then(|s| s.parse().ok())
            .unwrap_or(10000);
        self.vte.set_scrollback_lines(lines);

        let theme = get_setting("theme").unwrap_or_else(|| "Coil Dark".to_string());
        apply_vte_theme(&self.vte, &theme);
    }

    pub fn send_command(&self, text: &str) {
        let payload = format!("{}\n", text.trim_end_matches('\n'));
        self.vte.feed_child(payload.as_bytes());
        self.vte.grab_focus();
    }
}

pub struct SplitTab {
    pub container: gtk::Box,
    pub title_label: gtk::Label,
    pub custom_title: Cell<bool>,
    pub panes: RefCell<Vec<Rc<TerminalPane>>>,
    pub active_pane: RefCell<Option<Rc<TerminalPane>>>,
    on_exit: RefCell<Option<Box<dyn Fn(&Rc<SplitTab>)>>>,
    on_osc: RefCell<Option<Box<dyn Fn(&str)>>>,
}

impl SplitTab {
    pub fn new(
        title: &str,
        cmd: Option<&str>,
        on_exit: Box<dyn Fn(&Rc<SplitTab>)>,
        on_osc: Box<dyn Fn(&str)>,
    ) -> Rc<Self> {
        let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let title_label = gtk::Label::new(Some(title));

        let tab = Rc::new(Self {
            container,
            title_label,
            custom_title: Cell::new(false),
            panes: RefCell::new(Vec::new()),
            active_pane: RefCell::new(None),
            on_exit: RefCell::new(Some(on_exit)),
            on_osc: RefCell::new(Some(on_osc)),
        });

        let first = TerminalPane::new(&tab, cmd, None);
        tab.panes.borrow_mut().push(first.clone());
        *tab.active_pane.borrow_mut() = Some(first.clone());
        tab.container.pack_start(&first.frame, true, true, 0);
        tab.refresh_borders();
        tab
    }

    pub fn build_tab_header(self: &Rc<Self>, parent_win: &gtk::Window) -> gtk::Box {
        let tab_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let ebox = gtk::EventBox::new();
        ebox.add(&self.title_label);
        ebox.set_tooltip_text(Some("Double-click to rename tab"));

        {
            let tw = Rc::downgrade(self);
            let win = parent_win.clone();
            ebox.connect_button_press_event(move |_, ev| {
                if ev.event_type() == EventType::DoubleButtonPress {
                    if let Some(tab) = tw.upgrade() {
                        let dlg = gtk::Dialog::with_buttons(
                            Some("Rename Tab"),
                            Some(&win),
                            gtk::DialogFlags::MODAL,
                            &[("Cancel", gtk::ResponseType::Cancel), ("OK", gtk::ResponseType::Ok)],
                        );
                        dlg.set_default_size(340, 110);
                        let entry = gtk::Entry::new();
                        entry.set_text(&tab.title_label.text());
                        entry.set_hexpand(true);
                        entry.set_margin(12);
                        {
                            let d = dlg.clone();
                            entry.connect_activate(move |_| d.response(gtk::ResponseType::Ok));
                        }
                        dlg.content_area().add(&entry);
                        dlg.show_all();
                        entry.grab_focus();
                        if dlg.run() == gtk::ResponseType::Ok {
                            let name = entry.text().trim().to_string();
                            if !name.is_empty() {
                                tab.custom_title.set(true);
                                tab.title_label.set_text(&name);
                            } else {
                                tab.custom_title.set(false);
                            }
                        }
                        dlg.close();
                    }
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }

        let btn_close = gtk::Button::from_icon_name(Some("window-close-symbolic"), gtk::IconSize::Menu);
        btn_close.set_relief(gtk::ReliefStyle::None);
        {
            let tw = Rc::downgrade(self);
            btn_close.connect_clicked(move |_| {
                if let Some(tab) = tw.upgrade() {
                    if let Some(cb) = tab.on_exit.borrow().as_ref() {
                        cb(&tab);
                    }
                }
            });
        }

        tab_box.pack_start(&ebox, false, false, 0);
        tab_box.pack_start(&btn_close, false, false, 0);
        tab_box.show_all();
        tab_box
    }

    pub fn set_active_pane(&self, pane: &Rc<TerminalPane>) {
        *self.active_pane.borrow_mut() = Some(pane.clone());
        self.refresh_borders();
    }

    fn refresh_borders(&self) {
        let panes = self.panes.borrow();
        let multi = panes.len() > 1;
        let active_ptr = self.active_pane.borrow().as_ref().map(Rc::as_ptr);
        for p in panes.iter() {
            let ctx = p.frame.style_context();
            if multi && active_ptr == Some(Rc::as_ptr(p)) {
                ctx.add_class("suggested-action");
            } else {
                ctx.remove_class("suggested-action");
            }
        }
    }

    pub fn on_pane_title(&self, pane: &Rc<TerminalPane>, raw_title: &str) {
        if self.custom_title.get() || raw_title.is_empty() {
            return;
        }
        let is_active = self
            .active_pane
            .borrow()
            .as_ref()
            .map(|p| Rc::ptr_eq(p, pane))
            .unwrap_or(false);
        if !is_active {
            return;
        }
        let first = raw_title.split(':').next().unwrap_or(raw_title).trim();
        let mut clean = if first.is_empty() {
            raw_title.trim().to_string()
        } else {
            first.to_string()
        };
        if clean.chars().count() > 28 {
            clean = format!("{}...", clean.chars().take(25).collect::<String>());
        }
        self.title_label.set_text(&clean);
    }

    pub fn split_pane(self: &Rc<Self>, target: &Rc<TerminalPane>, orientation: gtk::Orientation) {
        let Some(parent) = target.frame.parent() else { return };
        let new_pane = TerminalPane::new(self, None, None);
        self.panes.borrow_mut().push(new_pane.clone());

        let paned = gtk::Paned::new(orientation);
        if let Ok(pp) = parent.clone().downcast::<gtk::Paned>() {
            let is_first = pp.child1().map(|c| c == target.frame).unwrap_or(false);
            let alloc = target.frame.allocation();
            pp.remove(&target.frame);
            paned.pack1(&target.frame, true, false);
            paned.pack2(&new_pane.frame, true, false);
            if is_first {
                pp.pack1(&paned, true, false);
            } else {
                pp.pack2(&paned, true, false);
            }
            let pos = if orientation == gtk::Orientation::Horizontal {
                alloc.width() / 2
            } else {
                alloc.height() / 2
            };
            paned.set_position(pos.max(80));
        } else {
            let alloc = self.container.allocation();
            self.container.remove(&target.frame);
            paned.pack1(&target.frame, true, false);
            paned.pack2(&new_pane.frame, true, false);
            self.container.pack_start(&paned, true, true, 0);
            let pos = if orientation == gtk::Orientation::Horizontal {
                alloc.width() / 2
            } else {
                alloc.height() / 2
            };
            paned.set_position(pos.max(80));
        }

        self.container.show_all();
        self.set_active_pane(&new_pane);
        new_pane.vte.grab_focus();
    }

    pub fn close_pane(self: &Rc<Self>, target: &Rc<TerminalPane>) {
        let empty = {
            let mut panes = self.panes.borrow_mut();
            let Some(idx) = panes.iter().position(|p| Rc::ptr_eq(p, target)) else { return };
            panes.remove(idx);
            panes.is_empty()
        };
        if empty {
            if let Some(cb) = self.on_exit.borrow().as_ref() {
                cb(self);
            }
            return;
        }
        if let Some(parent) = target.frame.parent() {
            if let Ok(pp) = parent.downcast::<gtk::Paned>() {
                let c1 = pp.child1();
                let c2 = pp.child2();
                let sib = if c1.as_ref() == Some(target.frame.upcast_ref()) { c2 } else { c1 };
                pp.remove(&target.frame);
                if let Some(ref s) = sib {
                    pp.remove(s);
                }
                if let Some(gp) = pp.parent() {
                    if let Ok(gpp) = gp.clone().downcast::<gtk::Paned>() {
                        let is_first = gpp.child1().map(|c| c == pp).unwrap_or(false);
                        gpp.remove(&pp);
                        if let Some(s) = sib {
                            if is_first {
                                gpp.pack1(&s, true, false);
                            } else {
                                gpp.pack2(&s, true, false);
                            }
                        }
                    } else {
                        self.container.remove(&pp);
                        if let Some(s) = sib {
                            self.container.pack_start(&s, true, true, 0);
                        }
                    }
                }
            }
        }
        let next = self.panes.borrow().last().cloned();
        if let Some(ref n) = next {
            *self.active_pane.borrow_mut() = Some(n.clone());
            self.refresh_borders();
            self.container.show_all();
            n.vte.grab_focus();
        }
    }

    pub fn apply_preferences(&self) {
        for p in self.panes.borrow().iter() {
            p.apply_preferences();
        }
    }

    pub fn send_command(&self, text: &str) {
        if let Some(ref p) = *self.active_pane.borrow() {
            p.send_command(text);
        }
    }

    pub fn broadcast_command(&self, text: &str) {
        for p in self.panes.borrow().iter() {
            p.send_command(text);
        }
    }

    pub fn trigger_osc(&self, name: &str) {
        if let Some(cb) = self.on_osc.borrow().as_ref() {
            cb(name);
        }
    }

    pub fn focus_active(&self) {
        let pane = self.active_pane.borrow().clone();
        if let Some(p) = pane {
            p.vte.grab_focus();
        }
    }
}
