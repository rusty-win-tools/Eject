use crate::{
    activity::{Phase, Rate},
    storage::{Drive, Identity},
    worker::{Command, Outcome, Snapshot, Worker},
};
use pulse_ui::{self as ui, Palette, Shell, eframe, egui::*};
use std::time::Duration;

pub struct App {
    shell: Shell,
    page: usize,
    worker: Worker,
    view: Snapshot,
    refreshing: bool,
    selected: Option<Identity>,
    confirmation: Option<Identity>,
    pending: bool,
    outcome: Option<Outcome>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, shell: Shell) -> Self {
        Self {
            shell,
            page: 0,
            worker: Worker::start(&cc.egui_ctx),
            view: Snapshot::default(),
            refreshing: true,
            selected: None,
            confirmation: None,
            pending: false,
            outcome: None,
        }
    }

    fn poll(&mut self) {
        if let Some(result) = self.worker.outcomes.take() {
            self.pending = false;
            self.outcome = Some(result);
        }
        if let Some(view) = self.worker.snapshots.take() {
            self.refreshing = false;
            self.view = view;
        }
        if let Some(result) = &self.outcome
            && result.approved
            && self
                .view
                .drives
                .iter()
                .any(|d| d.id.number == result.number || d.id.interface == result.interface)
        {
            self.outcome = None;
        }
    }

    fn refresh(&mut self) {
        if self.refreshing || self.pending || self.confirmation.is_some() {
            return;
        }
        match self.worker.send(Command::Refresh) {
            Ok(()) => {
                self.refreshing = true;
                self.outcome = None;
            }
            Err(e) => self.shell.notice(e.to_string()),
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let heading = if self.page == 0 {
            "External drives"
        } else {
            "Disk activity"
        };
        ui::header(ui, heading, |ui| {
            if ui
                .add_enabled(!self.pending && !self.refreshing, Button::new("Refresh"))
                .on_hover_text("Check for device changes  (F5)")
                .clicked()
            {
                self.refresh();
            }
            if self.pending || self.refreshing {
                ui.spinner();
                ui.label(ui::small(
                    t,
                    if self.pending {
                        "Waiting for Windows"
                    } else {
                        "Checking devices"
                    },
                ));
            } else if self.view.error.is_none() {
                ui::badge(ui, t, "Auto refresh");
            }
        });
        if let Some(result) = &self.outcome {
            let mut close = false;
            ui::panel(ui, t, |ui| {
                ui.horizontal(|ui| {
                    close = ui::glyph_button(ui, "\u{e711}", "Dismiss").clicked();
                    let color = if result.approved { t.accent } else { t.warning };
                    ui.add(Label::new(RichText::new(&result.message).color(color)).wrap());
                });
            });
            if close {
                self.outcome = None;
            }
        }
        if self.pending {
            ui.colored_label(
                t.warning,
                "Keep the device connected until Windows confirms safe removal.",
            );
        }
        if let Some(issue) = &self.view.counter_error {
            ui.colored_label(t.warning, format!("Removal paused. {issue}"));
        }
    }

    fn drives(&mut self, ui: &mut Ui) {
        let t = self.shell.t;
        let drives = &self.view.drives;
        let mut selected = drives
            .iter()
            .position(|d| Some(&d.id) == self.selected.as_ref())
            .unwrap_or(0);
        let can_review = !self.pending && !self.refreshing && self.confirmation.is_none();
        table_row(
            ui,
            t,
            ["Device", "Mounts", "Activity", "Read / s", "Write / s"],
            true,
            false,
        );
        ScrollArea::vertical()
            .id_salt("devices")
            .max_height((ui.available_height() * 0.28).max(92.))
            .show_rows(ui, ui::ROW, drives.len(), |ui, rows| {
                for i in rows {
                    let drive = &drives[i];
                    let id = &drive.id;
                    let active = &drive.activity;
                    let read = speed(active.rate(), |r| r.read);
                    let written = speed(active.rate(), |r| r.written);
                    let name = id.name();
                    let mounts = id.mounts();
                    let row = table_row(
                        ui,
                        t,
                        [&name, &mounts, active.phase().label(), &read, &written],
                        false,
                        selected == i,
                    )
                    .on_hover_text(format!(
                        "{name}\n{mounts}\n{}   ·   {}",
                        id.connection(),
                        ui::bytes(id.bytes)
                    ));
                    if row.clicked() {
                        selected = i;
                    }
                    row.context_menu(|ui| {
                        copy_action(ui, "Copy device name", &name);
                        copy_action(ui, "Copy disk interface", &id.interface);
                        if can_review
                            && drive.ready().is_ok()
                            && ui.button("Safely remove…").clicked()
                        {
                            selected = i;
                            self.confirmation = Some(id.clone());
                            ui.close();
                        }
                    });
                }
            });
        let drive = &drives[selected];
        self.selected = Some(drive.id.clone());
        let ready = can_review && drive.ready().is_ok();
        if ready && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::E)) {
            self.confirmation = self.selected.clone();
        }
        ScrollArea::vertical()
            .id_salt(("details", self.page, selected))
            .show(ui, |ui| {
                ui::panel(ui, t, |ui| {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if drive.blocked.is_none() && drive.id.mapping.is_some() {
                                ui.add_enabled_ui(ready, |ui| {
                                    if ui::primary(ui, t, "Safely remove…")
                                        .on_hover_text("Review this device  (Ctrl+E)")
                                        .clicked()
                                    {
                                        self.confirmation = self.selected.clone();
                                    }
                                });
                            } else {
                                ui::badge(ui, t, "Monitor only");
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(Label::new(ui::section(drive.id.name())).truncate())
                                    .on_hover_text(drive.id.name());
                            });
                        });
                    });
                    let phase = drive.activity.phase();
                    ui.horizontal_wrapped(|ui| {
                        ui::badge(ui, t, drive.id.connection());
                        ui.label(ui::small(t, ui::bytes(drive.id.bytes)));
                        ui.separator();
                        let color = if phase == Phase::Idle {
                            t.accent
                        } else {
                            t.warning
                        };
                        ui.colored_label(color, phase.label());
                        ui.label(ui::small(t, phase.guidance()));
                    });
                    if let Some(reason) = &drive.blocked {
                        ui.colored_label(t.warning, reason);
                    }
                });
                if self.page == 0 {
                    volumes(ui, t, drive);
                } else {
                    activity(ui, t, drive);
                }
            });
    }

    fn confirm(&mut self, ctx: &Context) {
        let Some(id) = self.confirmation.as_ref() else {
            return;
        };
        if !self
            .view
            .drives
            .iter()
            .any(|drive| drive.id == *id && drive.ready().is_ok())
        {
            self.confirmation = None;
            self.shell
                .notice("Removal cancelled. The device or its activity changed.");
            return;
        }
        let mut confirm = false;
        let t = self.shell.t;
        let close = ui::dialog(ctx, t, "Safely remove this device?", |ui| {
            ui.label(id.name());
            ui.label(ui::small(
                t,
                format!(
                    "{}   ·   {}   ·   Partitions: {}",
                    id.connection(),
                    ui::bytes(id.bytes),
                    id.partitions.len()
                ),
            ));
            ScrollArea::vertical().max_height(120.).show(ui, |ui| {
                ui.add(Label::new(id.mounts()).wrap());
            });
            ui.colored_label(
                t.warning,
                "All volumes on this physical device will disconnect.",
            );
            ui.label("Save your work and close open files. Keep the drive connected until Windows approves removal.");
            let mut cancel = false;
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                confirm = ui::primary(ui, t, "Confirm safe removal").clicked();
            });
            cancel || confirm
        });
        if confirm {
            match self.worker.send(Command::Confirm(Box::new(id.clone()))) {
                Ok(()) => {
                    self.pending = true;
                    self.outcome = None;
                }
                Err(e) => self.shell.notice(e.to_string()),
            }
        }
        if close {
            self.confirmation = None;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll();
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
            self.refresh();
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[("\u{e88e}", "Drives"), ("\u{e9d9}", "Activity")],
            "F5  Refresh\nCtrl+E  Review removal",
        );
        let t = self.shell.t;
        ui::body(t).show(ctx, |ui| {
            self.header(ui);
            if let Some(error) = &self.view.error {
                ui::empty(ui, t, "\u{e7ba}", "Cannot verify storage", error);
                ui.label(ui::small(
                    t,
                    "Check the Windows storage provider and refresh. No removal is available.",
                ));
            } else if self.view.drives.is_empty() {
                if self.refreshing {
                    ui::empty(
                        ui,
                        t,
                        "\u{e721}",
                        "Looking for drives",
                        "Checking Windows disk and partition information.",
                    );
                } else {
                    empty(ui, t);
                }
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
                self.drives(ui);
            }
        });
        self.confirm(ctx);
        self.shell.finish(ctx);
    }
}

