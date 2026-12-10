//! Playbooks: ready-made stage lists for common jobs, the working principles every stage is
//! reminded of, and the built-in stage skills. Your own `SKILL.md` with the same name replaces a
//! built-in one.

use super::pilot::Stage;

/// Short rules prepended to every stage. They exist to make agents write less, check more, and
/// say what they actually know.
pub const PRINCIPLES: &str = "Working principles:\n\
- Do the smallest change that meets the goal; deleting beats adding. Name the data shape before the code.\n\
- If a question can be settled by running something, run it instead of guessing or asking.\n\
- After two failed fixes that share an assumption, test the assumption itself.\n\
- Prove it works on the real thing before saying done; say what you ran.\n\
- Before trusting a measured number, check what limits it.\n\
- Label claims as measured, inferred or guessed. Be candid, do not agree by default.\n\
- Pause only for irreversible actions (force-push, deploys, deleting data, messaging people).";

pub const NAMES: [&str; 7] = ["feature", "bugfix", "refactor", "review", "swarm", "arena", "research"];

pub fn builtin(skill: &str) -> Option<&'static str> {
    Some(match skill {
        "task" | "execute" => "Do the job described below in this checkout. Make the change, run what proves it works, and finish with a short summary of what changed and what you ran.",
        "plan" => "Do not edit files. Read the code the job touches and write a short plan: the data shape, the smallest set of changes, the risks, and how you will prove it works.",
        "test" => "Write or run tests for the change made so far. Add a failing test first if behaviour was wrong. Report exactly what passed and failed; fix real failures.",
        "review" => "Review the changes on this branch like someone trying to break them: wrong assumptions, missed callers, error paths, leftover debug code. Fix what is clearly wrong, and list the rest. Only keep findings you confirmed by running or reading the code.",
        "blast-radius" => "Find what else this change could break: callers, config, docs, other languages or platforms. Check by searching and running, not by guessing. Report each with the file and why.",
        "reproduce" => "Reproduce the bug first with a command or failing test and record it. Do not fix anything in this step.",
        "judge" => "Several attempts at the same job were merged into this tree one after another. Compare them: keep the strongest parts, remove duplication and anything an attempt added that the job did not need, and make sure it all works together. Report what you kept and dropped.",
        "aggregate" => "Parallel workers each did one slice of the job; their work is merged here. Check the pieces fit, fix the seams, run the checks, and summarise as one report.",
        "research" => "Do not edit files. Investigate the question below by reading code and running commands. Report findings with file paths and how sure you are.",
        "cleanup" => "Strip comments that only narrate the code, debug prints and leftovers from this change. Keep comments that explain why.",
        _ => return None,
    })
}

fn st(skill: &str, prompt: &str, group: u32) -> Stage {
    Stage { skill: skill.into(), prompt: prompt.into(), group, model: None, status: "pending".into(), result: String::new() }
}

/// Stages for a playbook. `workers` sets the width of `swarm` and `arena`.
pub fn stages(name: &str, workers: usize) -> Option<Vec<Stage>> {
    let n = workers.clamp(2, 6);
    Some(match name {
        "feature" => vec![st("plan", "", 0), st("execute", "", 1), st("test", "", 2), st("review", "", 3)],
        "bugfix" => vec![st("reproduce", "", 0), st("execute", "Fix the cause, not the symptom.", 1), st("test", "", 2)],
        "refactor" => vec![st("blast-radius", "", 0), st("execute", "Behaviour must not change.", 1), st("test", "", 2), st("cleanup", "", 3)],
        "review" => vec![st("review", "", 0)],
        "research" => vec![st("research", "", 0)],
        // N workers each take a slice at once; one stage stitches the results together.
        "swarm" => (0..n).map(|i| st("execute", &format!("You are worker {} of {n}. Take a distinct slice of the job (slice {} of {n}) and stay inside it.", i + 1, i + 1), 0)).chain([st("aggregate", "", 1), st("test", "", 2)]).collect(),
        // N independent attempts at the whole job; a judge keeps the best parts.
        "arena" => (0..n).map(|i| st("execute", &format!("You are attempt {} of {n}, working alone on the whole job. Aim for a different approach from the obvious one.", i + 1), 0)).chain([st("judge", "", 1), st("test", "", 2)]).collect(),
        _ => return None,
    })
}

/// The playbook whose wording fits a job best.
pub fn pick(title: &str) -> &'static str {
    let t = title.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&["bug", "fix", "crash", "broken", "error", "regression", "fails"]) { "bugfix" }
    else if has(&["refactor", "rename", "clean up", "cleanup", "simplify", "restructure", "move "]) { "refactor" }
    else if has(&["review", "audit"]) { "review" }
    else if has(&["investigate", "research", "why does", "how does", "explore", "find out"]) { "research" }
    else { "feature" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_playbook_stage_has_a_built_in_skill_and_groups_ascend() {
        for name in NAMES {
            let s = stages(name, 3).unwrap_or_else(|| panic!("{name}"));
            assert!(s.iter().all(|x| builtin(&x.skill).is_some()), "{name}");
            assert!(s.windows(2).all(|w| w[0].group <= w[1].group), "{name}");
        }
        assert_eq!(stages("swarm", 4).unwrap().iter().filter(|s| s.group == 0).count(), 4);
        assert_eq!(stages("arena", 99).unwrap().iter().filter(|s| s.group == 0).count(), 6, "width is capped");
    }

    #[test]
    fn jobs_pick_the_playbook_that_fits() {
        assert_eq!(pick("fix the login bug"), "bugfix");
        assert_eq!(pick("refactor the parser"), "refactor");
        assert_eq!(pick("add a dark mode"), "feature");
        assert_eq!(pick("investigate slow startup"), "research");
    }
}
