pub mod app_store;
pub mod appearance;
pub mod awake;
pub mod battery;
pub mod cable_link;
pub mod callers;
pub mod desk;
pub mod developer;
pub mod discovery;
pub mod fonts;
pub mod memory;
pub mod navigation;
pub mod notices;
pub mod opening;
pub mod outbox;
pub mod power;
pub mod print;
pub mod reader_settings;
pub mod ssh_hardening;
#[cfg(unix)]
pub mod storage;
pub mod sweep;
pub mod swipe;
pub mod switcher;
pub mod text_entry;
pub mod time_format;
pub mod time_zone;

#[cfg(test)]
mod state_names;
