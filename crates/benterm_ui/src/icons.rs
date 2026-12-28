//! The small icons of the sidebar and of the headers of the panes, drawn
//! as paths of our own: the kinds of the agents, the eye that opens a
//! peek, the programs in front of the panes, and the buttons that split
//! and zoom a pane. Each is drawn in one
//! color of the theme, so the shapes are what tells them apart; the
//! programs alone have a mark on a square of their own color, and the
//! marks of the sessions are in the colors the theme gives them.

use gpui::{
    AnyElement, Bounds, Hsla, IntoElement, LineCap, LineJoin, PathBuilder, PathStyle, Pixels,
    StrokeOptions, Styled, Window, canvas, fill, point, px,
};

use benterm_characters::session_mark::{Piece, SessionMark};

use crate::program_icon::ProgramIcon;
use crate::session_rows::AgentIcon;
use crate::work_state::WorkState;

/// The width of the lines of an icon.
const STROKE: f32 = 1.5;

/// Strokes the line through `points`, given in sixteenths of the icon's
/// side, closing it if `closed`.
fn stroke(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    color: Hsla,
    points: &[(f32, f32)],
    closed: bool,
) {
    let side = f32::from(bounds.size.width);
    let at = |(x, y): (f32, f32)| bounds.origin + point(px(x / 16. * side), px(y / 16. * side));
    let Some((first, rest)) = points.split_first() else {
        return;
    };
    let mut line = PathBuilder::stroke(px(STROKE));
    line.move_to(at(*first));
    for next in rest {
        line.line_to(at(*next));
    }
    if closed {
        line.close();
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, color);
    }
}

/// The lines of the icon of a kind of agent.
fn agent_lines(icon: AgentIcon) -> &'static [(&'static [(f32, f32)], bool)] {
    match icon {
        // A star of three strokes.
        AgentIcon::ClaudeCode => &[
            (&[(8., 2.), (8., 14.)], false),
            (&[(2.8, 5.), (13.2, 11.)], false),
            (&[(2.8, 11.), (13.2, 5.)], false),
        ],
        // A hexagon with a prompt in it.
        AgentIcon::Codex => &[
            (
                &[
                    (8., 1.5),
                    (13.6, 4.75),
                    (13.6, 11.25),
                    (8., 14.5),
                    (2.4, 11.25),
                    (2.4, 4.75),
                ],
                true,
            ),
            (&[(6., 6.2), (7.8, 8.), (6., 9.8)], false),
            (&[(8.8, 10.), (10.6, 10.)], false),
        ],
        // An arch.
        AgentIcon::Antigravity => &[(
            &[
                (2.2, 13.5),
                (4.6, 9.8),
                (6.2, 4.6),
                (8., 2.6),
                (9.8, 4.6),
                (11.4, 9.8),
                (13.8, 13.5),
            ],
            false,
        )],
        // A diamond.
        AgentIcon::Agent => &[(&[(8., 2.), (14., 8.), (8., 14.), (2., 8.)], true)],
        // A window with a prompt in it.
        AgentIcon::Program => &[
            (&[(2.5, 3.), (13.5, 3.), (13.5, 13.), (2.5, 13.)], true),
            (&[(5., 6.5), (7., 8.), (5., 9.5)], false),
            (&[(8.5, 10.), (11., 10.)], false),
        ],
    }
}

/// The icon of a kind of agent, `side` points wide and high.
pub(crate) fn agent(icon: AgentIcon, color: Hsla, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for (points, closed) in agent_lines(icon) {
                stroke(window, bounds, color, points, *closed);
            }
        },
    )
    .flex_none()
    .size(px(side))
}

