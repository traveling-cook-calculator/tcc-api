//! Colours and heading font of a mail, taken from the project's active schedule design.
//!
//! A design is a free canvas (positioned text, images, shapes, web fonts). None of that exists
//! in an e-mail client, and a picture of it would not be accessible. So the mail only borrows
//! the *look*: the design's background colour, its dominant accent colour and the font of its
//! largest text. Everything else (layout, legal footer, text sizes) comes from the shared mail
//! layout. Colours are only used if the result keeps the contrast WCAG 2.1 AA asks for
//! (4.5:1 for text); otherwise the default of the app is used.

use serde::{Deserialize, Serialize};

use crate::domain::design::{Design, ElementKind, Font};

const WHITE: Rgb = Rgb(255, 255, 255);
const BLACK: Rgb = Rgb(0, 0, 0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rgb(u8, u8, u8);

impl Rgb {
    /// `#rgb` or `#rrggbb`. Anything else (alpha, names, functions) is not used.
    fn parse(value: &str) -> Option<Rgb> {
        let hex = value.trim().strip_prefix('#')?;
        let digit = |c: char| c.to_digit(16).map(|d| d as u8);
        let chars: Vec<char> = hex.chars().collect();
        match chars.len() {
            3 => Some(Rgb(
                digit(chars[0])? * 17,
                digit(chars[1])? * 17,
                digit(chars[2])? * 17,
            )),
            6 => Some(Rgb(
                digit(chars[0])? * 16 + digit(chars[1])?,
                digit(chars[2])? * 16 + digit(chars[3])?,
                digit(chars[4])? * 16 + digit(chars[5])?,
            )),
            _ => None,
        }
    }

    fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }

    /// Relative luminance as defined by WCAG.
    fn luminance(self) -> f64 {
        let channel = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }

    fn contrast(self, other: Rgb) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        let (light, dark) = if a > b { (a, b) } else { (b, a) };
        (light + 0.05) / (dark + 0.05)
    }

    /// Black or white, whichever reads better on this colour. Whatever the colour is, the better
    /// of the two reaches at least 4.58:1, so 4.5:1 for text is always met (a dark grey instead
    /// of black would not guarantee this, e.g. on pure red).
    fn readable_on(self) -> Rgb {
        if self.contrast(WHITE) >= self.contrast(BLACK) {
            WHITE
        } else {
            BLACK
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailTheme {
    /// Background of the header band and the text colour on it.
    pub band_bg: String,
    pub band_text: String,
    /// Button background and its text colour.
    pub accent: String,
    pub on_accent: String,
    /// Colour of links and of the borders (links keep 4.5:1 on white).
    pub link: String,
    /// Font stack of headings.
    pub heading_font: String,
}

impl Default for MailTheme {
    /// The look of the web app: amber on white.
    fn default() -> Self {
        MailTheme {
            band_bg: "#fffbeb".into(),
            band_text: "#78350f".into(),
            accent: "#b45309".into(),
            on_accent: "#ffffff".into(),
            link: "#b45309".into(),
            heading_font: "Arial, Helvetica, sans-serif".into(),
        }
    }
}

fn font_stack(font: Font) -> &'static str {
    match font {
        Font::Inter | Font::Bebas | Font::ArchivoBlack => "Arial, Helvetica, sans-serif",
        Font::Playfair => "Georgia, 'Times New Roman', serif",
        Font::Pacifico | Font::Chewy | Font::Gluten => "'Trebuchet MS', Verdana, sans-serif",
    }
}

impl MailTheme {
    pub fn from_design(design: &Design) -> MailTheme {
        let mut theme = MailTheme::default();

        // header band: the design's background
        if let Some(bg) = Rgb::parse(&design.background_color) {
            theme.band_bg = bg.hex();
            theme.band_text = bg.readable_on().hex();
        }
        let band_bg = Rgb::parse(&theme.band_bg).unwrap_or(WHITE);

        // accent: the fill of the largest shape that stands out from the background
        let mut best: Option<(f64, Rgb)> = None;
        for element in design.elements.iter().filter(|e| e.visible) {
            if let ElementKind::Shape(shape) = &element.kind
                && let Some(fill) = Rgb::parse(&shape.fill)
                && fill.contrast(band_bg) >= 1.3
                && fill.contrast(WHITE) >= 1.3
            {
                let area = element.w * element.h;
                if best.is_none_or(|(a, _)| area > a) {
                    best = Some((area, fill));
                }
            }
        }
        if let Some((_, accent)) = best {
            theme.accent = accent.hex();
            theme.on_accent = accent.readable_on().hex();
            // links stay readable on the white mail: use the accent only if it is dark enough
            if accent.contrast(WHITE) >= 4.5 {
                theme.link = accent.hex();
            }
        }

        // heading font: the font of the largest text
        let mut largest: Option<(f64, Font)> = None;
        for element in design.elements.iter().filter(|e| e.visible) {
            if let ElementKind::Text(text) = &element.kind
                && largest.is_none_or(|(size, _)| text.size > size)
            {
                largest = Some((text.size, text.font));
            }
        }
        if let Some((_, font)) = largest {
            theme.heading_font = font_stack(font).into();
        }
        theme
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::design::{Element, ShapeElement};
    use uuid::Uuid;

    fn shape(fill: &str, w: f64, h: f64) -> Element {
        Element {
            id: Uuid::new_v4(),
            name: "s".into(),
            x: 0.0,
            y: 0.0,
            w,
            h,
            rotation: 0.0,
            opacity: 1.0,
            visible: true,
            show_if: None,
            kind: ElementKind::Shape(ShapeElement {
                fill: fill.into(),
                radius: 0.0,
                border_color: "#000000".into(),
                border_width: 0.0,
            }),
        }
    }

    fn design(bg: &str, elements: Vec<Element>) -> Design {
        Design {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            name: "d".into(),
            ratio: 1.4,
            background_color: bg.into(),
            background_image: None,
            elements,
            images: vec![],
        }
    }

    #[test]
    fn parses_only_plain_hex_colours() {
        assert_eq!(Rgb::parse("#fff"), Some(Rgb(255, 255, 255)));
        assert_eq!(Rgb::parse("#b45309"), Some(Rgb(180, 83, 9)));
        assert_eq!(Rgb::parse("#b4530980"), None);
        assert_eq!(Rgb::parse("red"), None);
        assert_eq!(Rgb::parse("url(x)"), None);
    }

    #[test]
    fn the_default_theme_is_accessible() {
        let t = MailTheme::default();
        let c = |a: &str, b: &str| Rgb::parse(a).unwrap().contrast(Rgb::parse(b).unwrap());
        assert!(c(&t.band_text, &t.band_bg) >= 4.5);
        assert!(c(&t.on_accent, &t.accent) >= 4.5);
        assert!(c(&t.link, "#ffffff") >= 4.5);
    }

    #[test]
    fn any_design_colour_yields_readable_text() {
        // text on the band and on buttons must reach 4.5:1 whatever colours the organiser picks
        for colour in [
            "#000000", "#ffffff", "#ff0000", "#00ff00", "#0000ff", "#ffff00", "#808080", "#ff8800",
            "#123456", "#fedcba",
        ] {
            let d = design(
                colour,
                vec![shape(colour, 10.0, 10.0), shape("#2563eb", 50.0, 50.0)],
            );
            let t = MailTheme::from_design(&d);
            let c = |a: &str, b: &str| Rgb::parse(a).unwrap().contrast(Rgb::parse(b).unwrap());
            assert!(c(&t.band_text, &t.band_bg) >= 4.5, "band on {colour}");
            assert!(c(&t.on_accent, &t.accent) >= 4.5, "button on {colour}");
            assert!(c(&t.link, "#ffffff") >= 4.5, "link on {colour}");
        }
    }

    #[test]
    fn the_largest_shape_becomes_the_accent() {
        let d = design(
            "#ffffff",
            vec![shape("#16a34a", 10.0, 10.0), shape("#1d4ed8", 100.0, 40.0)],
        );
        assert_eq!(MailTheme::from_design(&d).accent, "#1d4ed8");
    }

    #[test]
    fn a_light_accent_is_not_used_for_links() {
        let d = design("#ffffff", vec![shape("#fcd34d", 100.0, 40.0)]);
        let t = MailTheme::from_design(&d);
        assert_eq!(t.accent, "#fcd34d");
        assert_eq!(t.link, MailTheme::default().link);
    }

    #[test]
    fn an_empty_design_keeps_the_default_look() {
        let d = design("not-a-colour", vec![]);
        assert_eq!(MailTheme::from_design(&d), MailTheme::default());
    }
}
