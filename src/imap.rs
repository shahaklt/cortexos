//! Read-only IMAP sync of the Sent folder, so mail the user writes from any client lands in the
//! record as T1. Off until the user turns it on (`--imap-consent on`); the account password is
//! read from CORTEXOS_IMAP_PASSWORD for the run and never stored. Messages are fetched with
//! BODY.PEEK so nothing on the server changes, and only UIDs above the last synced one are asked
//! for, at most 500 per run.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::{OptionalExtension, params};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

#[derive(Debug, serde::Serialize)]
pub struct ImapSync {
    pub fetched: u64,
    pub last_uid: u64,
}

struct Session {
    reader: BufReader<Box<dyn Stream>>,
    tag: u32,
}

impl Session {
    fn connect(host: &str, port: u16) -> SourceResult<Self> {
        let tcp = TcpStream::connect((host, port))?;
        tcp.set_read_timeout(Some(Duration::from_secs(30)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
        // Plain text only for a loopback test server; everything else is TLS on 993.
        let stream: Box<dyn Stream> = if host == "127.0.0.1" && std::env::var_os("CORTEXOS_IMAP_LOOPBACK_PLAIN").is_some() {
            Box::new(tcp)
        } else {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            // ring is the provider ureq already links; its post-quantum gap is irrelevant to IMAP.
            #[allow(deprecated)]
            let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()?
                .with_root_certificates(roots)
                .with_no_client_auth();
            let name = rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|_| "Invalid IMAP host name")?;
            let connection = rustls::ClientConnection::new(Arc::new(config), name)?;
            Box::new(rustls::StreamOwned::new(connection, tcp))
        };
        let mut session = Self { reader: BufReader::new(stream), tag: 0 };
        let mut greeting = String::new();
        session.reader.read_line(&mut greeting)?;
        if !greeting.starts_with("* OK") {
            return Err("The IMAP server did not greet".into());
        }
        Ok(session)
    }

    /// Send a command and collect its untagged lines (with literals inlined) until the tagged reply.
    fn command(&mut self, command: &str) -> SourceResult<Vec<Vec<u8>>> {
        self.tag += 1;
        let tag = format!("c{}", self.tag);
        write!(self.reader.get_mut(), "{tag} {command}\r\n")?;
        self.reader.get_mut().flush()?;
        let mut lines = Vec::new();
        loop {
            let mut line = Vec::new();
            self.reader.read_until(b'\n', &mut line)?;
            if line.is_empty() {
                return Err("IMAP connection closed".into());
            }
            // A literal {n} is followed by exactly n bytes, then the rest of the line.
            while let Some(size) = literal_size(&line) {
                let mut literal = vec![0; size];
                self.reader.read_exact(&mut literal)?;
                line.extend_from_slice(&literal);
                self.reader.read_until(b'\n', &mut line)?;
            }
            let text = String::from_utf8_lossy(&line);
            if let Some(status) = text.strip_prefix(&format!("{tag} ")) {
                if status.starts_with("OK") {
                    return Ok(lines);
                }
                return Err(format!("IMAP {}", status.trim()).into());
            }
            lines.push(line);
        }
    }
}

fn literal_size(line: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(line).ok()?.trim_end();
    let open = text.rfind('{')?;
    text.ends_with('}').then(|| text[open + 1..text.len() - 1].parse().ok()).flatten()
}

fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

impl Record {
    pub(crate) fn setting(&self, key: &str) -> SourceResult<Option<String>> {
        Ok(self.read(|db| db.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| row.get(0)).optional())?)
    }

    pub(crate) fn delete_setting(&self, key: &str) -> SourceResult<()> {
        self.writer.lock().unwrap().execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(())
    }

