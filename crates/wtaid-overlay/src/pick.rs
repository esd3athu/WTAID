//! In-game region picker for text indicators.
//!
//! The settings window writes `pick.json`, the overlay claims it, captures the
//! game window once and shows that frozen frame full screen. The user drags a
//! rectangle around the digits, then around the label next to them; the overlay
//! calibrates the label anchor from the same frame and writes the search region
//! back into the profile. No pixel arithmetic and no guessing where the HUD is.
//!
//! The frame is the game window's client area, which is exactly the coordinate
//! space [`wtaid_ocr::capture`] uses at run time.

use std::path::Path;

use eframe::egui;
use serde::{Deserialize, Serialize};
use wtaid_config::Language;
use wtaid_glyphs::{Anchor, ValueArea};
use wtaid_hud::TextItem;
use wtaid_ocr::{Frame, Region};

/// A pending pick, written by the settings window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    /// Profile the item belongs to.
    pub profile: String,
    /// Index of the item in `Profile::texts`.
    pub index: usize,
    /// Label anchor name to calibrate.
    pub anchor: String,
}

impl Request {
    /// Read the request, removing it so it is handled once. A malformed file is
    /// removed as well, otherwise it would block every later request.
    pub fn take(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        let _ = std::fs::remove_file(path);
        serde_json::from_str(&text).ok()
    }
}

/// A rectangle in frame pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Area {
    fn from_points(a: egui::Pos2, b: egui::Pos2) -> Self {
        Self {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            width: (a.x - b.x).abs(),
            height: (a.y - b.y).abs(),
        }
    }

    fn is_enough(&self, minimum: f32) -> bool {
        self.width >= minimum && self.height >= minimum
    }
}

/// What the picker wants the overlay to do next.
pub enum Outcome {
    /// Still picking.
    Continue,
    /// The user cancelled (Esc or right-click on the first step).
    Cancel,
    /// Both rectangles are drawn; the anchor is calibrated and the search
    /// region is in frame pixels.
    Done {
        index: usize,
        search: [u32; 4],
        anchor: Anchor,
    },
}

pub struct Picker {
    language: Language,
    index: usize,
    profile: String,
    anchor_name: String,
    frame: Frame,
    texture: egui::TextureHandle,
    /// Digits rectangle, already confirmed.
    value: Option<Area>,
    /// Label rectangle, being drawn or confirmed.
    label: Option<Area>,
    /// Where the current drag started, in frame pixels.
    drag_start: Option<egui::Pos2>,
    /// Last problem, shown in the instruction bar.
    message: Option<String>,
}

impl Picker {
    /// Capture the game window and prepare the picker.
    pub fn start(
        ctx: &egui::Context,
        request: Request,
        item: &TextItem,
        language: Language,
    ) -> Result<Self, String> {
        let frame = wtaid_ocr::capture_window(wtaid_game::GAME_WINDOW_TITLE)
            .map_err(|error| format!("{}{error}", t(language, "нет кадра игры: ")))?;
        if frame.width < 16 || frame.height < 16 {
            return Err(t(language, "окно игры слишком маленькое").to_string());
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [frame.width as usize, frame.height as usize],
            &frame.rgba,
        );
        let texture = ctx.load_texture("wtaid-pick", image, egui::TextureOptions::LINEAR);
        Ok(Self {
            language,
            index: request.index,
            profile: request.profile,
            anchor_name: if request.anchor.trim().is_empty() {
                item.anchor.clone()
            } else {
                request.anchor
            },
            frame,
            texture,
            value: None,
            label: None,
            drag_start: None,
            message: None,
        })
    }

