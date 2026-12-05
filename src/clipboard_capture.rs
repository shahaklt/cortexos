use sha2::{Digest, Sha256};

pub(crate) struct ClipboardDigest {
    nonce: [u8; 32],
    previous: Option<[u8; 32]>,
}

impl ClipboardDigest {
    pub(crate) fn new() -> Result<Self, getrandom::Error> {
        let mut nonce = [0; 32];
        getrandom::fill(&mut nonce)?;
        Ok(Self {
            nonce,
            previous: None,
        })
    }

    pub(crate) fn observe(&mut self, text: &str) -> Option<[u8; 32]> {
        if text.is_empty() || text.len() >= 4096 || crate::secret_screen::mask(text) != text {
            return None;
        }
        let mut digest = Sha256::new();
        digest.update(self.nonce);
        digest.update(text);
        let digest = digest.finalize().into();
        if self.previous.replace(digest) == Some(digest) {
            return None;
        }
        Some(digest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_digests_are_deduplicated_and_scoped_to_the_session() {
        let mut first = ClipboardDigest {
            nonce: [1; 32],
            previous: None,
        };
        let mut second = ClipboardDigest {
            nonce: [2; 32],
            previous: None,
        };
        let digest = first.observe("fixture").unwrap();
        assert_eq!(first.observe("fixture"), None);
        assert_ne!(second.observe("fixture").unwrap(), digest);
        assert_eq!(first.observe(""), None);
        assert_eq!(first.observe(&"a".repeat(4096)), None);
        assert!(first.observe("updated fixture").is_some());
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn check_wayland() -> crate::source::SourceResult<()> {
    let status = std::process::Command::new("wl-paste")
        .arg("--version")
        .output()?
        .status;
    if !status.success() {
        return Err("Wayland clipboard capture requires wl-paste".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) fn read_wayland() -> crate::source::SourceResult<Option<String>> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    let offered = Command::new("timeout")
        .args(["2s", "wl-paste", "--list-types"])
        .stderr(Stdio::null())
        .output()?;
    if !offered.status.success() {
        return Ok(None);
    }
    let types = String::from_utf8_lossy(&offered.stdout);
    if types.lines().any(|mime| {
        let mime = mime.to_ascii_lowercase();
        mime.contains("keepass")
            || mime.contains("password")
            || mime.contains("sensitive")
            || mime.contains("concealed")
    }) {
        return Ok(None);
    }
    let Some(mime) = types
        .lines()
        .find(|mime| *mime == "text/plain;charset=utf-8")
        .or_else(|| types.lines().find(|mime| *mime == "text/plain"))
    else {
        return Ok(None);
    };
    let mut process = Command::new("timeout")
        .args(["2s", "wl-paste", "--no-newline", "--type", mime])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut bytes = Vec::new();
    let read = process
        .stdout
        .take()
        .expect("piped stdout")
        .take(4096)
        .read_to_end(&mut bytes);
    let status = process.wait()?;
    read?;
    if !status.success() || bytes.len() >= 4096 {
        return Ok(None);
    }
    Ok(String::from_utf8(bytes).ok())
}
