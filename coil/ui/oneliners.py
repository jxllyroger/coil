# ui/oneliners.py - One Liners modal

import gi
gi.require_version('Gtk', '3.0')
from gi.repository import Gtk, GLib, Pango

from coil.db import (get_oneliners, save_oneliner, delete_oneliner,
                      NameExistsError, recipes_using, get_setting)


class PlaysWindow(Gtk.Window):
    def __init__(self):
        super().__init__(title="One Liners")
        self.set_default_size(900, 520)
        self.set_border_width(10)
        self.set_position(Gtk.WindowPosition.CENTER)

        self.active_category = "All"
        self.all_items = []
        self._confirm_target = None
        self._confirm_timer = None

        hbox = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=10)
        self.add(hbox)

        # --- Left Sidebar (Categories) ---
        sidebar_scroll = Gtk.ScrolledWindow()
        sidebar_scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        sidebar_scroll.set_min_content_width(150)

        self.cat_store = Gtk.ListStore(str)
        self.cat_tree = Gtk.TreeView(model=self.cat_store)
        self.cat_tree.set_headers_visible(False)
        self.cat_tree.append_column(Gtk.TreeViewColumn("", Gtk.CellRendererText(), text=0))
        self.cat_tree.connect("cursor-changed", self.on_category_changed)
        sidebar_scroll.add(self.cat_tree)
        hbox.pack_start(sidebar_scroll, False, False, 0)

        # --- Right Side (Search + Table + Buttons) ---
        vbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        hbox.pack_start(vbox, True, True, 0)

        self.search = Gtk.Entry()
        self.search.set_placeholder_text("Filter by name, category, or description...")
        self.search.connect("changed", self.on_search_changed)
        vbox.pack_start(self.search, False, False, 0)

        self.store = Gtk.ListStore(str, str, str)
        self.filter_store = self.store.filter_new()
        self.filter_store.set_visible_func(self.filter_func)

        self.tree = Gtk.TreeView(model=self.filter_store)
        self.tree.connect("row-activated", lambda *_: self.on_edit(None))
        self.tree.connect("cursor-changed", lambda *_: self._reset_del())

        col_name = Gtk.TreeViewColumn("Name", Gtk.CellRendererText(), text=0)
        col_name.set_resizable(True)
        col_name.set_min_width(180)

        col_cat = Gtk.TreeViewColumn("Category", Gtk.CellRendererText(), text=1)
        col_cat.set_resizable(True)
        col_cat.set_min_width(130)

        desc_renderer = Gtk.CellRendererText()
        desc_renderer.set_property("ellipsize", Pango.EllipsizeMode.END)
        col_desc = Gtk.TreeViewColumn("Description", desc_renderer, text=2)
        col_desc.set_resizable(True)
        col_desc.set_expand(True)
        self.tree.set_tooltip_column(2)

        self.tree.append_column(col_name)
        self.tree.append_column(col_cat)
        self.tree.append_column(col_desc)

        scroll = Gtk.ScrolledWindow()
        scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        scroll.set_vexpand(True)
        scroll.add(self.tree)
        vbox.pack_start(scroll, True, True, 0)

        btn_box = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
        vbox.pack_start(btn_box, False, False, 0)

        btn_add = Gtk.Button(label="+")
        btn_add.connect("clicked", self.on_add)
        btn_box.pack_start(btn_add, False, False, 0)

        btn_edit = Gtk.Button(label="Edit")
        btn_edit.connect("clicked", self.on_edit)
        btn_box.pack_start(btn_edit, False, False, 0)

        self.btn_delete = Gtk.Button(label="-")
        self.btn_delete.connect("clicked", self.on_delete)
        btn_box.pack_start(self.btn_delete, False, False, 0)

        self.refresh()
        self.search.grab_focus()

    def refresh(self):
        prev_cat = self.active_category
        self.all_items = get_oneliners()

        self.cat_store.clear()
        self.cat_store.append(["All"])

        cats = sorted(set(
            (ol["category"] or "").strip() for ol in self.all_items
            if (ol["category"] or "").strip()
        ))
        for cat in cats:
            self.cat_store.append([cat])

        if any(not (ol["category"] or "").strip() for ol in self.all_items):
            self.cat_store.append(["Uncategorized"])

        self.store.clear()
        for ol in self.all_items:
            cat = (ol["category"] or "").strip() or "Uncategorized"
            self.store.append([ol["name"], cat, ol.get("description", "")])

        restored = False
        for i, row in enumerate(self.cat_store):
            if row[0] == prev_cat:
                self.cat_tree.get_selection().select_path(Gtk.TreePath.new_from_indices([i]))
                self.active_category = prev_cat
                restored = True
                break
        if not restored:
            self.active_category = "All"
            self.cat_tree.get_selection().select_path(Gtk.TreePath.new_first())

        self.filter_store.refilter()

    def on_category_changed(self, tree):
        model, treeiter = tree.get_selection().get_selected()
        if treeiter:
            self.active_category = model[treeiter][0]
            self.filter_store.refilter()

    def on_search_changed(self, _):
        self.filter_store.refilter()

    def filter_func(self, model, treeiter, _data):
        name = (model[treeiter][0] or "").lower()
        cat = (model[treeiter][1] or "").lower()
        desc = (model[treeiter][2] or "").lower()

        if self.active_category != "All" and cat != self.active_category.lower():
            return False

        query = self.search.get_text().strip().lower()
        if query:
            return query in name or query in cat or query in desc

        return True

    def get_selected(self):
        model, treeiter = self.tree.get_selection().get_selected()
        if treeiter:
            return model[treeiter][0]
        return None

    def on_add(self, _):
        OnelinerDialog(self, None).run_and_save()
        self.refresh()

    def on_edit(self, _):
        name = self.get_selected()
        if not name:
            return
        oneliners = {ol["name"]: ol for ol in self.all_items}
        OnelinerDialog(self, oneliners.get(name)).run_and_save()
        self.refresh()

    def _reset_del(self):
        if self._confirm_timer is not None:
            GLib.source_remove(self._confirm_timer)
            self._confirm_timer = None
        self._confirm_target = None
        self.btn_delete.set_label("-")
        self.btn_delete.set_tooltip_text(None)
        self.btn_delete.get_style_context().remove_class("destructive-action")
        return False

    def on_delete(self, _):
        name = self.get_selected()
        if not name:
            return
        if self._confirm_target == name:
            self._reset_del()
            delete_oneliner(name)
            self.refresh()
        else:
            self._reset_del()
            self._confirm_target = name
            users = recipes_using(name)
            note = ""
            if users:
                note = f" - used in {len(users)} recipe{'s' if len(users) != 1 else ''}"
            if (get_setting("bootstrap_script") or "") == name:
                note += " + is your bootstrap script"
            self.btn_delete.set_label(f"Confirm delete '{name}'{note}?")
            self.btn_delete.set_tooltip_text(", ".join(users) if users else None)
            self.btn_delete.get_style_context().add_class("destructive-action")
            self._confirm_timer = GLib.timeout_add(3000, self._reset_del)

