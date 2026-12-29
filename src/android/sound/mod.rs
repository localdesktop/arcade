//! The sound of the games: they play to what they take for PulseAudio (`core::sound`), and it plays
//! with AAudio.

use std::{ffi::c_void, path::Path, sync::Arc, time::Duration};

use anyhow::{ensure, Result};
use ndk::audio::{
    AudioCallbackResult, AudioDirection, AudioFormat, AudioPerformanceMode, AudioSharingMode,
    AudioStream, AudioStreamBuilder, Clockid,
};
use rustix::time::{clock_gettime, ClockId};

pub use crate::core::sound::Sound;
use crate::core::sound::{duration, Engine, Frame, RATE};

impl Sound {
    /// Serves the programs that connect to `socket`, which is made here.
    pub fn start(socket: &Path) -> Result<Self> {
        Self::start_with(socket, Box::new(|engine| Ok(Box::new(open(engine)?))))
    }
}

fn open(engine: &Arc<Engine>) -> Result<AudioStream> {
    // This is the thread that hands the sound over, so it should not wait for the games.
    let _ = rustix::process::setpriority_process(None, -16);

    let (player, watcher) = (engine.clone(), engine.clone());
    let mut full = false;
    let stream = AudioStreamBuilder::new()?
        .direction(AudioDirection::Output)
        .format(AudioFormat::PCM_Float)
        .sample_rate(RATE as i32)
        .channel_count(2)
        .sharing_mode(AudioSharingMode::Shared)
        .performance_mode(AudioPerformanceMode::None)
        .data_callback(Box::new(move |stream, data: *mut c_void, frames| {
            // SAFETY: AAudio gives room for this many frames of the format above.
            let out = unsafe {
                std::slice::from_raw_parts_mut(data as *mut Frame, frames.max(0) as usize)
            };
            // At the start it fills its buffer at once. That is silence, as the streams could not
            // follow.
            full |= stream.frames_written() >= stream.buffer_size_in_frames() as i64;
            if full {
                player.fill(out, delay(stream));
            } else {
                out.fill([0.0; 2]);
            }
            AudioCallbackResult::Continue
        }))
        .error_callback(Box::new(move |_, error| {
            log::warn!("sound: {error}");
            watcher.lost();
        }))
        .open_stream()?;
    let (rate, channels, format) = (stream.sample_rate(), stream.channel_count(), stream.format());
    ensure!(
        (rate, channels, format) == (RATE as i32, 2, AudioFormat::PCM_Float),
        "AAudio gave {rate} Hz, {channels} channels, {format:?}"
    );
    stream.request_start()?;
    log::info!(
        "sound: device {}, bursts of {}, a buffer of {}",
        stream.device_id(),
        stream.frames_per_burst(),
        stream.buffer_size_in_frames()
    );
    Ok(stream)
}

/// Until the next frame written is heard.
fn delay(stream: &AudioStream) -> Duration {
    let written = stream.frames_written();
    let Ok(known) = stream.timestamp(Clockid::Monotonic) else {
        // Not yet: as if the buffer were full.
        return duration(stream.buffer_size_in_frames().max(0) as usize, RATE);
    };
    let now = clock_gettime(ClockId::Monotonic);
    let since = now.tv_sec as i64 * 1_000_000_000 + now.tv_nsec as i64 - known.time_nanoseconds;
    let queued = (written - known.frame_position) * 1_000_000_000 / RATE as i64;
    Duration::from_nanos((queued - since).clamp(0, 1_000_000_000) as u64)
}
