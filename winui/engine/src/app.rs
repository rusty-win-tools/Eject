use anyhow::{Context, Result, ensure};
use rusty_eject_engine::{
    activity::Sample,
    storage::{self, Drive, Identity},
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Discover,
    Sample {
        generation: u64,
    },
    Review {
        generation: u64,
        index: usize,
    },
    Eject {
        generation: u64,
        index: usize,
        ticket: u64,
        confirmed: bool,
    },
    CancelReview {
        ticket: u64,
    },
    Cancel,
}

#[derive(Default)]
pub struct Engine {
    drives: Vec<Drive>,
    generation: u64,
    review: Option<(u64, Identity)>,
    ticket: u64,
}

fn describe(d: &Drive) -> Value {
    let id = &d.id;
    let partitions: Vec<_> = id
        .partitions
        .iter()
        .map(|p| {
            let mut part = json!({"number":p.partition_number,"size":p.size,"mounts":p.mounts()});
            match d.filesystems.get(&p.partition_number) {
                Some(Ok(fs)) => {
                    part["volume"] = json!({
                        "label":fs.label,"format":fs.format,"free":fs.free,"total":fs.total,
                        "used":fs.total.saturating_sub(fs.free)
                    });
                }
                Some(Err(reason)) => part["problem"] = json!(reason),
                None => part["problem"] = json!("No verified filesystem information."),
            }
            part
        })
        .collect();
    json!({
        "title":id.name(), "mounts":id.mounts(), "connection":id.connection(),
        "size":id.bytes, "interface":id.interface, "partitions":partitions,
        "blocked":d.blocked, "mapping":id.mapping.as_ref().map(|m| json!({
            "disk":m.disk_id, "target":m.target_id
        }))
    })
}

fn checked_drive(previous: &Drive, fresh: Vec<Drive>) -> Result<Drive> {
    let mut drive = fresh.into_iter().find(|d| d.id == previous.id)
        .context("Storage changed or disconnected. Keep the device connected, refresh Drives and check the mapping again.")?;
    if drive.blocked == previous.blocked {
        drive.activity = previous.activity.clone();
    }
    Ok(drive)
}

fn observe(d: &mut Drive, sample: Option<Sample>) -> Value {
    d.activity.update(sample);
    let activity = &d.activity;
    let phase = activity.phase();
    let history: Vec<_> = activity
        .recent
        .iter()
        .map(|r| json!({"read":r.read, "write":r.written}))
        .collect();
    json!({
        "phase":phase.label(), "guidance":phase.guidance(), "queue":activity.queue(),
        "read":activity.rate().map(|r|r.read), "write":activity.rate().map(|r|r.written),
        "history":history, "blocked":d.blocked, "quiet":d.ready().is_ok()
    })
}

impl Engine {
    fn refresh(&mut self, mut fresh: Vec<Drive>) {
        let same = self.drives.len() == fresh.len()
            && self
                .drives
                .iter()
                .zip(&fresh)
                .all(|(old, next)| old.id == next.id && old.blocked == next.blocked);
        if self.generation == 0 || !same {
            self.generation += 1;
            self.review = None;
        }
        for drive in &mut fresh {
            if let Some(old) = self
                .drives
                .iter()
                .find(|d| d.id == drive.id && d.blocked == drive.blocked)
            {
                drive.activity = old.activity.clone();
            }
        }
        self.drives = fresh;
    }

    fn sample(&mut self) -> Value {
        let samples = if self.drives.is_empty() {
            Ok(Default::default())
        } else {
            storage::samples()
        };
        let problem = samples.as_ref().err().map(|e| format!("{e:#}"));
        let counters = samples.unwrap_or_default();
        let readings: Vec<_> = self
            .drives
            .iter_mut()
            .map(|drive| {
                let sample = counters.get(&drive.id.number).copied();
                let reading = observe(drive, sample);
                json!({"device":describe(drive),"reading":reading})
            })
            .collect();
        if let Some((_, id)) = &self.review
            && !self.drives.iter().any(|d| d.id == *id && d.ready().is_ok())
        {
            self.review = None;
        }
        json!({"generation":self.generation,"drives":readings,"counterError":problem,
            "ticket":self.review.as_ref().map(|(ticket,_)|ticket)})
    }

    fn approve(
        &mut self,
        generation: u64,
        index: usize,
        ticket: u64,
        confirmed: bool,
    ) -> Result<Drive> {
        let (expected, id) = self
            .review
            .take()
            .context("Review the current drive before requesting removal.")?;
        ensure!(
            confirmed && ticket == expected && generation == self.generation,
            "The drive review is no longer current."
        );
        let previous = self
            .drives
            .get(index)
            .filter(|d| d.id == id)
            .context("Drive identity changed. Review it again.")?;
        previous.ready()?;
        Ok(previous.clone())
    }

    fn submit(
        previous: &Drive,
        inventory: Vec<Drive>,
        sample: Option<Sample>,
        issue: impl FnOnce(&Drive) -> Result<()>,
    ) -> Result<Value> {
        previous.ready()?;
        let mut drive = checked_drive(previous, inventory)?;
        drive.activity.update(sample);
        drive.ready()?;
        issue(&drive)?;
        Ok(
            json!({"approved":true,"message":format!("Windows approved removal of {} ({}). You can unplug it now.", drive.id.name(),drive.id.mounts())}),
        )
    }

