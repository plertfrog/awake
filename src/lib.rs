//! Awake keeps a Windows PC awake manually or while Claude Code is working.
//!
//! Everything outside `win` is platform-free logic with unit tests.
//! See docs/ARCHITECTURE.md.

pub mod agents;
pub mod config;
pub mod engine;
pub mod event;
pub mod hooks;
pub mod icon;
pub mod log;
pub mod sim;
pub mod update;
#[cfg(windows)]
pub mod win;
