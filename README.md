# Coil

Fast, single-binary Linux native **GTK3 + VTE** tabbed terminal and sysadmin playbook workbench written in Rust.

## Features
- **Native VTE Terminal Tabs & Split Panes:** Open local shells or one-click SSH hosts from `~/.ssh/config` in native terminal tabs (`Ctrl+Shift+T`), split panes horizontally (`Ctrl+Shift+E`) or vertically (`Ctrl+Shift+O`), and broadcast commands across all open tabs and panes simultaneously.
- **Single-Window Workbench (`GtkStack`):** Manage one-liners, multi-step recipes, `~/.ssh/config` hosts, and settings inline with a **← Back to Terminal** button—no floating popup windows.
- **Collapsible Playbook Sidebar (`Ctrl+B`):** Filter, pin favorites to the top, and execute one-liners or multi-step recipes directly into the active terminal's PTY.
- **Smart Bootstrap & `{{VAR}}` Prompts:** Automatically detects control panel environments (`$PANEL`, `$DOMLOG_GLOB`, `$FPM_POOL_GLOB`, etc.) when needed and prompts for template variables before execution.
- **Guake-Style Drop-Down Visor Mode:** Built-in X11 global hotkey support (`F12` by default) plus fast Unix-socket toggling (`coil --toggle`) for X11 and Wayland desktops.
- **Decky-Compatible JSON Import/Export:** Share one-liner and recipe libraries seamlessly while keeping `~/.config/coil/coil.db` self-contained.

## Installation
```bash
git clone https://github.com
cd coil
./install.sh
coil
```

## Keyboard Shortcuts & CLI

### Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+B` | Toggle playbook sidebar |
| `Ctrl+Shift+T` | Open new local terminal tab |
| `Ctrl+Shift+E` | Split active pane right (horizontal) |
| `Ctrl+Shift+O` | Split active pane down (vertical) |
| `Ctrl+Shift+W` | Close active split pane / tab |
| `Ctrl+Shift+C` / `V` | Copy / Paste |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom terminal font in / out / reset |
| `Ctrl+,` | Open Settings |
| `F12` *(configurable)* | Toggle Drop-Down visor mode (X11) |

### CLI Flags
- `coil --toggle` — Toggle visibility of a running Coil window via `~/.config/coil/coil.sock`
- `coil --dropdown` — Launch in top-of-screen drop-down visor mode
- `coil --hidden` — Start minimized/hidden in the background (ideal for desktop autostart)
- `coil --run "<Playbook Name>"` — Trigger a one-liner or recipe in the active terminal tab from the CLI

## X11 vs. Wayland Notes
- **X11:** Global hotkeys (such as `F12`) and top-of-screen visor positioning work natively out of the box.
- **Wayland:** Core terminal, split-pane, SSH, and playbook features work natively via GTK3. Because Wayland blocks applications from registering global hotkeys or setting absolute screen coordinates, bind `coil --toggle` in your desktop environment's keyboard shortcut settings to summon/hide Coil.
