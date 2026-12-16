# themes.py - Terminal color schemes for Coil VTE panes
import gi
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk

THEMES = {
    "Coil Dark": {
        "fg": "#e5e7eb",
        "bg": "#111318",
        "palette": [
            "#1f2937", "#ef4444", "#22c55e", "#eab308",
            "#3b82f6", "#a855f7", "#06b6d4", "#d1d5db",
            "#4b5563", "#f87171", "#4ade80", "#facc15",
            "#60a5fa", "#c084fc", "#22d3ee", "#f9fafb",
        ],
    },
    "Tesla Cobalt": {
        "fg": "#e0f2fe",
        "bg": "#081426",
        "palette": [
            "#0f2544", "#fb7185", "#34d399", "#fbbf24",
            "#38bdf8", "#818cf8", "#22d3ee", "#bae6fd",
            "#1e3a5f", "#fda4af", "#6ee7b7", "#fde047",
            "#7dd3fc", "#a5b4fc", "#67e8f9", "#f0f9ff",
        ],
    },
    "Matrix Green": {
        "fg": "#4ade80",
        "bg": "#050a06",
        "palette": [
            "#0a180d", "#ef4444", "#22c55e", "#a3e635",
            "#10b981", "#34d399", "#2dd4bf", "#86efac",
            "#14331b", "#f87171", "#4ade80", "#bef264",
            "#34d399", "#6ee7b7", "#5eead4", "#dcfce7",
        ],
    },
    "Solarized Dark": {
        "fg": "#839496",
        "bg": "#002b36",
        "palette": [
            "#073642", "#dc322f", "#859900", "#b58900",
            "#268bd2", "#d33682", "#2aa198", "#eee8d5",
            "#002b36", "#cb4b16", "#586e75", "#657b83",
            "#839496", "#6c71c4", "#93a1a1", "#fdf6e3",
        ],
    },
    "Monokai": {
        "fg": "#f8f8f2",
        "bg": "#1e1f1c",
        "palette": [
            "#272822", "#f92672", "#a6e22e", "#f4bf75",
            "#66d9ef", "#ae81ff", "#a1efe4", "#f8f8f2",
            "#75715e", "#f92672", "#a6e22e", "#f4bf75",
            "#66d9ef", "#ae81ff", "#a1efe4", "#f9f8f5",
        ],
    },
    "Classic Light": {
        "fg": "#1e293b",
        "bg": "#f8fafc",
        "palette": [
            "#1e293b", "#dc2626", "#16a34a", "#ca8a04",
            "#2563eb", "#9333ea", "#0891b2", "#cbd5e1",
            "#475569", "#ef4444", "#22c55e", "#eab308",
            "#3b82f6", "#a855f7", "#06b6d4", "#0f172a",
        ],
    },
}

def rgba(hex_str):
    c = Gdk.RGBA()
    c.parse(hex_str)
    return c

def apply_vte_theme(vte, theme_name):
    spec = THEMES.get(theme_name) or THEMES["Coil Dark"]
    fg = rgba(spec["fg"])
    bg = rgba(spec["bg"])
    pal = [rgba(h) for h in spec["palette"]]
    vte.set_colors(fg, bg, pal)
