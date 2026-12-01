use super::Action;
use egui::{Color32, RichText, Ui};
use std::path::{Path, PathBuf};
use wallpaper_core::{Config, Layout};

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Library,
    Preferences,
}

pub(super) struct Editor {
    pub draft: Config,
    pub applied: Config,
    pub pending: Option<Config>,
    pub allow_retry: bool,
    pub selected: Option<PathBuf>,
    pub monitors: Vec<(String, String)>,
    monitor: Option<String>,
    tab: Tab,
    pub status: String,
    battery_threshold: u8,
}

impl Editor {
    pub fn new(config: Config, monitors: Vec<(String, String)>) -> Self {
        Self {
            selected: config.library.first().cloned(),
            monitor: monitors.first().map(|m| m.0.clone()),
            battery_threshold: config.low_battery.unwrap_or(20),
            applied: config.clone(),
            draft: config,
            pending: None,
            allow_retry: false,
            monitors,
            tab: Tab::Library,
            status: String::new(),
        }
    }

    pub fn set_monitors(&mut self, monitors: Vec<(String, String)>) {
        if !monitors
            .iter()
            .any(|(id, _)| Some(id) == self.monitor.as_ref())
        {
            self.monitor = monitors.first().map(|m| m.0.clone());
        }
        self.monitors = monitors;
    }

    pub fn add_files(&mut self, files: Vec<PathBuf>) {
        if let Some(first) = files.first() {
            self.selected = Some(first.clone());
        }
        for path in files {
            self.draft.add(path);
        }
    }

    pub fn remove_selected(&mut self) {
        if let Some(path) = self.selected.take() {
            self.draft.remove(&path);
            self.selected = self.draft.library.first().cloned();
        }
    }

