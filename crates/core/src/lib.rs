//! Portable core of anime-levisione: streaming providers, encrypted sync,
//! the library/config store, the desktop player engine and the platform
//! agnostic [`service`] that the Android app (through `api`) and the desktop
//! GUI drive. The terminal UI lives in the sibling `anime-levisione` crate.

pub mod audio;
pub mod diagnostics;
pub mod media_error;
pub mod model;
pub mod playback;
pub mod provider;
pub mod service;
pub mod store;
pub mod sync;
pub mod update;

/// FFI surface for the Android app: `--features uniffi`.
#[cfg(feature = "uniffi")]
pub mod api;

#[cfg(all(target_os = "android", feature = "uniffi"))]
mod android;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();
