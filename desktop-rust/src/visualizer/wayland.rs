use super::{DragUpdate, Placement, SurfaceFrame};
use std::{
    fs::File,
    os::{fd::AsFd, unix::fs::FileExt},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool,
        wl_surface,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

pub struct Wallpaper {
    queue: EventQueue<State>,
    state: State,
    surface: wl_surface::WlSurface,
    layer: ZwlrLayerSurfaceV1,
    shm: wl_shm::WlShm,
    buffers: Vec<Buffer>,
    pixels: Vec<u32>,
    shown: Option<SurfaceFrame>,
    placement: Placement,
    input_region: wl_region::WlRegion,
    interactive: bool,
}

#[derive(Default)]
struct State {
    size: (u32, u32),
    closed: bool,
    pointer: Option<wl_pointer::WlPointer>,
    position: (f64, f64),
    press: Option<(f64, f64)>,
    drag: Option<DragUpdate>,
}

struct Buffer {
    file: File,
    surface_buffer: wl_buffer::WlBuffer,
    available: Arc<AtomicBool>,
    size: (usize, usize),
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.surface_buffer.destroy();
    }
}

impl Wallpaper {
    pub fn open(placement: Placement) -> Result<Self, String> {
        let connection = Connection::connect_to_env()
            .map_err(|_| "Wallpaper widgets require a Wayland session.")?;
        let (globals, queue) =
            registry_queue_init::<State>(&connection).map_err(|err| err.to_string())?;
        let handle = queue.handle();
        let compositor: wl_compositor::WlCompositor = globals
            .bind(&handle, 1..=1, ())
            .map_err(|err| err.to_string())?;
        let shm: wl_shm::WlShm = globals
            .bind(&handle, 1..=1, ())
            .map_err(|err| err.to_string())?;
        let shell: ZwlrLayerShellV1 = globals
            .bind(&handle, 1..=1, ())
            .map_err(|_| "This compositor does not support wallpaper layers (wlr-layer-shell).")?;
        let surface = compositor.create_surface(&handle, ());
        let empty = compositor.create_region(&handle, ());
        surface.set_input_region(Some(&empty));
        if matches!(placement, Placement::Lyrics { .. }) {
            let _ = globals.bind::<wl_seat::WlSeat, _, _>(&handle, 1..=1, ());
        }
        let layer = shell.get_layer_surface(
            &surface,
            None,
            zwlr_layer_shell_v1::Layer::Background,
            match placement {
                Placement::Bottom(_) => "metrolist-cava",
                Placement::Lyrics { .. } => "metrolist-lyrics",
            }
            .into(),
            &handle,
            (),
        );
        Self::place(&layer, placement);
        layer.set_exclusive_zone(-1);
        surface.commit();
        queue.flush().map_err(|err| err.to_string())?;
        Ok(Self {
            queue,
            state: State::default(),
            surface,
            layer,
            shm,
            buffers: Vec::new(),
            pixels: Vec::new(),
            shown: None,
            placement,
            input_region: empty,
            interactive: false,
        })
    }

    fn place(layer: &ZwlrLayerSurfaceV1, placement: Placement) {
        use zwlr_layer_surface_v1::Anchor;
        let (width, height) = placement.size();
        layer.set_size(width, height);
        match placement {
            Placement::Bottom(_) => {
                layer.set_anchor(Anchor::Bottom | Anchor::Left | Anchor::Right);
            }
            Placement::Lyrics { x, y } => {
                layer.set_anchor(Anchor::Top | Anchor::Left);
                layer.set_margin(y, 0, 0, x);
            }
        }
    }

    pub fn take_drag(&mut self) -> Option<DragUpdate> {
        self.state.drag.take()
    }

