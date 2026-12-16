# ui/settings.py - Settings & Updates dialog for Coil

import os
import threading
import gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, GLib

from coil.db import get_setting, save_setting, get_oneliners
from coil.themes import THEMES
from coil.updater import get_local_version, check_remote_version, apply_github_update, restart_coil, uninstall_coil

class SettingsWindow(Gtk.Window):
    def __init__(self, parent_win):
        super().__init__(title="Coil Settings", transient_for=parent_win, modal=True)
        self.parent_win = parent_win
        self.set_default_size(480, 560)
        self.set_border_width(15)
        self.set_position(Gtk.WindowPosition.CENTER_ON_PARENT)

        vbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        self.add(vbox)

        term_frame = Gtk.Frame(label="Terminal")
        tgrid = Gtk.Grid(row_spacing=10, column_spacing=10, border_width=10)
        term_frame.add(tgrid)
        vbox.pack_start(term_frame, False, False, 0)

        tgrid.attach(Gtk.Label(label="Font:", xalign=0), 0, 0, 1, 1)
        self.entry_font = Gtk.Entry(hexpand=True, text=get_setting("font") or "Monospace 11")
        tgrid.attach(self.entry_font, 1, 0, 1, 1)

        tgrid.attach(Gtk.Label(label="Scrollback Lines:", xalign=0), 0, 1, 1, 1)
        self.entry_scroll = Gtk.Entry(hexpand=True, text=get_setting("scrollback_lines") or "10000")
        tgrid.attach(self.entry_scroll, 1, 1, 1, 1)

        tgrid.attach(Gtk.Label(label="Color Theme:", xalign=0), 0, 2, 1, 1)
        self.combo_theme = Gtk.ComboBoxText(hexpand=True)
        saved_theme = get_setting("theme") or "Coil Dark"
        for idx, tname in enumerate(THEMES.keys()):
            self.combo_theme.append_text(tname)
            if tname == saved_theme:
                self.combo_theme.set_active(idx)
        tgrid.attach(self.combo_theme, 1, 2, 1, 1)

        dd_frame = Gtk.Frame(label="Guake / Drop-Down Mode")
        dgrid = Gtk.Grid(row_spacing=10, column_spacing=10, border_width=10)
        dd_frame.add(dgrid)
        vbox.pack_start(dd_frame, False, False, 0)

        self.chk_dd = Gtk.CheckButton(label="Enable top-of-screen Drop-Down visor mode")
        self.chk_dd.set_active(get_setting("dropdown_mode") == "true")
        dgrid.attach(self.chk_dd, 0, 0, 2, 1)

        dgrid.attach(Gtk.Label(label="Height (%):", xalign=0), 0, 1, 1, 1)
        self.entry_dd_h = Gtk.Entry(hexpand=True, text=get_setting("dropdown_height") or "50")
        dgrid.attach(self.entry_dd_h, 1, 1, 1, 1)

        dgrid.attach(Gtk.Label(label="Toggle Hotkey (or bind 'coil --toggle'):", xalign=0), 0, 2, 1, 1)
        self.entry_dd_hk = Gtk.Entry(hexpand=True, text=get_setting("dropdown_hotkey") or "F12")
        dgrid.attach(self.entry_dd_hk, 1, 2, 1, 1)

        boot_frame = Gtk.Frame(label="Bootstrap (Pre-script)")
        bgrid = Gtk.Grid(row_spacing=10, column_spacing=10, border_width=10)
        boot_frame.add(bgrid)
        vbox.pack_start(boot_frame, False, False, 0)

        self.chk_boot = Gtk.CheckButton(label="Enable Bootstrap injection")
        self.chk_boot.set_active(get_setting("bootstrap_enabled") == "true")
        bgrid.attach(self.chk_boot, 0, 0, 2, 1)

        bgrid.attach(Gtk.Label(label="Script:", xalign=0), 0, 1, 1, 1)
        self.combo_boot = Gtk.ComboBoxText(hexpand=True)
        saved_boot = get_setting("bootstrap_script") or ""
        names = [""] + [ol["name"] for ol in get_oneliners()]
        for idx, n in enumerate(names):
            self.combo_boot.append_text(n)
            if n == saved_boot:
                self.combo_boot.set_active(idx)
        bgrid.attach(self.combo_boot, 1, 1, 1, 1)

        self.chk_smart = Gtk.CheckButton(label="Smart Mode (only inject when command uses $ENV_VARS)")
        self.chk_smart.set_active((get_setting("bootstrap_smart") or "true") == "true")
        bgrid.attach(self.chk_smart, 0, 2, 2, 1)

        upd_frame = Gtk.Frame(label=f"Updates (v{get_local_version()})")
        ubox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, border_width=10)
        upd_frame.add(ubox)
        vbox.pack_start(upd_frame, False, False, 0)

        rbox = Gtk.Box(spacing=8)
        rbox.pack_start(Gtk.Label(label="GitHub Repo:"), False, False, 0)
        self.entry_repo = Gtk.Entry(hexpand=True, text=get_setting("github_repo") or "jxllyroger/coil")
        rbox.pack_start(self.entry_repo, True, True, 0)
        ubox.pack_start(rbox, False, False, 0)

        bbox = Gtk.Box(spacing=8)
        self.btn_upd = Gtk.Button(label="Check for Updates")
        self.btn_upd.connect("clicked", self._on_check_update)
        bbox.pack_start(self.btn_upd, True, True, 0)

        btn_uninst = Gtk.Button(label="Uninstall Coil")
        btn_uninst.get_style_context().add_class("destructive-action")
        btn_uninst.connect("clicked", self._on_uninstall)
        bbox.pack_start(btn_uninst, True, True, 0)
        ubox.pack_start(bbox, False, False, 0)

        btn_save = Gtk.Button(label="Save")
        btn_save.get_style_context().add_class("suggested-action")
        btn_save.connect("clicked", self._save)
        vbox.pack_end(btn_save, False, False, 0)

    def _save(self, _):
        save_setting("font", self.entry_font.get_text().strip() or "Monospace 11")
        save_setting("scrollback_lines", self.entry_scroll.get_text().strip() or "10000")
        save_setting("theme", self.combo_theme.get_active_text() or "Coil Dark")
        save_setting("bootstrap_enabled", "true" if self.chk_boot.get_active() else "false")
        save_setting("bootstrap_script", self.combo_boot.get_active_text() or "")
        save_setting("bootstrap_smart", "true" if self.chk_smart.get_active() else "false")
        save_setting("github_repo", self.entry_repo.get_text().strip() or "jxllyroger/coil")
        save_setting("dropdown_mode", "true" if self.chk_dd.get_active() else "false")
        save_setting("dropdown_height", self.entry_dd_h.get_text().strip() or "50")
        save_setting("dropdown_hotkey", self.entry_dd_hk.get_text().strip() or "F12")
        self.parent_win.apply_dropdown_mode()
        if hasattr(self.parent_win, "app_ref"):
            self.parent_win.app_ref.reload_hotkey()

        for i in range(self.parent_win.notebook.get_n_pages()):
            self.parent_win.notebook.get_nth_page(i).apply_preferences()
        self.destroy()

    def _on_check_update(self, _):
        repo = self.entry_repo.get_text().strip() or "jxllyroger/coil"
        save_setting("github_repo", repo)
        self.btn_upd.set_sensitive(False)
        self.btn_upd.set_label("Checking...")

        def worker():
            try:
                rv = check_remote_version(repo)
                GLib.idle_add(self._checked, repo, get_local_version(), rv, None)
            except Exception as e:
                GLib.idle_add(self._checked, repo, None, None, str(e))

        threading.Thread(target=worker, daemon=True).start()

    def _checked(self, repo, lv, rv, err):
        self.btn_upd.set_sensitive(True)
        self.btn_upd.set_label("Check for Updates")
        if err:
            d = Gtk.MessageDialog(transient_for=self, message_type=Gtk.MessageType.ERROR, buttons=Gtk.ButtonsType.OK, text=err)
            d.run(); d.destroy()
            return
        if rv == lv:
            d = Gtk.MessageDialog(transient_for=self, message_type=Gtk.MessageType.INFO, buttons=Gtk.ButtonsType.OK, text=f"Up to date (v{lv}).")
            d.run(); d.destroy()
            return
        q = Gtk.MessageDialog(transient_for=self, message_type=Gtk.MessageType.QUESTION, buttons=Gtk.ButtonsType.YES_NO, text=f"Update v{lv} -> v{rv}?")
        if q.run() == Gtk.ResponseType.YES:
            apply_github_update(repo)
            restart_coil()
        q.destroy()

    def _on_uninstall(self, _):
        q = Gtk.MessageDialog(transient_for=self, message_type=Gtk.MessageType.QUESTION, buttons=Gtk.ButtonsType.YES_NO, text="Uninstall Coil and delete ~/.config/coil?")
        if q.run() == Gtk.ResponseType.YES:
            uninstall_coil(remove_config=True)
            os._exit(0)
        q.destroy()
