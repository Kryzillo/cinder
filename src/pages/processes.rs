//! Processes: sortable list of what's using the CPU, memory and GPU, with End process.

use crate::app::App;
use crate::procs::Proc;
use crate::sampler::{Shared, m};
use crate::theme::*;
use crate::widgets::*;
use egui::{Align2, CursorIcon, Id, Rect, Sense, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;

#[derive(Clone, Copy, PartialEq)]
pub enum Col {
    Name,
    Pid,
    Cpu,
    Mem,
    Gpu,
    Vram,
}

pub struct ProcsUi {
    pub sort: Col,
    pub desc: bool,
}

impl Default for ProcsUi {
    fn default() -> Self {
        ProcsUi { sort: Col::Cpu, desc: true }
    }
}

const MAX_ROWS: usize = 150;

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    let q = app.query.trim().to_lowercase();
    let mut list: Vec<&Proc> = data.procs.iter().filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.pid.to_string() == q).collect();
    let key = |p: &Proc| match app.procs.sort {
        Col::Cpu => p.cpu,
        Col::Mem => p.mem_mb,
        Col::Gpu => p.gpu,
        Col::Vram => p.vram_mb,
        Col::Pid => p.pid as f32,
        Col::Name => 0.0,
    };
    if app.procs.sort == Col::Name {
        list.sort_by_cached_key(|p| p.name.to_lowercase());
    } else {
        list.sort_by(|a, b| key(a).total_cmp(&key(b)));
    }
    if app.procs.desc {
        list.reverse();
    }

    let total = data.procs.len();
    let (summary, note) = texts(data);
    ui.label(egui::RichText::new(summary).font(regular(BODY)).color(pal().text3));
    ui.add_space(10.0);

    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let w = ui.available_width();
        let cols: [(Col, &str, f32); 6] = [(Col::Name, "Name", 0.0), (Col::Cpu, "CPU", 80.0), (Col::Mem, "Memory", 100.0), (Col::Gpu, "GPU", 70.0), (Col::Vram, "VRAM", 100.0), (Col::Pid, "PID", 80.0)];
        let fixed: f32 = cols.iter().map(|c| c.2).sum::<f32>() + 40.0;
        let name_w = (w - fixed).max(160.0);
        let xs: Vec<(f32, f32)> = {
            let mut x = 0.0;
            cols.iter().map(|c| {
                let cw = if c.0 == Col::Name { name_w } else { c.2 };
                let r = (x, cw);
                x += cw;
                r
            }).collect()
        };

        // header
        let (hr, _) = ui.allocate_exact_size(vec2(w, 28.0), Sense::hover());
        for (i, (col, label, _)) in cols.iter().enumerate() {
            let (x, cw) = xs[i];
            let cell = Rect::from_min_size(pos2(hr.left() + x, hr.top()), vec2(cw, hr.height()));
            let r = ui.interact(cell, Id::unique("proc-col").with(i), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            if r.clicked() {
                if app.procs.sort == *col {
                    app.procs.desc = !app.procs.desc;
                } else {
                    app.procs.sort = *col;
                    app.procs.desc = *col != Col::Name;
                }
            }
            let active = app.procs.sort == *col;
            let color = if active || r.hovered() { pal().text } else { pal().text3 };
            let caret = if !active { "" } else if app.procs.desc { icon::CARET_DOWN } else { icon::CARET_UP };
            let p = ui.painter();
            if *col == Col::Name {
                let lr = p.text(pos2(cell.left() + 4.0, cell.center().y), Align2::LEFT_CENTER, *label, medium(SMALL), color);
                p.text(pos2(lr.right() + 4.0, cell.center().y), Align2::LEFT_CENTER, caret, regular(SMALL), color);
            } else {
                let lr = p.text(pos2(cell.right() - 4.0, cell.center().y), Align2::RIGHT_CENTER, *label, medium(SMALL), color);
                p.text(pos2(lr.left() - 4.0, cell.center().y), Align2::RIGHT_CENTER, caret, regular(SMALL), color);
            }
        }
        ui.painter().hline(hr.x_range(), hr.bottom() - 0.5, Stroke::new(1.0, pal().border));

        for p in list.iter().take(MAX_ROWS) {
            let (rr, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
            // not resp.hovered(): the End button on top would take the hover away and vanish before it's clicked
            let hot_row = ui.rect_contains_pointer(rr);
            let painter = ui.painter();
            if hot_row {
                painter.rect_filled(rr, 8, pal().hover);
            }
            let cells = [
                p.name.clone(),
                format!("{}%", num(p.cpu, 1)),
                // 0: a process Cinder isn't allowed to look into
                if p.mem_mb <= 0.0 { "—".into() } else if p.mem_mb >= 1024.0 { format!("{} GB", num(p.mem_mb / 1024.0, 1)) } else { format!("{} MB", num(p.mem_mb, 0)) },
                if (p.mine || cfg!(windows)) && p.gpu >= 0.5 { format!("{}%", num(p.gpu, 0)) } else { String::new() },
                if (p.mine || cfg!(windows)) && p.vram_mb > 0.0 { format!("{} MB", num(p.vram_mb, 0)) } else { String::new() },
                p.pid.to_string(),
            ];
            for (i, text) in cells.iter().enumerate() {
                let (x, cw) = xs[i];
                let cell = Rect::from_min_size(pos2(rr.left() + x, rr.top()), vec2(cw, rr.height()));
                let hot = match i {
                    1 => p.cpu >= 25.0,
                    3 => p.gpu >= 25.0,
                    _ => false,
                };
                let color = if i == 0 || hot { pal().text } else { pal().text2 };
                if i == 0 {
                    let mut job = egui::text::LayoutJob::simple_singleline(text.clone(), regular(BODY), color);
                    job.wrap = egui::text::TextWrapping::truncate_at_width((cell.width() - 8.0).max(0.0));
                    let g = painter.layout_job(job);
                    painter.galley(pos2(cell.left() + 4.0, cell.center().y - g.size().y / 2.0), g, color);
                } else {
                    painter.text(pos2(cell.right() - 4.0, cell.center().y), Align2::RIGHT_CENTER, text, regular(BODY), color);
                }
            }
            // not on Cinder's own row: it would end without saving a running session
            if p.mine && p.pid != std::process::id() && hot_row {
                let br = Rect::from_center_size(pos2(rr.right() - 18.0, rr.center().y), vec2(28.0, 26.0));
                let b = ui.interact(br, Id::unique("end").with(p.pid), Sense::click()).on_hover_text("End process").on_hover_cursor(CursorIcon::PointingHand);
                let painter = ui.painter();
                if b.hovered() {
                    painter.rect_filled(br, 6, pal().crit.gamma_multiply(0.2));
                }
                painter.text(br.center(), Align2::CENTER_CENTER, icon::X_CIRCLE, regular(16.0), if b.hovered() { pal().crit } else { pal().text2 });
                if b.clicked() {
                    app.confirm = Some(crate::app::Confirm::EndProcess(p.pid, p.name.clone(), p.start));
                }
            }
        }
        if list.len() > MAX_ROWS {
            ui.add_space(8.0);
            ui.label(egui::RichText::new(format!("Showing the top {MAX_ROWS} of {}. Search to find others.", list.len())).font(regular(SMALL)).color(pal().text3));
        } else if list.is_empty() && total > 0 {
            ui.add_space(8.0);
            ui.label(egui::RichText::new("No processes match your search.").font(regular(BODY)).color(pal().text3));
        }
    });
    if let Some(note) = note {
        ui.add_space(8.0);
        ui.label(egui::RichText::new(note).font(regular(SMALL)).color(pal().text3));
    }
}

