//! A small local decision model, in the Jev style: a question and context, plus a fixed list of
//! options, go in; a probability per option comes out. Nothing is generated or stored as prose.
//!
//! The model is a small local embedding model run by Ollama, chosen by the user
//! (`cortexos agent model nomic-embed-text`, or CORTEXOS_OLLAMA_MODEL). The question and context
//! and each option are embedded; cosine similarities become probabilities through a softmax.
//! "None of these" is an option whose similarity is a fixed bar, so an unrelated input lands on
//! it. Small chat models were tried first: they picked "none" for plainly related notes, while
//! embeddings got them right in a few milliseconds.
//!
//! Before any text is sent, Ollama must report the model as installed on this machine (not a
//! remote alias), and requests only go to the loopback address. With no model, a lexical scorer
//! gives the same shape of answer from word overlap.

use crate::source::SourceResult;
use crate::{Record, local_model};
use serde::Serialize;
use std::collections::HashSet;

pub const LEXICAL: &str = "no-ai:lexical-v1";
/// Softmax temperature over cosine similarities: a 0.05 gap is a factor of e.
const TEMPERATURE: f32 = 0.05;
const MAX_CHARS: usize = 6000;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Decision {
    /// One per option, summing to 1.
    pub probabilities: Vec<f64>,
    /// The model that decided, or the lexical scorer.
    pub by: String,
}

impl Decision {
    /// The best option and its probability.
    pub fn best(&self) -> Option<(usize, f64)> {
        self.probabilities.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1))
    }
}

fn words(text: &str) -> HashSet<String> {
    text.split(|ch: char| !ch.is_alphanumeric()).filter(|word| word.chars().count() >= 3).map(str::to_lowercase).collect()
}

fn normalized(scores: Vec<f64>) -> Vec<f64> {
    let total: f64 = scores.iter().map(|s| s.max(0.0)).sum();
    if total <= 0.0 {
        return vec![1.0 / scores.len().max(1) as f64; scores.len()];
    }
    scores.into_iter().map(|s| s.max(0.0) / total).collect()
}

/// Word overlap between the question and context and each option. An option of the form
/// "Name: description" scores its name twice.
pub fn lexical(question: &str, context: &str, options: &[String]) -> Decision {
    let text = words(&format!("{question} {context}"));
    let scores = options
        .iter()
        .map(|option| {
            let (name, description) = option.split_once(':').unwrap_or((option, ""));
            0.05 + 2.0 * words(name).intersection(&text).count() as f64 + words(description).intersection(&text).count() as f64
        })
        .collect();
    Decision { probabilities: normalized(scores), by: LEXICAL.into() }
}

pub(crate) fn bounded(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let (mut dot, mut aa, mut bb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        aa += x * x;
        bb += y * y;
    }
    if aa == 0.0 || bb == 0.0 { 0.0 } else { dot / (aa.sqrt() * bb.sqrt()) }
}

/// Probabilities from similarities: a softmax, with an optional "none of these" option at a fixed
/// similarity bar appended last.
pub fn from_similarities(similarities: &[f32], none_at: Option<f32>) -> Vec<f64> {
    let all: Vec<f32> = similarities.iter().copied().chain(none_at).collect();
    let top = all.iter().copied().fold(f32::MIN, f32::max);
    let weights: Vec<f64> = all.iter().map(|s| f64::from(((s - top) / TEMPERATURE).exp())).collect();
    normalized(weights)
}

/// Some embedding models want to be told which side of a search a text is on.
pub(crate) fn prefixed(model: &str, query: bool, text: &str) -> String {
    let text = bounded(text, MAX_CHARS);
    if model.starts_with("nomic-embed") {
        format!("{}{text}", if query { "search_query: " } else { "search_document: " })
    } else {
        text.to_owned()
    }
}

/// Embeds texts with the local model, after checking it is installed on this machine.
pub fn embed(model: &str, query: bool, texts: &[&str]) -> SourceResult<Vec<Vec<f32>>> {
    local_model::verify_installed(model)?;
    let texts: Vec<String> = texts.iter().map(|text| prefixed(model, query, text)).collect();
    local_model::embed(model, &texts)
}

/// Stores a vector compactly: an f32 scale, then one signed byte per dimension.
pub fn quantize(vector: &[f32]) -> Vec<u8> {
    let scale = vector.iter().fold(0f32, |m, v| m.max(v.abs())) / 127.0;
    let mut bytes = scale.to_le_bytes().to_vec();
    bytes.extend(vector.iter().map(|v| if scale == 0.0 { 0 } else { (v / scale).round().clamp(-127.0, 127.0) as i8 as u8 }));
    bytes
}

