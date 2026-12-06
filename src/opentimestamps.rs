//! OpenTimestamps checkpoints. One 32-byte SHA-256 checkpoint of the record is submitted to four
//! public calendars; the calendars' pending proofs are kept in a standard .ots file and upgraded
//! later once Bitcoin has attested them. Verification is offline: the proof's operations are
//! replayed from the checkpoint and every attestation is reported with the commitment it proves.
//!
//! Outbound: nothing is sent unless the user has turned the route on (`--ots-consent on`), and
//! only the 32-byte checkpoint hash ever leaves the machine. No entry content is sent.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::io::Read;

pub const DEFAULT_CALENDARS: [&str; 4] = [
    "https://alice.btc.calendar.opentimestamps.org",
    "https://bob.btc.calendar.opentimestamps.org",
    "https://finney.calendar.eternitywall.com",
    "https://btc.calendar.catallaxy.com",
];

const HEADER: &[u8] = b"\x00OpenTimestamps\x00\x00Proof\x00\xbf\x89\xe2\xe8\x84\xe8\x92\x94";
const PENDING: [u8; 8] = [0x83, 0xdf, 0xe3, 0x0d, 0x2e, 0xf9, 0x0c, 0x8e];
const BITCOIN: [u8; 8] = [0x05, 0x88, 0x96, 0x0d, 0x73, 0xd7, 0x19, 0x01];
const MAX_RESPONSE: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Append(Vec<u8>),
    Prepend(Vec<u8>),
    Sha256,
    Reverse,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Attestation {
    Pending(String),
    Bitcoin(u64),
    Unknown([u8; 8], Vec<u8>),
}

/// A proof tree: attestations on this message, and operations leading to further messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timestamp {
    pub attestations: Vec<Attestation>,
    pub ops: Vec<(Op, Timestamp)>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> SourceResult<u8> {
        let value = *self.bytes.get(self.at).ok_or("Truncated proof")?;
        self.at += 1;
        Ok(value)
    }
    fn take(&mut self, count: usize) -> SourceResult<&'a [u8]> {
        let end = self.at.checked_add(count).filter(|end| *end <= self.bytes.len()).ok_or("Truncated proof")?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }
    fn varuint(&mut self) -> SourceResult<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("Varint too long".into())
    }
    fn varbytes(&mut self, limit: usize) -> SourceResult<&'a [u8]> {
        let length = self.varuint()? as usize;
        if length > limit {
            return Err("Proof field too long".into());
        }
        self.take(length)
    }
}

fn write_varuint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn write_varbytes(out: &mut Vec<u8>, bytes: &[u8]) {
    write_varuint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

impl Op {
    fn apply(&self, message: &[u8]) -> Vec<u8> {
        match self {
            Op::Append(suffix) => [message, suffix].concat(),
            Op::Prepend(prefix) => [prefix, message].concat(),
            Op::Sha256 => Sha256::digest(message).to_vec(),
            Op::Reverse => message.iter().rev().copied().collect(),
        }
    }
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Op::Append(bytes) => {
                out.push(0xf0);
                write_varbytes(out, bytes);
            }
            Op::Prepend(bytes) => {
                out.push(0xf1);
                write_varbytes(out, bytes);
            }
            Op::Reverse => out.push(0xf2),
            Op::Sha256 => out.push(0x08),
        }
    }
}

impl Timestamp {
    pub fn parse(bytes: &[u8]) -> SourceResult<Self> {
        let mut reader = Reader { bytes, at: 0 };
        let timestamp = Self::read(&mut reader, 0)?;
        if reader.at != bytes.len() {
            return Err("Trailing bytes after proof".into());
        }
        Ok(timestamp)
    }

