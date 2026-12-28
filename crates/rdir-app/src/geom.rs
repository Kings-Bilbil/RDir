use std::ops::{Add, Sub};

use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows_numerics::Vector2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

    pub fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    pub fn to_d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a: self.a as f32 / 255.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

impl Pt {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn distance(self, other: Self) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }

    pub fn to_d2d(self) -> Vector2 {
        Vector2 {
            x: self.x,
            y: self.y,
        }
    }
}

impl Add for Pt {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for Pt {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Rect {
    pub const ZERO: Self = Self {
        l: 0.0,
        t: 0.0,
        r: 0.0,
        b: 0.0,
    };

    pub const fn from_min_size(l: f32, t: f32, w: f32, h: f32) -> Self {
        Self {
            l,
            t,
            r: l + w,
            b: t + h,
        }
    }

    pub const fn from_min_max(l: f32, t: f32, r: f32, b: f32) -> Self {
        Self { l, t, r, b }
    }

    pub fn from_center_size(c: Pt, w: f32, h: f32) -> Self {
        Self {
            l: c.x - w * 0.5,
            t: c.y - h * 0.5,
            r: c.x + w * 0.5,
            b: c.y + h * 0.5,
        }
    }

    pub fn width(self) -> f32 {
        (self.r - self.l).max(0.0)
    }

    pub fn height(self) -> f32 {
        (self.b - self.t).max(0.0)
    }

    pub fn center(self) -> Pt {
        Pt::new((self.l + self.r) * 0.5, (self.t + self.b) * 0.5)
    }

    pub fn contains(self, p: Pt) -> bool {
        p.x >= self.l && p.x <= self.r && p.y >= self.t && p.y <= self.b
    }

    pub fn intersects(self, other: Self) -> bool {
        self.l < other.r && self.r > other.l && self.t < other.b && self.b > other.t
    }

    pub fn intersect(self, other: Self) -> Self {
        let l = self.l.max(other.l);
        let t = self.t.max(other.t);
        let r = self.r.min(other.r).max(l);
        let b = self.b.min(other.b).max(t);
        Self { l, t, r, b }
    }

    pub fn shrink(self, m: f32) -> Self {
        self.shrink2(m, m)
    }

    pub fn shrink2(self, mx: f32, my: f32) -> Self {
        let l = self.l + mx;
        let t = self.t + my;
        let r = (self.r - mx).max(l);
        let b = (self.b - my).max(t);
        Self { l, t, r, b }
    }

    pub fn expand(self, m: f32) -> Self {
        Self {
            l: self.l - m,
            t: self.t - m,
            r: self.r + m,
            b: self.b + m,
        }
    }

    pub fn to_d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.l,
            top: self.t,
            right: self.r,
            bottom: self.b,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorKind {
    #[default]
    Default,
    Text,
    ResizeEw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextStyle {
    Body,
    BodyBold,
    Small,
    Tiny,
    Heading,
    Title,
    Mono,
}