    pub(crate) fn set_setting(&self, key: &str, value: &str) -> SourceResult<()> {
        let writer = self.writer.lock().unwrap();
        writer.execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// host[:port], user and the Sent folder name. The password is never stored.
    pub fn configure_imap(&self, host: &str, user: &str, folder: &str, consent: Option<bool>) -> SourceResult<()> {
        if !host.is_empty() {
            self.set_setting("imap_host", host)?;
            self.set_setting("imap_user", user)?;
            self.set_setting("imap_folder", if folder.is_empty() { "Sent" } else { folder })?;
            self.set_setting("imap_last_uid", "0")?;
        }
        if let Some(consent) = consent {
            self.set_setting("imap_consent", if consent { "on" } else { "off" })?;
        }
        Ok(())
    }

    pub fn imap_sync(&self, password: &str) -> SourceResult<ImapSync> {
        if self.setting("imap_consent")?.as_deref() != Some("on") {
            return Err("IMAP sync is off. Turn it on with --imap-consent on.".into());
        }
        if self.source_paused("email")? {
            return Ok(ImapSync { fetched: 0, last_uid: 0 });
        }
        let host_port = self.setting("imap_host")?.ok_or("Configure IMAP first with --imap-config")?;
        let user = self.setting("imap_user")?.unwrap_or_default();
        let folder = self.setting("imap_folder")?.unwrap_or_else(|| "Sent".into());
        let last: u64 = self.setting("imap_last_uid")?.and_then(|value| value.parse().ok()).unwrap_or(0);
        let (host, port) = match host_port.rsplit_once(':') {
            Some((host, port)) => (host.to_owned(), port.parse().unwrap_or(993)),
            None => (host_port.clone(), 993),
        };
        let mut session = Session::connect(&host, port)?;
        session.command(&format!("LOGIN {} {}", quote(&user), quote(password)))?;
        session.command(&format!("EXAMINE {}", quote(&folder)))?; // read-only open
        let mut uids: Vec<u64> = session
            .command(&format!("UID SEARCH UID {}:*", last + 1))?
            .iter()
            .filter_map(|line| String::from_utf8_lossy(line).strip_prefix("* SEARCH").map(str::to_owned))
            .flat_map(|rest| rest.split_whitespace().filter_map(|uid| uid.parse().ok()).collect::<Vec<u64>>())
            .filter(|uid| *uid > last)
            .collect();
        uids.sort_unstable();
        uids.truncate(500);
        let mut raws = Vec::new();
        for uid in &uids {
            for line in session.command(&format!("UID FETCH {uid} (BODY.PEEK[])"))? {
                let Some(start) = line.windows(3).position(|w| w == b"}\r\n").map(|at| at + 3) else { continue };
                let size = literal_size(&line[..start - 2]).unwrap_or(0);
                let body = &line[start..(start + size).min(line.len())];
                raws.push((format!("{folder}/{uid}"), String::from_utf8_lossy(body).into_owned()));
            }
        }
        let _ = session.command("LOGOUT");
        let fetched = self.import_sent_messages(&raws)?;
        let newest = uids.last().copied().unwrap_or(last);
        self.set_setting("imap_last_uid", &newest.to_string())?;
        Ok(ImapSync { fetched, last_uid: newest })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn sent_folder_syncs_once_without_consent_nothing_connects() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut out = stream;
            let message = "From: me@example.org\r\nTo: lab@example.org\r\nSubject: Gland fix\r\nMessage-ID: <s1@example.org>\r\nDate: Thu, 3 Dec 2026 10:15:00 +0000\r\n\r\nThe second O-ring size fixed it.\r\n";
            write!(out, "* OK ready\r\n").unwrap();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                let (tag, command) = line.trim_end().split_once(' ').unwrap();
                if command.starts_with("LOGIN") {
                    assert!(command.contains("\"secret\""));
                    write!(out, "{tag} OK logged in\r\n").unwrap();
                } else if command.starts_with("EXAMINE") {
                    write!(out, "* 1 EXISTS\r\n{tag} OK [READ-ONLY] examined\r\n").unwrap();
                } else if command.starts_with("UID SEARCH") {
                    write!(out, "* SEARCH 7\r\n{tag} OK done\r\n").unwrap();
                } else if command.starts_with("UID FETCH") {
                    assert!(command.contains("BODY.PEEK[]"), "must not mark mail as read");
                    write!(out, "* 1 FETCH (UID 7 BODY[] {{{}}}\r\n{message})\r\n{tag} OK done\r\n", message.len()).unwrap();
                } else {
                    write!(out, "{tag} OK bye\r\n").unwrap();
                    break;
                }
            }
        });
        // SAFETY (test only): this test owns the variable for its duration.
        unsafe { std::env::set_var("CORTEXOS_IMAP_LOOPBACK_PLAIN", "1") };
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        record.configure_imap(&format!("127.0.0.1:{port}"), "me", "Sent", None).unwrap();
        assert!(record.imap_sync("secret").is_err(), "consent is off");
        record.configure_imap("", "", "", Some(true)).unwrap();
        let synced = record.imap_sync("secret").unwrap();
        assert_eq!((synced.fetched, synced.last_uid), (1, 7));
        server.join().unwrap();
        let (tier, content): (u8, String) = record
            .read(|db| db.query_row("SELECT tier, CAST(content AS TEXT) FROM entries", [], |row| Ok((row.get(0)?, row.get(1)?))))
            .unwrap();
        assert_eq!(tier, 1);
        assert!(content.contains("Gland fix") && content.contains("O-ring"));
        let stored: Option<String> = record.setting("imap_password").unwrap();
        assert!(stored.is_none(), "the password is never stored");
        unsafe { std::env::remove_var("CORTEXOS_IMAP_LOOPBACK_PLAIN") };
    }
}
