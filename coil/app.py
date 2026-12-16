# app.py - Main GTK3 + VTE Workbench Window for Coil
import os
import re
import signal
import socket
import threading
import gi
gi.require_version("Gtk", "3.0")
gi.require_version("Vte", "2.91")
from gi.repository import Gtk, Gdk, GLib, Pango, Vte

from coil.db import (
    init_db, get_oneliners, get_recipes, get_setting, save_setting,
    apply_bootstrap, export_data, import_data, toggle_pin
)
from coil.sshconfig import parse_ssh_config
from coil.updater import get_local_version
from coil.themes import apply_vte_theme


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


class TerminalPane(Gtk.Frame):
    def __init__(self, split_tab, cmd=None, cwd=None):
        super().__init__()
        self.split_tab = split_tab
        self.set_shadow_type(Gtk.ShadowType.ETCHED_IN)

        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.add(scroll)

        self.vte = Vte.Terminal()
        self.vte.set_scroll_on_output(True)
        self.vte.set_scroll_on_keystroke(True)
        self.vte.set_mouse_autohide(True)
        self.apply_preferences()
        scroll.add(self.vte)

        self.vte.connect("focus-in-event", lambda *_: self.split_tab.set_active_pane(self))
        self.vte.connect("key-press-event", self._on_key_press)
        self.vte.connect("button-press-event", self._on_button_press)
        self.vte.connect("window-title-changed", lambda v: self.split_tab.on_pane_title(self, v.get_window_title()))
        self.vte.connect("child-exited", lambda *_: self.split_tab.close_pane(self))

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
        apply_vte_theme(self.vte, get_setting("theme") or "Coil Dark")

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
        if ctrl_shift and event.keyval in (Gdk.KEY_E, Gdk.KEY_e):
            self.split_tab.split_pane(self, Gtk.Orientation.HORIZONTAL)
            return True
        if ctrl_shift and event.keyval in (Gdk.KEY_O, Gdk.KEY_o):
            self.split_tab.split_pane(self, Gtk.Orientation.VERTICAL)
            return True
        if ctrl_shift and event.keyval in (Gdk.KEY_W, Gdk.KEY_w):
            self.split_tab.close_pane(self)
            return True
        return False

    def _on_button_press(self, _widget, event):
        if event.button != 3:
            return False
        menu = Gtk.Menu()
        items = [
            ("Copy", lambda: self.vte.copy_clipboard_format(Vte.Format.TEXT)),
            ("Paste", lambda: self.vte.paste_clipboard()),
            (None, None),
            ("Split Right (Ctrl+Shift+E)", lambda: self.split_tab.split_pane(self, Gtk.Orientation.HORIZONTAL)),
            ("Split Down (Ctrl+Shift+O)", lambda: self.split_tab.split_pane(self, Gtk.Orientation.VERTICAL)),
            ("Close Split (Ctrl+Shift+W)", lambda: self.split_tab.close_pane(self)),
        ]
        for lbl, fn in items:
            if lbl is None:
                menu.append(Gtk.SeparatorMenuItem())
            else:
                mi = Gtk.MenuItem(label=lbl)
                mi.connect("activate", lambda *_, cb=fn: cb())
                menu.append(mi)
        menu.show_all()
        menu.popup_at_pointer(event)
        return True

    def send_command(self, text):
        payload = text.rstrip("\n") + "\n"
        self.vte.feed_child(payload.encode("utf-8"))
        self.vte.grab_focus()


