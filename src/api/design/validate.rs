//! Rules for design documents. They run through `validator` (custom functions)
//! when a design is received. The messages name the rule, never the value, and
//! the errors carry no parameters (the built-in validators would attach the
//! offending value, which must not end up in logs).

use std::borrow::Cow;

use validator::ValidationError;

pub const MAX_NAME_CHARS: usize = 60;
pub const MAX_TEXT_CHARS: usize = 2000;
pub const MAX_MISSING_TEXT_CHARS: usize = 40;
pub const MAX_COLOR_CHARS: usize = 40;
pub const MAX_ELEMENTS: usize = 60;
pub const MAX_IMAGE_ENTRIES: usize = 60;

/// Allowlist of bundled graphics. These are files of the client, not user
/// data: the server only stores the key and never resolves it.
pub const BUILTIN_KEYS: &[&str] = &[
    "pot",
    "spatula",
    "carrot",
    "cake",
    "leaf",
    "herb",
    "cocktail",
    "pizza",
    "wine_glass",
    "spaghetti",
    "chef_hat",
    "fork_spoon",
    "sparkle",
    "burst_left",
    "burst_right",
    "squiggle_arrow",
    "icon_person",
    "icon_mail",
    "icon_phone",
    "icon_pin",
    "icon_warning",
    "icon_person_dark",
    "icon_mail_dark",
    "icon_phone_dark",
    "icon_pin_dark",
    "icon_warning_dark",
    "icon_person_light",
    "icon_mail_light",
    "icon_phone_light",
    "icon_pin_light",
    "icon_warning_light",
];

pub fn rule(code: &'static str, message: impl Into<String>) -> ValidationError {
    ValidationError::new(code).with_message(Cow::Owned(message.into()))
}

fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Valid UTF-8 is guaranteed by `String`. No control characters (this includes
/// NUL, tab and carriage return) except `\n` where `allow_newline` is set, no
/// Unicode bidi controls.
fn check_text(s: &str, max_chars: usize, allow_newline: bool) -> Result<(), ValidationError> {
    if s.chars().count() > max_chars {
        return Err(rule(
            "too_long",
            format!("must be at most {max_chars} characters"),
        ));
    }
    for c in s.chars() {
        if is_bidi_control(c) {
            return Err(rule(
                "bidi",
                "must not contain bidirectional control characters",
            ));
        }
        if c.is_control() && !(allow_newline && c == '\n') {
            return Err(rule("control", "must not contain control characters"));
        }
    }
    Ok(())
}

/// Names of elements and images (single line).
pub fn validate_short_name(s: &str) -> Result<(), ValidationError> {
    check_text(s, MAX_NAME_CHARS, false)
}

pub fn validate_design_name(s: &str) -> Result<(), ValidationError> {
    if s.is_empty() {
        return Err(rule("empty", "must not be empty"));
    }
    check_text(s, MAX_NAME_CHARS, false)
}

/// The text of an element: opaque plain text, never interpreted by the server.
pub fn validate_text_body(s: &str) -> Result<(), ValidationError> {
    check_text(s, MAX_TEXT_CHARS, true)
}

pub fn validate_missing_text(s: &str) -> Result<(), ValidationError> {
    check_text(s, MAX_MISSING_TEXT_CHARS, false)
}

pub fn validate_version(v: u32) -> Result<(), ValidationError> {
    if v == 1 {
        Ok(())
    } else {
        Err(rule("version", "must be 1"))
    }
}

/// A finite number inside `[min, max]`. NaN and infinity never pass.
pub fn finite_range(v: f64, min: f64, max: f64) -> Result<(), ValidationError> {
    if v.is_finite() && v >= min && v <= max {
        Ok(())
    } else {
        Err(rule(
            "range",
            format!("must be a number between {min} and {max}"),
        ))
    }
}

macro_rules! range_validator {
    ($name:ident, $min:expr, $max:expr) => {
        pub fn $name(v: f64) -> Result<(), ValidationError> {
            finite_range(v, $min, $max)
        }
    };
}

range_validator!(validate_ratio, 0.3, 3.0);
range_validator!(validate_position, -100.0, 200.0);
range_validator!(validate_extent, 0.1, 300.0);
range_validator!(validate_rotation, -360.0, 360.0);
range_validator!(validate_opacity, 0.0, 1.0);
range_validator!(validate_font_size, 0.5, 60.0);
range_validator!(validate_line_height, 0.7, 3.0);
range_validator!(validate_letter_spacing, -10.0, 50.0);
range_validator!(validate_block_gap, 0.0, 5.0);
range_validator!(validate_radius, 0.0, 50.0);
range_validator!(validate_border_width, 0.0, 20.0);

pub fn validate_show_if(s: &str) -> Result<(), ValidationError> {
    let ok = !s.is_empty()
        && s.len() <= 40
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(rule("show_if", "must match ^[a-z0-9_]{1,40}$"))
    }
}

