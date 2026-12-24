use crate::db::{
    delete_oneliner, delete_recipe, get_oneliners, get_recipes, get_setting,
    save_oneliner, save_recipe, save_setting,
};
use crate::sshconfig::{add_host, delete_host, parse_ssh_config, update_host};
use crate::themes::THEMES;
use crate::ui::{draw_text, fill_rect, hit, stroke_rect, GlyphCache};
use fontdue::Font;
use std::collections::HashMap;
use winit::keyboard::{Key, NamedKey};

#[derive(Clone, PartialEq)]
pub enum Screen {
    Terminal,
    OneLiners,
    Recipes,
    SshConfig,
    Settings,
    About,
}

pub struct VarPrompt {
    pub raw_cmd: String,
    pub vars: Vec<String>,
    pub values: Vec<String>,
    pub active_idx: usize,
}

pub fn extract_vars(cmd: &str) -> Vec<String> {
    let mut vars = Vec::new();
    let bytes = cmd.as_bytes();
    let mut i = 0;
    while i + 4 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(rel_end) = cmd[i + 2..].find("}}") {
                let name = &cmd[i + 2..i + 2 + rel_end];
                if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                    if !vars.iter().any(|v| v == name) {
                        vars.push(name.to_string());
                    }
                    i += 4 + rel_end;
                    continue;
                }
            }
        }
        i += 1;
    }
    vars
}

pub enum FormKind {
    OneLiner { orig_name: Option<String> },
    Recipe { orig_name: Option<String> },
    SshHost { orig_name: Option<String> },
}

pub struct InlineForm {
    pub kind: FormKind,
    pub title: String,
    pub labels: Vec<&'static str>,
    pub values: Vec<String>,
    pub field_idx: usize,
    pub error: Option<String>,
}

pub struct ViewState {
    pub screen: Screen,
    pub selected_idx: usize,
    pub form: Option<InlineForm>,
    pub var_prompt: Option<VarPrompt>,
    pub settings_vals: Vec<String>,
    pub settings_idx: usize,
    pub status_msg: Option<String>,
    pub list_first: std::cell::Cell<usize>,
}

impl ViewState {
    pub fn new() -> Self {
        Self {
            screen: Screen::Terminal,
            selected_idx: 0,
            form: None,
            var_prompt: None,
            settings_vals: Vec::new(),
            settings_idx: 0,
            status_msg: None,
            list_first: std::cell::Cell::new(0),
        }
    }

    pub fn open_settings(&mut self) {
        self.screen = Screen::Settings;
        self.form = None;
        self.status_msg = None;
        self.settings_idx = 0;
        self.settings_vals = vec![
            get_setting("font").unwrap_or_else(|| "Monospace 11".into()),
            get_setting("scrollback_lines").unwrap_or_else(|| "10000".into()),
            get_setting("theme").unwrap_or_else(|| "Coil Dark".into()),
            get_setting("dropdown_mode").unwrap_or_else(|| "false".into()),
            get_setting("dropdown_height").unwrap_or_else(|| "50".into()),
            get_setting("dropdown_hotkey").unwrap_or_else(|| "F12".into()),
            get_setting("bootstrap_enabled").unwrap_or_else(|| "true".into()),
            get_setting("bootstrap_script").unwrap_or_else(|| "Bootstrap".into()),
            get_setting("bootstrap_smart").unwrap_or_else(|| "true".into()),
        ];
    }

    pub fn save_settings_form(&mut self) {
        let keys = [
            "font", "scrollback_lines", "theme",
            "dropdown_mode", "dropdown_height", "dropdown_hotkey",
            "bootstrap_enabled", "bootstrap_script", "bootstrap_smart",
        ];
        for (k, v) in keys.iter().zip(self.settings_vals.iter()) {
            save_setting(k, v.trim());
        }
        self.status_msg = Some("Settings saved.".into());
    }
}