    fn read(reader: &mut Reader<'_>, depth: usize) -> SourceResult<Self> {
        if depth > 256 {
            return Err("Proof nests too deeply".into());
        }
        let mut timestamp = Self::default();
        loop {
            let tag = reader.byte()?;
            let (tag, more) = if tag == 0xff { (reader.byte()?, true) } else { (tag, false) };
            if tag == 0x00 {
                let kind: [u8; 8] = reader.take(8)?.try_into().unwrap();
                let payload = reader.varbytes(8192)?;
                let mut inner = Reader { bytes: payload, at: 0 };
                timestamp.attestations.push(match kind {
                    PENDING => Attestation::Pending(String::from_utf8(inner.varbytes(1000)?.to_vec()).map_err(|_| "Bad calendar URL")?),
                    BITCOIN => Attestation::Bitcoin(inner.varuint()?),
                    other => Attestation::Unknown(other, payload.to_vec()),
                });
            } else {
                let op = match tag {
                    0xf0 => Op::Append(reader.varbytes(4096)?.to_vec()),
                    0xf1 => Op::Prepend(reader.varbytes(4096)?.to_vec()),
                    0xf2 => Op::Reverse,
                    0x08 => Op::Sha256,
                    other => return Err(format!("Unsupported proof operation 0x{other:02x}").into()),
                };
                timestamp.ops.push((op, Self::read(reader, depth + 1)?));
            }
            if !more {
                return Ok(timestamp);
            }
        }
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut Vec<u8>) {
        let count = self.attestations.len() + self.ops.len();
        let mut written = 0;
        let mut separator = |out: &mut Vec<u8>| {
            written += 1;
            if written < count {
                out.push(0xff);
            }
        };
        for attestation in &self.attestations {
            separator(out);
            out.push(0x00);
            let (kind, payload) = match attestation {
                Attestation::Pending(url) => {
                    let mut payload = Vec::new();
                    write_varbytes(&mut payload, url.as_bytes());
                    (PENDING, payload)
                }
                Attestation::Bitcoin(height) => {
                    let mut payload = Vec::new();
                    write_varuint(&mut payload, *height);
                    (BITCOIN, payload)
                }
                Attestation::Unknown(kind, payload) => (*kind, payload.clone()),
            };
            out.extend_from_slice(&kind);
            write_varbytes(out, &payload);
        }
        for (op, child) in &self.ops {
            separator(out);
            op.write(out);
            child.write(out);
        }
    }

    /// Every attestation with the message (commitment) it attests, replaying ops from `message`.
    pub fn attestations_from(&self, message: &[u8]) -> Vec<(Vec<u8>, Attestation)> {
        let mut found: Vec<(Vec<u8>, Attestation)> =
            self.attestations.iter().map(|attestation| (message.to_vec(), attestation.clone())).collect();
        for (op, child) in &self.ops {
            found.extend(child.attestations_from(&op.apply(message)));
        }
        found
    }

    /// Replace the pending attestation reached at `commitment` with an upgraded subtree.
    fn graft(&mut self, message: &[u8], commitment: &[u8], url: &str, upgrade: &Timestamp) -> bool {
        if message == commitment {
            if let Some(index) = self.attestations.iter().position(|a| matches!(a, Attestation::Pending(u) if u == url)) {
                self.attestations.remove(index);
                self.attestations.extend(upgrade.attestations.iter().cloned());
                self.ops.extend(upgrade.ops.iter().cloned());
                return true;
            }
        }
        self.ops.iter_mut().any(|(op, child)| {
            let next = op.apply(message);
            child.graft(&next, commitment, url, upgrade)
        })
    }
}

/// A detached .ots file for a SHA-256 digest.
pub fn ots_file(digest: &[u8; 32], timestamp: &Timestamp) -> Vec<u8> {
    let mut out = HEADER.to_vec();
    out.push(0x01); // major version
    out.push(0x08); // file hash: SHA-256
    out.extend_from_slice(digest);
    out.extend_from_slice(&timestamp.serialize());
    out
}

