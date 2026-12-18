use crate::db::{export_json_file, import_json_file, 
    delete_oneliner, delete_recipe, get_oneliners, get_recipes, get_setting, oneliner_exists,
    recipe_exists, recipes_using, save_oneliner, save_recipe, save_setting,
};
use crate::sshconfig::{add_host, delete_host, parse_ssh_config, update_host, SshHost};
use crate::themes::THEMES;
use gtk::prelude::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

fn make_view_header(title: &str, on_back: Rc<dyn Fn()>) -> gtk::Box {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    bar.set_margin_bottom(6);

    let btn_back = gtk::Button::with_label("← Back to Terminal");
    btn_back.connect_clicked(move |_| on_back());
    bar.pack_start(&btn_back, false, false, 0);

    let lbl = gtk::Label::new(None);
    lbl.set_markup(&format!("<b><big>{}</big></b>", gtk::glib::markup_escape_text(title)));
    bar.pack_start(&lbl, false, false, 8);

    bar
}

pub fn build_settings_view(
    parent_win: &gtk::Window,
    on_back: Rc<dyn Fn()>,
    on_applied: Rc<dyn Fn()>,
    on_library_changed: Rc<dyn Fn()>,
) -> (gtk::Box, Rc<dyn Fn()>) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
    root.set_border_width(16);
    root.pack_start(&make_view_header("Settings", on_back.clone()), false, false, 0);

    let term_frame = gtk::Frame::new(Some("Terminal"));
    let tgrid = gtk::Grid::new();
    tgrid.set_row_spacing(10);
    tgrid.set_column_spacing(10);
    tgrid.set_border_width(12);
    term_frame.add(&tgrid);
    root.pack_start(&term_frame, false, false, 0);

    tgrid.attach(&gtk::Label::builder().label("Font:").xalign(0.0).build(), 0, 0, 1, 1);
    let entry_font = gtk::Entry::builder().hexpand(true).build();
    tgrid.attach(&entry_font, 1, 0, 1, 1);

    tgrid.attach(&gtk::Label::builder().label("Scrollback Lines:").xalign(0.0).build(), 0, 1, 1, 1);
    let entry_scroll = gtk::Entry::builder().hexpand(true).build();
    tgrid.attach(&entry_scroll, 1, 1, 1, 1);

    tgrid.attach(&gtk::Label::builder().label("Color Theme:").xalign(0.0).build(), 0, 2, 1, 1);
    let combo_theme = gtk::ComboBoxText::builder().hexpand(true).build();
    for t in THEMES {
        combo_theme.append_text(t.name);
    }
    tgrid.attach(&combo_theme, 1, 2, 1, 1);

    let dd_frame = gtk::Frame::new(Some("Drop-Down Visor Mode (X11 / coil --toggle)"));
    let dgrid = gtk::Grid::new();
    dgrid.set_row_spacing(10);
    dgrid.set_column_spacing(10);
    dgrid.set_border_width(12);
    dd_frame.add(&dgrid);
    root.pack_start(&dd_frame, false, false, 0);

    let chk_dd = gtk::CheckButton::with_label("Enable top-of-screen Drop-Down visor mode");
    dgrid.attach(&chk_dd, 0, 0, 2, 1);

    dgrid.attach(&gtk::Label::builder().label("Height (%):").xalign(0.0).build(), 0, 1, 1, 1);
    let entry_dd_h = gtk::Entry::builder().hexpand(true).build();
    dgrid.attach(&entry_dd_h, 1, 1, 1, 1);

    dgrid.attach(&gtk::Label::builder().label("Toggle Hotkey (X11):").xalign(0.0).build(), 0, 2, 1, 1);
    let entry_dd_hk = gtk::Entry::builder().hexpand(true).placeholder_text("F12, Ctrl+grave, Alt+space...").build();
    dgrid.attach(&entry_dd_hk, 1, 2, 1, 1);

    let boot_frame = gtk::Frame::new(Some("Bootstrap Pre-Script"));
    let bgrid = gtk::Grid::new();
    bgrid.set_row_spacing(10);
    bgrid.set_column_spacing(10);
    bgrid.set_border_width(12);
    boot_frame.add(&bgrid);
    root.pack_start(&boot_frame, false, false, 0);

    let chk_boot = gtk::CheckButton::with_label("Enable Bootstrap injection");
    bgrid.attach(&chk_boot, 0, 0, 2, 1);

    bgrid.attach(&gtk::Label::builder().label("Script:").xalign(0.0).build(), 0, 1, 1, 1);
    let combo_boot = gtk::ComboBoxText::builder().hexpand(true).build();
    bgrid.attach(&combo_boot, 1, 1, 1, 1);

    let chk_smart =
        gtk::CheckButton::with_label("Smart Mode (only inject when command uses $ENV_VARS)");
    bgrid.attach(&chk_smart, 0, 2, 2, 1);

    let lib_frame = gtk::Frame::new(Some("Playbook Library (JSON)"));
    let lbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    lbox.set_border_width(12);
    let btn_imp = gtk::Button::with_label("Import Library (JSON)...");
    let btn_exp = gtk::Button::with_label("Export Library (JSON)...");
    lbox.pack_start(&btn_imp, false, false, 0);
    lbox.pack_start(&btn_exp, false, false, 0);
    lib_frame.add(&lbox);
    root.pack_start(&lib_frame, false, false, 0);

    {
        let (w, chg) = (parent_win.clone(), on_library_changed.clone());
        btn_imp.connect_clicked(move |_| {
            let dlg = gtk::FileChooserDialog::with_buttons(
                Some("Import Library"),
                Some(&w),
                gtk::FileChooserAction::Open,
                &[("Cancel", gtk::ResponseType::Cancel), ("Open", gtk::ResponseType::Ok)],
            );
            if dlg.run() == gtk::ResponseType::Ok {
                if let Some(path) = dlg.filename() {
                    if let Ok((_, skipped)) = import_json_file(&path, false) {
                        if skipped > 0 {
                            let q = gtk::MessageDialog::new(
                                Some(&w),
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
                        chg();
                    }
                }
            }
            dlg.close();
        });
    }
    {
        let w = parent_win.clone();
        btn_exp.connect_clicked(move |_| {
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

    let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let btn_save = gtk::Button::with_label("Save & Apply");
    btn_save.style_context().add_class("suggested-action");
    btn_box.pack_end(&btn_save, false, false, 0);
    root.pack_end(&btn_box, false, false, 0);

    let refresh: Rc<dyn Fn()> = {
        let ef = entry_font.clone();
        let es = entry_scroll.clone();
        let ct = combo_theme.clone();
        let cdd = chk_dd.clone();
        let edh = entry_dd_h.clone();
        let edhk = entry_dd_hk.clone();
        let cb = chk_boot.clone();
        let cmb = combo_boot.clone();
        let cs = chk_smart.clone();
        Rc::new(move || {
            ef.set_text(&get_setting("font").unwrap_or_else(|| "Monospace 11".to_string()));
            es.set_text(&get_setting("scrollback_lines").unwrap_or_else(|| "10000".to_string()));
            let saved_theme = get_setting("theme").unwrap_or_else(|| "Coil Dark".to_string());
            for (idx, t) in THEMES.iter().enumerate() {
                if t.name == saved_theme {
                    ct.set_active(Some(idx as u32));
                    break;
                }
            }
            cdd.set_active(get_setting("dropdown_mode").as_deref() == Some("true"));
            edh.set_text(&get_setting("dropdown_height").unwrap_or_else(|| "50".to_string()));
            edhk.set_text(&get_setting("dropdown_hotkey").unwrap_or_else(|| "F12".to_string()));
            cb.set_active(get_setting("bootstrap_enabled").as_deref() == Some("true"));
            cs.set_active(get_setting("bootstrap_smart").as_deref().unwrap_or("true") == "true");

            cmb.remove_all();
            cmb.append_text("");
            let saved_boot = get_setting("bootstrap_script").unwrap_or_default();
            let mut active_idx = 0u32;
            for (i, ol) in get_oneliners().iter().enumerate() {
                cmb.append_text(&ol.name);
                if ol.name == saved_boot {
                    active_idx = (i + 1) as u32;
                }
            }
            cmb.set_active(Some(active_idx));
        })
    };

    btn_save.connect_clicked(move |_| {
        let font = entry_font.text().trim().to_string();
        save_setting("font", if font.is_empty() { "Monospace 11" } else { &font });
        let scroll = entry_scroll.text().trim().to_string();
        save_setting("scrollback_lines", if scroll.is_empty() { "10000" } else { &scroll });
        let theme = combo_theme.active_text().map(|s| s.to_string()).unwrap_or_else(|| "Coil Dark".to_string());
        save_setting("theme", &theme);
        save_setting("dropdown_mode", if chk_dd.is_active() { "true" } else { "false" });
        let ddh = entry_dd_h.text().trim().to_string();
        save_setting("dropdown_height", if ddh.is_empty() { "50" } else { &ddh });
        let ddhk = entry_dd_hk.text().trim().to_string();
        save_setting("dropdown_hotkey", if ddhk.is_empty() { "F12" } else { &ddhk });
        save_setting("bootstrap_enabled", if chk_boot.is_active() { "true" } else { "false" });
        let bscript = combo_boot.active_text().map(|s| s.to_string()).unwrap_or_default();
        save_setting("bootstrap_script", &bscript);
        save_setting("bootstrap_smart", if chk_smart.is_active() { "true" } else { "false" });

        on_applied();
        on_back();
    });

    refresh();
    (root, refresh)
}

fn run_host_dialog(parent: &gtk::Window, host: Option<&SshHost>) -> bool {
    let dlg = gtk::Dialog::with_buttons(
        Some(if host.is_some() { "Edit SSH Host" } else { "Add SSH Host" }),
        Some(parent),
        gtk::DialogFlags::MODAL,
        &[("Cancel", gtk::ResponseType::Cancel), ("Save", gtk::ResponseType::Ok)],
    );
    dlg.set_default_size(460, 500);

    let grid = gtk::Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(10);
    grid.set_border_width(14);

    let keys = [
        ("Host:", "Host"),
        ("HostName:", "HostName"),
        ("User:", "User"),
        ("Port:", "Port"),
        ("IdentityFile:", "IdentityFile"),
        ("ProxyJump:", "ProxyJump"),
        ("ControlMaster:", "ControlMaster"),
        ("ControlPath:", "ControlPath"),
        ("ControlPersist:", "ControlPersist"),
        ("ServerAliveInterval:", "ServerAliveInterval"),
        ("RemoteCommand:", "RemoteCommand"),
    ];

    let mut entries: HashMap<&'static str, gtk::Entry> = HashMap::new();
    let mut orig_vals: HashMap<&'static str, String> = HashMap::new();

    for (i, (label, key)) in keys.iter().enumerate() {
        let lbl = gtk::Label::builder().label(*label).xalign(0.0).build();
        let entry = gtk::Entry::builder().hexpand(true).build();
        let val = if *key == "Host" {
            host.map(|h| h.host.clone()).unwrap_or_default()
        } else {
            host.and_then(|h| h.get_opt(key)).unwrap_or("").to_string()
        };
        entry.set_text(&val);
        if *key == "Port" {
            entry.set_placeholder_text(Some("22"));
        }
        grid.attach(&lbl, 0, i as i32, 1, 1);
        grid.attach(&entry, 1, i as i32, 1, 1);
        entries.insert(key, entry);
        orig_vals.insert(key, val);
    }

    dlg.content_area().add(&grid);
    dlg.show_all();

    let mut saved = false;
    loop {
        if dlg.run() != gtk::ResponseType::Ok {
            break;
        }
        let host_name = entries["Host"].text().trim().to_string();
        if host_name.is_empty() {
            continue;
        }
        let res = if let Some(h) = host {
            let mut changes = HashMap::new();
            for (_, key) in &keys {
                if *key == "Host" {
                    continue;
                }
                let old = orig_vals.get(key).cloned().unwrap_or_default();
                let new = entries[key].text().trim().to_string();
                if new != old {
                    changes.insert(key.to_string(), (old, new));
                }
            }
            update_host(&h.host, &host_name, &changes)
        } else {
            let opts: Vec<(String, String)> = keys
                .iter()
                .filter(|(_, k)| *k != "Host")
                .filter_map(|(_, k)| {
                    let v = entries[k].text().trim().to_string();
                    if v.is_empty() { None } else { Some((k.to_string(), v)) }
                })
                .collect();
            add_host(&host_name, &opts)
        };

        match res {
            Ok(()) => {
                saved = true;
                break;
            }
            Err(e) => {
                let err = gtk::MessageDialog::new(
                    Some(&dlg),
                    gtk::DialogFlags::MODAL,
                    gtk::MessageType::Error,
                    gtk::ButtonsType::Ok,
                    &format!("Failed to save ~/.ssh/config:\n{e}"),
                );
                err.run();
                err.close();
            }
        }
    }
    dlg.close();
    saved
}

pub fn build_ssh_view(
    parent_win: &gtk::Window,
    on_back: Rc<dyn Fn()>,
    on_changed: Rc<dyn Fn()>,
) -> (gtk::Box, Rc<dyn Fn()>) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.set_border_width(16);
    root.pack_start(&make_view_header("SSH Config Manager (~/.ssh/config)", on_back), false, false, 0);

    let store = gtk::ListStore::new(&[String::static_type(), String::static_type(), String::static_type()]);
    let tree = gtk::TreeView::with_model(&store);
    for (idx, title) in ["Host", "HostName", "User"].iter().enumerate() {
        let col = gtk::TreeViewColumn::new();
        col.set_title(title);
        col.set_resizable(true);
        let cell = gtk::CellRendererText::new();
        gtk::prelude::TreeViewColumnExt::pack_start(&col, &cell, true);
        gtk::prelude::TreeViewColumnExt::add_attribute(&col, &cell, "text", idx as i32);
        tree.append_column(&col);
    }

    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_vexpand(true);
    scroll.add(&tree);
    root.pack_start(&scroll, true, true, 0);

    let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let btn_add = gtk::Button::with_label("+ Add Host");
    btn_add.style_context().add_class("suggested-action");
    let btn_edit = gtk::Button::with_label("Edit");
    let btn_del = gtk::Button::with_label("Delete");
    btn_del.style_context().add_class("destructive-action");
    btn_box.pack_start(&btn_add, false, false, 0);
    btn_box.pack_start(&btn_edit, false, false, 0);
    btn_box.pack_start(&btn_del, false, false, 0);
    root.pack_start(&btn_box, false, false, 0);

    let refresh: Rc<dyn Fn()> = {
        let st = store.clone();
        Rc::new(move || {
            st.clear();
            for h in parse_ssh_config() {
                let iter = st.append();
                st.set(&iter, &[
                    (0, &h.host),
                    (1, &h.get_opt("HostName").unwrap_or("")),
                    (2, &h.get_opt("User").unwrap_or("")),
                ]);
            }
        })
    };

    {
        let win = parent_win.clone();
        let ref_fn = refresh.clone();
        let chg_fn = on_changed.clone();
        btn_add.connect_clicked(move |_| {
            if run_host_dialog(&win, None) {
                ref_fn();
                chg_fn();
            }
        });
    }

    let edit_action = {
        let tr = tree.clone();
        let win = parent_win.clone();
        let ref_fn = refresh.clone();
        let chg_fn = on_changed.clone();
        Rc::new(move || {
            if let Some((model, iter)) = tr.selection().selected() {
                if let Ok(Some(name)) = model.value(&iter, 0).get::<Option<String>>() {
                    let hosts = parse_ssh_config();
                    if let Some(h) = hosts.iter().find(|x| x.host == name) {
                        if run_host_dialog(&win, Some(h)) {
                            ref_fn();
                            chg_fn();
                        }
                    }
                }
            }
        })
    };

    {
        let ed = edit_action.clone();
        btn_edit.connect_clicked(move |_| ed());
    }
    {
        let ed = edit_action;
        tree.connect_row_activated(move |_, _, _| ed());
    }

    {
        let tr = tree.clone();
        let win = parent_win.clone();
        let ref_fn = refresh.clone();
        let chg_fn = on_changed.clone();
        btn_del.connect_clicked(move |_| {
            if let Some((model, iter)) = tr.selection().selected() {
                if let Ok(Some(name)) = model.value(&iter, 0).get::<Option<String>>() {
                    let q = gtk::MessageDialog::new(
                        Some(&win),
                        gtk::DialogFlags::MODAL,
                        gtk::MessageType::Question,
                        gtk::ButtonsType::YesNo,
                        &format!("Delete Host '{name}' from ~/.ssh/config?"),
                    );
                    if q.run() == gtk::ResponseType::Yes {
                        let _ = delete_host(&name);
                        ref_fn();
                        chg_fn();
                    }
                    q.close();
                }
            }
        });
    }

    refresh();
    (root, refresh)
}

fn run_oneliner_dialog(
    parent: &gtk::Window,
    existing: Option<(&str, &str, &str, &str)>,
) -> bool {
    let orig_name = existing.map(|e| e.0.to_string());
    let dlg = gtk::Dialog::with_buttons(
        Some(if existing.is_some() { "Edit One-Liner" } else { "Add One-Liner" }),
        Some(parent),
        gtk::DialogFlags::MODAL,
        &[("Cancel", gtk::ResponseType::Cancel), ("Save", gtk::ResponseType::Ok)],
    );
    dlg.set_default_size(760, 440);

    let grid = gtk::Grid::new();
    grid.set_row_spacing(10);
    grid.set_column_spacing(10);
    grid.set_border_width(14);

    let entry_name = gtk::Entry::builder().hexpand(true).build();
    let tv_cmd = gtk::TextView::builder()
        .hexpand(true)
        .vexpand(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .build();
    let cmd_scroll = gtk::ScrolledWindow::builder()
        .min_content_height(200)
        .hexpand(true)
        .vexpand(true)
        .build();
    cmd_scroll.add(&tv_cmd);

    let entry_cat = gtk::Entry::builder().hexpand(true).build();
    let entry_desc = gtk::Entry::builder()
        .hexpand(true)
        .placeholder_text("Usage, args, notes...")
        .build();

    if let Some((n, c, cat, d)) = existing {
        entry_name.set_text(n);
        if let Some(buf) = tv_cmd.buffer() {
            buf.set_text(c);
        }
        entry_cat.set_text(cat);
        entry_desc.set_text(d);
    }

    grid.attach(&gtk::Label::builder().label("Name:").xalign(0.0).build(), 0, 0, 1, 1);
    grid.attach(&entry_name, 1, 0, 1, 1);
    grid.attach(&gtk::Label::builder().label("Command:").xalign(0.0).build(), 0, 1, 1, 1);
    grid.attach(&cmd_scroll, 1, 1, 1, 1);
    grid.attach(&gtk::Label::builder().label("Category:").xalign(0.0).build(), 0, 2, 1, 1);
    grid.attach(&entry_cat, 1, 2, 1, 1);
    grid.attach(&gtk::Label::builder().label("Description:").xalign(0.0).build(), 0, 3, 1, 1);
    grid.attach(&entry_desc, 1, 3, 1, 1);

    dlg.content_area().add(&grid);
    dlg.show_all();

    let mut saved = false;
    loop {
        if dlg.run() != gtk::ResponseType::Ok {
            break;
        }
        let name = entry_name.text().trim().to_string();
        let cmd = tv_cmd
            .buffer()
            .and_then(|b| b.text(&b.start_iter(), &b.end_iter(), false)).map(|t| t.trim().to_string())
            .unwrap_or_default();
        let cat = entry_cat.text().trim().to_string();
        let desc = entry_desc.text().trim().to_string();

        if name.is_empty() || cmd.is_empty() {
            let err = gtk::MessageDialog::new(
                Some(&dlg),
                gtk::DialogFlags::MODAL,
                gtk::MessageType::Error,
                gtk::ButtonsType::Ok,
                "Name and command are both required.",
            );
            err.run();
            err.close();
            continue;
        }

        let mut overwrite = false;
        if orig_name.is_none() && oneliner_exists(&name) {
            let q = gtk::MessageDialog::new(
                Some(&dlg),
                gtk::DialogFlags::MODAL,
                gtk::MessageType::Question,
                gtk::ButtonsType::YesNo,
                &format!("A one-liner named '{name}' already exists. Replace it?"),
            );
            let yes = q.run() == gtk::ResponseType::Yes;
            q.close();
            if !yes {
                continue;
            }
            overwrite = true;
        }

        match save_oneliner(&name, &cmd, &cat, &desc, orig_name.as_deref(), overwrite) {
            Ok(()) => {
                saved = true;
                break;
            }
            Err(e) => {
                let err = gtk::MessageDialog::new(
                    Some(&dlg),
                    gtk::DialogFlags::MODAL,
                    gtk::MessageType::Error,
                    gtk::ButtonsType::Ok,
                    &e,
                );
                err.run();
                err.close();
            }
        }
    }
    dlg.close();
    saved
}

pub fn build_oneliners_view(
    parent_win: &gtk::Window,
    on_back: Rc<dyn Fn()>,
    on_changed: Rc<dyn Fn()>,
) -> (gtk::Box, Rc<dyn Fn()>) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.set_border_width(16);
    root.pack_start(&make_view_header("Manage One-Liners", on_back), false, false, 0);

    let search = gtk::SearchEntry::builder()
        .placeholder_text("Filter one-liners by name, category, or description...")
        .build();
    root.pack_start(&search, false, false, 0);

    let store = gtk::ListStore::new(&[
        String::static_type(),
        String::static_type(),
        String::static_type(),
    ]);
    let tree = gtk::TreeView::with_model(&store);
    for (idx, (title, min_w, expand)) in [("Name", 200, false), ("Category", 140, false), ("Description", 240, true)]
        .iter()
        .enumerate()
    {
        let col = gtk::TreeViewColumn::new();
        col.set_title(title);
        col.set_resizable(true);
        col.set_min_width(*min_w);
        col.set_expand(*expand);
        let cell = gtk::CellRendererText::new();
        gtk::prelude::TreeViewColumnExt::pack_start(&col, &cell, true);
        gtk::prelude::TreeViewColumnExt::add_attribute(&col, &cell, "text", idx as i32);
        tree.append_column(&col);
    }

    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_vexpand(true);
    scroll.add(&tree);
    root.pack_start(&scroll, true, true, 0);

    let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let btn_add = gtk::Button::with_label("+ Add One-Liner");
    btn_add.style_context().add_class("suggested-action");
    let btn_edit = gtk::Button::with_label("Edit");
    let btn_del = gtk::Button::with_label("Delete");
    btn_del.style_context().add_class("destructive-action");
    btn_box.pack_start(&btn_add, false, false, 0);
    btn_box.pack_start(&btn_edit, false, false, 0);
    btn_box.pack_start(&btn_del, false, false, 0);
    root.pack_start(&btn_box, false, false, 0);

    let refresh: Rc<dyn Fn()> = {
        let st = store.clone();
        let se = search.clone();
        Rc::new(move || {
            let q = se.text().trim().to_lowercase();
            st.clear();
            for ol in get_oneliners() {
                let cat = if ol.category.trim().is_empty() {
                    "Uncategorized"
                } else {
                    ol.category.trim()
                };
                if !q.is_empty()
                    && !ol.name.to_lowercase().contains(&q)
                    && !cat.to_lowercase().contains(&q)
                    && !ol.description.to_lowercase().contains(&q)
                {
                    continue;
                }
                let iter = st.append();
                st.set(&iter, &[(0, &ol.name), (1, &cat), (2, &ol.description)]);
            }
        })
    };

    {
        let ref_fn = refresh.clone();
        search.connect_changed(move |_| ref_fn());
    }
    {
        let win = parent_win.clone();
        let ref_fn = refresh.clone();
        let chg_fn = on_changed.clone();
        btn_add.connect_clicked(move |_| {
            if run_oneliner_dialog(&win, None) {
                ref_fn();
                chg_fn();
            }
        });
    }

    let edit_action = {
        let tr = tree.clone();
        let win = parent_win.clone();
        let ref_fn = refresh.clone();
        let chg_fn = on_changed.clone();
        Rc::new(move || {
            if let Some((model, iter)) = tr.selection().selected() {
                if let Ok(Some(name)) = model.value(&iter, 0).get::<Option<String>>() {
                    if let Some(ol) = get_oneliners().into_iter().find(|x| x.name == name) {
                        if run_oneliner_dialog(
                            &win,
                            Some((&ol.name, &ol.command, &ol.category, &ol.description)),
                        ) {
                            ref_fn();
                            chg_fn();
                        }
                    }
                }
            }
        })
    };

    {
        let ed = edit_action.clone();
        btn_edit.connect_clicked(move |_| ed());
    }
    {
        let ed = edit_action;
        tree.connect_row_activated(move |_, _, _| ed());
    }

    {
        let tr = tree.clone();
        let win = parent_win.clone();
        let ref_fn = refresh.clone();
        let chg_fn = on_changed.clone();
        btn_del.connect_clicked(move |_| {
            if let Some((model, iter)) = tr.selection().selected() {
                if let Ok(Some(name)) = model.value(&iter, 0).get::<Option<String>>() {
                    let users = recipes_using(&name);
                    let extra = if users.is_empty() {
                        String::new()
                    } else {
                        format!("\n\nUsed in recipes: {}", users.join(", "))
                    };
                    let q = gtk::MessageDialog::new(
                        Some(&win),
                        gtk::DialogFlags::MODAL,
                        gtk::MessageType::Question,
                        gtk::ButtonsType::YesNo,
                        &format!("Delete one-liner '{name}'?{extra}"),
                    );
                    if q.run() == gtk::ResponseType::Yes {
                        delete_oneliner(&name);
                        ref_fn();
                        chg_fn();
                    }
                    q.close();
                }
            }
        });
    }

    refresh();
    (root, refresh)
}
fn run_recipe_dialog(
    parent: &gtk::Window,
    existing: Option<(&str, &[String])>,
) -> bool {
    let orig_name = existing.map(|e| e.0.to_string());
    let dlg = gtk::Dialog::with_buttons(
        Some(if existing.is_some() { "Edit Recipe" } else { "Add Recipe" }),
        Some(parent),
        gtk::DialogFlags::MODAL,
        &[("Cancel", gtk::ResponseType::Cancel), ("Save", gtk::ResponseType::Ok)],
    );
    dlg.set_default_size(560, 450);

    let area = dlg.content_area();
    area.set_spacing(10);
    area.set_border_width(14);

    let name_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    name_box.pack_start(&gtk::Label::new(Some("Recipe Name:")), false, false, 0);
    let entry_name = gtk::Entry::builder().hexpand(true).build();
    if let Some((n, _)) = existing {
        entry_name.set_text(n);
    }
    name_box.pack_start(&entry_name, true, true, 0);
    area.pack_start(&name_box, false, false, 0);

    let cols = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    area.pack_start(&cols, true, true, 0);

    let avail_store = gtk::ListStore::new(&[String::static_type()]);
    let avail_tree = gtk::TreeView::with_model(&avail_store);
    let c1 = gtk::TreeViewColumn::new();
    c1.set_title("Available One-Liners");
    let r1 = gtk::CellRendererText::new();
    gtk::prelude::TreeViewColumnExt::pack_start(&c1, &r1, true);
    gtk::prelude::TreeViewColumnExt::add_attribute(&c1, &r1, "text", 0);
    avail_tree.append_column(&c1);
    let s1 = gtk::ScrolledWindow::builder().hexpand(true).vexpand(true).build();
    s1.add(&avail_tree);
    cols.pack_start(&s1, true, true, 0);

    let mid = gtk::Box::new(gtk::Orientation::Vertical, 6);
    mid.set_valign(gtk::Align::Center);
    let btn_add = gtk::Button::with_label("→");
    let btn_rem = gtk::Button::with_label("←");
    mid.pack_start(&btn_add, false, false, 0);
    mid.pack_start(&btn_rem, false, false, 0);
    cols.pack_start(&mid, false, false, 0);

    let right = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let rec_store = gtk::ListStore::new(&[String::static_type()]);
    let rec_tree = gtk::TreeView::with_model(&rec_store);
    let c2 = gtk::TreeViewColumn::new();
    c2.set_title("Steps in Recipe (Ordered)");
    let r2 = gtk::CellRendererText::new();
    gtk::prelude::TreeViewColumnExt::pack_start(&c2, &r2, true);
    gtk::prelude::TreeViewColumnExt::add_attribute(&c2, &r2, "text", 0);
    rec_tree.append_column(&c2);
    let s2 = gtk::ScrolledWindow::builder().hexpand(true).vexpand(true).build();
    s2.add(&rec_tree);
    right.pack_start(&s2, true, true, 0);

    let ud = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let btn_up = gtk::Button::with_label("↑ Move Up");
    let btn_dn = gtk::Button::with_label("↓ Move Down");
    ud.pack_start(&btn_up, true, true, 0);
    ud.pack_start(&btn_dn, true, true, 0);
    right.pack_start(&ud, false, false, 0);
    cols.pack_start(&right, true, true, 0);
    let in_recipe: Vec<String> = existing.map(|e| e.1.to_vec()).unwrap_or_default();
    let in_set: HashSet<String> = in_recipe.iter().cloned().collect();
    for n in &in_recipe {
        let it = rec_store.append();
        rec_store.set(&it, &[(0, n)]);
    }
    for ol in get_oneliners() {
        if !in_set.contains(&ol.name) {
            let it = avail_store.append();
            avail_store.set(&it, &[(0, &ol.name)]);
        }
    }

    {
        let (at, ast, rst) = (avail_tree.clone(), avail_store.clone(), rec_store.clone());
        btn_add.connect_clicked(move |_| {
            if let Some((_, iter)) = at.selection().selected() {
                if let Ok(Some(n)) = ast.value(&iter, 0).get::<Option<String>>() {
                    let new_it = rst.append();
                    rst.set(&new_it, &[(0, &n)]);
                    ast.remove(&iter);
                }
            }
        });
    }
    {
        let (rt, ast, rst) = (rec_tree.clone(), avail_store.clone(), rec_store.clone());
        btn_rem.connect_clicked(move |_| {
            if let Some((_, iter)) = rt.selection().selected() {
                if let Ok(Some(n)) = rst.value(&iter, 0).get::<Option<String>>() {
                    let new_it = ast.append();
                    ast.set(&new_it, &[(0, &n)]);
                    rst.remove(&iter);
                }
            }
        });
    }
    {
        let (rt, rst) = (rec_tree.clone(), rec_store.clone());
        btn_up.connect_clicked(move |_| {
            if let Some((_, iter)) = rt.selection().selected() {
                let prev = iter.clone();
                if rst.iter_previous(&prev) {
                    rst.swap(&iter, &prev);
                }
            }
        });
    }
    {
        let (rt, rst) = (rec_tree.clone(), rec_store.clone());
        btn_dn.connect_clicked(move |_| {
            if let Some((_, iter)) = rt.selection().selected() {
                let next = iter.clone();
                if rst.iter_next(&next) {
                    rst.swap(&iter, &next);
                }
            }
        });
    }

    dlg.show_all();
    let mut saved = false;
    while dlg.run() == gtk::ResponseType::Ok {
        let name = entry_name.text().trim().to_string();
        if name.is_empty() {
            let err = gtk::MessageDialog::new(Some(&dlg), gtk::DialogFlags::MODAL, gtk::MessageType::Error, gtk::ButtonsType::Ok, "Recipe name is required.");
            err.run();
            err.close();
            continue;
        }
        let mut steps = Vec::new();
        if let Some(it) = rec_store.iter_first() {
            loop {
                if let Ok(Some(s)) = rec_store.value(&it, 0).get::<Option<String>>() {
                    steps.push(s);
                }
                if !rec_store.iter_next(&it) {
                    break;
                }
            }
        }
        let mut overwrite = false;
        if orig_name.is_none() && recipe_exists(&name) {
            let q = gtk::MessageDialog::new(Some(&dlg), gtk::DialogFlags::MODAL, gtk::MessageType::Question, gtk::ButtonsType::YesNo, &format!("A recipe named '{name}' already exists. Replace it?"));
            let yes = q.run() == gtk::ResponseType::Yes;
            q.close();
            if !yes {
                continue;
            }
            overwrite = true;
        }
        match save_recipe(&name, &steps, orig_name.as_deref(), overwrite) {
            Ok(()) => { saved = true; break; }
            Err(e) => {
                let err = gtk::MessageDialog::new(Some(&dlg), gtk::DialogFlags::MODAL, gtk::MessageType::Error, gtk::ButtonsType::Ok, &e);
                err.run();
                err.close();
            }
        }
    }
    dlg.close();
    saved
}
pub fn build_recipes_view(
    parent_win: &gtk::Window,
    on_back: Rc<dyn Fn()>,
    on_changed: Rc<dyn Fn()>,
) -> (gtk::Box, Rc<dyn Fn()>) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 10);
    root.set_border_width(16);
    root.pack_start(&make_view_header("Manage Recipes", on_back), false, false, 0);

    let store = gtk::ListStore::new(&[String::static_type(), String::static_type()]);
    let tree = gtk::TreeView::with_model(&store);
    for (idx, (title, expand)) in [("Recipe", false), ("Steps", true)].iter().enumerate() {
        let col = gtk::TreeViewColumn::new();
        col.set_title(title);
        col.set_resizable(true);
        col.set_expand(*expand);
        let cell = gtk::CellRendererText::new();
        gtk::prelude::TreeViewColumnExt::pack_start(&col, &cell, true);
        gtk::prelude::TreeViewColumnExt::add_attribute(&col, &cell, "text", idx as i32);
        tree.append_column(&col);
    }

    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_vexpand(true);
    scroll.add(&tree);
    root.pack_start(&scroll, true, true, 0);

    let btn_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let btn_add = gtk::Button::with_label("+ Add Recipe");
    btn_add.style_context().add_class("suggested-action");
    let btn_edit = gtk::Button::with_label("Edit");
    let btn_del = gtk::Button::with_label("Delete");
    btn_del.style_context().add_class("destructive-action");
    btn_box.pack_start(&btn_add, false, false, 0);
    btn_box.pack_start(&btn_edit, false, false, 0);
    btn_box.pack_start(&btn_del, false, false, 0);
    root.pack_start(&btn_box, false, false, 0);

    let refresh: Rc<dyn Fn()> = {
        let st = store.clone();
        Rc::new(move || {
            st.clear();
            for r in get_recipes() {
                let steps = r.oneliners.join("  →  ");
                let iter = st.append();
                st.set(&iter, &[(0, &r.name), (1, &steps)]);
            }
        })
    };

    {
        let (win, ref_fn, chg_fn) = (parent_win.clone(), refresh.clone(), on_changed.clone());
        btn_add.connect_clicked(move |_| {
            if run_recipe_dialog(&win, None) { ref_fn(); chg_fn(); }
        });
    }

    let edit_action = {
        let (tr, win, ref_fn, chg_fn) = (tree.clone(), parent_win.clone(), refresh.clone(), on_changed.clone());
        Rc::new(move || {
            if let Some((model, iter)) = tr.selection().selected() {
                if let Ok(Some(name)) = model.value(&iter, 0).get::<Option<String>>() {
                    if let Some(r) = get_recipes().into_iter().find(|x| x.name == name) {
                        if run_recipe_dialog(&win, Some((&r.name, &r.oneliners))) {
                            ref_fn();
                            chg_fn();
                        }
                    }
                }
            }
        })
    };

    { let ed = edit_action.clone(); btn_edit.connect_clicked(move |_| ed()); }
    { let ed = edit_action; tree.connect_row_activated(move |_, _, _| ed()); }

    {
        let (tr, win, ref_fn, chg_fn) = (tree.clone(), parent_win.clone(), refresh.clone(), on_changed.clone());
        btn_del.connect_clicked(move |_| {
            if let Some((model, iter)) = tr.selection().selected() {
                if let Ok(Some(name)) = model.value(&iter, 0).get::<Option<String>>() {
                    let q = gtk::MessageDialog::new(Some(&win), gtk::DialogFlags::MODAL, gtk::MessageType::Question, gtk::ButtonsType::YesNo, &format!("Delete recipe '{name}'?"));
                    if q.run() == gtk::ResponseType::Yes {
                        delete_recipe(&name);
                        ref_fn();
                        chg_fn();
                    }
                    q.close();
                }
            }
        });
    }

    refresh();
    (root, refresh)
}
