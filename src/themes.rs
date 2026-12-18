use gtk::gdk::RGBA;
use std::str::FromStr;
use vte::{Terminal, TerminalExt};

pub struct ThemeSpec {
    pub name: &'static str,
    pub fg: &'static str,
    pub bg: &'static str,
    pub palette: [&'static str; 16],
}

pub const THEMES: &[ThemeSpec] = &[
    ThemeSpec {
        name: "Coil Dark",
        fg: "#e5e7eb",
        bg: "#111318",
        palette: [
            "#1f2937", "#ef4444", "#22c55e", "#eab308",
            "#3b82f6", "#a855f7", "#06b6d4", "#d1d5db",
            "#4b5563", "#f87171", "#4ade80", "#facc15",
            "#60a5fa", "#c084fc", "#22d3ee", "#f9fafb",
        ],
    },
    ThemeSpec {
        name: "Tesla Cobalt",
        fg: "#e0f2fe",
        bg: "#081426",
        palette: [
            "#0f2544", "#fb7185", "#34d399", "#fbbf24",
            "#38bdf8", "#818cf8", "#22d3ee", "#bae6fd",
            "#1e3a5f", "#fda4af", "#6ee7b7", "#fde047",
            "#7dd3fc", "#a5b4fc", "#67e8f9", "#f0f9ff",
        ],
    },
    ThemeSpec {
        name: "Matrix Green",
        fg: "#4ade80",
        bg: "#050a06",
        palette: [
            "#0a180d", "#ef4444", "#22c55e", "#a3e635",
            "#10b981", "#34d399", "#2dd4bf", "#86efac",
            "#14331b", "#f87171", "#4ade80", "#bef264",
            "#34d399", "#6ee7b7", "#5eead4", "#dcfce7",
        ],
    },
    ThemeSpec {
        name: "Solarized Dark",
        fg: "#839496",
        bg: "#002b36",
        palette: [
            "#073642", "#dc322f", "#859900", "#b58900",
            "#268bd2", "#d33682", "#2aa198", "#eee8d5",
            "#002b36", "#cb4b16", "#586e75", "#657b83",
            "#839496", "#6c71c4", "#93a1a1", "#fdf6e3",
        ],
    },
    ThemeSpec {
        name: "Monokai",
        fg: "#f8f8f2",
        bg: "#1e1f1c",
        palette: [
            "#272822", "#f92672", "#a6e22e", "#f4bf75",
            "#66d9ef", "#ae81ff", "#a1efe4", "#f8f8f2",
            "#75715e", "#f92672", "#a6e22e", "#f4bf75",
            "#66d9ef", "#ae81ff", "#a1efe4", "#f9f8f5",
        ],
    },
    ThemeSpec {
        name: "Classic Light",
        fg: "#1e293b",
        bg: "#f8fafc",
        palette: [
            "#1e293b", "#dc2626", "#16a34a", "#ca8a04",
            "#2563eb", "#9333ea", "#0891b2", "#cbd5e1",
            "#475569", "#ef4444", "#22c55e", "#eab308",
            "#3b82f6", "#a855f7", "#06b6d4", "#0f172a",
        ],
    },
];

pub fn apply_vte_theme(term: &Terminal, theme_name: &str) {
    let spec = THEMES
        .iter()
        .find(|t| t.name == theme_name)
        .unwrap_or(&THEMES[0]);

    let fg = RGBA::from_str(spec.fg).unwrap_or_else(|_| RGBA::new(0.9, 0.9, 0.9, 1.0));
    let bg = RGBA::from_str(spec.bg).unwrap_or_else(|_| RGBA::new(0.07, 0.08, 0.09, 1.0));
    let pal: Vec<RGBA> = spec
        .palette
        .iter()
        .map(|h| RGBA::from_str(h).unwrap_or_else(|_| RGBA::new(0.5, 0.5, 0.5, 1.0)))
        .collect();
    term.set_colors(Some(&fg), Some(&bg), &pal);
}
