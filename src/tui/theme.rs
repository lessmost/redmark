//! TUI color themes.
//!
//! Default is `terminal`, which uses `Color::Reset` and standard ANSI colors
//! so redmark adapts to the user's terminal palette (dark or light).

use ratatui::style::{Color, Modifier, Style};

use crate::tui::termprobe::{TerminalPalette, is_light, mix, readable, rgb};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxMode {
    /// Map syntect output to ANSI 16 colors so it respects the terminal palette.
    Ansi,
    /// Use a built-in syntect theme by name.
    Syntect(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub name: &'static str,
    pub description: &'static str,
    pub syntax: SyntaxMode,

    /// Canvas background (`Color::Reset` inherits the terminal background).
    pub bg: Color,
    pub fg: Color,

    pub add_bg: Option<Color>,
    pub add_word_bg: Option<Color>,
    pub add_word_fg: Option<Color>,
    pub add_sign: Color,

    pub del_bg: Option<Color>,
    pub del_word_bg: Option<Color>,
    pub del_word_fg: Option<Color>,
    pub del_sign: Color,

    pub cursor_bg: Option<Color>,
    pub added_cursor_bg: Option<Color>,
    pub removed_cursor_bg: Option<Color>,
    pub cursor_modifier: Modifier,
    pub select_bg: Color,

    pub gutter: Color,
    pub dim: Color,
    pub accent: Color,
    pub accent_fg: Color,

    pub body_bg: Color,
    pub body_fg: Color,

    pub status_bg: Color,
    pub status_fg: Color,
    pub badge_draft_bg: Color,
    pub badge_draft_fg: Color,

    pub added: Color,
    pub deleted: Color,
    pub modified: Color,
    pub renamed: Color,
    pub dir: Color,
    pub info: Color,
    pub warn: Color,
    pub outdated: Color,
}

impl Theme {
    pub fn base_style(&self) -> Style {
        Style::default().fg(self.fg).bg(self.bg)
    }

    pub fn add_word_style(&self) -> Style {
        let mut s = Style::default();
        if let Some(bg) = self.add_word_bg {
            s = s.bg(bg);
        }
        if let Some(fg) = self.add_word_fg {
            s = s.fg(fg);
        }
        if self.add_word_bg.is_none() {
            s = s.fg(self.add_sign).add_modifier(Modifier::REVERSED);
        }
        s
    }

    pub fn del_word_style(&self) -> Style {
        let mut s = Style::default();
        if let Some(bg) = self.del_word_bg {
            s = s.bg(bg);
        }
        if let Some(fg) = self.del_word_fg {
            s = s.fg(fg);
        }
        if self.del_word_bg.is_none() {
            s = s.fg(self.del_sign).add_modifier(Modifier::REVERSED);
        }
        s
    }

    pub fn cursor_style(&self, base: Style) -> Style {
        let s = match self.cursor_bg {
            Some(bg) => base.bg(bg),
            None => base,
        };
        s.add_modifier(self.cursor_modifier)
    }

    pub fn diff_cursor_style(&self, kind: crate::model::LineKind, base: Style) -> Style {
        let bg = match kind {
            crate::model::LineKind::Add => self.added_cursor_bg.or(self.cursor_bg),
            crate::model::LineKind::Del => self.removed_cursor_bg.or(self.cursor_bg),
            crate::model::LineKind::Context => self.cursor_bg,
        };
        let s = match bg {
            Some(bg) => base.bg(bg),
            None => base,
        };
        s.add_modifier(self.cursor_modifier)
    }

    /// Build a `terminal` theme whose diff tints and UI surfaces are blended
    /// directly from the terminal's own background and ANSI colors (inspired by
    /// leaf's `Palette::from_theme`).
    pub fn from_terminal_palette(p: TerminalPalette) -> Self {
        let light = is_light(p.bg);
        let ink = if light {
            [0x1f, 0x23, 0x28]
        } else {
            [0xe6, 0xed, 0xf3]
        };
        let tint = |c, amt| rgb(mix(p.bg, c, amt));
        let fg_slot = |c| rgb(readable(c, light));
        let accent_fg = if is_light(p.accent) {
            Color::Rgb(0x11, 0x11, 0x1b)
        } else {
            Color::Rgb(0xfd, 0xf6, 0xe3)
        };
        let draft_fg = if is_light(p.yellow) {
            Color::Rgb(0x11, 0x11, 0x1b)
        } else {
            Color::Rgb(0xfd, 0xf6, 0xe3)
        };
        Theme {
            name: "terminal",
            description: "Adapted from your terminal's real palette (default)",
            syntax: SyntaxMode::Ansi,
            bg: Color::Reset,
            fg: Color::Reset,
            add_bg: Some(tint(p.green, 0.20)),
            add_word_bg: Some(tint(p.green, 0.40)),
            add_word_fg: None,
            add_sign: fg_slot(p.green),
            del_bg: Some(tint(p.red, 0.20)),
            del_word_bg: Some(tint(p.red, 0.40)),
            del_word_fg: None,
            del_sign: fg_slot(p.red),
            cursor_bg: Some(tint(p.blue, 0.16)),
            added_cursor_bg: Some(tint(p.green, 0.30)),
            removed_cursor_bg: Some(tint(p.red, 0.30)),
            cursor_modifier: Modifier::empty(),
            select_bg: tint(p.blue, 0.30),
            gutter: tint(ink, 0.48),
            dim: tint(ink, 0.50),
            accent: rgb(p.accent),
            accent_fg,
            body_bg: tint(ink, 0.08),
            body_fg: Color::Reset,
            status_bg: tint(ink, 0.18),
            status_fg: Color::Reset,
            badge_draft_bg: rgb(p.yellow),
            badge_draft_fg: draft_fg,
            added: fg_slot(p.green),
            deleted: fg_slot(p.red),
            modified: fg_slot(p.yellow),
            renamed: fg_slot(p.magenta),
            dir: fg_slot(p.blue),
            info: fg_slot(p.cyan),
            warn: fg_slot(p.yellow),
            outdated: fg_slot(p.magenta),
        }
    }
}

pub const TERMINAL: Theme = Theme {
    name: "terminal",
    description: "Inherit terminal background & ANSI palette (default)",
    syntax: SyntaxMode::Ansi,
    bg: Color::Reset,
    fg: Color::Reset,
    add_bg: None,
    add_word_bg: None,
    add_word_fg: None,
    add_sign: Color::Green,
    del_bg: None,
    del_word_bg: None,
    del_word_fg: None,
    del_sign: Color::Red,
    cursor_bg: None,
    added_cursor_bg: None,
    removed_cursor_bg: None,
    cursor_modifier: Modifier::REVERSED,
    select_bg: Color::Blue,
    gutter: Color::DarkGray,
    dim: Color::DarkGray,
    accent: Color::Red,
    accent_fg: Color::Black,
    body_bg: Color::Reset,
    body_fg: Color::Reset,
    status_bg: Color::DarkGray,
    status_fg: Color::White,
    badge_draft_bg: Color::Yellow,
    badge_draft_fg: Color::Black,
    added: Color::Green,
    deleted: Color::Red,
    modified: Color::Yellow,
    renamed: Color::Magenta,
    dir: Color::Blue,
    info: Color::Cyan,
    warn: Color::Yellow,
    outdated: Color::Magenta,
};

pub const DARK: Theme = Theme {
    name: "dark",
    description: "Catppuccin Mocha inspired dark theme",
    syntax: SyntaxMode::Syntect("base16-eighties.dark"),
    bg: Color::Rgb(0x1e, 0x1e, 0x2e),
    fg: Color::Rgb(0xcd, 0xd6, 0xf4),
    add_bg: Some(Color::Rgb(0x1d, 0x36, 0x27)),
    add_word_bg: Some(Color::Rgb(0x2c, 0x63, 0x40)),
    add_word_fg: None,
    add_sign: Color::Rgb(0xa6, 0xe3, 0xa1),
    del_bg: Some(Color::Rgb(0x3f, 0x1e, 0x22)),
    del_word_bg: Some(Color::Rgb(0x7f, 0x2d, 0x36)),
    del_word_fg: None,
    del_sign: Color::Rgb(0xf3, 0x8b, 0xa8),
    cursor_bg: Some(Color::Rgb(0x3b, 0x3f, 0x51)),
    added_cursor_bg: Some(Color::Rgb(0x25, 0x4b, 0x34)),
    removed_cursor_bg: Some(Color::Rgb(0x5c, 0x26, 0x2c)),
    cursor_modifier: Modifier::empty(),
    select_bg: Color::Rgb(0x2d, 0x3f, 0x6b),
    gutter: Color::Rgb(0x6c, 0x70, 0x86),
    dim: Color::Rgb(0x80, 0x84, 0x99),
    accent: Color::Rgb(0xe0, 0x5d, 0x5d),
    accent_fg: Color::Rgb(0x11, 0x11, 0x1b),
    body_bg: Color::Rgb(0x26, 0x28, 0x33),
    body_fg: Color::Rgb(0xcd, 0xd6, 0xf4),
    status_bg: Color::Rgb(0x6c, 0x70, 0x86),
    status_fg: Color::Rgb(0x11, 0x11, 0x1b),
    badge_draft_bg: Color::Rgb(0xf9, 0xe2, 0xaf),
    badge_draft_fg: Color::Rgb(0x11, 0x11, 0x1b),
    added: Color::Rgb(0xa6, 0xe3, 0xa1),
    deleted: Color::Rgb(0xf3, 0x8b, 0xa8),
    modified: Color::Rgb(0xf9, 0xe2, 0xaf),
    renamed: Color::Rgb(0xcb, 0xa6, 0xf7),
    dir: Color::Rgb(0x89, 0xb4, 0xfa),
    info: Color::Rgb(0x89, 0xdc, 0xeb),
    warn: Color::Rgb(0xf9, 0xe2, 0xaf),
    outdated: Color::Rgb(0xcb, 0xa6, 0xf7),
};

pub const LIGHT: Theme = Theme {
    name: "light",
    description: "GitHub Light inspired theme",
    syntax: SyntaxMode::Syntect("InspiredGitHub"),
    bg: Color::Rgb(0xff, 0xff, 0xff),
    fg: Color::Rgb(0x1f, 0x23, 0x28),
    add_bg: Some(Color::Rgb(0xe6, 0xff, 0xec)),
    add_word_bg: Some(Color::Rgb(0xab, 0xf2, 0xbc)),
    add_word_fg: None,
    add_sign: Color::Rgb(0x1a, 0x7f, 0x37),
    del_bg: Some(Color::Rgb(0xff, 0xeb, 0xe9)),
    del_word_bg: Some(Color::Rgb(0xff, 0x81, 0x82)),
    del_word_fg: None,
    del_sign: Color::Rgb(0xcf, 0x22, 0x2e),
    cursor_bg: Some(Color::Rgb(0xea, 0xee, 0xf2)),
    added_cursor_bg: Some(Color::Rgb(0xc7, 0xf7, 0xd4)),
    removed_cursor_bg: Some(Color::Rgb(0xff, 0xd1, 0xce)),
    cursor_modifier: Modifier::empty(),
    select_bg: Color::Rgb(0xdd, 0xf4, 0xff),
    gutter: Color::Rgb(0x6e, 0x77, 0x81),
    dim: Color::Rgb(0x65, 0x6d, 0x76),
    accent: Color::Rgb(0xcf, 0x22, 0x2e),
    accent_fg: Color::Rgb(0xff, 0xff, 0xff),
    body_bg: Color::Rgb(0xf6, 0xf8, 0xfa),
    body_fg: Color::Rgb(0x1f, 0x23, 0x28),
    status_bg: Color::Rgb(0xd0, 0xd7, 0xde),
    status_fg: Color::Rgb(0x1f, 0x23, 0x28),
    badge_draft_bg: Color::Rgb(0xd4, 0xa7, 0x2c),
    badge_draft_fg: Color::Rgb(0x1f, 0x23, 0x28),
    added: Color::Rgb(0x1a, 0x7f, 0x37),
    deleted: Color::Rgb(0xcf, 0x22, 0x2e),
    modified: Color::Rgb(0x9a, 0x67, 0x00),
    renamed: Color::Rgb(0x82, 0x50, 0xdf),
    dir: Color::Rgb(0x09, 0x69, 0xda),
    info: Color::Rgb(0x09, 0x69, 0xda),
    warn: Color::Rgb(0x9a, 0x67, 0x00),
    outdated: Color::Rgb(0x82, 0x50, 0xdf),
};

pub const TOKYO_NIGHT: Theme = Theme {
    name: "tokyo-night",
    description: "Tokyo Night dark theme",
    syntax: SyntaxMode::Syntect("base16-ocean.dark"),
    bg: Color::Rgb(0x1a, 0x1b, 0x26),
    fg: Color::Rgb(0xc0, 0xca, 0xf5),
    add_bg: Some(Color::Rgb(0x1f, 0x33, 0x2d)),
    add_word_bg: Some(Color::Rgb(0x2c, 0x5b, 0x4c)),
    add_word_fg: None,
    add_sign: Color::Rgb(0x9e, 0xce, 0x6a),
    del_bg: Some(Color::Rgb(0x3a, 0x1f, 0x29)),
    del_word_bg: Some(Color::Rgb(0x70, 0x2e, 0x41)),
    del_word_fg: None,
    del_sign: Color::Rgb(0xf7, 0x76, 0x8e),
    cursor_bg: Some(Color::Rgb(0x29, 0x2e, 0x42)),
    added_cursor_bg: Some(Color::Rgb(0x26, 0x47, 0x3d)),
    removed_cursor_bg: Some(Color::Rgb(0x55, 0x27, 0x35)),
    cursor_modifier: Modifier::empty(),
    select_bg: Color::Rgb(0x28, 0x34, 0x57),
    gutter: Color::Rgb(0x56, 0x5f, 0x89),
    dim: Color::Rgb(0x56, 0x5f, 0x89),
    accent: Color::Rgb(0x7a, 0xa2, 0xf7),
    accent_fg: Color::Rgb(0x15, 0x16, 0x1e),
    body_bg: Color::Rgb(0x24, 0x28, 0x3b),
    body_fg: Color::Rgb(0xc0, 0xca, 0xf5),
    status_bg: Color::Rgb(0x3b, 0x42, 0x61),
    status_fg: Color::Rgb(0xc0, 0xca, 0xf5),
    badge_draft_bg: Color::Rgb(0xe0, 0xaf, 0x68),
    badge_draft_fg: Color::Rgb(0x15, 0x16, 0x1e),
    added: Color::Rgb(0x9e, 0xce, 0x6a),
    deleted: Color::Rgb(0xf7, 0x76, 0x8e),
    modified: Color::Rgb(0xe0, 0xaf, 0x68),
    renamed: Color::Rgb(0xbb, 0x9a, 0xf7),
    dir: Color::Rgb(0x7a, 0xa2, 0xf7),
    info: Color::Rgb(0x7d, 0xcf, 0xff),
    warn: Color::Rgb(0xe0, 0xaf, 0x68),
    outdated: Color::Rgb(0xbb, 0x9a, 0xf7),
};

pub const GRUVBOX_DARK: Theme = Theme {
    name: "gruvbox-dark",
    description: "Gruvbox Dark warm theme",
    syntax: SyntaxMode::Syntect("base16-mocha.dark"),
    bg: Color::Rgb(0x28, 0x28, 0x28),
    fg: Color::Rgb(0xeb, 0xdb, 0xb2),
    add_bg: Some(Color::Rgb(0x2d, 0x3b, 0x27)),
    add_word_bg: Some(Color::Rgb(0x4b, 0x64, 0x32)),
    add_word_fg: None,
    add_sign: Color::Rgb(0xb8, 0xbb, 0x26),
    del_bg: Some(Color::Rgb(0x43, 0x25, 0x23)),
    del_word_bg: Some(Color::Rgb(0x7c, 0x2e, 0x29)),
    del_word_fg: None,
    del_sign: Color::Rgb(0xfb, 0x49, 0x34),
    cursor_bg: Some(Color::Rgb(0x3c, 0x38, 0x36)),
    added_cursor_bg: Some(Color::Rgb(0x3c, 0x50, 0x2c)),
    removed_cursor_bg: Some(Color::Rgb(0x5e, 0x29, 0x26)),
    cursor_modifier: Modifier::empty(),
    select_bg: Color::Rgb(0x45, 0x52, 0x5e),
    gutter: Color::Rgb(0x7c, 0x6f, 0x64),
    dim: Color::Rgb(0x92, 0x83, 0x74),
    accent: Color::Rgb(0xfe, 0x80, 0x19),
    accent_fg: Color::Rgb(0x1d, 0x20, 0x21),
    body_bg: Color::Rgb(0x32, 0x30, 0x2f),
    body_fg: Color::Rgb(0xeb, 0xdb, 0xb2),
    status_bg: Color::Rgb(0x50, 0x49, 0x45),
    status_fg: Color::Rgb(0xeb, 0xdb, 0xb2),
    badge_draft_bg: Color::Rgb(0xfa, 0xbd, 0x2f),
    badge_draft_fg: Color::Rgb(0x1d, 0x20, 0x21),
    added: Color::Rgb(0xb8, 0xbb, 0x26),
    deleted: Color::Rgb(0xfb, 0x49, 0x34),
    modified: Color::Rgb(0xfa, 0xbd, 0x2f),
    renamed: Color::Rgb(0xd3, 0x86, 0x9b),
    dir: Color::Rgb(0x83, 0xa5, 0x98),
    info: Color::Rgb(0x8e, 0xc0, 0x7c),
    warn: Color::Rgb(0xfa, 0xbd, 0x2f),
    outdated: Color::Rgb(0xd3, 0x86, 0x9b),
};

pub const SOLARIZED_DARK: Theme = Theme {
    name: "solarized-dark",
    description: "Solarized Dark theme",
    syntax: SyntaxMode::Syntect("Solarized (dark)"),
    bg: Color::Rgb(0x00, 0x2b, 0x36),
    fg: Color::Rgb(0x83, 0x94, 0x96),
    add_bg: Some(Color::Rgb(0x07, 0x3b, 0x2e)),
    add_word_bg: Some(Color::Rgb(0x1e, 0x5c, 0x3a)),
    add_word_fg: None,
    add_sign: Color::Rgb(0x85, 0x99, 0x00),
    del_bg: Some(Color::Rgb(0x3b, 0x1c, 0x23)),
    del_word_bg: Some(Color::Rgb(0x6e, 0x26, 0x2c)),
    del_word_fg: None,
    del_sign: Color::Rgb(0xdc, 0x32, 0x2f),
    cursor_bg: Some(Color::Rgb(0x07, 0x36, 0x42)),
    added_cursor_bg: Some(Color::Rgb(0x12, 0x4c, 0x34)),
    removed_cursor_bg: Some(Color::Rgb(0x55, 0x21, 0x27)),
    cursor_modifier: Modifier::empty(),
    select_bg: Color::Rgb(0x13, 0x48, 0x62),
    gutter: Color::Rgb(0x58, 0x6e, 0x75),
    dim: Color::Rgb(0x58, 0x6e, 0x75),
    accent: Color::Rgb(0x26, 0x8b, 0xd2),
    accent_fg: Color::Rgb(0xfd, 0xf6, 0xe3),
    body_bg: Color::Rgb(0x07, 0x36, 0x42),
    body_fg: Color::Rgb(0x93, 0xa1, 0xa1),
    status_bg: Color::Rgb(0x07, 0x36, 0x42),
    status_fg: Color::Rgb(0x93, 0xa1, 0xa1),
    badge_draft_bg: Color::Rgb(0xb5, 0x89, 0x00),
    badge_draft_fg: Color::Rgb(0x00, 0x2b, 0x36),
    added: Color::Rgb(0x85, 0x99, 0x00),
    deleted: Color::Rgb(0xdc, 0x32, 0x2f),
    modified: Color::Rgb(0xb5, 0x89, 0x00),
    renamed: Color::Rgb(0x6c, 0x71, 0xc4),
    dir: Color::Rgb(0x26, 0x8b, 0xd2),
    info: Color::Rgb(0x2a, 0xa1, 0x98),
    warn: Color::Rgb(0xb5, 0x89, 0x00),
    outdated: Color::Rgb(0xd3, 0x36, 0x82),
};

pub const SOLARIZED_LIGHT: Theme = Theme {
    name: "solarized-light",
    description: "Solarized Light theme",
    syntax: SyntaxMode::Syntect("Solarized (light)"),
    bg: Color::Rgb(0xfd, 0xf6, 0xe3),
    fg: Color::Rgb(0x65, 0x7b, 0x83),
    add_bg: Some(Color::Rgb(0xe8, 0xf3, 0xd6)),
    add_word_bg: Some(Color::Rgb(0xc6, 0xe0, 0x9e)),
    add_word_fg: None,
    add_sign: Color::Rgb(0x85, 0x99, 0x00),
    del_bg: Some(Color::Rgb(0xfb, 0xe0, 0xdc)),
    del_word_bg: Some(Color::Rgb(0xf2, 0xb0, 0xa8)),
    del_word_fg: None,
    del_sign: Color::Rgb(0xdc, 0x32, 0x2f),
    cursor_bg: Some(Color::Rgb(0xee, 0xe8, 0xd5)),
    added_cursor_bg: Some(Color::Rgb(0xd6, 0xea, 0xb8)),
    removed_cursor_bg: Some(Color::Rgb(0xf7, 0xc8, 0xc2)),
    cursor_modifier: Modifier::empty(),
    select_bg: Color::Rgb(0xd3, 0xe5, 0xf0),
    gutter: Color::Rgb(0x93, 0xa1, 0xa1),
    dim: Color::Rgb(0x93, 0xa1, 0xa1),
    accent: Color::Rgb(0x26, 0x8b, 0xd2),
    accent_fg: Color::Rgb(0xfd, 0xf6, 0xe3),
    body_bg: Color::Rgb(0xee, 0xe8, 0xd5),
    body_fg: Color::Rgb(0x58, 0x6e, 0x75),
    status_bg: Color::Rgb(0xee, 0xe8, 0xd5),
    status_fg: Color::Rgb(0x58, 0x6e, 0x75),
    badge_draft_bg: Color::Rgb(0xb5, 0x89, 0x00),
    badge_draft_fg: Color::Rgb(0xfd, 0xf6, 0xe3),
    added: Color::Rgb(0x85, 0x99, 0x00),
    deleted: Color::Rgb(0xdc, 0x32, 0x2f),
    modified: Color::Rgb(0xb5, 0x89, 0x00),
    renamed: Color::Rgb(0x6c, 0x71, 0xc4),
    dir: Color::Rgb(0x26, 0x8b, 0xd2),
    info: Color::Rgb(0x2a, 0xa1, 0x98),
    warn: Color::Rgb(0xb5, 0x89, 0x00),
    outdated: Color::Rgb(0xd3, 0x36, 0x82),
};

pub const ALL: &[Theme] = &[
    TERMINAL,
    DARK,
    LIGHT,
    TOKYO_NIGHT,
    GRUVBOX_DARK,
    SOLARIZED_DARK,
    SOLARIZED_LIGHT,
];

pub fn by_name(name: &str) -> Option<&'static Theme> {
    ALL.iter().find(|t| t.name.eq_ignore_ascii_case(name))
}

