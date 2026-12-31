use crate::engine::Hit;
use eframe::egui::{self, *};
pub const ROW: f32 = 52.;
#[derive(Clone, Copy)]
pub struct Palette {
    pub ready: Color32,
    pub bg: Color32,
    pub panel: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub edge: Color32,
    pub blue: Color32,
    pub focus: Color32,
    pub selected: Color32,
    pub mark: Color32,
    pub match_ink: Color32,
    pub error: Color32,
    pub on_blue: Color32,
}
fn c(value: u32) -> Color32 {
    let [_, r, g, b] = value.to_be_bytes();
    Color32::from_rgb(r, g, b)
}
impl Palette {
    pub fn contrast(
        surface: Color32,
        ink: Color32,
        highlight: Color32,
        on_highlight: Color32,
    ) -> Self {
        Self {
            ready: ink,
            bg: surface,
            panel: surface,
            ink,
            muted: ink,
            line: ink,
            edge: ink,
            blue: highlight,
            focus: ink,
            selected: surface,
            mark: highlight,
            match_ink: on_highlight,
            error: ink,
            on_blue: on_highlight,
        }
    }
    pub fn new(dark: bool, hc: bool) -> Self {
        if hc {
            use crate::windows::color;
            return Self::contrast(color(5), color(8), color(13), color(14));
        }
        if dark {
            Self {
                ready: c(0x65d8b9),
                bg: c(0x101620),
                panel: c(0x192333),
                ink: c(0xf1f4f9),
                muted: c(0xc0ccde),
                line: c(0x39475c),
                edge: c(0x94a6c2),
                blue: c(0x9ec6ff),
                focus: c(0xb4d5ff),
                selected: c(0x233e64),
                mark: c(0x694914),
                match_ink: c(0xfff1cb),
                error: c(0xffa791),
                on_blue: c(0x132647),
            }
        } else {
            Self {
                ready: c(0x087960),
                bg: c(0xeff3f9),
                panel: Color32::WHITE,
                ink: c(0x172033),
                muted: c(0x43536c),
                line: c(0xd3dce9),
                edge: c(0x657691),
                blue: c(0x194dc5),
                focus: c(0x1746b5),
                selected: c(0xdbe9ff),
                mark: c(0xffe5a0),
                match_ink: c(0x563700),
                error: c(0xa53017),
                on_blue: Color32::WHITE,
            }
        }
    }
}
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w.max(1.), h.max(1.)))
}
pub fn text(ui: &Ui, p: Pos2, s: impl ToString, size: f32, ink: Color32) {
    ui.painter()
        .text(p, Align2::LEFT_CENTER, s, FontId::proportional(size), ink);
}
pub fn box_shape(ui: &Ui, r: Rect, fill: Color32, stroke: Color32) {
    ui.painter()
        .rect(r, 12., fill, Stroke::new(1., stroke), StrokeKind::Inside);
}

