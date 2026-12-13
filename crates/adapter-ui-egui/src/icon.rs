//! Painted glyphs (`docs/ui-styleguide.md` §4): authored on a 24 grid, drawn
//! in one color, never a Unicode character.

use crate::theme;
use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

/// The grid glyphs are authored on. Glyph geometry, not a theme token.
const GRID: f32 = 24.0;
/// The stroke width on that grid. Glyph geometry, not a theme token.
const STROKE: f32 = 2.0;

/// An icon the window can draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    /// Transport: play (filled).
    Play,
    /// Transport: pause (filled).
    Pause,
    /// Copy the room code.
    Copy,
    /// A confirmation.
    Check,
    /// The composer's send button.
    Send,
    /// Leave the room.
    Leave,
    /// A file.
    File,
    /// The member list.
    Users,
    /// The host.
    Crown,
    /// A mismatch or a refused request.
    Warning,
    /// Dismiss.
    Close,
    /// Reconnecting, a disconnected member.
    Offline,
    /// A disclosure, open.
    ChevronDown,
    /// A disclosure, closed.
    ChevronRight,
    /// Insert an emoji.
    Smiley,
}

impl Glyph {
    /// Every glyph, for the styleguide example.
    pub const ALL: [Glyph; 15] = [
        Glyph::Play,
        Glyph::Pause,
        Glyph::Copy,
        Glyph::Check,
        Glyph::Send,
        Glyph::Leave,
        Glyph::File,
        Glyph::Users,
        Glyph::Crown,
        Glyph::Warning,
        Glyph::Close,
        Glyph::Offline,
        Glyph::ChevronDown,
        Glyph::ChevronRight,
        Glyph::Smiley,
    ];
}

/// How big a glyph is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSize {
    /// Beside `Small`/`Button` text.
    Sm,
    /// Beside `Body` text.
    Md,
    /// Empty states.
    Lg,
}

impl IconSize {
    /// Every size, for the styleguide example.
    pub const ALL: [IconSize; 3] = [IconSize::Sm, IconSize::Md, IconSize::Lg];

    /// The side of the square, in points.
    #[must_use]
    pub const fn points(self) -> f32 {
        match self {
            IconSize::Sm => theme::ICON_SM,
            IconSize::Md => theme::ICON_MD,
            IconSize::Lg => theme::ICON_LG,
        }
    }
}

/// A decorative glyph beside its own label: allocates space, no Response,
/// so AccessKit ignores it (§4 Accessibility).
pub fn glyph(ui: &mut egui::Ui, glyph: Glyph, size: IconSize, color: Color32) {
    let (_, rect) = ui.allocate_space(Vec2::splat(size.points()));
    paint(ui.painter(), rect, glyph, color);
}

/// A glyph as a button atom, painted in the button's current text color.
#[must_use]
pub fn atom(glyph: Glyph, size: IconSize) -> egui::Atom<'static> {
    egui::Atom::paint(Vec2::splat(size.points()), move |ui, args| {
        paint(ui.painter(), args.rect, glyph, args.fallback_text_color);
    })
}

struct Pen<'a> {
    painter: &'a Painter,
    rect: Rect,
    s: f32,
    color: Color32,
}

impl Pen<'_> {
    fn p(&self, x: f32, y: f32) -> Pos2 {
        self.rect.min + Vec2::new(x, y) * self.s
    }

    fn stroke(&self) -> Stroke {
        Stroke::new(STROKE * self.s, self.color)
    }

    fn points(&self, points: &[(f32, f32)]) -> Vec<Pos2> {
        points.iter().map(|&(x, y)| self.p(x, y)).collect()
    }

    /// An open polyline with round ends (a filled circle at each end).
    fn open(&self, points: Vec<Pos2>) {
        if let (Some(&first), Some(&last)) = (points.first(), points.last()) {
            self.painter.line(points, self.stroke());
            self.painter.circle_filled(first, self.s, self.color);
            self.painter.circle_filled(last, self.s, self.color);
        }
    }

    fn line(&self, points: &[(f32, f32)]) {
        self.open(self.points(points));
    }

    fn closed(&self, points: &[(f32, f32)]) {
        self.painter
            .add(Shape::closed_line(self.points(points), self.stroke()));
    }

    fn fill(&self, points: &[(f32, f32)]) {
        self.painter.add(Shape::convex_polygon(
            self.points(points),
            self.color,
            Stroke::NONE,
        ));
    }

    fn dot(&self, x: f32, y: f32, r: f32) {
        self.painter
            .circle_filled(self.p(x, y), r * self.s, self.color);
    }

    fn ring(&self, x: f32, y: f32, r: f32) {
        self.painter
            .circle_stroke(self.p(x, y), r * self.s, self.stroke());
    }

    /// An arc in screen coordinates (y grows down, so the top is -90 degrees).
    fn arc(&self, cx: f32, cy: f32, r: f32, from_deg: f32, to_deg: f32) {
        const SEGMENTS: u8 = 12;
        let points = (0..=SEGMENTS)
            .map(|i| {
                let t = f32::from(i) / f32::from(SEGMENTS);
                let angle = (from_deg + (to_deg - from_deg) * t).to_radians();
                self.p(cx + r * angle.cos(), cy + r * angle.sin())
            })
            .collect();
        self.open(points);
    }
}

