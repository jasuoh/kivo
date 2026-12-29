//! The theme: every colour, size, radius and duration the chrome draws with, loaded from a
//! TOML data file (`themes/default.toml`). Themes are data, never code.

use std::fmt;

use gpui::{Hsla, Rgba};
use serde::Deserialize;

/// The built-in default theme file.
pub const DEFAULT_THEME: &str = include_str!("../themes/default.toml");

/// The colours of the built-in dark theme; everything else is as in [`DEFAULT_THEME`].
const DARK_COLORS: &str = include_str!("../themes/dark.toml");

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub name: String,
    pub color: Colors,
    pub font: Fonts,
    pub size: Sizes,
    pub radius: Radii,
    pub motion: Motion,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colors {
    pub base: Rgba,
    pub ground_tint: f32,
    pub ink: Rgba,
    pub ink_2: Rgba,
    pub ink_3: Rgba,
    pub fill_hover: Rgba,
    pub fill_active: Rgba,
    pub surface_hover: Rgba,
    pub surface_active: Rgba,
    pub pinned_active: Rgba,
    pub pinned_edge: Rgba,
    pub line: Rgba,
    pub card: Rgba,
    pub overlay: Rgba,
    pub focus_ink: f32,
    pub danger: Rgba,
    pub glass_opacity: f32,
    pub glass_ink_2: Rgba,
    pub glass_ink_3: Rgba,
    pub shadow: Rgba,
    pub scrim: Rgba,
    pub space_palette: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fonts {
    pub family: String,
    pub row: f32,
    pub caption: f32,
    pub input: f32,
    pub title: f32,
    pub small: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sizes {
    pub sidebar_width: f32,
    pub sidebar_padding: f32,
    pub row_height: f32,
    pub row_gap: f32,
    pub icon_button: f32,
    pub icon: f32,
    pub favicon: f32,
    pub card_margin: f32,
    pub pinned_columns: usize,
    pub pinned_tile_height: f32,
    pub pinned_icon: f32,
    pub pinned_gap: f32,
    pub command_bar_width: f32,
    pub command_bar_top: f32,
    pub command_bar_rows: usize,
    pub focus_ring: f32,
    pub compact_edge: f32,
    pub page_bar_height: f32,
    pub page_bar_narrow: f32,
    pub title_max_chars: usize,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Radii {
    pub small: f32,
    pub row: f32,
    pub card: f32,
    pub overlay: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub space_fade_ms: u64,
    pub spinner_ms: u64,
    pub toast_ms: u64,
    pub sidebar_slide_ms: u64,
}

/// A theme file with colours only.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ColorFile {
    name: String,
    color: Colors,
}

/// A theme file that cannot be used.
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeError(pub String);

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid theme: {}", self.0)
    }
}

impl std::error::Error for ThemeError {}

impl Default for Theme {
    fn default() -> Self {
        Self::from_toml(DEFAULT_THEME).expect("the built-in theme is valid")
    }
}

impl Theme {
    /// The built-in dark theme.
    pub fn dark() -> Self {
        let ColorFile { name, color } =
            toml::from_str(DARK_COLORS).expect("the built-in dark colours are valid");
        Self {
            name,
            color,
            ..Self::default()
        }
    }

    /// Parses and validates a theme file.
    pub fn from_toml(text: &str) -> Result<Self, ThemeError> {
        let theme: Theme = toml::from_str(text).map_err(|e| ThemeError(e.to_string()))?;
        theme.validate()?;
        Ok(theme)
    }

