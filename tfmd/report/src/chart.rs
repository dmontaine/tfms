// WebMV - Web Multi-value Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The static chart of a report: WebMV draws it ITSELF (no script, no browser): bar, line, area, pie and scatter.  A chart is
//! worked out ONCE into a list of plain shapes in a 600 x 360 box (lines, rectangles, polygons and texts), so the HTML renderer
//! (inline SVG), the PDF renderer (vector paths, the labels as real text) and the text renderer (the data table) show the SAME
//! picture and the same numbers.  The shapes hold rounded numbers and no clock or random value: the same rows give the same bytes.
//!
//! Rules of the picture: a bar or area chart always includes zero; a line or scatter chart fits the data; several rows with the
//! same `x` in one series are added together (the data table shows what was drawn); a missing value breaks a line and counts as
//! zero in an area; a pie draws the first `y` only and refuses a negative value; a date `x` of a line, area or scatter chart is a
//! time axis (the days between dates are to scale), of a bar chart the bars are put in date order.

use crate::html::esc;
use crate::model::ChartDef;

/// The most points (rows times `y` columns) one chart draws: past it the chart is refused, never thinned (`wmv limits`, `chart.points`).
pub const MAX_POINTS: usize = limits::CHART_POINTS;
/// The chart types a report draws.
pub const TYPES: &[&str] = &["bar", "line", "area", "pie", "scatter"];
/// The box every chart is drawn in.
pub const W: f32 = 600.0;
pub const H: f32 = 360.0;

const PALETTE: [(u8, u8, u8); 8] = [(0, 114, 178), (230, 159, 0), (0, 158, 115), (204, 121, 167), (86, 180, 233), (213, 94, 0), (178, 160, 0), (110, 110, 110)];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Paint {
    /// The colour of series N (it repeats after eight).
    Series(usize),
    /// A pale tint of the colour of series N (the fill of an area).
    Tint(usize),
    Ink,
    Grid,
    Bg,
}

impl Paint {
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            Paint::Series(i) => PALETTE[i % PALETTE.len()],
            Paint::Tint(i) => {
                let (r, g, b) = PALETTE[i % PALETTE.len()];
                let mix = |c: u8| ((c as u32 * 45 + 255 * 55) / 100) as u8;
                (mix(r), mix(g), mix(b))
            }
            Paint::Ink => (0, 0, 0),
            Paint::Grid => (221, 221, 221),
            Paint::Bg => (255, 255, 255),
        }
    }
    pub fn hex(self) -> String {
        let (r, g, b) = self.rgb();
        format!("#{:02x}{:02x}{:02x}", r, g, b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Line { x1: f32, y1: f32, x2: f32, y2: f32, paint: Paint, width: f32 },
    Rect { x: f32, y: f32, w: f32, h: f32, fill: Paint },
    Poly { pts: Vec<(f32, f32)>, closed: bool, fill: Option<Paint>, stroke: Option<(Paint, f32)> },
    /// `y` is the baseline.
    Text { x: f32, y: f32, size: f32, anchor: Anchor, bold: bool, text: String },
}

/// A chart worked out: the shapes of the picture and the words and numbers behind it.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    /// bar, line, area, pie or scatter.
    pub kind: String,
    pub title: String,
    /// One line for a screen reader (the `aria-label`).
    pub summary: String,
    /// The data table behind the picture: the first row is the heading.
    pub table: Vec<Vec<String>>,
    pub shapes: Vec<Shape>,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum XKind {
    Text,
    Number,
    /// Days since 1970-01-01 in `x_num`.
    Date,
}

/// One row of the data, as a chart reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Pt {
    pub x_text: String,
    pub x_num: Option<f64>,
    /// The value of the `series_by` column ("" when there is none).
    pub series: String,
    /// One per `y` column: the number and the text it is shown as; None for an empty cell.
    pub ys: Vec<Option<(f64, String)>>,
}

pub struct Input<'a> {
    pub def: &'a ChartDef,
    pub x_name: String,
    pub x_kind: XKind,
    pub y_names: Vec<String>,
    pub rows: Vec<Pt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    pub code: &'static str,
    pub message: String,
}

fn fail<T>(code: &'static str, message: String) -> Result<T, Fail> {
    Err(Fail { code, message })
}