pub fn names() -> Vec<&'static str> {
    ALL.iter().map(|t| t.name).collect()
}

/// Map an RGB foreground color from syntect into the terminal's ANSI palette
/// so it remains readable on both dark and light terminal backgrounds.
pub fn rgb_to_ansi(r: u8, g: u8, b: u8) -> Color {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    // Low saturation → neutral text or comment.
    if delta < 30 {
        return if max < 140 {
            Color::DarkGray
        } else {
            Color::Reset
        };
    }
    // Map dominant hue to ANSI 6 colors.
    let (rf, gf, bf) = (r as f32, g as f32, b as f32);
    let d = delta as f32;
    let mut hue = if max == r {
        60.0 * (((gf - bf) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * (((bf - rf) / d) + 2.0)
    } else {
        60.0 * (((rf - gf) / d) + 4.0)
    };
    if hue < 0.0 {
        hue += 360.0;
    }
    match hue as u16 {
        0..=29 | 330..=360 => Color::Red,
        30..=89 => Color::Yellow,
        90..=149 => Color::Green,
        150..=209 => Color::Cyan,
        210..=269 => Color::Blue,
        _ => Color::Magenta,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_lookup() {
        assert_eq!(ALL[0].name, "terminal");
        assert_eq!(by_name("terminal").unwrap().name, "terminal");
        assert_eq!(by_name("TOKYO-NIGHT").unwrap().name, "tokyo-night");
        assert!(by_name("nonexistent").is_none());
    }

    #[test]
    fn ansi_mapping_handles_neutral_and_hues() {
        assert_eq!(rgb_to_ansi(210, 210, 210), Color::Reset);
        assert_eq!(rgb_to_ansi(100, 100, 100), Color::DarkGray);
        assert_eq!(rgb_to_ansi(220, 60, 60), Color::Red);
        assert_eq!(rgb_to_ansi(60, 200, 80), Color::Green);
        assert_eq!(rgb_to_ansi(80, 140, 240), Color::Blue);
    }

    #[test]
    fn from_terminal_palette_mixes_diff_tints() {
        let p = TerminalPalette {
            bg: [0x1e, 0x1e, 0x2e],
            red: [0xf3, 0x8b, 0xa8],
            green: [0xa6, 0xe3, 0xa1],
            yellow: [0xf9, 0xe2, 0xaf],
            blue: [0x89, 0xb4, 0xfa],
            magenta: [0xcb, 0xa6, 0xf7],
            cyan: [0x89, 0xdc, 0xeb],
            accent: [0xf5, 0xe0, 0xdc],
        };
        let t = Theme::from_terminal_palette(p);
        assert_eq!(t.name, "terminal");
        assert_eq!(t.bg, Color::Reset);
        assert!(t.add_bg.is_some());
        assert!(t.add_word_bg.is_some());
        assert!(t.del_bg.is_some());
        assert!(t.cursor_bg.is_some());
        assert_eq!(t.cursor_modifier, Modifier::empty());
    }
}
