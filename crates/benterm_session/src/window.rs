//! Where a window was on the screens, and how large it was, so that it
//! opens there again.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A rectangle on the screens, in the points the window system counts,
/// from the top left corner of the main screen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// How much of a window has to be on a screen, across and down, for it
/// to stay where it was: enough to see it and take it by its top row.
const MIN_ON_SCREEN: f64 = 40.0;

impl WindowRect {
    /// Whether it is a place a window can have: of numbers, and larger
    /// than nothing.
    fn is_usable(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|n| n.is_finite())
            && self.width > 0.0
            && self.height > 0.0
    }

    /// Where the window opens, with the screens connected now at
    /// `screens`: where it was if enough of it is on one of them, else
    /// in the middle of `main`, the part of the main screen windows are
    /// put in, and no larger than it.
    pub fn fitted(self, screens: &[WindowRect], main: WindowRect) -> WindowRect {
        if screens.iter().any(|screen| self.overlaps(screen)) {
            return self;
        }
        let width = self.width.min(main.width);
        let height = self.height.min(main.height);
        WindowRect {
            x: main.x + (main.width - width) / 2.0,
            y: main.y + (main.height - height) / 2.0,
            width,
            height,
        }
    }

    fn overlaps(&self, screen: &WindowRect) -> bool {
        let across = (self.x + self.width).min(screen.x + screen.width) - self.x.max(screen.x);
        let down = (self.y + self.height).min(screen.y + screen.height) - self.y.max(screen.y);
        across >= MIN_ON_SCREEN && down >= MIN_ON_SCREEN
    }
}

/// How a window is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowState {
    #[default]
    Windowed,
    /// As large as the screen lets it, beside the menu bar and the Dock.
    Maximized,
    /// On a screen of its own.
    Fullscreen,
}

impl WindowState {
    fn is_windowed(&self) -> bool {
        *self == Self::Windowed
    }
}

/// Where a window was and how it was shown. Of a window that was
/// maximized or full screen, `bounds` is where it goes back to.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowPlace {
    #[serde(flatten)]
    pub bounds: WindowRect,
    #[serde(default, skip_serializing_if = "WindowState::is_windowed")]
    pub state: WindowState,
}

/// Reads the places of the windows. One that cannot be read, or that no
/// window can have, is dropped, and a value that is not a list is read
/// as none.
pub(crate) fn places_or_none<'de, D>(reader: D) -> Result<Vec<WindowPlace>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(reader)?;
    let Value::Array(places) = value else {
        return Ok(Vec::new());
    };
    Ok(places
        .into_iter()
        .filter_map(|place| serde_json::from_value::<WindowPlace>(place).ok())
        .filter(|place| place.bounds.is_usable())
        .collect())
}
