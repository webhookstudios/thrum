//! Native Wayland `wl_data_device` drag-and-drop file receiver for Linux.
//!
//! `winit` 0.30 does not implement file drag-and-drop on Wayland, so Thrum attaches
//! a dedicated `WlDataDevice` listener on its own `EventQueue` over the shared Wayland
//! display connection to accept `text/uri-list` drops cleanly on GNOME / KDE / wlroots.

use std::collections::HashMap;
use std::io::Read;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};

pub struct WaylandDnd {
    dropped: Arc<Mutex<Vec<PathBuf>>>,
    hovering: Arc<AtomicBool>,
}

impl WaylandDnd {
    pub fn start(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        let Ok(handle) = cc.display_handle() else {
            return None;
        };
        let RawDisplayHandle::Wayland(wl) = handle.as_raw() else {
            return None;
        };

        let backend = unsafe { Backend::from_foreign_display(wl.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);

        let dropped = Arc::new(Mutex::new(Vec::new()));
        let hovering = Arc::new(AtomicBool::new(false));
        let d_clone = dropped.clone();
        let h_clone = hovering.clone();
        let ctx = cc.egui_ctx.clone();

        std::thread::Builder::new()
            .name("thrum-wayland-dnd".into())
            .spawn(move || run_loop(conn, d_clone, h_clone, ctx))
            .ok()?;

        Some(Self { dropped, hovering })
    }

    pub fn is_hovering(&self) -> bool {
        self.hovering.load(Ordering::Relaxed)
    }

    pub fn take_dropped(&self) -> Vec<PathBuf> {
        let mut guard = self.dropped.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    }
}

struct ActiveDrag {
    offer: WlDataOffer,
    serial: u32,
    accepted: bool,
}

struct DndState {
    conn: Connection,
    ctx: egui::Context,
    dropped: Arc<Mutex<Vec<PathBuf>>>,
    hovering: Arc<AtomicBool>,
    manager: Option<WlDataDeviceManager>,
    seat: Option<WlSeat>,
    data_device: Option<WlDataDevice>,
    offer_mimes: HashMap<ObjectId, Vec<String>>,
    active_drag: Option<ActiveDrag>,
    selection_offer: Option<WlDataOffer>,
}

impl DndState {
    fn maybe_bind_device(&mut self, qh: &QueueHandle<Self>) {
        if self.data_device.is_none()
            && let (Some(mgr), Some(seat)) = (&self.manager, &self.seat)
        {
            self.data_device = Some(mgr.get_data_device(seat, qh, ()));
        }
    }

