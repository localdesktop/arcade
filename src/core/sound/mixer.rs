//! All streams into one, 48 kHz stereo float. The output asks for sound at its own pace, and what it
//! takes is the clock of the streams.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use pulseaudio::protocol::{ChannelMap, ChannelPosition, ChannelVolume, SampleFormat};

pub const RATE: u32 = 48000;

/// How late the programs may be with their next piece: 20 ms, and 10 more each time that one ran
/// dry, up to 80.
const LATE: usize = RATE as usize / 50;
const LATER: usize = RATE as usize / 100;
const LATEST: usize = RATE as usize * 8 / 100;

pub type Frame = [f32; 2];

pub fn duration(frames: usize, rate: u32) -> Duration {
    Duration::from_nanos(frames as u64 * 1_000_000_000 / rate as u64)
}

/// One stream. Lengths and positions are in frames of the stream.
pub struct Voice {
    pub index: u32,
    pub client: u32,
    pub rate: u32,
    queue: VecDeque<Frame>,
    /// How much was played and written since the start. The first passes the second where a
    /// stream without `prebuf` runs dry.
    pub read: i64,
    pub written: i64,
    /// Asked from the client and not here yet, below 0 if it sent more than that.
    requested: i64,
    pub target: i64,
    late: usize,
    pub minreq: i64,
    pub prebuf: i64,
    pub max: i64,
    pub corked: bool,
    /// Waits for `prebuf` to be there.
    held: bool,
    pub draining: Option<u32>,
    pub gain: Frame,
    pub muted: bool,
    /// The last frames read. What is heard is between the two in the middle.
    history: [Frame; 4],
    phase: f64,
    dry: bool,
    pub played: u64,
    pub silent: u64,
    /// For the server to tell the client.
    pub started: bool,
    pub underflow: Option<i64>,
    /// When the last frame is heard.
    pub end: Option<Instant>,
}

impl Voice {
    pub fn new(client: u32, index: u32, rate: u32) -> Self {
        Self {
            index,
            client,
            rate,
            queue: VecDeque::new(),
            read: 0,
            written: 0,
            requested: 0,
            target: 0,
            late: LATE,
            minreq: 1,
            prebuf: 0,
            max: 0,
            corked: false,
            held: false,
            draining: None,
            gain: [1.0; 2],
            muted: false,
            history: [[0.0; 2]; 4],
            // Reads three frames first, so that the first of them is what is heard first.
            phase: 3.0,
            dry: true,
            played: 0,
            silent: 0,
            started: false,
            underflow: None,
            end: None,
        }
    }

    pub fn set_buffer(&mut self, max: i64, target: i64, prebuf: i64, minreq: i64) {
        (self.max, self.target, self.prebuf, self.minreq) = (max, target, prebuf, minreq);
        self.queue.reserve(2 * target as usize);
        self.held = prebuf > 0 && (self.queue.len() as i64) < prebuf;
    }

    /// Whether everything fitted.
    pub fn push(&mut self, frames: &[Frame]) -> bool {
        self.requested -= frames.len() as i64;
        self.end = None;
        let late = (self.read - self.written).clamp(0, frames.len() as i64) as usize;
        self.written += late as i64;
        let room = (self.max - self.queue.len() as i64).max(0) as usize;
        let fitting = room.min(frames.len() - late);
        self.queue.extend(&frames[late..late + fitting]);
        self.written += fitting as i64;
        if self.queue.len() as i64 >= self.prebuf {
            self.held = false;
        }
        late + fitting == frames.len()
    }

    pub fn flush(&mut self) {
        self.written = self.read;
        self.queue.clear();
        self.hold();
        if self.draining.is_some() {
            self.end.get_or_insert(Instant::now());
        }
    }

    pub fn hold(&mut self) {
        self.held = self.prebuf > 0;
    }

    pub fn release(&mut self) {
        self.held = false;
    }

