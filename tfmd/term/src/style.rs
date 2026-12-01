// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Styles by named role, and what each role looks like at each colour capability.
//!
//! A program says what a thing IS (`Role::Error`, `Role::Highlight`), never a colour or an escape
//! code.  A [`Theme`] says what each role looks like, and [`Theme::resolve`] turns a [`Style`]
//! into a [`Resolved`] look for the capability of the terminal ([`ColorLevel`]).  Only the
//! renderer turns a [`Resolved`] into escape sequences.

/// Attribute flags (bit set in a `u8`).
pub mod attr {
    /// Bold (bright on many terminals).
    pub const BOLD: u8 = 1;
    /// Dim.
    pub const DIM: u8 = 2;
    /// Italic.
    pub const ITALIC: u8 = 4;
    /// Underline.
    pub const UNDERLINE: u8 = 8;
    /// Reverse video.
    pub const REVERSE: u8 = 16;
}

/// What a piece of screen IS.  The set is fixed (design section 3a).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// The program's own output; the terminal's own colours.
    Normal,
    /// The selected entry, the field or button with the focus.
    Highlight,
    /// A menu bar, the body of a menu.
    Bar,
    /// A mnemonic letter.
    Hotkey,
    /// Box lines and window frames.
    Frame,
    /// An entry that cannot be chosen.
    Disabled,
    /// Something failed or was refused.
    Error,
    /// Something to take care over.
    Warning,
    /// Something that worked.
    Success,
    /// Text that cannot be changed.
    Readonly,
    /// Work in progress.
    Busy,
    /// The thing that has the keyboard, where `Highlight` is not enough.
    Focus,
}

impl Role {
    /// Every role, in table order.
    pub const ALL: [Role; 12] = [
        Role::Normal,
        Role::Highlight,
        Role::Bar,
        Role::Hotkey,
        Role::Frame,
        Role::Disabled,
        Role::Error,
        Role::Warning,
        Role::Success,
        Role::Readonly,
        Role::Busy,
        Role::Focus,
    ];

    fn index(self) -> usize {
        self as usize
    }

    /// The lower-case name of the role.
    pub fn name(self) -> &'static str {
        match self {
            Role::Normal => "normal",
            Role::Highlight => "highlight",
            Role::Bar => "bar",
            Role::Hotkey => "hotkey",
            Role::Frame => "frame",
            Role::Disabled => "disabled",
            Role::Error => "error",
            Role::Warning => "warning",
            Role::Success => "success",
            Role::Readonly => "readonly",
            Role::Busy => "busy",
            Role::Focus => "focus",
        }
    }

    /// The role of a lower-case name.
    pub fn from_name(name: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.name() == name)
    }
}

/// A role plus any extra attribute flags a program asks for on top of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Style {
    /// What the text is.
    pub role: Role,
    /// Extra [`attr`] flags added to the role's look.
    pub flags: u8,
}

impl Style {
    /// The plain style: `Role::Normal`, no extra flags.
    pub const NORMAL: Style = Style { role: Role::Normal, flags: 0 };

    /// A style of a role with no extra flags.
    pub const fn new(role: Role) -> Style {
        Style { role, flags: 0 }
    }

    /// The same style with `flag` (an [`attr`] constant) added.
    pub const fn with(self, flag: u8) -> Style {
        Style { role: self.role, flags: self.flags | flag }
    }

    /// The same style, bold.
    pub const fn bold(self) -> Style {
        self.with(attr::BOLD)
    }

    /// The same style, underlined.
    pub const fn underline(self) -> Style {
        self.with(attr::UNDERLINE)
    }

    /// The same style, reversed.
    pub const fn reverse(self) -> Style {
        self.with(attr::REVERSE)
    }
}

impl From<Role> for Style {
    fn from(role: Role) -> Style {
        Style::new(role)
    }
}

/// How many colours the terminal shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColorLevel {
    /// No colour: attributes only (reverse, bold, underline, dim).
    Mono,
    /// The 8 standard colours.
    Ansi8,
    /// The 256-colour palette.
    Ansi256,
    /// 24-bit colour.
    TrueColor,
}

/// A colour as the renderer will write it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    /// The terminal's own default.
    Default,
    /// One of the 8 standard colours (0-7).
    Ansi8(u8),
    /// A palette index (0-255).
    Ansi256(u8),
    /// 24-bit colour.
    Rgb(u8, u8, u8),
}

/// A style resolved for one colour level: what the terminal is asked to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// Foreground.
    pub fg: Color,
    /// Background.
    pub bg: Color,
    /// [`attr`] flags.
    pub flags: u8,
}

impl Resolved {
    /// The terminal's own look: default colours, no attributes.
    pub const DEFAULT: Resolved = Resolved { fg: Color::Default, bg: Color::Default, flags: 0 };

    /// What a blank cell of this look shows: a blank has no ink, so the foreground, bold, dim
    /// and italic do not matter unless the cell is reversed (then the foreground is the
    /// background).  Two looks with equal `visible_on_blank` are the same on a blank cell.
    pub fn visible_on_blank(self) -> Resolved {
        if self.flags & attr::REVERSE != 0 {
            Resolved { flags: self.flags & (attr::REVERSE | attr::UNDERLINE), ..self }
        } else {
            Resolved { fg: Color::Default, bg: self.bg, flags: self.flags & attr::UNDERLINE }
        }
    }
}

