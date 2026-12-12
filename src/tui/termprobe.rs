//! Probe the terminal's real RGB colors via OSC 11 (background), OSC 4 (ANSI
//! palette), and OSC 12 (cursor/accent). Must be called while the terminal is
//! in raw mode; returns `None` quickly if the terminal does not reply.

use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

use ratatui::style::Color;

pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalPalette {
    pub bg: Rgb,
    pub red: Rgb,
    pub green: Rgb,
    pub yellow: Rgb,
    pub blue: Rgb,
    pub magenta: Rgb,
    pub cyan: Rgb,
    pub accent: Rgb,
}

/// Probe background (OSC 11), ANSI 1..=6 (OSC 4), and cursor (OSC 12) in a
/// single batched write so round-trip latency is paid once.
pub fn probe() -> Option<TerminalPalette> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return None;
    }
    // Send all queries in one flush, followed by DA1 (`CSI c`) as a sentinel
    // so we know immediately when the terminal has finished answering.
    let query = "\x1b]11;?\x07\
                 \x1b]4;1;?\x07\
                 \x1b]4;2;?\x07\
                 \x1b]4;3;?\x07\
                 \x1b]4;4;?\x07\
                 \x1b]4;5;?\x07\
                 \x1b]4;6;?\x07\
                 \x1b]12;?\x07\
                 \x1b[c";
    let mut out = io::stdout();
    out.write_all(query.as_bytes()).ok()?;
    out.flush().ok()?;

    let buf = read_until_sentinel(Duration::from_millis(120));
    parse_responses(&buf)
}

#[cfg(unix)]
fn read_until_sentinel(timeout: Duration) -> Vec<u8> {
    use std::os::fd::AsRawFd;

    let fd = io::stdin().as_raw_fd();
    let deadline = Instant::now() + timeout;
    let mut buf = Vec::with_capacity(512);
    let mut tmp = [0u8; 256];

    while Instant::now() < deadline {
        let rem = deadline.saturating_duration_since(Instant::now());
        if !poll_readable(fd, rem) {
            break;
        }
        let n = unsafe { libc_read(fd, tmp.as_mut_ptr().cast(), tmp.len()) };
        if n <= 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n as usize]);
        // DA1 response ends with `c` after `\x1b[?`.
        if has_da1_end(&buf) {
            break;
        }
    }
    buf
}

#[cfg(not(unix))]
fn read_until_sentinel(_timeout: Duration) -> Vec<u8> {
    Vec::new()
}

#[cfg(unix)]
fn poll_readable(fd: i32, timeout: Duration) -> bool {
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    const POLLIN: i16 = 0x0001;
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    }
    let mut pfd = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
    unsafe { poll(&mut pfd, 1, ms) > 0 && (pfd.revents & POLLIN) != 0 }
}

#[cfg(unix)]
unsafe fn libc_read(fd: i32, buf: *mut std::ffi::c_void, count: usize) -> isize {
    unsafe extern "C" {
        fn read(fd: i32, buf: *mut std::ffi::c_void, count: usize) -> isize;
    }
    unsafe { read(fd, buf, count) }
}

fn has_da1_end(buf: &[u8]) -> bool {
    // Look for `\x1b[? ... c`
    let Some(pos) = buf.windows(3).rposition(|w| w == b"\x1b[?") else {
        return false;
    };
    buf[pos + 3..].contains(&b'c')
}

/// Parse batched OSC 11 / OSC 4 / OSC 12 responses.
pub fn parse_responses(buf: &[u8]) -> Option<TerminalPalette> {
    let text = String::from_utf8_lossy(buf);
    let mut bg: Option<Rgb> = None;
    let mut ansi: [Option<Rgb>; 7] = [None; 7];
    let mut cursor: Option<Rgb> = None;

    for chunk in text.split("\x1b]") {
        let body = chunk
            .split('\x07')
            .next()
            .unwrap_or("")
            .split("\x1b\\")
            .next()
            .unwrap_or("");
        if let Some(rest) = body.strip_prefix("11;") {
            if let Some(rgb) = parse_x11_rgb(rest) {
                bg = Some(rgb);
            }
        } else if let Some(rest) = body.strip_prefix("12;") {
            if let Some(rgb) = parse_x11_rgb(rest) {
                cursor = Some(rgb);
            }
        } else if let Some(rest) = body.strip_prefix("4;")
            && let Some((idx, spec)) = rest.split_once(';')
            && let Ok(i) = idx.parse::<usize>()
            && i < ansi.len()
            && let Some(rgb) = parse_x11_rgb(spec)
        {
            ansi[i] = Some(rgb);
        }
    }

    let bg = bg?;
    let red = ansi[1]?;
    let green = ansi[2]?;
    let blue = ansi[4]?;
    Some(TerminalPalette {
        bg,
        red,
        green,
        yellow: ansi[3].unwrap_or(green),
        blue,
        magenta: ansi[5].unwrap_or(blue),
        cyan: ansi[6].unwrap_or(blue),
        accent: cursor.unwrap_or(blue),
    })
}