pub fn parse_ots_file(bytes: &[u8]) -> SourceResult<([u8; 32], Timestamp)> {
    let rest = bytes.strip_prefix(HEADER).ok_or("Not an OpenTimestamps proof")?;
    let rest = rest.strip_prefix(&[0x01, 0x08][..]).ok_or("Only SHA-256 version 1 proofs are supported")?;
    let digest: [u8; 32] = rest.get(..32).ok_or("Truncated proof")?.try_into().unwrap();
    Ok((digest, Timestamp::parse(&rest[32..])?))
}

fn calendars() -> Vec<String> {
    match std::env::var("CORTEXOS_OTS_CALENDARS") {
        Ok(list) if !list.trim().is_empty() => list.split(',').map(|url| url.trim().trim_end_matches('/').to_owned()).collect(),
        _ => DEFAULT_CALENDARS.iter().map(|url| (*url).to_owned()).collect(),
    }
}

fn read_limited(response: ureq::Response) -> SourceResult<Vec<u8>> {
    let mut body = Vec::new();
    response.into_reader().take(MAX_RESPONSE + 1).read_to_end(&mut body)?;
    if body.len() as u64 > MAX_RESPONSE {
        return Err("Calendar response too large".into());
    }
    Ok(body)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent("cortexos-ots")
        .build()
}

#[derive(Debug, serde::Serialize)]
pub struct CheckpointStatus {
    pub id: i64,
    pub created_at: i64,
    pub digest: String,
    pub calendars: usize,
    pub pending: Vec<String>,
    pub bitcoin: Vec<u64>,
}

impl Record {
    pub fn set_ots_consent(&self, enabled: bool) -> SourceResult<()> {
        let writer = self.writer.lock().unwrap();
        writer.execute(
            "INSERT INTO settings(key, value) VALUES ('opentimestamps_consent', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [if enabled { "on" } else { "off" }],
        )?;
        Ok(())
    }

    pub fn ots_consent(&self) -> SourceResult<bool> {
        Ok(self.read(|db| {
            db.query_row("SELECT value = 'on' FROM settings WHERE key = 'opentimestamps_consent'", [], |row| row.get(0))
                .optional()
                .map(|value| value.unwrap_or(false))
        })?)
    }

    /// SHA-256 over every entry's content hash and every version's content, in id order: one
    /// 32-byte commitment to the whole record's authored and captured state.
    pub fn checkpoint_digest(&self) -> SourceResult<[u8; 32]> {
        Ok(self.read(|db| {
            let mut hash = Sha256::new();
            // The original name stays in this label so earlier timestamp proofs still verify.
            hash.update(b"corpusbrain checkpoint v1\0");
            let mut entries = db.prepare("SELECT id, content_hash, tombstoned FROM entries ORDER BY id")?;
            let mut rows = entries.query([])?;
            while let Some(row) = rows.next()? {
                hash.update(row.get::<_, i64>(0)?.to_le_bytes());
                hash.update(row.get::<_, Vec<u8>>(1)?);
                hash.update([row.get::<_, u8>(2)?]);
            }
            let mut versions = db.prepare("SELECT id, entry_id, content FROM entry_versions ORDER BY id")?;
            let mut rows = versions.query([])?;
            while let Some(row) = rows.next()? {
                hash.update(row.get::<_, i64>(0)?.to_le_bytes());
                hash.update(row.get::<_, i64>(1)?.to_le_bytes());
                hash.update(Sha256::digest(row.get::<_, Vec<u8>>(2)?));
            }
            Ok(hash.finalize().into())
        })?)
    }

