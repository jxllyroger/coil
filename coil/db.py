# db.py - Database layer for Coil (~/.config/coil/coil.db)
# Compatible with Decky's JSON import/export format.

from contextlib import contextmanager
import json
import os
import re
import sqlite3

_STD_ENV = frozenset(
    "HOME PATH USER LOGNAME PWD OLDPWD SHELL TERM LANG LC_ALL HOSTNAME TMPDIR "
    "UID EUID PPID IFS PS1 DISPLAY EDITOR RANDOM SECONDS LINENO".split()
)
_USE_RE = re.compile(r"\$\{?([A-Z_][A-Z0-9_]*)")
_ASSIGN_RE = re.compile(r"(?<![\w$])([A-Z_][A-Z0-9_]*)=")

DB_DIR = os.path.expanduser("~/.config/coil")
DB_PATH = os.path.join(DB_DIR, "coil.db")


def _uses_bootstrap_vars(command, boot_cmd):
    used = set(_USE_RE.findall(command)) - _STD_ENV
    if not used:
        return False
    defined = set(_ASSIGN_RE.findall(boot_cmd)) - _STD_ENV
    return bool(used & defined) if defined else True


class NameExistsError(Exception):
    pass


class NameInUseError(Exception):
    pass


@contextmanager
def get_conn():
    os.makedirs(DB_DIR, exist_ok=True)
    conn = sqlite3.connect(DB_PATH)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA foreign_keys = ON")
    try:
        with conn:
            yield conn
    finally:
        conn.close()


def init_db():
    with get_conn() as conn:
        conn.executescript("""
            CREATE TABLE IF NOT EXISTS oneliners (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                name        TEXT NOT NULL UNIQUE,
                command     TEXT NOT NULL,
                category    TEXT DEFAULT '',
                description TEXT DEFAULT ''
            );

            CREATE TABLE IF NOT EXISTS recipes (
                id   INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE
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
            );
        """)
        defaults = [
            ("github_repo",       "jxllyroger/coil"),
            ("font",              "Monospace 11"),
            ("scrollback_lines",  "10000"),
            ("bootstrap_enabled", "true"),
            ("bootstrap_script",  "Bootstrap"),
            ("bootstrap_smart",   "true"),
            ("dropdown_mode",     "false"),
            ("dropdown_height",   "50"),
            ("dropdown_hotkey",   "F12"),
            ("theme",             "Coil Dark"),
            ("sidebar_visible",   "true"),
        ]
        for tbl in ("oneliners", "recipes"):
            cols = [r[1] for r in conn.execute(f"PRAGMA table_info({tbl})").fetchall()]
            if "pinned" not in cols:
                conn.execute(f"ALTER TABLE {tbl} ADD COLUMN pinned INTEGER DEFAULT 0")
        for key, value in defaults:
            conn.execute(
                "INSERT OR IGNORE INTO settings (key, value) VALUES (?, ?)",
                (key, value)
            )

    if get_setting("library_seeded") != "true":
        with get_conn() as conn:
            count = conn.execute("SELECT COUNT(*) FROM oneliners").fetchone()[0]
        default_lib = os.path.join(os.path.dirname(__file__), "default_library.json")
        if count == 0 and os.path.exists(default_lib):
            import_data(default_lib)
        save_setting("library_seeded", "true")


def get_oneliners():
    with get_conn() as conn:
        return [dict(r) for r in conn.execute("SELECT * FROM oneliners ORDER BY category, name")]


def oneliner_exists(name):
    with get_conn() as conn:
        return conn.execute("SELECT 1 FROM oneliners WHERE name=?", (name,)).fetchone() is not None


def recipes_using(name):
    with get_conn() as conn:
        rows = conn.execute(
            "SELECT r.name FROM recipes r "
            "JOIN recipe_oneliners ro ON r.id = ro.recipe_id "
            "JOIN oneliners o ON o.id = ro.oneliner_id "
            "WHERE o.name=? ORDER BY r.name",
            (name,)
        ).fetchall()
        return [r["name"] for r in rows]


def save_oneliner(name, command, category="", description="", original_name=None, overwrite=False):
    if name != original_name and recipe_exists(name):
        raise NameInUseError(f"'{name}' is already used by a recipe.")
    if name != original_name and oneliner_exists(name):
        if original_name is not None or not overwrite:
            raise NameExistsError(name)
    with get_conn() as conn:
        if original_name and original_name != name:
            conn.execute(
                "UPDATE oneliners SET name=?, command=?, category=?, description=? WHERE name=?",
                (name, command, category, description, original_name)
            )
            conn.execute(
                "UPDATE settings SET value=? WHERE key='bootstrap_script' AND value=?",
                (name, original_name)
            )
        else:
            conn.execute(
                "INSERT INTO oneliners (name, command, category, description) VALUES (?, ?, ?, ?) "
                "ON CONFLICT(name) DO UPDATE SET command=excluded.command, category=excluded.category, description=excluded.description",
                (name, command, category, description)
            )


