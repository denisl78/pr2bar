//! Gives the page the colors and font of the GTK theme, so that pr2bar looks like the rest of the desktop,
//! and follows a change of theme or font as it happens. macOS and Windows keep the page's own colors.

use gtk::prelude::*;
use serde_json::{Map, Value, json};
use tauri::{AppHandle, Manager};

type Rgb = (f64, f64, f64);

fn hex((r, g, b): Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", (r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8)
}

/// `a` with `amount` of `b` mixed in.
fn mix(a: Rgb, b: Rgb, amount: f64) -> Rgb {
    (a.0 + (b.0 - a.0) * amount, a.1 + (b.1 - a.1) * amount, a.2 + (b.2 - a.2) * amount)
}

fn luminance((r, g, b): Rgb) -> f64 {
    let lin = |c: f64| if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The same color, darker on a light background or lighter on a dark one, until text in it can be read on `bg`.
fn readable(color: Rgb, bg: Rgb) -> Rgb {
    let toward = if luminance(bg) > 0.4 { (0.0, 0.0, 0.0) } else { (1.0, 1.0, 1.0) };
    let mut c = color;
    let mut step = 0.0;
    while contrast(c, bg) < 4.5 && step < 1.0 {
        step += 0.05;
        c = mix(color, toward, step);
    }
    c
}

/// CSS variables for the page, and the font, from the theme of pr2bar's own window.
pub fn current(app: &AppHandle) -> Option<Value> {
    let window = app.get_webview_window("main")?.gtk_window().ok()?;
    from_style(&window.style_context())
}

/// The same, from any window's style.
pub fn from_style(style: &gtk::StyleContext) -> Option<Value> {
    let color = |name: &str| style.lookup_color(name).map(|c| (c.red(), c.green(), c.blue()));
    let bg = color("theme_bg_color")?;
    let fg = color("theme_fg_color")?;
    let base = color("theme_base_color").unwrap_or(bg);
    let accent = color("theme_selected_bg_color").unwrap_or((0.04, 0.38, 0.81));
    let on_accent = color("theme_selected_fg_color").unwrap_or((1.0, 1.0, 1.0));
    let borders = color("borders").unwrap_or_else(|| mix(bg, fg, 0.25));
    let dark = luminance(bg) <= 0.4;
    // The page's own colors where the theme has none, as it shows them in light and dark.
    let error = color("error_color").unwrap_or(if dark { (1.0, 0.46, 0.41) } else { (0.76, 0.16, 0.12) });
    let warning = color("warning_color").unwrap_or(if dark { (0.95, 0.69, 0.29) } else { (0.59, 0.35, 0.04) });
    let green = if dark { (0.31, 0.81, 0.42) } else { (0.11, 0.49, 0.21) };
    let focus = readable(accent, bg);
    let vars: Map<String, Value> = [
        ("--menu", hex(bg)),
        ("--text", hex(fg)),
        ("--second", hex(mix(bg, fg, 0.66))),
        ("--faint", hex(mix(bg, fg, 0.4))),
        ("--line", hex(borders)),
        ("--hover", hex(mix(bg, fg, 0.08))),
        ("--field", hex(base)),
        ("--tab", hex(base)),
        ("--focus", hex(focus)),
        ("--on-focus", hex(if contrast(on_accent, focus) >= 3.0 { on_accent } else if dark { (0.0, 0.0, 0.0) } else { (1.0, 1.0, 1.0) })),
        ("--cut", hex(on_accent)),
        ("--ready", hex(focus)),
        ("--blocked", hex(readable(warning, bg))),
        ("--conflict", hex(readable(error, bg))),
        ("--merged", hex(readable(green, bg))),
        ("--running", hex(mix(bg, fg, 0.6))),
        ("--quiet", hex(mix(bg, fg, 0.6))),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), Value::String(v)))
    .collect();
    Some(json!({"vars": vars, "dark": dark, "font": font()}))
}

/// "Ubuntu 11" becomes `11pt "Ubuntu", sans-serif`, the size GTK's own widgets use.
fn font() -> Option<String> {
    let name = gtk::Settings::default()?.gtk_font_name()?.to_string();
    let (family, size) = name.rsplit_once(' ')?;
    let size: f64 = size.parse().ok()?;
    // Pango names a style after the family, such as "Cantarell Bold 11": the page sets its own weights.
    let family = ["Bold", "Italic", "Medium", "Light", "Regular", "Semi-Bold", "Oblique"]
        .iter()
        .fold(family.to_string(), |f, style| f.trim_end_matches(&format!(" {style}")).to_string());
    let family = family.replace('"', "");
    Some(format!("{size}pt/1.35 \"{family}\", sans-serif"))
}

/// How an app runs a script in its page.
pub type RunJs = fn(&AppHandle, &str);

/// Sends the theme to the page, as `app.theme(...)`.
pub fn send(app: &AppHandle, run_js: RunJs) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(theme) = current(&handle) {
            run_js(&handle, &format!("app.theme({theme})"));
        }
    });
}

/// Sends it again whenever the theme, the font, or the preference for dark changes.
pub fn watch(app: &AppHandle, run_js: RunJs) {
    let Some(settings) = gtk::Settings::default() else { return };
    for property in ["gtk-theme-name", "gtk-font-name", "gtk-application-prefer-dark-theme"] {
        let app = app.clone();
        settings.connect_notify_local(Some(property), move |_, _| {
            // GTK reloads the theme after telling; read it once that is done.
            let app = app.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(150), move || send(&app, run_js));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes the theme of this desktop to /tmp/pr2bar-theme.json, to look at the page in it.
    /// `cargo test -p pr2bar dump_theme -- --ignored`
    #[test]
    #[ignore]
    fn dump_theme() {
        gtk::init().unwrap();
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        let theme = from_style(&window.style_context()).unwrap();
        std::fs::write("/tmp/pr2bar-theme.json", theme.to_string()).unwrap();
    }

    #[test]
    fn colors_become_readable_but_keep_their_hue() {
        let grey = (0.83, 0.83, 0.83); // BlueMenta's background
        let accent = (0.4, 0.6, 0.8); // its selection, #6699cc
        assert!(contrast(accent, grey) < 4.5, "too light to read as it is");
        let fixed = readable(accent, grey);
        assert!(contrast(fixed, grey) >= 4.5);
        assert!(fixed.2 > fixed.0, "still blue");
        let dark_bg = (0.2, 0.2, 0.2);
        let red = (0.6, 0.1, 0.1);
        assert!(contrast(readable(red, dark_bg), dark_bg) >= 4.5, "lighter on a dark theme");
        assert_eq!(readable((0.0, 0.0, 0.0), (1.0, 1.0, 1.0)), (0.0, 0.0, 0.0), "readable already: unchanged");
        assert_eq!(hex((0.4, 0.6, 0.8)), "#6699cc");
    }
}
