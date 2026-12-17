//! A small S3-compatible object store client (Cloudflare R2, Backblaze B2, MinIO, AWS) signed with
//! AWS Signature V4, plus a folder-backed store used by tests and for trying the sync locally.
//! Only what cloud sync needs: put, get, delete and list.

use ring::{digest, hmac};
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

pub type Res<T> = Result<T, String>;

pub trait Store: Send + Sync {
    fn put(&self, key: &str, body: &[u8]) -> Res<()>;
    fn get(&self, key: &str) -> Res<Option<Vec<u8>>>;
    fn delete(&self, key: &str) -> Res<()>;
    /// Keys (and sizes) under `prefix`, sorted, strictly after `start_after`, at most `limit`.
    fn list(&self, prefix: &str, start_after: Option<&str>, limit: usize) -> Res<Vec<(String, u64)>>;
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha_hex(data: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, data).as_ref())
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data).as_ref().to_vec()
}

/// Percent-encodes everything but unreserved characters (and `/` when `keep_slash`).
fn encode(text: &str, keep_slash: bool) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') || (keep_slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `20130524T000000Z` for a Unix time.
pub fn amz_date(at: i64) -> String {
    let (days, secs) = (at.div_euclid(86_400), at.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", secs / 3600, secs % 3600 / 60, secs % 60)
}

/// The `Authorization` header value. `headers` are the lowercase names and values to sign
/// (including `host`, `x-amz-content-sha256`, `x-amz-date`), sorted by name.
#[allow(clippy::too_many_arguments)]
pub fn authorization(method: &str, path: &str, query: &[(String, String)], headers: &[(String, String)], payload_hash: &str, date: &str, region: &str, access: &str, secret: &str) -> String {
    let mut query: Vec<(String, String)> = query.iter().map(|(k, v)| (encode(k, false), encode(v, false))).collect();
    query.sort();
    let query = query.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let names = headers.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
    let block: String = headers.iter().map(|(k, v)| format!("{k}:{}\n", v.trim())).collect();
    let canonical = format!("{method}\n{path}\n{query}\n{block}\n{names}\n{payload_hash}");
    let day = &date[..8];
    let scope = format!("{day}/{region}/s3/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{}", sha_hex(canonical.as_bytes()));
    let mut key = hmac(format!("AWS4{secret}").as_bytes(), day.as_bytes());
    for part in [region, "s3", "aws4_request"] {
        key = hmac(&key, part.as_bytes());
    }
    format!("AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={names}, Signature={}", hex(&hmac(&key, to_sign.as_bytes())))
}

/// SigV4 region for an endpoint: AWS S3 hosts name it (`s3.us-east-1.amazonaws.com`); R2 and
/// other S3 services take "auto".
pub fn region_for(endpoint: &str) -> String {
    let host = endpoint.trim_start_matches("https://").trim_start_matches("http://").split('/').next().unwrap_or_default();
    match host.strip_suffix(".amazonaws.com").and_then(|rest| rest.strip_prefix("s3.").or_else(|| rest.strip_prefix("s3-"))) {
        Some(region) if !region.is_empty() => region.to_owned(),
        Some(_) | None if host == "s3.amazonaws.com" => "us-east-1".to_owned(),
        _ => "auto".to_owned(),
    }
}

pub struct S3 {
    /// `https://<account>.r2.cloudflarestorage.com`
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access: String,
    pub secret: String,
}

impl S3 {
    fn call(&self, method: &str, key: &str, query: &[(String, String)], body: &[u8]) -> Res<ureq::Response> {
        let host = self.endpoint.trim_end_matches('/').trim_start_matches("https://").trim_start_matches("http://").to_owned();
        let path = format!("/{}/{}", encode(&self.bucket, false), encode(key, true));
        let path = path.trim_end_matches('/').to_owned() + if key.is_empty() { "/" } else { "" };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default();
        let date = amz_date(now);
        let payload = sha_hex(body);
        let headers = vec![("host".to_owned(), host.clone()), ("x-amz-content-sha256".to_owned(), payload.clone()), ("x-amz-date".to_owned(), date.clone())];
        let auth = authorization(method, &path, query, &headers, &payload, &date, &self.region, &self.access, &self.secret);
        let mut qs: Vec<(String, String)> = query.iter().map(|(k, v)| (encode(k, false), encode(v, false))).collect();
        qs.sort();
        let url = format!("{}{}{}", self.endpoint.trim_end_matches('/'), path, if qs.is_empty() { String::new() } else { format!("?{}", qs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")) });
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(120)).build();
        agent
            .request(method, &url)
            .set("x-amz-content-sha256", &payload)
            .set("x-amz-date", &date)
            .set("Authorization", &auth)
            .send_bytes(body)
            .map_err(|e| match e {
                ureq::Error::Status(code, response) => format!("{method} {key}: HTTP {code} {}", response.into_string().unwrap_or_default().chars().take(200).collect::<String>()),
                other => format!("{method} {key}: {other}"),
            })
    }
}

impl Store for S3 {
    fn put(&self, key: &str, body: &[u8]) -> Res<()> {
        self.call("PUT", key, &[], body).map(|_| ())
    }

    fn get(&self, key: &str) -> Res<Option<Vec<u8>>> {
        match self.call("GET", key, &[], b"") {
            Ok(response) => {
                let mut out = Vec::new();
                response.into_reader().take(512 << 20).read_to_end(&mut out).map_err(|e| e.to_string())?;
                Ok(Some(out))
            }
            Err(e) if e.contains("HTTP 404") => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn delete(&self, key: &str) -> Res<()> {
        match self.call("DELETE", key, &[], b"") {
            Err(e) if !e.contains("HTTP 404") => Err(e),
            _ => Ok(()),
        }
    }

    fn list(&self, prefix: &str, start_after: Option<&str>, limit: usize) -> Res<Vec<(String, u64)>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        let key = regex::Regex::new(r"<Contents>.*?<Key>(.*?)</Key>.*?<Size>(\d+)</Size>.*?</Contents>").map_err(|e| e.to_string())?;
        loop {
            let mut query = vec![("list-type".to_owned(), "2".to_owned()), ("prefix".to_owned(), prefix.to_owned()), ("max-keys".to_owned(), (limit - out.len()).clamp(1, 1000).to_string())];
            if let Some(after) = start_after {
                query.push(("start-after".to_owned(), after.to_owned()));
            }
            if let Some(t) = &token {
                query.push(("continuation-token".to_owned(), t.clone()));
            }
            let text = self.call("GET", "", &query, b"")?.into_string().map_err(|e| e.to_string())?;
            for caps in key.captures_iter(&text) {
                out.push((xml_unescape(&caps[1]), caps[2].parse().unwrap_or(0)));
            }
            let more = text.contains("<IsTruncated>true</IsTruncated>");
            token = text.split("<NextContinuationToken>").nth(1).and_then(|t| t.split("</NextContinuationToken>").next()).map(xml_unescape);
            if !more || token.is_none() || out.len() >= limit {
                break;
            }
        }
        out.truncate(limit);
        Ok(out)
    }
}

fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// A folder acting as a bucket: for tests, and for trying cloud sync without an account.
pub struct DirStore(pub PathBuf);

impl DirStore {
    fn file(&self, key: &str) -> Res<PathBuf> {
        if key.split('/').any(|p| p == ".." || p.is_empty()) {
            return Err(format!("bad key {key}"));
        }
        Ok(self.0.join(key))
    }
}

impl Store for DirStore {
    fn put(&self, key: &str, body: &[u8]) -> Res<()> {
        let path = self.file(key)?;
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, body).map_err(|e| e.to_string())
    }

    fn get(&self, key: &str) -> Res<Option<Vec<u8>>> {
        match std::fs::read(self.file(key)?) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    fn delete(&self, key: &str) -> Res<()> {
        let _ = std::fs::remove_file(self.file(key)?);
        Ok(())
    }

    fn list(&self, prefix: &str, start_after: Option<&str>, limit: usize) -> Res<Vec<(String, u64)>> {
        fn walk(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<(String, u64)>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, base, out);
                } else if let (Ok(rel), Ok(meta)) = (path.strip_prefix(base), entry.metadata()) {
                    out.push((rel.to_string_lossy().replace('\\', "/"), meta.len()));
                }
            }
        }
        let mut all = Vec::new();
        walk(&self.0, &self.0, &mut all);
        all.retain(|(k, _)| k.starts_with(prefix) && start_after.is_none_or(|a| k.as_str() > a));
        all.sort();
        all.truncate(limit);
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn region_from_endpoint() {
        assert_eq!(super::region_for("https://s3.us-east-1.amazonaws.com"), "us-east-1");
        assert_eq!(super::region_for("https://s3.amazonaws.com"), "us-east-1");
        assert_eq!(super::region_for("https://abc123.r2.cloudflarestorage.com"), "auto");
    }

    use super::*;

    #[test]
    fn signature_matches_the_aws_documented_example() {
        // https://docs.aws.amazon.com/AmazonS3/latest/API/sig-v4-header-based-auth.html (GET Object with Range)
        let headers = vec![
            ("host".to_owned(), "examplebucket.s3.amazonaws.com".to_owned()),
            ("range".to_owned(), "bytes=0-9".to_owned()),
            ("x-amz-content-sha256".to_owned(), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned()),
            ("x-amz-date".to_owned(), "20130524T000000Z".to_owned()),
        ];
        let auth = authorization("GET", "/test.txt", &[], &headers, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", "20130524T000000Z", "us-east-1", "AKIAIOSFODNN7EXAMPLE", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY");
        assert!(auth.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"), "{auth}");
    }

    #[test]
    fn dates_and_dir_store_behave() {
        assert_eq!(amz_date(1_369_353_600), "20130524T000000Z");
        assert_eq!(amz_date(1_796_860_057), "20261209T234737Z");
        let dir = tempfile::tempdir().unwrap();
        let store = DirStore(dir.path().to_path_buf());
        for k in ["seg/a/000000000002", "seg/a/000000000001", "seg/b/000000000001", "dev/a"] {
            store.put(k, b"xy").unwrap();
        }
        let keys: Vec<String> = store.list("seg/a/", Some("seg/a/000000000001"), 10).unwrap().into_iter().map(|(k, _)| k).collect();
        assert_eq!(keys, vec!["seg/a/000000000002"]);
        assert_eq!(store.get("dev/a").unwrap().as_deref(), Some(&b"xy"[..]));
        store.delete("dev/a").unwrap();
        assert!(store.get("dev/a").unwrap().is_none());
        assert!(store.put("../x", b"").is_err());
    }
}
