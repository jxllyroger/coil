use regex::Regex;
use rusqlite::{params, Connection, Result as SqlResult};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const DEFAULT_LIBRARY: &str = include_str!("../assets/default_library.json");

const STD_ENV: &[&str] = &[
    "HOME", "PATH", "USER", "LOGNAME", "PWD", "OLDPWD", "SHELL", "TERM", "LANG",
    "LC_ALL", "HOSTNAME", "TMPDIR", "UID", "EUID", "PPID", "IFS", "PS1", "DISPLAY",
    "EDITOR", "RANDOM", "SECONDS", "LINENO",
];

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

#[derive(Debug, Serialize, Deserialize)]
struct LibraryExport {
    #[serde(default)]
    oneliners: Vec<Oneliner>,
    #[serde(default)]
    recipes: Vec<Recipe>,
}

pub fn db_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("coil")
}

pub fn db_path() -> PathBuf {
    db_dir().join("coil.db")
}

pub fn open_db() -> SqlResult<Connection> {
    let dir = db_dir();
    let _ = fs::create_dir_all(&dir);
    let conn = Connection::open(db_path())?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    Ok(conn)
}

pub fn init_db() -> Result<(), String> {
    let conn = open_db().map_err(|e| e.to_string())?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS oneliners (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            name        TEXT NOT NULL UNIQUE,
            command     TEXT NOT NULL,
            category    TEXT DEFAULT '',
            description TEXT DEFAULT '',
            pinned      INTEGER DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS recipes (
            id     INTEGER PRIMARY KEY AUTOINCREMENT,
            name   TEXT NOT NULL UNIQUE,
            pinned INTEGER DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS recipe_oneliners (
            recipe_id   INTEGER REFERENCES recipes(id) ON DELETE CASCADE,
            oneliner_id INTEGER REFERENCES oneliners(id) ON DELETE CASCADE,
            sort_order  INTEGER DEFAULT 0,
            PRIMARY KEY (recipe_id, oneliner_id)
        );
        CREATE TABLE IF NOT EXISTS settings (
            key   TEXT PRIMARY KEY,
            value TEXT
        );",
    )
    .map_err(|e| e.to_string())?;

    for tbl in ["oneliners", "recipes"] {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({tbl})"))
            .map_err(|e| e.to_string())?;
        let cols: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        if !cols.iter().any(|c| c == "pinned") {
            conn.execute(
                &format!("ALTER TABLE {tbl} ADD COLUMN pinned INTEGER DEFAULT 0"),
                [],
            )
            .map_err(|e| e.to_string())?;
        }
    }

    let defaults = [
        ("font", "Monospace 11"),
        ("scrollback_lines", "10000"),
        ("bootstrap_enabled", "true"),
        ("bootstrap_script", "Bootstrap"),
        ("bootstrap_smart", "true"),
        ("dropdown_mode", "false"),
        ("dropdown_height", "50"),
        ("theme", "Coil Dark"),
        ("sidebar_visible", "true"),
    ];
    for (k, v) in defaults {
        conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
            params![k, v],
        )
        .map_err(|e| e.to_string())?;
    }

    if get_setting("library_seeded").as_deref() != Some("true") {
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM oneliners", [], |r| r.get(0))
            .unwrap_or(0);
        if count == 0 {
            let _ = import_json_str(DEFAULT_LIBRARY, false);
        }
        save_setting("library_seeded", "true");
    }
    Ok(())
}

pub fn get_setting(key: &str) -> Option<String> {
    let conn = open_db().ok()?;
    conn.query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0))
        .ok()
}

pub fn save_setting(key: &str, value: &str) {
    if let Ok(conn) = open_db() {
        let _ = conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        );
    }
}

pub fn get_oneliners() -> Vec<Oneliner> {
    let Ok(conn) = open_db() else { return vec![] };
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, name, command, COALESCE(category, ''), COALESCE(description, ''), COALESCE(pinned, 0)
         FROM oneliners ORDER BY category, name",
    ) else {
        return vec![];
    };
    let rows = stmt.query_map([], |r| {
        Ok(Oneliner {
            id: r.get(0)?,
            name: r.get(1)?,
            command: r.get(2)?,
            category: r.get(3)?,
            description: r.get(4)?,
            pinned: r.get(5)?,
        })
    });
    match rows {
        Ok(iter) => iter.filter_map(|r| r.ok()).collect(),
        Err(_) => vec![],
    }
}

pub fn oneliner_exists(name: &str) -> bool {
    let Ok(conn) = open_db() else { return false };
    conn.query_row("SELECT 1 FROM oneliners WHERE name = ?1", params![name], |r| r.get::<_, i64>(0))
        .is_ok()
}

