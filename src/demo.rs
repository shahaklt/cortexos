use crate::Record;
use rusqlite::{Result, TransactionBehavior, params};
use sha2::{Digest, Sha256};

const TOPICS: [(&str, &str, &str); 8] = [
    (
        "Thesis",
        "Interview coding",
        "Check whether the field notes support the revised chapter outline.",
    ),
    (
        "Harbour sensor",
        "Salt spray trial",
        "Compare the enclosure seals after the dock test.",
    ),
    (
        "Tide logger",
        "Clock drift",
        "Compare the local timestamps with the harbour gauge.",
    ),
    (
        "Violin",
        "String crossings",
        "Repeat the transition slowly before raising the tempo.",
    ),
    (
        "Sourdough",
        "Starter feeding",
        "Check rise time before changing the flour ratio.",
    ),
    (
        "Running",
        "Easy miles",
        "Compare perceived effort on the flat route.",
    ),
    (
        "Reading group",
        "Chapter discussion",
        "Collect examples of how the narrator changes the chronology.",
    ),
    (
        "Fantasy league",
        "Roster review",
        "Compare the fixture list before making transfers.",
    ),
];

impl Record {
    pub fn seed_demo(&self, start: i64) -> Result<bool> {
        if !(0..=253_402_041_599).contains(&start) {
            return Err(rusqlite::Error::InvalidParameterName(
                "Invalid demo start time".into(),
            ));
        }
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key = 'record.demo')",
            [],
            |row| row.get(0),
        )?;
        if existing {
            return Ok(false);
        }
        let occupied: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM entries UNION ALL SELECT 1 FROM folders
                           UNION ALL SELECT 1 FROM moments UNION ALL SELECT 1 FROM projects
                           UNION ALL SELECT 1 FROM tags)",
            [],
            |row| row.get(0),
        )?;
        if occupied {
            return Err(rusqlite::Error::InvalidParameterName(
                "Demo requires an empty record".into(),
            ));
        }
        let schema: i64 = tx.query_row(
            "INSERT INTO schemas(definition) VALUES ('{}') RETURNING id",
            [],
            |row| row.get(0),
        )?;
        let run: i64 = tx.query_row(
            "INSERT INTO runs(schema_id,model) VALUES (?1,'demo-fixture') RETURNING id",
            [schema],
            |row| row.get(0),
        )?;
        for (index, (folder, subject, detail)) in TOPICS.iter().enumerate() {
            let project: i64 = tx.query_row(
                "INSERT INTO projects(name,status,description) VALUES(?1,'active',?2) RETURNING id",
                params![folder, detail],
                |row| row.get(0),
            )?;
            let group: i64 = tx.query_row(
                "INSERT INTO folders(name) VALUES(?1) RETURNING id",
                [folder],
                |row| row.get(0),
            )?;
            let tag: i64 = tx.query_row(
                "INSERT INTO tags(name) VALUES(?1) RETURNING id",
                [subject],
                |row| row.get(0),
            )?;
            let mut previous = None;
            for item in 0..150 {
                let authored = item % 5 < 3;
                let (kind, content) = match item % 5 {
                    0 => (
                        "note",
                        format!("# {subject}\n\n{detail}\n\nNotebook pass {}.", item / 5 + 1),
                    ),
                    1 => (
                        "chat",
                        format!(
                            "Planning chat {}: {subject}\n\nNext step: {detail}",
                            item / 5 + 1
                        ),
                    ),
                    2 => (
                        "voice-memo",
                        format!("Voice memo {} about {subject}. {detail}", item / 5 + 1),
                    ),
                    3 => (
                        "visit",
                        format!(
                            "https://example.invalid/reference/{index}/{}\n{subject}",
                            item / 5 + 1
                        ),
                    ),
                    _ => (
                        "command",
                        format!("inspect --project {index} --trial {}", item / 5 + 1),
                    ),
                };
                let at = start.saturating_add(
                    86_400 * (item / 50) + 28_800 + (item % 50) * 620 + index as i64 * 45,
                );
                let reference = format!("{index}:{item}");
                let hash = Sha256::digest(content.as_bytes());
                let id: i64 = tx.query_row(
                    "INSERT INTO entries(source,source_ref,kind,tier,project_id,occurred_at,content,content_hash)
                     VALUES('demo',?1,?2,?3,?4,?5,?6,?7) RETURNING id",
                    params![reference, kind, if authored {1} else {2}, project, at, content.as_bytes(), hash.as_slice()],
                    |row| row.get(0),
                )?;
                if authored {
                    if item < 140 {
                        tx.execute(
                            "INSERT INTO entry_folders VALUES(?1,?2)",
                            params![id, group],
                        )?;
                    }
                    tx.execute("INSERT INTO entry_tags VALUES(?1,?2)", params![id, tag])?;
                    if let Some(from) = previous {
                        tx.execute("INSERT INTO links(from_entry,to_entry,kind,score,source) VALUES(?1,?2,'user',1,'demo')", params![from,id])?;
                    }
                    if item == 140 {
                        tx.execute(
                            "INSERT INTO derived(entry_id,kind,value,model,schema_id,run_id,confidence)
                             VALUES(?1,'tag',?2,'demo-fixture',?3,?4,0.8)",
                            params![id, subject, schema, run],
                        )?;
                    }
                    previous = Some(id);
                } else if kind == "command" {
                    tx.execute(
                        "INSERT INTO shell_commands(entry_id,exit_code) VALUES(?1,?2)",
                        params![id, if item % 4 == 0 { 1 } else { 0 }],
                    )?;
                }
            }
        }
        let aligned = start - start.rem_euclid(300);
        for day in 0..3 {
            for slot in 0..96 {
                let at = aligned.saturating_add(day * 86_400 + 30_000 + slot * 300);
                let (app, title) = if slot % 5 == 0 {
                    ("Browser", "Reference reading")
                } else {
                    ("Notes", "Working notebook")
                };
                tx.execute(
                    "INSERT INTO moments(start,end,dominant_app,dominant_title,titles_json,
                                         screenshot_ids,keystrokes,idle_seconds)
                     VALUES(?1,?2,?3,?4,json_array(?4),'[]',0,?5)",
                    params![
                        at,
                        at.saturating_add(300),
                        app,
                        title,
                        if slot % 7 == 0 { 90 } else { 0 }
                    ],
                )?;
            }
        }
        tx.execute(
            "INSERT INTO settings(key,value) VALUES('record.demo','1')",
            [],
        )?;
        tx.commit()?;
        Ok(true)
    }
}