pub fn dequantize(bytes: &[u8]) -> Vec<f32> {
    if bytes.len() < 4 {
        return Vec::new();
    }
    let scale = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    bytes[4..].iter().map(|b| f32::from(*b as i8) * scale).collect()
}

impl Record {
    /// The user's local model: the environment variable wins, then the saved setting.
    pub fn local_model_name(&self) -> Option<String> {
        local_model::configured_model()
            .or_else(|| self.setting("local_model.name").ok().flatten())
            .filter(|name| local_model::valid_name(name))
    }

    /// Saves (or with None, clears) the local model after checking it is installed locally.
    pub fn set_local_model(&self, name: Option<&str>) -> SourceResult<()> {
        if let Some(name) = name {
            local_model::verify_installed(name)?;
            embed(name, true, &["test"]).map_err(|_| format!("{name} is not an embedding model; try nomic-embed-text"))?;
        }
        self.set_setting("local_model.name", name.unwrap_or(""))?;
        Ok(())
    }

    /// Decides with the local model when there is one and it answers; otherwise lexically.
    /// `none_at` adds a "none of these" option (last) at that similarity.
    pub fn decide(&self, question: &str, context: &str, options: &[String], none_at: Option<f32>) -> Decision {
        if let Some(model) = self.local_model_name() {
            let query = format!("{question}\n{context}");
            let documents: Vec<&str> = options.iter().map(String::as_str).collect();
            if let (Ok(query), Ok(documents)) = (embed(&model, true, &[&query]), embed(&model, false, &documents)) {
                let similarities: Vec<f32> = documents.iter().map(|document| cosine(&query[0], document)).collect();
                return Decision { probabilities: from_similarities(&similarities, none_at), by: model };
            }
        }
        let mut options = options.to_vec();
        if none_at.is_some() {
            options.push("None of these".into());
        }
        lexical(question, context, &options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_decisions_follow_the_words() {
        let options = vec!["Harbour: sensor firmware, calibration".to_owned(), "Thesis: tides essay, chapters".to_owned(), "None of these".to_owned()];
        let decision = lexical("Which project is this about?", "Fixed the calibration offset in harbour/sensor.rs", &options);
        assert_eq!(decision.best().unwrap().0, 0);
        assert!((decision.probabilities.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        let unrelated = lexical("Which project?", "bought groceries", &options);
        assert!(unrelated.probabilities.iter().all(|p| (p - 1.0 / 3.0).abs() < 1e-9));
    }

    #[test]
    fn similarities_become_probabilities() {
        let p = from_similarities(&[0.64, 0.36], Some(0.5));
        assert!(p[0] > 0.9 && p[2] < 0.1, "{p:?}");
        let none = from_similarities(&[0.44, 0.43], Some(0.5));
        assert_eq!(Decision { probabilities: none, by: String::new() }.best().unwrap().0, 2);
        assert_eq!(normalized(vec![0.0, 0.0]), vec![0.5, 0.5]);
        assert_eq!(bounded("añb", 2), "a");
    }

    #[test]
    fn vectors_survive_quantizing() {
        let vector: Vec<f32> = (0..768).map(|i| ((i as f32) * 0.37).sin()).collect();
        let back = dequantize(&quantize(&vector));
        assert_eq!(back.len(), 768);
        assert!(cosine(&vector, &back) > 0.999);
        assert_eq!(quantize(&vector).len(), 772);
    }

    #[test]
    #[ignore = "needs a local Ollama with CORTEXOS_TEST_MODEL (an embedding model) installed"]
    fn a_local_model_decides() {
        let model = std::env::var("CORTEXOS_TEST_MODEL").unwrap();
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        record.set_local_model(Some(&model)).unwrap();
        let options = vec!["Harbour: boat sensor firmware, depth logger, calibration".to_owned(), "Thesis: essay about tides, chapters, citations".to_owned()];
        let ask = |text: &str| record.decide("Which project is this note about?", text, &options, Some(crate::autotag::NONE_AT)).best().unwrap().0;
        assert_eq!(ask("Flashed new firmware to the depth sensor, calibration still off by 3 cm"), 0);
        assert_eq!(ask("Chapter 3 draft: tidal ranges in the Bay of Fundy"), 1);
        assert_eq!(ask("Groceries: eggs, rice, olive oil"), 2);
    }
}
