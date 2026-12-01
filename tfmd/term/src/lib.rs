// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The terminal core of tfmd (terminal design, section 3a and 4 stage 1).
//!
//! A pure library: no terminal I/O, no global state, no clock of its own.
//!
//! * [`Buffer`] - a grid of cells, each one grapheme cluster and a [`Style`]; wide characters
//!   take two cells, combining marks none; clip regions and save-under for pop-ups; control
//!   characters shown as placeholders.
//! * [`Renderer`] - a shadow of what the terminal shows; [`Renderer::render`] appends the
//!   fewest ANSI / VT bytes that make it match a buffer, and counts them ([`Frame`]).
//! * [`Role`], [`Style`], [`Theme`], [`ColorLevel`] - styles by named role, resolved to mono,
//!   8, 256 or true colour; escape codes exist only inside the renderer.
//! * [`KeyDecoder`], [`Event`] - input bytes to named keys, mouse reports (SGR 1006), bracketed
//!   paste as one event, and a lone `Esc` told from a sequence by the caller's timeout.

pub mod buffer;
pub mod keys;
pub mod render;
pub mod style;

pub use buffer::{Buffer, Cell, Rect, Saved};
pub use keys::{mods, Button, Code, Event, Key, KeyDecoder, Mouse, MouseKind};
pub use render::{naive_full_redraw, Caps, Frame, Renderer, Setup};
pub use style::{attr, Color, ColorLevel, Look, Resolved, Role, Style, Theme};
