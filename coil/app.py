# app.py - Main GTK3 + VTE Workbench Window for Coil
import os
import re
import signal
import gi
gi.require_version("Gtk", "3.0")
gi.require_version("Vte", "2.91")
from gi.repository import Gtk, Gdk, GLib, Pango, Vte

from coil.db import (
    init_db, get_oneliners, get_recipes, get_setting, save_setting,
    apply_bootstrap, export_data, import_data
)
from coil.sshconfig import parse_ssh_config
from coil.updater import get_local_version


def resolve_variables_dialog(parent, command):
    variables = list(dict.fromkeys(re.findall(r"\{\{(\w+)\}\}", command)))
    if not variables:
        return command

    dialog = Gtk.Dialog(title="Fill in variables", transient_for=parent, modal=True)
    dialog.set_default_size(380, 110 + len(variables) * 48)
    dialog.add_buttons(Gtk.STOCK_CANCEL, Gtk.ResponseType.CANCEL, Gtk.STOCK_OK, Gtk.ResponseType.OK)

    grid = Gtk.Grid(row_spacing=10, column_spacing=10, border_width=15)
    entries = {}
    for i, var in enumerate(variables):
        grid.attach(Gtk.Label(label=f"{var}:", xalign=0), 0, i, 1, 1)
        entry = Gtk.Entry(hexpand=True)
        entry.connect("activate", lambda *_: dialog.response(Gtk.ResponseType.OK))
        grid.attach(entry, 1, i, 1, 1)
        entries[var] = entry

    dialog.get_content_area().add(grid)
    dialog.show_all()
    entries[variables[0]].grab_focus()

    if dialog.run() != Gtk.ResponseType.OK:
        dialog.destroy()
        return None

    filled = command
    for var, entry in entries.items():
        filled = filled.replace(f"{{{{{var}}}}}", entry.get_text().strip())
    dialog.destroy()
    return filled


class TerminalTab(Gtk.ScrolledWindow):
    def __init__(self, cmd=None, cwd=None, on_exit=None):
        super().__init__()
        self.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)

        self.vte = Vte.Terminal()
        self.vte.set_scroll_on_output(True)
        self.vte.set_scroll_on_keystroke(True)
        self.vte.set_mouse_autohide(True)
        self.apply_preferences()
        self.add(self.vte)

        self.vte.connect("key-press-event", self._on_key_press)
        if on_exit:
            self.vte.connect("child-exited", lambda *_: on_exit(self))

        shell = os.environ.get("SHELL") or "/bin/bash"
        argv = [shell, "-lc", cmd] if cmd else [shell]
        self.vte.spawn_async(
            Vte.PtyFlags.DEFAULT,
            cwd or os.path.expanduser("~"),
            argv,
            None,
            GLib.SpawnFlags.DEFAULT,
            None,
            None,
            -1,
            None,
            None,
        )

    def apply_preferences(self):
        font = get_setting("font") or "Monospace 11"
        self.vte.set_font(Pango.FontDescription.from_string(font))
        try:
            lines = int(get_setting("scrollback_lines") or "10000")
        except ValueError:
            lines = 10000
        self.vte.set_scrollback_lines(lines)

        bg = Gdk.RGBA()
        bg.parse("#111318")
        fg = Gdk.RGBA()
        fg.parse("#e5e7eb")
        self.vte.set_colors(fg, bg, None)

    def _on_key_press(self, _widget, event):
        ctrl_shift = (event.state & (Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.SHIFT_MASK)) == (
            Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.SHIFT_MASK
        )
        if ctrl_shift and event.keyval in (Gdk.KEY_C, Gdk.KEY_c):
            self.vte.copy_clipboard_format(Vte.Format.TEXT)
            return True
        if ctrl_shift and event.keyval in (Gdk.KEY_V, Gdk.KEY_v):
            self.vte.paste_clipboard()
            return True
        return False

    def send_command(self, text):
        payload = text.rstrip("\n") + "\n"
        self.vte.feed_child(payload.encode("utf-8"))
        self.vte.grab_focus()