def delete_oneliner(name):
    with get_conn() as conn:
        conn.execute("DELETE FROM oneliners WHERE name=?", (name,))
        conn.execute("UPDATE settings SET value='' WHERE key='bootstrap_script' AND value=?", (name,))


def get_recipes():
    with get_conn() as conn:
        rows = conn.execute(
            "SELECT r.id, r.name, r.pinned, o.name AS oneliner_name "
            "FROM recipes r "
            "LEFT JOIN recipe_oneliners ro ON r.id = ro.recipe_id "
            "LEFT JOIN oneliners o ON o.id = ro.oneliner_id "
            "ORDER BY r.name, ro.sort_order"
        ).fetchall()
        recipes_map = {}
        for r in rows:
            rid = r["id"]
            if rid not in recipes_map:
                recipes_map[rid] = {"id": rid, "name": r["name"], "pinned": r["pinned"], "oneliners": []}
            if r["oneliner_name"]:
                recipes_map[rid]["oneliners"].append(r["oneliner_name"])
        return list(recipes_map.values())


def recipe_exists(name):
    with get_conn() as conn:
        return conn.execute("SELECT 1 FROM recipes WHERE name=?", (name,)).fetchone() is not None


def save_recipe(name, oneliner_names, original_name=None, overwrite=False):
    if name != original_name and oneliner_exists(name):
        raise NameInUseError(f"'{name}' is already used by a one-liner.")
    if name != original_name and recipe_exists(name):
        if original_name is not None or not overwrite:
            raise NameExistsError(name)
    with get_conn() as conn:
        if original_name and original_name != name:
            conn.execute("UPDATE recipes SET name=? WHERE name=?", (name, original_name))
        else:
            conn.execute("INSERT INTO recipes (name) VALUES (?) ON CONFLICT(name) DO NOTHING", (name,))
        recipe_id = conn.execute("SELECT id FROM recipes WHERE name=?", (name,)).fetchone()["id"]
        conn.execute("DELETE FROM recipe_oneliners WHERE recipe_id=?", (recipe_id,))
        for i, oneliner_name in enumerate(oneliner_names):
            oneliner = conn.execute("SELECT id FROM oneliners WHERE name=?", (oneliner_name,)).fetchone()
            if oneliner:
                conn.execute(
                    "INSERT INTO recipe_oneliners (recipe_id, oneliner_id, sort_order) VALUES (?, ?, ?)",
                    (recipe_id, oneliner["id"], i)
                )


def delete_recipe(name):
    with get_conn() as conn:
        conn.execute("DELETE FROM recipes WHERE name=?", (name,))


def toggle_pin(name, item_type):
    tbl = "recipes" if item_type == "recipe" else "oneliners"
    with get_conn() as conn:
        row = conn.execute(f"SELECT pinned FROM {tbl} WHERE name=?", (name,)).fetchone()
        if row is not None:
            new_val = 0 if row["pinned"] else 1
            conn.execute(f"UPDATE {tbl} SET pinned=? WHERE name=?", (new_val, name))

def get_setting(key):
    with get_conn() as conn:
        row = conn.execute("SELECT value FROM settings WHERE key=?", (key,)).fetchone()
        return row["value"] if row else None


def save_setting(key, value):
    with get_conn() as conn:
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?, ?) "
            "ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            (key, value)
        )


def export_data(path):
    data = {
        "oneliners": get_oneliners(),
        "recipes": get_recipes(),
    }
    with open(path, "w") as f:
        json.dump(data, f, indent=4)


def import_data(path, overwrite=False):
    with open(path) as f:
        data = json.load(f)
    added = skipped = 0
    for ol in data.get("oneliners", []):
        if (oneliner_exists(ol["name"]) and not overwrite) or recipe_exists(ol["name"]):
            skipped += 1
            continue
        save_oneliner(ol["name"], ol["command"], ol.get("category", ""),
                      ol.get("description", ""), overwrite=True)
        if ol.get("pinned"):
            with get_conn() as conn:
                conn.execute("UPDATE oneliners SET pinned=1 WHERE name=?", (ol["name"],))
        added += 1
    for r in data.get("recipes", []):
        if (recipe_exists(r["name"]) and not overwrite) or oneliner_exists(r["name"]):
            skipped += 1
            continue
        save_recipe(r["name"], r.get("oneliners", []), overwrite=True)
        if r.get("pinned"):
            with get_conn() as conn:
                conn.execute("UPDATE recipes SET pinned=1 WHERE name=?", (r["name"],))
        added += 1
    return added, skipped


def apply_bootstrap(command):
    if get_setting("bootstrap_enabled") != "true":
        return command
    script_name = (get_setting("bootstrap_script") or "").strip()
    if not script_name:
        return command
    with get_conn() as conn:
        row = conn.execute("SELECT command FROM oneliners WHERE name=?", (script_name,)).fetchone()
    if not row or not row["command"].strip():
        return command
    boot_cmd = row["command"].strip()
    if command.lstrip().startswith(boot_cmd):
        return command
    smart = (get_setting("bootstrap_smart") or "true") == "true"
    if smart and not _uses_bootstrap_vars(command, boot_cmd):
        return command
    return f"{boot_cmd}\n{command}"
