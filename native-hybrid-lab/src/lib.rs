// SPDX-License-Identifier: AGPL-3.0-or-later
//! Versioned transport media callback boundary; no platform viewer or device.
pub mod adapter;

// Independent process integration is opt-in. The original comparator stays
// intact unless the loopback feature is built.
extern crate self as tailremote_hybrid_pcm_lab;
#[cfg(feature="loopback")]mod signal;
#[cfg(feature="loopback")]mod wire;
#[cfg(feature="loopback")]mod scheduler;
#[cfg(feature="loopback")]mod proxy;
#[cfg(feature="loopback")]mod receiver;
#[cfg(feature="loopback")]
#[path="../../native-quinn-lab/src/auth.rs"]mod auth;
#[cfg(feature="loopback")]pub mod loopback;

#[cfg(feature="loopback")]mod wgc_source;