/// The mark of a state, `side` points wide and high: a ring for idle, a
/// disc for working, a diamond for waiting, an eye for awaiting review, a
/// cross for an error and a tick for done.
pub(crate) fn state(state: WorkState, color: Hsla, side: f32) -> AnyElement {
    if state == WorkState::AwaitingReview {
        return eye(color, side).into_any_element();
    }
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| match state {
            WorkState::Idle => disc(window, bounds, color, 4.8, false),
            WorkState::Working => disc(window, bounds, color, 5.4, true),
            WorkState::Waiting => {
                let scale = f32::from(bounds.size.width) / 16.;
                let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
                let mut diamond = PathBuilder::fill();
                diamond.move_to(at(8., 1.));
                diamond.line_to(at(15., 8.));
                diamond.line_to(at(8., 15.));
                diamond.line_to(at(1., 8.));
                diamond.close();
                if let Ok(path) = diamond.build() {
                    window.paint_path(path, color);
                }
            }
            WorkState::Error => {
                stroke(window, bounds, color, &[(3., 3.), (13., 13.)], false);
                stroke(window, bounds, color, &[(13., 3.), (3., 13.)], false);
            }
            WorkState::Done => {
                let tick = [(2., 8.8), (6.2, 13.), (14., 3.8)];
                stroke(window, bounds, color, &tick, false);
            }
            WorkState::AwaitingReview => {}
        },
    )
    .flex_none()
    .size(px(side))
    .into_any_element()
}

/// A circle in the middle of the icon, `radius` sixteenths of its side.
fn disc(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla, radius: f32, filled: bool) {
    let scale = f32::from(bounds.size.width) / 16.;
    let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
    let mut circle = if filled {
        PathBuilder::fill()
    } else {
        PathBuilder::stroke(px(STROKE))
    };
    let radii = point(px(radius * scale), px(radius * scale));
    circle.move_to(at(8. - radius, 8.));
    circle.arc_to(radii, px(0.), false, true, at(8. + radius, 8.));
    circle.arc_to(radii, px(0.), false, true, at(8. - radius, 8.));
    circle.close();
    if let Ok(path) = circle.build() {
        window.paint_path(path, color);
    }
}

/// An eye, for what opens a peek and for what waits to be looked at.
pub(crate) fn eye(color: Hsla, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = f32::from(bounds.size.width) / 16.;
            let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
            let mut lids = PathBuilder::stroke(px(STROKE));
            lids.move_to(at(1.5, 8.));
            lids.curve_to(at(14.5, 8.), at(8., 0.5));
            lids.curve_to(at(1.5, 8.), at(8., 15.5));
            if let Ok(path) = lids.build() {
                window.paint_path(path, color);
            }
            let mut pupil = PathBuilder::fill();
            pupil.move_to(at(8., 5.8));
            pupil.curve_to(at(10.2, 8.), at(10.2, 5.8));
            pupil.curve_to(at(8., 10.2), at(10.2, 10.2));
            pupil.curve_to(at(5.8, 8.), at(5.8, 10.2));
            pupil.curve_to(at(8., 5.8), at(5.8, 5.8));
            pupil.close();
            if let Ok(path) = pupil.build() {
                window.paint_path(path, color);
            }
        },
    )
    .flex_none()
    .size(px(side))
}

/// A folder icon on the same 16x16 / 1.5px stroke grid.
pub(crate) fn folder(open: bool, color: Hsla, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if open {
                stroke(
                    window,
                    bounds,
                    color,
                    &[
                        (2., 12.5),
                        (2., 4.),
                        (6.2, 4.),
                        (7.6, 5.6),
                        (13.5, 5.6),
                        (13.5, 7.2),
                    ],
                    false,
                );
                stroke(
                    window,
                    bounds,
                    color,
                    &[(2., 12.5), (3.8, 7.6), (14.5, 7.6), (12.8, 12.5)],
                    true,
                );
            } else {
                stroke(
                    window,
                    bounds,
                    color,
                    &[
                        (2., 4.),
                        (6.2, 4.),
                        (7.6, 5.6),
                        (14., 5.6),
                        (14., 12.5),
                        (2., 12.5),
                    ],
                    true,
                );
            }
        },
    )
    .flex_none()
    .size(px(side))
}

/// A document icon with a folded corner on the 16x16 / 1.5px stroke grid.
pub(crate) fn file(color: Hsla, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            stroke(
                window,
                bounds,
                color,
                &[(3.5, 2.), (9.5, 2.), (12.5, 5.), (12.5, 14.), (3.5, 14.)],
                true,
            );
            stroke(
                window,
                bounds,
                color,
                &[(9.5, 2.), (9.5, 5.), (12.5, 5.)],
                false,
            );
        },
    )
    .flex_none()
    .size(px(side))
}

