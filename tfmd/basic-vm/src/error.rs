// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Structured run-time errors: a stable code, the message, the program and line, and the call
//! stack.  The JSON form has the shape of the API's problem+json (never an OS path or an object
//! offset).

use text::json::write_string;

/// An error raised inside the VM, before it is turned into a [`RunError`] with its stack.
#[derive(Clone, Debug)]
pub struct Raise {
    pub code: String,
    pub message: String,
    pub data: String,
    /// TRY / CATCH can handle it (limits, cancellation, ABORT and gate refusals cannot).
    pub catchable: bool,
    /// The field a record error is about (`err.field`: the catalog's spelling); empty when there is none.
    pub field: String,
}

impl Raise {
    pub fn new(code: &str, message: impl Into<String>) -> Raise {
        Raise { code: code.to_string(), message: message.into(), data: String::new(), catchable: true, field: String::new() }
    }
    pub fn fatal(code: &str, message: impl Into<String>) -> Raise {
        Raise { code: code.to_string(), message: message.into(), data: String::new(), catchable: false, field: String::new() }
    }
    /// The same error, naming the field it is about.
    pub fn with_field(mut self, field: &str) -> Raise {
        self.field = field.to_string();
        self
    }
    pub fn unassigned(name: &str) -> Raise {
        Raise::new("sys.program.datatype.unassigned", format!("Unassigned variable {}", name.to_uppercase()))
    }
    pub fn not_numeric(what: &str) -> Raise {
        Raise::new("value.not_number", format!("Non-numeric where numeric required: {:?}", clip(what)))
    }
    pub fn div_zero() -> Raise {
        Raise::new("sys.program.div_zero", "Divide by zero error")
    }
    pub fn data_type() -> Raise {
        Raise::new("sys.program.datatype.invalid", "Data cannot be converted to a string")
    }
    pub fn tag(msg: impl Into<String>) -> Raise {
        Raise::new("value.wrong_kind", msg)
    }
    pub fn not_available(what: &str) -> Raise {
        Raise::new("sys.feature.not_yet_available", format!("{} is not yet available", what))
    }
    pub fn text(e: text::Error) -> Raise {
        match e {
            text::Error::NonNumeric => Raise::new("value.not_number", "Non-numeric where numeric required"),
            text::Error::DivideByZero => Raise::div_zero(),
            text::Error::PatternTooLong(_) => Raise::new("value.pattern_too_long", e.to_string()),
            text::Error::TooLarge => Raise::fatal("sys.limit.memory", "Operation exceeds the maximum string size"),
            other => Raise::new("sys.program.invalid", other.to_string()),
        }
    }
}

pub fn clip(s: &str) -> String {
    if s.chars().count() > 40 {
        let t: String = s.chars().take(40).collect();
        format!("{}...", t)
    } else {
        s.to_string()
    }
}

/// One entry of the call stack: the program (or `program.routine`) and the line it was at.
#[derive(Clone, Debug, PartialEq)]
pub struct StackEntry {
    pub program: String,
    pub line: u32,
}

#[derive(Clone, Debug)]
pub struct RunError {
    pub code: String,
    pub message: String,
    pub data: String,
    pub program: String,
    pub line: u32,
    pub stack: Vec<StackEntry>,
}

impl RunError {
    pub fn to_json(&self) -> String {
        let mut o = String::from("{\"type\":");
        write_string(&mut o, &format!("https://tfmd.invalid/errors/{}", self.code));
        o.push_str(",\"code\":");
        write_string(&mut o, &self.code);
        o.push_str(",\"title\":");
        write_string(&mut o, &self.message);
        o.push_str(",\"program\":");
        write_string(&mut o, &self.program);
        o.push_str(&format!(",\"line\":{}", self.line));
        o.push_str(",\"data\":");
        write_string(&mut o, &self.data);
        o.push_str(",\"stack\":[");
        for (i, e) in self.stack.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            o.push_str("{\"program\":");
            write_string(&mut o, &e.program);
            o.push_str(&format!(",\"line\":{}}}", e.line));
        }
        o.push_str("]}");
        o
    }
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {} at line {} of {}", self.code, self.message, self.line, self.program)
    }
}

impl std::error::Error for RunError {}
