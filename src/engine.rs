//! The wallpaper daemon: one wlr-layer-shell surface per output, drawn into
//! wl_shm buffers, with animated transitions and a unix-socket control port.
use crate::{
    config::{self, Config, Order, State, Transition},
    ipc::{self, Request, Response},
    render::{blend, ease, render_cover},
};
use anyhow::{anyhow, bail, Context, Result};
use calloop::{
    generic::Generic,
    timer::{TimeoutAction, Timer},
    EventLoop, Interest, Mode, PostAction,
};
use calloop_wayland_source::WaylandSource;
use image::RgbaImage;
use rand::seq::SliceRandom;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_shm,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_surface},
    Connection, QueueHandle,
};

type Frame = Arc<Vec<u8>>;

struct Anim {
    from: Option<Frame>,
    to: Frame,
    kind: Transition,
    start: Instant,
    dur: Duration,
}

/// One monitor with its background surface.
struct Out {
    output: wl_output::WlOutput,
    name: String,
    layer: LayerSurface,
    pool: SlotPool,
    size: (u32, u32), // logical
    scale: i32,
    configured: bool,
    source: Option<(PathBuf, Arc<RgbaImage>)>,
    current: Option<Frame>, // what is shown at rest
    anim: Option<Anim>,
}

impl Out {
    fn pixel_size(&self) -> (u32, u32) {
        (self.size.0 * self.scale as u32, self.size.1 * self.scale as u32)
    }

    /// Re-render the source image for the current output size.
    fn rebuild(&mut self) {
        self.anim = None;
        let (pw, ph) = self.pixel_size();
        self.current = match (&self.source, pw > 0 && ph > 0) {
            (Some((_, img)), true) => Some(Arc::new(render_cover(img, pw, ph))),
            _ => None,
        };
    }

    fn set_image(
        &mut self,
        path: PathBuf,
        img: Arc<RgbaImage>,
        kind: Transition,
        dur: Duration,
        qh: &QueueHandle<Daemon>,
    ) {
        self.source = Some((path, img.clone()));
        if !self.configured {
            return; // drawn on the first configure
        }
        let (pw, ph) = self.pixel_size();
        let to = Arc::new(render_cover(&img, pw, ph));
        // an interrupted transition continues from what is on screen at rest
        let from = self.current.clone();
        if kind == Transition::None || from.is_none() {
            self.anim = None;
            self.current = Some(to);
        } else {
            self.anim = Some(Anim { from, to, kind, start: Instant::now(), dur });
        }
        self.draw(qh);
    }

    fn draw(&mut self, qh: &QueueHandle<Daemon>) {
        if !self.configured {
            return;
        }
        let (pw, ph) = self.pixel_size();
        if pw == 0 || ph == 0 {
            return;
        }
        let want = (pw * ph * 4) as usize;
        // never draw a frame made for another size
        if self.anim.as_ref().map_or(false, |a| a.to.len() != want) {
            self.anim = None;
        }
        if self.current.as_ref().map_or(false, |c| c.len() != want) {
            self.current = None;
        }

        let stride = pw as i32 * 4;
        let (buffer, canvas) =
            match self.pool.create_buffer(pw as i32, ph as i32, stride, wl_shm::Format::Xrgb8888) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("wally: cannot allocate buffer for {}: {e}", self.name);
                    return;
                }
            };

        let mut finished = false;
        if let Some(a) = &self.anim {
            let t = a.start.elapsed().as_secs_f32() / a.dur.as_secs_f32().max(0.001);
            if t >= 1.0 {
                canvas.copy_from_slice(&a.to);
                finished = true;
            } else {
                blend(canvas, a.from.as_deref().map(|v| v.as_slice()), &a.to, pw as usize, ph as usize, a.kind, ease(t));
            }
        } else if let Some(c) = &self.current {
            canvas.copy_from_slice(c);
        } else {
            canvas.fill(0);
        }

        let surface = self.layer.wl_surface();
        surface.damage_buffer(0, 0, pw as i32, ph as i32);
        if self.anim.is_some() && !finished {
            surface.frame(qh, surface.clone());
        }
        if let Err(e) = buffer.attach_to(surface) {
            eprintln!("wally: attach failed on {}: {e}", self.name);
            return;
        }
        self.layer.commit();

        if finished {
            self.current = self.anim.take().map(|a| a.to);
        }
    }
}