pub fn render_overlay(
    buf: &mut [u32],
    w: usize,
    h: usize,
    fonts: &[Font],
    cache: &mut GlyphCache,
    vs: &ViewState,
) {
    if let Some(vp) = &vs.var_prompt {
        let mw = 460usize.min(w.saturating_sub(24));
        let mh = (110 + vp.vars.len() * 44).min(h.saturating_sub(24));
        let mx = (w.saturating_sub(mw)) / 2;
        let my = (h.saturating_sub(mh)) / 2;
        fill_rect(buf, w, h, mx, my, mw, mh, 0x18181b);
        stroke_rect(buf, w, h, mx, my, mw, mh, 0x60a5fa);
        draw_text(buf, w, h, fonts, cache, mx + 14, my + 24, mx + mw - 14, 15.0, 0xffffff, "Fill in Variables (Enter = Run, Esc = Cancel)");
        for (i, var) in vp.vars.iter().enumerate() {
            let ry = my + 44 + i * 44;
            draw_text(buf, w, h, fonts, cache, mx + 14, ry + 14, mx + 160, 13.5, 0x9ca3af, &format!("{var}:"));
            let active = i == vp.active_idx;
            fill_rect(buf, w, h, mx + 165, ry, mw.saturating_sub(180), 28, 0x27272a);
            stroke_rect(buf, w, h, mx + 165, ry, mw.saturating_sub(180), 28, if active { 0x60a5fa } else { 0x3f3f46 });
            let disp = if active { format!("{}|", vp.values[i]) } else { vp.values[i].clone() };
            draw_text(buf, w, h, fonts, cache, mx + 173, ry + 19, mx + mw - 22, 13.5, 0xffffff, &disp);
        }
        return;
    }

    if vs.screen == Screen::Terminal {
        return;
    }

    fill_rect(buf, w, h, 0, 28, w, h.saturating_sub(28), 0x111318);
    let top = 42usize;
    fill_rect(buf, w, h, 16, top, 145, 28, 0x27272a);
    stroke_rect(buf, w, h, 16, top, 145, 28, 0x52525b);
    draw_text(buf, w, h, fonts, cache, 24, top + 19, 158, 13.0, 0xffffff, "← Back (Esc)");

    let title = match vs.screen {
        Screen::OneLiners => "Manage One-Liners   [A] Add  [E] Edit  [D] Delete",
        Screen::Recipes => "Manage Recipes   [A] Add  [E] Edit  [D] Delete",
        Screen::SshConfig => "SSH Config (~/.ssh/config)   [A] Add  [E] Edit  [D] Delete",
        Screen::Settings => "Settings   [Up/Down] Select  [Type/Space] Edit  [Enter] Save & Apply",
        Screen::About => "About Coil",
        Screen::Terminal => "",
    };
    draw_text(buf, w, h, fonts, cache, 176, top + 19, w.saturating_sub(16), 14.5, 0x60a5fa, title);

    if let Some(msg) = &vs.status_msg {
        draw_text(buf, w, h, fonts, cache, 16, h.saturating_sub(14), w.saturating_sub(16), 13.0, 0x4ade80, msg);
    }

    if let Some(form) = &vs.form {
        let fw = 640usize.min(w.saturating_sub(32));
        let fh = (110 + form.labels.len() * 44).min(h.saturating_sub(80));
        let fx = (w.saturating_sub(fw)) / 2;
        let fy = top + 44;
        fill_rect(buf, w, h, fx, fy, fw, fh, 0x18181b);
        stroke_rect(buf, w, h, fx, fy, fw, fh, 0x60a5fa);
        draw_text(buf, w, h, fonts, cache, fx + 14, fy + 24, fx + fw - 14, 14.5, 0xffffff, &form.title);
        for (i, lbl) in form.labels.iter().enumerate() {
            let ry = fy + 44 + i * 42;
            let act = i == form.field_idx;
            draw_text(buf, w, h, fonts, cache, fx + 14, ry + 18, fx + 150, 13.0, 0x9ca3af, lbl);
            fill_rect(buf, w, h, fx + 155, ry, fw.saturating_sub(170), 28, 0x27272a);
            stroke_rect(buf, w, h, fx + 155, ry, fw.saturating_sub(170), 28, if act { 0x60a5fa } else { 0x3f3f46 });
            let val = if act { format!("{}|", form.values[i]) } else { form.values[i].clone() };
            draw_text(buf, w, h, fonts, cache, fx + 163, ry + 19, fx + fw - 20, 13.0, 0xffffff, &val);
        }
        let footer_y = fy + fh - 16;
        if let Some(err) = &form.error {
            draw_text(buf, w, h, fonts, cache, fx + 14, footer_y, fx + fw - 14, 12.5, 0xf87171, err);
        } else {
            draw_text(buf, w, h, fonts, cache, fx + 14, footer_y, fx + fw - 14, 12.5, 0x9ca3af, "Tab: Next Field | Enter: Save | Esc: Cancel");
        }
        return;
    }

    let list_y = top + 44;
    let visible = h.saturating_sub(list_y + 48) / 26 + 1;
    let sel = vs.selected_idx;
    let first = vs.list_first.get().min(sel).max((sel + 1).saturating_sub(visible));
    vs.list_first.set(first);
    match vs.screen {
        Screen::OneLiners => {
            for (i, ol) in get_oneliners().iter().enumerate().skip(first) {
                let ry = list_y + (i - first) * 26;
                if ry + 24 > h.saturating_sub(24) { break; }
                if i == vs.selected_idx { fill_rect(buf, w, h, 16, ry, w.saturating_sub(32), 24, 0x27272a); }
                let line = format!("[{}] {}  —  {}", if ol.category.is_empty() { "General" } else { &ol.category }, ol.name, ol.description);
                draw_text(buf, w, h, fonts, cache, 24, ry + 17, w.saturating_sub(24), 13.0, 0xe5e7eb, &line);
            }
        }
        Screen::Recipes => {
            for (i, r) in get_recipes().iter().enumerate().skip(first) {
                let ry = list_y + (i - first) * 26;
                if ry + 24 > h.saturating_sub(24) { break; }
                if i == vs.selected_idx { fill_rect(buf, w, h, 16, ry, w.saturating_sub(32), 24, 0x27272a); }
                let line = format!("{}  →  {}", r.name, r.oneliners.join(" -> "));
                draw_text(buf, w, h, fonts, cache, 24, ry + 17, w.saturating_sub(24), 13.0, 0xe5e7eb, &line);
            }
        }
        Screen::SshConfig => {
            for (i, host) in parse_ssh_config().iter().enumerate().skip(first) {
                let ry = list_y + (i - first) * 26;
                if ry + 24 > h.saturating_sub(24) { break; }
                if i == vs.selected_idx { fill_rect(buf, w, h, 16, ry, w.saturating_sub(32), 24, 0x27272a); }
                let line = format!("{:<22} {:<28} {}", host.host, host.get_opt("HostName").unwrap_or(""), host.get_opt("User").unwrap_or(""));
                draw_text(buf, w, h, fonts, cache, 24, ry + 17, w.saturating_sub(24), 13.0, 0xe5e7eb, &line);
            }
        }
        Screen::Settings => {
            let labels = [
                "Font (e.g. Monospace 12):", "Scrollback Lines:", "Color Theme (Space to cycle):",
                "Drop-Down Visor Mode (true/false):", "Visor Height (%):", "Visor Hotkey (X11):",
                "Bootstrap Enabled (true/false):", "Bootstrap Script Name:", "Bootstrap Smart Mode (true/false):",
            ];
            for (i, lbl) in labels.iter().enumerate() {
                let ry = list_y + i * 34;
                if ry + 30 > h.saturating_sub(24) { break; }
                let act = i == vs.settings_idx;
                draw_text(buf, w, h, fonts, cache, 24, ry + 20, 320, 13.5, 0x9ca3af, lbl);
                fill_rect(buf, w, h, 330, ry + 2, 340usize.min(w.saturating_sub(350)), 26, 0x27272a);
                stroke_rect(buf, w, h, 330, ry + 2, 340usize.min(w.saturating_sub(350)), 26, if act { 0x60a5fa } else { 0x3f3f46 });
                let val = vs.settings_vals.get(i).cloned().unwrap_or_default();
                let disp = if act { format!("{val}|") } else { val };
                draw_text(buf, w, h, fonts, cache, 338, ry + 20, w.saturating_sub(24), 13.5, 0xffffff, &disp);
            }
        }
        Screen::About => {
            let lines = [
                format!("Coil v{} — Portable Pure-Rust Sysadmin Terminal & Playbook Workbench", env!("CARGO_PKG_VERSION")),
                "Stack: winit + softbuffer + portable-pty + vte + fontdue + x11rb".into(),
                format!("Config & Library: {}", crate::db::db_dir().display()),
                "".into(),
                "Quick Shortcuts:".into(),
                "  Ctrl+B            Toggle Playbook Sidebar".into(),
                "  Ctrl+Shift+T / W  New Tab / Close Split or Tab".into(),
                "  Ctrl+Shift+E / O  Split Right / Split Down".into(),
                "  Ctrl+Shift+C / V  Copy / Paste (with Bracketed Paste)".into(),
                "  Double-Click Tab  Rename Tab   |   Drag Tab: Reorder".into(),
                "  Ctrl+Click URL    Open Link    |   Ctrl+Right-Click: Copy Link".into(),
            ];
            for (i, line) in lines.iter().enumerate() {
                let ry = list_y + i * 26;
                let col = if i == 0 { 0xffffff } else if line.starts_with("Quick") { 0x60a5fa } else { 0xd1d5db };
                draw_text(buf, w, h, fonts, cache, 24, ry + 18, w.saturating_sub(24), 13.5, col, line);
            }
        }
        Screen::Terminal => {}
    }
}