fn table_row(ui: &mut Ui, t: Palette, data: [&str; 5], header: bool, selected: bool) -> Response {
    ui::row(
        ui,
        t,
        &[
            (data[0], 0.30, Align::Min),
            (data[1], 0.17, Align::Min),
            (data[2], 0.17, Align::Min),
            (data[3], 0.18, Align::Max),
            (data[4], 0.18, Align::Max),
        ],
        header,
        selected,
    )
}

fn copy_action(ui: &mut Ui, label: &str, value: &str) {
    if ui.button(label).clicked() {
        ui.ctx().copy_text(value.to_owned());
        ui.close();
    }
}

fn identity_field(ui: &mut Ui, t: Palette, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(ui::small(t, label));
        if ui::glyph_button(ui, "\u{e8c8}", "Copy").clicked() {
            ui.ctx().copy_text(value.to_owned());
        }
        ui.add(Label::new(value).truncate().selectable(true))
            .on_hover_text(value);
    });
}

fn volumes(ui: &mut Ui, t: Palette, drive: &Drive) {
    for part in &drive.id.partitions {
        let mounts = part.mounts();
        let label = if mounts.is_empty() {
            "Not mounted"
        } else {
            &mounts
        };
        ui::panel(ui, t, |ui| {
            let heading = format!("{label}   ·   Partition {}", part.partition_number);
            ui.add(Label::new(ui::section(heading)).wrap())
                .context_menu(|ui| {
                    if !mounts.is_empty() {
                        copy_action(ui, "Copy mount points", &mounts);
                    }
                });
            match drive.filesystems.get(&part.partition_number) {
                Some(Ok(fs)) => {
                    let label = if fs.label.is_empty() {
                        "Unlabeled"
                    } else {
                        &fs.label
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui::badge(ui, t, &fs.format);
                        ui.label(label);
                        ui.label(ui::small(
                            t,
                            format!("{} free of {}", ui::bytes(fs.free), ui::bytes(fs.total)),
                        ));
                    });
                    let used = fs.total.saturating_sub(fs.free) as f32 / fs.total.max(1) as f32;
                    ui::meter(ui, t, used, if used > 0.9 { t.warning } else { t.accent });
                }
                other => {
                    ui.label(ui::small(
                        t,
                        format!(
                            "{} partition   ·   Filesystem unavailable",
                            ui::bytes(part.size)
                        ),
                    ));
                    if let Some(Err(error)) = other {
                        ui.colored_label(t.warning, error);
                    }
                }
            }
        });
    }
    ui::panel(ui, t, |ui| {
        ui.label(ui::section("Device mapping"));
        identity_field(ui, t, "Disk interface", &drive.id.interface);
        if let Some(mapping) = &drive.id.mapping {
            identity_field(ui, t, "Disk instance", &mapping.disk_id);
            identity_field(ui, t, "Removal target", &mapping.target_id);
        }
    });
}