    fn validate(&self) -> Result<(), ThemeError> {
        let c = &self.color;
        for (name, v) in [
            ("ground_tint", c.ground_tint),
            ("focus_ink", c.focus_ink),
            ("glass_opacity", c.glass_opacity),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(ThemeError(format!("color.{name} must be in 0..=1")));
            }
        }
        if c.space_palette.is_empty() {
            return Err(ThemeError("color.space_palette is empty".into()));
        }
        if let Some(bad) = c.space_palette.iter().find(|s| parse_hex(s).is_none()) {
            return Err(ThemeError(format!(
                "color.space_palette entry {bad:?} is not #rrggbb"
            )));
        }
        let s = &self.size;
        let positive = [
            ("font.row", self.font.row),
            ("font.caption", self.font.caption),
            ("font.input", self.font.input),
            ("font.title", self.font.title),
            ("font.small", self.font.small),
            ("size.sidebar_width", s.sidebar_width),
            ("size.row_height", s.row_height),
            ("size.icon_button", s.icon_button),
            ("size.icon", s.icon),
            ("size.favicon", s.favicon),
            ("size.pinned_tile_height", s.pinned_tile_height),
            ("size.pinned_icon", s.pinned_icon),
            ("size.command_bar_width", s.command_bar_width),
            ("size.compact_edge", s.compact_edge),
            ("size.page_bar_height", s.page_bar_height),
        ];
        if let Some((name, _)) = positive.iter().find(|(_, v)| !v.is_finite() || *v <= 0.0) {
            return Err(ThemeError(format!(
                "{name} must be a finite number above 0"
            )));
        }
        let r = &self.radius;
        let non_negative = [
            ("size.page_bar_narrow", s.page_bar_narrow),
            ("size.sidebar_padding", s.sidebar_padding),
            ("size.row_gap", s.row_gap),
            ("size.card_margin", s.card_margin),
            ("size.pinned_gap", s.pinned_gap),
            ("size.focus_ring", s.focus_ring),
            ("radius.small", r.small),
            ("radius.row", r.row),
            ("radius.card", r.card),
            ("radius.overlay", r.overlay),
        ];
        if let Some((name, _)) = non_negative
            .iter()
            .find(|(_, v)| !v.is_finite() || *v < 0.0)
        {
            return Err(ThemeError(format!(
                "{name} must be a finite number, 0 or more"
            )));
        }
        let m = &self.motion;
        if [
            m.space_fade_ms,
            m.spinner_ms,
            m.toast_ms,
            m.sidebar_slide_ms,
        ]
        .contains(&0)
        {
            return Err(ThemeError("motion durations must be above 0 ms".into()));
        }
        if self.font.family.trim().is_empty() {
            return Err(ThemeError("font.family is empty".into()));
        }
        if s.pinned_columns == 0 || s.command_bar_rows == 0 || s.title_max_chars == 0 {
            return Err(ThemeError(
                "size.pinned_columns, command_bar_rows and title_max_chars must be at least 1"
                    .into(),
            ));
        }
        if !(0.0..=1.0).contains(&s.command_bar_top) {
            return Err(ThemeError("size.command_bar_top must be in 0..=1".into()));
        }
        Ok(())
    }

    /// The window ground for a space colour: `base` tinted by the space colour.
    /// An invalid space colour (never produced by the model) gives the untinted base.
    pub fn ground(&self, space_color: &str) -> Hsla {
        match parse_hex(space_color) {
            Some(space) => mix(self.color.base, space, self.color.ground_tint).into(),
            None => self.color.base.into(),
        }
    }

    /// The space colour as a line or an icon: the focus ring, the space icons, the cursor.
    pub fn focus(&self, space_color: &str) -> Hsla {
        let ink = self.color.ink;
        let space = parse_hex(space_color).unwrap_or(ink);
        mix(space, ink, self.color.focus_ink).into()
    }
}

/// Parses a strict `#rrggbb` colour.
pub fn parse_hex(s: &str) -> Option<Rgba> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some(gpui::rgb(v))
}

