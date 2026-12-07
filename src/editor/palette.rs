use crate::{
    library::Settings,
    native::{self, Id},
};

type Rgb = [u8; 3];

pub(super) unsafe fn color(settings: &Settings, key: &str) -> Id {
    let system = settings.theme == "system";
    if system
        && settings.theme_colors.background.is_none()
        && settings.theme_colors.text.is_none()
        && settings.theme_colors.accent.is_none()
        && settings.accent.eq_ignore_ascii_case("#82AAFF")
    {
        return match key {
            "background" => msg_send![class!(NSColor), textBackgroundColor],
            "text" => msg_send![class!(NSColor), textColor],
            _ => msg_send![class!(NSColor), controlAccentColor],
        };
    }
    let appearance = if system {
        let app: Id = msg_send![class!(NSApplication), sharedApplication];
        let effective: Id = msg_send![app, effectiveAppearance];
        let name: Id = msg_send![effective, name];
        if native::string(name).contains("Dark") {
            "dark"
        } else {
            "light"
        }
    } else {
        settings.theme.as_str()
    };
    let (background, text, accent) = colors(settings, appearance);
    let [red, green, blue] = match key {
        "background" => background,
        "text" => text,
        _ => accent,
    }
    .map(|channel| f64::from(channel) / 255.0);
    msg_send![class!(NSColor), colorWithSRGBRed: red green: green blue: blue alpha: 1.0_f64]
}

fn colors(settings: &Settings, appearance: &str) -> (Rgb, Rgb, Rgb) {
    let (base_background, base_text, base_accent) = match appearance {
        "light" => ([255, 255, 255], [35, 43, 60], [36, 85, 163]),
        "paper" => ([255, 249, 237], [56, 44, 36], [129, 68, 31]),
        "pine" => ([25, 40, 34], [229, 239, 231], [143, 216, 169]),
        "midnight" => ([27, 33, 55], [233, 237, 255], [194, 177, 255]),
        _ => ([28, 31, 38], [212, 216, 224], [130, 170, 255]),
    };
    let custom = &settings.theme_colors;
    let background = custom
        .background
        .as_deref()
        .and_then(rgb)
        .unwrap_or(base_background);
    let requested_text = custom.text.as_deref().and_then(rgb).unwrap_or(base_text);
    let accent_override =
        (!settings.accent.eq_ignore_ascii_case("#82AAFF")).then_some(settings.accent.as_str());
    let requested_accent = custom
        .accent
        .as_deref()
        .or(accent_override)
        .and_then(rgb)
        .unwrap_or(base_accent);
    (
        background,
        readable(requested_text, background),
        readable(requested_accent, background),
    )
}

fn rgb(hex: &str) -> Option<Rgb> {
    if hex.len() != 7 {
        return None;
    }
    let color = u32::from_str_radix(hex.strip_prefix('#')?, 16).ok()?;
    Some([(color >> 16) as u8, (color >> 8) as u8, color as u8])
}

fn luminance(color: Rgb) -> f64 {
    let [red, green, blue] = color.map(|component| {
        let value = f64::from(component) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    });
    red * 0.2126 + green * 0.7152 + blue * 0.0722
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable(ink: Rgb, background: Rgb) -> Rgb {
    if contrast(ink, background) >= 4.5 {
        return ink;
    }
    let (black, white) = ([0; 3], [255; 3]);
    let fallback = if contrast(black, background) > contrast(white, background) {
        black
    } else {
        white
    };
    for ratio in (1..20).map(|step| f64::from(step) / 20.0) {
        let blended = std::array::from_fn(|index| {
            (f64::from(ink[index]) * (1.0 - ratio) + f64::from(fallback[index]) * ratio).round()
                as u8
        });
        if contrast(blended, background) >= 4.5 {
            return blended;
        }
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_foregrounds_stay_readable_on_the_requested_background() {
        let mut settings = Settings::default();
        settings.theme_colors.background = Some("#eeeeee".into());
        settings.theme_colors.text = Some("#eeeeee".into());
        settings.theme_colors.accent = Some("#ffff00".into());
        let (background, text, accent) = colors(&settings, "paper");
        assert_eq!(background, [238; 3]);
        assert!(contrast(background, text) >= 4.5);
        assert!(contrast(background, accent) >= 4.5);
    }
}