fn speed(rate: Option<Rate>, value: impl FnOnce(Rate) -> u64) -> String {
    rate.map_or_else(|| "—".into(), |r| ui::bytes(value(r)))
}

fn activity(ui: &mut Ui, t: Palette, drive: &Drive) {
    let activity = &drive.activity;
    let history = &activity.recent;
    let peak = history
        .iter()
        .map(|r| r.read.max(r.written))
        .max()
        .unwrap_or(0);
    ui::panel(ui, t, |ui| {
        ui.label(ui::section("Physical disk transfers"));
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                t.series[0],
                format!("Read   {}/s", speed(activity.rate(), |r| r.read)),
            );
            ui.colored_label(
                t.series[2],
                format!("Write   {}/s", speed(activity.rate(), |r| r.written)),
            );
            let queue = activity
                .queue()
                .map_or_else(|| "—".into(), |n| n.to_string());
            ui.label(ui::small(t, format!("Queue   {queue}")));
        });
        if activity.phase() != Phase::Unavailable && history.len() > 1 {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 128.), Sense::hover());
            let draw = ui.painter();
            draw.rect_filled(rect, ui::RADIUS, t.surface);
            let area = rect.shrink(8.);
            for i in 0..=4 {
                let y = area.top() + area.height() * i as f32 / 4.;
                draw.hline(area.x_range(), y, Stroke::new(1_f32, t.line));
            }
            for (write, color) in [(false, t.series[0]), (true, t.series[2])] {
                let points = history
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let value = if write { r.written } else { r.read };
                        let x = i as f32 / (history.len() - 1) as f32;
                        let y = value as f32 / peak.max(1) as f32;
                        pos2(
                            area.left() + x * area.width(),
                            area.bottom() - y * area.height(),
                        )
                    })
                    .collect();
                draw.add(Shape::line(points, Stroke::new(2_f32, color)));
            }
            ui.label(ui::small(
                t,
                format!(
                    "Last {} samples   ·   Peak {}/s   ·   All partitions",
                    history.len(),
                    ui::bytes(peak)
                ),
            ));
        } else {
            ui.label(ui::small(t, activity.phase().guidance()));
        }
        ui.label(ui::small(t, "An idle disk can still have open documents or cached writes. Windows makes the final decision."));
    });
}

fn empty(ui: &mut Ui, t: Palette) {
    ui::empty(
        ui,
        t,
        "\u{e88e}",
        "No removable drives detected",
        "Connect USB storage or insert a removable card. Windows storage is checked every six seconds.",
    );
    ui::panel(ui, t, |ui| {
        ui.label(ui::section("Before you unplug"));
        ui.label("Finish copying, save your work and close open files. Wait for the entire disk to go idle, then review the removal request.");
        ui.label(ui::small(t, "Boot and system disks are excluded. Eject never forces removal or bypasses a Windows veto."));
    });
}