class OnelinerDialog:
    def __init__(self, parent, oneliner):
        self.original_name = oneliner["name"] if oneliner else None
        self.dialog = Gtk.Dialog(
            title="Edit One Liner" if oneliner else "Add One Liner",
            transient_for=parent,
            modal=True
        )
        self.dialog.set_default_size(820, 460)
        self.dialog.add_buttons(
            Gtk.STOCK_CANCEL, Gtk.ResponseType.CANCEL,
            Gtk.STOCK_OK, Gtk.ResponseType.OK
        )

        grid = Gtk.Grid()
        grid.set_row_spacing(10)
        grid.set_column_spacing(10)
        grid.set_border_width(15)

        lbl_name = Gtk.Label(label="Name:", xalign=0)
        self.entry_name = Gtk.Entry()
        self.entry_name.set_hexpand(True)

        lbl_command = Gtk.Label(label="Command:", xalign=0)
        self.entry_command = Gtk.TextView()
        self.entry_command.set_hexpand(True)
        self.entry_command.set_vexpand(True)
        self.entry_command.set_wrap_mode(Gtk.WrapMode.WORD_CHAR)
        cmd_scroll = Gtk.ScrolledWindow()
        cmd_scroll.set_min_content_height(220)
        cmd_scroll.set_hexpand(True)
        cmd_scroll.add(self.entry_command)

        lbl_category = Gtk.Label(label="Category:", xalign=0)
        self.entry_category = Gtk.Entry()
        self.entry_category.set_hexpand(True)

        lbl_description = Gtk.Label(label="Description:", xalign=0)
        self.entry_description = Gtk.Entry()
        self.entry_description.set_hexpand(True)
        self.entry_description.set_placeholder_text("Usage, args, examples...")

        if oneliner:
            self.entry_name.set_text(oneliner["name"])
            self.entry_command.get_buffer().set_text(oneliner["command"])
            self.entry_category.set_text(oneliner["category"] or "")
            self.entry_description.set_text(oneliner.get("description") or "")

        grid.attach(lbl_name, 0, 0, 1, 1)
        grid.attach(self.entry_name, 1, 0, 1, 1)
        grid.attach(lbl_command, 0, 1, 1, 1)
        grid.attach(cmd_scroll, 1, 1, 1, 1)
        grid.attach(lbl_category, 0, 2, 1, 1)
        grid.attach(self.entry_category, 1, 2, 1, 1)
        grid.attach(lbl_description, 0, 3, 1, 1)
        grid.attach(self.entry_description, 1, 3, 1, 1)

        self.dialog.get_content_area().add(grid)
        self.dialog.show_all()

    def _error(self, msg):
        dlg = Gtk.MessageDialog(transient_for=self.dialog, message_type=Gtk.MessageType.ERROR,
                                buttons=Gtk.ButtonsType.OK, text=msg)
        dlg.run()
        dlg.destroy()

    def _confirm(self, msg):
        dlg = Gtk.MessageDialog(transient_for=self.dialog, message_type=Gtk.MessageType.QUESTION,
                                buttons=Gtk.ButtonsType.YES_NO, text=msg)
        resp = dlg.run()
        dlg.destroy()
        return resp == Gtk.ResponseType.YES

    def run_and_save(self):
        while True:
            response = self.dialog.run()
            if response != Gtk.ResponseType.OK:
                break
            name = self.entry_name.get_text().strip()
            buf = self.entry_command.get_buffer()
            command = buf.get_text(buf.get_start_iter(), buf.get_end_iter(), False).strip()
            category = self.entry_category.get_text().strip()
            description = self.entry_description.get_text().strip()
            if not (name and command):
                self._error("Name and command are both required.")
                continue
            try:
                try:
                    save_oneliner(name, command, category, description, self.original_name)
                except NameExistsError:
                    if self.original_name is not None:
                        raise
                    if not self._confirm(f"A one-liner named '{name}' already exists. Replace it?"):
                        continue
                    save_oneliner(name, command, category, description, self.original_name, overwrite=True)
                break
            except NameExistsError:
                self._error(f"A one-liner named '{name}' already exists. Pick a different name.")
            except Exception as e:
                self._error(f"Failed to save:\n{e}")
        self.dialog.destroy()
