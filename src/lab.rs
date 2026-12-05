//! Lab: table and wave definitions authored over a saved space. Each space keeps its own named
//! tables (the table builder's definition) and waves (a tag selection with scale and smoothing),
//! so opening a space in Lab brings back the analyses made for it.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

const KINDS: [&str; 2] = ["table", "wave"];

fn validate(kind: &str, definition: &Value) -> SourceResult<()> {
    match kind {
        "table" => {
            for axis in ["x", "y", "chart"] {
                if !definition[axis].is_string() {
                    return Err(format!("A table needs {axis}").into());
                }
            }
        }
        "wave" => {
            let tags = definition["tags"].as_array().ok_or("A wave needs a tags list")?;
            if tags.is_empty() || tags.len() > 24 || !tags.iter().all(Value::is_i64) {
                return Err("A wave needs 1 to 24 tag ids".into());
            }
            if !definition["smoothing"].as_i64().is_some_and(|value| (0..=100).contains(&value)) {
                return Err("Wave smoothing is 0 to 100".into());
            }
        }
        _ => return Err("Lab items are tables or waves".into()),
    }
    Ok(())
}

impl Record {
    pub fn lab_action(&self, request: Value) -> SourceResult<Value> {
        let action = request["action"].as_str().ok_or("Expected a lab action")?;
        let space = request["space_id"].as_i64().filter(|id| *id > 0).ok_or("Expected a space_id")?;
        let exists: bool = self.read(|db| db.query_row("SELECT EXISTS(SELECT 1 FROM spaces WHERE id = ?1)", [space], |row| row.get(0)))?;
        if !exists {
            return Err("Space unavailable".into());
        }
        match action {
            "list" => Ok(self.read(|db| {
                let mut query = db.prepare(
                    "SELECT id, kind, name, definition, updated_at FROM lab_items WHERE space_id = ?1 ORDER BY kind, name COLLATE NOCASE",
                )?;
                let items = query
                    .query_map([space], |row| {
                        Ok(json!({
                            "id": row.get::<_, i64>(0)?, "kind": row.get::<_, String>(1)?, "name": row.get::<_, String>(2)?,
                            "definition": serde_json::from_str::<Value>(&row.get::<_, String>(3)?).unwrap_or(Value::Null),
                            "updated_at": row.get::<_, i64>(4)?,
                        }))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(json!({"space_id": space, "items": items}))
            })?),
            "save" => {
                let kind = request["kind"].as_str().filter(|kind| KINDS.contains(kind)).ok_or("Expected kind table or wave")?;
                let name = request["name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|name| !name.is_empty() && name.chars().count() <= 100 && !name.chars().any(char::is_control))
                    .ok_or("Expected a name of 1 to 100 characters")?;
                let definition = &request["definition"];
                validate(kind, definition)?;
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
                let writer = self.writer.lock().unwrap();
                let id: i64 = writer.query_row(
                    "INSERT INTO lab_items(space_id, kind, name, definition, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(space_id, kind, name) DO UPDATE SET definition = excluded.definition, updated_at = excluded.updated_at
                     RETURNING id",
                    params![space, kind, name, definition.to_string(), now],
                    |row| row.get(0),
                )?;
                Ok(json!({"id": id, "kind": kind, "name": name}))
            }
            "delete" => {
                let id = request["id"].as_i64().ok_or("Expected an id")?;
                let writer = self.writer.lock().unwrap();
                let removed = writer.execute("DELETE FROM lab_items WHERE id = ?1 AND space_id = ?2", params![id, space])?;
                Ok(json!({"removed": removed > 0}))
            }
            "open" => {
                let id = request["id"].as_i64().ok_or("Expected an id")?;
                let item = self.read(|db| {
                    db.query_row(
                        "SELECT kind, name, definition FROM lab_items WHERE id = ?1 AND space_id = ?2",
                        params![id, space],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
                    )
                    .optional()
                })?;
                let (kind, name, definition) = item.ok_or("Lab item unavailable")?;
                Ok(json!({"id": id, "kind": kind, "name": name, "definition": serde_json::from_str::<Value>(&definition)?}))
            }
            _ => Err("Expected list, save, open or delete".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lab_items_belong_to_a_space_and_validate() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let space = record.space_action(json!({"action": "save", "name": "Thesis"})).unwrap()["id"].as_i64().unwrap();
        let table = json!({"x": "time", "y": "folder", "chart": "heat"});
        let saved = record
            .lab_action(json!({"action": "save", "space_id": space, "kind": "table", "name": "Writing heat", "definition": table}))
            .unwrap();
        // Saving again under the same name updates rather than duplicates.
        record
            .lab_action(json!({"action": "save", "space_id": space, "kind": "table", "name": "Writing heat",
                               "definition": {"x": "time", "y": "tag", "chart": "grid"}}))
            .unwrap();
        record
            .lab_action(json!({"action": "save", "space_id": space, "kind": "wave", "name": "Rhythm",
                               "definition": {"tags": [1, 2], "log": false, "smoothing": 30}}))
            .unwrap();
        assert!(record
            .lab_action(json!({"action": "save", "space_id": space, "kind": "wave", "name": "Bad", "definition": {"tags": [], "smoothing": 5}}))
            .is_err());
        assert!(record.lab_action(json!({"action": "list", "space_id": 999})).is_err());
        let list = record.lab_action(json!({"action": "list", "space_id": space})).unwrap();
        let items = list["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let opened = record.lab_action(json!({"action": "open", "space_id": space, "id": saved["id"]})).unwrap();
        assert_eq!(opened["definition"]["y"], "tag");
        assert_eq!(record.lab_action(json!({"action": "delete", "space_id": space, "id": saved["id"]})).unwrap()["removed"], true);
    }
}
