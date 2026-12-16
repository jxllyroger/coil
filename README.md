# Coil

Linux native GTK3 + VTE tabbed terminal and sysadmin playbook workbench.

## Features
- **Built-in VTE Terminal Tabs:** Open local shells or one-click SSH hosts from `~/.ssh/config` in native terminal tabs (`Ctrl+Shift+T`, `Ctrl+Shift+C`/`V`).
- **Collapsible Playbook Sidebar (`Ctrl+B` / `Ctrl+K`):** Filter one-liners and multi-step recipes and execute them straight into the active terminal tab's PTY—no `xdotool`, clipboard hacks, or remote `rcfile` injection required.
- **Smart Bootstrap & `{{VAR}}` Prompts:** Automatically prepends your panel/environment detection script when needed and prompts for template variables before sending commands.
- **Decky-Compatible JSON Import/Export:** Share one-liner and recipe libraries seamlessly with Decky while keeping `~/.config/coil/coil.db` independent.
- **Non-Destructive `~/.ssh/config` Editor & GitHub Self-Updater.**

## Installation
```bash
./install.sh
coil
```
