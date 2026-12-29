use crate::{
    native::{self, Mapping},
    storage::{self, Drive, Identity},
};
use anyhow::{Context, Result, bail};
use pulse_ui::{Latest, egui};
use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

const REFRESH: Duration = Duration::from_secs(6);

#[derive(Default, Clone)]
pub struct Snapshot {
    pub drives: Vec<Drive>,
    pub error: Option<String>,
    pub counter_error: Option<String>,
}

pub struct Outcome {
    pub approved: bool,
    pub message: String,
    pub number: u32,
    pub interface: String,
}

pub enum Command {
    Refresh,
    Confirm(Box<Identity>),
}

pub struct Worker {
    commands: SyncSender<Command>,
    pub snapshots: Arc<Latest<Snapshot>>,
    pub outcomes: Arc<Latest<Outcome>>,
}

impl Worker {
    pub fn start(ctx: &egui::Context) -> Self {
        let (commands, rx) = mpsc::sync_channel(1);
        let worker = Self {
            commands,
            snapshots: Latest::new(ctx),
            outcomes: Latest::new(ctx),
        };
        let snapshots = worker.snapshots.clone();
        let outcomes = worker.outcomes.clone();
        if let Err(error) = thread::Builder::new()
            .name("Storage".into())
            .spawn(move || monitor(rx, snapshots, outcomes))
        {
            worker.snapshots.post(Snapshot {
                error: Some(format!("Could not start the storage monitor: {error}")),
                ..Snapshot::default()
            });
        }
        worker
    }

    pub fn send(&self, command: Command) -> Result<()> {
        self.commands
            .try_send(command)
            .map_err(|e| anyhow::anyhow!("Cannot queue the request: {e}"))
    }
}

fn refresh(previous: &[Drive]) -> Snapshot {
    match storage::discover() {
        Ok(mut drives) => {
            for drive in &mut drives {
                if let Some(old) = previous.iter().find(|d| d.id == drive.id) {
                    drive.activity = old.activity.clone();
                }
            }
            Snapshot {
                drives,
                ..Snapshot::default()
            }
        }
        Err(e) => Snapshot {
            error: Some(format!("{e:#}")),
            ..Snapshot::default()
        },
    }
}

fn sample(view: &mut Snapshot) {
    if view.drives.is_empty() {
        return;
    }
    let samples = storage::samples();
    view.counter_error = samples.as_ref().err().map(|e| format!("{e:#}"));
    for drive in &mut view.drives {
        drive.activity.update(
            samples
                .as_ref()
                .ok()
                .and_then(|s| s.get(&drive.id.number).copied()),
        );
    }
}

fn submit(
    confirmed: &Identity,
    before: &[Drive],
    fresh: &Snapshot,
    issue: impl FnOnce(&Identity, &Mapping) -> Result<()>,
) -> Result<()> {
    let old = before
        .iter()
        .find(|d| d.id == *confirmed)
        .context("The selected device is no longer available")?;
    old.ready()?;
    if let Some(error) = &fresh.error {
        bail!("Could not verify the device: {error}");
    }
    let drive = fresh.drives.iter().find(|d| d.id == *confirmed).context(
        "The device, its mount points or its partitions changed. Review the drive again",
    )?;
    let mapping = drive.ready()?;
    issue(&drive.id, mapping)
}

fn monitor(
    rx: Receiver<Command>,
    snapshots: Arc<Latest<Snapshot>>,
    outcomes: Arc<Latest<Outcome>>,
) {
    let mut view = Snapshot::default();
    let mut deadline = Instant::now();
    let mut command = None;
    loop {
        let mut outcome = None;
        // A confirmation always forces a new inventory and a new sample. Neither
        // the UI's last disk number nor its cached idle indication authorizes I/O.
        if command.is_some() || Instant::now() >= deadline {
            let previous = std::mem::take(&mut view.drives);
            view = refresh(&previous);
            sample(&mut view);
            deadline = Instant::now() + REFRESH;
            if let Some(Command::Confirm(id)) = command.take() {
                let result = submit(&id, &previous, &view, |id, mapping| {
                    native::request(&id.interface, id.number, id.bus, mapping)
                });
                let approved = result.is_ok();
                let message = match result {
                    Ok(()) => {
                        view.drives.retain(|d| d.id != *id);
                        format!(
                            "Windows approved removal of {} ({}). You can unplug it now.",
                            id.name(),
                            id.mounts()
                        )
                    }
                    Err(e) => format!("{} was not ejected. {e:#}", id.name()),
                };
                outcome = Some(Outcome {
                    approved,
                    message,
                    number: id.number,
                    interface: id.interface,
                });
            }
        } else {
            sample(&mut view);
        }
        snapshots.post(view.clone());
        if let Some(result) = outcome {
            outcomes.post(result);
        }
        let interval = if view.drives.is_empty() {
            REFRESH
        } else {
            Duration::from_secs(1)
        };
        command = match rx.recv_timeout(interval) {
            Ok(request) => Some(request),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{Activity, Sample};
    use std::cell::Cell;

    fn idle_drive() -> Drive {
        let mut activity = Activity::default();
        let mut sample = Sample {
            frequency: 1,
            ..Sample::default()
        };
        activity.update(Some(sample));
        sample.ticks += 3;
        activity.update(Some(sample));
        Drive {
            id: Identity {
                number: 5,
                interface: "test-interface".into(),
                name: "test-device".into(),
                bus: windows_sys::Win32::Storage::FileSystem::BusTypeUsb,
                bytes: 1024,
                mapping: Some(Mapping {
                    disk_id: "test-disk".into(),
                    target_id: "test-target".into(),
                    disk_arrival: 1,
                    target_arrival: 1,
                }),
                partitions: Vec::new(),
            },
            filesystems: Default::default(),
            blocked: None,
            activity,
        }
    }

    #[test]
    fn confirmation_is_bound_to_the_exact_device_and_fresh_idle_sample() {
        let old = [idle_drive()];
        let mut fresh = Snapshot {
            drives: old.to_vec(),
            ..Snapshot::default()
        };
        let calls = Cell::new(0);
        let fake = |_: &Identity, mapping: &Mapping| {
            calls.set(calls.get() + 1);
            assert_eq!(mapping.target_id, "test-target");
            Ok(())
        };
        let id = &old[0].id;
        fresh.drives[0].id.mapping.as_mut().unwrap().target_arrival += 1;
        assert!(submit(id, &old, &fresh, fake).is_err());
        fresh.drives[0] = idle_drive();
        fresh.drives[0].blocked = Some("Unverified volume".into());
        assert!(submit(id, &old, &fresh, fake).is_err());
        fresh.drives[0].blocked = None;
        fresh.drives[0].activity.update(Some(Sample {
            ticks: 4,
            frequency: 1,
            written: 1,
            ..Sample::default()
        }));
        assert!(submit(id, &old, &fresh, fake).is_err());
        fresh.drives[0].activity.update(None);
        assert!(submit(id, &old, &fresh, fake).is_err());
        fresh.drives.clear();
        assert!(submit(id, &old, &fresh, fake).is_err());
        assert_eq!(calls.get(), 0);
        fresh.drives.push(idle_drive());
        submit(id, &old, &fresh, fake).unwrap();
        assert_eq!(calls.get(), 1);
    }
}