pub fn symbol(ui: &Ui, center: Pos2, kind: &str, ink: Color32, scale: f32) {
    let at = |x: f32, y: f32| center + vec2(x, y) * scale;
    let stroke = Stroke::new(1.55 * scale, ink);
    let line = |pts: &[(f32, f32)]| {
        ui.painter().add(Shape::line(
            pts.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    let circle = |x, y, r| {
        ui.painter().circle_stroke(at(x, y), r * scale, stroke);
    };
    match kind {
        "Search" => {
            circle(-1.5, -1.5, 6.7);
            line(&[(3.4, 3.4), (8., 8.)]);
        }
        "Settings" => {
            for (x, y) in [(-3., -4.), (3., 4.)] {
                line(&[(-9., y), (x - 1.8, y)]);
                circle(x, y, 1.8);
                line(&[(x + 1.8, y), (9., y)]);
            }
        }
        "Rescan" => {
            for sign in [1., -1.] {
                line(&[
                    (-7. * sign, -8. * sign),
                    (-7. * sign, -3. * sign),
                    (-2. * sign, -3. * sign),
                ]);
                let points: Vec<_> = (0..=14)
                    .map(|i| {
                        let a = 3.56 + i as f32 * 0.19;
                        (a.cos() * 7.5 * sign, a.sin() * 7.5 * sign)
                    })
                    .collect();
                line(&points);
            }
        }
        "Copy path" => {
            line(&[(-5., 3.), (-7., 3.), (-7., -7.), (3., -7.), (3., -5.)]);
            ui.painter().rect_stroke(
                Rect::from_two_pos(at(-3., -3.), at(7., 7.)),
                2.,
                stroke,
                StrokeKind::Middle,
            );
        }
        "Clear" => {
            line(&[(-5., -5.), (5., 5.)]);
            line(&[(-5., 5.), (5., -5.)]);
        }
        "Details" | "Results" => {
            ui.painter().rect_stroke(
                Rect::from_two_pos(at(-8., -7.), at(8., 7.)),
                1.,
                stroke,
                StrokeKind::Middle,
            );
            line(&[(2., -7.), (2., 7.)]);
        }
        "Error" => {
            circle(0., 0., 8.);
            line(&[(0., -5.), (0., 1.)]);
            line(&[(0., 3.), (0., 5.)]);
        }
        _ => {
            line(&[
                (-9., -6.),
                (-3., -6.),
                (-1., -3.),
                (9., -3.),
                (9., 6.),
                (-9., 6.),
                (-9., -6.),
            ]);
            line(&[(-9., -2.), (9., -2.)]);
        }
    }
}
pub fn button(ui: &mut Ui, r: Rect, label: &str, p: Palette, primary: bool) -> bool {
    let res = ui
        .interact(
            r,
            Id::unique(if primary && label == "Choose folder" {
                "Start picker"
            } else if label == "Results" {
                "Details"
            } else {
                label
            }),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    res.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), label));
    let hovered = res.hovered() || res.is_pointer_button_down_on();
    let secondary = matches!(label, "Copy path" | "Details" | "Results");
    let bg = if primary {
        p.blue
    } else if hovered {
        p.selected
    } else if secondary {
        p.panel
    } else {
        Color32::TRANSPARENT
    };
    let ink = if primary {
        p.on_blue
    } else if secondary {
        p.ink
    } else if hovered || label == "Choose folder" {
        p.focus
    } else {
        p.muted
    };
    ui.painter().rect(
        r,
        8.,
        bg,
        if secondary {
            Stroke::new(1., p.edge)
        } else {
            Stroke::NONE
        },
        StrokeKind::Inside,
    );
    if res.has_focus() {
        ui.painter().rect_stroke(
            r.expand(3.),
            10.,
            Stroke::new(2., p.focus),
            StrokeKind::Inside,
        );
    }
    if label == "Clear" {
        symbol(ui, r.center(), label, ink, 1.1);
    } else {
        let change = label == "Choose folder" && !primary;
        let title = if change { "Change" } else { label };
        let font = FontId::proportional(if primary || secondary { 15. } else { 14. });
        let g = ui.painter().layout_no_wrap(title.into(), font, ink);
        let center = r.center() - vec2(g.size().x / 2., 0.);
        if !change {
            symbol(ui, center - vec2(5., 0.), label, ink, 0.92);
        }
        ui.painter().galley(
            center + vec2(if change { 0. } else { 14. }, -g.size().y / 2.),
            g,
            ink,
        );
    }
    res.clicked()
}
pub fn accessible(ui: &mut Ui, r: Rect, label: &str, ink: Color32, size: f32) {
    ui.place(
        r,
        Label::new(RichText::new(label).color(ink).size(size))
            .wrap()
            .selectable(false),
    );
}

pub fn file_type(path: &std::path::Path) -> (&'static str, &'static str, Color32) {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "pdf" => ("PDF", "PDF document", c(0xc72d42)),
        "xlsx" | "xls" => ("XLS", "Excel spreadsheet", c(0x087556)),
        "csv" => ("CSV", "Comma-separated values", c(0x087556)),
        "doc" | "docx" => ("DOC", "Word document", c(0x245bd8)),
        "ppt" | "pptx" => ("PPT", "PowerPoint presentation", c(0xb94310)),
        "txt" => ("TXT", "Text document", c(0x52637d)),
        "png" | "jpeg" | "jpg" => ("IMG", "Image file", c(0x7742be)),
        "zip" => ("ZIP", "ZIP archive", c(0x955610)),
        _ => ("FILE", "File", c(0x52637d)),
    }
}
pub fn icon(ui: &Ui, r: Rect, path: &std::path::Path, p: Palette) {
    let (tag, _, tint) = file_type(path);
    let scale = r.height() / 32.;
    let pen = Stroke::new(
        1.25 * scale,
        if p.panel == p.bg {
            p.ink
        } else if p.panel.r() < 128 {
            tint.lerp_to_gamma(Color32::WHITE, 0.53)
        } else {
            tint
        },
    );
    let point = |x, y| r.min + vec2(x, y) * scale;
    let outline = vec![
        point(4., 0.),
        point(19., 0.),
        point(27., 8.),
        point(27., 32.),
        point(4., 32.),
    ];
    ui.painter().add(Shape::convex_polygon(
        outline,
        tint.gamma_multiply(0.07),
        pen,
    ));
    ui.painter().add(Shape::line(
        vec![point(19., 0.), point(19., 8.), point(27., 8.)],
        pen,
    ));
    let badge = Rect::from_min_size(point(0., 14.), vec2(24., 12.) * scale);
    ui.painter().rect_filled(badge, 2., tint);
    ui.painter().text(
        badge.center(),
        Align2::CENTER_CENTER,
        tag,
        FontId::proportional(8.5 * scale),
        Color32::WHITE,
    );
}
// Proleptic Gregorian calendar, with March as month zero.
pub fn timestamp(t: Option<std::time::SystemTime>, full: bool) -> String {
    stamp(t, full, crate::windows::civil::local)
}
pub fn utc(t: Option<std::time::SystemTime>) -> String {
    stamp(t, true, |_| None)
}
fn stamp(
    t: Option<std::time::SystemTime>,
    full: bool,
    convert: fn(crate::windows::civil::Date) -> Option<crate::windows::civil::Date>,
) -> String {
    use crate::windows::civil::Date;
    let Some(t) = t else {
        return "Unknown".into();
    };
    let delta = match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or_default(),
        Err(e) => {
            -i64::try_from(e.duration().as_secs()).unwrap_or_default()
                - i64::from(e.duration().subsec_nanos() > 0)
        }
    };
    let days = delta.div_euclid(86400) + 719468;
    let era = days.div_euclid(146097);
    let d = days.rem_euclid(146097);
    let years = (d - d / 1460 + d / 36524 - d / 146096) / 365;
    let year_day = d - (365 * years + years / 4 - years / 100);
    let m = (5 * year_day + 2) / 153;
    let day = year_day - (153 * m + 2) / 5 + 1;
    let year = 400 * era + years + i64::from(m >= 10);
    let s = delta.rem_euclid(86400);
    let utc = Date {
        year: year as u16,
        month: ((m + 2) % 12 + 1) as u16,
        day: day as u16,
        hour: (s / 3600) as u16,
        minute: (s / 60 % 60) as u16,
        second: (s % 60) as u16,
        ..Default::default()
    };
    let local = convert(utc);
    let d = local.unwrap_or(utc);
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .get(usize::from(d.month.saturating_sub(1)))
    .copied()
    .unwrap_or_default();
    let mut date = format!("{month} {}, {}", d.day, d.year);
    if full {
        date.push_str(&format!("  {:02}:{:02}", d.hour, d.minute));
    }
    if local.is_none() {
        date.push_str(" UTC");
    } else if full {
        date.push_str(" local");
    }
    date
}

