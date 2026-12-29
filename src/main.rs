#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod app;
mod native;
mod storage;
mod worker;

fn main() {
    pulse_ui::run("Eject", app::App::new);
}
