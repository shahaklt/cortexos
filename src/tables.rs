use crate::{Record, source::SourceResult};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Property {
    Time,
    Folder,
    Project,
    Hub,
    Source,
    Speaker,
    Tag,
    Type,
    Tier,
}

impl Property {
    // Each property emits a stable grouping key independently of its display label.
    fn group_sql(self) -> &'static str {
        match self {
            Self::Time => "SELECT id, coalesce(date(occurred_at, 'unixepoch'), 'unknown') AS key,
                coalesce(date(occurred_at, 'unixepoch'), 'Unknown date') AS label FROM visible",
            Self::Folder => "SELECT e.id, CAST(f.id AS TEXT) AS key, f.name AS label
                FROM visible e JOIN entry_folders ef ON ef.entry_id = e.id JOIN folders f ON f.id = ef.folder_id",
            Self::Project => "SELECT e.id, CAST(p.id AS TEXT) AS key, p.name AS label
                FROM visible e JOIN projects p ON p.id = e.project_id",
            Self::Hub => "SELECT id, CAST(degree AS TEXT) AS key,
                CAST(degree AS TEXT) AS label FROM (
                    SELECT e.id, count(DISTINCT peer.id) AS degree
                    FROM visible e LEFT JOIN links l
                      ON (l.from_entry = e.id OR l.to_entry = e.id) AND l.from_entry <> l.to_entry
                    LEFT JOIN visible peer ON peer.id =
                        CASE WHEN l.from_entry = e.id THEN l.to_entry ELSE l.from_entry END
                    GROUP BY e.id
                )",
            Self::Source => "SELECT id, source AS key, source AS label FROM visible",
            Self::Speaker => "SELECT DISTINCT e.id, d.value AS key, d.value AS label
                FROM visible e JOIN derived d ON d.entry_id = e.id WHERE d.kind = 'speaker' AND d.accepted = 1",
            Self::Tag => "SELECT e.id, CAST(t.id AS TEXT) AS key, t.name AS label
                FROM visible e JOIN effective_entry_tags et ON et.entry_id = e.id JOIN tags t ON t.id = et.tag_id",
            Self::Type => "SELECT id, kind AS key, kind AS label FROM visible",
            Self::Tier => "SELECT id, CAST(tier AS TEXT) AS key,
                CASE tier WHEN 1 THEN 'Authored' ELSE 'Activity' END AS label FROM visible",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Chart {
    Grid,
    Heat,
    Dot,
    Bar,
    Stacked,
    List,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Filter {
    property: Property,
    key: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    x: Property,
    y: Property,
    chart: Chart,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filter: Option<Filter>,
}

#[derive(Serialize)]
struct Cell {
    x_key: String,
    x_label: String,
    y_key: String,
    y_label: String,
    count: i64,
}

/// The global period, end exclusive, in unix seconds. Not part of a saved definition: the desktop
/// sends whatever period is current, so a saved table always follows the period.
fn period(arguments: &Value) -> SourceResult<(i64, i64)> {
    match &arguments["period"] {
        Value::Null => Ok((i64::MIN, i64::MAX)),
        value => {
            let from = value["from"].as_i64().ok_or("Expected period.from in unix seconds")?;
            let to = value["to"].as_i64().ok_or("Expected period.to in unix seconds")?;
            if to <= from {
                return Err("The period is empty".into());
            }
            Ok((from, to))
        }
    }
}

const VISIBLE: &str = "visible AS (SELECT id, occurred_at, project_id, source, kind, tier FROM entries
    WHERE tombstoned = 0 AND occurred_at >= ?2 AND occurred_at < ?3)";

impl Record {
    pub fn table_action(&self, arguments: Value) -> SourceResult<Value> {
        match arguments["action"].as_str() {
            Some("values") => {
                let property: Property = serde_json::from_value(arguments["property"].clone())?;
                let sql = format!(
                    "WITH visible AS (SELECT id, occurred_at, project_id, source, kind, tier FROM entries WHERE tombstoned = 0),
                          groups AS ({})
                     SELECT DISTINCT key, label FROM groups
                     UNION ALL SELECT '', 'Unassigned'
                     ORDER BY label, key LIMIT 5001",
                    property.group_sql()
                );
                self.read(|db| {
                    let mut statement = db.prepare_cached(&sql)?;
                    let values = statement.query_map([], |row| {
                        Ok(json!({"key": row.get::<_, String>(0)?, "label": row.get::<_, String>(1)?}))
                    })?.collect::<rusqlite::Result<Vec<_>>>()?;
                    Ok(json!({"values": values}))
                }).map_err(Into::into)
            }
            Some("list") => self
                .read(|db| {
                    let mut statement =
                        db.prepare_cached("SELECT id, name FROM saved_tables ORDER BY name, id")?;
                    let saved = statement.query_map([], |row| {
                    Ok(json!({"id": row.get::<_, i64>(0)?, "name": row.get::<_, String>(1)?}))
                })?.collect::<rusqlite::Result<Vec<_>>>()?;
                    Ok(json!({"tables": saved}))
                })
                .map_err(Into::into),
            Some("open") => {
                let id = arguments["id"]
                    .as_i64()
                    .filter(|id| *id > 0)
                    .ok_or("Expected a saved table ID")?;
                let saved: Option<String> = self.read(|db| {
                    db.query_row(
                        "SELECT definition FROM saved_tables WHERE id = ?1",
                        [id],
                        |row| row.get(0),
                    )
                    .optional()
                })?;
                let definition: Definition =
                    serde_json::from_str(&saved.ok_or("Saved table unavailable")?)?;
                self.evaluate_table(&definition, period(&arguments)?)
            }
            Some("preview") | None => {
                let definition = serde_json::from_value(arguments["definition"].clone())?;
                self.evaluate_table(&definition, period(&arguments)?)
            }
            Some("entries") => {
                let definition: Definition = serde_json::from_value(arguments["definition"].clone())?;
                let x_key = arguments["x_key"].as_str().ok_or("Expected x_key")?;
                let y_key = arguments["y_key"].as_str().ok_or("Expected y_key")?;
                self.table_cell_entries(&definition, x_key, y_key, period(&arguments)?)
            }
            Some("save") => {
                let definition: Definition =
                    serde_json::from_value(arguments["definition"].clone())?;
                let name = arguments["name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|value| {
                        !value.is_empty()
                            && value.chars().count() <= 120
                            && !value.chars().any(char::is_control)
                    })
                    .ok_or("Expected a table name of 1 to 120 characters")?;
                let mut writer = self.writer.lock().unwrap();
                let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let id: i64 = tx.query_row(
                    "INSERT INTO saved_tables(name, definition) VALUES (?1, ?2)
                     ON CONFLICT(name) DO UPDATE SET definition = excluded.definition RETURNING id",
                    params![name, serde_json::to_string(&definition)?],
                    |row| row.get(0),
                )?;
                tx.commit()?;
                Ok(json!({"id": id, "name": name, "definition": definition}))
            }
            _ => Err("Expected preview, save, list, open or values".into()),
        }
    }