pub fn validate_color(s: &str) -> Result<(), ValidationError> {
    if is_valid_color(s) {
        Ok(())
    } else {
        Err(rule("color", "is not a valid color"))
    }
}

/// Strict CSS color check. Accepted: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`,
/// `rgb(r, g, b)`, `rgba(r, g, b, a)` and `transparent`. No character
/// whitelisting, no names, no functions like `url(`/`var(`/`calc(`: a color is
/// rendered into inline CSS by the client, so anything else could break out of
/// the declaration.
pub fn is_valid_color(s: &str) -> bool {
    if s.is_empty() || s.len() > MAX_COLOR_CHARS || !s.is_ascii() {
        return false;
    }
    if s == "transparent" {
        return true;
    }
    if let Some(hex) = s.strip_prefix('#') {
        return matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    if let Some(inner) = s.strip_prefix("rgba(").and_then(|r| r.strip_suffix(')')) {
        return rgb_components(inner, 4);
    }
    if let Some(inner) = s.strip_prefix("rgb(").and_then(|r| r.strip_suffix(')')) {
        return rgb_components(inner, 3);
    }
    false
}

/// `digits` or `digits.digits` (no sign, no exponent, no leading dot).
fn parse_plain_number(s: &str) -> Option<f64> {
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    let digits = |p: &str| !p.is_empty() && p.len() <= 10 && p.bytes().all(|b| b.is_ascii_digit());
    if !digits(int) || frac.is_some_and(|f| !digits(f)) {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn rgb_components(inner: &str, count: usize) -> bool {
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.len() != count {
        return false;
    }
    parts.iter().enumerate().all(|(i, raw)| {
        // Only plain spaces are allowed around a component.
        let part = raw.trim_matches(' ');
        match parse_plain_number(part) {
            Some(v) if i < 3 => v <= 255.0,
            Some(v) => v <= 1.0,
            None => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_valid() {
        for ok in [
            "#fff",
            "#FFFF",
            "#F8EFE1",
            "#F8EFE1cc",
            "#abc",
            "transparent",
            "rgb(0, 0, 0)",
            "rgb(255,255,255)",
            "rgb( 12 , 34 , 56 )",
            "rgb(12.5, 0, 0)",
            "rgba(10, 20, 30, 0.5)",
            "rgba(10,20,30,1)",
            "rgba(10, 20, 30, 0)",
        ] {
            assert!(is_valid_color(ok), "{ok}");
        }
    }

    #[test]
    fn colors_invalid() {
        for bad in [
            "",
            "red",
            "#ff",
            "#fffff",
            "#fffffff",
            "#ggg",
            "# fff",
            "#fff;",
            "#fff}",
            "#fff\n",
            "#fff /* c */",
            "url(http://x)",
            "var(--x)",
            "calc(1px)",
            "expression(alert(1))",
            "rgb(256, 0, 0)",
            "rgb(-1, 0, 0)",
            "rgb(0,0)",
            "rgb(0,0,0,0)",
            "rgba(0,0,0)",
            "rgba(0, 0, 0, 1.1)",
            "rgba(0,0,0,-0.1)",
            "rgb(0, 0, 0);color:red",
            "rgb(0, 0, 0)}body{x:y",
            "rgb(1e2, 0, 0)",
            "rgb(0x10, 0, 0)",
            "rgb(NaN, 0, 0)",
            "rgb(inf, 0, 0)",
            "rgb(.5, 0, 0)",
            "RGB(0,0,0)",
            "Transparent",
            "rgb(0, 0, 0) !important",
            "rgb(0,\n0,0)",
            "rgb(0,\t0,0)",
            "\u{ff03}fff",
            "#fff\u{0}",
            "rgb(0, 0, 0)\\",
            "rgb(0 0 0)",
            "rgb(0, 0, 0,)",
            "rgb(,0,0)",
            "rgb()",
            "rgba(0, 0, 0, 0.5",
            "currentcolor",
            "inherit",
        ] {
            assert!(!is_valid_color(bad), "{bad:?} must be rejected");
        }
        let too_long = format!("#{}", "f".repeat(40));
        assert!(!is_valid_color(&too_long));
        assert!(!is_valid_color(&format!(
            "rgba({}, 0, 0, 1)",
            "1".repeat(30)
        )));
    }

    #[test]
    fn text_rules() {
        assert!(
            validate_text_body("<script>alert(1)</script> **fett** {#a}{/a}\nzeile 2 ä😀").is_ok()
        );
        for bad in [
            "a\u{0}b",
            "a\u{7}b",
            "a\tb",
            "a\rb",
            "a\u{7f}b",
            "a\u{85}b",
            "a\u{202E}b",
            "a\u{2066}b",
            "a\u{2069}b",
        ] {
            assert!(validate_text_body(bad).is_err(), "{bad:?}");
            assert!(validate_short_name(bad).is_err(), "{bad:?}");
        }
        assert!(
            validate_short_name("a\nb").is_err(),
            "names are single line"
        );
        assert!(validate_short_name(&"ä".repeat(60)).is_ok());
        assert!(validate_short_name(&"ä".repeat(61)).is_err());
        assert!(validate_text_body(&"a".repeat(2000)).is_ok());
        assert!(validate_text_body(&"a".repeat(2001)).is_err());
        assert!(validate_design_name("").is_err());
        assert!(validate_missing_text(&"a".repeat(40)).is_ok());
        assert!(validate_missing_text(&"a".repeat(41)).is_err());
    }

    #[test]
    fn show_if_pattern() {
        for ok in ["a", "team_diets", "x1_y2", &"a".repeat(40)] {
            assert!(validate_show_if(ok).is_ok(), "{ok}");
        }
        for bad in ["", "A", "a-b", "a b", "{a}", "a\n", "ä", &"a".repeat(41)] {
            assert!(validate_show_if(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ranges_are_exact_and_finite() {
        assert!(validate_ratio(0.3).is_ok() && validate_ratio(3.0).is_ok());
        assert!(validate_ratio(0.29).is_err() && validate_ratio(3.01).is_err());
        assert!(validate_position(-100.0).is_ok() && validate_position(200.0).is_ok());
        assert!(validate_position(-100.01).is_err() && validate_position(200.01).is_err());
        assert!(validate_extent(0.1).is_ok() && validate_extent(300.0).is_ok());
        assert!(validate_extent(0.0).is_err() && validate_extent(300.01).is_err());
        for f in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(validate_ratio(f).is_err());
            assert!(validate_position(f).is_err());
            assert!(validate_opacity(f).is_err());
        }
    }

    #[test]
    fn builtin_allowlist() {
        assert_eq!(BUILTIN_KEYS.len(), 31);
        assert!(!BUILTIN_KEYS.contains(&"../etc/passwd"));
        assert!(!BUILTIN_KEYS.contains(&"POT"));
    }
}