    pub fn drain(&mut self, reply: u32) {
        self.draining = Some(reply);
        self.release();
        if self.queue.is_empty() && self.end.is_none() {
            self.end = Some(Instant::now());
        }
    }

    pub fn is_running(&self) -> bool {
        !self.corked && !self.held
    }

    /// How much to ask the client for now. `largest` is what the output takes at once: with less
    /// than that in the queue, and some more for a client that is late, the stream would run dry.
    pub fn request(&mut self, largest: usize) -> Option<i64> {
        let least = (largest + self.late) * self.rate as usize / RATE as usize;
        let least = least as i64 + 2 * self.minreq;
        let target = self.target.max(least);
        self.max = self.max.max(target);
        let missing = target - self.queue.len() as i64 - self.requested;
        let ask = missing > 0 && (self.held || missing >= self.minreq);
        ask.then(|| {
            self.requested += missing;
            missing
        })
    }

    fn next(&mut self) -> Option<Frame> {
        let frame = match self.queue.pop_front() {
            Some(it) => {
                self.started |= self.dry;
                self.dry = false;
                it
            }
            None => {
                if !self.dry && self.draining.is_none() {
                    self.underflow = Some(self.read);
                    self.late = (self.late + LATER).min(LATEST);
                }
                self.dry = true;
                if self.prebuf > 0 || self.draining.is_some() {
                    self.held = self.prebuf > 0;
                    return None;
                }
                [0.0; 2]
            }
        };
        self.read += 1;
        Some(frame)
    }

    /// Adds to `out`, whose first frame is heard at `heard`.
    fn mix(&mut self, out: &mut [Frame], heard: Instant) {
        if self.corked {
            return;
        }
        let step = self.rate as f64 / RATE as f64;
        let gain = if self.muted { [0.0; 2] } else { self.gain };
        let mut done = 0;
        'frames: for frame in out.iter_mut() {
            if self.held {
                break;
            }
            while self.phase >= 1.0 {
                let Some(next) = self.next() else {
                    self.end.get_or_insert(heard + duration(done, RATE));
                    break 'frames;
                };
                self.history.rotate_left(1);
                self.history[3] = next;
                self.phase -= 1.0;
            }
            for side in 0..2 {
                frame[side] +=
                    gain[side] * between(self.history.map(|it| it[side]), self.phase as f32);
            }
            self.phase += step;
            done += 1;
        }
        if self.dry {
            self.played = 0;
            self.silent += (out.len() - done) as u64;
        } else {
            self.silent = 0;
            self.played += done as u64;
        }
    }
}

/// Hermite interpolation from the second of the points to the third.
fn between([a, b, c, d]: [f32; 4], at: f32) -> f32 {
    let slope = (c - a) / 2.0;
    let square = a - 2.5 * b + 2.0 * c - d / 2.0;
    let cube = (d - a) / 2.0 + 1.5 * (b - c);
    ((cube * at + square) * at + slope) * at + b
}

pub struct Mixer {
    pub voices: Vec<Voice>,
    pub muted: bool,
    /// The most frames that the output took at once.
    pub largest: usize,
    /// When the end of what was mixed is heard.
    pub end: Instant,
    pub filled: Instant,
}

impl Mixer {
    pub fn new() -> Self {
        let now = Instant::now();
        // 20 ms is usual, to start with.
        Self {
            voices: Vec::new(),
            muted: false,
            largest: RATE as usize / 50,
            end: now,
            filled: now,
        }
    }

    /// The next piece for the output, which is heard after `delay`. Runs in its real-time thread.
    pub fn fill(&mut self, out: &mut [Frame], delay: Duration) {
        self.filled = Instant::now();
        let heard = self.filled + delay;
        self.end = heard + duration(out.len(), RATE);
        self.largest = self.largest.max(out.len()).min(RATE as usize / 4);
        out.fill([0.0; 2]);
        for voice in &mut self.voices {
            voice.mix(out, heard);
        }
        let volume = if self.muted { 0.0 } else { 1.0 };
        for sample in out.as_flattened_mut() {
            *sample = (*sample * volume).clamp(-1.0, 1.0);
        }
    }

