//! A window onto the map. Drag to move, scroll to zoom, drag with the right button to turn and
//! tilt, press 1 through 4 for another style and G for a globe.

use cartouche::styles::{Classic, Pencil, Topo};
use cartouche::{Map, Options, Source, Style};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::Key;
use winit::window::{Window, WindowId};

struct View {
    window: Arc<Window>,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    map: Map,
    /// The pointer in logical pixels.
    pointer: [f64; 2],
    moving: bool,
    turning: bool,
    pressed: Option<Instant>,
    globe: bool,
}

struct App {
    proxy: EventLoopProxy<()>,
    view: Option<View>,
}

fn style(key: &str) -> Option<Arc<dyn Style>> {
    Some(match key {
        "1" => Arc::new(Classic::day()),
        "2" => Arc::new(Classic::night()),
        "3" => Arc::new(Pencil::default()),
        "4" => Arc::new(Topo::default()),
        _ => return None,
    })
}

impl View {
    fn new(window: Arc<Window>, proxy: EventLoopProxy<()>) -> View {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window.clone())
            .expect("a surface for the window");
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .expect("a graphics adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default()))
            .expect("a graphics device");
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("a surface the adapter can draw to");
        // Colours are kept as they display, so prefer a target that does not convert them.
        let formats = surface.get_capabilities(&adapter).formats;
        if let Some(format) = formats.into_iter().find(|format| !format.is_srgb()) {
            config.format = format;
        }
        surface.configure(&device, &config);
        let map = Map::new(
            device.clone(),
            queue.clone(),
            config.format,
            Options {
                source: Source::openfreemap(),
                style: Arc::new(Classic::day()),
                center: [-73.5674, 45.5019],
                zoom: 13.0,
                globe: false,
                font: None,
                wake: Arc::new(move || {
                    let _ = proxy.send_event(());
                }),
            },
        )
        .expect("the built-in font");
        let mut view = View {
            window,
            instance,
            surface,
            device,
            queue,
            config,
            map,
            pointer: [0.0; 2],
            moving: false,
            turning: false,
            pressed: None,
            globe: false,
        };
        view.resize();
        view
    }

    fn resize(&mut self) {
        let size = self.window.inner_size();
        self.config.width = size.width.max(1);
        self.config.height = size.height.max(1);
        self.surface.configure(&self.device, &self.config);
        self.map.resize(
            self.config.width,
            self.config.height,
            self.window.scale_factor(),
        );
    }

    fn draw(&mut self) {
        let again = self.map.update();
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                self.window.request_redraw();
                return;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.surface = self
                    .instance
                    .create_surface(self.window.clone())
                    .expect("a surface for the window");
                self.surface.configure(&self.device, &self.config);
                self.window.request_redraw();
                return;
            }
            // Hidden or not ready: the next thing to happen draws.
            _ => return,
        };
        self.map
            .render(&frame.texture.create_view(&Default::default()));
        self.queue.present(frame);
        if again {
            self.window.request_redraw();
        }
    }

    fn event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.resize(),
            WindowEvent::RedrawRequested => return self.draw(),
            WindowEvent::CursorMoved { position, .. } => {
                let PhysicalPosition { x, y } = position;
                let scale = self.window.scale_factor();
                let pointer = [x / scale, y / scale];
                if self.moving {
                    self.map.pan(self.pointer, pointer);
                }
                if self.turning {
                    let (dx, dy) = (pointer[0] - self.pointer[0], pointer[1] - self.pointer[1]);
                    self.map.rotate(dx * 0.005, -dy * 0.005);
                }
                self.pointer = pointer;
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.moving = state == ElementState::Pressed;
                if self.moving {
                    // A second press soon after the first zooms in.
                    let double = self
                        .pressed
                        .is_some_and(|at| at.elapsed() < Duration::from_millis(350));
                    self.pressed = (!double).then(Instant::now);
                    if double {
                        self.map.zoom(1.0, self.pointer);
                    }
                } else {
                    self.map.release();
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => {
                self.turning = state == ElementState::Pressed;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let levels = match delta {
                    MouseScrollDelta::LineDelta(_, lines) => f64::from(lines) * 0.5,
                    MouseScrollDelta::PixelDelta(pixels) => pixels.y / 200.0,
                };
                self.map.zoom(levels, self.pointer);
            }
            WindowEvent::PinchGesture { delta, .. } => {
                self.map.zoom_now((1.0 + delta).log2(), self.pointer);
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let Key::Character(key) = &event.logical_key else {
                    return;
                };
                if key.eq_ignore_ascii_case("g") {
                    self.globe = !self.globe;
                    self.map.set_globe(self.globe);
                } else if let Some(style) = style(key) {
                    self.map.set_style(style);
                } else {
                    return;
                }
            }
            _ => return,
        }
        self.window.request_redraw();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.view.is_none() {
            let attributes = Window::default_attributes().with_title("cartouche");
            let window = Arc::new(event_loop.create_window(attributes).expect("a window"));
            self.view = Some(View::new(window, self.proxy.clone()));
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
        if let Some(view) = &self.view {
            view.window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let Some(view) = &mut self.view {
            view.event(event_loop, event);
        }
    }
}

fn main() {
    let event_loop = EventLoop::with_user_event().build().expect("an event loop");
    let mut app = App {
        proxy: event_loop.create_proxy(),
        view: None,
    };
    event_loop.run_app(&mut app).expect("the event loop to run");
}
