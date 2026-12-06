use crate::{
    Record,
    ambient::AmbientMoments,
    source::{Health, Source, SourceResult},
};
use std::{
    collections::HashMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self as idle, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1},
};

#[derive(Clone, Default)]
struct Focus {
    app: String,
    title: String,
    active: bool,
}

#[derive(Default)]
struct Toplevel {
    pending: Focus,
    current: Focus,
}

#[derive(Default)]
struct Windows {
    windows: HashMap<u32, Toplevel>,
    finished: bool,
    idle: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Windows {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for Windows {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            manager::Event::Toplevel { toplevel } => {
                state
                    .windows
                    .entry(toplevel.id().protocol_id())
                    .or_default();
            }
            manager::Event::Finished => state.finished = true,
            _ => {}
        }
    }

    wayland_client::event_created_child!(Windows, ZwlrForeignToplevelManagerV1, [
        manager::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ())
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for Windows {
    fn event(
        state: &mut Self,
        proxy: &ZwlrForeignToplevelHandleV1,
        event: handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let id = proxy.id().protocol_id();
        let window = state.windows.entry(id).or_default();
        match event {
            handle::Event::AppId { app_id } => window.pending.app = app_id,
            handle::Event::Title { title } => window.pending.title = title,
            handle::Event::State { state } => {
                window.pending.active = state.chunks_exact(4).any(|item| {
                    u32::from_ne_bytes(item.try_into().expect("four byte protocol enum"))
                        == handle::State::Activated as u32
                });
            }
            handle::Event::Done => window.current = window.pending.clone(),
            handle::Event::Closed => {
                state.windows.remove(&id);
                proxy.destroy();
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(Windows: ignore WlSeat);
wayland_client::delegate_noop!(Windows: ignore ExtIdleNotifierV1);

impl Dispatch<ExtIdleNotificationV1, ()> for Windows {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: idle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            idle::Event::Idled => state.idle = true,
            idle::Event::Resumed => state.idle = false,
            _ => {}
        }
    }
}

struct Desktop {
    _connection: Connection,
    _manager: ZwlrForeignToplevelManagerV1,
    idle_notification: Option<ExtIdleNotificationV1>,
    queue: EventQueue<Windows>,
    windows: Windows,
}

impl Desktop {
    fn connect() -> SourceResult<Self> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<Windows>(&connection)?;
        let manager: ZwlrForeignToplevelManagerV1 = globals.bind(&queue.handle(), 1..=3, ())
            .map_err(|_| "This compositor does not expose wlr-foreign-toplevel-management; its focus adapter is required")?;
        let handle = queue.handle();
        let idle_notification = globals
            .bind::<ExtIdleNotifierV1, _, _>(&handle, 1..=1, ())
            .ok()
            .zip(globals.bind::<WlSeat, _, _>(&handle, 1..=1, ()).ok())
            .map(|(notifier, seat)| notifier.get_idle_notification(60_000, &seat, &handle, ()));
        let mut windows = Windows::default();
        queue.roundtrip(&mut windows)?;
        Ok(Self {
            _connection: connection,
            _manager: manager,
            idle_notification,
            queue,
            windows,
        })
    }

    fn focus(&mut self) -> SourceResult<Option<Focus>> {
        self.queue.roundtrip(&mut self.windows)?;
        if self.windows.finished {
            return Err("The compositor stopped delivering focus events".into());
        }
        Ok(self
            .windows
            .windows
            .iter()
            .filter(|(_, window)| {
                window.current.active
                    && !window.current.app.is_empty()
                    && crate::ambient::focus_allowed(&window.current.app, &window.current.title)
            })
            .min_by_key(|(id, _)| *id)
            .map(|(_, window)| window.current.clone()))
    }
}

#[derive(Default)]
pub struct WaylandFocus {
    desktop: Option<Desktop>,
    moments: AmbientMoments,
    previous: Option<(i64, Option<Focus>, bool)>,
    games: crate::games::GameWatch,
    triggers: crate::triggers::TriggerEngine,
    clipboard_enabled: bool,
    clipboard: Option<crate::clipboard_capture::ClipboardDigest>,
    captured: u64,
    last_capture: Option<i64>,
}

impl WaylandFocus {
    pub fn with_clipboard(mut self) -> Self {
        self.clipboard_enabled = true;
        self
    }
}

impl Source for WaylandFocus {
    fn probe(&self) -> SourceResult<bool> {
        Ok(Desktop::connect().is_ok())
    }

    fn enable(&mut self) -> SourceResult<()> {
        let desktop = Desktop::connect()?;
        if self.clipboard_enabled {
            crate::clipboard_capture::check_wayland()?;
            self.clipboard = Some(
                crate::clipboard_capture::ClipboardDigest::new().map_err(std::io::Error::other)?,
            );
        }
        self.desktop = Some(desktop);
        self.previous = None;
        Ok(())
    }

    fn pause(&mut self) -> SourceResult<()> {
        self.desktop = None;
        self.clipboard = None;
        self.previous = None;
        Ok(())
    }

    fn backfill(&mut self, _: &Record) -> SourceResult<u64> {
        if self.desktop.is_none() {
            return Err("Wayland focus capture is paused".into());
        }
        Ok(0)
    }

    fn live(&mut self, record: &Record) -> SourceResult<u64> {
        let desktop = self
            .desktop
            .as_mut()
            .ok_or("Wayland focus capture is paused")?;
        if record.source_paused("ambient")? {
            self.previous = None;
            self.moments = AmbientMoments::default();
            std::thread::sleep(Duration::from_secs(1));
            return Ok(0);
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let current = desktop.focus()?;
        let idle = desktop.windows.idle;
        self.triggers.tick(record, now, current.as_ref().map(|focus| (focus.app.as_str(), focus.title.as_str())), idle)?;
        let on_battery = crate::ambient::on_battery();
        if !on_battery && let Some(clipboard) = &mut self.clipboard {
            if let Some(text) = crate::clipboard_capture::read_wayland()? {
                let digest = clipboard.observe(&text);
                if let Some(focus) = &current {
                    if let Some(digest) = digest {
                        self.moments.clipboard(now, digest);
                        record.note_copy(now, &text, &focus.app, &focus.title)?;
                    }
                }
            }
        }
        if let Some(focus) = &current {
            self.games.observe(record, &focus.app, None)?;
        }
        if let Some((start, Some(focus), was_idle)) = self.previous.replace((now, current, idle)) {
            self.moments.focus(
                start,
                now.min(start + 2),
                &focus.app,
                &focus.title,
                was_idle,
            );
        }
        let count = self.moments.flush_before(record, now)? as u64;
        self.captured += count;
        if count > 0 {
            self.last_capture = Some(now);
        }
        std::thread::sleep(Duration::from_secs(1));
        Ok(count)
    }

    fn health(&self) -> Health {
        Health {
            enabled: self.desktop.is_some(),
            captured: self.captured,
            last_capture: self.last_capture,
            detail: Some(
                if self
                    .desktop
                    .as_ref()
                    .is_some_and(|desktop| desktop.idle_notification.is_some())
                {
                    "Wayland foreign-toplevel focus and idle"
                } else {
                    "Wayland foreign-toplevel focus. Compositor idle notifications unavailable."
                }
                .into(),
            ),
        }
    }
}