    pub fn latency(&self) -> Duration {
        self.end.saturating_duration_since(Instant::now())
    }

    pub fn is_running(&self) -> bool {
        self.voices.iter().any(Voice::is_running)
    }
}

pub fn gain(volume: &ChannelVolume) -> Frame {
    let volumes = volume.channels();
    let left = volumes.first().map_or(1.0, |it| it.to_linear());
    [left, volumes.get(1).map_or(left, |it| it.to_linear())]
}

/// From the samples of a client to stereo.
pub struct Decoder {
    format: SampleFormat,
    /// How much of each channel goes to the left and the right.
    sides: Vec<Frame>,
    /// Part of a frame.
    rest: Vec<u8>,
}

impl Decoder {
    /// Nothing for formats that are not used by anyone here.
    pub fn new(format: SampleFormat, map: &ChannelMap) -> Option<Self> {
        use ChannelPosition::*;
        use SampleFormat::*;
        if !matches!(format, U8 | S16Le | S24Le | S24In32Le | S32Le | Float32Le) {
            return None;
        }
        let mut sides: Vec<Frame> = map
            .into_iter()
            .map(|it| match it {
                FrontLeft | FrontLeftOfCenter => [1.0, 0.0],
                FrontRight | FrontRightOfCenter => [0.0, 1.0],
                RearLeft | SideLeft | TopFrontLeft | TopRearLeft => [0.7, 0.0],
                RearRight | SideRight | TopFrontRight | TopRearRight => [0.0, 0.7],
                _ => [0.7, 0.7],
            })
            .collect();
        for side in 0..2 {
            let sum: f32 = sides.iter().map(|it| it[side]).sum();
            let scale = if sides.len() == 1 { sum } else { sum.max(1.0) };
            sides.iter_mut().for_each(|it| it[side] /= scale.max(f32::MIN_POSITIVE));
        }
        (!sides.is_empty()).then(|| Self { format, sides, rest: Vec::new() })
    }

    pub fn frame_size(&self) -> usize {
        self.format.bytes_per_sample() * self.sides.len()
    }

    pub fn decode(&mut self, bytes: &[u8]) -> Vec<Frame> {
        self.rest.extend(bytes);
        let whole = self.rest.len() - self.rest.len() % self.frame_size();
        let size = self.format.bytes_per_sample();
        let frames = self.rest[..whole].chunks_exact(self.frame_size()).map(|frame| {
            let mut out = [0.0; 2];
            for (sample, side) in frame.chunks_exact(size).zip(&self.sides) {
                let sample = sample_from(self.format, sample);
                out[0] += sample * side[0];
                out[1] += sample * side[1];
            }
            out
        });
        let frames = frames.collect();
        self.rest.drain(..whole);
        frames
    }
}