#[test]
fn ui_3_f7_both_formats_mark_fallback() {
    let t = Some(std::time::UNIX_EPOCH);
    assert_eq!(stamp(t, false, |_| None), "Jan 1, 1970 UTC");
    assert_eq!(stamp(t, true, |_| None), "Jan 1, 1970  00:00 UTC");
    assert_eq!(timestamp(None, true), "Unknown");
}
pub fn shortened(ui: &Ui, s: &str, sz: f32, width: f32) -> String {
    let (a, b) = truncate(ui, s, sz, width);
    if a == b {
        s.into()
    } else {
        format!("{}…{}", s.get(..a).unwrap_or(""), s.get(b..).unwrap_or(""))
    }
}
fn truncate(ui: &Ui, s: &str, sz: f32, width: f32) -> (usize, usize) {
    let fits = |t: &str| {
        ui.painter()
            .layout_no_wrap(t.into(), FontId::proportional(sz), Color32::WHITE)
            .size()
            .x
            <= width
    };
    if fits(s) {
        return (s.len(), s.len());
    }
    let boundaries: Vec<_> = s.char_indices().map(|(i, _)| i).chain([s.len()]).collect();
    let parts = |n: usize| {
        let end = (n / 3).min(22);
        (
            boundaries.get(n - end).copied().unwrap_or(0),
            boundaries
                .get(boundaries.len().saturating_sub(end + 1))
                .copied()
                .unwrap_or(s.len()),
        )
    };
    let (mut lo, mut hi) = (0, boundaries.len());
    while lo + 1 < hi {
        let m = (hi + lo) / 2;
        let (l, r) = parts(m);
        if fits(&format!(
            "{}…{}",
            s.get(..l).unwrap_or(""),
            s.get(r..).unwrap_or("")
        )) {
            lo = m;
        } else {
            hi = m;
        }
    }
    parts(lo)
}
// Work from the leaf. Skip the common tail, then keep just enough
// components to distinguish this copy from each of its namesakes.
pub fn difference(hit: &Hit, hits: &[Hit], root: &std::path::Path) -> Option<String> {
    let parent = |h: &Hit| {
        h.path
            .parent()
            .unwrap_or(root)
            .strip_prefix(root.parent().unwrap_or(root))
            .unwrap_or(root)
            .to_path_buf()
    };
    let peers = || {
        hits.iter()
            .filter(|other| !std::ptr::eq(*other, hit) && other.name == hit.name)
    };
    let mut siblings = peers();
    let one = siblings.next()?;
    let path = parent(hit);
    let common = |other: &Hit| {
        path.components()
            .rev()
            .zip(parent(other).components().rev())
            .take_while(|(a, b)| a == b)
            .count()
    };
    let first = common(one);
    let shared = siblings.map(common);
    let (skip, keep) = shared.fold((first, first), |(lo, hi), n| (lo.min(n), hi.max(n)));
    let mut parts: Vec<_> = path
        .components()
        .rev()
        .skip(skip)
        .take(keep - skip + 1)
        .collect();
    if parts.is_empty() {
        return Some(path.display().to_string());
    }
    parts.reverse();
    let part: std::path::PathBuf = parts.iter().collect();
    let before = if path.components().count() > keep + 1 {
        "…  /  "
    } else {
        ""
    };
    let after = if skip > 0 { "  /  …" } else { "" };
    Some(format!(
        "{before}{}{after}",
        part.to_string_lossy().replace('\\', "  /  ")
    ))
}

