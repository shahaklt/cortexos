use regex::Regex;
use std::{borrow::Cow, sync::LazyLock};

static RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r#"(?i)\b((?:[a-z0-9_]*(?:api[_-]?key|token|password|secret|private[_-]?key))[ \t]*[=:][ \t]*|--(?:api-key|token|password|secret)[ \t]+)(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s;&]+)"#, "${1}[REDACTED]"),
        (r"(?i)\b(bearer[ \t]+)[a-z0-9._~+/=-]+", "${1}[REDACTED]"),
        (r"\b(?:eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+|(?:gh[pousr]_|github_pat_|sk-|xox[baprs]-)[A-Za-z0-9_-]{12,}|AKIA[A-Z0-9]{16})\b", "[REDACTED]"),
        (r"(?i)\b(?:postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|amqps?)://[^\s'\x22]+", "[REDACTED]"),
        (r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)", "[REDACTED]"),
    ].into_iter().map(|(pattern, replacement)| (Regex::new(pattern).expect("valid secret-screen rule"), replacement)).collect()
});

static HIGH_ENTROPY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b[A-Za-z0-9_-]{32,}\b").expect("valid entropy rule"));

fn high_entropy(value: &str) -> bool {
    let mut counts = [0usize; 128];
    for byte in value.bytes() {
        counts[usize::from(byte)] += 1;
    }
    let total = value.len() as f64;
    counts
        .into_iter()
        .filter(|count| *count > 0)
        .map(|count| {
            let frequency = count as f64 / total;
            -frequency * frequency.log2()
        })
        .sum::<f64>()
        >= 4.3
        && value.bytes().any(|byte| byte.is_ascii_digit())
        && value.bytes().any(|byte| byte.is_ascii_alphabetic())
}

pub(crate) fn mask(text: &str) -> Cow<'_, str> {
    let mut result = Cow::Borrowed(text);
    for (pattern, replacement) in RULES.iter() {
        if let Cow::Owned(masked) = pattern.replace_all(&result, *replacement) {
            result = Cow::Owned(masked);
        }
    }
    let mut masked = String::new();
    let mut cursor = 0;
    for candidate in HIGH_ENTROPY
        .find_iter(&result)
        .filter(|item| high_entropy(item.as_str()))
    {
        masked.push_str(&result[cursor..candidate.start()]);
        masked.push_str("[REDACTED]");
        cursor = candidate.end();
    }
    if cursor == 0 {
        return result;
    }
    masked.push_str(&result[cursor..]);
    Cow::Owned(masked)
}

/// Text that reads like a password, code or key screen; it is not kept at all.
pub(crate) fn looks_sensitive(text: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_recognized_and_high_entropy_values() {
        let input = "API_KEY='generated fixture' curl -H 'Authorization: Bearer abc-123' postgres://user:pass@fixture";
        assert_eq!(
            mask(input),
            "API_KEY=[REDACTED] curl -H 'Authorization: Bearer [REDACTED]' [REDACTED]"
        );
        assert_eq!(
            mask("echo Ab2DE34ghIJ56mNO78qrST90vwXY21zK"),
            "echo [REDACTED]"
        );
        assert_eq!(mask("cargo test --workspace"), "cargo test --workspace");
    }
}