class SplitTab(Gtk.Box):
    def __init__(self, cmd=None, cwd=None, on_exit=None, on_title_change=None):
        super().__init__(orientation=Gtk.Orientation.VERTICAL)
        self.on_exit = on_exit
        self.on_title_change = on_title_change
        self.custom_title = False
        self.panes = []

        first = TerminalPane(self, cmd=cmd, cwd=cwd)
        self.panes.append(first)
        self.active_pane = first
        self.pack_start(first, True, True, 0)
        self._refresh_borders()

    def set_active_pane(self, pane):
        self.active_pane = pane
        self._refresh_borders()

    def _refresh_borders(self):
        multi = len(self.panes) > 1
        for p in self.panes:
            ctx = p.get_style_context()
            if multi and p is self.active_pane:
                ctx.add_class("suggested-action")
            else:
                ctx.remove_class("suggested-action")

    def on_pane_title(self, pane, raw_title):
        if pane is self.active_pane and self.on_title_change:
            self.on_title_change(self, raw_title)

    def split_pane(self, target_pane, orientation):
        parent = target_pane.get_parent()
        if not parent:
            return
        new_pane = TerminalPane(self)
        self.panes.append(new_pane)

        paned = Gtk.Paned(orientation=orientation)
        if isinstance(parent, Gtk.Paned):
            is_first = (parent.get_child1() is target_pane)
            alloc = target_pane.get_allocation()
            parent.remove(target_pane)
            paned.pack1(target_pane, resize=True, shrink=False)
            paned.pack2(new_pane, resize=True, shrink=False)
            if is_first:
                parent.pack1(paned, resize=True, shrink=False)
            else:
                parent.pack2(paned, resize=True, shrink=False)
            paned.set_position((alloc.width if orientation == Gtk.Orientation.HORIZONTAL else alloc.height) // 2)
        else:
            alloc = self.get_allocation()
            self.remove(target_pane)
            paned.pack1(target_pane, resize=True, shrink=False)
            paned.pack2(new_pane, resize=True, shrink=False)
            self.pack_start(paned, True, True, 0)
            paned.set_position((alloc.width if orientation == Gtk.Orientation.HORIZONTAL else alloc.height) // 2)

        self.show_all()
        self.set_active_pane(new_pane)
        new_pane.vte.grab_focus()

    def close_pane(self, pane):
        if pane not in self.panes:
            return
        self.panes.remove(pane)
        if not self.panes:
            if self.on_exit:
                self.on_exit(self)
            return

        parent = pane.get_parent()
        if isinstance(parent, Gtk.Paned):
            sibling = parent.get_child2() if parent.get_child1() is pane else parent.get_child1()
            parent.remove(pane)
            if sibling:
                parent.remove(sibling)
            grandparent = parent.get_parent()
            if isinstance(grandparent, Gtk.Paned):
                is_first = (grandparent.get_child1() is parent)
                grandparent.remove(parent)
                if sibling:
                    if is_first:
                        grandparent.pack1(sibling, resize=True, shrink=False)
                    else:
                        grandparent.pack2(sibling, resize=True, shrink=False)
            elif grandparent is self:
                self.remove(parent)
                if sibling:
                    self.pack_start(sibling, True, True, 0)

        self.active_pane = self.panes[-1]
        self._refresh_borders()
        self.show_all()
        self.active_pane.vte.grab_focus()

    def apply_preferences(self):
        for p in self.panes:
            p.apply_preferences()

    def send_command(self, text):
        if self.active_pane:
            self.active_pane.send_command(text)

    @property
    def vte(self):
        return self.active_pane.vte


class CoilWindow(Gtk.Window):
    def __init__(self):
        super().__init__(title=f"Coil v{get_local_version()}")
        self.set_default_size(1180, 720)
        self.set_position(Gtk.WindowPosition.CENTER)
        icon_path = os.path.join(os.path.dirname(__file__), "assets", "coil.svg")
        if os.path.exists(icon_path):
            try:
                self.set_icon_from_file(icon_path)
            except Exception:
                pass
        self.connect("delete-event", lambda *_: Gtk.main_quit())
        self.connect("key-press-event", self._on_window_key)

        self.items = []

        self.main_vbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=0)
        self.add(self.main_vbox)

        hb = Gtk.ActionBar()
        self.header_bar = hb
        self.main_vbox.pack_start(hb, False, False, 0)

        theme = Gtk.IconTheme.get_default()
        toggle_icon = next((n for n in ("sidebar-show-symbolic", "view-list-symbolic", "open-menu-symbolic") if theme.has_icon(n)), "view-list-symbolic")
        btn_toggle = Gtk.Button.new_from_icon_name(toggle_icon, Gtk.IconSize.BUTTON)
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

        self.broadcast_btn = Gtk.ToggleButton(label="Broadcast: OFF")
        self.broadcast_btn.set_tooltip_text("When ON, playbooks run in ALL open terminal tabs simultaneously")
        self.broadcast_btn.connect("toggled", self._on_broadcast_toggled)
        hb.pack_end(self.broadcast_btn)

        self.paned = Gtk.Paned(orientation=Gtk.Orientation.HORIZONTAL)
        self.paned.set_position(310)
        self.main_vbox.pack_start(self.paned, True, True, 0)

        self.sidebar = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6, border_width=8)
        self.sidebar.set_no_show_all(True)
        self.paned.pack1(self.sidebar, resize=False, shrink=False)

        self.search_entry = Gtk.SearchEntry(placeholder_text="Filter playbooks (Ctrl+K)...")
        self.search_entry.connect("changed", lambda *_: self.reload_library())
        self.search_entry.connect("activate", self._on_search_activate)
        self.sidebar.pack_start(self.search_entry, False, False, 0)

        # Columns: display_label, actual_name, item_type ("folder"|"recipe"|"oneliner"), tooltip, is_pinned
        self.store = Gtk.TreeStore(str, str, str, str, bool)
        self.tree = Gtk.TreeView(model=self.store)
        self.tree.set_headers_visible(False)
        self.tree.set_tooltip_column(3)
        self.tree.set_enable_tree_lines(True)
        self.tree.connect("row-activated", self._on_row_activated)
        self.tree.connect("button-press-event", self._on_tree_button)

        r_name = Gtk.CellRendererText(ellipsize=Pango.EllipsizeMode.END)
        col_name = Gtk.TreeViewColumn("Playbook", r_name, markup=0)
        col_name.set_expand(True)
        self.tree.append_column(col_name)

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
        menu_btn = Gtk.MenuButton()
        menu_btn.set_relief(Gtk.ReliefStyle.NONE)
        menu_btn.set_tooltip_text("Coil Menu")
        menu_btn.set_image(Gtk.Image.new_from_icon_name("open-menu-symbolic", Gtk.IconSize.BUTTON))
        menu_btn.set_popover(self._build_menu_popover())
        menu_btn.show_all()
        self.notebook.set_action_widget(menu_btn, Gtk.PackType.END)
        self.paned.pack2(self.notebook, resize=True, shrink=False)

        self.reload_library()
        self.rebuild_ssh_menu()
        self.add_terminal_tab("local")
        self._sidebar_open = (get_setting("sidebar_visible") or "true") == "true"
        for child in self.sidebar.get_children():
            child.show_all()
        self.sidebar.set_visible(self._sidebar_open)
        self._dropdown_active = False
        self.apply_dropdown_mode()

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

    def _esc(self, text):
        return GLib.markup_escape_text(text or "")

    def reload_library(self):
        expanded = set()
        self.store.foreach(lambda m, p, it: expanded.add(m[it][1]) if (m[it][2] == "folder" and self.tree.row_expanded(p)) else False)
        if not expanded:
            expanded = {"★ Pinned", "Recipes"}

        q = self.search_entry.get_text().strip().lower() if hasattr(self, "search_entry") else ""
        self.items = []
        self.store.clear()

        recipes = get_recipes()
        oneliners = get_oneliners()

        for r in recipes:
            self.items.append({
                "label": r["name"],
                "category": "Recipes",
                "type": "recipe",
                "pinned": bool(r.get("pinned")),
                "oneliners": r["oneliners"],
                "description": " -> ".join(r["oneliners"]),
            })
        for ol in oneliners:
            cat = (ol["category"] or "").strip() or "Uncategorized"
            self.items.append({
                "label": ol["name"],
                "category": cat,
                "type": "oneliner",
                "pinned": bool(ol.get("pinned")),
                "command": ol["command"],
                "description": ol.get("description") or "",
            })

        def matches(it):
            if not q:
                return True
            return (q in it["label"].lower()
                    or q in it["category"].lower()
                    or q in it["description"].lower())

        def add_leaf(parent_iter, it):
            prefix = "▸ " if it["type"] == "recipe" else "• "
            tip = self._esc(it["description"] or it.get("command", ""))
            self.store.append(parent_iter, [f"{prefix}{self._esc(it['label'])}", it["label"], it["type"], tip, it["pinned"]])

        # 1. Pinned section
        pinned_items = [i for i in self.items if i["pinned"] and matches(i)]
        if pinned_items:
            p_iter = self.store.append(None, [f"<b>★ Pinned ({len(pinned_items)})</b>", "★ Pinned", "folder", "Pinned favorites", False])
            for it in pinned_items:
                add_leaf(p_iter, it)

        # 2. Recipes section
        rec_items = [i for i in self.items if i["type"] == "recipe" and matches(i)]
        if rec_items:
            r_iter = self.store.append(None, [f"<b>Recipes ({len(rec_items)})</b>", "Recipes", "folder", "Multi-step command recipes", False])
            for it in rec_items:
                add_leaf(r_iter, it)

        # 3. One-Liner categories
        cats = sorted(set(i["category"] for i in self.items if i["type"] == "oneliner"))
        for cat in cats:
            c_items = [i for i in self.items if i["type"] == "oneliner" and i["category"] == cat and matches(i)]
            if c_items:
                c_iter = self.store.append(None, [f"<b>{self._esc(cat)} ({len(c_items)})</b>", cat, "folder", f"{cat} one-liners", False])
                for it in c_items:
                    add_leaf(c_iter, it)

        # Expand folders when searching or previously expanded
        row = self.store.get_iter_first()
        while row:
            folder_name = self.store[row][1]
            if q or folder_name in expanded:
                self.tree.expand_row(self.store.get_path(row), False)
            row = self.store.iter_next(row)

    def _on_tree_button(self, tree, event):
        if event.button != 3:
            return False
        hit = tree.get_path_at_pos(int(event.x), int(event.y))
        if not hit:
            return False
        path = hit[0]
        tree.get_selection().select_path(path)
        it = self.store.get_iter(path)
        name, item_type, is_pinned = self.store[it][1], self.store[it][2], self.store[it][4]
        if item_type == "folder":
            return True

        menu = Gtk.Menu()
        pin_item = Gtk.MenuItem(label="Unpin from Top" if is_pinned else "★ Pin to Top")
        pin_item.connect("activate", lambda *_: (toggle_pin(name, item_type), self.reload_library()))
        menu.append(pin_item)

        run_item = Gtk.MenuItem(label="Run in Active Tab")
        run_item.connect("activate", lambda *_: self.execute_item(name, item_type))
        menu.append(run_item)

        menu.show_all()
        menu.popup_at_pointer(event)
        return True

    def _on_search_activate(self, _):
        folder = self.store.get_iter_first()
        while folder:
            child = self.store.iter_children(folder)
            if child:
                self.tree.get_selection().select_iter(child)
                self._run_selected()
                return
            folder = self.store.iter_next(folder)

    def _on_row_activated(self, _tree, path, _col):
        it = self.store.get_iter(path)
        name, item_type = self.store[it][1], self.store[it][2]
        if item_type == "folder":
            if self.tree.row_expanded(path):
                self.tree.collapse_row(path)
            else:
                self.tree.expand_row(path, False)
            return
        self.execute_item(name, item_type)

    def _run_selected(self):
        model, it = self.tree.get_selection().get_selected()
        if it and model[it][2] != "folder":
            self.execute_item(model[it][1], model[it][2])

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

        if self.broadcast_btn.get_active() and self.notebook.get_n_pages() > 0:
            for i in range(self.notebook.get_n_pages()):
                split_tab = self.notebook.get_nth_page(i)
                for pane in split_tab.panes:
                    pane.send_command(cmd)
        else:
            tab = self.current_terminal()
            if not tab:
                tab = self.add_terminal_tab("local")
            tab.send_command(cmd)

    def _on_broadcast_toggled(self, btn):
        if btn.get_active():
            btn.set_label("Broadcast: ON")
            btn.get_style_context().add_class("destructive-action")
        else:
            btn.set_label("Broadcast: OFF")
            btn.get_style_context().remove_class("destructive-action")

    def current_terminal(self):
        idx = self.notebook.get_current_page()
        if idx < 0:
            return None
        return self.notebook.get_nth_page(idx)

    def _on_tab_title_changed(self, tab, raw_title):
        if tab.custom_title or not raw_title:
            return
        clean = raw_title.split(":", 1)[0].strip() or raw_title.strip()
        if len(clean) > 28:
            clean = clean[:25] + "..."
        if hasattr(tab, "title_label"):
            tab.title_label.set_text(clean)

    def _rename_tab_dialog(self, tab):
        dlg = Gtk.Dialog(title="Rename Tab", transient_for=self, modal=True)
        dlg.set_default_size(340, 110)
        dlg.add_buttons(Gtk.STOCK_CANCEL, Gtk.ResponseType.CANCEL, Gtk.STOCK_OK, Gtk.ResponseType.OK)
        entry = Gtk.Entry(text=tab.title_label.get_text(), hexpand=True, margin=12)
        entry.connect("activate", lambda *_: dlg.response(Gtk.ResponseType.OK))
        dlg.get_content_area().add(entry)
        dlg.show_all()
        entry.grab_focus()
        if dlg.run() == Gtk.ResponseType.OK:
            new_name = entry.get_text().strip()
            if new_name:
                tab.custom_title = True
                tab.title_label.set_text(new_name)
            else:
                tab.custom_title = False
        dlg.destroy()

    def add_terminal_tab(self, title, cmd=None):
        tab = SplitTab(cmd=cmd, on_exit=self._close_tab_widget, on_title_change=self._on_tab_title_changed)

        tab_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
        lbl = Gtk.Label(label=title)
        tab.title_label = lbl

        ebox = Gtk.EventBox()
        ebox.add(lbl)
        ebox.set_tooltip_text("Double-click to rename tab")
        ebox.connect("button-press-event", lambda _w, ev: self._rename_tab_dialog(tab) if ev.type == Gdk.EventType._2BUTTON_PRESS else False)

        btn_close = Gtk.Button.new_from_icon_name("window-close-symbolic", Gtk.IconSize.MENU)
        btn_close.set_relief(Gtk.ReliefStyle.NONE)
        btn_close.connect("clicked", lambda *_: self._close_tab_widget(tab))
        tab_box.pack_start(ebox, False, False, 0)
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

    def apply_dropdown_mode(self, force=False):
        enabled = force or (get_setting("dropdown_mode") == "true")
        was_active = getattr(self, "_dropdown_active", False)
        self._dropdown_active = enabled
        was_realized = self.get_realized()
        if was_realized and (enabled != was_active):
            self.hide()
            self.unrealize()

        if enabled:
            try:
                pct = max(20, min(95, int(get_setting("dropdown_height") or "50")))
            except ValueError:
                pct = 50
            self.set_decorated(False)
            self.main_vbox.reorder_child(self.header_bar, 1)
            self.set_keep_above(True)
            self.set_skip_taskbar_hint(True)
            self.stick()
            display = Gdk.Display.get_default()
            mon = display.get_primary_monitor() or display.get_monitor(0)
            if mon:
                geom = mon.get_geometry()
                h = int(geom.height * (pct / 100.0))
                self.resize(geom.width, h)
                self.move(geom.x, geom.y)
        else:
            self.set_decorated(True)
            self.main_vbox.reorder_child(self.header_bar, 1)
            self.set_keep_above(False)
            self.set_skip_taskbar_hint(False)
            self.unstick()
            if was_active:
                self.resize(1180, 720)
                self.set_position(Gtk.WindowPosition.CENTER)

        if was_realized and (enabled != was_active):
            self.show_all()
            self.sidebar.set_visible(self._sidebar_open)
            self.present()

    def toggle_visor(self):
        if self.get_visible() and self.is_active():
            self.hide()
        else:
            if self._dropdown_active:
                self.apply_dropdown_mode(force=True)
            self.show_all()
            self.present()
            tab = self.current_terminal()
            if tab:
                tab.vte.grab_focus()

    def toggle_sidebar(self):
        self._sidebar_open = not self.sidebar.get_visible()
        self.sidebar.set_visible(self._sidebar_open)
        save_setting("sidebar_visible", "true" if self._sidebar_open else "false")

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
        if ctrl and not shift and event.keyval == Gdk.KEY_comma:
            self._open_settings()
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
    def __init__(self, force_dropdown=False, start_hidden=False):
        self.start_hidden = start_hidden
        init_db()
        self.win = CoilWindow()
        self.win.app_ref = self
        if force_dropdown:
            self.win.apply_dropdown_mode(force=True)
        self._hotkey_listener = None
        self._start_ipc_socket()
        self.reload_hotkey()

    def _start_ipc_socket(self):
        sock_path = os.path.expanduser("~/.config/coil/coil.sock")
        try:
            if os.path.exists(sock_path):
                os.remove(sock_path)
        except OSError:
            pass
        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(sock_path)
        srv.listen(4)

        def loop():
            while True:
                try:
                    conn, _ = srv.accept()
                    with conn:
                        data = conn.recv(64)
                        if data == b"TOGGLE":
                            GLib.idle_add(self.win.toggle_visor)
                except OSError:
                    break

        threading.Thread(target=loop, daemon=True).start()

    def reload_hotkey(self):
        if self._hotkey_listener:
            try:
                self._hotkey_listener.stop()
            except Exception:
                pass
            self._hotkey_listener = None
        if not self.win._dropdown_active:
            return
        hk = (get_setting("dropdown_hotkey") or "F12").strip()
        if not hk:
            return
        try:
            from pynput import keyboard
            combo = f"<{hk.lower()}>" if not hk.startswith("<") else hk.lower()
            self._hotkey_listener = keyboard.GlobalHotKeys({
                combo: lambda: GLib.idle_add(self.win.toggle_visor)
            })
            self._hotkey_listener.start()
        except Exception:
            pass

    def run(self):
        signal.signal(signal.SIGINT, signal.SIG_DFL)
        if self.win._dropdown_active:
            self.win.apply_dropdown_mode(force=True)
        if not self.start_hidden:
            self.win.show_all()
            self.win.sidebar.set_visible(self.win._sidebar_open)
        Gtk.main()
