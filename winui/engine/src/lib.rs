#[path = r"..\..\..\src\activity.rs"]
pub mod activity;
#[path = r"..\..\..\src\native.rs"]
mod native;
#[path = r"..\..\..\src\storage.rs"]
pub mod storage;
pub use native::{FileSystem, Mapping};

pub fn request_removal(drive: &storage::Drive) -> anyhow::Result<()> {
    let mapping = drive.ready()?;
    native::request(&drive.id.interface, drive.id.number, drive.id.bus, mapping)
}
