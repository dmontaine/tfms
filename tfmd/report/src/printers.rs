// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The printers a database may print reports on: the record an elevated administrator keeps, off as delivered (an
//! empty list: nothing can be printed).  A printer is a CUPS queue name and a display name.  The record is one
//! JSON text, kept as the database setting `report_printers` (in the database itself, with the other
//! per-database switches - `api_enabled`, `ai_enabled`; the registry in the `settings` crate says what it holds);
//! this module only reads and writes the text, and decides which printer a person's `--printer` names.

use catalog::jx::{self, Get};
use text::json::{self, Json};

/// Printers a database may name at most.
pub const MAX_PRINTERS: usize = limits::PRINTERS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Printer {
    /// The CUPS queue (`lpstat -p` shows it): letters, digits, `_`, `-` and `.`.
    pub queue: String,
    /// What a person sees and types.
    pub name: String,
}

/// A CUPS queue name (the rule is the registry's: `settings::valid_queue`).
pub fn valid_queue(q: &str) -> bool {
    settings::valid_queue(q)
}

/// A printer's display name (the rule is the registry's: `settings::valid_printer_name`).
pub fn valid_name(n: &str) -> bool {
    settings::valid_printer_name(n)
}

/// The printers of a stored setting; a damaged or missing text is an empty list (nothing may print).
pub fn parse(setting: Option<&str>) -> Vec<Printer> {
    let Some(t) = setting else { return Vec::new() };
    let Ok(Json::Arr(items)) = json::parse(t) else { return Vec::new() };
    items
        .iter()
        .filter_map(|j| {
            let p = Printer { queue: j.str("queue")?.to_string(), name: j.str("name")?.to_string() };
            (valid_queue(&p.queue) && valid_name(&p.name)).then_some(p)
        })
        .take(MAX_PRINTERS)
        .collect()
}

pub fn to_setting(list: &[Printer]) -> String {
    Json::Arr(list.iter().map(|p| jx::obj(vec![("queue", jx::s(&p.queue)), ("name", jx::s(&p.name))])).collect()).to_text()
}

/// Adds a printer (or renames the one of that queue).
pub fn add(list: &mut Vec<Printer>, queue: &str, name: &str) -> Result<(), String> {
    if !valid_queue(queue) {
        return Err(format!("{:?} is not a CUPS queue name (letters, digits, _ - and . up to 127)", queue));
    }
    if !valid_name(name) {
        return Err("the display name is 1 to 64 characters, with no control character and no space at either end".to_string());
    }
    if list.iter().any(|p| p.queue != queue && p.name.eq_ignore_ascii_case(name)) {
        return Err(format!("another printer already has the display name {}", name));
    }
    match list.iter_mut().find(|p| p.queue == queue) {
        Some(p) => p.name = name.to_string(),
        None => {
            if list.len() >= MAX_PRINTERS {
                return Err(format!("at most {} printers", MAX_PRINTERS));
            }
            list.push(Printer { queue: queue.to_string(), name: name.to_string() });
        }
    }
    Ok(())
}

/// Removes the printer of that queue; false when there was none.
pub fn remove(list: &mut Vec<Printer>, queue: &str) -> bool {
    let n = list.len();
    list.retain(|p| p.queue != queue);
    list.len() != n
}

/// The printer a person means: by display name (any case) or by queue name.
pub fn find<'a>(list: &'a [Printer], wanted: &str) -> Option<&'a Printer> {
    list.iter().find(|p| p.name.eq_ignore_ascii_case(wanted)).or_else(|| list.iter().find(|p| p.queue == wanted))
}

/// The IPP media name of a report's page size.
pub fn media_name(size: &str) -> Option<&'static str> {
    Some(match size {
        "A3" => "iso_a3_297x420mm",
        "A4" => "iso_a4_210x297mm",
        "A5" => "iso_a5_148x210mm",
        "Letter" => "na_letter_8.5x11in",
        "Legal" => "na_legal_8.5x14in",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_round_trips_and_a_damaged_one_is_empty() {
        let mut l = Vec::new();
        add(&mut l, "Office_Laser", "office").unwrap();
        add(&mut l, "label.printer", "Labels").unwrap();
        let t = to_setting(&l);
        assert_eq!(parse(Some(&t)), l);
        assert!(parse(Some("{not json")).is_empty());
        assert!(parse(None).is_empty());
        assert_eq!(find(&l, "OFFICE").unwrap().queue, "Office_Laser");
        assert_eq!(find(&l, "label.printer").unwrap().name, "Labels");
        assert!(find(&l, "nope").is_none());
    }

    #[test]
    fn names_are_checked() {
        let mut l = Vec::new();
        assert!(add(&mut l, "a b", "x").is_err());
        assert!(add(&mut l, "../x", "x").is_err());
        assert!(add(&mut l, "q", " x").is_err());
        assert!(add(&mut l, "q", "x\ny").is_err());
        add(&mut l, "q", "x").unwrap();
        assert!(add(&mut l, "r", "X").is_err());
        assert!(remove(&mut l, "q"));
        assert!(!remove(&mut l, "q"));
    }
}
