//! Safe Kobo hardware abstractions.

/// Audiobook playback through Kobo's firmware-owned A2DP audio HAL.
#[cfg(feature = "device-write")]
pub mod audio;
/// Read-only battery observation. Not gated: it reads two text files and
/// changes nothing.
pub mod battery;
/// Bluetooth control through the firmware-owned BlueZ service.
#[cfg(feature = "device-write")]
pub mod bluetooth;
/// The sleep-cover hall sensor. Read-only and never grabbed, so unlike
/// [`input`] it needs no write feature: watching a magnet takes nothing away
/// from the stock reader.
pub mod cover;
#[cfg(feature = "device-write")]
pub mod display;
/// Exclusive touch ownership. Available only with `device-write`, because a
/// grab takes the panel away from the stock reader. Front light brightness.
/// Behind `device-write`, because it changes something the owner can see,
/// though only a register on the light driver, which a reboot restores.
#[cfg(feature = "device-write")]
pub mod frontlight;
pub mod gesture;
/// The physical buttons and the orientation channel, read without a grab.
/// Not gated: like [`cover`], watching the node takes nothing away from the
/// stock reader.
pub mod gpio;
#[cfg(feature = "device-write")]
pub mod input;
/// A keyboard connected to the reader, read without a grab. Not gated, for
/// the reason [`gpio`] is not: listening to a keyboard takes nothing away
/// from the stock reader, and the simulator types through the same decoder.
pub mod keys;
/// Putting the network back after a handoff. Available only with
/// `device-write`, because it starts processes this program did not create.
#[cfg(feature = "device-write")]
pub mod network;
/// NickelMenu's start window, which a session waits out before stopping Nickel.
pub mod nickel_menu;
pub mod observe;
pub mod power_source;
pub mod probe;
/// Stopping and restarting the stock reader. Available only with
/// `device-write`, because it acts on a process this program did not create.
#[cfg(feature = "device-write")]
pub mod reader;
pub mod refresh;
/// Putting the kernel to sleep under a running session. Behind
/// `device-write`, because it powers the radio off and suspends the device.
#[cfg(feature = "device-write")]
pub mod sleep;
/// Wi-Fi control through the firmware-owned supplicant.
#[cfg(feature = "device-write")]
pub mod wifi;
/// Noticing that this process has been asked to stop, so that everything it
/// took from the device is given back before it goes.
pub use kobo_abi::stop;
pub mod soc_watchdog;
pub mod supervisor;
pub mod surface;
/// Read-only observation of memory, processor use and running processes,
/// from `/proc`. Not gated: it reads text files and changes nothing.
pub mod system;
pub mod touch;

pub use battery::Battery;
#[cfg(feature = "device-write")]
pub use display::{DisplayError, DisplaySession, RefreshTiming, OWNER_UNLOCK_PHRASE};
pub use observe::{observe_touch, ObserveError, TouchObservation};
pub use probe::{probe_device, ProbeError};
pub use refresh::{Backend, Rect, RefreshIntent, RefreshPlan, UpdateMarker};
pub use surface::{read_region, RegionPlacement, RegionSnapshot, SurfaceError, SurfaceGeometry};
pub use touch::{ContactReporting, InputEvent32, TouchDecoder, TouchEvent};

#[cfg(feature = "device-write")]
mod wifi_process;