pub fn recipe_exists(name: &str) -> bool {
    let Ok(conn) = open_db() else { return false };
    conn.query_row("SELECT 1 FROM recipes WHERE name = ?1", params![name], |r| r.get::<_, i64>(0))
        .is_ok()
}

pub fn recipes_using(name: &str) -> Vec<String> {
    let Ok(conn) = open_db() else { return vec![] };
    let Ok(mut stmt) = conn.prepare(
        "SELECT r.name FROM recipes r
         JOIN recipe_oneliners ro ON r.id = ro.recipe_id
         JOIN oneliners o ON o.id = ro.oneliner_id
         WHERE o.name = ?1 ORDER BY r.name",
    ) else {
        return vec![];
    };
    let rows = stmt.query_map(params![name], |r| r.get::<_, String>(0));
    match rows {
        Ok(iter) => iter.filter_map(|r| r.ok()).collect(),
        Err(_) => vec![],
    }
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
    let conn = open_db().map_err(|e| e.to_string())?;
    if let Some(orig) = original_name.filter(|o| *o != name) {
        conn.execute(
            "UPDATE oneliners SET name=?1, command=?2, category=?3, description=?4 WHERE name=?5",
            params![name, command, category, description, orig],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE settings SET value=?1 WHERE key='bootstrap_script' AND value=?2",
            params![name, orig],
        )
        .map_err(|e| e.to_string())?;
    } else {
        conn.execute(
            "INSERT INTO oneliners (name, command, category, description) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(name) DO UPDATE SET
               command=excluded.command,
               category=excluded.category,
               description=excluded.description",
            params![name, command, category, description],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn delete_oneliner(name: &str) {
    if let Ok(conn) = open_db() {
        let _ = conn.execute("DELETE FROM oneliners WHERE name = ?1", params![name]);
        let _ = conn.execute(
            "UPDATE settings SET value = '' WHERE key = 'bootstrap_script' AND value = ?1",
            params![name],
        );
    }
}

pub fn get_recipes() -> Vec<Recipe> {
    let Ok(conn) = open_db() else { return vec![] };
    let Ok(mut stmt) = conn.prepare(
        "SELECT r.id, r.name, COALESCE(r.pinned, 0), o.name
         FROM recipes r
         LEFT JOIN recipe_oneliners ro ON r.id = ro.recipe_id
         LEFT JOIN oneliners o ON o.id = ro.oneliner_id
         ORDER BY r.name, ro.sort_order",
    ) else {
        return vec![];
    };
    let mut order: Vec<i64> = Vec::new();
    let mut map: HashMap<i64, Recipe> = HashMap::new();
    if let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    }) {
        for (id, name, pinned, ol_name) in rows.flatten() {
            if !map.contains_key(&id) {
                order.push(id);
                map.insert(
                    id,
                    Recipe {
                        id,
                        name,
                        pinned,
                        oneliners: Vec::new(),
                    },
                );
            }
            if let Some(ol) = ol_name {
                if let Some(rec) = map.get_mut(&id) {
                    rec.oneliners.push(ol);
                }
            }
        }
    }
    order.into_iter().filter_map(|id| map.remove(&id)).collect()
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
let conn = open_db().map_err(|e| e.to_string())?;
if let Some(orig) = original_name.filter(|o| *o != name) {
conn.execute("UPDATE recipes SET name=?1 WHERE name=?2", params![name, orig])
.map_err(|e| e.to_string())?;
} else {
conn.execute(
"INSERT INTO recipes (name) VALUES (?1) ON CONFLICT(name) DO NOTHING",
params![name],
)
.map_err(|e| e.to_string())?;
}
let recipe_id: i64 = conn
.query_row("SELECT id FROM recipes WHERE name=?1", params![name], |r| r.get(0))
.map_err(|e| e.to_string())?;
conn.execute("DELETE FROM recipe_oneliners WHERE recipe_id=?1", params![recipe_id])
.map_err(|e| e.to_string())?;
for (i, ol_name) in oneliner_names.iter().enumerate() {
if let Ok(ol_id) = conn.query_row(
"SELECT id FROM oneliners WHERE name=?1",
params![ol_name.as_str()],
|r| r.get::<_, i64>(0),
) {
conn.execute(
"INSERT INTO recipe_oneliners (recipe_id, oneliner_id, sort_order) VALUES (?1, ?2, ?3)",
params![recipe_id, ol_id, i as i64],
)
.map_err(|e| e.to_string())?;
}
}
Ok(())
}
pub fn delete_recipe(name: &str) {
if let Ok(conn) = open_db() {
let _ = conn.execute("DELETE FROM recipes WHERE name = ?1", params![name]);
}
}
pub fn toggle_pin(name: &str, item_type: &str) {
let tbl = if item_type == "recipe" { "recipes" } else { "oneliners" };
if let Ok(conn) = open_db() {
if let Ok(cur) = conn.query_row(
&format!("SELECT pinned FROM {tbl} WHERE name=?1"),
params![name],
|r| r.get::<_, i64>(0),
) {
let new_val = if cur != 0 { 0 } else { 1 };
let _ = conn.execute(
&format!("UPDATE {tbl} SET pinned=?1 WHERE name=?2"),
params![new_val, name],
);
}
}
}
pub fn export_json_file(path: &Path) -> Result<(), String> {
let data = LibraryExport {
oneliners: get_oneliners(),
recipes: get_recipes(),
};
let json = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
fs::write(path, json).map_err(|e| e.to_string())?;
Ok(())
}
pub fn import_json_file(path: &Path, overwrite: bool) -> Result<(usize, usize), String> {
let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
import_json_str(&raw, overwrite)
}
pub fn import_json_str(raw: &str, overwrite: bool) -> Result<(usize, usize), String> {
let lib: LibraryExport = serde_json::from_str(raw).map_err(|e| e.to_string())?;
let mut added = 0;
let mut skipped = 0;
for ol in lib.oneliners {
if (oneliner_exists(ol.name.as_str()) && !overwrite) || recipe_exists(ol.name.as_str()) {
skipped += 1;
continue;
}
if save_oneliner(&ol.name, &ol.command, &ol.category, &ol.description, None, true).is_ok() {
if ol.pinned != 0 {
if let Ok(conn) = open_db() {
let _ = conn.execute(
"UPDATE oneliners SET pinned=1 WHERE name=?1",
params![&ol.name],
);
}
}
added += 1;
}
}
for r in lib.recipes {
if (recipe_exists(r.name.as_str()) && !overwrite) || oneliner_exists(r.name.as_str()) {
skipped += 1;
continue;
}
if save_recipe(&r.name, &r.oneliners, None, true).is_ok() {
if r.pinned != 0 {
if let Ok(conn) = open_db() {
let _ = conn.execute(
"UPDATE recipes SET pinned=1 WHERE name=?1",
params![&r.name],
);
}
}
added += 1;
}
}
Ok((added, skipped))
}
fn uses_bootstrap_vars(command: &str, boot_cmd: &str) -> bool {
static USE_RE: OnceLock<Regex> = OnceLock::new();
static ASSIGN_RE: OnceLock<Regex> = OnceLock::new();
let use_re = USE_RE.get_or_init(|| Regex::new(r"${?([A-Z_][A-Z0-9_])").unwrap());
let assign_re = ASSIGN_RE.get_or_init(|| Regex::new(r"(?m)(?:^|[^A-Za-z0-9_$])([A-Z_][A-Z0-9_])=").unwrap());
let std: HashSet<&str> = STD_ENV.iter().copied().collect();
let used: HashSet<&str> = use_re
.captures_iter(command)
.filter_map(|c| c.get(1).map(|m| m.as_str()))
.filter(|v| !std.contains(v))
.collect();
if used.is_empty() {
return false;
}
let defined: HashSet<&str> = assign_re
.captures_iter(boot_cmd)
.filter_map(|c| c.get(1).map(|m| m.as_str()))
.filter(|v| !std.contains(v))
.collect();
if defined.is_empty() {
true
} else {
!used.is_disjoint(&defined)
}
}
pub fn apply_bootstrap(command: &str) -> String {
if get_setting("bootstrap_enabled").as_deref() != Some("true") {
return command.to_string();
}
let script_name = get_setting("bootstrap_script").unwrap_or_default();
let script_name = script_name.trim();
if script_name.is_empty() {
return command.to_string();
}
let Ok(conn) = open_db() else { return command.to_string() };
let Ok(boot_raw) = conn.query_row(
"SELECT command FROM oneliners WHERE name=?1",
params![script_name],
|r| r.get::<_, String>(0),
) else {
return command.to_string();
};
let boot_cmd = boot_raw.trim();
if boot_cmd.is_empty() || command.trim_start().starts_with(boot_cmd) {
return command.to_string();
}
let smart = get_setting("bootstrap_smart").unwrap_or_else(|| "true".to_string()) == "true";
if smart && !uses_bootstrap_vars(command, boot_cmd) {
return command.to_string();
}
format!("{boot_cmd}\n{command}")
}
