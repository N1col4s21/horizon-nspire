//! Horizon on the TI-Nspire: Horizon's own world generator, drawn by a
//! fixed-point raycaster.
pub mod blockinfo;
pub mod game;
pub mod render;
pub mod world;

#[cfg(target_os = "horizon")]
mod calc;