    pub fn tick(&mut self, frame: SurfaceFrame) -> Result<bool, String> {
        if self.placement != frame.placement {
            self.placement = frame.placement;
            Self::place(&self.layer, self.placement);
            self.surface.commit();
        }
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|err| err.to_string())?;
        self.queue.flush().map_err(|err| err.to_string())?;
        if let Some(guard) = self.queue.prepare_read() {
            use rustix::event::{PollFd, PollFlags, Timespec, poll};
            let fd = guard.connection_fd();
            let mut descriptors = [PollFd::new(&fd, PollFlags::IN)];
            let zero = Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            if poll(&mut descriptors, Some(&zero)).unwrap_or_default() > 0 {
                guard.read().map_err(|err| err.to_string())?;
            }
        }
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|err| err.to_string())?;
        if self.state.closed {
            return Err("The compositor closed the wallpaper layer.".into());
        }
        let (width, height) = self.state.size;
        let height = if height == 0 {
            self.placement.size().1
        } else {
            height
        };
        if width == 0 {
            return Ok(self.shown.is_some());
        }
        if width > 16384 || height > 4096 {
            return Err("Unsupported wallpaper widget size.".into());
        }
        let (width, height) = (width as usize, height as usize);
        if self
            .buffers
            .first()
            .is_none_or(|buffer| buffer.size != (width, height))
        {
            self.buffers.clear();
            for _ in 0..2 {
                self.buffers.push(self.create_buffer(width, height)?);
            }
            self.pixels.resize(width * height, 0);
            self.shown = None;
        }
        if self.interactive != frame.accepts_input() {
            self.interactive = frame.accepts_input();
            self.surface
                .set_input_region((!self.interactive).then_some(&self.input_region));
        }
        if self.shown.as_ref() != Some(&frame)
            && let Some(buffer) = self
                .buffers
                .iter()
                .find(|buffer| buffer.available.load(Ordering::Relaxed))
        {
            frame.draw(&mut self.pixels, width, height);
            buffer
                .file
                .write_all_at(bytemuck::cast_slice(&self.pixels), 0)
                .map_err(|err| err.to_string())?;
            self.surface.attach(Some(&buffer.surface_buffer), 0, 0);
            self.surface.damage(0, 0, width as i32, height as i32);
            self.surface.commit();
            buffer.available.store(false, Ordering::Relaxed);
            self.shown = Some(frame);
            self.queue.flush().map_err(|err| err.to_string())?;
        }
        Ok(true)
    }
    fn create_buffer(&self, width: usize, height: usize) -> Result<Buffer, String> {
        let file = tempfile::tempfile().map_err(|err| err.to_string())?;
        let bytes = (width * height * 4) as i32;
        file.set_len(bytes as u64).map_err(|err| err.to_string())?;
        let handle = self.queue.handle();
        let available = Arc::new(AtomicBool::new(true));
        let pool = self.shm.create_pool(file.as_fd(), bytes, &handle, ());
        let surface_buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            (width * 4) as i32,
            wl_shm::Format::Argb8888,
            &handle,
            Arc::clone(&available),
        );
        pool.destroy();
        Ok(Buffer {
            file,
            surface_buffer,
            available,
            size: (width, height),
        })
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(capabilities),
        } = event
            && capabilities.contains(wl_seat::Capability::Pointer)
            && state.pointer.is_none()
        {
            state.pointer = Some(seat.get_pointer(handle, ()));
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            }
            | wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.position = (surface_x, surface_y);
                if let Some((x, y)) = state.press {
                    let drag = state.drag.get_or_insert_with(DragUpdate::default);
                    drag.dx = (surface_x - x).round() as i32;
                    drag.dy = (surface_y - y).round() as i32;
                }
            }
            wl_pointer::Event::Button {
                button: 0x110,
                state: WEnum::Value(button),
                ..
            } => {
                if button == wl_pointer::ButtonState::Pressed {
                    state.press = Some(state.position);
                } else if state.press.take().is_some() {
                    state.drag.get_or_insert_with(DragUpdate::default).finished = true;
                }
            }
            wl_pointer::Event::Leave { .. } if state.press.take().is_some() => {
                state.drag.get_or_insert_with(DragUpdate::default).finished = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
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

impl Dispatch<ZwlrLayerSurfaceV1, ()> for State {
    fn event(
        state: &mut Self,
        popup: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                popup.ack_configure(serial);
                state.size = (width, height);
            }
            zwlr_layer_surface_v1::Event::Closed => state.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, Arc<AtomicBool>> for State {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        available: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release) {
            available.store(true, Ordering::Relaxed);
        }
    }
}
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_region::WlRegion);
delegate_noop!(State: ignore ZwlrLayerShellV1);