// When two clipped labels share their visible ends, expose the part that
// separates them. Keep the complete name and path in the accessibility tree.
fn distinction<'a>(value: &str, peers: impl Iterator<Item = &'a str>) -> Option<String> {
    if value.chars().count() < 28 {
        return None;
    }
    let at = peers
        .filter(|s| *s != value)
        .map(|s| {
            s.chars()
                .zip(value.chars())
                .take_while(|(x, y)| x == y)
                .count()
        })
        .max()?;
    let len = value.chars().count();
    if at < 10 || at + 8 >= len {
        return None;
    }
    Some(format!(
        "…{}…",
        value.chars().skip(at - 8).take(17).collect::<String>()
    ))
}
#[test]
fn ui_3_long_names_expose_distinction() {
    for (a, b) in [("North", "South"), ("ไทย", "จีน"), ("文件", "报告")] {
        let label = |x: &str| format!("{}{x}{}.pdf", "a".repeat(80), "z".repeat(80));
        let other = label(b);
        assert!(
            distinction(&label(a), std::iter::once(other.as_str())).is_some_and(|s| s.contains(a))
        );
    }
}
fn filename(ui: &Ui, hit: &Hit, hits: &[Hit], r: Rect, p: Palette) {
    use egui::text::LayoutJob;
    let mut job = LayoutJob::default();
    let (l, b) = truncate(ui, &hit.name, 17., r.width());
    if b > l
        && let Some(d) = distinction(&hit.name, hits.iter().map(|h| h.name.as_str()))
    {
        let clue = shortened(ui, &d, 17., r.width() * 0.65);
        let prefix = shortened(ui, &hit.name, 17., r.width() * 0.31);
        text(
            ui,
            pos2(r.left(), r.center().y),
            format!("{prefix}  {clue}"),
            17.,
            p.ink,
        );
        return;
    }
    let mut append = |s: &str, marked: bool| {
        job.append(
            s,
            0.,
            TextFormat {
                font_id: FontId::proportional(17.),
                underline: if marked {
                    Stroke::new(1., p.match_ink)
                } else {
                    Stroke::NONE
                },
                color: if marked { p.match_ink } else { p.ink },
                background: if marked { p.mark } else { Color32::TRANSPARENT },
                ..Default::default()
            },
        )
    };
    for (i, ch) in hit.name.char_indices() {
        if i == l && b != l {
            append("…", false);
        }
        if i >= l && i < b {
            continue;
        }
        if let Some(part) = hit.name.get(i..i + ch.len_utf8()) {
            append(part, hit.spans.iter().any(|&[a, z]| a <= i && i < z));
        }
    }
    let g = ui.painter().layout_job(job);
    ui.painter().with_clip_rect(r).galley(r.min, g, p.ink);
}
// The same ID is needed before layout (refresh) and during widget interaction.
pub fn row_id(hit: &Hit) -> Id {
    Id::unique("result").with((&hit.id, &hit.path))
}