/// Paints `glyph` into `rect` (square) in `color`.
pub fn paint(painter: &Painter, rect: Rect, glyph: Glyph, color: Color32) {
    let pen = Pen {
        painter,
        rect,
        s: rect.width() / GRID,
        color,
    };
    match glyph {
        Glyph::Play => pen.fill(&[(8.0, 5.0), (19.0, 12.0), (8.0, 19.0)]),
        Glyph::Pause => {
            pen.fill(&[(6.0, 5.0), (10.0, 5.0), (10.0, 19.0), (6.0, 19.0)]);
            pen.fill(&[(14.0, 5.0), (18.0, 5.0), (18.0, 19.0), (14.0, 19.0)]);
        }
        Glyph::Copy => {
            // A clipboard: the board, open at the top where the clip sits.
            pen.line(&[
                (9.0, 5.0),
                (6.0, 5.0),
                (6.0, 21.0),
                (18.0, 21.0),
                (18.0, 5.0),
                (15.0, 5.0),
            ]);
            pen.closed(&[(9.0, 3.0), (15.0, 3.0), (15.0, 7.0), (9.0, 7.0)]);
        }
        Glyph::Check => pen.line(&[(5.0, 12.5), (10.0, 17.5), (19.0, 7.0)]),
        Glyph::Send => {
            pen.closed(&[(4.0, 4.0), (21.0, 12.0), (4.0, 20.0), (7.0, 12.0)]);
            pen.line(&[(7.0, 12.0), (13.0, 12.0)]);
        }
        Glyph::Leave => {
            // An exit: a door frame, the door swung open with its knob, and
            // an arrow leading out.
            pen.closed(&[(3.0, 3.0), (12.0, 3.0), (12.0, 21.0), (3.0, 21.0)]);
            pen.closed(&[(3.0, 3.0), (8.0, 5.5), (8.0, 22.5), (3.0, 21.0)]);
            pen.dot(6.5, 13.0, 1.0);
            pen.line(&[(15.0, 12.0), (22.0, 12.0)]);
            pen.line(&[(19.0, 9.0), (22.0, 12.0), (19.0, 15.0)]);
        }
        Glyph::File => {
            pen.closed(&[
                (6.0, 3.0),
                (14.0, 3.0),
                (19.0, 8.0),
                (19.0, 21.0),
                (6.0, 21.0),
            ]);
            pen.line(&[(14.0, 3.0), (14.0, 8.0), (19.0, 8.0)]);
        }
        Glyph::Users => {
            pen.ring(9.0, 8.0, 3.5);
            pen.arc(9.0, 21.0, 6.5, -180.0, 0.0);
            pen.ring(17.0, 9.0, 2.5);
            pen.arc(17.0, 21.0, 4.5, -90.0, 0.0);
        }
        Glyph::Crown => {
            pen.closed(&[
                (3.0, 16.5),
                (3.0, 7.0),
                (8.0, 12.0),
                (12.0, 5.0),
                (16.0, 12.0),
                (21.0, 7.0),
                (21.0, 16.5),
            ]);
            pen.line(&[(3.0, 21.0), (21.0, 21.0)]);
        }
        Glyph::Warning => {
            pen.closed(&[(12.0, 3.0), (22.0, 20.0), (2.0, 20.0)]);
            pen.line(&[(12.0, 9.0), (12.0, 13.0)]);
            pen.dot(12.0, 16.5, 1.25);
        }
        Glyph::Close => {
            pen.line(&[(6.0, 6.0), (18.0, 18.0)]);
            pen.line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Glyph::Offline => {
            pen.arc(12.0, 19.0, 5.5, -135.0, -45.0);
            pen.arc(12.0, 19.0, 11.0, -135.0, -45.0);
            pen.dot(12.0, 19.0, 1.5);
            pen.line(&[(3.0, 3.0), (21.0, 21.0)]);
        }
        Glyph::ChevronDown => pen.line(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
        Glyph::ChevronRight => pen.line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]),
        Glyph::Smiley => {
            pen.ring(12.0, 12.0, 9.0);
            pen.dot(9.0, 10.0, 1.25);
            pen.dot(15.0, 10.0, 1.25);
            pen.arc(12.0, 12.0, 5.0, 30.0, 150.0);
        }
    }
}
