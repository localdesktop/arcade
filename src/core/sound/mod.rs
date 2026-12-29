//! What Linux programs take for PulseAudio: a server that speaks its protocol and mixes what they
//! play. Where the sound goes to is up to the caller.

mod mixer;
mod server;

pub use mixer::{duration, Frame, RATE};
pub use server::{Engine, Open, Sound};
