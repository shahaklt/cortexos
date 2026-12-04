use crate::{
    Record,
    ambient::{AmbientMoments, focus_allowed},
    source::{Health, Source, SourceResult},
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BUS_NAME: &str = "org.corpusbrain.Focus";
const OBJECT: &str = "/org/corpusbrain/Focus";

#[derive(Clone)]
struct Focus {
    app: String,
    title: String,
}

#[derive(Clone, Default)]
struct Receiver(Arc<Mutex<Option<Focus>>>);

#[zbus::interface(name = "org.corpusbrain.Focus")]
impl Receiver {
    fn update(&self, app: &str, title: &str) {
        let focus = (!app.is_empty() && focus_allowed(app, title)).then(|| Focus {
            app: app.chars().take(256).collect(),
            title: title.chars().take(1024).collect(),
        });
        *self.0.lock().unwrap() = focus;
    }
}

#[derive(Default)]
pub struct CompositorFocus {
    connection: Option<zbus::blocking::Connection>,
    receiver: Receiver,
    previous: Option<(i64, Option<Focus>)>,
    moments: AmbientMoments,
    captured: u64,
    last_capture: Option<i64>,
}

impl CompositorFocus {
    fn sample(&mut self, record: &Record, now: i64) -> SourceResult<u64> {
        let current = self.receiver.0.lock().unwrap().clone();
        if let Some((start, Some(focus))) = self.previous.replace((now, current)) {
            self.moments
                .focus(start, now.min(start + 2), &focus.app, &focus.title, false);
        }
        let count = self.moments.flush_before(record, now)? as u64;
        self.captured += count;
        if count > 0 {
            self.last_capture = Some(now);
        }
        Ok(count)
    }
}

impl Source for CompositorFocus {
    fn probe(&self) -> SourceResult<bool> {
        Ok(zbus::blocking::Connection::session().is_ok())
    }

    fn enable(&mut self) -> SourceResult<()> {
        if self.connection.is_some() {
            return Ok(());
        }
        self.connection = Some(
            zbus::blocking::connection::Builder::session()?
                .serve_at(OBJECT, self.receiver.clone())?
                .name(BUS_NAME)?
                .build()?,
        );
        Ok(())
    }

    fn pause(&mut self) -> SourceResult<()> {
        self.connection = None;
        self.previous = None;
        *self.receiver.0.lock().unwrap() = None;
        Ok(())
    }

    fn backfill(&mut self, _: &Record) -> SourceResult<u64> {
        if self.connection.is_none() {
            return Err("Compositor focus capture is paused".into());
        }
        Ok(0)
    }

    fn live(&mut self, record: &Record) -> SourceResult<u64> {
        if self.connection.is_none() {
            return Err("Compositor focus capture is paused".into());
        }
        if record.source_paused("ambient")? {
            self.previous = None;
            self.moments = AmbientMoments::default();
            std::thread::sleep(Duration::from_secs(1));
            return Ok(0);
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let count = self.sample(record, now);
        std::thread::sleep(Duration::from_secs(1));
        count
    }

    fn health(&self) -> Health {
        Health {
            enabled: self.connection.is_some(),
            captured: self.captured,
            last_capture: self.last_capture,
            detail: Some("KWin / GNOME focus via session D-Bus".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "run with dbus-run-session to isolate the session bus"]
    fn compositor_updates_reach_moments() {
        assert_eq!(std::env::var("CORPUSBRAIN_DBUS_TEST").as_deref(), Ok("1"));
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let mut source = CompositorFocus::default();
        source.enable().unwrap();
        let connection = zbus::blocking::Connection::session().unwrap();
        let proxy = zbus::blocking::Proxy::new(&connection, BUS_NAME, OBJECT, BUS_NAME).unwrap();
        proxy
            .call::<_, _, ()>("Update", &("editor", "Generated notes"))
            .unwrap();
        assert_eq!(source.sample(&record, 598).unwrap(), 0);
        proxy
            .call::<_, _, ()>("Update", &("keepass", "Private fixture"))
            .unwrap();
        assert_eq!(source.sample(&record, 599).unwrap(), 0);
        assert_eq!(source.sample(&record, 600).unwrap(), 1);
        let moment = record.moment_at(598).unwrap().unwrap();
        assert_eq!(moment.titles, ["Generated notes"]);
        source.pause().unwrap();
        assert!(
            proxy
                .call::<_, _, ()>("Update", &("editor", "Paused"))
                .is_err()
        );
    }
}
