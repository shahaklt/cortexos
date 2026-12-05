use crate::{Record, source::SourceResult};
use rusqlite::params;
use std::io::Write;
use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
pub(crate) fn capture_x11(
    record: &Record,
    window: u32,
    occurred_at: i64,
) -> SourceResult<Option<i64>> {
    let output = Command::new("timeout")
        .args(["8s", "import", "-window"])
        .arg(format!("0x{window:x}"))
        .args(["-resize", "1920x1080>", "png:-"])
        .output()?;
    // A window can disappear between the focus sample and the image request.
    if !output.status.success() {
        return Ok(None);
    }
    store_screened_png(record, output.stdout, occurred_at)
}

#[cfg(target_os = "linux")]
pub fn portal_capture(record: &Record) -> SourceResult<Option<i64>> {
    use ashpd::desktop::screenshot::Screenshot;
    use std::io::Read;
    use std::time::{SystemTime, UNIX_EPOCH};

    let screenshot = pollster::block_on(async {
        Screenshot::request()
            .interactive(true)
            .send()
            .await?
            .response()
    })?;
    let file = url::Url::parse(screenshot.uri().as_str())?
        .to_file_path()
        .map_err(|_| "The screenshot portal returned a non-local image URI")?;
    let mut image = Vec::new();
    std::fs::File::open(file)?
        .take(12 * 1024 * 1024 + 1)
        .read_to_end(&mut image)?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
    store_screened_png(record, image, time)
}

/// OCR for secret screening. A screenshot whose text cannot be read is never stored: without the
/// text there is no way to screen it.
#[cfg(target_os = "linux")]
fn recognise(image: &[u8]) -> SourceResult<Option<String>> {
    let mut ocr = Command::new("timeout")
        .args(["12s", "tesseract", "stdin", "stdout"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let write = ocr.stdin.take().expect("piped stdin").write_all(image);
    let output = ocr.wait_with_output()?;
    if write.is_err() || !output.status.success() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
}

/// Elsewhere: Tesseract from PATH with the same 12 second limit (Windows has no `timeout`).
#[cfg(not(target_os = "linux"))]
fn recognise(image: &[u8]) -> SourceResult<Option<String>> {
    use std::time::{Duration, Instant};
    let Ok(mut ocr) = Command::new("tesseract")
        .args(["stdin", "stdout"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Ok(None);
    };
    let write = ocr.stdin.take().expect("piped stdin").write_all(image);
    let started = Instant::now();
    while ocr.try_wait()?.is_none() {
        if started.elapsed() > Duration::from_secs(12) {
            let _ = ocr.kill();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = ocr.wait_with_output()?;
    if write.is_err() || !output.status.success() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
}

/// Whether an OCR engine is available, so capture can refuse to start rather than drop every frame.
#[cfg(not(target_os = "linux"))]
pub(crate) fn ocr_available() -> bool {
    Command::new("tesseract")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub(crate) fn store_screened_png(
    record: &Record,
    image: Vec<u8>,
    occurred_at: i64,
) -> SourceResult<Option<i64>> {
    if !image.starts_with(b"\x89PNG\r\n\x1a\n") || image.len() > 12 * 1024 * 1024 {
        return Ok(None);
    }
    let Some(text) = recognise(&image)? else {
        return Ok(None);
    };
    if looks_sensitive(&text) || crate::secret_screen::mask(&text) != text {
        return Ok(None);
    }
    let mut writer = record.writer.lock().unwrap();
    let transaction = writer.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if crate::source::capture_paused(&transaction)?
        || crate::source::source_paused(&transaction, "screenshots")?
        || crate::source::capture_discarded(&transaction, occurred_at)?
    {
        return Ok(None);
    }
    let id: i64 = transaction.query_row(
        "INSERT INTO screenshots(occurred_at, mime, image, ocr_text) VALUES (?1, 'image/png', ?2, ?3) RETURNING id",
        params![occurred_at, image, text.as_str()],
        |row| row.get(0),
    )?;
    let start = occurred_at.div_euclid(300) * 300;
    transaction.execute(
        "INSERT INTO moments (
             start, end, dominant_app, dominant_title, titles_json, screenshot_ids, keystrokes, idle_seconds
         ) VALUES (?1, ?1 + 300, '', '', '[]', json_array(?2), 0, 0)
         ON CONFLICT(start) DO UPDATE SET screenshot_ids = json_insert(moments.screenshot_ids, '$[#]', ?2)",
        params![start, id],
    )?;
    transaction.commit()?;
    Ok(Some(id))
}

fn looks_sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "password",
        "api key",
        "api_key",
        "access token",
        "secret key",
        "private key",
        "verification code",
        "recovery code",
        "bearer ",
        "postgres://",
        "postgresql://",
        "mongodb://",
        "otpauth://",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase))
}

#[cfg(target_os = "linux")]
pub(crate) fn check_tools() -> SourceResult<()> {
    for (command, args) in [
        ("timeout", &["--version"][..]),
        ("import", &["-version"][..]),
        ("tesseract", &["--version"][..]),
    ] {
        if !Command::new(command).args(args).output()?.status.success() {
            return Err(format!("Screenshot dependency unavailable: {command}").into());
        }
    }
    Ok(())
}
