//! zerorgb-engine: pure computation; sources of live signals are supplied by the runtime.
//! - [`effects`]: turns a `LightingMode` + time into per-LED colors.
//! - [`signals`]: live inputs (audio spectrum, ...) with subscribe-to-run lifecycle.
//! - [`fan`]: turns a `FanPolicy` + sensors into a safe duty percent.

pub mod effects;
pub mod fan;
pub mod signals;
