//! Skill auto-distillation: when the same kind of task has been solved three or more times in a
//! project, the solutions are written up as a skill and put in cortexOS, which syncs it to every
//! device and agent. Repeated work becomes reusable know-how without anyone writing it.
//! A skill made here has the past solutions and, if a local model is installed, a short method
//! written from them. It is named `auto-...` so it is easy to review or delete (`skills-remove`).

use super::models::Config;
use crate::Record;
use crate::agent_memory::EventFilter;
use crate::skills::Bundle;
use std::collections::{BTreeMap, BTreeSet};

const STOP: [&str; 20] = ["the", "and", "for", "with", "that", "this", "from", "into", "add", "fix", "make", "use", "all", "not", "are", "should", "when", "then", "also", "have"];

fn tokens(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase).filter(|w| w.len() >= 3 && !STOP.contains(&w.as_str())).collect()
}

fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    let both = a.intersection(b).count() as f64;
    let either = a.union(b).count() as f64;
    if either == 0.0 { 0.0 } else { both / either }
}

pub struct Cluster {
    pub words: Vec<String>,
    pub items: Vec<(String, String)>,
}

/// Groups successful handoffs ("task → result") of the same project whose tasks share most of their words.
pub fn clusters(items: &[(i64, String, String)]) -> Vec<Cluster> {
    let mut groups: Vec<(i64, BTreeSet<String>, Vec<(String, String)>)> = Vec::new();
    for (project, task, result) in items {
        let t = tokens(task);
        if t.len() < 2 {
            continue;
        }
        match groups.iter_mut().find(|(p, seed, _)| p == project && jaccard(seed, &t) >= 0.5) {
            Some((_, seed, list)) => {
                *seed = seed.intersection(&t).cloned().collect::<BTreeSet<_>>().into_iter().chain(t.iter().cloned().filter(|_| false)).collect::<BTreeSet<_>>();
                if seed.len() < 2 { *seed = t.clone(); }
                list.push((task.clone(), result.clone()));
            }
            None => groups.push((*project, t, vec![(task.clone(), result.clone())])),
        }
    }
    groups.into_iter().filter(|(_, _, l)| l.len() >= 3).map(|(_, seed, items)| Cluster { words: seed.into_iter().collect(), items }).collect()
}

fn successes(record: &Record, now: i64) -> Vec<(i64, String, String)> {
    let filter = EventFilter { kind: Some("handoff"), since: now - 90 * 86_400, limit: 300, ..Default::default() };
    record
        .agent_events(&filter, true)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e["text"].as_str().is_some_and(|t| t.contains("outcome: success")))
        .filter_map(|e| {
            let first = e["text"].as_str()?.lines().next()?.to_owned();
            let (task, result) = first.split_once(" → ")?;
            Some((e["project_id"].as_i64().unwrap_or(0), task.to_owned(), result.to_owned()))
        })
        .collect()
}

fn clip(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// Writes a skill for each cluster that has none yet. Returns the names it created.
pub fn run(record: &Record, config: &Config, now: i64) -> Vec<String> {
    let mut made = Vec::new();
    for cluster in clusters(&successes(record, now)) {
        let name = format!("auto-{}", cluster.words.iter().take(3).cloned().collect::<Vec<_>>().join("-"));
        if !crate::skills::valid_name(&name) || record.skill(&name).ok().flatten().is_some() {
            continue;
        }
        let examples = cluster.items.iter().take(5).map(|(t, r)| format!("- {} → {}", clip(t, 140), clip(r, 200))).collect::<Vec<_>>().join("\n");
        let method = method_from_model(config, &examples).map(|m| format!("\n## Method\n{m}\n")).unwrap_or_default();
        let body = format!(
            "---\nname: {name}\ndescription: Use when the task is about {}. Written automatically from {} earlier solutions.\n---\n\n# {name}\n\nSolved {} times before. Past solutions, newest first:\n{examples}\n{method}",
            cluster.words.join(", "), cluster.items.len(), cluster.items.len()
        );
        let description = format!("Use when the task is about {}", cluster.words.join(", "));
        let bundle = Bundle { name: name.clone(), description, files: BTreeMap::from([("SKILL.md".to_owned(), body)]) };
        if matches!(record.skill_import(&bundle, now), Ok(Some(_))) {
            made.push(name);
        }
    }
    made
}

fn method_from_model(config: &Config, examples: &str) -> Option<String> {
    let spec = config.models.iter().filter(|m| m.enabled && m.provider == "ollama").max_by_key(|m| m.max_level)?;
    let system = "You turn several past solutions of the same kind of task into a short checklist for next time. At most 6 lines, imperative, no preamble.";
    let answer = super::providers::complete(spec, config, system, examples, std::path::Path::new(".")).ok()?.text;
    let t = answer.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_similar_successes_in_one_project_become_a_cluster_two_do_not() {
        let item = |p: i64, t: &str| (p, t.to_owned(), "done".to_owned());
        let items = vec![
            item(1, "bump the serde dependency and fix compile errors"),
            item(1, "bump the tokio dependency and fix compile errors"),
            item(1, "bump the regex dependency and fix compile errors"),
            item(2, "bump the serde dependency and fix compile errors"),
            item(1, "write release notes for the website"),
        ];
        let found = clusters(&items);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].items.len(), 3);
        assert!(found[0].words.contains(&"bump".to_owned()) && found[0].words.contains(&"dependency".to_owned()));
    }

    #[test]
    fn a_skill_is_written_once_and_lands_in_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let record = Record::open(&dir.path().join("r.db")).unwrap();
        for lib in ["serde", "tokio", "regex"] {
            let summary = format!("bump the {lib} dependency and fix compile errors → bumped and fixed the build");
            let e = crate::agent_memory::Event { kind: "handoff", summary: &summary, outcome: Some("success"), files: vec![], commands: vec![], next_steps: None, project_path: None };
            record.log_agent_event("t", &e, 1000).unwrap();
        }
        let config = Config::default();
        let made = run(&record, &config, 2000);
        assert_eq!(made.len(), 1, "{made:?}");
        let skill = record.skill(&made[0]).unwrap().expect("stored");
        assert!(skill.bundle.files["SKILL.md"].contains("Past solutions"));
        assert!(run(&record, &config, 3000).is_empty(), "no duplicate");
    }
}