/// The line above the list, and the one below it about GPU use.
fn texts(data: &Shared) -> (String, Option<&'static str>) {
    // Linux: only these drivers tell what each program uses, and Intel's not on every chip or older kernel (the
    // card's own usage, which is added up from the same counts, is then unknown too)
    let per_app = cfg!(windows)
        || match data.info.gpu_driver.split(' ').next().unwrap_or_default() {
            "amdgpu" => true,
            "i915" | "xe" => data.now.gpu_asleep || data.now.v[m::GPU_USE].is_finite(),
            _ => false,
        };
    let sum = |of: fn(&Proc) -> f32| data.procs.iter().map(of).sum::<f32>();
    let mut summary = if data.procs.is_empty() { "Reading processes…".to_string() } else { format!("{} processes · {}% CPU", data.procs.len(), num(sum(|p| p.cpu), 0)) };
    if per_app && !data.procs.is_empty() {
        summary += &format!(" · {}% GPU", num(sum(|p| p.gpu).min(100.0), 0));
    }
    let note = if per_app {
        "GPU use is shown for your own apps; system processes don't share it."
    } else if data.info.gpus.len() > 1 {
        // a laptop's desktop and browser mostly run on the other one, whose driver may well tell
        "This graphics card's driver doesn't report GPU use for each program. Any GPU or VRAM figures above are from another graphics card in this PC."
    } else {
        "This graphics driver doesn't report GPU use for each program."
    };
    (summary, (cfg!(target_os = "linux") && !data.info.gpu_driver.is_empty()).then_some(note))
}