struct Daemon {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    qh: QueueHandle<Daemon>,
    outs: Vec<Out>,
    cfg: Config,
    state: State,
    next_rotation: Option<Instant>,
    exit: bool,
}

impl Daemon {
    // ---- wallpaper logic ------------------------------------------------
    fn load_image(&self, path: &Path) -> Result<Arc<RgbaImage>> {
        for o in &self.outs {
            if let Some((p, img)) = &o.source {
                if p == path {
                    return Ok(img.clone());
                }
            }
        }
        let img = image::open(path).with_context(|| format!("cannot decode {}", path.display()))?;
        Ok(Arc::new(img.into_rgba8()))
    }

    fn resolve_transition(&self) -> Transition {
        match self.cfg.transition {
            Transition::Random => {
                let pool = [
                    Transition::Fade,
                    Transition::Left,
                    Transition::Right,
                    Transition::Top,
                    Transition::Bottom,
                    Transition::Grow,
                    Transition::Outer,
                ];
                *pool.choose(&mut rand::thread_rng()).unwrap()
            }
            t => t,
        }
    }

    fn apply(&mut self, path: PathBuf, output: Option<&str>) -> Result<PathBuf> {
        let path = path
            .canonicalize()
            .with_context(|| format!("no such file: {}", path.display()))?;
        if !path.is_file() {
            bail!("not a file: {}", path.display());
        }
        if let Some(name) = output {
            if !self.outs.iter().any(|o| o.name == name) {
                let names: Vec<&str> = self.outs.iter().map(|o| o.name.as_str()).collect();
                bail!("unknown output '{name}' (available: {})", names.join(", "));
            }
        }
        let img = self.load_image(&path)?;
        let kind = self.resolve_transition();
        let dur = Duration::from_millis(self.cfg.transition_duration);
        let qh = self.qh.clone();
        for o in self.outs.iter_mut() {
            if output.map_or(true, |n| o.name == n) {
                o.set_image(path.clone(), img.clone(), kind, dur, &qh);
            }
        }
        match output {
            None => {
                self.state.default = Some(path.clone());
                self.state.outputs.clear();
            }
            Some(n) => {
                self.state.outputs.insert(n.to_string(), path.clone());
            }
        }
        if let Err(e) = self.state.save() {
            eprintln!("wally: cannot save state: {e}");
        }
        self.reset_rotation();
        Ok(path)
    }

    fn current_for(&self, output: Option<&str>) -> Option<PathBuf> {
        output
            .and_then(|n| self.state.outputs.get(n))
            .or(self.state.default.as_ref())
            .cloned()
    }

    fn images(&self) -> Result<Vec<PathBuf>> {
        let dir = self.cfg.dir_path();
        let files = config::list_images(&dir);
        if files.is_empty() {
            bail!("no images found in {} (change the folder in the settings)", dir.display());
        }
        Ok(files)
    }

    fn step(&mut self, delta: isize, output: Option<&str>) -> Result<PathBuf> {
        let files = self.images()?;
        let cur = self.current_for(output);
        let idx = cur.and_then(|c| files.iter().position(|f| *f == c));
        let n = files.len() as isize;
        let next = match idx {
            Some(i) => (i as isize + delta).rem_euclid(n) as usize,
            None if delta < 0 => files.len() - 1,
            None => 0,
        };
        self.apply(files[next].clone(), output)
    }

    fn random(&mut self, output: Option<&str>) -> Result<PathBuf> {
        let files = self.images()?;
        let cur = self.current_for(output);
        let choices: Vec<&PathBuf> = files.iter().filter(|f| Some(*f) != cur.as_ref()).collect();
        let pick = choices
            .choose(&mut rand::thread_rng())
            .map(|p| (*p).clone())
            .unwrap_or_else(|| files[0].clone());
        self.apply(pick, output)
    }

