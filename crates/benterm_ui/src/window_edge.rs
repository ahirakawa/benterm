//! The thin line around the window with `[ui] window_edge = true`. It has
//! the color of `Waiting` while a session or a bot of any workspace waits
//! for the user, and the color of `Error` while one stopped on an error,
//! which comes first. With neither it is not drawn. It stands still.
//!
//! The line is laid over the outer edge of the window, so that nothing
//! under it moves or changes size. It is thinner than the room around
//! the text of a terminal, and takes no clicks.
//!
//! What it tells and how it is shaped is decided in
//! [`benterm_layout::window_edge`].

use benterm_layout::window_edge::{self as edge, Edge, WIDTH};
use gpui::{App, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px};

use crate::BentermWindow;
use crate::session_rows::{SessionState, session_rows};
use crate::terminal_view::hsla;

impl BentermWindow {
    /// What the line tells now, of all the workspaces.
    fn edge_state(&self, cx: &App) -> Option<Edge> {
        let rows = session_rows(self.session_entries(false, cx));
        let failed = rows.iter().any(|row| row.state == SessionState::Error);
        let waiting = rows
            .iter()
            .any(|row| matches!(row.state, SessionState::Waiting(_)))
            || self
                .bots()
                .iter()
                .any(|bot| !bot.stopped && self.bot_needs_you_count(&bot.name, cx) > 0);
        Edge::of(waiting, failed)
    }

    /// The line around the window, when it has something to tell.
    pub(crate) fn window_edge(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !self.settings.window_edge() {
            return None;
        }
        let state = self.edge_state(cx)?;
        let sidebar = &self.settings.theme().sidebar;
        let color = match state {
            Edge::Waiting => sidebar.session_waiting,
            Edge::Error => sidebar.session_error,
        };
        let name = state.name();
        Some(
            div()
                .absolute()
                .inset_0()
                .debug_selector(|| "window-edge".into())
                .child(
                    div()
                        .size_full()
                        .debug_selector(move || format!("window-edge:{name}"))
                        .border(px(WIDTH))
                        .border_color(hsla(color))
                        .rounded(px(edge::radius(window.is_fullscreen()))),
                ),
        )
    }
}

/// The line drawn into a picture of a small window, without GPUI, with
/// the colors of the theme in each appearance, so that how it looks over
/// a terminal can be seen. The text of the terminal is drawn as blocks
/// where its letters would be. With `BENTERM_EDGE_PICTURES` set to a
/// directory, the pictures are written there as `edge-dark.png` and
/// `edge-light.png`.
#[cfg(test)]
mod picture {
    use benterm_config::{Appearance, Config};
    use benterm_core::Rgb;
    use benterm_layout::window_edge::{Edge, WIDTH, radius};

    use crate::theme::Theme;

    /// How many pixels a point is.
    const SCALE: f32 = 4.;
    /// The size of a window in the picture, in points.
    const WINDOW: (f32, f32) = (240., 150.);
    /// The size of a letter of the terminal, in points.
    const CELL: (f32, f32) = (7., 15.);

    /// Whether `(x, y)` is in the rounded rectangle of `size` with
    /// corners of `r`, shrunk by `inset` on each side.
    fn in_rounded(x: f32, y: f32, size: (f32, f32), r: f32, inset: f32) -> bool {
        let (w, h) = (size.0 - 2. * inset, size.1 - 2. * inset);
        let (x, y) = (x - inset, y - inset);
        if x < 0. || y < 0. || x > w || y > h {
            return false;
        }
        let r = (r - inset).max(0.);
        let cx = x.clamp(r, w - r);
        let cy = y.clamp(r, h - r);
        (x - cx).hypot(y - cy) <= r
    }

    /// What the window shows at `(x, y)` with the line of `edge`, or
    /// `None` outside the corners of the window.
    fn color_at(theme: &Theme, edge: Edge, x: f32, y: f32) -> Option<Rgb> {
        let r = radius(false);
        if !in_rounded(x, y, WINDOW, r, 0.) {
            return None;
        }
        if !in_rounded(x, y, WINDOW, r, WIDTH) {
            return Some(match edge {
                Edge::Waiting => theme.sidebar.session_waiting,
                Edge::Error => theme.sidebar.session_error,
            });
        }
        let terminal = &theme.terminal;
        let pad = Config::default().terminal.padding;
        let (tx, ty) = (x - pad, y - pad);
        let in_text = tx >= 0.
            && ty >= 0.
            && x <= WINDOW.0 - pad
            && y <= WINDOW.1 - pad
            && tx % CELL.0 < CELL.0 - 1.5
            && ty % CELL.1 > 3.
            && ty % CELL.1 < CELL.1 - 3.;
        Some(if in_text {
            terminal.foreground
        } else {
            terminal.background
        })
    }

    fn picture(theme: &Theme, under: Rgb) -> image::RgbaImage {
        let (w, h) = ((WINDOW.0 * SCALE) as u32, (WINDOW.1 * SCALE) as u32);
        let gap = 20;
        let mut image = image::RgbaImage::new(2 * w + 3 * gap, h + 2 * gap);
        for pixel in image.pixels_mut() {
            *pixel = image::Rgba([under.0, under.1, under.2, 255]);
        }
        for (at, edge) in [Edge::Waiting, Edge::Error].into_iter().enumerate() {
            for py in 0..h {
                for px in 0..w {
                    let x = (px as f32 + 0.5) / SCALE;
                    let y = (py as f32 + 0.5) / SCALE;
                    if let Some(c) = color_at(theme, edge, x, y) {
                        image.put_pixel(
                            gap + at as u32 * (w + gap) + px,
                            gap + py,
                            image::Rgba([c.0, c.1, c.2, 255]),
                        );
                    }
                }
            }
        }
        image
    }

    #[test]
    fn the_line_goes_round_the_corners_and_never_over_the_text() {
        let config = benterm_config::parse("[light]\ntheme = \"catppuccin-latte\"\n")
            .unwrap()
            .config;
        for (appearance, name, under) in [
            (Appearance::Dark, "dark", Rgb(0x60, 0x60, 0x60)),
            (Appearance::Light, "light", Rgb(0xb0, 0xb0, 0xb0)),
        ] {
            let theme = Theme::from_config(&config.for_appearance(appearance));
            for edge in [Edge::Waiting, Edge::Error] {
                let line = match edge {
                    Edge::Waiting => theme.sidebar.session_waiting,
                    Edge::Error => theme.sidebar.session_error,
                };
                // Through the middle of a corner, the line is there.
                let r = radius(false);
                let at = r - (r - WIDTH / 2.) / 2f32.sqrt();
                assert_eq!(color_at(&theme, edge, at, at), Some(line), "{name}");
                // Where the text starts, there is no line.
                let pad = Config::default().terminal.padding;
                assert_ne!(color_at(&theme, edge, pad, pad + 5.), Some(line), "{name}");
            }
            if let Some(dir) = std::env::var_os("BENTERM_EDGE_PICTURES") {
                let path = std::path::Path::new(&dir).join(format!("edge-{name}.png"));
                picture(&theme, under).save(&path).unwrap();
            }
        }
    }
}
