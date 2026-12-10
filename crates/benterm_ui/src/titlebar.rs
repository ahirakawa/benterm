//! The parts of the window's top row that move the window, as the
//! standard title bar does.

use std::rc::Rc;

use benterm_layout::titlebar::{Press, TITLEBAR_HEIGHT, WindowDrag};
use gpui::{
    AnyElement, App, Context, Global, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Styled, Window, div, px,
};

use crate::BentermWindow;

/// What the empty parts of the top row ask of the window: to move with
/// the mouse, and to do what a double click on the title bar does. The
/// app asks the window itself; a test can set its own as the global.
#[derive(Clone)]
pub struct TitlebarCalls {
    start_move: Rc<dyn Fn(&mut Window)>,
    double_click: Rc<dyn Fn(&mut Window)>,
}

impl TitlebarCalls {
    pub fn new(
        start_move: impl Fn(&mut Window) + 'static,
        double_click: impl Fn(&mut Window) + 'static,
    ) -> Self {
        Self {
            start_move: Rc::new(start_move),
            double_click: Rc::new(double_click),
        }
    }
}

impl Global for TitlebarCalls {}

impl TitlebarCalls {
    /// The calls set for the app, or else the window's own.
    fn of(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_else(|| {
            Self::new(
                |window| window.start_window_move(),
                |window| window.titlebar_double_click(),
            )
        })
    }
}

impl BentermWindow {
    /// The window's top row, where the title bar was, as wide as the
    /// window: what is drawn over it and does not keep the mouse to itself
    /// is an empty part of it, which moves the window. A full-screen
    /// window has no title bar, and no row.
    pub(crate) fn top_row(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if window.is_fullscreen() {
            return None;
        }
        let row = div()
            .id("top-row")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(TITLEBAR_HEIGHT));
        Some(window_drag_area(row, |this: &mut Self| &mut this.window_drag, cx).into_any_element())
    }
}

/// Makes `element` an empty part of the title bar: dragging it moves the
/// window, and a double click on it does what one on the standard title
/// bar does. `drag` finds the press it follows in the view. A control in
/// `element`, or over it, keeps its presses from it by blocking the mouse
/// to what is behind it.
pub(crate) fn window_drag_area<V: 'static, E: InteractiveElement>(
    element: E,
    drag: fn(&mut V) -> &mut WindowDrag,
    cx: &mut Context<V>,
) -> E {
    element
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if drag(this).press(event.click_count) == Press::DoubleClick {
                    (TitlebarCalls::of(cx).double_click)(window);
                }
            }),
        )
        .on_mouse_move(
            cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                if drag(this).moved(event.pressed_button == Some(MouseButton::Left)) {
                    (TitlebarCalls::of(cx).start_move)(window);
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _: &MouseUpEvent, _, _| drag(this).release()),
        )
        .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, _, _| drag(this).release()))
}