    fn reset_rotation(&mut self) {
        self.next_rotation = (self.cfg.interval > 0).then(|| Instant::now() + Duration::from_secs(self.cfg.interval));
    }

    fn tick(&mut self) {
        if self.next_rotation.map_or(false, |t| Instant::now() >= t) {
            let r = match self.cfg.order {
                Order::Random => self.random(None),
                Order::Sequential => self.step(1, None),
            };
            if let Err(e) = r {
                eprintln!("wally: rotation failed: {e:#}");
            }
            self.reset_rotation();
        }
    }

    // ---- control socket ---------------------------------------------------
    fn serve(&mut self, stream: UnixStream) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let mut line = String::new();
        if BufReader::new(&stream).read_line(&mut line).is_err() || line.trim().is_empty() {
            return;
        }
        let resp = match serde_json::from_str::<Request>(&line) {
            Ok(req) => self.handle(req),
            Err(e) => Response::err(format!("bad request: {e}")),
        };
        let mut w = &stream;
        let _ = writeln!(w, "{}", serde_json::to_string(&resp).unwrap_or_default());
    }

    fn handle(&mut self, req: Request) -> Response {
        let done = |r: Result<PathBuf>| match r {
            Ok(p) => Response::ok(p.display().to_string()),
            Err(e) => Response::err(format!("{e:#}")),
        };
        match req {
            Request::Ping => Response::ok("pong"),
            Request::Quit => {
                self.exit = true;
                Response::ok("bye")
            }
            Request::Reload => match Config::load() {
                Ok(c) => {
                    self.cfg = c;
                    self.reset_rotation();
                    Response::ok("config reloaded")
                }
                Err(e) => Response::err(format!("{e:#}")),
            },
            Request::Outputs => {
                let names: Vec<String> = self.outs.iter().map(|o| o.name.clone()).collect();
                Response::ok(names.join("\n")).with_data(serde_json::json!(names))
            }
            Request::Current => {
                let cur = self.state.default.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                Response::ok(cur).with_data(serde_json::to_value(&self.state).unwrap_or_default())
            }
            Request::Set { path, output } => done(self.apply(config::expand_tilde(&path), output.as_deref())),
            Request::Next { output } => done(self.step(1, output.as_deref())),
            Request::Prev { output } => done(self.step(-1, output.as_deref())),
            Request::Random { output } => done(self.random(output.as_deref())),
        }
    }
}

// ---- wayland handlers -------------------------------------------------------
impl CompositorHandler for Daemon {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, surface: &wl_surface::WlSurface, _: u32) {
        if let Some(o) = self.outs.iter_mut().find(|o| o.layer.wl_surface() == surface) {
            o.draw(qh);
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Daemon {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let info = self.output_state.info(&output);
        let name = info
            .as_ref()
            .and_then(|i| i.name.clone())
            .unwrap_or_else(|| format!("output-{}", self.outs.len()));
        let scale = info.as_ref().map(|i| i.scale_factor).unwrap_or(1).max(1);

        let surface = self.compositor.create_surface(qh);
        let layer = self
            .layer_shell
            .create_layer_surface(qh, surface, Layer::Background, Some("wally"), Some(&output));
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(0, 0);
        layer.wl_surface().set_buffer_scale(scale);
        layer.commit();

        let pool = match SlotPool::new(4096, &self.shm) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("wally: cannot create shm pool: {e}");
                return;
            }
        };
        let mut out = Out {
            output,
            name: name.clone(),
            layer,
            pool,
            size: (0, 0),
            scale,
            configured: false,
            source: None,
            current: None,
            anim: None,
        };
        // restore what this monitor showed last time
        if let Some(p) = self.state.outputs.get(&name).or(self.state.default.as_ref()).cloned() {
            match self.load_image(&p) {
                Ok(img) => out.source = Some((p, img)),
                Err(e) => eprintln!("wally: cannot restore {}: {e:#}", p.display()),
            }
        }
        let needs_first = out.source.is_none() && self.state.default.is_none();
        eprintln!("wally: output {name} (scale {scale})");
        self.outs.push(out);
        if needs_first {
            // very first run: show something from the wallpaper folder
            if let Err(e) = self.random(None) {
                eprintln!("wally: {e:#}");
            }
        }
    }

    fn update_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let info = self.output_state.info(&output);
        let scale = info.as_ref().map(|i| i.scale_factor).unwrap_or(1).max(1);
        if let Some(o) = self.outs.iter_mut().find(|o| o.output == output) {
            if let Some(n) = info.and_then(|i| i.name) {
                o.name = n;
            }
            if o.scale != scale {
                o.scale = scale;
                o.layer.wl_surface().set_buffer_scale(scale);
                if o.configured {
                    o.rebuild();
                    o.draw(qh);
                }
            }
        }
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.outs.retain(|o| o.output != output);
    }
}