pub enum OverlayAction {
    None,
    Redraw,
    RunResolved(String),
    ApplySettings,
}

pub fn handle_overlay_click(vs: &mut ViewState, px: usize, py: usize) -> OverlayAction {
    if vs.var_prompt.is_some() || vs.screen == Screen::Terminal {
        return OverlayAction::None;
    }
    if hit(px, py, 16, 42, 145, 28) {
        vs.form = None;
        vs.screen = Screen::Terminal;
        return OverlayAction::Redraw;
    }
    let list_y = 86usize;
    if vs.form.is_none() && py >= list_y {
        if vs.screen == Screen::Settings {
            let idx = (py - list_y) / 34;
            if idx < 9 {
                vs.settings_idx = idx;
                return OverlayAction::Redraw;
            }
        } else {
            vs.selected_idx = vs.list_first.get() + (py - list_y) / 26;
            return OverlayAction::Redraw;
        }
    }
    OverlayAction::None
}

pub fn handle_overlay_key(vs: &mut ViewState, key: &Key, ctrl: bool) -> OverlayAction {
    if let Some(vp) = &mut vs.var_prompt {
        match key {
            Key::Named(NamedKey::Escape) => {
                vs.var_prompt = None;
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Tab | NamedKey::ArrowDown) => {
                vp.active_idx = (vp.active_idx + 1) % vp.vars.len();
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::ArrowUp) => {
                vp.active_idx = (vp.active_idx + vp.vars.len() - 1) % vp.vars.len();
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Backspace) => {
                vp.values[vp.active_idx].pop();
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Space) => {
                vp.values[vp.active_idx].push(' ');
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Enter) => {
                let mut cmd = vp.raw_cmd.clone();
                for (var, val) in vp.vars.iter().zip(vp.values.iter()) {
                    cmd = cmd.replace(&format!("{{{{{var}}}}}"), val.trim());
                }
                vs.var_prompt = None;
                return OverlayAction::RunResolved(cmd);
            }
            Key::Character(txt) if !ctrl => {
                vp.values[vp.active_idx].push_str(txt.as_str());
                return OverlayAction::Redraw;
            }
            _ => return OverlayAction::None,
        }
    }

    if vs.screen == Screen::Terminal {
        return OverlayAction::None;
    }

    if let Some(form) = &mut vs.form {
        match key {
            Key::Named(NamedKey::Escape) => {
                vs.form = None;
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Tab | NamedKey::ArrowDown) => {
                form.field_idx = (form.field_idx + 1) % form.labels.len();
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::ArrowUp) => {
                form.field_idx = (form.field_idx + form.labels.len() - 1) % form.labels.len();
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Backspace) => {
                if ctrl { form.values[form.field_idx].clear(); } else { form.values[form.field_idx].pop(); }
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Space) => {
                form.values[form.field_idx].push(' ');
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Enter) => {
                let res = match &form.kind {
                    FormKind::OneLiner { orig_name } => {
                        let (n, c, cat, d) = (form.values[0].trim(), form.values[1].trim(), form.values[2].trim(), form.values[3].trim());
                        if n.is_empty() || c.is_empty() { Err("Name and command are required.".into()) }
                        else { save_oneliner(n, c, cat, d, orig_name.as_deref(), false) }
                    }
                    FormKind::Recipe { orig_name } => {
                        let n = form.values[0].trim();
                        let steps: Vec<String> = form.values[1].split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                        if n.is_empty() || steps.is_empty() { Err("Name and comma-separated steps required.".into()) }
                        else { save_recipe(n, &steps, orig_name.as_deref(), false) }
                    }
                    FormKind::SshHost { orig_name } => {
                        let (h, hn, u, p) = (form.values[0].trim(), form.values[1].trim(), form.values[2].trim(), form.values[3].trim());
                        if h.is_empty() { Err("Host alias is required.".into()) }
                        else if let Some(orig) = orig_name {
                            let mut chg = HashMap::new();
                            chg.insert("HostName".into(), hn.into());
                            chg.insert("User".into(), u.into());
                            chg.insert("Port".into(), p.into());
                            update_host(orig, h, &chg)
                        } else {
                            let mut opts = Vec::new();
                            if !hn.is_empty() { opts.push(("HostName".into(), hn.into())); }
                            if !u.is_empty() { opts.push(("User".into(), u.into())); }
                            if !p.is_empty() { opts.push(("Port".into(), p.into())); }
                            add_host(h, &opts)
                        }
                    }
                };
                match res {
                    Ok(()) => {
                        vs.form = None;
                        vs.status_msg = Some("Saved.".into());
                    }
                    Err(e) => form.error = Some(e),
                }
                return OverlayAction::Redraw;
            }
            Key::Character(txt) if !ctrl => {
                form.values[form.field_idx].push_str(txt.as_str());
                return OverlayAction::Redraw;
            }
            _ => return OverlayAction::None,
        }
    }

    if vs.screen == Screen::Settings {
        match key {
            Key::Named(NamedKey::Escape) => { vs.screen = Screen::Terminal; return OverlayAction::Redraw; }
            Key::Named(NamedKey::ArrowUp) => { vs.settings_idx = vs.settings_idx.saturating_sub(1); return OverlayAction::Redraw; }
            Key::Named(NamedKey::ArrowDown | NamedKey::Tab) => { vs.settings_idx = (vs.settings_idx + 1).min(8); return OverlayAction::Redraw; }
            Key::Named(NamedKey::Backspace) => {
                if ctrl { vs.settings_vals[vs.settings_idx].clear(); } else { vs.settings_vals[vs.settings_idx].pop(); }
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Space) => {
                let idx = vs.settings_idx;
                if idx == 2 {
                    let cur = THEMES.iter().position(|t| t.name == vs.settings_vals[2]).unwrap_or(0);
                    vs.settings_vals[2] = THEMES[(cur + 1) % THEMES.len()].name.into();
                } else if matches!(idx, 3 | 6 | 8) {
                    vs.settings_vals[idx] = if vs.settings_vals[idx] == "true" { "false".into() } else { "true".into() };
                } else {
                    vs.settings_vals[idx].push(' ');
                }
                return OverlayAction::Redraw;
            }
            Key::Named(NamedKey::Enter) => {
                vs.save_settings_form();
                return OverlayAction::ApplySettings;
            }
            Key::Character(txt) if !ctrl => {
                vs.settings_vals[vs.settings_idx].push_str(txt.as_str());
                return OverlayAction::Redraw;
            }
            _ => return OverlayAction::None,
        }
    }

    match key {
        Key::Named(NamedKey::Escape) => { vs.screen = Screen::Terminal; OverlayAction::Redraw }
        Key::Named(NamedKey::ArrowUp) => { vs.selected_idx = vs.selected_idx.saturating_sub(1); OverlayAction::Redraw }
        Key::Named(NamedKey::ArrowDown) => {
            let len = match vs.screen {
                Screen::OneLiners => get_oneliners().len(),
                Screen::Recipes => get_recipes().len(),
                Screen::SshConfig => parse_ssh_config().len(),
                _ => 0,
            };
            if len > 0 { vs.selected_idx = (vs.selected_idx + 1).min(len - 1); }
            OverlayAction::Redraw
        }
        Key::Character(s) if s.eq_ignore_ascii_case("a") && vs.screen != Screen::About => {
            vs.form = Some(match vs.screen {
                Screen::OneLiners => InlineForm {
                    kind: FormKind::OneLiner { orig_name: None },
                    title: "Add One-Liner".into(),
                    labels: vec!["Name:", "Command:", "Category:", "Description:"],
                    values: vec![String::new(); 4],
                    field_idx: 0,
                    error: None,
                },
                Screen::Recipes => InlineForm {
                    kind: FormKind::Recipe { orig_name: None },
                    title: "Add Recipe".into(),
                    labels: vec!["Recipe Name:", "Steps (comma-sep):"],
                    values: vec![String::new(); 2],
                    field_idx: 0,
                    error: None,
                },
                _ => InlineForm {
                    kind: FormKind::SshHost { orig_name: None },
                    title: "Add SSH Host".into(),
                    labels: vec!["Host Alias:", "HostName / IP:", "User:", "Port:"],
                    values: vec![String::new(); 4],
                    field_idx: 0,
                    error: None,
                },
            });
            OverlayAction::Redraw
        }
        Key::Character(s) if s.eq_ignore_ascii_case("e") => {
            match vs.screen {
                Screen::OneLiners => if let Some(ol) = get_oneliners().get(vs.selected_idx) {
                    vs.form = Some(InlineForm {
                        kind: FormKind::OneLiner { orig_name: Some(ol.name.clone()) },
title: format!("Edit One-Liner: {}", ol.name),
labels: vec!["Name:", "Command:", "Category:", "Description:"],
values: vec![ol.name.clone(), ol.command.clone(), ol.category.clone(), ol.description.clone()],
field_idx: 0,
error: None,
});
},
Screen::Recipes => if let Some(r) = get_recipes().get(vs.selected_idx) {
vs.form = Some(InlineForm {
kind: FormKind::Recipe { orig_name: Some(r.name.clone()) },
title: format!("Edit Recipe: {}", r.name),
labels: vec!["Recipe Name:", "Steps (comma-sep):"],
values: vec![r.name.clone(), r.oneliners.join(", ")],
field_idx: 0,
error: None,
});
},
Screen::SshConfig => if let Some(h) = parse_ssh_config().get(vs.selected_idx) {
vs.form = Some(InlineForm {
kind: FormKind::SshHost { orig_name: Some(h.host.clone()) },
title: format!("Edit SSH Host: {}", h.host),
labels: vec!["Host Alias:", "HostName / IP:", "User:", "Port:"],
values: vec![
h.host.clone(),
h.get_opt("HostName").unwrap_or("").into(),
h.get_opt("User").unwrap_or("").into(),
h.get_opt("Port").unwrap_or("").into(),
],
field_idx: 0,
error: None,
});
},
_ => {}
}
OverlayAction::Redraw
}
Key::Character(s) if s.eq_ignore_ascii_case("d") => {
match vs.screen {
Screen::OneLiners => if let Some(ol) = get_oneliners().get(vs.selected_idx) {
delete_oneliner(&ol.name);
vs.status_msg = Some(format!("Deleted '{}'", ol.name));
vs.selected_idx = vs.selected_idx.saturating_sub(1);
},
Screen::Recipes => if let Some(r) = get_recipes().get(vs.selected_idx) {
delete_recipe(&r.name);
vs.status_msg = Some(format!("Deleted '{}'", r.name));
vs.selected_idx = vs.selected_idx.saturating_sub(1);
},
Screen::SshConfig => if let Some(h) = parse_ssh_config().get(vs.selected_idx) {
let _ = delete_host(&h.host);
vs.status_msg = Some(format!("Deleted '{}'", h.host));
vs.selected_idx = vs.selected_idx.saturating_sub(1);
},
_ => {}
}
OverlayAction::Redraw
}
_ => OverlayAction::None,
}
}
