#[derive(Clone, Copy)]
pub struct ThemeSpec {
    pub name: &'static str,
    pub fg: u32,
    pub bg: u32,
    pub cursor: u32,
    pub palette: [u32; 16],
}

pub const THEMES: &[ThemeSpec] = &[
    ThemeSpec {
        name: "Coil Dark",
        fg: 0xe5e7eb,
        bg: 0x111318,
        cursor: 0x60a5fa,
        palette: [
            0x1f2937, 0xef4444, 0x22c55e, 0xeab308,
            0x3b82f6, 0xa855f7, 0x06b6d4, 0xd1d5db,
            0x4b5563, 0xf87171, 0x4ade80, 0xfacc15,
            0x60a5fa, 0xc084fc, 0x22d3ee, 0xf9fafb,
        ],
    },
    ThemeSpec {
        name: "Tesla Cobalt",
        fg: 0xe0f2fe,
        bg: 0x081426,
        cursor: 0x38bdf8,
        palette: [
            0x0f2544, 0xfb7185, 0x34d399, 0xfbbf24,
            0x38bdf8, 0x818cf8, 0x22d3ee, 0xbae6fd,
            0x1e3a5f, 0xfda4af, 0x6ee7b7, 0xfde047,
            0x7dd3fc, 0xa5b4fc, 0x67e8f9, 0xf0f9ff,
        ],
    },
    ThemeSpec {
        name: "Matrix Green",
        fg: 0x4ade80,
        bg: 0x050a06,
        cursor: 0x4ade80,
        palette: [
            0x0a180d, 0xef4444, 0x22c55e, 0xa3e635,
            0x10b981, 0x34d399, 0x2dd4bf, 0x86efac,
            0x14331b, 0xf87171, 0x4ade80, 0xbef264,
            0x34d399, 0x6ee7b7, 0x5eead4, 0xdcfce7,
        ],
    },
    ThemeSpec {
        name: "Solarized Dark",
        fg: 0x839496,
        bg: 0x002b36,
        cursor: 0x93a1a1,
        palette: [
            0x073642, 0xdc322f, 0x859900, 0xb58900,
            0x268bd2, 0xd33682, 0x2aa198, 0xeee8d5,
            0x002b36, 0xcb4b16, 0x586e75, 0x657b83,
            0x839496, 0x6c71c4, 0x93a1a1, 0xfdf6e3,
        ],
    },
    ThemeSpec {
        name: "Monokai",
        fg: 0xf8f8f2,
        bg: 0x1e1f1c,
        cursor: 0xf8f8f2,
        palette: [
            0x272822, 0xf92672, 0xa6e22e, 0xf4bf75,
            0x66d9ef, 0xae81ff, 0xa1efe4, 0xf8f8f2,
            0x75715e, 0xf92672, 0xa6e22e, 0xf4bf75,
            0x66d9ef, 0xae81ff, 0xa1efe4, 0xf9f8f5,
        ],
    },
    ThemeSpec {
        name: "Classic Light",
        fg: 0x1e293b,
        bg: 0xf8fafc,
        cursor: 0x2563eb,
        palette: [
            0x1e293b, 0xdc2626, 0x16a34a, 0xca8a04,
            0x2563eb, 0x9333ea, 0x0891b2, 0xcbd5e1,
            0x475569, 0xef4444, 0x22c55e, 0xeab308,
            0x3b82f6, 0xa855f7, 0x06b6d4, 0x0f172a,
        ],
    },
];

pub fn get_theme(name: &str) -> ThemeSpec {
    THEMES.iter().copied().find(|t| t.name == name).unwrap_or(THEMES[0])
}