    /// Draw the frozen frame and handle one drag. `rect` is the overlay's
    /// window rectangle in egui points.
    pub fn show(&mut self, ctx: &egui::Context, rect: egui::Rect) -> Outcome {
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("wtaid-pick-layer"),
        ));
        painter.image(
            self.texture.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        painter.rect_filled(
            rect,
            egui::CornerRadius::ZERO,
            egui::Color32::from_rgba_premultiplied(0, 0, 0, 60),
        );

        let scale = egui::vec2(
            self.frame.width as f32 / rect.width().max(1.0),
            self.frame.height as f32 / rect.height().max(1.0),
        );
        let to_frame = |point: egui::Pos2| {
            egui::pos2(
                (point.x - rect.left()) * scale.x,
                (point.y - rect.top()) * scale.y,
            )
        };
        let to_screen = |area: Area| {
            egui::Rect::from_min_size(
                rect.min + egui::vec2(area.x / scale.x, area.y / scale.y),
                egui::vec2(area.width / scale.x, area.height / scale.y),
            )
        };

        let (down, released, position) = ctx.input(|input| {
            (
                input.pointer.primary_down(),
                input.pointer.primary_released(),
                input
                    .pointer
                    .interact_pos()
                    .or_else(|| input.pointer.latest_pos())
                    .map(to_frame),
            )
        });

        if let Some(position) = position {
            if down {
                if self.drag_start.is_none() {
                    self.drag_start = Some(position);
                    self.message = None;
                }
            } else if released {
                if let Some(start) = self.drag_start.take() {
                    let area = Area::from_points(start, position);
                    let minimum = if self.value.is_none() { 6.0 } else { 8.0 };
                    if area.is_enough(minimum) {
                        if self.value.is_none() {
                            self.value = Some(area);
                        } else {
                            self.label = Some(area);
                        }
                    } else {
                        self.message = Some(
                            t(self.language, "слишком маленькая область, обведи шире").to_string(),
                        );
                    }
                }
            }
        }

        // Escape cancels; right-click undoes the last step.
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            return Outcome::Cancel;
        }
        if ctx.input(|input| input.pointer.secondary_clicked()) {
            if self.label.is_some() {
                self.label = None;
            } else if self.value.is_some() {
                self.value = None;
            } else {
                return Outcome::Cancel;
            }
        }

        if let Some(area) = self.value {
            painter.rect_filled(
                to_screen(area),
                egui::CornerRadius::same(2),
                egui::Color32::from_rgba_premultiplied(30, 200, 120, 40),
            );
            painter.rect_stroke(
                to_screen(area),
                egui::CornerRadius::same(2),
                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(80, 235, 150)),
                egui::StrokeKind::Outside,
            );
        }
        if let Some(area) = self.label {
            painter.rect_filled(
                to_screen(area),
                egui::CornerRadius::same(2),
                egui::Color32::from_rgba_premultiplied(70, 160, 235, 40),
            );
            painter.rect_stroke(
                to_screen(area),
                egui::CornerRadius::same(2),
                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(110, 180, 245)),
                egui::StrokeKind::Outside,
            );
        }
        if let (Some(start), true, Some(current)) = (self.drag_start, down, position) {
            let area = Area::from_points(start, current);
            painter.rect_stroke(
                to_screen(area),
                egui::CornerRadius::same(2),
                egui::Stroke::new(1.0_f32, egui::Color32::WHITE),
                egui::StrokeKind::Outside,
            );
        }

        self.instructions(&painter, rect);

        let (Some(value), Some(label)) = (self.value, self.label) else {
            return Outcome::Continue;
        };
        match self.calibrate(value, label) {
            Ok((search, anchor)) => Outcome::Done {
                index: self.index,
                search,
                anchor,
            },
            Err(error) => {
                self.message = Some(error);
                self.label = None;
                Outcome::Continue
            }
        }
    }

    fn instructions(&self, painter: &egui::Painter, rect: egui::Rect) {
        let (title, hint) = if self.value.is_none() {
            (
                t(self.language, "Обведи цифры значения"),
                t(
                    self.language,
                    "например 36 в строке ЛТЦ. ЛКМ и тяни. Esc — отмена.",
                ),
            )
        } else {
            (
                t(self.language, "Теперь обведи подпись рядом"),
                t(
                    self.language,
                    "например ЛТЦ БКО. Она привяжет цифры к строке. ПКМ — шаг назад.",
                ),
            )
        };
        let text = format!(
            "{title}\n{hint}\n{}: {}   {}: {}",
            t(self.language, "Профиль"),
            self.profile,
            t(self.language, "якорь"),
            self.anchor_name
        );
        let width = rect.width().min(760.0) - 32.0;
        let padded = egui::Rect::from_min_size(
            rect.min + egui::vec2(16.0, 16.0),
            egui::vec2(width.max(240.0), 92.0),
        );
        painter.rect_filled(
            padded,
            egui::CornerRadius::same(8),
            egui::Color32::from_rgba_premultiplied(10, 10, 10, 220),
        );
        painter.text(
            padded.min + egui::vec2(12.0, 10.0),
            egui::Align2::LEFT_TOP,
            text,
            egui::FontId::proportional(15.0),
            egui::Color32::from_gray(240),
        );
        if let Some(message) = &self.message {
            painter.text(
                egui::pos2(padded.left() + 12.0, padded.bottom() + 6.0),
                egui::Align2::LEFT_TOP,
                message,
                egui::FontId::proportional(13.0),
                egui::Color32::from_rgb(240, 140, 120),
            );
        }
    }

    fn calibrate(&self, value: Area, label: Area) -> Result<([u32; 4], Anchor), String> {
        let frame = &self.frame;
        let clamp = |area: Area| {
            let x = area.x.clamp(0.0, frame.width as f32 - 1.0);
            let y = area.y.clamp(0.0, frame.height as f32 - 1.0);
            let width = area.width.min(frame.width as f32 - x).max(1.0);
            let height = area.height.min(frame.height as f32 - y).max(1.0);
            (
                x.round() as u32,
                y.round() as u32,
                width.round() as u32,
                height.round() as u32,
            )
        };
        let (vx, vy, vw, vh) = clamp(value);
        let (lx, ly, lw, lh) = clamp(label);
        let label_frame = crop(frame, lx, ly, lw, lh)
            .ok_or_else(|| t(self.language, "подпись не помещается в кадр").to_string())?;
        let anchor = Anchor::calibrate(
            &self.anchor_name,
            &label_frame.rgba,
            label_frame.width,
            label_frame.height,
            ValueArea {
                dx: vx as i32 - lx as i32,
                dy: vy as i32 - ly as i32,
                width: vw,
                height: vh,
            },
        )
        .map_err(|error| {
            format!(
                "{}{error}",
                t(self.language, "не удалось взять подпись как якорь: ")
            )
        })?;

        // The search band has to hold both rectangles plus slack for the rows
        // that shift when a line appears or disappears.
        let left = vx.min(lx).saturating_sub(16);
        let top = vy.min(ly).saturating_sub(40);
        let right = (vx + vw).max(lx + lw).saturating_add(16);
        let bottom = (vy + vh).max(ly + lh).saturating_add(40);
        let right = right.min(frame.width);
        let bottom = bottom.min(frame.height);
        let search = [left, top, right - left, bottom - top];
        Ok((search, anchor))
    }
}