/// Refuses a chart of more than [`MAX_POINTS`] points.
pub fn check_points(rows: usize, ys: usize) -> Result<(), Fail> {
    let n = rows.saturating_mul(ys.max(1));
    if n > MAX_POINTS {
        return fail("chart.points", format!("the chart would draw {} points ({} rows x {} columns) and a chart draws at most {} (`wmv limits`, chart.points): group the query (PER ...)", n, rows, ys.max(1), MAX_POINTS));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------- helpers

fn r2(v: f32) -> f32 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

fn est(t: &str, size: f32) -> f32 {
    t.chars().count() as f32 * size * 0.56
}

fn trunc(t: &str, n: usize) -> String {
    if t.chars().count() <= n {
        t.to_string()
    } else {
        let mut s: String = t.chars().take(n.saturating_sub(1)).collect();
        s.push('\u{2026}');
        s
    }
}

fn clean6(v: f64) -> f64 {
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

fn decimals_of(t: &str) -> usize {
    t.split_once('.').map_or(0, |(_, f)| f.chars().take_while(char::is_ascii_digit).count())
}

fn num_text(v: f64, dec: usize) -> String {
    let s = format!("{:.*}", dec.min(12), v);
    if s.starts_with('-') && s[1..].chars().all(|c| c == '0' || c == '.') {
        s[1..].to_string()
    } else {
        s
    }
}

/// The ticks of an axis: (first, last, step).
fn nice(lo: f64, hi: f64, zero: bool) -> (f64, f64, f64) {
    let (mut lo, mut hi) = (lo, hi);
    if zero {
        lo = lo.min(0.0);
        hi = hi.max(0.0);
    }
    if hi <= lo {
        let pad = if lo == 0.0 { 1.0 } else { lo.abs() * 0.5 };
        lo -= pad;
        hi += pad;
    }
    let raw = (hi - lo) / 5.0;
    let mag = 10f64.powf(raw.log10().floor());
    let n = raw / mag;
    let step = mag * if n <= 1.0 { 1.0 } else if n <= 2.0 { 2.0 } else if n <= 5.0 { 5.0 } else { 10.0 };
    let a = ((lo / step) + 1e-9).floor() * step;
    let b = ((hi / step) - 1e-9).ceil() * step;
    (a, if b > a { b } else { a + step }, step)
}

fn step_decimals(step: f64) -> usize {
    let mut d = 0;
    while d < 8 {
        let m = step * 10f64.powi(d);
        if (m.round() - m).abs() < 1e-9 {
            break;
        }
        d += 1;
    }
    d as usize
}

fn iso_of_days(d: f64) -> String {
    let (y, m, dd) = catalog::value::civil_from_days(d.round() as i64);
    format!("{:04}-{:02}-{:02}", y, m, dd)
}

/// Day ticks of a time axis: up to five dates, evenly spread, both ends included.
fn time_ticks(t0: f64, t1: f64, n: usize) -> Vec<f64> {
    let k = n.clamp(1, 5);
    if k == 1 || t1 <= t0 {
        return vec![t0];
    }
    (0..k).map(|i| (t0 + (t1 - t0) * i as f64 / (k - 1) as f64).round()).collect()
}

struct Series {
    name: String,
    vals: Vec<Option<f64>>,
    texts: Vec<String>,
}

struct Cv {
    shapes: Vec<Shape>,
}

impl Cv {
    fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, paint: Paint, width: f32) {
        self.shapes.push(Shape::Line { x1: r2(x1), y1: r2(y1), x2: r2(x2), y2: r2(y2), paint, width });
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, fill: Paint) {
        if w > 0.0 && h > 0.0 {
            self.shapes.push(Shape::Rect { x: r2(x), y: r2(y), w: r2(w), h: r2(h), fill });
        }
    }
    fn poly(&mut self, pts: &[(f32, f32)], closed: bool, fill: Option<Paint>, stroke: Option<(Paint, f32)>) {
        if pts.len() >= 2 {
            self.shapes.push(Shape::Poly { pts: pts.iter().map(|(x, y)| (r2(*x), r2(*y))).collect(), closed, fill, stroke });
        }
    }
    fn text(&mut self, x: f32, y: f32, size: f32, anchor: Anchor, bold: bool, text: &str) {
        if !text.is_empty() {
            self.shapes.push(Shape::Text { x: r2(x), y: r2(y), size, anchor, bold, text: text.to_string() });
        }
    }
}

/// Where the legend's items go: (x, row) of each and the number of rows.
fn legend_layout(names: &[String]) -> (Vec<(f32, usize)>, usize) {
    let mut at = Vec::new();
    let (mut x, mut row) = (14.0f32, 0usize);
    for n in names {
        let w = 14.0 + est(&trunc(n, 24), 11.0) + 16.0;
        if x + w > W - 14.0 && x > 14.0 {
            x = 14.0;
            row += 1;
        }
        at.push((x, row));
        x += w;
    }
    (at, if names.is_empty() { 0 } else { row + 1 })
}

fn type_name(kind: &str) -> String {
    let mut c = kind.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------------------------------------------- the build

/// Works a chart out of the rows of a band.
pub fn build(inp: &Input) -> Result<Chart, Fail> {
    let d = inp.def;
    check_points(inp.rows.len(), inp.y_names.len())?;
    if !TYPES.contains(&d.chart.as_str()) {
        return fail("report.chart_type", format!("{:?} is not a chart type in a report: the types are {}", d.chart, TYPES.join(", ")));
    }
    let title = d.title.clone().unwrap_or_default();
    let mut cv = Cv { shapes: Vec::new() };
    let (table, summary) = match d.chart.as_str() {
        "pie" => pie(inp, &mut cv, &title)?,
        "scatter" => scatter(inp, &mut cv, &title)?,
        _ => cartesian(inp, &mut cv, &title)?,
    };
    Ok(Chart { kind: d.chart.clone(), title, summary, table, shapes: cv.shapes, width: W, height: H })
}

fn summary_line(kind: &str, title: &str, rest: &str) -> String {
    if title.is_empty() {
        format!("{} chart. {}", type_name(kind), rest)
    } else {
        format!("{} chart: {}. {}", type_name(kind), title, rest)
    }
}

/// Title at the top; returns the y where the plot may start.
fn head(cv: &mut Cv, title: &str) -> f32 {
    if title.is_empty() {
        8.0
    } else {
        cv.text(W / 2.0, 22.0, 15.0, Anchor::Middle, true, &trunc(title, 62));
        34.0
    }
}

fn legend(cv: &mut Cv, names: &[String], y0: f32, paints: &dyn Fn(usize) -> Paint) {
    let (at, _) = legend_layout(names);
    for (i, n) in names.iter().enumerate() {
        let (x, row) = at[i];
        let y = y0 + row as f32 * 16.0;
        cv.rect(x, y - 9.0, 10.0, 10.0, paints(i));
        cv.text(x + 14.0, y, 11.0, Anchor::Start, false, &trunc(n, 24));
    }
}

fn empty_plot(cv: &mut Cv, top: f32) {
    cv.text(W / 2.0, (top + H) / 2.0, 13.0, Anchor::Middle, false, "No data");
}

// ---- bar, line, area

fn series_values(inp: &Input) -> (Vec<(String, Option<f64>)>, Vec<Series>) {
    use std::collections::HashMap;
    let mut cats: Vec<(String, Option<f64>)> = Vec::new();
    {
        let mut seen: HashMap<&str, ()> = HashMap::new();
        for r in &inp.rows {
            if seen.insert(r.x_text.as_str(), ()).is_none() {
                cats.push((r.x_text.clone(), r.x_num));
            }
        }
    }
    if inp.x_kind == XKind::Date {
        cats.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    }
    let index: HashMap<&str, usize> = cats.iter().enumerate().map(|(i, c)| (c.0.as_str(), i)).collect();
    let mut names: Vec<&str> = Vec::new();
    for r in &inp.rows {
        if !names.contains(&r.series.as_str()) {
            names.push(r.series.as_str());
        }
    }
    if names.is_empty() {
        names.push("");
    }
    let by = inp.def.series_by.is_some();
    let mut out: Vec<Series> = Vec::new();
    for (j, yn) in inp.y_names.iter().enumerate() {
        for s in &names {
            let name = if !by {
                yn.clone()
            } else if inp.y_names.len() == 1 {
                s.to_string()
            } else {
                format!("{} / {}", s, yn)
            };
            let mut ser = Series { name, vals: vec![None; cats.len()], texts: vec![String::new(); cats.len()] };
            for r in inp.rows.iter().filter(|r| r.series == *s) {
                let Some(Some((v, t))) = r.ys.get(j) else { continue };
                let ci = index[r.x_text.as_str()];
                match ser.vals[ci] {
                    None => {
                        ser.vals[ci] = Some(*v);
                        ser.texts[ci] = t.clone();
                    }
                    Some(prev) => {
                        let dec = decimals_of(&ser.texts[ci]).max(decimals_of(t));
                        ser.vals[ci] = Some(prev + v);
                        ser.texts[ci] = num_text(prev + v, dec);
                    }
                }
            }
            out.push(ser);
        }
    }
    (cats, out)
}

fn cartesian(inp: &Input, cv: &mut Cv, title: &str) -> Result<(Vec<Vec<String>>, String), Fail> {
    let d = inp.def;
    let kind = d.chart.as_str();
    let (cats, series) = series_values(inp);
    let n = cats.len();
    let m = series.len();
    // the table: what is drawn
    let mut table: Vec<Vec<String>> = Vec::new();
    let mut head_row = vec![d.x_label.clone().unwrap_or_else(|| inp.x_name.clone())];
    head_row.extend(series.iter().map(|s| s.name.clone()));
    table.push(head_row);
    for (i, c) in cats.iter().enumerate() {
        let mut row = vec![c.0.clone()];
        row.extend(series.iter().map(|s| s.texts[i].clone()));
        table.push(row);
    }
    let horizontal = kind == "bar" && d.horizontal;
    let stacked = d.stacked && (kind == "bar" || kind == "area");
    let time_axis = inp.x_kind == XKind::Date && (kind == "line" || kind == "area") && n > 0;
    // the range of the values
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for i in 0..n {
        let (mut pos, mut neg) = (0.0f64, 0.0f64);
        for s in &series {
            if let Some(v) = s.vals[i] {
                if stacked {
                    if v >= 0.0 {
                        pos += v;
                    } else {
                        neg += v;
                    }
                } else {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        if stacked {
            lo = lo.min(neg);
            hi = hi.max(pos);
        }
    }
    let have = lo.is_finite() && hi.is_finite();
    let summary = if have {
        summary_line(kind, title, &format!("{} {}, {} series; values from {} to {}.", n, if n == 1 { "category" } else { "categories" }, m, clean6(lo), clean6(hi)))
    } else {
        summary_line(kind, title, "No data.")
    };
    let mut top = head(cv, title);
    if !have || n == 0 {
        empty_plot(cv, top);
        return Ok((table, summary));
    }
    let names: Vec<String> = series.iter().map(|s| s.name.clone()).collect();
    let (_, leg_rows) = legend_layout(&names);
    let show_legend = m > 1;
    let leg_h = if show_legend { leg_rows as f32 * 16.0 + 6.0 } else { 0.0 };
    // axis labels: the one along the values and the one along the categories
    let (val_label, cat_label) = (d.y_label.clone(), d.x_label.clone());
    let (top_label, bottom_label) = if horizontal { (cat_label, val_label) } else { (val_label, cat_label) };
    if let Some(t) = &top_label {
        cv.text(14.0, top + 10.0, 11.0, Anchor::Start, false, &trunc(t, 70));
        top += 16.0;
    }
    let bottom_h = if bottom_label.is_some() { 16.0 } else { 0.0 };
    let plot_b = H - 6.0 - leg_h - bottom_h - 20.0;
    let plot_t = top + 6.0;
    let (nlo, nhi, step) = nice(lo, hi, kind != "line");
    let dec = step_decimals(step);
    let nticks = ((nhi - nlo) / step).round() as usize;
    let tick_text = |i: usize| num_text(nlo + step * i as f64, dec);
    // the left margin: the value labels, or the category labels of a horizontal bar chart
    let plot_l = if horizontal {
        let w = cats.iter().map(|c| est(&trunc(&c.0, 18), 11.0)).fold(0.0f32, f32::max);
        (w + 14.0).max(30.0)
    } else {
        let w = (0..=nticks).map(|i| est(&tick_text(i), 11.0)).fold(0.0f32, f32::max);
        (w + 14.0).max(30.0)
    };
    let plot_r = W - 16.0;
    let (plot_w, plot_h) = (plot_r - plot_l, plot_b - plot_t);
    let val_px = |v: f64| -> f32 {
        let f = ((v - nlo) / (nhi - nlo)) as f32;
        if horizontal {
            plot_l + f * plot_w
        } else {
            plot_b - f * plot_h
        }
    };
    let xy = |c: f32, v: f64| -> (f32, f32) {
        if horizontal {
            (val_px(v), c)
        } else {
            (c, val_px(v))
        }
    };
    let cat_len = if horizontal { plot_h } else { plot_w };
    let cat_start = if horizontal { plot_t } else { plot_l };
    let band = cat_len / n as f32;
    // time axis: positions by days
    let (t0, t1) = if time_axis { (cats.iter().filter_map(|c| c.1).fold(f64::INFINITY, f64::min), cats.iter().filter_map(|c| c.1).fold(f64::NEG_INFINITY, f64::max)) } else { (0.0, 0.0) };
    let cat_c = |i: usize| -> f32 {
        if time_axis {
            let t = cats[i].1.unwrap_or(t0);
            if t1 > t0 {
                plot_l + 10.0 + ((t - t0) / (t1 - t0)) as f32 * (plot_w - 20.0)
            } else {
                plot_l + plot_w / 2.0
            }
        } else {
            cat_start + (i as f32 + 0.5) * band
        }
    };
    // grid, axes and the value labels
    for i in 0..=nticks {
        let v = nlo + step * i as f64;
        let p = val_px(v);
        if horizontal {
            cv.line(p, plot_t, p, plot_b, Paint::Grid, 0.5);
            cv.text(p, plot_b + 14.0, 11.0, Anchor::Middle, false, &tick_text(i));
        } else {
            cv.line(plot_l, p, plot_r, p, Paint::Grid, 0.5);
            cv.text(plot_l - 6.0, p + 4.0, 11.0, Anchor::End, false, &tick_text(i));
        }
    }
    cv.line(plot_l, plot_t, plot_l, plot_b, Paint::Ink, 0.8);
    cv.line(plot_l, plot_b, plot_r, plot_b, Paint::Ink, 0.8);
    if nlo < 0.0 && nhi > 0.0 {
        let z = val_px(0.0);
        if horizontal {
            cv.line(z, plot_t, z, plot_b, Paint::Ink, 0.8);
        } else {
            cv.line(plot_l, z, plot_r, z, Paint::Ink, 0.8);
        }
    }
    // the category labels
    if time_axis {
        for t in time_ticks(t0, t1, n) {
            let x = if t1 > t0 { plot_l + 10.0 + ((t - t0) / (t1 - t0)) as f32 * (plot_w - 20.0) } else { plot_l + plot_w / 2.0 };
            cv.text(x, plot_b + 14.0, 11.0, Anchor::Middle, false, &iso_of_days(t));
        }
    } else if horizontal {
        for (i, c) in cats.iter().enumerate() {
            if band >= 12.0 || i % ((12.0 / band).ceil() as usize).max(1) == 0 {
                cv.text(plot_l - 6.0, cat_c(i) + 4.0, 11.0, Anchor::End, false, &trunc(&c.0, 18));
            }
        }
    } else {
        let w = cats.iter().map(|c| est(&trunc(&c.0, 14), 11.0)).fold(0.0f32, f32::max);
        let stride = ((w + 6.0) / band).ceil().max(1.0) as usize;
        for (i, c) in cats.iter().enumerate() {
            if i % stride == 0 {
                cv.text(cat_c(i), plot_b + 14.0, 11.0, Anchor::Middle, false, &trunc(&c.0, 14));
            }
        }
    }
    // the data
    match kind {
        "bar" => {
            let per = if stacked { 1 } else { m };
            let th = band * 0.8 / per as f32;
            let mut pos_acc = vec![0.0f64; n];
            let mut neg_acc = vec![0.0f64; n];
            for (k, s) in series.iter().enumerate() {
                for i in 0..n {
                    let Some(v) = s.vals[i] else { continue };
                    let (v0, v1) = if stacked {
                        let acc = if v >= 0.0 { &mut pos_acc[i] } else { &mut neg_acc[i] };
                        let a = *acc;
                        *acc += v;
                        (a, *acc)
                    } else {
                        (0.0, v)
                    };
                    let c0 = cat_c(i) - band * 0.4 + if stacked { 0.0 } else { k as f32 * th };
                    let (ax, ay) = xy(c0, v0);
                    let (bx, by) = xy(c0 + th, v1);
                    cv.rect(ax.min(bx), ay.min(by), (bx - ax).abs(), (by - ay).abs(), Paint::Series(k));
                    if d.show_values && v != 0.0 {
                        let (ex, ey) = xy(c0 + th / 2.0, v1);
                        if stacked {
                            if (by - ay).abs() >= 12.0 && !horizontal {
                                cv.text(ex, (ay + by) / 2.0 + 4.0, 10.0, Anchor::Middle, false, &s.texts[i]);
                            }
                        } else if horizontal {
                            if v >= 0.0 {
                                cv.text(ex + 4.0, ey + 4.0, 10.0, Anchor::Start, false, &s.texts[i]);
                            } else {
                                cv.text(ex - 4.0, ey + 4.0, 10.0, Anchor::End, false, &s.texts[i]);
                            }
                        } else if v >= 0.0 {
                            cv.text(ex, ey - 4.0, 10.0, Anchor::Middle, false, &s.texts[i]);
                        } else {
                            cv.text(ex, ey + 12.0, 10.0, Anchor::Middle, false, &s.texts[i]);
                        }
                    }
                }
            }
        }
        "line" => {
            for (k, s) in series.iter().enumerate() {
                let mut run: Vec<(f32, f32)> = Vec::new();
                let flush = |cv: &mut Cv, run: &mut Vec<(f32, f32)>| {
                    if run.len() >= 2 {
                        cv.poly(run, false, None, Some((Paint::Series(k), 2.0)));
                    }
                    run.clear();
                };
                for i in 0..n {
                    match s.vals[i] {
                        Some(v) => run.push(xy(cat_c(i), v)),
                        None => flush(cv, &mut run),
                    }
                }
                flush(cv, &mut run);
                for i in 0..n {
                    if let Some(v) = s.vals[i] {
                        let (x, y) = xy(cat_c(i), v);
                        cv.rect(x - 2.5, y - 2.5, 5.0, 5.0, Paint::Series(k));
                        if d.show_values {
                            cv.text(x, y - 7.0, 10.0, Anchor::Middle, false, &s.texts[i]);
                        }
                    }
                }
            }
        }
        _ => {
            // area: the fills first (a series that reaches higher is drawn first, so a lower one is not hidden), then lines and values
            let mut acc = vec![0.0f64; n];
            let mut lay: Vec<(Vec<f64>, Vec<f64>)> = Vec::new();
            for s in &series {
                let base: Vec<f64> = if stacked { acc.clone() } else { vec![0.0; n] };
                let top_v: Vec<f64> = (0..n).map(|i| base[i] + s.vals[i].unwrap_or(0.0)).collect();
                if stacked {
                    acc = top_v.clone();
                }
                lay.push((base, top_v));
            }
            let mut order: Vec<usize> = (0..m).collect();
            if !stacked {
                let peak = |k: usize| lay[k].1.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                order.sort_by(|a, b| peak(*b).partial_cmp(&peak(*a)).unwrap_or(std::cmp::Ordering::Equal));
            }
            for &k in &order {
                let (base, top_v) = &lay[k];
                let mut pts: Vec<(f32, f32)> = (0..n).map(|i| xy(cat_c(i), top_v[i])).collect();
                for i in (0..n).rev() {
                    pts.push(xy(cat_c(i), base[i]));
                }
                cv.poly(&pts, true, Some(Paint::Tint(k)), None);
            }
            for (k, s) in series.iter().enumerate() {
                let upper: Vec<(f32, f32)> = (0..n).map(|i| xy(cat_c(i), lay[k].1[i])).collect();
                cv.poly(&upper, false, None, Some((Paint::Series(k), 2.0)));
                if d.show_values {
                    for i in 0..n {
                        if s.vals[i].is_some() {
                            let (x, y) = upper[i];
                            cv.text(x, y - 6.0, 10.0, Anchor::Middle, false, &s.texts[i]);
                        }
                    }
                }
            }
        }
    }
    if let Some(t) = &bottom_label {
        cv.text(plot_l + plot_w / 2.0, plot_b + 32.0, 11.0, Anchor::Middle, false, &trunc(t, 70));
    }
    if show_legend {
        legend(cv, &names, plot_b + 20.0 + bottom_h + 14.0, &Paint::Series);
    }
    Ok((table, summary))
}

// ---- scatter

fn scatter(inp: &Input, cv: &mut Cv, title: &str) -> Result<(Vec<Vec<String>>, String), Fail> {
    let d = inp.def;
    let mut names: Vec<&str> = Vec::new();
    for r in &inp.rows {
        if !names.contains(&r.series.as_str()) {
            names.push(r.series.as_str());
        }
    }
    if names.is_empty() {
        names.push("");
    }
    let by = d.series_by.is_some();
    // (series name, points (x, y, x text, y text))
    let mut ser: Vec<(String, Vec<(f64, f64, String, String)>)> = Vec::new();
    for (j, yn) in inp.y_names.iter().enumerate() {
        for s in &names {
            let name = if !by {
                yn.clone()
            } else if inp.y_names.len() == 1 {
                s.to_string()
            } else {
                format!("{} / {}", s, yn)
            };
            let mut pts = Vec::new();
            for r in inp.rows.iter().filter(|r| r.series == *s) {
                if let (Some(x), Some(Some((v, t)))) = (r.x_num, r.ys.get(j)) {
                    pts.push((x, *v, r.x_text.clone(), t.clone()));
                }
            }
            ser.push((name, pts));
        }
    }
    let mut table: Vec<Vec<String>> = vec![vec!["series".to_string(), d.x_label.clone().unwrap_or_else(|| inp.x_name.clone()), d.y_label.clone().unwrap_or_else(|| inp.y_names.first().cloned().unwrap_or_default())]];
    for (name, pts) in &ser {
        for p in pts {
            table.push(vec![name.clone(), p.2.clone(), p.3.clone()]);
        }
    }
    let all: Vec<&(f64, f64, String, String)> = ser.iter().flat_map(|s| s.1.iter()).collect();
    let total = all.len();
    let mut top = head(cv, title);
    if total == 0 {
        empty_plot(cv, top);
        return Ok((table, summary_line("scatter", title, "No data.")));
    }
    let (xlo, xhi) = all.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.0), a.1.max(p.0)));
    let (ylo, yhi) = all.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    let summary = summary_line("scatter", title, &format!("{} points, {} series; y from {} to {}.", total, ser.len(), clean6(ylo), clean6(yhi)));
    let snames: Vec<String> = ser.iter().map(|s| s.0.clone()).collect();
    let show_legend = ser.len() > 1;
    let (_, leg_rows) = legend_layout(&snames);
    let leg_h = if show_legend { leg_rows as f32 * 16.0 + 6.0 } else { 0.0 };
    if let Some(t) = &d.y_label {
        cv.text(14.0, top + 10.0, 11.0, Anchor::Start, false, &trunc(t, 70));
        top += 16.0;
    }
    let bottom_h = if d.x_label.is_some() { 16.0 } else { 0.0 };
    let plot_b = H - 6.0 - leg_h - bottom_h - 20.0;
    let plot_t = top + 6.0;
    let (ya, yb, ys) = nice(ylo, yhi, false);
    let ydec = step_decimals(ys);
    let ny = ((yb - ya) / ys).round() as usize;
    let ytext = |i: usize| num_text(ya + ys * i as f64, ydec);
    let plot_l = ((0..=ny).map(|i| est(&ytext(i), 11.0)).fold(0.0f32, f32::max) + 14.0).max(30.0);
    let plot_r = W - 16.0;
    let (plot_w, plot_h) = (plot_r - plot_l, plot_b - plot_t);
    let date = inp.x_kind == XKind::Date;
    let (xa, xb, xs) = if date {
        if xhi > xlo {
            (xlo, xhi, 0.0)
        } else {
            (xlo - 1.0, xlo + 1.0, 0.0)
        }
    } else {
        nice(xlo, xhi, false)
    };
    let xdec = step_decimals(xs);
    let px = |v: f64| plot_l + ((v - xa) / (xb - xa)) as f32 * plot_w;
    let py = |v: f64| plot_b - ((v - ya) / (yb - ya)) as f32 * plot_h;
    for i in 0..=ny {
        let y = py(ya + ys * i as f64);
        cv.line(plot_l, y, plot_r, y, Paint::Grid, 0.5);
        cv.text(plot_l - 6.0, y + 4.0, 11.0, Anchor::End, false, &ytext(i));
    }
    if date {
        for t in time_ticks(xa, xb, 5) {
            cv.text(px(t), plot_b + 14.0, 11.0, Anchor::Middle, false, &iso_of_days(t));
        }
    } else {
        let nx = ((xb - xa) / xs).round() as usize;
        for i in 0..=nx {
            let v = xa + xs * i as f64;
            let x = px(v);
            cv.line(x, plot_t, x, plot_b, Paint::Grid, 0.5);
            cv.text(x, plot_b + 14.0, 11.0, Anchor::Middle, false, &num_text(v, xdec));
        }
    }
    cv.line(plot_l, plot_t, plot_l, plot_b, Paint::Ink, 0.8);
    cv.line(plot_l, plot_b, plot_r, plot_b, Paint::Ink, 0.8);
    for (k, (_, pts)) in ser.iter().enumerate() {
        for p in pts {
            let (x, y) = (px(p.0), py(p.1));
            cv.rect(x - 3.0, y - 3.0, 6.0, 6.0, Paint::Series(k));
            if d.show_values {
                cv.text(x, y - 7.0, 10.0, Anchor::Middle, false, &p.3);
            }
        }
    }
    if let Some(t) = &d.x_label {
        cv.text(plot_l + plot_w / 2.0, plot_b + 32.0, 11.0, Anchor::Middle, false, &trunc(t, 70));
    }
    if show_legend {
        legend(cv, &snames, plot_b + 20.0 + bottom_h + 14.0, &Paint::Series);
    }
    Ok((table, summary))
}

// ---- pie

fn pie(inp: &Input, cv: &mut Cv, title: &str) -> Result<(Vec<Vec<String>>, String), Fail> {
    let d = inp.def;
    let mut slices: Vec<(String, f64, String)> = Vec::new();
    for r in &inp.rows {
        let Some(Some((v, t))) = r.ys.first() else { continue };
        if *v < 0.0 {
            return fail("chart.negative", format!("a pie chart cannot draw the negative value {} ({}): use a bar chart", t, r.x_text));
        }
        match slices.iter_mut().find(|s| s.0 == r.x_text) {
            Some(s) => {
                let dec = decimals_of(&s.2).max(decimals_of(t));
                s.1 += v;
                s.2 = num_text(s.1, dec);
            }
            None => slices.push((r.x_text.clone(), *v, t.clone())),
        }
    }
    let ylabel = d.y_label.clone().unwrap_or_else(|| inp.y_names.first().cloned().unwrap_or_default());
    let mut table: Vec<Vec<String>> = vec![vec![d.x_label.clone().unwrap_or_else(|| inp.x_name.clone()), ylabel]];
    table.extend(slices.iter().map(|s| vec![s.0.clone(), s.2.clone()]));
    let total: f64 = slices.iter().map(|s| s.1).sum();
    let top = head(cv, title);
    if total <= 0.0 {
        empty_plot(cv, top);
        return Ok((table, summary_line("pie", title, "No data.")));
    }
    let summary = summary_line("pie", title, &format!("{} slices, total {}.", slices.len(), clean6(total)));
    let names: Vec<String> = slices.iter().map(|s| s.0.clone()).collect();
    let (_, leg_rows) = legend_layout(&names);
    let leg_h = leg_rows as f32 * 16.0 + 6.0;
    let plot_b = H - 6.0 - leg_h;
    let plot_t = top + 14.0;
    let r = ((plot_b - plot_t) / 2.0 - 16.0).min((W - 2.0 * 130.0) / 2.0).max(20.0);
    let (cx, cy) = (W / 2.0, (plot_t + plot_b) / 2.0);
    let mut acc = 0.0f64;
    let nonzero = slices.iter().filter(|s| s.1 > 0.0).count();
    for (i, s) in slices.iter().enumerate() {
        if s.1 <= 0.0 {
            continue;
        }
        let a0 = acc / total * std::f64::consts::TAU;
        acc += s.1;
        let a1 = acc / total * std::f64::consts::TAU;
        let steps = (((a1 - a0) / std::f64::consts::TAU * 120.0).ceil() as usize).max(2);
        let at = |a: f64| -> (f32, f32) { (cx + r * a.sin() as f32, cy - r * a.cos() as f32) };
        let mut pts: Vec<(f32, f32)> = Vec::new();
        if nonzero > 1 {
            pts.push((cx, cy));
        }
        for k in 0..=steps {
            pts.push(at(a0 + (a1 - a0) * k as f64 / steps as f64));
        }
        cv.poly(&pts, true, Some(Paint::Series(i)), Some((Paint::Bg, 1.0)));
        let pct = s.1 / total * 100.0;
        if pct >= 2.0 {
            let mid = (a0 + a1) / 2.0;
            let (sx, sy) = (mid.sin() as f32, mid.cos() as f32);
            let anchor = if sx < -0.15 {
                Anchor::End
            } else if sx > 0.15 {
                Anchor::Start
            } else {
                Anchor::Middle
            };
            let (lx, ly) = (cx + (r + 8.0) * sx, cy - (r + 8.0) * sy + if sy < -0.5 { 10.0 } else { 4.0 });
            cv.text(lx, ly, 11.0, anchor, false, &format!("{} {:.1}%", trunc(&s.0, 16), pct));
        }
    }
    legend(cv, &names, plot_b + 14.0, &Paint::Series);
    Ok((table, summary))
}

// ---------------------------------------------------------------------------------------------------------------- outputs

fn f(v: f32) -> String {
    format!("{}", v)
}

impl Chart {
    /// The picture as an inline SVG element: no script, no external reference.
    pub fn svg(&self) -> String {
        let mut o = String::new();
        o.push_str(&format!("<svg class=\"chart\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" role=\"img\" aria-label=\"{}\">", f(self.width), f(self.height), esc(&self.summary)));
        o.push_str(&format!("<title>{}</title>", esc(&self.summary)));
        for s in &self.shapes {
            match s {
                Shape::Line { x1, y1, x2, y2, paint, width } => o.push_str(&format!("<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"{}\"/>", f(*x1), f(*y1), f(*x2), f(*y2), paint.hex(), f(*width))),
                Shape::Rect { x, y, w, h, fill } => o.push_str(&format!("<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"/>", f(*x), f(*y), f(*w), f(*h), fill.hex())),
                Shape::Poly { pts, closed, fill, stroke } => {
                    let p: Vec<String> = pts.iter().map(|(x, y)| format!("{},{}", f(*x), f(*y))).collect();
                    let fill_a = fill.map_or("none".to_string(), |p| p.hex());
                    let stroke_a = match stroke {
                        Some((p, w)) => format!(" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\"", p.hex(), f(*w)),
                        None => String::new(),
                    };
                    o.push_str(&format!("<{} points=\"{}\" fill=\"{}\"{}/>", if *closed { "polygon" } else { "polyline" }, p.join(" "), fill_a, stroke_a));
                }
                Shape::Text { x, y, size, anchor, bold, text } => {
                    let a = match anchor {
                        Anchor::Start => "start",
                        Anchor::Middle => "middle",
                        Anchor::End => "end",
                    };
                    o.push_str(&format!("<text x=\"{}\" y=\"{}\" font-size=\"{}\" text-anchor=\"{}\"{} fill=\"#000000\">{}</text>", f(*x), f(*y), f(*size), a, if *bold { " font-weight=\"bold\"" } else { "" }, esc(text)));
                }
            }
        }
        o.push_str("</svg>");
        o
    }

    /// The data table behind the picture, as an HTML table of text nodes.
    pub fn table_html(&self) -> String {
        let mut o = String::from("<table class=\"ct\">");
        if !self.title.is_empty() {
            o.push_str(&format!("<caption>{}</caption>", esc(&self.title)));
        }
        for (i, r) in self.table.iter().enumerate() {
            o.push_str("<tr>");
            for c in r {
                let tag = if i == 0 { "th" } else { "td" };
                o.push_str(&format!("<{}>{}</{}>", tag, esc(c), tag));
            }
            o.push_str("</tr>");
        }
        o.push_str("</table>");
        o
    }

    /// The chart for a terminal or a page of text: its title and its data table instead of a picture.
    pub fn text_lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        out.push(if self.title.is_empty() { format!("Chart ({})", self.kind) } else { format!("Chart ({}): {}", self.kind, self.title) });
        let cols = self.table.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0usize; cols];
        for r in &self.table {
            for (i, c) in r.iter().enumerate() {
                widths[i] = widths[i].max(text::width::display_width(c));
            }
        }
        for r in &self.table {
            let cells: Vec<String> = r
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let pad = widths[i].saturating_sub(text::width::display_width(c));
                    format!("{}{}", c, " ".repeat(pad))
                })
                .collect();
            out.push(cells.join("  ").trim_end().to_string());
        }
        out
    }
}
