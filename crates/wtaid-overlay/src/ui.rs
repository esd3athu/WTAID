//! The small drawing and window toolkit the HUD is written against.
//!
//! The overlay shows a handful of text lines, rounded rectangles and one
//! bitmap over the game. That does not justify a full UI framework, so this
//! module defines exactly the primitives the HUD needs. The HUD code works in
//! points (1/96 inch) through [`Ui`]; the Windows host turns them into
//! Direct2D calls scaled by the monitor DPI.

use std::time::Duration;

/// A colour with straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const WHITE: Self = Self::rgb(255, 255, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn gray(value: u8) -> Self {
        Self::rgb(value, value, value)
    }
}

/// A length in points along both axes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn length(self) -> f32 {
        self.length_sq().sqrt()
    }

    pub fn length_sq(self) -> f32 {
        self.x * self.x + self.y * self.y
    }
}

impl std::ops::Add for Vec2 {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y)
    }
}

impl std::ops::Mul<f32> for Vec2 {
    type Output = Self;

    fn mul(self, factor: f32) -> Self {
        Self::new(self.x * factor, self.y * factor)
    }
}

impl std::ops::AddAssign for Vec2 {
    fn add_assign(&mut self, other: Self) {
        self.x += other.x;
        self.y += other.y;
    }
}

/// A point in points, relative to the overlay's top left corner unless it is a
/// window position, which is in screen points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pos2 {
    pub x: f32,
    pub y: f32,
}

impl Pos2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
}

pub const fn pos2(x: f32, y: f32) -> Pos2 {
    Pos2 { x, y }
}

pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

impl std::ops::Add<Vec2> for Pos2 {
    type Output = Self;

    fn add(self, offset: Vec2) -> Self {
        Self {
            x: self.x + offset.x,
            y: self.y + offset.y,
        }
    }
}

impl std::ops::AddAssign<Vec2> for Pos2 {
    fn add_assign(&mut self, offset: Vec2) {
        self.x += offset.x;
        self.y += offset.y;
    }
}

impl std::ops::Sub<Pos2> for Pos2 {
    type Output = Vec2;

    fn sub(self, other: Self) -> Vec2 {
        Vec2::new(self.x - other.x, self.y - other.y)
    }
}

/// An axis aligned rectangle in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub min: Pos2,
    pub max: Pos2,
}

impl Rect {
    pub const fn from_min_size(min: Pos2, size: Vec2) -> Self {
        Self {
            min,
            max: pos2(min.x + size.x, min.y + size.y),
        }
    }

    pub fn left(&self) -> f32 {
        self.min.x
    }

    pub fn right(&self) -> f32 {
        self.max.x
    }

    pub fn top(&self) -> f32 {
        self.min.y
    }

    pub fn bottom(&self) -> f32 {
        self.max.y
    }

    pub fn width(&self) -> f32 {
        self.max.x - self.min.x
    }

    pub fn height(&self) -> f32 {
        self.max.y - self.min.y
    }
}

/// A line drawn around a rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub color: Color,
}

/// An outline drawn around text on all sides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextOutline {
    pub width: f32,
    pub colour: Color,
}

impl Stroke {
    pub fn new(width: f32, color: Color) -> Self {
        Self { width, color }
    }
}

/// Which point of the text box [`Ui::text`] anchors at the given position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    LeftTop,
    LeftCenter,
    /// The text baseline sits at the given y. Labels and values in different
    /// fonts share one baseline, so their rows line up even though the fonts
    /// have different line heights.
    LeftBaseline,
    RightBaseline,
}

impl Align {
    pub const LEFT_TOP: Self = Self::LeftTop;
    pub const LEFT_CENTER: Self = Self::LeftCenter;
    pub const LEFT_BASELINE: Self = Self::LeftBaseline;
    pub const RIGHT_BASELINE: Self = Self::RightBaseline;
}

/// The two typefaces the HUD uses: labels in the system UI font and numbers in
/// a monospace one, so digits do not jump around as values change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Family {
    Proportional,
    Monospace,
}

/// A font at a size in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub size: f32,
    pub family: Family,
}

impl Font {
    pub const fn proportional(size: f32) -> Self {
        Self {
            size,
            family: Family::Proportional,
        }
    }

    pub const fn monospace(size: f32) -> Self {
        Self {
            size,
            family: Family::Monospace,
        }
    }
}

/// A bitmap created by the platform renderer.
///
/// On Windows this owns a Direct2D bitmap; elsewhere it is a placeholder so the
/// HUD code still compiles.
#[derive(Clone, Debug)]
pub struct Image(pub(crate) Option<crate::host::platform::Bitmap>);

impl Image {
    /// An image that draws nothing; the Windows renderer uses it when a bitmap
    /// cannot be created.
    #[cfg(windows)]
    pub(crate) fn none() -> Self {
        Self(None)
    }
}

/// One frame of pointer and keyboard state, in points.
#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    pub pointer_pos: Option<Pos2>,
    pub primary_down: bool,
    pub primary_pressed: bool,
    pub primary_released: bool,
    pub secondary_clicked: bool,
    pub escape_pressed: bool,
}

