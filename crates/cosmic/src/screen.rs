// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The screen in use. COSMIC tells it to nobody, but it is where a surface of the layer shell goes
//! that names none. So one of a single clear pixel opens for a moment, on a connection of its own,
//! as the toolkit does not report where its surfaces are.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use cosmic::cctk::sctk::reexports::protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::{
    Layer, ZwlrLayerShellV1,
};
use cosmic::cctk::sctk::reexports::protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
    self, ZwlrLayerSurfaceV1,
};
use cosmic::cctk::wayland_client::backend::ObjectId;
use cosmic::cctk::wayland_client::globals::{GlobalListContents, registry_queue_init};
use cosmic::cctk::wayland_client::protocol::wl_buffer::WlBuffer;
use cosmic::cctk::wayland_client::protocol::wl_compositor::WlCompositor;
use cosmic::cctk::wayland_client::protocol::wl_output::{self, WlOutput};
use cosmic::cctk::wayland_client::protocol::wl_registry::{self, WlRegistry};
use cosmic::cctk::wayland_client::protocol::wl_surface::{self, WlSurface};
use cosmic::cctk::wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use cosmic::cctk::wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;

/// The window opens on the first screen rather than any later.
const PATIENCE: Duration = Duration::from_millis(150);

#[derive(Default)]
struct Probe {
    names: HashMap<ObjectId, String>,
    /// COSMIC gave the surface its place, so it may show.
    placed: bool,
    on: Option<ObjectId>,
}

/// The name of the screen in use, if COSMIC tells it in time.
pub fn in_use() -> Option<String> {
    ask(&Connection::connect_to_env().ok()?)
}

fn ask(connection: &Connection) -> Option<String> {
    let until = Instant::now() + PATIENCE;
    let (globals, mut events) = registry_queue_init::<Probe>(connection).ok()?;
    let queue = events.handle();
    let compositor: WlCompositor = globals.bind(&queue, 1..=4, ()).ok()?;
    let shell: ZwlrLayerShellV1 = globals.bind(&queue, 1..=4, ()).ok()?;
    let pixels: WpSinglePixelBufferManagerV1 = globals.bind(&queue, 1..=1, ()).ok()?;
    for global in globals.contents().clone_list() {
        // The name of a screen came with the fourth version.
        if global.interface == WlOutput::interface().name && global.version >= 4 {
            globals.registry().bind::<WlOutput, _, _>(global.name, 4, &queue, ());
        }
    }
    let surface = compositor.create_surface(&queue, ());
    let name = "kudari-screen".to_owned();
    let place = shell.get_layer_surface(&surface, None, Layer::Background, name, &queue, ());
    place.set_size(1, 1);
    surface.commit();
    let mut probe = Probe::default();
    let mut shown = false;
    while probe.on.is_none() && Instant::now() < until {
        events.roundtrip(&mut probe).ok()?;
        if probe.placed && !shown {
            shown = true;
            surface.attach(Some(&pixels.create_u32_rgba_buffer(0, 0, 0, 0, &queue, ())), 0, 0);
            surface.commit();
        } else if shown {
            // It shows with the next frame.
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    place.destroy();
    surface.destroy();
    let _ = connection.flush();
    probe.names.remove(&probe.on?)
}

impl Dispatch<WlRegistry, GlobalListContents> for Probe {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlOutput, ()> for Probe {
    fn event(
        probe: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            probe.names.insert(output.id(), name);
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for Probe {
    fn event(
        probe: &mut Self,
        place: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
            place.ack_configure(serial);
            probe.placed = true;
        }
    }
}

impl Dispatch<WlSurface, ()> for Probe {
    fn event(
        probe: &mut Self,
        _: &WlSurface,
        event: wl_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_surface::Event::Enter { output } = event {
            probe.on = Some(output.id());
        }
    }
}

delegate_noop!(Probe: WlCompositor);
delegate_noop!(Probe: ZwlrLayerShellV1);
delegate_noop!(Probe: WpSinglePixelBufferManagerV1);
delegate_noop!(Probe: ignore WlBuffer);
