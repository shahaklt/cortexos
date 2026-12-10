//! Learning from corrections: when a follow-up says the last answer was wrong or did not work,
//! that is logged as a lesson in cortexOS (every agent's brief includes lessons), and "did not
//! work" also nudges the router one notch harder, since the model chosen was probably too weak.

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Correction {
    Wrong,
    /// The fix did not work: the chosen model was likely too weak.
    TooWeak,
}

pub fn detect(text: &str) -> Option<Correction> {
    let t = text.trim().to_lowercase();
    const WEAK: [&str; 7] = ["still broken", "still doesn't", "still fails", "didn't work", "did not work", "doesn't work", "same error"];
    const WRONG: [&str; 9] = ["no,", "no.", "nope", "wrong", "that's not", "thats not", "not what i", "you missed", "you forgot"];
    if WEAK.iter().any(|p| t.contains(p)) {
        Some(Correction::TooWeak)
    } else if WRONG.iter().any(|p| t.starts_with(p) || (p.len() > 6 && t.contains(p))) {
        Some(Correction::Wrong)
    } else {
        None
    }
}

/// The router bias after a correction, kept within ±15 so a bad day cannot run away.
pub fn nudge(bias: i32, correction: Correction) -> i32 {
    match correction {
        Correction::TooWeak => (bias + 3).min(15),
        Correction::Wrong => bias,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrections_are_recognised_and_nudge_within_limits() {
        assert_eq!(detect("no, that's the wrong file"), Some(Correction::Wrong));
        assert_eq!(detect("it still fails with the same error"), Some(Correction::TooWeak));
        assert_eq!(detect("now add a test for it"), None);
        assert_eq!(detect("nothing else to do"), None, "a word that merely starts with 'no' is not a correction");
        assert_eq!(nudge(14, Correction::TooWeak), 15);
        assert_eq!(nudge(15, Correction::TooWeak), 15);
        assert_eq!(nudge(2, Correction::Wrong), 2);
    }
}
