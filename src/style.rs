//! Scaling the generated theme CSS for HiDPI screens and large text.
//!
//! The theme in `tdm-greeter` is a GTK CSS string with pixel lengths: font
//! sizes, padding, border radii and shadows. On a 4K laptop with a scale
//! factor of 2 those lengths are uncomfortably small, so the greeter multiplies
//! every `px` length by the configured [`crate::config::Scale`].
//!
//! Only lengths are touched: colours (`#ff2d96`, `alpha(#00f0ff, 0.85)`),
//! percentages (`100%`) and unitless numbers (`0`, `font-weight: 900`) are left
//! exactly as they are.

/// A usable scale factor: anything that is not a positive, finite number is
/// treated as 1.0 rather than producing a broken stylesheet.
fn sanitize(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// A rounded pixel length, kept as text.
///
/// Lengths round to whole pixels, but a length that is drawn at all never
/// collapses to zero: a 1px border stays visible at 0.75.
fn scaled_length(value: f64, scale: f64) -> String {
    let scaled = (value * scale).round();
    let scaled = if scaled == 0.0 && value != 0.0 {
        value.signum()
    } else {
        scaled
    };
    format!("{}", scaled as i64)
}

/// Multiply every `px` length in `css` by `scale`.
pub fn scale_css(css: &str, scale: f64) -> String {
    let scale = sanitize(scale);
    let characters: Vec<char> = css.chars().collect();
    let mut out = String::with_capacity(css.len() + css.len() / 8);
    let mut index = 0;

    while index < characters.len() {
        let character = characters[index];
        let starts_number = character.is_ascii_digit()
            || (character == '.'
                && characters
                    .get(index + 1)
                    .is_some_and(|next| next.is_ascii_digit()));
        if !starts_number {
            out.push(character);
            index += 1;
            continue;
        }

        let start = index;
        while index < characters.len()
            && (characters[index].is_ascii_digit() || characters[index] == '.')
        {
            index += 1;
        }
        let number: String = characters[start..index].iter().collect();

        // A digit that continues a word or a hex colour is not a length:
        // ".x2px" and "#a1px" are names, not sizes.
        let previous = if start == 0 {
            ' '
        } else {
            characters[start - 1]
        };
        let inside_word = previous.is_ascii_alphanumeric() || previous == '_' || previous == '#';

        if !inside_word
            && characters.get(index) == Some(&'p')
            && characters.get(index + 1) == Some(&'x')
        {
            let value = number.parse::<f64>().unwrap_or(0.0);
            out.push_str(&scaled_length(value, scale));
            out.push_str("px");
            index += 2;
        } else {
            out.push_str(&number);
        }
    }

    out
}

/// A scaled pixel size for layout code (the card width, the logo size).
pub fn scaled_px(value: f64, scale: f64) -> i32 {
    (value * sanitize(scale)).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_by_one_changes_nothing() {
        let css = ".a { font-size: 11px; padding: 6px 12px; border-radius: 0; }";
        assert_eq!(scale_css(css, 1.0), css);
    }

    #[test]
    fn multiplies_every_length_in_a_declaration() {
        assert_eq!(
            scale_css(".card { padding: 30px 38px 26px 38px; }", 1.5),
            ".card { padding: 45px 57px 39px 57px; }"
        );
        assert_eq!(
            scale_css(".title { font-size: 36px; letter-spacing: 8px; }", 2.0),
            ".title { font-size: 72px; letter-spacing: 16px; }"
        );
    }

    #[test]
    fn rounds_to_whole_pixels() {
        // 11 * 1.5 = 16.5
        assert_eq!(
            scale_css(".a { font-size: 11px; }", 1.5),
            ".a { font-size: 17px; }"
        );
        // 999 * 1.25 = 1248.75
        assert_eq!(
            scale_css("button { border-radius: 999px; }", 1.25),
            "button { border-radius: 1249px; }"
        );
    }

    #[test]
    fn keeps_thin_borders_visible_when_shrinking() {
        assert_eq!(
            scale_css(".a { border: 1px solid; }", 0.75),
            ".a { border: 1px solid; }"
        );
        assert_eq!(
            scale_css(".a { outline-offset: 2px; }", 0.75),
            ".a { outline-offset: 2px; }"
        );
    }

    #[test]
    fn leaves_colours_percentages_and_unitless_numbers_alone() {
        let css = ".a { color: #ff2d96; background: alpha(#00f0ff, 0.85); width: 100%; margin: 0; font-weight: 900; }";
        assert_eq!(scale_css(css, 2.0), css);
    }

    #[test]
    fn does_not_touch_digits_inside_names() {
        assert_eq!(
            scale_css(".x2px, #a1px { top: 2px; }", 2.0),
            ".x2px, #a1px { top: 4px; }"
        );
    }

    #[test]
    fn scales_negative_lengths() {
        assert_eq!(
            scale_css(".a { margin: -2px; }", 2.0),
            ".a { margin: -4px; }"
        );
    }

    #[test]
    fn ignores_a_nonsense_scale() {
        let css = ".a { font-size: 12px; }";
        assert_eq!(scale_css(css, f64::NAN), css);
        assert_eq!(scale_css(css, 0.0), css);
        assert_eq!(scale_css(css, -2.0), css);
    }

    #[test]
    fn scales_layout_sizes() {
        assert_eq!(scaled_px(420.0, 1.5), 630);
        assert_eq!(scaled_px(112.0, 0.75), 84);
        assert_eq!(scaled_px(420.0, f64::NAN), 420);
    }
}