/// Linear mix in sRGB: `t = 0` gives `a`, `t = 1` gives `b`.
pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let l = |x: f32, y: f32| x + (y - x) * t;
    Rgba {
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: l(a.a, b.a),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_theme_loads() {
        let theme = Theme::default();
        assert_eq!(theme.name, "Default light");
        assert_eq!(theme.size.sidebar_width, 240.0);
        assert_eq!(theme.color.space_palette.len(), 8);
        assert_eq!(theme.color.ink, gpui::rgb(0x1d1b24));
        assert_eq!(theme.color.fill_hover, gpui::rgba(0xffffff6b));
    }

    #[test]
    fn the_dark_theme_differs_in_its_colours_only() {
        let (light, dark) = (Theme::default(), Theme::dark());
        dark.validate().unwrap();
        assert_eq!(dark.name, "Default dark");
        assert_ne!(dark.color, light.color);
        // A new space gets the same colour in both.
        assert_eq!(dark.color.space_palette, light.color.space_palette);
        let (name, color) = (light.name.clone(), light.color.clone());
        assert_eq!(
            Theme {
                name,
                color,
                ..dark
            },
            light
        );
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let text = DEFAULT_THEME.replace("[radius]", "[radius]\nweird = 1.0");
        assert!(Theme::from_toml(&text).is_err());
    }

    #[test]
    fn bad_colours_are_rejected() {
        let text = DEFAULT_THEME.replace("ink = \"#1d1b24\"", "ink = \"red\"");
        assert!(Theme::from_toml(&text).is_err());
        let text = DEFAULT_THEME.replace("\"#4f9d8a\"", "\"#4f9d8a80\"");
        let err = Theme::from_toml(&text).unwrap_err();
        assert!(err.to_string().contains("space_palette"), "{err}");
    }

    #[test]
    fn out_of_range_values_are_rejected() {
        let text = DEFAULT_THEME.replace("ground_tint = 0.25", "ground_tint = 1.5");
        assert!(Theme::from_toml(&text).is_err());
        let text = DEFAULT_THEME.replace("sidebar_width = 240.0", "sidebar_width = 0.0");
        assert!(Theme::from_toml(&text).is_err());
    }

    #[test]
    fn non_finite_negative_and_zero_values_are_rejected() {
        for (from, to) in [
            ("row = 13.0", "row = inf"),
            ("sidebar_width = 240.0", "sidebar_width = nan"),
            ("card = 12.0", "card = -1.0"),
            ("card_margin = 8.0", "card_margin = inf"),
            ("spinner_ms = 700", "spinner_ms = 0"),
            ("sidebar_slide_ms = 180", "sidebar_slide_ms = 0"),
            ("compact_edge = 8.0", "compact_edge = 0.0"),
            ("page_bar_height = 42.0", "page_bar_height = 0.0"),
            ("family = \".SystemUIFont\"", "family = \" \""),
        ] {
            assert!(DEFAULT_THEME.contains(from), "{from}");
            let text = DEFAULT_THEME.replace(from, to);
            assert!(Theme::from_toml(&text).is_err(), "{to} was accepted");
        }
        let text = DEFAULT_THEME.replace("card_margin = 8.0", "card_margin = 0.0");
        assert!(Theme::from_toml(&text).is_ok());
    }

    #[test]
    fn ground_is_base_tinted_by_the_space() {
        let theme = Theme::default();
        let base: Hsla = theme.color.base.into();
        assert_eq!(theme.ground("not a colour"), base);
        let tinted = Rgba::from(theme.ground("#000000"));
        let expected = 0xf7 as f32 / 255.0 * 0.75;
        assert!((tinted.r - expected).abs() < 1e-3, "{tinted:?}");
    }

    /// WCAG contrast ratio of two opaque colours.
    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let luminance = |c: Rgba| {
            let linear = |v: f32| {
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_and_icons_stay_readable_on_every_ground() {
        for theme in [Theme::default(), Theme::dark()] {
            stays_readable(&theme);
        }
    }

    fn stays_readable(theme: &Theme) {
        let c = &theme.color;
        let over = |fill: Rgba, below: Rgba| mix(below, Rgba { a: 1.0, ..fill }, fill.a);
        for space in &c.space_palette {
            let ground = Rgba::from(theme.ground(space));
            let glass = |desktop| mix(gpui::rgb(desktop), ground, c.glass_opacity);
            for (seen, inks) in [
                (ground, [c.ink, c.ink_2, c.ink_3]),
                (glass(0xffffff), [c.ink, c.glass_ink_2, c.glass_ink_3]),
                (glass(0x000000), [c.ink, c.glass_ink_2, c.glass_ink_3]),
            ] {
                for ink in inks {
                    let ratio = contrast(ink, seen);
                    assert!(ratio >= 4.5, "{ink:?} on {space}: {ratio:.2}");
                }
                // The space icon beside its name and on the active switcher button (icons need
                // 3:1).
                for below in [seen, over(c.fill_active, seen)] {
                    let ratio = contrast(theme.focus(space).into(), below);
                    assert!(ratio >= 3.0, "space icon {space}: {ratio:.2}");
                }
                // The letter tile on the active pinned tile.
                let tile = over(c.surface_active, over(c.pinned_active, seen));
                let letter = contrast(c.ink, tile);
                assert!(letter >= 4.5, "letter {space}: {letter:.2}");
            }
            // The ring around the active half of a split view, on the ground.
            let ring = contrast(theme.focus(space).into(), ground);
            assert!(ring >= 3.0, "ring {space}: {ring:.2}");
        }
        for surface in [c.card, c.overlay] {
            for ink in [c.ink, c.ink_2, c.ink_3] {
                let ratio = contrast(ink, over(c.surface_active, surface));
                assert!(ratio >= 4.5, "{ink:?} on {surface:?}: {ratio:.2}");
            }
            assert!(contrast(c.danger, surface) >= 3.0);
        }
    }

    #[test]
    fn parse_hex_is_strict() {
        assert_eq!(parse_hex("#102030"), Some(gpui::rgb(0x102030)));
        assert_eq!(parse_hex("102030"), None);
        assert_eq!(parse_hex("#10203"), None);
        assert_eq!(parse_hex("#1020zz"), None);
    }
}
