//! Global data: what's happening in the world, from free public feeds, for agents to pull beside
//! the user's own record. The sources are the keyless, openly licensed ones from God's Eye View's
//! data-source list (github.com/bilawalsidhu/gods-eye-view, DATA_SOURCES.md) that are useful to a
//! person rather than a map:
//! - earthquakes: USGS, magnitude 4.5+ in the past day (public domain);
//! - storms: NOAA National Hurricane Center active storms (public domain);
//! - launches: The Space Devs Launch Library 2, the next ten launches (free tier);
//! - weather: Open-Meteo, now and three days (CC BY 4.0), for the user's location;
//! - air: Open-Meteo air quality (CAMS), now, for the user's location.
//!
//! Every source is off until the user turns it on. Weather and air also need a location the user
//! sets, rounded to 0.1° (about 10 km) before it is stored or sent. Requests carry no personal
//! data beyond that and a generic user agent. Results go to `global_items`, never into the user's
//! record, and are deleted after 14 days.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::{Result, params};
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

const KEEP: i64 = 14 * 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Earthquakes,
    Storms,
    Launches,
    Weather,
    Air,
}

pub const ALL: [Source; 5] = [Source::Earthquakes, Source::Storms, Source::Launches, Source::Weather, Source::Air];

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::Earthquakes => "earthquakes",
            Self::Storms => "storms",
            Self::Launches => "launches",
            Self::Weather => "weather",
            Self::Air => "air",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        ALL.into_iter().find(|source| source.name() == name)
    }

    /// Seconds between fetches.
    fn every(self) -> i64 {
        match self {
            Self::Earthquakes => 1800,
            Self::Storms | Self::Weather | Self::Air => 3600,
            // The free Launch Library tier allows 15 requests an hour.
            Self::Launches => 6 * 3600,
        }
    }

    fn needs_location(self) -> bool {
        matches!(self, Self::Weather | Self::Air)
    }

    /// The request URL. `base` replaces the scheme and host, for tests against a local server.
    fn url(self, base: Option<&str>, location: Option<(f64, f64)>) -> Option<String> {
        let (host, path) = match self {
            Self::Earthquakes => ("https://earthquake.usgs.gov", "/earthquakes/feed/v1.0/summary/4.5_day.geojson".to_owned()),
            Self::Storms => ("https://www.nhc.noaa.gov", "/CurrentStorms.json".to_owned()),
            Self::Launches => ("https://ll.thespacedevs.com", "/2.3.0/launches/upcoming/?limit=10&mode=list".to_owned()),
            Self::Weather => {
                let (lat, lon) = location?;
                (
                    "https://api.open-meteo.com",
                    format!(
                        "/v1/forecast?latitude={lat:.1}&longitude={lon:.1}&current=temperature_2m,precipitation,weather_code,wind_speed_10m&daily=temperature_2m_max,temperature_2m_min,precipitation_sum,weather_code&forecast_days=3&timezone=GMT"
                    ),
                )
            }
            Self::Air => {
                let (lat, lon) = location?;
                ("https://air-quality-api.open-meteo.com", format!("/v1/air-quality?latitude={lat:.1}&longitude={lon:.1}&current=us_aqi,pm2_5,pm10&timezone=GMT"))
            }
        };
        Some(format!("{}{path}", base.unwrap_or(host)))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub source: String,
    /// Stable per source: a new fetch updates the item instead of adding another.
    pub reference: String,
    pub at: i64,
    pub title: String,
    pub detail: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub value: Option<f64>,
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `2026-12-10T14:30:00Z`, `2026-12-10T14:30` (UTC) or `2026-12-10` to seconds.
pub fn parse_time(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let days = days_from_civil(number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = if text.len() >= 16 { (number(11..13)?, number(14..16)?, number(17..19).unwrap_or(0)) } else { (0, 0, 0) };
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// WMO weather codes, as Open-Meteo uses them.
fn weather(code: i64) -> &'static str {
    match code {
        0 => "clear",
        1..=3 => "partly cloudy",
        45 | 48 => "fog",
        51..=57 => "drizzle",
        61..=67 => "rain",
        71..=77 => "snow",
        80..=82 => "showers",
        85 | 86 => "snow showers",
        95..=99 => "thunderstorm",
        _ => "unknown",
    }
}

fn item(source: Source, reference: String, at: i64, title: String, detail: String) -> Item {
    Item { source: source.name().into(), reference, at, title, detail, lat: None, lon: None, value: None }
}

pub fn parse(source: Source, body: &Value) -> Vec<Item> {
    match source {
        Source::Earthquakes => body["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|feature| {
                let properties = &feature["properties"];
                let magnitude = properties["mag"].as_f64()?;
                let place = properties["place"].as_str().unwrap_or("unknown place");
                let coordinates = feature["geometry"]["coordinates"].as_array();
                let depth = coordinates.and_then(|c| c.get(2)).and_then(Value::as_f64);
                Some(Item {
                    lat: coordinates.and_then(|c| c.get(1)).and_then(Value::as_f64),
                    lon: coordinates.and_then(|c| c.first()).and_then(Value::as_f64),
                    value: Some(magnitude),
                    ..item(
                        source,
                        feature["id"].as_str()?.to_owned(),
                        properties["time"].as_i64()? / 1000,
                        format!("M{magnitude:.1} earthquake, {place}"),
                        depth.map(|d| format!("{d:.0} km deep")).unwrap_or_default(),
                    )
                })
            })
            .collect(),
        Source::Storms => body["activeStorms"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|storm| {
                let name = storm["name"].as_str()?;
                let kind = match storm["classification"].as_str().unwrap_or_default() {
                    "HU" => "Hurricane",
                    "TS" => "Tropical storm",
                    "TD" => "Tropical depression",
                    "STS" => "Subtropical storm",
                    "PTC" => "Potential tropical cyclone",
                    _ => "Storm",
                };
                let number = |key: &str| storm[key].as_f64().or_else(|| storm[key].as_str().and_then(|s| s.parse().ok()));
                Some(Item {
                    lat: number("latitudeNumeric"),
                    lon: number("longitudeNumeric"),
                    value: number("intensity"),
                    ..item(
                        source,
                        storm["id"].as_str()?.to_owned(),
                        storm["lastUpdate"].as_str().and_then(parse_time).unwrap_or(0),
                        format!("{kind} {name}"),
                        format!(
                            "winds {} kt, {} mb, moving {} at {} mph",
                            number("intensity").map_or("?".into(), |v| v.to_string()),
                            number("pressure").map_or("?".into(), |v| v.to_string()),
                            storm["movementDir"].as_i64().map_or("?".into(), |v| format!("{v}°")),
                            number("movementSpeed").map_or("?".into(), |v| v.to_string())
                        ),
                    )
                })
            })
            .collect(),
        Source::Launches => body["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|launch| {
                let status = launch["status"]["name"].as_str().or(launch["status"]["abbrev"].as_str()).unwrap_or_default();
                let place = launch["pad"]["location"]["name"].as_str().or(launch["location"].as_str()).unwrap_or_default();
                let id = launch["id"].as_str().map(str::to_owned).or_else(|| launch["id"].as_i64().map(|id| id.to_string()))?;
                Some(item(source, id, parse_time(launch["net"].as_str()?)?, format!("Launch: {}", launch["name"].as_str()?), [status, place].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(", ")))
            })
            .collect(),
        Source::Weather => {
            let mut items = Vec::new();
            let current = &body["current"];
            if let (Some(at), Some(temperature)) = (current["time"].as_str().and_then(parse_time), current["temperature_2m"].as_f64()) {
                items.push(Item {
                    value: Some(temperature),
                    ..item(
                        source,
                        "now".into(),
                        at,
                        format!("Weather now: {temperature:.0}°C, {}", weather(current["weather_code"].as_i64().unwrap_or(-1))),
                        format!("{} mm rain, wind {} km/h", current["precipitation"].as_f64().unwrap_or(0.0), current["wind_speed_10m"].as_f64().unwrap_or(0.0)),
                    )
                });
            }
            let daily = &body["daily"];
            for (i, day) in daily["time"].as_array().into_iter().flatten().enumerate() {
                let Some(day) = day.as_str() else { continue };
                let value = |key: &str| daily[key].get(i).and_then(Value::as_f64);
                items.push(Item {
                    value: value("temperature_2m_max"),
                    ..item(
                        source,
                        format!("day:{day}"),
                        parse_time(day).unwrap_or(0),
                        format!(
                            "Weather {day}: {} to {}°C, {}",
                            value("temperature_2m_min").map_or("?".into(), |v| format!("{v:.0}")),
                            value("temperature_2m_max").map_or("?".into(), |v| format!("{v:.0}")),
                            weather(daily["weather_code"].get(i).and_then(Value::as_i64).unwrap_or(-1))
                        ),
                        format!("{} mm rain", value("precipitation_sum").unwrap_or(0.0)),
                    )
                });
            }
            items
        }
        Source::Air => {
            let current = &body["current"];
            match (current["time"].as_str().and_then(parse_time), current["us_aqi"].as_f64()) {
                (Some(at), Some(aqi)) => vec![Item {
                    value: Some(aqi),
                    ..item(
                        source,
                        "now".into(),
                        at,
                        format!("Air quality now: US AQI {aqi:.0}"),
                        format!("PM2.5 {} µg/m³, PM10 {} µg/m³", current["pm2_5"].as_f64().unwrap_or(0.0), current["pm10"].as_f64().unwrap_or(0.0)),
                    )
                }],
                _ => Vec::new(),
            }
        }
    }
}