    /// Submit a checkpoint to the calendars and keep the pending proof. Refuses without consent.
    pub fn ots_stamp(&self) -> SourceResult<CheckpointStatus> {
        if !self.ots_consent()? {
            return Err("OpenTimestamps is off. Turn it on with --ots-consent on after reading what it sends.".into());
        }
        let digest = self.checkpoint_digest()?;
        // A random nonce keeps the submitted hash from revealing the checkpoint itself.
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(std::io::Error::other)?;
        let mut root = Timestamp::default();
        let mut submitted = Timestamp::default();
        let commitment = Sha256::digest([digest.as_slice(), &nonce].concat()).to_vec();
        let agent = agent();
        let mut accepted = 0;
        for calendar in calendars() {
            let Ok(response) = agent
                .post(&format!("{calendar}/digest"))
                .set("Accept", "application/vnd.opentimestamps.v1")
                .send_bytes(&commitment)
            else {
                continue;
            };
            let Ok(body) = read_limited(response) else { continue };
            if let Ok(proof) = Timestamp::parse(&body) {
                submitted.attestations.extend(proof.attestations);
                submitted.ops.extend(proof.ops);
                accepted += 1;
            }
        }
        if accepted == 0 {
            return Err("No calendar accepted the checkpoint".into());
        }
        root.ops.push((Op::Append(nonce.to_vec()), Timestamp { ops: vec![(Op::Sha256, submitted)], ..Timestamp::default() }));
        let proof = ots_file(&digest, &root);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
        let id: i64 = {
            let writer = self.writer.lock().unwrap();
            writer.query_row(
                "INSERT INTO checkpoints(created_at, digest, proof) VALUES (?1, ?2, ?3) RETURNING id",
                params![now, digest.as_slice(), proof],
                |row| row.get(0),
            )?
        };
        self.ots_status(id)
    }

    /// Ask each pending calendar for its upgraded proof and graft what has completed.
    pub fn ots_upgrade(&self, id: i64) -> SourceResult<CheckpointStatus> {
        if !self.ots_consent()? {
            return Err("OpenTimestamps is off.".into());
        }
        let proof: Vec<u8> = self.read(|db| db.query_row("SELECT proof FROM checkpoints WHERE id = ?1", [id], |row| row.get(0)))?;
        let (digest, mut timestamp) = parse_ots_file(&proof)?;
        let agent = agent();
        let mut changed = false;
        for (commitment, attestation) in timestamp.attestations_from(&digest) {
            let Attestation::Pending(url) = attestation else { continue };
            // Only calendars this proof was submitted to, and only over HTTPS (or the test override).
            if !calendars().iter().any(|calendar| calendar == url.trim_end_matches('/')) {
                continue;
            }
            let hex: String = commitment.iter().map(|byte| format!("{byte:02x}")).collect();
            let Ok(response) = agent.get(&format!("{}/timestamp/{hex}", url.trim_end_matches('/'))).call() else { continue };
            let Ok(body) = read_limited(response) else { continue };
            if let Ok(upgrade) = Timestamp::parse(&body) {
                changed |= timestamp.graft(&digest, &commitment, &url, &upgrade);
            }
        }
        if changed {
            let writer = self.writer.lock().unwrap();
            writer.execute("UPDATE checkpoints SET proof = ?2 WHERE id = ?1", params![id, ots_file(&digest, &timestamp)])?;
        }
        self.ots_status(id)
    }