/// Parse `rgb:rrrr/gggg/bbbb` (1-4 hex digits per channel) or `#rrggbb`.
pub fn parse_x11_rgb(spec: &str) -> Option<Rgb> {
    let s = spec.trim();
    if let Some(rest) = s.strip_prefix("rgb:") {
        let mut parts = rest.split('/');
        let r = scale_hex(parts.next()?)?;
        let g = scale_hex(parts.next()?)?;
        let b = scale_hex(parts.next()?)?;
        return Some([r, g, b]);
    }
    if let Some(hex) = s.strip_prefix('#')
        && hex.len() == 6
    {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some([r, g, b]);
    }
    None
}

fn scale_hex(h: &str) -> Option<u8> {
    if h.is_empty() || h.len() > 4 {
        return None;
    }
    let val = u32::from_str_radix(h, 16).ok()?;
    let max = (1u32 << (h.len() * 4)) - 1;
    Some(((val * 255 + max / 2) / max) as u8)
}

pub fn is_light([r, g, b]: Rgb) -> bool {
    (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000 > 140
}

/// Blend `top` over `bottom` at `amount` (0.0..=1.0).
pub fn mix(bottom: Rgb, top: Rgb, amount: f32) -> Rgb {
    let ch = |b: u8, t: u8| (f32::from(b) + (f32::from(t) - f32::from(b)) * amount).round() as u8;
    [
        ch(bottom[0], top[0]),
        ch(bottom[1], top[1]),
        ch(bottom[2], top[2]),
    ]
}

pub fn rgb(c: Rgb) -> Color {
    Color::Rgb(c[0], c[1], c[2])
}

/// Ensure a foreground color is readable on `bg` by nudging it toward ink
/// when its lightness matches the background.
pub fn readable(color: Rgb, light_bg: bool) -> Rgb {
    if is_light(color) == light_bg {
        let ink = if light_bg { [0; 3] } else { [255; 3] };
        mix(color, ink, 0.4)
    } else {
        color
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_x11_rgb_16bit_and_8bit() {
        assert_eq!(
            parse_x11_rgb("rgb:1e1e/1e1e/2e2e"),
            Some([0x1e, 0x1e, 0x2e])
        );
        assert_eq!(
            parse_x11_rgb("rgb:ffff/0000/8080"),
            Some([0xff, 0x00, 0x80])
        );
        assert_eq!(parse_x11_rgb("rgb:ff/00/80"), Some([0xff, 0x00, 0x80]));
        assert_eq!(parse_x11_rgb("#1a2b3c"), Some([0x1a, 0x2b, 0x3c]));
        assert_eq!(parse_x11_rgb("bad"), None);
    }

    #[test]
    fn parses_batched_osc_responses() {
        let raw = b"\x1b]11;rgb:1e1e/1e1e/2e2e\x07\
                    \x1b]4;1;rgb:f3f3/8b8b/a8a8\x1b\\\
                    \x1b]4;2;rgb:a6a6/e3e3/a1a1\x07\
                    \x1b]4;3;rgb:f9f9/e2e2/afaf\x07\
                    \x1b]4;4;rgb:8989/b4b4/fafa\x07\
                    \x1b]4;5;rgb:cbcb/a6a6/f7f7\x07\
                    \x1b]4;6;rgb:8989/dcdc/ebeb\x07\
                    \x1b]12;rgb:f5f5/e0e0/dcdc\x07\
                    \x1b[?62;c";
        let p = parse_responses(raw).unwrap();
        assert_eq!(p.bg, [0x1e, 0x1e, 0x2e]);
        assert_eq!(p.red, [0xf3, 0x8b, 0xa8]);
        assert_eq!(p.green, [0xa6, 0xe3, 0xa1]);
        assert_eq!(p.blue, [0x89, 0xb4, 0xfa]);
        assert_eq!(p.accent, [0xf5, 0xe0, 0xdc]);
        assert!(has_da1_end(raw));
    }

    #[test]
    fn mix_and_lightness() {
        assert_eq!(mix([0, 0, 0], [200, 100, 50], 0.2), [40, 20, 10]);
        assert!(is_light([255, 255, 255]));
        assert!(!is_light([30, 30, 46]));
    }
}