fn fetch(url: &str) -> SourceResult<Value> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).user_agent("cortexos").redirects(2).build();
    let response = agent.get(url).call().map_err(|err| format!("{url}: {err}"))?;
    let mut body = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(response.into_reader(), 8 << 20), &mut body)?;
    Ok(serde_json::from_str(&body)?)
}

impl Record {
    pub fn global_enabled(&self, source: Source) -> bool {
        self.setting(&format!("global.{}", source.name())).ok().flatten().as_deref() == Some("on")
    }

    pub fn set_global(&self, source: Source, on: bool) -> SourceResult<()> {
        self.set_setting(&format!("global.{}", source.name()), if on { "on" } else { "off" })?;
        if !on {
            self.writer.lock().unwrap().execute("DELETE FROM global_items WHERE source = ?1", [source.name()])?;
        }
        Ok(())
    }

    /// The location weather and air use, rounded to 0.1° (about 10 km).
    pub fn global_location(&self) -> Option<(f64, f64)> {
        let text = self.setting("global.location").ok().flatten()?;
        let (lat, lon) = text.split_once(',')?;
        Some((lat.trim().parse().ok()?, lon.trim().parse().ok()?))
    }

    pub fn set_global_location(&self, location: Option<(f64, f64)>) -> SourceResult<()> {
        match location {
            Some((lat, lon)) if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) => {
                self.set_setting("global.location", &format!("{:.1},{:.1}", lat, lon))?;
            }
            Some(_) => return Err("Latitude must be -90 to 90 and longitude -180 to 180".into()),
            None => {
                self.set_setting("global.location", "")?;
                self.writer.lock().unwrap().execute("DELETE FROM global_items WHERE source IN ('weather', 'air')", [])?;
            }
        }
        Ok(())
    }

    /// Fetches every enabled source that is due (or all enabled ones with `force`). Returns, per
    /// source fetched, how many items it gave or the error.
    pub fn global_pass(&self, now: i64, base: Option<&str>, force: bool) -> Vec<(String, std::result::Result<usize, String>)> {
        let mut report = Vec::new();
        let location = self.global_location();
        for source in ALL {
            if !self.global_enabled(source) || (source.needs_location() && location.is_none()) {
                continue;
            }
            let key = format!("global.fetched.{}", source.name());
            let last: i64 = self.setting(&key).ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0);
            if !force && now - last < source.every() {
                continue;
            }
            let _ = self.set_setting(&key, &now.to_string());
            let result = source
                .url(base, location)
                .ok_or_else(|| "no location".to_owned())
                .and_then(|url| fetch(&url).map_err(|err| err.to_string()))
                .and_then(|body| self.store_global(source, &parse(source, &body), now).map_err(|err| err.to_string()));
            report.push((source.name().to_owned(), result));
        }
        let _ = self.writer.lock().unwrap().execute("DELETE FROM global_items WHERE fetched_at < ?1", [now - KEEP]);
        report
    }

    fn store_global(&self, source: Source, items: &[Item], now: i64) -> Result<usize> {
        let mut writer = self.writer.lock().unwrap();
        let transaction = writer.transaction()?;
        // A source's snapshot replaces the last one: a storm that dissipated is gone.
        if matches!(source, Source::Storms | Source::Weather | Source::Air | Source::Launches) {
            transaction.execute("DELETE FROM global_items WHERE source = ?1", [source.name()])?;
        }
        for item in items {
            transaction.execute(
                "INSERT INTO global_items (source, reference, at, title, detail, lat, lon, value, fetched_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(source, reference) DO UPDATE SET at = excluded.at, title = excluded.title, detail = excluded.detail,
                     lat = excluded.lat, lon = excluded.lon, value = excluded.value, fetched_at = excluded.fetched_at",
                params![item.source, item.reference, item.at, crate::secret_screen::mask(&item.title), crate::secret_screen::mask(&item.detail), item.lat, item.lon, item.value, now],
            )?;
        }
        transaction.commit()?;
        Ok(items.len())
    }

    /// Stored items, newest first; one source or all.
    pub fn global_items(&self, source: Option<Source>, limit: u32) -> Result<Vec<Item>> {
        self.read(|db| {
            let mut statement = db.prepare(
                "SELECT source, reference, at, title, detail, lat, lon, value FROM global_items
                 WHERE ?1 IS NULL OR source = ?1 ORDER BY source = 'weather' DESC, at DESC LIMIT ?2",
            )?;
            statement
                .query_map(params![source.map(Source::name), limit], |row| {
                    Ok(Item {
                        source: row.get(0)?,
                        reference: row.get(1)?,
                        at: row.get(2)?,
                        title: row.get(3)?,
                        detail: row.get(4)?,
                        lat: row.get(5)?,
                        lon: row.get(6)?,
                        value: row.get(7)?,
                    })
                })?
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    /// A local stand-in for the public feeds: answers by path with canned JSON.
    fn mock() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                let mut header = String::new();
                while reader.read_line(&mut header).unwrap_or(0) > 2 {
                    header.clear();
                }
                let path = request.split_whitespace().nth(1).unwrap_or_default().to_owned();
                let body = if path.contains("4.5_day") {
                    r#"{"features":[{"id":"us7000abcd","properties":{"mag":6.1,"place":"120 km S of Example, Chile","time":1796500000000},"geometry":{"coordinates":[-71.5,-33.2,35.0]}}]}"#
                } else if path.contains("CurrentStorms") {
                    r#"{"activeStorms":[{"id":"al052026","name":"Delta","classification":"HU","intensity":"95","pressure":"970","latitudeNumeric":24.5,"longitudeNumeric":-85.1,"movementDir":315,"movementSpeed":12,"lastUpdate":"2026-12-06T15:00:00.000Z"}]}"#
                } else if path.contains("launches") {
                    r#"{"results":[{"id":"f1a2","name":"Falcon 9 | Starlink 12-3","net":"2026-12-08T03:10:00Z","status":{"name":"Go for Launch"},"location":"Cape Canaveral, FL, USA"}]}"#
                } else if path.contains("forecast") {
                    assert!(path.contains("latitude=32.1&longitude=34.8"), "{path}");
                    r#"{"current":{"time":"2026-12-06T14:00","temperature_2m":21.4,"precipitation":0.0,"weather_code":2,"wind_speed_10m":11.0},"daily":{"time":["2026-12-06","2026-12-07"],"temperature_2m_max":[22.0,19.5],"temperature_2m_min":[14.0,13.0],"precipitation_sum":[0.0,6.2],"weather_code":[2,63]}}"#
                } else if path.contains("air-quality") {
                    r#"{"current":{"time":"2026-12-06T14:00","us_aqi":57,"pm2_5":14.2,"pm10":30.1}}"#
                } else {
                    "{}"
                };
                let mut stream = stream;
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        format!("http://{address}")
    }

    #[test]
    fn times_parse() {
        assert_eq!(parse_time("1970-01-02"), Some(86_400));
        assert_eq!(parse_time("2026-12-06T14:00"), Some(1_796_565_600));
        assert_eq!(parse_time("2026-12-08T03:10:00Z"), Some(1_796_699_400));
    }

    #[test]
    fn sources_are_off_until_turned_on_and_fetch_from_a_local_mock() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let base = mock();
        let now = 1_796_600_000;
        assert!(record.global_pass(now, Some(&base), true).is_empty(), "nothing is fetched until a source is on");

        for source in ALL {
            record.set_global(source, true).unwrap();
        }
        // Weather and air wait for a location.
        let report = record.global_pass(now, Some(&base), true);
        assert_eq!(report.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["earthquakes", "storms", "launches"]);
        assert!(report.iter().all(|(_, result)| result.is_ok()), "{report:?}");

        record.set_global_location(Some((32.0853, 34.7818))).unwrap();
        assert_eq!(record.global_location(), Some((32.1, 34.8)), "rounded before it's stored or sent");
        let report = record.global_pass(now + 7200, Some(&base), false);
        assert_eq!(report.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["earthquakes", "storms", "weather", "air"], "launches aren't due yet");

        let titles: Vec<String> = record.global_items(None, 50).unwrap().into_iter().map(|item| item.title).collect();
        for expected in ["M6.1 earthquake, 120 km S of Example, Chile", "Hurricane Delta", "Launch: Falcon 9 | Starlink 12-3", "Weather now: 21°C, partly cloudy", "Weather 2026-12-07: 13 to 20°C, rain", "Air quality now: US AQI 57"] {
            assert!(titles.iter().any(|t| t == expected), "{expected} in {titles:?}");
        }
        assert_eq!(record.global_items(Some(Source::Earthquakes), 10).unwrap().len(), 1, "a repeat fetch updates, not duplicates");

        // An agent asking about the world gets it through `context`.
        let brief = record.brief("will it rain tomorrow?", 400, now).unwrap();
        assert!(brief.contains("Weather 2026-12-07: 13 to 20°C, rain"), "{brief}");

        record.set_global(Source::Storms, false).unwrap();
        assert!(record.global_items(Some(Source::Storms), 10).unwrap().is_empty(), "turning a source off deletes its data");
        record.set_global_location(None).unwrap();
        assert!(record.global_items(Some(Source::Weather), 10).unwrap().is_empty());
    }
}