    /// Offline verification: replay the proof from its digest and list what it attests.
    pub fn ots_status(&self, id: i64) -> SourceResult<CheckpointStatus> {
        let (created_at, proof): (i64, Vec<u8>) =
            self.read(|db| db.query_row("SELECT created_at, proof FROM checkpoints WHERE id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?))))?;
        let (digest, timestamp) = parse_ots_file(&proof)?;
        let attestations = timestamp.attestations_from(&digest);
        Ok(CheckpointStatus {
            id,
            created_at,
            digest: digest.iter().map(|byte| format!("{byte:02x}")).collect(),
            calendars: attestations.len(),
            pending: attestations.iter().filter_map(|(_, a)| match a { Attestation::Pending(url) => Some(url.clone()), _ => None }).collect(),
            bitcoin: attestations.iter().filter_map(|(_, a)| match a { Attestation::Bitcoin(height) => Some(*height), _ => None }).collect(),
        })
    }

    /// The stored proof as a standard .ots file, verifiable with the stock `ots` client.
    pub fn ots_proof(&self, id: i64) -> SourceResult<Vec<u8>> {
        Ok(self.read(|db| db.query_row("SELECT proof FROM checkpoints WHERE id = ?1", [id], |row| row.get(0)))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Timestamp {
        Timestamp {
            attestations: vec![],
            ops: vec![(
                Op::Append(vec![1, 2, 3]),
                Timestamp {
                    attestations: vec![],
                    ops: vec![(
                        Op::Sha256,
                        Timestamp {
                            attestations: vec![
                                Attestation::Pending("https://calendar.example".into()),
                                Attestation::Bitcoin(840_000),
                            ],
                            ops: vec![(Op::Prepend(vec![9]), Timestamp { attestations: vec![Attestation::Bitcoin(1)], ops: vec![] })],
                        },
                    )],
                },
            )],
        }
    }

    #[test]
    fn proofs_round_trip_and_replay() {
        let timestamp = sample();
        let bytes = timestamp.serialize();
        assert_eq!(Timestamp::parse(&bytes).unwrap(), timestamp);
        let digest = [7u8; 32];
        let file = ots_file(&digest, &timestamp);
        let (parsed_digest, parsed) = parse_ots_file(&file).unwrap();
        assert_eq!((parsed_digest, &parsed), (digest, &timestamp));
        let found = parsed.attestations_from(&digest);
        let expected = Sha256::digest([digest.as_slice(), &[1, 2, 3]].concat()).to_vec();
        assert_eq!(found[0].0, expected);
        assert_eq!(found.len(), 3);
        assert!(Timestamp::parse(&[0xf0, 0x05, 1]).is_err(), "truncated input must fail");
    }

    #[test]
    fn grafting_replaces_a_pending_attestation() {
        let mut timestamp = sample();
        let digest = [7u8; 32];
        let commitment = Sha256::digest([digest.as_slice(), &[1, 2, 3]].concat()).to_vec();
        let upgrade = Timestamp { attestations: vec![Attestation::Bitcoin(900_000)], ops: vec![] };
        assert!(timestamp.graft(&digest, &commitment, "https://calendar.example", &upgrade));
        let found = timestamp.attestations_from(&digest);
        assert!(found.iter().all(|(_, a)| !matches!(a, Attestation::Pending(_))));
        assert!(found.iter().any(|(_, a)| *a == Attestation::Bitcoin(900_000)));
    }

    #[test]
    fn stamping_requires_consent_and_upgrades_from_a_calendar() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        // A local calendar: answers /digest with a pending proof, then /timestamp with Bitcoin.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let url = address.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header == "\r\n" { break; }
                    if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                std::io::Read::read_exact(&mut reader, &mut body).unwrap();
                let proof = if request.starts_with("POST /digest") {
                    Timestamp { attestations: vec![Attestation::Pending(url.clone())], ops: vec![] }
                } else {
                    Timestamp { attestations: vec![Attestation::Bitcoin(840_123)], ops: vec![] }
                }
                .serialize();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", proof.len()).unwrap();
                stream.write_all(&proof).unwrap();
            }
        });
        // SAFETY (test only): this test owns the variable for its duration.
        unsafe { std::env::set_var("CORTEXOS_OTS_CALENDARS", &address) };
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        assert!(record.ots_stamp().is_err(), "no consent, nothing sent");
        record.set_ots_consent(true).unwrap();
        let stamped = record.ots_stamp().unwrap();
        assert_eq!(stamped.pending, vec![address.clone()]);
        let upgraded = record.ots_upgrade(stamped.id).unwrap();
        assert!(upgraded.pending.is_empty());
        assert_eq!(upgraded.bitcoin, vec![840_123]);
        let (digest, _) = parse_ots_file(&record.ots_proof(stamped.id).unwrap()).unwrap();
        assert_eq!(digest, record.checkpoint_digest().unwrap());
        unsafe { std::env::remove_var("CORTEXOS_OTS_CALENDARS") };
    }
}
