//! The wally window: thumbnail grid, search, per-monitor target and settings.
use crate::{
    config::{self, Config, Order, State, Transition},
    ipc::{self, Request},
};
use anyhow::Result;
use eframe::egui::{self, Color32, Rounding, Sense, Stroke, TextureHandle, TextureOptions};
use std::{
    collections::{hash_map::DefaultHasher, VecDeque},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex,
    },
    time::SystemTime,
};

const THUMB_W: u32 = 320;
const THUMB_H: u32 = 180;
const CARD_W: f32 = 240.0;
const CARD_H: f32 = CARD_W * 9.0 / 16.0;
const LABEL_H: f32 = 22.0;
const GAP: f32 = 12.0;

enum Msg {
    Thumb { gen: u64, idx: usize, img: egui::ColorImage },
    Outputs(Vec<String>),
    Done(Result<String, String>),
}

struct App {
    cfg: Config,
    saved_cfg: Config,
    files: Vec<PathBuf>,
    thumbs: Vec<Option<TextureHandle>>,
    gen: u64,
    search: String,
    current: Option<PathBuf>,
    outputs: Vec<String>,
    target: Option<String>, // None = all monitors
    show_settings: bool,
    status: String,
    busy: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

fn thumb_cache_path(p: &Path) -> PathBuf {
    let mut h = DefaultHasher::new();
    p.hash(&mut h);
    if let Ok(m) = std::fs::metadata(p) {
        m.len().hash(&mut h);
        if let Ok(t) = m.modified() {
            t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0).hash(&mut h);
        }
    }
    config::cache_dir().join("thumbs").join(format!("{:016x}.png", h.finish()))
}