impl LayerShellHandler for Daemon {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.outs.retain(|o| o.layer.wl_surface() != layer.wl_surface());
    }

    fn configure(&mut self, _: &Connection, qh: &QueueHandle<Self>, layer: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        if let Some(o) = self.outs.iter_mut().find(|o| o.layer.wl_surface() == layer.wl_surface()) {
            let (w, h) = configure.new_size;
            if w == 0 || h == 0 {
                return;
            }
            let changed = !o.configured || o.size != (w, h);
            o.size = (w, h);
            o.configured = true;
            if changed {
                o.rebuild();
            }
            o.draw(qh);
        }
    }
}

impl ShmHandler for Daemon {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Daemon {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

delegate_compositor!(Daemon);
delegate_output!(Daemon);
delegate_shm!(Daemon);
delegate_layer!(Daemon);
delegate_registry!(Daemon);

/// Run the daemon until `wally quit`.
pub fn run() -> Result<()> {
    let sock = ipc::socket_path();
    if UnixStream::connect(&sock).is_ok() {
        bail!("the wally daemon is already running");
    }
    let _ = std::fs::remove_file(&sock); // stale socket from a crash
    let listener = UnixListener::bind(&sock).with_context(|| format!("cannot create {}", sock.display()))?;
    listener.set_nonblocking(true)?;

    let conn = Connection::connect_to_env().context("cannot connect to Wayland (is WAYLAND_DISPLAY set?)")?;
    let (globals, event_queue) = registry_queue_init(&conn).context("wayland registry")?;
    let qh = event_queue.handle();

    let cfg = Config::load().unwrap_or_else(|e| {
        eprintln!("wally: {e:#}; using defaults");
        Config::default()
    });

    let mut daemon = Daemon {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).context("compositor does not offer wl_compositor")?,
        shm: Shm::bind(&globals, &qh).context("compositor does not offer wl_shm")?,
        layer_shell: LayerShell::bind(&globals, &qh)
            .context("compositor does not support wlr-layer-shell (needed for wallpapers)")?,
        qh: qh.clone(),
        outs: Vec::new(),
        cfg,
        state: State::load(),
        next_rotation: None,
        exit: false,
    };
    daemon.reset_rotation();

    let mut event_loop: EventLoop<Daemon> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue)
        .insert(handle.clone())
        .map_err(|e| anyhow!("cannot watch the wayland socket: {e}"))?;

    handle
        .insert_source(Generic::new(listener, Interest::READ, Mode::Level), |_, listener, d| {
            loop {
                match listener.accept() {
                    Ok((stream, _)) => d.serve(stream),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) => {
                        eprintln!("wally: socket error: {e}");
                        break;
                    }
                }
            }
            Ok(PostAction::Continue)
        })
        .map_err(|e| anyhow!("cannot watch the control socket: {e}"))?;

    handle
        .insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, d| {
            d.tick();
            TimeoutAction::ToDuration(Duration::from_secs(1))
        })
        .map_err(|e| anyhow!("cannot start the rotation timer: {e}"))?;

    eprintln!("wally: daemon ready, socket {}", sock.display());
    while !daemon.exit {
        event_loop.dispatch(None, &mut daemon).context("event loop")?;
    }
    let _ = std::fs::remove_file(&sock);
    Ok(())
}
