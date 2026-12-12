//! Clipboard sink: OSC 52 first, system clipboard fallback (ADR 0003).

use std::io::Write;

use base64::Engine;

pub fn osc52_sequence(text: &str) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
    format!("\x1b]52;c;{b64}\x07")
}

/// Returns a human-readable description of what was done.
pub fn copy(text: &str, osc52: bool, system: bool) -> Result<String, String> {
    let mut done = Vec::new();
    if osc52 {
        let mut out = std::io::stdout();
        if out
            .write_all(osc52_sequence(text).as_bytes())
            .and_then(|_| out.flush())
            .is_ok()
        {
            done.push("OSC 52");
        }
    }
    // The system clipboard only reaches this machine; skip it over SSH.
    if system && std::env::var_os("SSH_CONNECTION").is_none() {
        match arboard::Clipboard::new().and_then(|mut c| c.set_text(text.to_string())) {
            Ok(()) => done.push("system"),
            Err(e) if done.is_empty() => return Err(format!("clipboard error: {e}")),
            Err(_) => {}
        }
    }
    if done.is_empty() {
        Err("no clipboard method enabled".into())
    } else {
        Ok(done.join(" + "))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn osc52_encoding() {
        assert_eq!(super::osc52_sequence("hi"), "\x1b]52;c;aGk=\x07");
    }
}