class CoilWindow(Gtk.Window):
    def __init__(self):
        super().__init__(title=f"Coil v{get_local_version()}")
        self.set_default_size(1180, 720)
        self.set_position(Gtk.WindowPosition.CENTER)
        self.connect("delete-event", lambda *_: Gtk.main_quit())
        self.connect("key-press-event", self._on_window_key)

        self.items = []

        hb = Gtk.HeaderBar(show_close_button=True, title="Coil", subtitle="Sysadmin Terminal & Playbook Workbench")
        self.set_titlebar(hb)

        btn_toggle = Gtk.Button.new_from_icon_name("view-sidetree-symbolic", Gtk.IconSize.BUTTON)
        btn_toggle.set_tooltip_text("Toggle Playbook Sidebar (Ctrl+B)")
        btn_toggle.connect("clicked", lambda *_: self.toggle_sidebar())
        hb.pack_start(btn_toggle)

        btn_new_tab = Gtk.Button.new_from_icon_name("tab-new-symbolic", Gtk.IconSize.BUTTON)
        btn_new_tab.set_tooltip_text("New Local Terminal Tab (Ctrl+Shift+T)")
        btn_new_tab.connect("clicked", lambda *_: self.add_terminal_tab("local"))
        hb.pack_start(btn_new_tab)

        self.ssh_btn = Gtk.MenuButton()
        self.ssh_btn.set_tooltip_text("Open SSH Host in New Tab")
        ssh_box = Gtk.Box(spacing=4)
        ssh_box.pack_start(Gtk.Image.new_from_icon_name("network-server-symbolic", Gtk.IconSize.BUTTON), False, False, 0)
        ssh_box.pack_start(Gtk.Label(label="SSH"), False, False, 0)
        self.ssh_btn.add(ssh_box)
        hb.pack_start(self.ssh_btn)

        menu_btn = Gtk.MenuButton()
        menu_btn.set_image(Gtk.Image.new_from_icon_name("open-menu-symbolic", Gtk.IconSize.BUTTON))
        menu_btn.set_popover(self._build_menu_popover())
        hb.pack_end(menu_btn)

        self.paned = Gtk.Paned(orientation=Gtk.Orientation.HORIZONTAL)
        self.paned.set_position(310)
        self.add(self.paned)

        self.sidebar = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6, border_width=8)
        self.paned.pack1(self.sidebar, resize=False, shrink=False)

        self.search_entry = Gtk.SearchEntry(placeholder_text="Filter playbooks (Ctrl+K)...")
        self.search_entry.connect("changed", lambda *_: self.filter_store.refilter())
        self.search_entry.connect("activate", self._on_search_activate)
        self.sidebar.pack_start(self.search_entry, False, False, 0)

        self.store = Gtk.ListStore(str, str, str, str)
        self.filter_store = self.store.filter_new()
        self.filter_store.set_visible_func(self._filter_func)

        self.tree = Gtk.TreeView(model=self.filter_store)
        self.tree.set_tooltip_column(3)
        self.tree.connect("row-activated", self._on_row_activated)

        r_name = Gtk.CellRendererText(ellipsize=Pango.EllipsizeMode.END)
        col_name = Gtk.TreeViewColumn("Playbook", r_name, text=0)
        col_name.set_expand(True)
        col_name.set_resizable(True)

        col_cat = Gtk.TreeViewColumn("Group", Gtk.CellRendererText(), text=1)
        col_cat.set_resizable(True)

        self.tree.append_column(col_name)
        self.tree.append_column(col_cat)

        scroll = Gtk.ScrolledWindow()
        scroll.set_vexpand(True)
        scroll.add(self.tree)
        self.sidebar.pack_start(scroll, True, True, 0)

        bar = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        btn_run = Gtk.Button(label="Run in Tab")
        btn_run.get_style_context().add_class("suggested-action")
        btn_run.connect("clicked", lambda *_: self._run_selected())
        bar.pack_start(btn_run, True, True, 0)

        btn_ol = Gtk.Button(label="One-Liners")
        btn_ol.connect("clicked", lambda *_: self._open_oneliners())
        bar.pack_start(btn_ol, False, False, 0)

        btn_rec = Gtk.Button(label="Recipes")
        btn_rec.connect("clicked", lambda *_: self._open_recipes())
        bar.pack_start(btn_rec, False, False, 0)

        self.sidebar.pack_start(bar, False, False, 0)

        self.notebook = Gtk.Notebook()
        self.notebook.set_scrollable(True)
        self.paned.pack2(self.notebook, resize=True, shrink=False)

        self.reload_library()
        self.rebuild_ssh_menu()
        self.add_terminal_tab("local")

    def _build_menu_popover(self):
        pop = Gtk.Popover()
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, border_width=8)
        pop.add(box)

        actions = [
            ("Manage One-Liners...", self._open_oneliners),
            ("Manage Recipes...", self._open_recipes),
            ("SSH Config Manager...", self._open_connections),
            (None, None),
            ("Import Library (JSON)...", self._on_import),
            ("Export Library (JSON)...", self._on_export),
            (None, None),
            ("Settings & Updates...", self._open_settings),
        ]
        for label, cb in actions:
            if label is None:
                box.pack_start(Gtk.Separator(), False, False, 4)
                continue
            btn = Gtk.ModelButton(label=label)
            btn.connect("clicked", lambda *_, fn=cb: (pop.popdown(), fn()))
            box.pack_start(btn, False, False, 0)
        box.show_all()
        return pop

    def rebuild_ssh_menu(self):
        menu = Gtk.Menu()
        hosts = parse_ssh_config()
        if not hosts:
            empty = Gtk.MenuItem(label="(No hosts in ~/.ssh/config)")
            empty.set_sensitive(False)
            menu.append(empty)
        else:
            for h in hosts:
                pattern = h["Host"]
                if "*" in pattern or "?" in pattern:
                    continue
                item = Gtk.MenuItem(label=pattern)
                item.connect("activate", lambda *_, host=pattern: self.add_terminal_tab(host, cmd=f"ssh {host}"))
                menu.append(item)
        menu.append(Gtk.SeparatorMenuItem())
        manage = Gtk.MenuItem(label="Edit ~/.ssh/config...")
        manage.connect("activate", lambda *_: self._open_connections())
        menu.append(manage)
        menu.show_all()
        self.ssh_btn.set_popup(menu)

    def reload_library(self):
        self.items = []
        self.store.clear()
        for r in get_recipes():
            self.items.append({
                "label": r["name"],
                "category": "Recipe",
                "type": "recipe",
                "oneliners": r["oneliners"],
                "description": " -> ".join(r["oneliners"]),
            })
            self.store.append([r["name"], "Recipe", "recipe", " -> ".join(r["oneliners"])])

        for ol in get_oneliners():
            cat = ol["category"] or "Uncategorized"
            self.items.append({
                "label": ol["name"],
                "category": cat,
                "type": "oneliner",
                "command": ol["command"],
                "description": ol.get("description") or "",
            })
            self.store.append([ol["name"], cat, "oneliner", ol.get("description") or ""])

    def _filter_func(self, model, treeiter, _):
        q = self.search_entry.get_text().strip().lower()
        if not q:
            return True
        name = (model[treeiter][0] or "").lower()
        cat = (model[treeiter][1] or "").lower()
        desc = (model[treeiter][3] or "").lower()
        return q in name or q in cat or q in desc

    def _on_search_activate(self, _):
        first = self.filter_store.get_iter_first()
        if first:
            self.tree.get_selection().select_iter(first)
            self._run_selected()

    def _on_row_activated(self, tree, path, _col):
        model = tree.get_model()
        it = model.get_iter(path)
        self.execute_item(model[it][0], model[it][2])

    def _run_selected(self):
        model, it = self.tree.get_selection().get_selected()
        if it:
            self.execute_item(model[it][0], model[it][2])

    def execute_item(self, label, item_type):
        item = next((i for i in self.items if i["label"] == label and i["type"] == item_type), None)
        if not item:
            return

        if item["type"] == "oneliner":
            cmd = item["command"]
        else:
            steps = []
            for ol_name in item["oneliners"]:
                ol = next((i for i in self.items if i["label"] == ol_name and i["type"] == "oneliner"), None)
                if ol:
                    safe_lbl = ol_name.replace("'", "'\\''")
                    steps.append(f"printf '\\n=== %s ===\\n' '{safe_lbl}'\n{ol['command']}")
            cmd = "\n".join(steps)

        if not cmd:
            return

        cmd = apply_bootstrap(cmd)
        cmd = resolve_variables_dialog(self, cmd)
        if cmd is None:
            return

        tab = self.current_terminal()
        if not tab:
            tab = self.add_terminal_tab("local")
        tab.send_command(cmd)

    def current_terminal(self):
        idx = self.notebook.get_current_page()
        if idx < 0:
            return None
        return self.notebook.get_nth_page(idx)

    def add_terminal_tab(self, title, cmd=None):
        tab = TerminalTab(cmd=cmd, on_exit=self._close_tab_widget)

        tab_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        lbl = Gtk.Label(label=title)
        btn_close = Gtk.Button.new_from_icon_name("window-close-symbolic", Gtk.IconSize.MENU)
        btn_close.set_relief(Gtk.ReliefStyle.NONE)
        btn_close.connect("clicked", lambda *_: self._close_tab_widget(tab))
        tab_box.pack_start(lbl, False, False, 0)
        tab_box.pack_start(btn_close, False, False, 0)
        tab_box.show_all()

        idx = self.notebook.append_page(tab, tab_box)
        self.notebook.set_tab_reorderable(tab, True)
        self.notebook.show_all()
        self.notebook.set_current_page(idx)
        tab.vte.grab_focus()
        return tab

    def _close_tab_widget(self, tab):
        idx = self.notebook.page_num(tab)
        if idx >= 0:
            self.notebook.remove_page(idx)
        if self.notebook.get_n_pages() == 0:
            self.add_terminal_tab("local")

    def toggle_sidebar(self):
        self.sidebar.set_visible(not self.sidebar.get_visible())

    def _on_window_key(self, _widget, event):
        ctrl = bool(event.state & Gdk.ModifierType.CONTROL_MASK)
        shift = bool(event.state & Gdk.ModifierType.SHIFT_MASK)
        if ctrl and not shift and event.keyval in (Gdk.KEY_b, Gdk.KEY_B):
            self.toggle_sidebar()
            return True
        if ctrl and not shift and event.keyval in (Gdk.KEY_k, Gdk.KEY_K):
            self.sidebar.set_visible(True)
            self.search_entry.grab_focus()
            return True
        if ctrl and shift and event.keyval in (Gdk.KEY_T, Gdk.KEY_t):
            self.add_terminal_tab("local")
            return True
        return False

    def _open_oneliners(self):
        from coil.ui.oneliners import PlaysWindow
        w = PlaysWindow()
        w.connect("destroy", lambda *_: self.reload_library())
        w.show_all()

    def _open_recipes(self):
        from coil.ui.recipes import RecipesWindow
        w = RecipesWindow()
        w.connect("destroy", lambda *_: self.reload_library())
        w.show_all()

    def _open_connections(self):
        from coil.ui.connections import ConnectionsWindow
        w = ConnectionsWindow()
        w.connect("destroy", lambda *_: self.rebuild_ssh_menu())
        w.show_all()

    def _open_settings(self):
        from coil.ui.settings import SettingsWindow
        w = SettingsWindow(self)
        w.show_all()

    def _on_export(self):
        dlg = Gtk.FileChooserDialog(title="Export Library", transient_for=self, action=Gtk.FileChooserAction.SAVE)
        dlg.add_buttons(Gtk.STOCK_CANCEL, Gtk.ResponseType.CANCEL, Gtk.STOCK_SAVE, Gtk.ResponseType.OK)
        dlg.set_current_name("coil-library.json")
        if dlg.run() == Gtk.ResponseType.OK:
            export_data(dlg.get_filename())
        dlg.destroy()

    def _on_import(self):
        dlg = Gtk.FileChooserDialog(title="Import Library", transient_for=self, action=Gtk.FileChooserAction.OPEN)
        dlg.add_buttons(Gtk.STOCK_CANCEL, Gtk.ResponseType.CANCEL, Gtk.STOCK_OPEN, Gtk.ResponseType.OK)
        f = Gtk.FileFilter()
        f.set_name("JSON files")
        f.add_pattern("*.json")
        dlg.add_filter(f)
        if dlg.run() == Gtk.ResponseType.OK:
            path = dlg.get_filename()
            dlg.hide()
            added, skipped = import_data(path)
            if skipped:
                q = Gtk.MessageDialog(
                    transient_for=self, message_type=Gtk.MessageType.QUESTION, buttons=Gtk.ButtonsType.YES_NO,
                    text=f"Imported {added} new item(s). Replace {skipped} existing item(s)?"
                )
                if q.run() == Gtk.ResponseType.YES:
                    import_data(path, overwrite=True)
                q.destroy()
            self.reload_library()
        dlg.destroy()


class CoilApp:
    def __init__(self):
        init_db()
        self.win = CoilWindow()

    def run(self):
        signal.signal(signal.SIGINT, signal.SIG_DFL)
        self.win.show_all()
        Gtk.main()
