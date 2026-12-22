pub mod app_state;
pub mod catalog;
pub mod cli;
#[cfg(windows)]
pub mod exec;
pub mod json;
pub mod log;
pub mod storage;
#[cfg(windows)]
pub mod ui;

#[cfg(windows)]
mod accessibility;