    pub fn assign_selected(&mut self) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        match self.draft.layout {
            Layout::Span => self.draft.span = Some(path),
            Layout::PerMonitor => {
                if let Some(monitor) = self.monitor.as_ref() {
                    self.draft.assignments.insert(monitor.clone(), path);
                }
            }
        }
    }

    pub fn apply(&mut self) -> Option<Action> {
        if self.pending.is_some() || (self.draft == self.applied && !self.allow_retry) {
            return None;
        }
        self.status = String::new();
        self.pending = Some(self.draft.clone());
        Some(Action::Apply(self.draft.clone()))
    }

    pub fn finish_apply(&mut self, result: std::result::Result<(), String>) {
        let pending = self.pending.take();
        self.status = match result {
            Ok(()) => {
                if let Some(config) = pending {
                    self.applied = config;
                }
                "Cambios aplicados.".into()
            }
            Err(message) => format!("No se pudieron aplicar los cambios. {message}"),
        };
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        thumbnail: Option<(egui::TextureId, egui::Vec2)>,
        can_pick: bool,
        pick: &mut bool,
        actions: &mut Vec<Action>,
    ) {
        egui::TopBottomPanel::top("navigation").show(ctx, |ui| {
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Wallpaper Engine").size(18.0).strong());
                ui.separator();
                ui.selectable_value(&mut self.tab, Tab::Library, "Biblioteca");
                ui.selectable_value(&mut self.tab, Tab::Preferences, "Preferencias");
            });
            ui.add_space(4.0);
        });
        egui::TopBottomPanel::bottom("confirmation").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                let pending = self.pending.is_some();
                let changed = self.draft != self.applied;
                let button = primary(
                    ui,
                    if pending {
                        "Aplicando…"
                    } else if self.allow_retry && !changed {
                        "Reintentar fondo"
                    } else {
                        "Aplicar cambios"
                    },
                );
                if ui
                    .add_enabled((changed || self.allow_retry) && !pending, button)
                    .clicked()
                    && let Some(action) = self.apply()
                {
                    actions.push(action);
                }
                if changed && !pending {
                    ui.label("Cambios pendientes");
                }
                if !self.status.is_empty() {
                    ui.label(&self.status);
                }
            });
            ui.add_space(4.0);
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt("page").show(ui, |ui| {
                ui.add_space(12.0);
                match self.tab {
                    Tab::Library => {
                        ui.horizontal_wrapped(|ui| {
                            ui.heading("Mis fondos");
                            ui.weak(format!("{} archivos", self.draft.library.len()));
                            if ui
                                .add_enabled(can_pick, egui::Button::new("Añadir archivos…"))
                                .clicked()
                            {
                                *pick = true;
                            }
                        });
                        ui.add_space(8.0);
                        if ui.available_width() >= 650.0 {
                            ui.columns(2, |cols| {
                                self.files(&mut cols[0]);
                                self.details(&mut cols[1], thumbnail, actions);
                            });
                        } else {
                            self.files(ui);
                            ui.add_space(12.0);
                            self.details(ui, thumbnail, actions);
                        }
                    }
                    Tab::Preferences => self.preferences(ui),
                }
            });
        });
    }

    fn files(&mut self, ui: &mut Ui) {
        if self.draft.library.is_empty() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label("La biblioteca está vacía.");
                ui.weak("Añade imágenes, GIF o vídeos locales.");
            });
            return;
        }
        let row_height = 36.0;
        egui::ScrollArea::vertical()
            .id_salt("media-list")
            .max_height(ui.available_height().clamp(145.0, 420.0))
            .show_rows(ui, row_height, self.draft.library.len(), |ui, range| {
                for index in range {
                    let path = &self.draft.library[index];
                    let selected = self.selected.as_ref() == Some(path);
                    let (rect, response) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), row_height),
                        egui::Sense::click(),
                    );
                    let response = response.on_hover_text(path.display().to_string());
                    let visuals = ui.style().interact_selectable(&response, selected);
                    ui.painter().rect_filled(
                        rect,
                        5.0,
                        if selected || response.hovered() {
                            visuals.bg_fill
                        } else {
                            ui.visuals().faint_bg_color
                        },
                    );
                    let badge = egui::Rect::from_center_size(
                        egui::pos2(rect.left() + 29.0, rect.center().y),
                        egui::vec2(43.0, 22.0),
                    );
                    ui.painter()
                        .rect_filled(badge, 4.0, ui.visuals().extreme_bg_color);
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("FILE")
                        .to_uppercase();
                    ui.painter().text(
                        badge.center(),
                        egui::Align2::CENTER_CENTER,
                        ext.chars().take(5).collect::<String>(),
                        egui::FontId::monospace(11.0),
                        ui.visuals().text_color(),
                    );
                    let text = egui::pos2(badge.right() + 10.0, rect.center().y);
                    ui.painter().with_clip_rect(rect.shrink(2.0)).text(
                        text,
                        egui::Align2::LEFT_CENTER,
                        filename(path),
                        egui::FontId::proportional(14.0),
                        ui.visuals().strong_text_color(),
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            selected,
                            filename(path),
                        )
                    });
                    if response.clicked() {
                        self.selected = Some(path.clone());
                    }
                }
            });
    }

    fn details(
        &mut self,
        ui: &mut Ui,
        thumbnail: Option<(egui::TextureId, egui::Vec2)>,
        actions: &mut Vec<Action>,
    ) {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 1.0).max(0.0));
            ui.heading("Fondo seleccionado");
            if let Some(file) = self.selected.clone() {
                ui.add(egui::Label::new(RichText::new(filename(&file)).strong()).truncate())
                    .on_hover_text(file.display().to_string());
                if let Some((id, original)) = thumbnail {
                    let scale = (ui.available_width() / original.x)
                        .min(170.0 / original.y)
                        .min(1.0);
                    ui.image((id, original * scale));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Previsualizar").clicked() {
                        actions.push(Action::Preview(file.clone()));
                    }
                    if ui
                        .button("Quitar de la biblioteca")
                        .on_hover_text("Se conservará el archivo original.")
                        .clicked()
                    {
                        self.remove_selected();
                    }
                });
            } else {
                ui.weak("Selecciona un archivo para previsualizarlo o asignarlo.");
            }
            ui.separator();
            ui.heading("Pantallas");
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.draft.layout, Layout::PerMonitor, "Por monitor");
                ui.selectable_value(&mut self.draft.layout, Layout::Span, "Extendido");
            });
            if self.draft.layout == Layout::PerMonitor {
                if self.monitors.is_empty() {
                    ui.weak("Esperando un monitor conectado.");
                } else {
                    let name = self
                        .monitors
                        .iter()
                        .find(|m| Some(&m.0) == self.monitor.as_ref())
                        .map(|m| m.1.as_str())
                        .unwrap_or("Monitor");
                    egui::ComboBox::from_id_salt("monitor")
                        .width(ui.available_width().min(300.0))
                        .selected_text(name)
                        .show_ui(ui, |ui| {
                            for (id, name) in &self.monitors {
                                ui.selectable_value(&mut self.monitor, Some(id.clone()), name);
                            }
                        });
                }
            } else {
                ui.weak("Un fondo abarca todas las pantallas.");
            }
            let assigned = match self.draft.layout {
                Layout::Span => self.draft.span.as_ref(),
                Layout::PerMonitor => self
                    .monitor
                    .as_ref()
                    .and_then(|id| self.draft.assignments.get(id)),
            };
            let has_assignment = assigned.is_some();
            if let Some(file) = assigned {
                ui.add(egui::Label::new(format!("Asignado · {}", filename(file))).truncate())
                    .on_hover_text(file.display().to_string());
            } else {
                ui.weak("Sin fondo asignado");
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        self.selected.is_some()
                            && (self.draft.layout == Layout::Span || self.monitor.is_some()),
                        egui::Button::new("Usar fondo seleccionado"),
                    )
                    .clicked()
                {
                    self.assign_selected();
                }
                if ui
                    .add_enabled(has_assignment, egui::Button::new("Desasignar"))
                    .clicked()
                {
                    match self.draft.layout {
                        Layout::Span => self.draft.span = None,
                        Layout::PerMonitor => {
                            if let Some(id) = &self.monitor {
                                self.draft.assignments.remove(id);
                            }
                        }
                    }
                }
            });
        });
    }

    fn preferences(&mut self, ui: &mut Ui) {
        ui.set_max_width(660.0);
        ui.heading("Preferencias");
        ui.add_space(6.0);
        ui.strong("Reproducción");
        ui.label("Límite de fotogramas");
        ui.add(egui::Slider::new(&mut self.draft.fps, 1..=120).suffix(" FPS"));
        ui.label("Calidad de renderizado");
        ui.add(egui::Slider::new(&mut self.draft.quality, 25..=100).suffix(" %"));
        ui.separator();
        ui.strong("Ahorro de energía");
        ui.checkbox(
            &mut self.draft.pause_fullscreen,
            "Pausar al usar una aplicación a pantalla completa",
        );
        let mut use_battery = self.draft.low_battery.is_some();
        if ui
            .checkbox(&mut use_battery, "Pausar con batería baja")
            .changed()
        {
            self.draft.low_battery = use_battery.then_some(self.battery_threshold);
        }
        if let Some(value) = &mut self.draft.low_battery {
            ui.label("Nivel de batería");
            ui.add(egui::Slider::new(value, 0..=100).suffix(" %"));
            self.battery_threshold = *value;
        }
        ui.separator();
        ui.strong("Inicio de sesión");
        ui.checkbox(
            &mut self.draft.autostart,
            "Iniciar Wallpaper Engine al entrar en Windows",
        );
    }
}

fn filename(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn primary(ui: &Ui, text: &str) -> egui::Button<'static> {
    let fill = if ui.visuals().dark_mode {
        Color32::from_rgb(104, 212, 192)
    } else {
        Color32::from_rgb(11, 93, 84)
    };
    let text_color = if ui.visuals().dark_mode {
        Color32::from_rgb(16, 39, 36)
    } else {
        Color32::WHITE
    };
    egui::Button::new(RichText::new(text).color(text_color).strong()).fill(fill)
}