/// Drawing primitives. Implemented by the Direct2D renderer.
pub trait Painter {
    /// Draw text with an outline on all sides, using one layout when the
    /// renderer supports it.
    fn shadowed_text(
        &mut self,
        pos: Pos2,
        align: Align,
        text: &str,
        font: Font,
        colour: Color,
        outline: TextOutline,
    ) {
        let width = outline.width;
        for offset in [
            vec2(-width, 0.0),
            vec2(width, 0.0),
            vec2(0.0, -width),
            vec2(0.0, width),
            vec2(-width, -width),
            vec2(width, -width),
            vec2(-width, width),
            vec2(width, width),
        ] {
            self.text(pos + offset, align, text, font, outline.colour);
        }
        self.text(pos, align, text, font, colour);
    }

    fn text(&mut self, pos: Pos2, align: Align, text: &str, font: Font, colour: Color);
    fn rect_filled(&mut self, rect: Rect, radius: f32, colour: Color);
    fn rect_stroke(&mut self, rect: Rect, radius: f32, stroke: Stroke);
    fn image(&mut self, image: &Image, rect: Rect);
    fn create_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> Image;
}

/// Window operations. Implemented by the Win32 host window.
pub trait Backend {
    fn pixels_per_point(&self) -> f32;
    fn client_size(&self) -> Vec2;
    fn outer_position(&self) -> Option<Pos2>;
    fn set_position(&mut self, position: Pos2);
    fn set_size(&mut self, size: Vec2);
    fn set_click_through(&mut self, on: bool);
    fn start_drag(&mut self);
    fn focus(&mut self);
    fn close(&mut self);
    fn request_repaint(&mut self);
    fn set_frame_interval(&mut self, interval: Duration);
}

/// The HUD's view of the window: geometry, input and drawing.
pub struct Ui<'a> {
    window: &'a mut dyn Backend,
    painter: &'a mut dyn Painter,
    input: Input,
    size: Vec2,
    ppp: f32,
}

impl<'a> Ui<'a> {
    pub fn new(window: &'a mut dyn Backend, painter: &'a mut dyn Painter, input: Input) -> Self {
        let size = window.client_size();
        let ppp = window.pixels_per_point();
        Self {
            window,
            painter,
            input,
            size,
            ppp,
        }
    }

    pub fn input(&self) -> Input {
        self.input
    }

    pub fn pixels_per_point(&self) -> f32 {
        self.ppp
    }

    /// The whole window, the coordinate space the HUD profile is written in.
    pub fn screen_rect(&self) -> Rect {
        Rect::from_min_size(Pos2::ZERO, self.size)
    }

    pub fn outer_position(&self) -> Option<Pos2> {
        self.window.outer_position()
    }

    pub fn set_position(&mut self, position: Pos2) {
        self.window.set_position(position);
    }

    pub fn set_size(&mut self, size: Vec2) {
        self.size = size;
        self.window.set_size(size);
    }

    pub fn set_click_through(&mut self, on: bool) {
        self.window.set_click_through(on);
    }

    pub fn start_drag(&mut self) {
        self.window.start_drag();
    }

    pub fn focus(&mut self) {
        self.window.focus();
    }

    pub fn close(&mut self) {
        self.window.close();
    }

    pub fn request_repaint(&mut self) {
        self.window.request_repaint();
    }

    pub fn set_frame_interval(&mut self, interval: Duration) {
        self.window.set_frame_interval(interval);
    }

    pub fn text(&mut self, pos: Pos2, align: Align, text: &str, font: Font, colour: Color) {
        self.painter.text(pos, align, text, font, colour);
    }

    pub fn shadowed_text(
        &mut self,
        pos: Pos2,
        align: Align,
        text: &str,
        font: Font,
        colour: Color,
        outline: TextOutline,
    ) {
        self.painter
            .shadowed_text(pos, align, text, font, colour, outline);
    }

    pub fn rect_filled(&mut self, rect: Rect, radius: f32, colour: Color) {
        self.painter.rect_filled(rect, radius, colour);
    }

    pub fn rect_stroke(&mut self, rect: Rect, radius: f32, stroke: Stroke) {
        self.painter.rect_stroke(rect, radius, stroke);
    }

    pub fn image(&mut self, image: &Image, rect: Rect) {
        self.painter.image(image, rect);
    }

    pub fn create_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> Image {
        self.painter.create_image(width, height, rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_and_vectors_add_up() {
        let corner = pos2(10.0, 20.0);
        let moved = corner + vec2(5.0, -5.0);
        assert_eq!(moved, pos2(15.0, 15.0));
        assert_eq!((moved - corner).length(), 5.0 * 2.0_f32.sqrt());
    }

    #[test]
    fn rectangles_report_their_edges() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(100.0, 50.0));
        assert_eq!(rect.right(), 110.0);
        assert_eq!(rect.bottom(), 70.0);
        assert_eq!(rect.width(), 100.0);
        assert_eq!(rect.height(), 50.0);
    }
}