/// Picker strings, independent of the settings-window dictionary.
fn t(language: Language, russian: &'static str) -> &'static str {
    if language == Language::Russian {
        return russian;
    }
    match russian {
        "нет кадра игры: " => "no game frame: ",
        "окно игры слишком маленькое" => "the game window is too small",
        "слишком маленькая область, обведи шире" => {
            "the area is too small; drag a larger box"
        }
        "Обведи цифры значения" => "Drag a box around the value digits",
        "например 36 в строке ЛТЦ. ЛКМ и тяни. Esc — отмена." => {
            "e.g. 36 in the flare row. Drag with the left mouse button. Esc — cancel."
        }
        "Теперь обведи подпись рядом" => "Now drag a box around the label",
        "например ЛТЦ БКО. Она привяжет цифры к строке. ПКМ — шаг назад." => {
            "e.g. ЛТЦ БКО. It anchors the digits to the row. Right-click — undo."
        }
        "Профиль" => "Profile",
        "якорь" => "anchor",
        "подпись не помещается в кадр" => {
            "the label does not fit the frame"
        }
        "не удалось взять подпись как якорь: " => {
            "cannot use the label as an anchor: "
        }
        _ => russian,
    }
}

fn crop(frame: &Frame, x: u32, y: u32, width: u32, height: u32) -> Option<Frame> {
    if width == 0 || height == 0 || x + width > frame.width || y + height > frame.height {
        return None;
    }
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for row in y..y + height {
        let start = ((row * frame.width + x) * 4) as usize;
        let end = start + width as usize * 4;
        rgba.extend_from_slice(&frame.rgba[start..end]);
    }
    Some(Frame {
        region: Region {
            x,
            y,
            width,
            height,
        },
        width,
        height,
        rgba,
    })
}