    /// Entry ids behind one cell, newest first, capped at 500, for the detail drawer.
    fn table_cell_entries(
        &self,
        definition: &Definition,
        x_key: &str,
        y_key: &str,
        (from, to): (i64, i64),
    ) -> SourceResult<Value> {
        let x = definition.x.group_sql();
        let y = definition.y.group_sql();
        let filter = definition.filter.as_ref();
        let (filter_groups, filter_clause) = match filter {
            Some(filter) => (
                format!(", f AS ({})", filter.property.group_sql()),
                "AND (EXISTS (SELECT 1 FROM f WHERE f.id = e.id AND f.key = ?1)
                 OR (?1 = '' AND NOT EXISTS (SELECT 1 FROM f WHERE f.id = e.id)))",
            ),
            None => (String::new(), "AND ?1 IS NULL"),
        };
        // An empty key is the "Unassigned" group, matching evaluate_table's coalesce.
        let sql = format!(
            "WITH {VISIBLE}, x AS ({x}), y AS ({y}) {filter_groups}
             SELECT DISTINCT e.id FROM visible e LEFT JOIN x USING(id) LEFT JOIN y USING(id)
             WHERE coalesce(x.key, '') = ?4 AND coalesce(y.key, '') = ?5 {filter_clause}
             ORDER BY e.occurred_at DESC, e.id DESC LIMIT 501"
        );
        let mut ids = self.read(|db| {
            let mut statement = db.prepare_cached(&sql)?;
            statement
                .query_map(params![filter.map(|f| &f.key), from, to, x_key, y_key], |row| row.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        let truncated = ids.len() > 500;
        ids.truncate(500);
        Ok(json!({"ids": ids, "truncated": truncated}))
    }

    fn evaluate_table(&self, definition: &Definition, (from, to): (i64, i64)) -> SourceResult<Value> {
        let x = definition.x.group_sql();
        let y = definition.y.group_sql();
        let filter = definition.filter.as_ref();
        let (filter_groups, where_clause) = match filter {
            Some(filter) => (
                format!(", f AS ({})", filter.property.group_sql()),
                "WHERE EXISTS (SELECT 1 FROM f WHERE f.id = e.id AND f.key = ?1)
                 OR (?1 = '' AND NOT EXISTS (SELECT 1 FROM f WHERE f.id = e.id))",
            ),
            None => (String::new(), "WHERE ?1 IS NULL"),
        };
        let sql = format!(
            "WITH {VISIBLE},
                  x AS ({x}), y AS ({y}) {filter_groups}
             SELECT coalesce(x.key, ''), coalesce(x.label, 'Unassigned'),
                    coalesce(y.key, ''), coalesce(y.label, 'Unassigned'), count(DISTINCT e.id)
             FROM visible e LEFT JOIN x USING(id) LEFT JOIN y USING(id)
             {where_clause}
             GROUP BY x.key, x.label, y.key, y.label
             ORDER BY x.label COLLATE NOCASE, x.key, y.label COLLATE NOCASE, y.key LIMIT 5001"
        );
        let mut cells = self.read(|db| {
            let mut statement = db.prepare_cached(&sql)?;
            statement
                .query_map(params![filter.map(|f| &f.key), from, to], |row| {
                    Ok(Cell {
                        x_key: row.get(0)?,
                        x_label: row.get(1)?,
                        y_key: row.get(2)?,
                        y_label: row.get(3)?,
                        count: row.get(4)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        let truncated = cells.len() > 5000;
        cells.truncate(5000);
        Ok(json!({"definition": definition, "cells": cells, "truncated": truncated}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use sha2::Digest;

    fn insert(connection: &Connection, source: &str, time: i64, body: &str) {
        connection
            .execute(
                "INSERT INTO entries(source, source_ref, kind, tier, occurred_at, content, content_hash)
                 VALUES (?1, ?2, 'note', 1, ?3, ?4, ?5)",
                params![source, body, time, body.as_bytes(), sha2::Sha256::digest(body).to_vec()],
            )
            .unwrap();
    }

    #[test]
    fn tables_follow_the_period_and_open_cells() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("record.db");
        let record = Record::open(&path).unwrap();
        let connection = Connection::open(&path).unwrap();
        insert(&connection, "notes", 1_000, "early");
        insert(&connection, "notes", 2_000, "inside one");
        insert(&connection, "shell", 2_100, "inside two");
        insert(&connection, "notes", 9_000, "late");
        let definition = json!({"x": "source", "y": "tier", "chart": "grid"});

        let all = record.table_action(json!({"action": "preview", "definition": definition})).unwrap();
        let total: i64 = all["cells"].as_array().unwrap().iter().map(|c| c["count"].as_i64().unwrap()).sum();
        assert_eq!(total, 4);

        let period = json!({"from": 1_500, "to": 3_000});
        let inside = record
            .table_action(json!({"action": "preview", "definition": definition, "period": period}))
            .unwrap();
        let notes = inside["cells"].as_array().unwrap().iter().find(|c| c["x_key"] == "notes").unwrap();
        assert_eq!(notes["count"], 1);

        let cell = record
            .table_action(json!({"action": "entries", "definition": definition, "period": period,
                                 "x_key": "notes", "y_key": "1"}))
            .unwrap();
        assert_eq!(cell["ids"].as_array().unwrap().len(), 1);

        assert!(record
            .table_action(json!({"action": "preview", "definition": definition, "period": {"from": 5, "to": 5}}))
            .is_err());
    }
}