#[test]
fn cinder_doesnt_offer_to_end_itself() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    let mut offered = |pid: u32| {
        let mut data = Shared::default();
        data.procs = vec![Proc { pid, name: "example".into(), mine: true, ..Default::default() }];
        let mut pass = |events| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 600.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| show(&mut app, ui, &data));
            out.textures_delta.clear();
            out.shapes.into_iter().filter_map(|s| if let egui::Shape::Text(t) = s.shape { Some((t.galley.text().to_string(), t.pos)) } else { None }).collect::<Vec<_>>()
        };
        let row = pass(Vec::new()).into_iter().find(|t| t.0 == "example").unwrap().1;
        // the pointer over the row, which is what brings the button up
        pass(vec![egui::Event::PointerMoved(row + vec2(4.0, 4.0))]);
        pass(Vec::new()).iter().any(|t| t.0 == icon::X_CIRCLE)
    };
    assert!(offered(std::process::id() + 1));
    assert!(!offered(std::process::id()));
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn gpu_use_is_only_summed_where_the_driver_reports_it() {
        let mut data = Shared::default();
        assert_eq!(texts(&data), ("Reading processes…".into(), None));
        let p = |cpu: f32, gpu: f32| Proc { pid: 1, start: 0, name: "example".into(), cpu, mem_mb: 1.0, gpu, vram_mb: 0.0, mine: true };
        data.procs = vec![p(3.0, 40.0), p(1.0, 2.0)];
        let mut of = |driver: &str, usage: f32| {
            data.info.gpu_driver = driver.into();
            data.now.v[m::GPU_USE] = usage;
            texts(&data)
        };
        for driver in ["amdgpu 6.12.1", "i915 6.12.1", "xe 6.12.1"] {
            let (summary, note) = of(driver, 42.0);
            assert!(summary == "2 processes · 4% CPU · 42% GPU" && note.is_some_and(|n| n.contains("your own apps")), "{driver}: {summary} {note:?}");
        }
        // NVIDIA's driver with and without its library, nouveau, and an Intel chip whose driver counts nothing
        for (driver, usage) in [("NVIDIA 580.1", 97.0), ("nvidia 580.1", f32::NAN), ("nouveau 6.12.1", f32::NAN), ("i915 6.12.1", f32::NAN)] {
            let (summary, note) = of(driver, usage);
            assert!(summary == "2 processes · 4% CPU" && note.is_some_and(|n| n.contains("doesn't report") && !n.contains("another")), "{driver}: {summary} {note:?}");
        }
        // a hybrid laptop: the figures in the list are the integrated graphics', so they aren't added up as this card's
        data.info.gpus = vec![("0000:01:00.0".into(), "Example".into()), ("0000:00:02.0".into(), "Example (integrated)".into())];
        data.info.gpu_driver = "NVIDIA 580.1".into();
        let (summary, note) = texts(&data);
        assert!(summary == "2 processes · 4% CPU" && note.is_some_and(|n| n.contains("doesn't report") && n.contains("another graphics card")), "{summary} {note:?}");
    }
}