fn load_thumb(p: &Path) -> Option<egui::ColorImage> {
    let cache = thumb_cache_path(p);
    let img = match image::open(&cache) {
        Ok(i) => i,
        Err(_) => {
            let small = image::open(p).ok()?.resize_to_fill(THUMB_W, THUMB_H, image::imageops::FilterType::Triangle);
            if let Some(parent) = cache.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = small.save(&cache);
            small
        }
    };
    let rgba = img.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let cfg = Config::load().unwrap_or_default();
        let (tx, rx) = channel();
        let mut visuals = egui::Visuals::dark();
        visuals.window_rounding = Rounding::same(10.0);
        cc.egui_ctx.set_visuals(visuals);
        let mut app = Self {
            saved_cfg: cfg.clone(),
            cfg,
            files: vec![],
            thumbs: vec![],
            gen: 0,
            search: String::new(),
            current: State::load().default,
            outputs: vec![],
            target: None,
            show_settings: false,
            status: String::new(),
            busy: false,
            tx,
            rx,
        };
        app.rescan(&cc.egui_ctx);
        // ask the daemon for monitors (this also starts it)
        let tx = app.tx.clone();
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            if let Ok(r) = ipc::send(&Request::Outputs) {
                if let Some(v) = r.data.and_then(|d| serde_json::from_value::<Vec<String>>(d).ok()) {
                    let _ = tx.send(Msg::Outputs(v));
                    ctx.request_repaint();
                }
            }
        });
        app
    }

    /// Re-read the wallpaper folder and start loading thumbnails.
    fn rescan(&mut self, ctx: &egui::Context) {
        self.gen += 1;
        self.files = config::list_images(&self.cfg.dir_path());
        self.thumbs = vec![None; self.files.len()];
        self.status = if self.files.is_empty() {
            format!("No images found in {}", self.cfg.dir_path().display())
        } else {
            format!("{} wallpapers", self.files.len())
        };

        let queue: Arc<Mutex<VecDeque<(usize, PathBuf)>>> =
            Arc::new(Mutex::new(self.files.iter().cloned().enumerate().collect()));
        for _ in 0..3 {
            let (queue, tx, ctx, gen) = (queue.clone(), self.tx.clone(), ctx.clone(), self.gen);
            std::thread::spawn(move || loop {
                let job = queue.lock().ok().and_then(|mut q| q.pop_front());
                let Some((idx, path)) = job else { break };
                if let Some(img) = load_thumb(&path) {
                    if tx.send(Msg::Thumb { gen, idx, img }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
    }

    fn run(&mut self, ctx: &egui::Context, req: Request) {
        self.busy = true;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = match ipc::send(&req) {
                Ok(r) if r.ok => Ok(r.msg),
                Ok(r) => Err(r.msg),
                Err(e) => Err(format!("{e:#}")),
            };
            let _ = tx.send(Msg::Done(r));
            ctx.request_repaint();
        });
    }

    fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Thumb { gen, idx, img } if gen == self.gen && idx < self.thumbs.len() => {
                    self.thumbs[idx] = Some(ctx.load_texture(format!("t{idx}"), img, TextureOptions::LINEAR));
                }
                Msg::Thumb { .. } => {}
                Msg::Outputs(v) => self.outputs = v,
                Msg::Done(r) => {
                    self.busy = false;
                    match r {
                        Ok(path) => {
                            if !path.is_empty() && Path::new(&path).is_file() {
                                self.current = Some(PathBuf::from(&path));
                                self.status = format!(
                                    "Set {}",
                                    Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                                );
                            } else if !path.is_empty() {
                                self.status = path;
                            }
                        }
                        Err(e) => self.status = format!("Error: {e}"),
                    }
                }
            }
        }
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.heading("Settings");
        ui.add_space(8.0);

        ui.label("Wallpaper folder");
        ui.text_edit_singleline(&mut self.cfg.dir);
        ui.add_space(8.0);

        ui.label("Transition");
        egui::ComboBox::from_id_salt("tr").selected_text(self.cfg.transition.label()).show_ui(ui, |ui| {
            for t in Transition::ALL {
                ui.selectable_value(&mut self.cfg.transition, t, t.label());
            }
        });
        ui.add_space(4.0);
        ui.label("Transition length (ms)");
        ui.add(egui::Slider::new(&mut self.cfg.transition_duration, 100..=3000));
        ui.add_space(8.0);

        ui.label("Change automatically every (seconds, 0 = off)");
        ui.add(egui::DragValue::new(&mut self.cfg.interval).range(0..=86400).speed(10));
        ui.add_space(4.0);
        ui.label("Order");
        egui::ComboBox::from_id_salt("ord").selected_text(self.cfg.order.label()).show_ui(ui, |ui| {
            for o in Order::ALL {
                ui.selectable_value(&mut self.cfg.order, o, o.label());
            }
        });

        ui.add_space(14.0);
        let dirty = self.cfg != self.saved_cfg;
        ui.horizontal(|ui| {
            if ui.add_enabled(dirty, egui::Button::new("Save")).clicked() {
                match self.cfg.save() {
                    Ok(()) => {
                        let folder_changed = self.cfg.dir != self.saved_cfg.dir;
                        self.saved_cfg = self.cfg.clone();
                        self.run(ctx, Request::Reload);
                        if folder_changed {
                            self.rescan(ctx);
                        }
                        self.status = "Settings saved".into();
                    }
                    Err(e) => self.status = format!("Error: {e:#}"),
                }
            }
            if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
                self.cfg = self.saved_cfg.clone();
            }
        });
        ui.add_space(14.0);
        ui.small(format!("Config file: {}", Config::path().display()));
    }

    fn grid_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let q = self.search.trim().to_lowercase();
        let visible: Vec<usize> = (0..self.files.len())
            .filter(|&i| {
                q.is_empty()
                    || self.files[i].file_name().map_or(false, |n| n.to_string_lossy().to_lowercase().contains(&q))
            })
            .collect();

        if visible.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(if self.files.is_empty() {
                    "No wallpapers found. Set your folder in Settings."
                } else {
                    "Nothing matches your search."
                });
            });
            return;
        }

        let avail = ui.available_width();
        let cols = (((avail + GAP) / (CARD_W + GAP)).floor() as usize).max(1);
        let row_h = CARD_H + LABEL_H + GAP;
        let rows = visible.len().div_ceil(cols);
        let mut clicked: Option<PathBuf> = None;

        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    for &i in visible.iter().skip(row * cols).take(cols) {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(CARD_W, CARD_H + LABEL_H), Sense::click());
                        let img_rect = egui::Rect::from_min_size(rect.min, egui::vec2(CARD_W, CARD_H));
                        let painter = ui.painter();
                        let round = Rounding::same(8.0);
                        match &self.thumbs[i] {
                            Some(tex) => {
                                egui::Image::new((tex.id(), img_rect.size())).rounding(round).paint_at(ui, img_rect);
                            }
                            None => {
                                painter.rect_filled(img_rect, round, Color32::from_gray(38));
                            }
                        }
                        let is_cur = self.current.as_ref() == Some(&self.files[i]);
                        if is_cur {
                            painter.rect_stroke(img_rect, round, Stroke::new(3.0_f32, Color32::from_rgb(120, 180, 255)));
                        } else if resp.hovered() {
                            painter.rect_stroke(img_rect, round, Stroke::new(2.0_f32, Color32::from_gray(200)));
                        }
                        let name = self.files[i].file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let mut name = name;
                        if name.chars().count() > 30 {
                            name = name.chars().take(29).collect::<String>() + "…";
                        }
                        painter.text(
                            egui::pos2(rect.center().x, rect.max.y - 2.0),
                            egui::Align2::CENTER_BOTTOM,
                            name,
                            egui::FontId::proportional(12.0),
                            if is_cur { Color32::from_rgb(120, 180, 255) } else { Color32::from_gray(190) },
                        );
                        if resp.clicked() {
                            clicked = Some(self.files[i].clone());
                        }
                    }
                });
            }
        });

        if let Some(p) = clicked {
            self.run(ctx, Request::Set { path: p.to_string_lossy().into_owned(), output: self.target.clone() });
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain(ctx);
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search wallpapers…").desired_width(260.0));
                if !self.search.is_empty() && ui.small_button("✕").clicked() {
                    self.search.clear();
                }
                ui.separator();
                if ui.button("🎲 Random").clicked() {
                    self.run(ctx, Request::Random { output: self.target.clone() });
                }
                if ui.button("◀").on_hover_text("Previous").clicked() {
                    self.run(ctx, Request::Prev { output: self.target.clone() });
                }
                if ui.button("▶").on_hover_text("Next").clicked() {
                    self.run(ctx, Request::Next { output: self.target.clone() });
                }
                if self.outputs.len() > 1 {
                    ui.separator();
                    ui.label("Monitor:");
                    egui::ComboBox::from_id_salt("mon")
                        .selected_text(self.target.clone().unwrap_or_else(|| "All".into()))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.target, None, "All");
                            for o in self.outputs.clone() {
                                ui.selectable_value(&mut self.target, Some(o.clone()), o);
                            }
                        });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.selectable_label(self.show_settings, "⚙ Settings").clicked() {
                        self.show_settings = !self.show_settings;
                    }
                });
            });
            ui.add_space(6.0);
        });

        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if self.busy {
                    ui.spinner();
                }
                ui.small(&self.status);
            });
        });

        if self.show_settings {
            egui::SidePanel::right("settings").min_width(280.0).show(ctx, |ui| self.settings_ui(ui, ctx));
        }

        egui::CentralPanel::default().show(ctx, |ui| self.grid_ui(ui, ctx));
    }
}

pub fn run() -> Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1150.0, 720.0])
            .with_min_inner_size([620.0, 420.0])
            .with_title("Wally")
            .with_app_id("dev.wally.Picker"),
        ..Default::default()
    };
    eframe::run_native("Wally", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))))
        .map_err(|e| anyhow::anyhow!("cannot open the window: {e}"))
}
