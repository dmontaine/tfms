// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The old FMT mask strings (`R2#10`, `20L`, `R%6`) written as the keyword options of `format`
//! (`decimals = 2, width = 10`): what `tfmd basic convert` puts where a mask was.  The language has no mask
//! strings any more.

/// The options of `format` that say what `mask` said, as source text (`decimals = 2, width = 10`), or why there
/// are none.  An empty string is a mask that changes nothing.
pub fn mask_to_options(mask: &str) -> Result<String, String> {
    let c: Vec<char> = mask.chars().collect();
    let mut i = 0;
    let digits = |i: &mut usize| -> Option<usize> {
        let st = *i;
        while *i < c.len() && c[*i].is_ascii_digit() {
            *i += 1;
        }
        if *i > st {
            c[st..*i].iter().collect::<String>().parse().ok()
        } else {
            None
        }
    };
    let d1 = digits(&mut i);
    let mut just = 'L';
    let mut have_j = false;
    if i < c.len() && matches!(c[i].to_ascii_uppercase(), 'L' | 'R' | 'C' | 'T') {
        just = c[i].to_ascii_uppercase();
        have_j = true;
        i += 1;
    }
    let d2 = digits(&mut i);
    let mut thousands = false;
    if i < c.len() && c[i] == ',' {
        thousands = true;
        i += 1;
    }
    let mut fill = ' ';
    let mut have_fill = false;
    if i < c.len() && matches!(c[i], '#' | '*' | '%' | '0' | '-' | '.') {
        fill = match c[i] {
            '#' => ' ',
            '%' => '0',
            o => o,
        };
        have_fill = true;
        i += 1;
    }
    let d3 = digits(&mut i);
    if i < c.len() || (!have_j && d1.is_none()) {
        return Err(format!("the mask {:?} is not one the converter reads", mask));
    }
    if just == 'T' {
        return Err("a T (text justification) mask has no option form: break the text with fold(s, width)".to_string());
    }
    let (width, prec) = match (d1, d2, d3) {
        (_, p, Some(w)) => (w, p),
        (Some(w), p, None) => (w, p),
        (None, Some(p), None) if have_j && !have_fill => (0, Some(p)),
        (None, Some(w), None) if !have_fill => (w, None),
        (None, p, None) => (0, p),
    };
    let mut o: Vec<String> = Vec::new();
    if let Some(p) = prec {
        o.push(format!("decimals = {}", p));
    }
    if thousands {
        o.push("thousands = true".to_string());
    }
    if width > 0 {
        o.push(format!("width = {}", width));
        // a number is right-aligned and text left-aligned unless said: say it where the mask did, except for R2 and the like
        let align = match just {
            'R' => Some("right"),
            'C' => Some("center"),
            _ => Some("left"),
        };
        let numeric_right = just == 'R' && prec.is_some();
        if let Some(a) = align {
            if !numeric_right {
                o.push(format!("align = '{}'", a));
            }
        }
    }
    if fill != ' ' {
        o.push(format!("fill = '{}'", fill));
    }
    Ok(o.join(", "))
}
