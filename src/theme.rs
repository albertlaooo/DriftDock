//! Colour themes for the shelf, labels and folder popups.

use serde::{Deserialize, Serialize};

/// Straight (non-premultiplied) RGBA.
pub type Rgba = [u8; 4];

/// The Mac-like theme: what new installs use, listed first in settings.
pub const DEFAULT: &str = "Default";
/// The classic glass look.
pub const CRYSTAL: &str = "Crystal";
pub const CUSTOM: &str = "Custom";
/// What the Default theme was called before; old configs are renamed on load.
pub const OLD_MAC_NAME: &str = "Mac Style";

/// Colours are written as "#RRGGBBAA" so the config stays readable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    /// Shelf gradient, from the side away from the screen edge...
    #[serde(with = "hex")]
    pub shelf_far: Rgba,
    /// ...to the side touching the screen edge.
    #[serde(with = "hex")]
    pub shelf_near: Rgba,
    #[serde(with = "hex")]
    pub border: Rgba,
    pub border_width: f32,
    /// Corner radius as a fraction of the icon size.
    pub radius: f32,
    #[serde(with = "hex")]
    pub separator: Rgba,
    #[serde(with = "hex")]
    pub glow: Rgba,
    /// Bubble behind labels, when "label background" is on.
    #[serde(with = "hex")]
    pub label_bg: Rgba,
    #[serde(with = "hex")]
    pub label_border: Rgba,
    /// Running-app indicator.
    #[serde(with = "hex")]
    pub indicator: Rgba,
    #[serde(with = "hex")]
    pub popup_bg: Rgba,
    #[serde(with = "hex")]
    pub popup_text: Rgba,
    #[serde(with = "hex")]
    pub popup_highlight: Rgba,
    /// Soft shadow around the shelf.
    #[serde(with = "hex")]
    pub shadow: Rgba,
    /// Shadow blur radius in pixels at 100% scaling (0 = none).
    pub shadow_size: f32,
    /// Blur whatever is behind the shelf (frosted glass), under its colours.
    pub blur: bool,
    /// Separators as a short solid line with round ends, level with the
    /// icons (the Mac's), instead of fading across the whole shelf.
    pub short_separator: bool,
}

impl Theme {
    /// Every colour with its display name, for the settings editor.
    pub fn colors_mut(&mut self) -> [(&'static str, &mut Rgba); 12] {
        [
            ("Shelf (outer)", &mut self.shelf_far),
            ("Shelf (edge)", &mut self.shelf_near),
            ("Shelf border", &mut self.border),
            ("Shelf shadow", &mut self.shadow),
            ("Separator", &mut self.separator),
            ("Hover glow", &mut self.glow),
            ("Running indicator", &mut self.indicator),
            ("Label bubble", &mut self.label_bg),
            ("Label bubble border", &mut self.label_border),
            ("Folder background", &mut self.popup_bg),
            ("Folder text", &mut self.popup_text),
            ("Folder highlight", &mut self.popup_highlight),
        ]
    }
}

pub mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    use super::Rgba;

    pub fn serialize<S: Serializer>(c: &Rgba, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("#{:02X}{:02X}{:02X}{:02X}", c[0], c[1], c[2], c[3]))
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Repr {
        Hex(String),
        List(Rgba),
    }

