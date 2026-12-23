//! `sync-audio-rattle` library crate.
//!
//! Provides a real-time Windows WASAPI dual-device audio synchronizer engineered
//! to stay locked under heavy RAM/CPU pressure, with a companion formal kernel
//! specification in `rattle-spec/` written in Anthropic's Rattle language.

pub mod calibration;
pub mod config;
pub mod dsp;
pub mod engine;
pub mod gui;
pub mod rt_mem;
pub mod sync_core;
pub mod wasapi;