/// The look of one role at each colour level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// True-colour foreground (reduced for 256 colours); `None` is the terminal's default.
    pub fg: Option<(u8, u8, u8)>,
    /// True-colour background.
    pub bg: Option<(u8, u8, u8)>,
    /// The 8-colour foreground and background (0-7).
    pub c8: (Option<u8>, Option<u8>),
    /// [`attr`] flags in colour modes.
    pub flags: u8,
    /// [`attr`] flags in mono, where attributes carry the whole meaning.
    pub mono: u8,
}

const NONE: Look = Look { fg: None, bg: None, c8: (None, None), flags: 0, mono: 0 };

/// A theme: one [`Look`] per [`Role`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    looks: [Look; 12],
}

impl Default for Theme {
    fn default() -> Theme {
        Theme::standard()
    }
}

impl Theme {
    /// The shipped theme.  `Normal` is always the terminal's own colours; in mono the roles are
    /// told apart by reverse, bold, underline and dim, and the words on the screen carry the rest.
    pub fn standard() -> Theme {
        use attr::*;
        let mut l = [NONE; 12];
        l[Role::Highlight.index()] =
            Look { fg: Some((255, 255, 255)), bg: Some((0, 95, 175)), c8: (Some(7), Some(4)), flags: 0, mono: REVERSE };
        l[Role::Bar.index()] =
            Look { fg: Some((0, 0, 0)), bg: Some((200, 200, 200)), c8: (Some(0), Some(7)), flags: 0, mono: REVERSE };
        l[Role::Hotkey.index()] =
            Look { fg: Some((255, 215, 0)), bg: None, c8: (Some(3), None), flags: UNDERLINE, mono: UNDERLINE };
        l[Role::Frame.index()] = Look { fg: Some((95, 175, 215)), bg: None, c8: (Some(6), None), flags: 0, mono: 0 };
        l[Role::Disabled.index()] =
            Look { fg: Some((128, 128, 128)), bg: None, c8: (None, None), flags: DIM, mono: DIM };
        l[Role::Error.index()] =
            Look { fg: Some((255, 255, 255)), bg: Some((175, 0, 0)), c8: (Some(7), Some(1)), flags: BOLD, mono: REVERSE | BOLD };
        l[Role::Warning.index()] =
            Look { fg: Some((255, 175, 0)), bg: None, c8: (Some(3), None), flags: BOLD, mono: BOLD | UNDERLINE };
        l[Role::Success.index()] =
            Look { fg: Some((95, 215, 95)), bg: None, c8: (Some(2), None), flags: BOLD, mono: BOLD };
        l[Role::Readonly.index()] =
            Look { fg: Some((175, 175, 175)), bg: None, c8: (Some(7), None), flags: UNDERLINE, mono: UNDERLINE | DIM };
        l[Role::Busy.index()] =
            Look { fg: Some((0, 0, 0)), bg: Some((255, 215, 0)), c8: (Some(0), Some(3)), flags: 0, mono: REVERSE | UNDERLINE };
        l[Role::Focus.index()] = Look {
            fg: Some((0, 0, 0)),
            bg: Some((255, 255, 135)),
            c8: (Some(0), Some(3)),
            flags: BOLD,
            mono: REVERSE | BOLD | UNDERLINE,
        };
        Theme { looks: l }
    }

    /// The look of a role.
    pub fn look(&self, role: Role) -> Look {
        self.looks[role.index()]
    }

    /// Change the look of a role.
    pub fn set(&mut self, role: Role, look: Look) {
        self.looks[role.index()] = look;
    }

    /// What `style` looks like at `level`.
    pub fn resolve(&self, style: Style, level: ColorLevel) -> Resolved {
        let l = self.looks[style.role.index()];
        match level {
            ColorLevel::Mono => Resolved { fg: Color::Default, bg: Color::Default, flags: l.mono | style.flags },
            ColorLevel::Ansi8 => Resolved {
                fg: l.c8.0.map_or(Color::Default, Color::Ansi8),
                bg: l.c8.1.map_or(Color::Default, Color::Ansi8),
                flags: l.flags | style.flags,
            },
            ColorLevel::Ansi256 => Resolved {
                fg: l.fg.map_or(Color::Default, |(r, g, b)| Color::Ansi256(rgb_to_256(r, g, b))),
                bg: l.bg.map_or(Color::Default, |(r, g, b)| Color::Ansi256(rgb_to_256(r, g, b))),
                flags: l.flags | style.flags,
            },
            ColorLevel::TrueColor => Resolved {
                fg: l.fg.map_or(Color::Default, |(r, g, b)| Color::Rgb(r, g, b)),
                bg: l.bg.map_or(Color::Default, |(r, g, b)| Color::Rgb(r, g, b)),
                flags: l.flags | style.flags,
            },
        }
    }
}

/// The nearest entry of the 256-colour palette (the 6x6x6 cube or the grey ramp).
pub fn rgb_to_256(r: u8, g: u8, b: u8) -> u8 {
    if r == g && g == b {
        return match r {
            0..=7 => 16,
            249..=255 => 231,
            _ => 232 + ((r as u32 - 8) * 24 / 241) as u8,
        };
    }
    let lv = |c: u8| -> u8 {
        if c < 48 {
            0
        } else if c < 115 {
            1
        } else {
            ((c as u32 - 35) / 40) as u8
        }
    };
    16 + 36 * lv(r) + 6 * lv(g) + lv(b)
}