fn sample_from(format: SampleFormat, bytes: &[u8]) -> f32 {
    const FULL: f32 = 2147483648.0;
    match (format, bytes) {
        (SampleFormat::U8, &[a]) => (a as f32 - 128.0) / 128.0,
        (SampleFormat::S16Le, &[a, b]) => i16::from_le_bytes([a, b]) as f32 / 32768.0,
        // In 32 bits it is the lower 24 of them.
        (SampleFormat::S24Le, &[a, b, c]) | (SampleFormat::S24In32Le, &[a, b, c, _]) => {
            i32::from_le_bytes([0, a, b, c]) as f32 / FULL
        }
        (SampleFormat::S32Le, &[a, b, c, d]) => i32::from_le_bytes([a, b, c, d]) as f32 / FULL,
        (SampleFormat::Float32Le, &[a, b, c, d]) => {
            let sample = f32::from_le_bytes([a, b, c, d]);
            // Infinite ones, or huge ones on the way, would become noise for all streams.
            if sample.is_finite() {
                sample.clamp(-100.0, 100.0)
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(rate: u32, prebuf: i64) -> Voice {
        let mut voice = Voice::new(0, 0, rate);
        voice.set_buffer(100_000, 2000, prebuf, 100);
        voice
    }

    fn mix(mixer: &mut Mixer, frames: usize) -> Vec<Frame> {
        let mut out = vec![[9.0; 2]; frames];
        mixer.fill(&mut out, Duration::ZERO);
        out
    }

    fn sine(rate: u32, frames: usize) -> Vec<Frame> {
        let angle = 440.0 * std::f64::consts::TAU / rate as f64;
        (0..frames).map(|it| [(it as f64 * angle).sin() as f32 * 0.5; 2]).collect()
    }

    #[test]
    fn the_same_rate_is_left_as_it_is() {
        let mut mixer = Mixer::new();
        let sine = sine(RATE, 1000);
        let mut voice = voice(RATE, 1);
        assert!(voice.push(&sine));
        mixer.voices.push(voice);
        let out = mix(&mut mixer, 900);
        assert_eq!(out, sine[..900]);
        // The interpolation needs two more.
        assert_eq!(mixer.voices[0].read, 902);
    }

    #[test]
    fn other_rates_keep_pitch_and_speed() {
        for rate in [8000, 11025, 22050, 44100, 96000] {
            let mut mixer = Mixer::new();
            let mut voice = voice(rate, 1);
            voice.push(&sine(rate, rate as usize));
            mixer.voices.push(voice);
            let out = mix(&mut mixer, RATE as usize / 2);
            let read = mixer.voices[0].read;
            assert!((read - rate as i64 / 2).abs() <= 3, "{rate}: {read}");
            let angle = 440.0 * std::f64::consts::TAU / RATE as f64;
            let error = (100..out.len())
                .map(|it| (out[it][0] - (it as f64 * angle).sin() as f32 * 0.5).abs())
                .fold(0.0, f32::max);
            assert!(error < 0.01, "{rate}: {error}");
        }
    }

    #[test]
    fn streams_add_up_and_stay_in_range() {
        let mut mixer = Mixer::new();
        for (level, gain) in [([0.25, 0.9], 1.0), ([0.5, 0.9], 0.5)] {
            let mut voice = voice(RATE, 1);
            voice.gain = [gain, 1.0];
            voice.push(&[level; 500]);
            mixer.voices.push(voice);
        }
        assert_eq!(mix(&mut mixer, 100)[50], [0.5, 1.0]);
        mixer.voices[0].muted = true;
        assert_eq!(mix(&mut mixer, 100)[50], [0.25, 0.9]);
        mixer.muted = true;
        assert_eq!(mix(&mut mixer, 100)[50], [0.0; 2]);
        assert_eq!(mixer.voices[0].read, 300 + 2);
    }

    #[test]
    fn running_dry_waits_for_prebuf() {
        let mut mixer = Mixer::new();
        let mut voice = voice(RATE, 50);
        assert_eq!(voice.request(0), Some(2000));
        voice.push(&[[0.5; 2]; 49]);
        mixer.voices.push(voice);
        assert_eq!(mix(&mut mixer, 100)[90], [0.0; 2]);
        assert_eq!(mixer.voices[0].read, 0);

        mixer.voices[0].push(&[[0.5; 2]; 1]);
        let out = mix(&mut mixer, 100);
        assert_eq!((out[40], out[99]), ([0.5; 2], [0.0; 2]));
        let voice = &mut mixer.voices[0];
        assert!(voice.started);
        assert_eq!((voice.read, voice.underflow), (50, Some(50)));
        assert_eq!(voice.request(0), Some(50));
        assert_eq!(voice.request(0), None);
        assert!(!voice.is_running());
    }

    #[test]
    fn without_prebuf_the_clock_goes_on() {
        let mut mixer = Mixer::new();
        mixer.voices.push(voice(RATE, 0));
        mix(&mut mixer, 100);
        let voice = &mut mixer.voices[0];
        assert_eq!((voice.read, voice.written), (102, 0));
        voice.push(&[[0.5; 2]; 150]);
        assert_eq!((voice.queue.len(), voice.written), (48, 150));

        // What comes after a flush is heard in full.
        mix(&mut mixer, 100);
        let voice = &mut mixer.voices[0];
        voice.flush();
        voice.push(&[[0.5; 2]; 150]);
        assert_eq!(voice.queue.len(), 150);
        voice.drain(1);
        voice.flush();
        assert!(voice.end.is_some());
    }

    #[test]
    fn requests_are_for_what_was_played_or_flushed() {
        let mut mixer = Mixer::new();
        let mut voice = voice(RATE, 1);
        assert_eq!(voice.request(0), Some(2000));
        voice.push(&[[0.5; 2]; 2000]);
        mixer.voices.push(voice);
        mix(&mut mixer, 50);
        assert_eq!(mixer.voices[0].request(0), None);
        mix(&mut mixer, 100);
        assert_eq!(mixer.voices[0].request(0), Some(152));
        mixer.voices[0].flush();
        assert_eq!(mixer.voices[0].request(0), Some(1848));
        // An output that takes 2000 at once needs more than the client had in mind.
        assert_eq!(mixer.voices[0].request(2000), Some(1160));
    }

    #[test]
    fn too_much_is_refused() {
        let mut voice = voice(RATE, 1);
        voice.max = 100;
        assert!(!voice.push(&[[0.5; 2]; 101]));
        assert_eq!(voice.written, 100);
    }

    #[test]
    fn formats() {
        use SampleFormat::*;
        let cases: [(_, &[u8]); 6] = [
            (U8, &[64]),
            (S16Le, &[0, 0xc0]),
            (S24Le, &[0, 0, 0xc0]),
            (S24In32Le, &[0, 0, 0xc0, 0]),
            (S32Le, &[0, 0, 0, 0xc0]),
            (Float32Le, &[0, 0, 0, 0xbf]),
        ];
        for (format, bytes) in cases {
            let mut decoder = Decoder::new(format, &ChannelMap::mono()).unwrap();
            assert_eq!(decoder.decode(bytes), [[-0.5; 2]], "{format:?}");
        }
        let mut decoder = Decoder::new(Float32Le, &ChannelMap::mono()).unwrap();
        assert_eq!(decoder.decode(&f32::MAX.to_le_bytes()), [[100.0; 2]]);
        assert_eq!(decoder.decode(&f32::NAN.to_le_bytes()), [[0.0; 2]]);
        assert!(Decoder::new(Alaw, &ChannelMap::mono()).is_none());
        assert!(Decoder::new(U8, &ChannelMap::empty()).is_none());
    }

    #[test]
    fn channels() {
        use ChannelPosition::*;
        let mut stereo = Decoder::new(SampleFormat::U8, &ChannelMap::stereo()).unwrap();
        // The second frame comes in two parts.
        assert_eq!(stereo.decode(&[192, 128, 128]), [[0.5, 0.0]]);
        assert_eq!(stereo.decode(&[192]), [[0.0, 0.5]]);

        let map = ChannelMap::new([FrontLeft, FrontRight, FrontCenter, Lfe, RearLeft, RearRight]);
        let mut surround = Decoder::new(SampleFormat::U8, &map).unwrap();
        let [left, right] = surround.decode(&[0; 6])[0];
        assert!((left + 1.0).abs() < 1e-6 && (right + 1.0).abs() < 1e-6);
        assert_eq!(surround.decode(&[128, 255, 128, 128, 128, 255])[0][0], 0.0);
    }
}