    fn set_hovering(&self, on: bool) {
        if self.hovering.swap(on, Ordering::Relaxed) != on {
            self.ctx.request_repaint();
        }
    }
}

fn run_loop(
    conn: Connection,
    dropped: Arc<Mutex<Vec<PathBuf>>>,
    hovering: Arc<AtomicBool>,
    ctx: egui::Context,
) {
    let mut queue = conn.new_event_queue::<DndState>();
    let qh = queue.handle();
    let display = conn.display();
    let _registry = display.get_registry(&qh, ());

    let mut state = DndState {
        conn: conn.clone(),
        ctx,
        dropped,
        hovering,
        manager: None,
        seat: None,
        data_device: None,
        offer_mimes: HashMap::new(),
        active_drag: None,
        selection_offer: None,
    };

    loop {
        if queue.blocking_dispatch(&mut state).is_err() {
            break;
        }
    }
}

impl Dispatch<WlRegistry, ()> for DndState {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_data_device_manager" if state.manager.is_none() => {
                    let mgr = registry.bind::<WlDataDeviceManager, _, _>(name, version.min(3), qh, ());
                    state.manager = Some(mgr);
                    state.maybe_bind_device(qh);
                }
                "wl_seat" if state.seat.is_none() => {
                    let seat = registry.bind::<WlSeat, _, _>(name, version.min(7), qh, ());
                    state.seat = Some(seat);
                    state.maybe_bind_device(qh);
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for DndState {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlDataDeviceManager, ()> for DndState {
    fn event(
        _: &mut Self,
        _: &WlDataDeviceManager,
        _: <WlDataDeviceManager as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlDataOffer, ()> for DndState {
    fn event(
        state: &mut Self,
        offer: &WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            state
                .offer_mimes
                .entry(offer.id())
                .or_default()
                .push(mime_type);
        }
    }
}

impl Dispatch<WlDataDevice, ()> for DndState {
    event_created_child!(DndState, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())
    ]);

    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                state.offer_mimes.entry(id.id()).or_default();
            }
            wl_data_device::Event::Enter {
                serial,
                id: Some(offer),
                ..
            } => {
                if let Some(prev) = state.active_drag.take() {
                    state.offer_mimes.remove(&prev.offer.id());
                    prev.offer.destroy();
                }
                let has_uri = state
                    .offer_mimes
                    .get(&offer.id())
                    .is_some_and(|mimes| mimes.iter().any(|m| m == "text/uri-list"));
                if has_uri {
                    offer.accept(serial, Some("text/uri-list".to_string()));
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::Copy, DndAction::Copy);
                    }
                    let _ = state.conn.flush();
                    state.set_hovering(true);
                } else {
                    offer.accept(serial, None);
                    let _ = state.conn.flush();
                    state.set_hovering(false);
                }
                state.active_drag = Some(ActiveDrag {
                    offer,
                    serial,
                    accepted: has_uri,
                });
            }
            wl_data_device::Event::Enter { id: None, .. } => {
                state.set_hovering(false);
            }
            wl_data_device::Event::Motion { .. } => {
                if let Some(drag) = &state.active_drag
                    && drag.accepted
                {
                    drag.offer.accept(drag.serial, Some("text/uri-list".to_string()));
                    let _ = state.conn.flush();
                }
            }
            wl_data_device::Event::Leave => {
                state.set_hovering(false);
                if let Some(drag) = state.active_drag.take() {
                    state.offer_mimes.remove(&drag.offer.id());
                    drag.offer.destroy();
                }
            }
            wl_data_device::Event::Drop => {
                state.set_hovering(false);
                let Some(drag) = state.active_drag.take() else {
                    return;
                };
                state.offer_mimes.remove(&drag.offer.id());
                if !drag.accepted {
                    drag.offer.destroy();
                    return;
                }
                let Ok((mut reader, writer)) = std::io::pipe() else {
                    drag.offer.destroy();
                    return;
                };
                drag.offer.receive("text/uri-list".to_string(), writer.as_fd());
                let _ = state.conn.flush();
                drop(writer);

                let conn = state.conn.clone();
                let dropped = state.dropped.clone();
                let ctx = state.ctx.clone();
                let offer = drag.offer;
                let offer_fallback = offer.clone();
                if std::thread::Builder::new()
                    .name("thrum-dnd-read".into())
                    .spawn(move || {
                        let mut body = String::new();
                        let _ = reader.read_to_string(&mut body);
                        if offer.version() >= 3 {
                            offer.finish();
                        }
                        offer.destroy();
                        let _ = conn.flush();

                        let paths = parse_uri_list(&body);
                        if !paths.is_empty() {
                            if let Ok(mut guard) = dropped.lock() {
                                guard.extend(paths);
                            }
                            ctx.request_repaint();
                        }
                    })
                    .is_err()
                {
                    offer_fallback.destroy();
                }
            }
            wl_data_device::Event::Selection { id } => {
                if let Some(prev) = state.selection_offer.take() {
                    state.offer_mimes.remove(&prev.id());
                    prev.destroy();
                }
                if let Some(offer) = id {
                    state.selection_offer = Some(offer);
                }
            }
            _ => {}
        }
    }
}

pub fn parse_uri_list(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let path_part = if let Some(rest) = line.strip_prefix("file://localhost") {
            rest
        } else if let Some(rest) = line.strip_prefix("file://") {
            rest
        } else {
            continue;
        };
        let decoded = percent_decode(path_part);
        if !decoded.is_empty() {
            out.push(PathBuf::from(decoded));
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::parse_uri_list;
    use std::path::PathBuf;

    #[test]
    fn parses_file_uris_with_spaces_comments_and_utf8() {
        let raw = "# comment\r\nfile:///home/user/My%20Audio/take%20%231.wav\r\nfile://localhost/tmp/caf%C3%A9.mp3\r\nhttp://ignored.example/x.wav\r\n";
        let got = parse_uri_list(raw);
        assert_eq!(
            got,
            vec![
                PathBuf::from("/home/user/My Audio/take #1.wav"),
                PathBuf::from("/tmp/café.mp3"),
            ]
        );
    }
}