pub fn row(
    ui: &mut Ui,
    hit: &Hit,
    hits: &[Hit],
    root: &std::path::Path,
    selected: bool,
    matched: &str,
    p: Palette,
) -> Response {
    // A visible slot can represent a different file after a full refresh.
    // Key keyboard focus to the file, including its path for hard links.
    // https://docs.rs/egui/0.38.1/egui/struct.Id.html#method.with
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), ROW));
    let id = row_id(hit);
    let res = ui.interact(r, id, Sense::click());
    let scope = root.parent().unwrap_or(root);
    let parent = hit
        .path
        .strip_prefix(scope)
        .unwrap_or(&hit.path)
        .parent()
        .unwrap_or(std::path::Path::new(""))
        .to_string_lossy();
    // Use the full relative parent before visual truncation. Two immediate
    // parents can have the same name as well.
    let distinction_path = difference(hit, hits, root);
    let difference = distinction_path.as_deref();
    let label = if !matched.is_empty() {
        format!("{} in {parent}, matched folder {matched}", hit.name)
    } else if difference.is_some() {
        format!("{} in {parent}", hit.name)
    } else {
        hit.name.clone()
    };
    res.widget_info(|| {
        WidgetInfo::selected(Role::ListBoxOption, ui.is_enabled(), selected, &label)
    });
    ui.ctx().accesskit_node_builder(res.id, |n| {
        n.set_label(label);
        n.set_description(atlas::display_name(hit.path.as_os_str()).into_owned());
        n.set_selected(selected);
    });
    if selected || res.hovered() {
        ui.painter().rect_filled(
            r.shrink2(vec2(4., 1.)),
            5.,
            if selected { p.selected } else { p.bg },
        );
    }
    if selected {
        ui.painter()
            .rect_filled(rect(r.left() + 4., r.top() + 8., 4., 36.), 2., p.blue);
    }
    if res.has_focus() {
        ui.painter().rect_stroke(
            r.shrink(2.),
            5.,
            Stroke::new(2., p.focus),
            StrokeKind::Inside,
        );
    }
    icon(
        ui,
        rect(r.left() + 16., r.top() + 11., 26., 30.),
        &hit.path,
        p,
    );
    let x = r.left() + 60.;
    let end = if ui.ctx().content_rect().width() >= 1060. {
        let x = r.right() - 136.;
        text(
            ui,
            pos2(x, r.center().y),
            timestamp(hit.modified, false),
            13.,
            p.muted,
        );
        x - 16.
    } else {
        r.right() - 16.
    };
    let name = rect(x, r.top() + 6., end - x, 22.);
    filename(ui, hit, hits, name, p);
    let short = hit
        .path
        .strip_prefix(root)
        .ok()
        .and_then(|s| s.parent())
        .filter(|s| !s.as_os_str().is_empty())
        .unwrap_or_else(|| root.file_name().map(std::path::Path::new).unwrap_or(root));
    let folder = short.to_string_lossy().replace('\\', "  /  ");
    let original = difference.unwrap_or(&folder);
    // Reserve a separate, highlighted slot for the search clue. Neither
    // truncation nor a duplicate-name disambiguator can hide it.
    let y = r.top() + 37.;
    // When the entire breadcrumb fits, mark its actual component inline.
    // Preserve the dedicated clue for long or disambiguated paths.
    if !matched.is_empty()
        && difference.is_none()
        && let Some((lead, tail)) = folder.rsplit_once(matched)
        && (lead.is_empty() || lead.ends_with("  /  "))
        && (tail.is_empty() || tail.starts_with("  /  "))
    {
        let shape = |s: &str, c| {
            ui.painter()
                .layout_no_wrap(s.into(), FontId::proportional(14.), c)
        };
        let before = shape(lead, p.muted);
        let mark = shape(matched, p.match_ink);
        let after = shape(tail, p.muted);
        if before.size().x + mark.size().x + after.size().x + 8. <= name.width() {
            let bounds = rect(x + before.size().x, y - 9., mark.size().x + 8., 18.);
            ui.painter().rect_filled(bounds, 3., p.mark);
            for (start, g, color) in [
                (x, before, p.muted),
                (bounds.left() + 4., mark, p.match_ink),
                (bounds.right(), after, p.muted),
            ] {
                ui.painter()
                    .galley(pos2(start, y - g.size().y / 2.), g, color);
            }
            return res;
        }
    }
    let mut path_x = x;
    if !matched.is_empty() {
        let only = original == matched;
        let width = if only {
            name.width()
        } else {
            name.width() * 0.48
        };
        let clue = shortened(ui, matched, 14., width - 8.);
        let g = ui
            .painter()
            .layout_no_wrap(clue, FontId::proportional(14.), p.match_ink);
        let bounds = rect(x, y - 9., g.size().x + 8., 18.);
        ui.painter().rect_filled(bounds, 3., p.mark);
        ui.painter()
            .galley(pos2(x + 4., y - g.size().y / 2.), g, p.match_ink);
        if only {
            return res;
        }
        path_x = bounds.right() + 8.;
    }
    let width = (end - path_x).max(0.);
    let mut path = shortened(ui, original, 14., width);
    if difference.is_some() && path != original {
        let parent = hit
            .path
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or_default();
        if let Some(clue) = distinction(
            parent,
            hits.iter()
                .filter(|h| h.name == hit.name)
                .filter_map(|h| h.path.parent()?.to_str()),
        ) {
            path = shortened(ui, &clue, 14., width);
        }
    }
    text(
        ui,
        pos2(path_x, y),
        path,
        14.,
        if difference.is_some() {
            p.focus
        } else {
            p.muted
        },
    );
    res
}