    fn invalidate(&mut self) {
        self.generation += 1;
        self.review = None;
        self.drives.clear();
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        match serde_json::from_value(request.clone())? {
            Request::Discover => {
                let result = storage::discover().map(|drives| {
                    self.refresh(drives);
                    self.sample()
                });
                if result.is_err() {
                    self.invalidate();
                }
                result
            }
            Request::Sample { generation } => {
                ensure!(
                    generation == self.generation && generation != 0,
                    "Refresh the device inventory."
                );
                Ok(self.sample())
            }
            Request::Cancel => {
                self.invalidate();
                Ok(json!({}))
            }
            Request::CancelReview { ticket } => {
                if self.review.as_ref().is_some_and(|(n, _)| *n == ticket) {
                    self.review = None;
                }
                Ok(json!({}))
            }
            Request::Review { generation, index } => {
                self.review = None;
                ensure!(
                    generation == self.generation,
                    "Refresh the device inventory."
                );
                let drive = self.drives.get(index).context("Select a current device.")?;
                drive.ready()?;
                self.ticket += 1;
                self.review = Some((self.ticket, drive.id.clone()));
                Ok(json!({"ticket":self.ticket,"device":describe(drive)}))
            }
            Request::Eject {
                generation,
                index,
                ticket,
                confirmed,
            } => {
                let previous = self.approve(generation, index, ticket, confirmed)?;
                // Consume the entire view even on a veto or query failure. Never retry a request.
                self.invalidate();
                let fresh = storage::discover()?;
                let sample = storage::samples()?.get(&previous.id.number).copied();
                Self::submit(&previous, fresh, sample, issue)
            }
        }
    }
}

#[cfg(not(test))]
fn issue(drive: &Drive) -> Result<()> {
    rusty_eject_engine::request_removal(drive)
}

#[cfg(test)]
fn issue(_: &Drive) -> Result<()> {
    panic!("Device requests are disabled in tests")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusty_eject_engine::{Mapping, activity::Activity};

    fn drive() -> Drive {
        Drive {
            id: Identity {
                number: 3,
                interface: "test".into(),
                name: "Synthetic".into(),
                bus: windows_sys::Win32::Storage::FileSystem::BusTypeUsb,
                bytes: 4096,
                mapping: Some(Mapping {
                    disk_id: "disk".into(),
                    target_id: "target".into(),
                    disk_arrival: 1,
                    target_arrival: 1,
                }),
                partitions: vec![],
            },
            filesystems: Default::default(),
            blocked: None,
            activity: Activity::default(),
        }
    }

    #[test]
    fn same_number_after_reconnect_never_inherits_idle_state() {
        let mut old = drive();
        let mut sample = Sample {
            frequency: 10,
            ..Sample::default()
        };
        observe(&mut old, Some(sample));
        sample.ticks = 32;
        assert_eq!(observe(&mut old, Some(sample))["quiet"], true);
        let mut new = drive();
        new.id.mapping.as_mut().unwrap().disk_arrival += 1;
        assert!(checked_drive(&old, vec![new]).is_err());
        let mut fresh = checked_drive(&old, vec![drive()]).unwrap();
        sample.ticks += 10;
        assert_eq!(observe(&mut fresh, Some(sample))["quiet"], true);
        fresh.blocked = Some("Unverified partition".into());
        sample.ticks += 10;
        assert_eq!(observe(&mut fresh, Some(sample))["quiet"], false);
        assert_eq!(observe(&mut fresh, None)["queue"], Value::Null);
    }

    #[test]
    fn stale_inventory_or_device_commands_do_not_reach_storage() {
        let mut engine = Engine {
            drives: vec![drive()],
            generation: 4,
            ..Default::default()
        };
        for request in [
            json!({"op":"sample","generation":3}),
            json!({"op":"review","generation":4,"index":0}),
            json!({"op":"eject","generation":4,"index":0,"ticket":1,"confirmed":true}),
        ] {
            assert!(engine.handle(&request).is_err());
        }
    }

    #[test]
    fn a_single_use_review_still_requires_matching_hardware_and_fresh_idle_counters() {
        let mut engine = Engine::default();
        engine.refresh(vec![drive()]);
        let mut s = Sample {
            frequency: 1,
            ..Default::default()
        };
        engine.drives[0].activity.update(Some(s));
        s.ticks = 3;
        engine.drives[0].activity.update(Some(s));
        let review = json!({"op":"review","generation":1,"index":0});
        let cancelled = engine.handle(&review).unwrap()["ticket"].as_u64().unwrap();
        let cancel = json!({"op":"cancel_review","ticket":cancelled});
        engine.handle(&cancel).unwrap();
        assert!(engine.approve(1, 0, cancelled, true).is_err());
        let ticket = engine.handle(&review).unwrap()["ticket"].as_u64().unwrap();
        engine.handle(&cancel).unwrap();
        let previous = engine.approve(1, 0, ticket, true).unwrap();
        assert!(engine.approve(1, 0, ticket, true).is_err());
        let never = |_: &Drive| -> Result<()> { panic!("unsafe request") };
        s.ticks += 1;
        let mut other = drive();
        other.id.mapping.as_mut().unwrap().target_arrival += 1;
        assert!(Engine::submit(&previous, vec![other], Some(s), never).is_err());
        assert!(Engine::submit(&previous, vec![drive()], None, never).is_err());
        assert!(
            Engine::submit(
                &previous,
                vec![drive()],
                Some(Sample { queue: 1, ..s }),
                never
            )
            .is_err()
        );
        let veto = Engine::submit(&previous, vec![drive()], Some(s), |_| {
            anyhow::bail!("Fake veto")
        });
        assert!(veto.unwrap_err().to_string().contains("Fake veto"));
        let result = Engine::submit(&previous, vec![drive()], Some(s), |d| {
            assert_eq!(d.id, previous.id);
            Ok(())
        })
        .unwrap();
        assert_eq!(result["approved"], true);
    }
}