/// A magnifying-glass search icon on the 16x16 / 1.5px stroke grid.
pub(crate) fn search(color: Hsla, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = f32::from(bounds.size.width) / 16.;
            let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
            let mut ring = PathBuilder::stroke(px(STROKE));
            ring.move_to(at(7., 2.5));
            ring.curve_to(at(11.5, 7.), at(11.5, 2.5));
            ring.curve_to(at(7., 11.5), at(11.5, 11.5));
            ring.curve_to(at(2.5, 7.), at(2.5, 11.5));
            ring.curve_to(at(7., 2.5), at(2.5, 2.5));
            ring.close();
            if let Ok(path) = ring.build() {
                window.paint_path(path, color);
            }
            stroke(window, bounds, color, &[(10.4, 10.4), (13.8, 13.8)], false);
        },
    )
    .flex_none()
    .size(px(side))
}

/// A crisp close (`×`) icon on the 16x16 / 1.5px stroke grid.
pub(crate) fn close(color: Hsla, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            stroke(window, bounds, color, &[(4., 4.), (12., 12.)], false);
            stroke(window, bounds, color, &[(12., 4.), (4., 12.)], false);
        },
    )
    .flex_none()
    .size(px(side))
}

/// A window split in two on the 16x16 / 1.5px stroke grid: side by side,
/// or one above the other if `down`.
pub(crate) fn split(down: bool, color: Hsla, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            stroke(
                window,
                bounds,
                color,
                &[(2., 2.5), (14., 2.5), (14., 13.5), (2., 13.5)],
                true,
            );
            let line: &[(f32, f32)] = if down {
                &[(2., 8.), (14., 8.)]
            } else {
                &[(8., 2.5), (8., 13.5)]
            };
            stroke(window, bounds, color, line, false);
        },
    )
    .flex_none()
    .size(px(side))
}

/// Four corners pointing out, for what makes a pane fill its tab, on the
/// 16x16 / 1.5px stroke grid.
pub(crate) fn maximize(color: Hsla, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for corner in [
                [(2.5, 6.5), (2.5, 2.5), (6.5, 2.5)],
                [(9.5, 2.5), (13.5, 2.5), (13.5, 6.5)],
                [(13.5, 9.5), (13.5, 13.5), (9.5, 13.5)],
                [(6.5, 13.5), (2.5, 13.5), (2.5, 9.5)],
            ] {
                stroke(window, bounds, color, &corner, false);
            }
        },
    )
    .flex_none()
    .size(px(side))
}

/// Strokes a line of a mark on the square of a program's icon, with
/// round ends and corners. `build` draws the line with `at`, which
/// places a point given in sixteenths of the icon's side.
fn mark(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    color: Hsla,
    build: impl FnOnce(&mut PathBuilder, &dyn Fn(f32, f32) -> gpui::Point<Pixels>),
) {
    let side = f32::from(bounds.size.width);
    let at = |x: f32, y: f32| bounds.origin + point(px(x / 16. * side), px(y / 16. * side));
    let mut line = PathBuilder::stroke(px(STROKE)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: STROKE,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    }));
    build(&mut line, &at);
    if let Ok(path) = line.build() {
        window.paint_path(path, color);
    }
}

/// Strokes the line through `points` as [`mark`] does.
fn mark_line(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla, points: &[(f32, f32)]) {
    let Some(((x, y), rest)) = points.split_first() else {
        return;
    };
    mark(window, bounds, color, |line, at| {
        line.move_to(at(*x, *y));
        for (x, y) in rest {
            line.line_to(at(*x, *y));
        }
    });
}

/// The share of the icon's side the corners of its square are rounded by.
const PROGRAM_CORNER: f32 = 3.6 / 16.;

