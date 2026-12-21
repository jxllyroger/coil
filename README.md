# Coil

Fast, portable, zero-dependency Linux native terminal and sysadmin playbook workbench written in pure Rust.

## Features
- **Zero External GUI/Database Dependencies:** Built directly on pure-Rust `winit + softbuffer + portable-pty + vte + fontdue` with JSON storage (`~/.config/coil/`) and an embedded fallback font—runs as a single portable binary with no GTK, VTE, or SQLite packages required.
- **Streamlined Top Bar & Instant SSH Menu:** Toggle the **Playbook Library** drawer (`★` / `Ctrl+B`), click **`SSH ▾`** right beside it for an instant one-click dropdown of `~/.ssh/config` hosts, open tabs with `+`, and access **SSH Config** & **Settings** from the **`☰`** menu on the right.
- **Split Panes & Broadcast Execution:** Split panes vertically (`Ctrl+Shift+E`) or horizontally (`Ctrl+Shift+O`), close panes (`Ctrl+Shift+W`), and broadcast playbooks across all open tabs and panes (`Bcast: OFF/ON`).
- **Inline Workbench Views & `{{VAR}}` Prompts:** Manage one-liners, multi-step recipes, `~/.ssh/config` hosts, and settings inline (`Esc` to return to terminal) with automatic `{{VAR}}` input modals and per-pane smart control panel bootstrap detection (`$PANEL`, `$DOMLOG_GLOB`, `$FPM_POOL_GLOB`).
- **Guake-Style Drop-Down Visor Mode:** Built-in X11 global hotkey support (`F12` by default) and Unix-socket toggling (`coil --toggle`) for X11 and Wayland desktops.
- **Smart Selection, Scrollbar & URL Actions:** Bracketed paste support, soft-wrap-aware text selection (double-click word, triple-click full logical line, drag-to-scroll with visual scrollbar), and hover-underlined URLs (`Ctrl+Click` to open, `Ctrl+Right-Click` to copy, or right-click **Open Link** / **Copy Link**).
- **Tab Management & Bell Alerts:** Double-click any tab to rename (with auto-highlight), drag tabs horizontally to reorder, and receive visual bell border flashes and background tab `🔔` indicators.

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
| `Ctrl+Shift+E` | Split active pane vertical |
| `Ctrl+Shift+O` | Split active pane horizontal |
| `Ctrl+Shift+W` | Close active split pane / tab |
| `Ctrl+Shift+C` / `V` | Copy / Paste |
| `Ctrl++` / `Ctrl+-` | Zoom terminal font in / out |
| `Ctrl+,` | Open Settings |
| `F12` *(configurable)* | Toggle Drop-Down visor mode (X11) |

### CLI Flags
- `coil --toggle` — Toggle visibility of a running Coil window via `~/.config/coil/coil.sock`
- `coil --dropdown` — Launch in top-of-screen drop-down visor mode
- `coil --hidden` — Start minimized/hidden in the background
- `coil --run "<Playbook Name>"` — Trigger a one-liner or recipe in the active terminal tab
- `coil --version` (`-v`) — Print the installed Coil version
