use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_LIBRARY: &str = include_str!("../assets/default_library.json");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Oneliner {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub pinned: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recipe {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub pinned: i64,
    #[serde(default)]
    pub oneliners: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct LibraryStore {
    #[serde(default)]
    oneliners: Vec<Oneliner>,
    #[serde(default)]
    recipes: Vec<Recipe>,
}

pub fn db_dir() -> PathBuf {
    env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".into())).join(".config"))
        .join("coil")
}

fn lib_path() -> PathBuf {
    db_dir().join("library.json")
}

fn settings_path() -> PathBuf {
    db_dir().join("settings.json")
}

fn load_lib() -> LibraryStore {
    let Ok(raw) = fs::read_to_string(lib_path()) else {
        return LibraryStore::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn write_atomic(path: &Path, data: &str) -> std::io::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let tmp = target.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&tmp, data)?;
    fs::rename(&tmp, &target)
}

fn save_lib(lib: &LibraryStore) -> Result<(), String> {
    let _ = fs::create_dir_all(db_dir());
    if let Ok(raw) = fs::read_to_string(lib_path()) {
        if !raw.trim().is_empty() && serde_json::from_str::<LibraryStore>(&raw).is_err() {
            return Err("library.json is not valid; fix it before saving.".into());
        }
    }
    let json = serde_json::to_string_pretty(lib).map_err(|e| e.to_string())?;
    write_atomic(&lib_path(), &json).map_err(|e| e.to_string())
}
fn load_settings() -> HashMap<String, String> {
    let Ok(raw) = fs::read_to_string(settings_path()) else {
        return HashMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_settings(map: &HashMap<String, String>) {
    let _ = fs::create_dir_all(db_dir());
    if let Ok(json) = serde_json::to_string_pretty(map) {
        let _ = write_atomic(&settings_path(), &json);
    }
}

pub fn init_db() -> Result<(), String> {
    let _ = fs::create_dir_all(db_dir());
    let mut settings = load_settings();
    let defaults = [
        ("font", "Monospace 11"),
        ("scrollback_lines", "10000"),
        ("bootstrap_enabled", "true"),
        ("bootstrap_script", "Bootstrap"),
        ("bootstrap_smart", "true"),
        ("dropdown_mode", "false"),
        ("dropdown_height", "50"),
        ("dropdown_hotkey", "F12"),
        ("theme", "Coil Dark"),
        ("sidebar_visible", "false"),
    ];
    for (k, v) in defaults {
        settings.entry(k.to_string()).or_insert_with(|| v.to_string());
    }
    save_settings(&settings);

    if settings.get("library_seeded").map(|s| s.as_str()) != Some("true") {
        let lib = load_lib();
        if lib.oneliners.is_empty() && lib.recipes.is_empty() {
            let _ = import_json_str(DEFAULT_LIBRARY, false);
        }
        save_setting("library_seeded", "true");
    }
    Ok(())
}

pub fn get_setting(key: &str) -> Option<String> {
    load_settings().get(key).cloned()
}

pub fn save_setting(key: &str, value: &str) {
    let mut map = load_settings();
    map.insert(key.to_string(), value.to_string());
    save_settings(&map);
}

pub fn get_oneliners() -> Vec<Oneliner> {
    let mut list = load_lib().oneliners;
    list.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.name.cmp(&b.name)));
    list
}

pub fn oneliner_exists(name: &str) -> bool {
    load_lib().oneliners.iter().any(|o| o.name == name)
}

pub fn recipe_exists(name: &str) -> bool {
    load_lib().recipes.iter().any(|r| r.name == name)
}

pub fn save_oneliner(
    name: &str,
    command: &str,
    category: &str,
    description: &str,
    original_name: Option<&str>,
    overwrite: bool,
) -> Result<(), String> {
    if original_name != Some(name) {
        if recipe_exists(name) {
            return Err(format!("'{name}' is already used by a recipe."));
        }
        if oneliner_exists(name) && (original_name.is_some() || !overwrite) {
            return Err(format!("A one-liner named '{name}' already exists."));
        }
    }
    let mut lib = load_lib();
    if let Some(orig) = original_name.filter(|o| *o != name) {
        if let Some(ol) = lib.oneliners.iter_mut().find(|o| o.name == orig) {
            ol.name = name.to_string();
            ol.command = command.to_string();
            ol.category = category.to_string();
            ol.description = description.to_string();
        }
        for r in &mut lib.recipes {
            for step in &mut r.oneliners {
                if step == orig {
                    *step = name.to_string();
                }
            }
        }
        if get_setting("bootstrap_script").as_deref() == Some(orig) {
            save_setting("bootstrap_script", name);
        }
    } else if let Some(ol) = lib.oneliners.iter_mut().find(|o| o.name == name) {
        ol.command = command.to_string();
        ol.category = category.to_string();
        ol.description = description.to_string();
    } else {
        let next_id = lib.oneliners.iter().map(|o| o.id).max().unwrap_or(0) + 1;
        lib.oneliners.push(Oneliner {
            id: next_id,
            name: name.to_string(),
            command: command.to_string(),
            category: category.to_string(),
            description: description.to_string(),
            pinned: 0,
        });
    }
    save_lib(&lib)
}

pub fn delete_oneliner(name: &str) {
    let mut lib = load_lib();
    lib.oneliners.retain(|o| o.name != name);
    for r in &mut lib.recipes {
        r.oneliners.retain(|step| step != name);
    }
    let _ = save_lib(&lib);
    if get_setting("bootstrap_script").as_deref() == Some(name) {
        save_setting("bootstrap_script", "");
    }
}

pub fn get_recipes() -> Vec<Recipe> {
    let mut list = load_lib().recipes;
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

pub fn save_recipe(
    name: &str,
    oneliner_names: &[String],
    original_name: Option<&str>,
    overwrite: bool,
) -> Result<(), String> {
    if original_name != Some(name) {
        if oneliner_exists(name) {
            return Err(format!("'{name}' is already used by a one-liner."));
        }
        if recipe_exists(name) && (original_name.is_some() || !overwrite) {
            return Err(format!("A recipe named '{name}' already exists."));
        }
    }
    let mut lib = load_lib();
    let valid: HashSet<String> = lib.oneliners.iter().map(|o| o.name.clone()).collect();
    if let Some(bad) = oneliner_names.iter().find(|n| !valid.contains(*n)) {
        return Err(format!("No one-liner named '{bad}'."));
    }
    let filtered: Vec<String> = oneliner_names.to_vec();

    if let Some(orig) = original_name.filter(|o| *o != name) {
        if let Some(r) = lib.recipes.iter_mut().find(|r| r.name == orig) {
            r.name = name.to_string();
            r.oneliners = filtered;
        }
    } else if let Some(r) = lib.recipes.iter_mut().find(|r| r.name == name) {
        r.oneliners = filtered;
    } else {
        let next_id = lib.recipes.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        lib.recipes.push(Recipe {
            id: next_id,
            name: name.to_string(),
            pinned: 0,
            oneliners: filtered,
        });
    }
    save_lib(&lib)
}

pub fn delete_recipe(name: &str) {
    let mut lib = load_lib();
    lib.recipes.retain(|r| r.name != name);
    let _ = save_lib(&lib);
}

pub fn toggle_pin(name: &str, item_type: &str) {
    let mut lib = load_lib();
    if item_type == "recipe" {
        if let Some(r) = lib.recipes.iter_mut().find(|r| r.name == name) {
            r.pinned = if r.pinned != 0 { 0 } else { 1 };
        }
    } else if let Some(o) = lib.oneliners.iter_mut().find(|o| o.name == name) {
        o.pinned = if o.pinned != 0 { 0 } else { 1 };
    }
    let _ = save_lib(&lib);
}

pub fn import_json_str(raw: &str, overwrite: bool) -> Result<(usize, usize), String> {
    let incoming: LibraryStore = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let mut added = 0;
    let mut skipped = 0;
    for ol in incoming.oneliners {
        if (oneliner_exists(&ol.name) && !overwrite) || recipe_exists(&ol.name) {
            skipped += 1;
            continue;
        }
        if save_oneliner(&ol.name, &ol.command, &ol.category, &ol.description, None, true).is_ok() {
            if ol.pinned != 0 {
                let mut lib = load_lib();
                if let Some(item) = lib.oneliners.iter_mut().find(|o| o.name == ol.name) {
                    item.pinned = 1;
                    let _ = save_lib(&lib);
                }
            }
            added += 1;
        }
    }
    for r in incoming.recipes {
        if (recipe_exists(&r.name) && !overwrite) || oneliner_exists(&r.name) {
            skipped += 1;
            continue;
        }
        if save_recipe(&r.name, &r.oneliners, None, true).is_ok() {
            if r.pinned != 0 {
                let mut lib = load_lib();
                if let Some(item) = lib.recipes.iter_mut().find(|x| x.name == r.name) {
                    item.pinned = 1;
                    let _ = save_lib(&lib);
                }
            }
            added += 1;
        }
    }
    Ok((added, skipped))
}

fn is_env_char(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'
}

fn uses_bootstrap_vars(command: &str, bootstrap_cmd: &str) -> bool {
    let mut provided = HashSet::new();
    for line in bootstrap_cmd.lines() {
        let trimmed = line.trim_start();
        let rest = trimmed.strip_prefix("export ").map(str::trim_start).unwrap_or(trimmed);
        if let Some((lhs, _)) = rest.split_once('=') {
            let bytes = lhs.as_bytes();
            if bytes.len() >= 3 && bytes[0].is_ascii_uppercase() && bytes.iter().all(|&b| is_env_char(b)) {
                provided.insert(lhs.to_string());
            }
        }
    }
    if provided.is_empty() {
        return false;
    }
    let bytes = command.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            let mut start = i + 1;
            if start < bytes.len() && bytes[start] == b'{' {
                start += 1;
            }
            let mut end = start;
            while end < bytes.len() && is_env_char(bytes[end]) {
                end += 1;
            }
            if end > start && bytes[start].is_ascii_uppercase() {
                if let Ok(var) = std::str::from_utf8(&bytes[start..end]) {
                    if provided.contains(var) {
                        return true;
                    }
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    false
}

pub fn apply_bootstrap(command: &str) -> String {
    if get_setting("bootstrap_enabled").as_deref() != Some("true") {
        return command.to_string();
    }
    let boot_name = get_setting("bootstrap_script").unwrap_or_default();
    let script_name = boot_name.trim();
    if script_name.is_empty() {
        return command.to_string();
    }
    let Some(ol) = load_lib().oneliners.into_iter().find(|o| o.name == script_name) else {
        return command.to_string();
    };
    let boot_cmd = ol.command.trim();
    if boot_cmd.is_empty() || (command.trim_start().starts_with(boot_cmd) && command.trim() != boot_cmd) {
        return command.to_string();
    }
    let smart = get_setting("bootstrap_smart").unwrap_or_else(|| "true".to_string()) == "true";
    if smart && !uses_bootstrap_vars(command, boot_cmd) {
        return command.to_string();
    }
    let one_line_boot = boot_cmd
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
        .replace("then; ", "then ")
        .replace("else; ", "else ");
    let guarded_boot = format!("{one_line_boot}; printf '\\033[1A\\033[2K'");
    format!("{guarded_boot}\n{command}")
}
