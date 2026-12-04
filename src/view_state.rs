use crate::{Record, source::SourceResult};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ViewState {
    focused: bool,
    neurons: bool,
    entry_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    filter: Option<SearchFilter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    appearance: Option<Appearance>,
}

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Appearance {
    form: String,
    labels: String,
    layout: String,
    brightness: f64,
    quality: u8,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            form: "anatomy".into(),
            labels: "hover".into(),
            layout: "spheres".into(),
            brightness: 1.0,
            quality: 3,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppearancePatch {
    form: Option<String>,
    labels: Option<String>,
    layout: Option<String>,
    brightness: Option<f64>,
    quality: Option<u8>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SearchFilter {
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    query: Option<String>,
    entry_ids: Vec<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ViewPatch {
    focused: Option<bool>,
    neurons: Option<bool>,
    entry_id: Option<i64>,
    filter: Option<SearchFilter>,
    appearance: Option<AppearancePatch>,
}

fn read_view(db: &rusqlite::Connection) -> SourceResult<ViewState> {
    let saved: Option<String> = db
        .query_row(
            "SELECT value FROM settings WHERE key = 'canvas.view'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(saved
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default())
}

impl Record {
    pub fn read_view(&self) -> SourceResult<Value> {
        let saved: Option<String> = self.read(|db| {
            db.query_row(
                "SELECT value FROM settings WHERE key = 'canvas.view'",
                [],
                |row| row.get(0),
            )
            .optional()
        })?;
        let view: ViewState = saved
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default();
        Ok(json!(view))
    }

    pub fn set_view(&self, patch: Value) -> SourceResult<Value> {
        let replace_filter = patch.get("filter").is_some();
        let patch: ViewPatch = serde_json::from_value(patch)?;
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut view = read_view(&tx)?;
        if let Some(focused) = patch.focused {
            view.focused = focused;
        }
        if let Some(neurons) = patch.neurons {
            view.neurons = neurons;
        }
        if let Some(id) = patch.entry_id {
            if id != 0 {
                tx.query_row(
                    "SELECT id FROM entries WHERE id = ?1 AND tombstoned = 0",
                    [id],
                    |_| Ok(()),
                )?;
            }
            view.entry_id = id;
        }
        if replace_filter {
            if let Some(filter) = &patch.filter {
                if filter.kind != "search"
                    || filter.entry_ids.len() > 5000
                    || filter.entry_ids.iter().any(|id| *id <= 0)
                    || filter
                        .query
                        .as_ref()
                        .is_some_and(|query| query.chars().count() > 4000)
                {
                    return Err(
                        "Expected a search filter with at most 5,000 positive entry IDs".into(),
                    );
                }
            }
            view.filter = patch.filter;
        }
        if let Some(change) = patch.appearance {
            let appearance = view.appearance.get_or_insert_with(Appearance::default);
            if let Some(form) = change.form {
                if !matches!(form.as_str(), "anatomy" | "layout") {
                    return Err("Expected anatomy or layout form".into());
                }
                appearance.form = form;
            }
            if let Some(layout) = change.layout {
                if !matches!(layout.as_str(), "spheres" | "tree") {
                    return Err("Expected spheres or tree layout".into());
                }
                appearance.layout = layout;
            }
            if let Some(labels) = change.labels {
                if !matches!(labels.as_str(), "off" | "hover" | "always") {
                    return Err("Expected off, hover or always labels".into());
                }
                appearance.labels = labels;
            }
            if let Some(brightness) = change.brightness {
                if !(0.25..=1.75).contains(&brightness) {
                    return Err("Brightness must be from 0.25 to 1.75".into());
                }
                appearance.brightness = brightness;
            }
            if let Some(quality) = change.quality {
                if !(1..=3).contains(&quality) {
                    return Err("Quality must be from 1 to 3".into());
                }
                appearance.quality = quality;
            }
        }
        let value = store_view(&tx, view)?;
        tx.commit()?;
        Ok(value)
    }

    pub fn space_action(&self, request: Value) -> SourceResult<Value> {
        let action = request["action"]
            .as_str()
            .ok_or("Expected a space action")?;
        if action == "list" {
            return self
                .read(|reader| {
                    let mut query = reader.prepare_cached(
                        "SELECT id, name, coalesce(id = CAST((
                        SELECT value FROM settings WHERE key = 'canvas.active_space'
                     ) AS INTEGER), 0) FROM spaces ORDER BY name COLLATE NOCASE, id",
                    )?;
                    let spaces = query
                        .query_map([], |row| {
                            Ok(json!({
                                "id": row.get::<_, i64>(0)?, "name": row.get::<_, String>(1)?,
                                "active": row.get::<_, bool>(2)?
                            }))
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    Ok(json!({"spaces": spaces}))
                })
                .map_err(Into::into);
        }
        let mut writer = self.writer.lock().unwrap();
        let tx = writer.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let name = request["name"].as_str().map(str::trim).filter(|name| {
            !name.is_empty() && name.chars().count() <= 100 && !name.chars().any(char::is_control)
        });
        let result =
            match action {
                "save" => {
                    let name = name.ok_or("Expected a space name of 1 to 100 characters")?;
                    let view = serde_json::to_string(&read_view(&tx)?)?;
                    let existing: Option<i64> = tx.query_row(
                    "SELECT id FROM spaces WHERE name = ?1 COLLATE NOCASE ORDER BY id LIMIT 1",
                    [name], |row| row.get(0),
                ).optional()?;
                    let id = if let Some(id) = existing {
                        tx.execute(
                            "UPDATE spaces SET name = ?2, view = ?3 WHERE id = ?1",
                            params![id, name, view],
                        )?;
                        id
                    } else {
                        tx.query_row(
                            "INSERT INTO spaces(name, view) VALUES (?1, ?2) RETURNING id",
                            params![name, view],
                            |row| row.get(0),
                        )?
                    };
                    set_active_space(&tx, id)?;
                    json!({"id": id, "name": name})
                }
                "open" => {
                    let id = request["id"].as_i64().filter(|id| *id > 0);
                    if id.is_some() == name.is_some() {
                        return Err("Expected a space ID or name".into());
                    }
                    let (id, name, stored): (i64, String, String) = tx
                        .query_row(
                            "SELECT id, name, view FROM spaces
                     WHERE id = ?1 OR name = ?2 COLLATE NOCASE ORDER BY id LIMIT 1",
                            params![id, name],
                            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                        )
                        .optional()?
                        .ok_or("Space unavailable")?;
                    let mut view: ViewState = serde_json::from_str(&stored)?;
                    let selection_exists = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM entries WHERE id = ?1 AND tombstoned = 0)",
                        [view.entry_id],
                        |row| row.get::<_, bool>(0),
                    )?;
                    if !selection_exists {
                        view.entry_id = 0;
                    }
                    let view = store_view(&tx, view)?;
                    set_active_space(&tx, id)?;
                    json!({"id": id, "name": name, "view": view})
                }
                _ => return Err("Expected list, save or open".into()),
            };
        tx.commit()?;
        Ok(result)
    }
}

fn store_view(tx: &rusqlite::Transaction<'_>, view: ViewState) -> SourceResult<Value> {
    let value = serde_json::to_value(view)?;
    tx.execute(
        "INSERT INTO settings(key, value) VALUES ('canvas.view', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value WHERE value <> excluded.value",
        [value.to_string()],
    )?;
    Ok(value)
}

fn set_active_space(tx: &rusqlite::Transaction<'_>, id: i64) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO settings(key, value) VALUES ('canvas.active_space', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [id.to_string()],
    )?;
    Ok(())
}