    /// Accepts "#RRGGBB", "#RRGGBBAA" or [r, g, b, a].
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Rgba, D::Error> {
        match Repr::deserialize(d)? {
            Repr::List(c) => Ok(c),
            Repr::Hex(s) => {
                let h = s.trim().trim_start_matches('#');
                let byte = |i: usize| {
                    h.get(i..i + 2)
                        .and_then(|b| u8::from_str_radix(b, 16).ok())
                        .ok_or_else(|| D::Error::custom(format!("bad colour \"{s}\"")))
                };
                match h.len() {
                    6 => Ok([byte(0)?, byte(2)?, byte(4)?, 255]),
                    8 => Ok([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
                    _ => Err(D::Error::custom(format!("bad colour \"{s}\", use #RRGGBBAA"))),
                }
            }
        }
    }
}

/// Crystal: the colours the Custom theme starts from.
impl Default for Theme {
    fn default() -> Self {
        crystal()
    }
}

/// The classic look: clear glass that brightens toward the screen edge, a
/// thin grey rim and a soft dark shadow.
fn crystal() -> Theme {
    Theme {
        shelf_far: [255, 255, 255, 23],
        shelf_near: [255, 255, 255, 123],
        border: [190, 190, 190, 110],
        border_width: 1.0,
        radius: 0.21,
        separator: [255, 255, 255, 235],
        glow: [255, 255, 255, 190],
        indicator: [255, 255, 255, 235],
        shadow: [0, 0, 0, 70],
        shadow_size: 10.0,
        ..glass_dark()
    }
}

/// Like the Mac's latest dock: frosted glass that blurs the wallpaper
/// behind it, a faint white wash with a slightly brighter top, a bright
/// hairline rim, very round corners, small dark dots under open apps and
/// dark label bubbles.
fn mac_style() -> Theme {
    Theme {
        shelf_far: [255, 255, 255, 74],
        shelf_near: [255, 255, 255, 64],
        border: [255, 255, 255, 135],
        border_width: 1.0,
        radius: 0.58,
        separator: [0, 0, 0, 64],
        glow: [255, 255, 255, 110],
        label_bg: [30, 30, 34, 215],
        label_border: [255, 255, 255, 36],
        indicator: [24, 24, 28, 225],
        popup_bg: [36, 36, 40, 238],
        popup_text: [245, 245, 247, 255],
        popup_highlight: [255, 255, 255, 34],
        shadow: [0, 0, 0, 40],
        shadow_size: 16.0,
        blur: true,
        short_separator: true,
    }
}

/// A pill of dark smoked glass (#1C1C1E) that blurs the wallpaper, a faint
/// bright rim, no shadow, short white separators, white running marks and
/// dark label bubbles.
fn smoked_glass() -> Theme {
    Theme {
        shelf_far: [34, 34, 38, 125],
        shelf_near: [28, 28, 30, 140],
        border: [255, 255, 255, 46],
        border_width: 1.0,
        // Clamped to half the shelf's height when drawn, so this is a pill.
        radius: 1.0,
        separator: [255, 255, 255, 56],
        glow: [255, 255, 255, 100],
        label_bg: [28, 28, 30, 225],
        label_border: [255, 255, 255, 26],
        indicator: [255, 255, 255, 215],
        popup_bg: [28, 28, 30, 240],
        popup_text: [255, 255, 255, 240],
        popup_highlight: [255, 255, 255, 26],
        shadow: [0, 0, 0, 0],
        shadow_size: 0.0,
        blur: true,
        short_separator: true,
    }
}

/// Pale see-through glass with a bright rim.
fn frosted_glass() -> Theme {
    Theme {
        shelf_far: [236, 242, 246, 125],
        shelf_near: [186, 200, 208, 100],
        border: [255, 255, 255, 185],
        border_width: 1.0,
        radius: 0.16,
        separator: [255, 255, 255, 160],
        glow: [255, 255, 255, 190],
        indicator: [255, 255, 255, 235],
        ..glass_dark()
    }
}

fn glass_dark() -> Theme {
    Theme {
        shelf_far: [255, 255, 255, 70],
        shelf_near: [18, 22, 34, 175],
        border: [255, 255, 255, 90],
        border_width: 1.0,
        radius: 0.18,
        separator: [255, 255, 255, 110],
        glow: [130, 190, 255, 170],
        label_bg: [18, 20, 28, 210],
        label_border: [255, 255, 255, 56],
        indicator: [150, 210, 255, 230],
        popup_bg: [24, 26, 34, 238],
        popup_text: [240, 242, 248, 255],
        popup_highlight: [255, 255, 255, 38],
        shadow: [0, 0, 0, 60],
        shadow_size: 8.0,
        blur: false,
        short_separator: false,
    }
}

/// Built-in themes, in the order shown in settings.
pub fn builtins() -> Vec<(&'static str, Theme)> {
    vec![
        (DEFAULT, mac_style()),
        (CRYSTAL, crystal()),
        ("Smoked Glass", smoked_glass()),
        ("Frosted Glass", frosted_glass()),
        ("Glass Dark", glass_dark()),
        (
            "Glass Light",
            Theme {
                shelf_far: [255, 255, 255, 210],
                shelf_near: [205, 212, 225, 175],
                border: [255, 255, 255, 230],
                separator: [40, 45, 60, 90],
                glow: [255, 255, 255, 200],
                label_bg: [248, 248, 250, 238],
                label_border: [0, 0, 0, 40],
                indicator: [40, 50, 70, 220],
                popup_bg: [246, 247, 250, 242],
                popup_text: [22, 24, 30, 255],
                popup_highlight: [0, 0, 0, 26],
                ..glass_dark()
            },
        ),
        (
            "Midnight Blue",
            Theme {
                shelf_far: [80, 125, 220, 150],
                shelf_near: [10, 20, 64, 205],
                border: [150, 190, 255, 130],
                separator: [170, 200, 255, 120],
                glow: [100, 170, 255, 190],
                label_bg: [12, 24, 70, 225],
                label_border: [150, 190, 255, 90],
                popup_bg: [14, 24, 62, 240],
                popup_highlight: [150, 190, 255, 45],
                ..glass_dark()
            },
        ),
        (
            "Flat Black",
            Theme {
                shelf_far: [14, 14, 16, 225],
                shelf_near: [14, 14, 16, 225],
                border: [0, 0, 0, 0],
                border_width: 0.0,
                radius: 0.1,
                shadow_size: 0.0,
                separator: [255, 255, 255, 60],
                glow: [255, 255, 255, 110],
                label_bg: [14, 14, 16, 235],
                label_border: [0, 0, 0, 0],
                popup_bg: [18, 18, 20, 245],
                ..glass_dark()
            },
        ),
        (
            "Neon",
            Theme {
                shelf_far: [40, 0, 70, 190],
                shelf_near: [6, 0, 18, 225],
                border: [255, 60, 210, 230],
                border_width: 1.5,
                separator: [0, 255, 235, 190],
                glow: [255, 60, 210, 200],
                indicator: [0, 255, 235, 230],
                label_bg: [20, 0, 36, 230],
                label_border: [255, 60, 210, 170],
                popup_bg: [16, 0, 30, 242],
                popup_highlight: [255, 60, 210, 60],
                ..glass_dark()
            },
        ),
        (
            "Invisible",
            Theme {
                shelf_far: [0, 0, 0, 0],
                shelf_near: [0, 0, 0, 0],
                border: [0, 0, 0, 0],
                border_width: 0.0,
                separator: [255, 255, 255, 90],
                shadow_size: 0.0,
                ..glass_dark()
            },
        ),
    ]
}

/// Names for the settings theme picker: built-ins, then "Custom".
pub fn names() -> Vec<&'static str> {
    let mut names: Vec<_> = builtins().into_iter().map(|(n, _)| n).collect();
    names.push(CUSTOM);
    names
}

pub fn by_name(name: &str) -> Option<Theme> {
    let name = if name.eq_ignore_ascii_case(OLD_MAC_NAME) { DEFAULT } else { name };
    builtins()
        .into_iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, t)| t)
}

pub fn resolve(name: &str, custom: &Theme) -> Theme {
    if name.eq_ignore_ascii_case(CUSTOM) {
        custom.clone()
    } else {
        by_name(name).unwrap_or_else(mac_style)
    }
}