/// The icon of the program in front of a pane, `side` points wide and
/// high: a rounded square of color `square` with a mark of color `on` on
/// it. Claude Code is a star of three strokes, Codex and a shell a
/// prompt, Antigravity an arch, and any other program a dot. The colors
/// of the squares tell the two prompts apart.
pub(crate) fn program(icon: ProgramIcon, square: Hsla, on: Hsla, side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            window.paint_quad(fill(bounds, square).corner_radii(px(side * PROGRAM_CORNER)));
            match icon {
                ProgramIcon::ClaudeCode => {
                    mark_line(window, bounds, on, &[(8., 3.2), (8., 12.8)]);
                    mark_line(window, bounds, on, &[(3.8, 5.6), (12.2, 10.4)]);
                    mark_line(window, bounds, on, &[(3.8, 10.4), (12.2, 5.6)]);
                }
                ProgramIcon::Codex => {
                    mark_line(window, bounds, on, &[(4.4, 5.2), (7.4, 8.), (4.4, 10.8)]);
                    mark_line(window, bounds, on, &[(8.6, 11.), (11.8, 11.)]);
                }
                ProgramIcon::Antigravity => mark(window, bounds, on, |line, at| {
                    line.move_to(at(4.2, 12.4));
                    line.cubic_bezier_to(at(8., 3.8), at(6.4, 10.6), at(6.7, 3.8));
                    line.cubic_bezier_to(at(11.8, 12.4), at(9.3, 3.8), at(9.6, 10.6));
                }),
                ProgramIcon::Shell => {
                    mark_line(window, bounds, on, &[(4., 4.6), (7.6, 8.), (4., 11.4)]);
                    mark_line(window, bounds, on, &[(8.6, 11.6), (12.2, 11.6)]);
                }
                ProgramIcon::Other => {
                    let scale = f32::from(bounds.size.width) / 16.;
                    let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
                    let mut dot = PathBuilder::fill();
                    dot.move_to(at(8., 5.6));
                    dot.curve_to(at(10.4, 8.), at(10.4, 5.6));
                    dot.curve_to(at(8., 10.4), at(10.4, 10.4));
                    dot.curve_to(at(5.6, 8.), at(5.6, 10.4));
                    dot.curve_to(at(8., 5.6), at(5.6, 5.6));
                    dot.close();
                    if let Ok(path) = dot.build() {
                        window.paint_path(path, on);
                    }
                }
            }
        },
    )
    .flex_none()
    .size(px(side))
}

/// The share of the side the corners of the square of a session's mark
/// are rounded by: rounder than a program's, and never a circle, which
/// is a bot's.
const SESSION_CORNER: f32 = 4. / 16.;

/// The mark of a session, `side` points wide and high: its shape filled
/// with `color` on a square of `tint` with round corners, and its
/// pattern cut into the shape in `cut`.
pub(crate) fn session_mark(
    mark: SessionMark,
    color: Hsla,
    tint: Hsla,
    cut: Hsla,
    side: f32,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            window.paint_quad(fill(bounds, tint).corner_radii(px(side * SESSION_CORNER)));
            let scale = f32::from(bounds.size.width) / 16.;
            let at = |(x, y): (f32, f32)| bounds.origin + point(px(x * scale), px(y * scale));
            let filled = |window: &mut Window, points: &[(f32, f32)], color: Hsla| {
                let Some((first, rest)) = points.split_first() else {
                    return;
                };
                let mut shape = PathBuilder::fill();
                shape.move_to(at(*first));
                for next in rest {
                    shape.line_to(at(*next));
                }
                shape.close();
                if let Ok(path) = shape.build() {
                    window.paint_path(path, color);
                }
            };
            filled(window, &mark.shape.outline(), color);
            for piece in mark.pattern.pieces(mark.shape) {
                match piece {
                    Piece::Fill(points) => filled(window, &points, cut),
                    Piece::Line(points, closed) => {
                        let Some((first, rest)) = points.split_first() else {
                            continue;
                        };
                        let width = 1.5 * scale;
                        let mut line = PathBuilder::stroke(px(width)).with_style(
                            PathStyle::Stroke(StrokeOptions {
                                line_width: width,
                                line_cap: LineCap::Round,
                                line_join: LineJoin::Round,
                                ..Default::default()
                            }),
                        );
                        line.move_to(at(*first));
                        for next in rest {
                            line.line_to(at(*next));
                        }
                        if closed {
                            line.close();
                        }
                        if let Ok(path) = line.build() {
                            window.paint_path(path, cut);
                        }
                    }
                }
            }
        },
    )
    .flex_none()
    .size(px(side))
}
