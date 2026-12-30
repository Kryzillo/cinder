//! Readings that take more rights than the app has: the processor's own temperature, energy and limit registers, and
//! the motherboard's sensor chip. On Linux the kernel's drivers hand most of these out and the root helper reads the
//! rest; on Windows nothing does without a kernel driver. Cinder uses PawnIO (a signed driver the user installs
//! themself) and never talks to it from the app: a small service of Cinder's own, started on request and running as
//! SYSTEM from an administrators-only folder, is the driver's only client. It sets nothing but case fan speeds,
//! and those only while the user has that switched on (`fans`; the few bytes that reading a sensor chip takes writing
//! are in `superio`), takes no requests from anyone, and publishes what it read once a second as a status file the app picks up (`status`).
//!
//! The decoding (`intel`, `amd`, `superio`) knows nothing of Windows: it works over the three traits in `bus`, which
//! the service implements over PawnIO (`pawnio`) and the tests over made-up hardware.

pub mod amd;
pub mod boards;
pub mod bus;
pub mod cpuid;
pub mod fans;
pub mod intel;
pub mod pawnio;
pub mod service;
pub mod setup;
pub mod status;
pub mod superio;
