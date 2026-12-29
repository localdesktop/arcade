//! The protocol of PulseAudio, as much of it as Wine and the tools of PulseAudio use.

use std::{
    any::Any,
    collections::HashMap,
    ffi::CString,
    fs,
    io::{ErrorKind, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex, MutexGuard,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

use anyhow::{anyhow, Context, Result};
use pulseaudio::protocol::{self as pulse, stream::BufferAttr, *};
use rustix::event::{poll, PollFd, PollFlags};

use super::mixer::{duration, gain, Decoder, Frame, Mixer, Voice, RATE};

const SINK: u32 = 0;
const SINK_NAME: &str = "localarcade";
/// Some games expect a space in the name.
const SINK_DESCRIPTION: &str = "Local Desktop Arcade";

const HEADER: usize = 20;
const COMMAND: u32 = u32::MAX;
const MAX_STREAMS: usize = 64;
/// Of what a client did not read yet.
const MAX_BACKLOG: usize = 1024 * 1024;

const TICK: Duration = Duration::from_millis(10);
/// How long the output stays open with nothing to play, as opening it takes time.
const LINGER: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(2);
/// Without being asked for sound for this long, the output is broken.
const STUCK: Duration = Duration::from_secs(2);

/// Opens the output, which then calls [`Engine::fill`] until it is dropped.
pub type Open = Box<dyn FnMut(&Arc<Engine>) -> Result<Box<dyn Any>> + Send>;

/// What the output and the server share.
pub struct Engine {
    mixer: Mutex<Mixer>,
    waker: UnixStream,
    lost: AtomicBool,
    paused: AtomicBool,
    stopped: AtomicBool,
}

impl Engine {
    /// The next piece of sound, of which the first frame is heard after `delay`.
    pub fn fill(&self, out: &mut [Frame], delay: Duration) {
        let mut mixer = self.mixer();
        let running = mixer.is_running();
        mixer.fill(out, delay);
        drop(mixer);
        if running {
            self.wake();
        }
    }

    /// The output is gone and has to be opened again.
    pub fn lost(&self) {
        self.lost.store(true, Relaxed);
        self.wake();
    }

    fn mixer(&self) -> MutexGuard<'_, Mixer> {
        self.mixer.lock().unwrap_or_else(|it| it.into_inner())
    }

    fn wake(&self) {
        // Does not block. When it is full, the server wakes up anyway.
        let _ = (&self.waker).write(&[0]);
    }
}

/// Runs until it is dropped.
pub struct Sound {
    engine: Arc<Engine>,
    thread: Option<JoinHandle<()>>,
    socket: PathBuf,
}

impl Sound {
    pub fn start_with(socket: &Path, open: Open) -> Result<Self> {
        if let Some(folder) = socket.parent() {
            fs::create_dir_all(folder)?;
        }
        // Of an earlier run.
        let _ = fs::remove_file(socket);
        let listener = UnixListener::bind(socket).with_context(|| socket.display().to_string())?;
        listener.set_nonblocking(true)?;
        let (waker, woken) = UnixStream::pair()?;
        waker.set_nonblocking(true)?;
        woken.set_nonblocking(true)?;
        let engine = Arc::new(Engine {
            mixer: Mutex::new(Mixer::new()),
            waker,
            lost: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        });
        let shared = engine.clone();
        let server = move || {
            let mut server = Server {
                engine: shared,
                listener,
                woken,
                clients: HashMap::new(),
                next: 0,
                open,
                output: None,
                opened: None,
                wanted: Instant::now(),
                tick: Instant::now(),
            };
            server.run();
        };
        let thread = thread::Builder::new().name("sound".into()).spawn(server)?;
        Ok(Self { engine, thread: Some(thread), socket: socket.into() })
    }

    pub fn set_muted(&self, muted: bool) {
        self.engine.mixer().muted = muted;
    }

    /// Closes the output and stops the clock of all streams.
    pub fn pause(&self) {
        self.set_paused(true);
    }

    pub fn resume(&self) {
        self.set_paused(false);
    }

    fn set_paused(&self, paused: bool) {
        self.engine.paused.store(paused, Relaxed);
        self.engine.wake();
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.engine.stopped.store(true, Relaxed);
        self.engine.wake();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(&self.socket);
    }
}

struct Client {
    socket: UnixStream,
    input: Vec<u8>,
    output: Vec<u8>,
    /// 0 until it said hello.
    version: u16,
    decoders: HashMap<u32, Decoder>,
}

impl Client {
    /// Whether it is still there.
    fn receive(&mut self) -> bool {
        let mut buffer = [0; 64 * 1024];
        match self.socket.read(&mut buffer) {
            Ok(0) => false,
            Ok(size) => {
                self.input.extend(&buffer[..size]);
                true
            }
            Err(error) => matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted),
        }
    }

    fn send(&mut self) -> bool {
        while !self.output.is_empty() {
            match self.socket.write(&self.output) {
                Ok(size) => drop(self.output.drain(..size)),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(_) => return false,
            }
        }
        self.output.len() < MAX_BACKLOG
    }

    /// The next whole message: its channel and what is in it.
    fn message(&mut self) -> Result<Option<(u32, Vec<u8>)>> {
        let Some(header) = self.input.first_chunk::<HEADER>() else { return Ok(None) };
        let word = |at: usize| u32::from_be_bytes([0, 1, 2, 3].map(|it| header[at + it]));
        let (length, channel) = (word(0) as usize, word(4));
        anyhow::ensure!(length <= MAX_MEMBLOCKQ_LENGTH, "a message of {length} bytes");
        let end = HEADER + length;
        if self.input.len() < end {
            return Ok(None);
        }
        let message = self.input[HEADER..end].to_vec();
        self.input.drain(..end);
        Ok(Some((channel, message)))
    }

    fn reply(&mut self, seq: u32, reply: &impl CommandReply) {
        let _ = write_reply_message(&mut self.output, seq, reply, self.version);
    }

    fn done(&mut self, seq: u32) {
        let _ = write_ack_message(&mut self.output, seq);
    }

    fn event(&mut self, event: Command) {
        let _ = write_command_message(&mut self.output, COMMAND, &event, self.version);
    }
}

struct Server {
    engine: Arc<Engine>,
    listener: UnixListener,
    woken: UnixStream,
    clients: HashMap<u32, Client>,
    /// Number of the next client or stream.
    next: u32,
    open: Open,
    output: Option<Box<dyn Any>>,
    /// When opening it was last tried.
    opened: Option<Instant>,
    /// When there was last something to play.
    wanted: Instant,
    /// Up to when the timer has played, without an output.
    tick: Instant,
}

impl Server {
    fn run(&mut self) {
        while !self.engine.stopped.load(Relaxed) {
            let timeout = self.play();
            self.tell();
            if let Err(error) = self.listen(timeout) {
                log::error!("sound: {error:#}");
                thread::sleep(TICK);
            }
        }
        self.close();
    }

    /// The `ndk` crate panics when AAudio fails to close, as it does if its service died.
    fn close(&mut self) {
        let output = self.output.take();
        if catch_unwind(AssertUnwindSafe(|| drop(output))).is_err() {
            log::warn!("sound: the output did not close");
        }
    }

    /// Looks after the output, or stands in for it. Returns when to do that again.
    fn play(&mut self) -> Option<Duration> {
        let now = Instant::now();
        if self.engine.lost.swap(false, Relaxed) && self.output.is_some() {
            log::info!("sound: the output is gone");
            self.close();
        }
        if self.engine.paused.load(Relaxed) {
            self.close();
            (self.opened, self.tick) = (None, now);
            return None;
        }
        let (running, filled) = {
            let mixer = self.engine.mixer();
            (mixer.is_running(), mixer.filled)
        };
        if running {
            self.wanted = now;
        } else if now - self.wanted > LINGER {
            self.close();
            self.opened = None;
        }
        if self.output.is_some() {
            if self.opened.is_none_or(|it| now - it.max(filled) < STUCK) {
                // Often enough to notice that nothing happens any more.
                return Some(if running { STUCK } else { LINGER });
            }
            log::warn!("sound: the output is stuck");
            self.close();
        }
        if !running {
            self.tick = now;
            return None;
        }
        if self.opened.is_none_or(|it| now - it > RETRY) {
            self.opened = Some(now);
            match (self.open)(&self.engine) {
                Ok(output) => {
                    self.output = Some(output);
                    return Some(STUCK);
                }
                Err(error) => log::warn!("sound: {error:#}"),
            }
        }
        // Without an output the timer is the clock.
        let mut now = Instant::now();
        if now.saturating_duration_since(self.tick) > 10 * TICK {
            self.tick = now;
        }
        while self.tick <= now {
            let mut out = [[0.0; 2]; (RATE / 100) as usize];
            let mut mixer = self.engine.mixer();
            mixer.fill(&mut out, self.tick.saturating_duration_since(now));
            self.tick += TICK;
            now = Instant::now();
        }
        Some(self.tick - now)
    }

    /// Tells the clients what happened to their streams, and asks for more.
    fn tell(&mut self) {
        let engine = self.engine.clone();
        let mut mixer = engine.mixer();
        let (now, largest) = (Instant::now(), mixer.largest);
        for voice in &mut mixer.voices {
            let Some(client) = self.clients.get_mut(&voice.client) else { continue };
            if std::mem::take(&mut voice.started) {
                client.event(Command::Started(voice.index));
            }
            if let Some(at) = voice.underflow.take() {
                let size = client.decoders.get(&voice.index).map_or(1, Decoder::frame_size) as i64;
                let (channel, offset) = (voice.index, at * size);
                client.event(Command::Underflow(Underflow { channel, offset }));
            }
            request(client, voice, largest);
            if voice.end.is_some_and(|it| it <= now) {
                if let Some(seq) = voice.draining.take() {
                    client.done(seq);
                }
            }
        }
    }

    /// Until a client says something, the output played something, or it is time.
    fn listen(&mut self, timeout: Option<Duration>) -> Result<()> {
        self.clients.retain(|id, client| {
            let stays = client.send();
            if !stays {
                forget(&self.engine, *id);
            }
            stays
        });
        let drained = {
            let mixer = self.engine.mixer();
            let draining = mixer.voices.iter().filter(|it| it.draining.is_some());
            draining.filter_map(|it| it.end).min()
        };
        let drained = drained.map(|it| it.saturating_duration_since(Instant::now()));
        let timeout = match timeout.into_iter().chain(drained).min() {
            // Rounded up, not to spin for the rest of it.
            Some(it) => it.as_millis() as i32 + 1,
            None => -1,
        };

        let ids: Vec<u32> = self.clients.keys().copied().collect();
        let mut fds = vec![
            PollFd::new(&self.woken, PollFlags::IN),
            PollFd::new(&self.listener, PollFlags::IN),
        ];
        fds.extend(self.clients.values().map(|it| {
            let more = if it.output.is_empty() { PollFlags::empty() } else { PollFlags::OUT };
            PollFd::new(&it.socket, PollFlags::IN | more)
        }));
        match poll(&mut fds, timeout) {
            Err(rustix::io::Errno::INTR) => return Ok(()),
            other => other?,
        };
        let ready: Vec<bool> = fds.iter().map(|it| !it.revents().is_empty()).collect();
        drop(fds);

        if ready[0] {
            let _ = (&self.woken).read(&mut [0; 256]);
        }
        for (id, _) in ids.into_iter().zip(&ready[2..]).filter(|it| *it.1) {
            // Out of the map, so that it can be used next to the server.
            let Some(mut client) = self.clients.remove(&id) else { continue };
            let open = client.receive();
            // The reader of the messages panics for some that make no sense.
            let kept = catch_unwind(AssertUnwindSafe(|| self.answer(id, &mut client)))
                .unwrap_or_else(|_| Err(anyhow!("a message that nobody understands")));
            if let Err(error) = &kept {
                log::warn!("sound: client {id}: {error:#}");
            }
            if open && kept.is_ok() {
                self.clients.insert(id, client);
            } else {
                forget(&self.engine, id);
            }
        }
        // Last, as it fails for as long as the app has too many files open.
        if ready[1] {
            let (socket, _) = self.listener.accept()?;
            socket.set_nonblocking(true)?;
            let client = Client {
                socket,
                input: Vec::new(),
                output: Vec::new(),
                version: 0,
                decoders: HashMap::new(),
            };
            self.clients.insert(self.next, client);
            self.next += 1;
        }
        Ok(())
    }

    fn answer(&mut self, id: u32, client: &mut Client) -> Result<()> {
        while let Some((channel, message)) = client.message()? {
            if channel != COMMAND {
                self.write(id, client, channel, &message);
                continue;
            }
            // The number of the command and that of the request, each after its tag.
            let seq = message.get(6..10).context("a short message")?;
            let seq = u32::from_be_bytes([seq[0], seq[1], seq[2], seq[3]]);
            let command = if is_whole(&message) {
                Command::read_tag_prefixed(&mut &message[..], client.version)
            } else {
                Err(ProtocolError::Invalid("cut off".into()))
            };
            let result = match command {
                Ok((_, command)) => self.command(id, client, seq, command),
                Err(ProtocolError::Unimplemented(..)) => Err(PulseError::NotImplemented),
                Err(error) => {
                    log::warn!("sound: client {id}: {error}");
                    Err(PulseError::Protocol)
                }
            };
            if let Err(error) = result {
                let _ = write_error(&mut client.output, seq, &error);
            }
        }
        Ok(())
    }

    /// Samples. They go to the end, whatever the message says, as nobody here seeks.
    fn write(&mut self, id: u32, client: &mut Client, channel: u32, samples: &[u8]) {
        // Messages may still be on their way when a stream is deleted.
        let Some(decoder) = client.decoders.get_mut(&channel) else { return };
        let frames = decoder.decode(samples);
        let mut mixer = self.engine.mixer();
        let Ok(voice) = find(&mut mixer, id, channel) else { return };
        if !voice.push(&frames) {
            drop(mixer);
            client.event(Command::Overflow(channel));
        }
    }

    fn command(
        &mut self,
        id: u32,
        client: &mut Client,
        seq: u32,
        command: Command,
    ) -> Result<(), PulseError> {
        if let Command::Auth(auth) = command {
            // The socket is in the folder of the app, so whoever reaches it may use it.
            if auth.version < MIN_VERSION {
                return Err(PulseError::Version);
            }
            client.version = auth.version.min(MAX_VERSION);
            // Neither shared memory nor memfd: the samples come through the socket.
            let reply = AuthReply { version: client.version, ..Default::default() };
            client.reply(seq, &reply);
            return Ok(());
        }
        if client.version == 0 {
            return Err(PulseError::AccessDenied);
        }

        let engine = self.engine.clone();
        match command {
            Command::SetClientName(_) => {
                client.reply(seq, &SetClientNameReply { client_id: id });
            }
            Command::GetServerInfo => {
                let info = ServerInfo {
                    server_name: text("pulseaudio"),
                    server_version: text("17.0"),
                    user_name: text("user"),
                    host_name: text("localhost"),
                    sample_spec: sink_spec(),
                    default_sink_name: text(SINK_NAME),
                    channel_map: ChannelMap::stereo(),
                    ..Default::default()
                };
                client.reply(seq, &info);
            }
            Command::GetSinkInfoList => client.reply(seq, &vec![sink(&engine.mixer())]),
            Command::GetSinkInfo(it) if is_sink(it.index, it.name.as_ref()) => {
                client.reply(seq, &sink(&engine.mixer()));
            }
            Command::LookupSink(name) if is_sink(None, Some(&name)) => {
                client.reply(seq, &LookupReply(SINK));
            }
            Command::GetSinkInfo(_)
            | Command::LookupSink(_)
            | Command::GetSourceInfo(_)
            | Command::LookupSource(_)
            | Command::GetCardInfo(_)
            | Command::CreateRecordStream(_) => return Err(PulseError::NoEntity),
            Command::Stat => client.reply(seq, &StatInfo::default()),

            Command::CreatePlaybackStream(it) => self.create(id, client, seq, it)?,
            Command::DeletePlaybackStream(index) => {
                let mut mixer = engine.mixer();
                let at = mixer.voices.iter().position(|it| (it.client, it.index) == (id, index));
                let voice = mixer.voices.swap_remove(at.ok_or(PulseError::NoEntity)?);
                drop(mixer);
                drop(voice);
                client.decoders.remove(&index);
                client.done(seq);
            }
            Command::GetPlaybackLatency(it) => {
                let paused = engine.paused.load(Relaxed);
                let mixer = &mut *engine.mixer();
                let latency = mixer.latency().as_micros() as u64;
                let voice = find(mixer, id, it.channel)?;
                let size = client.decoders.get(&it.channel).map_or(1, Decoder::frame_size) as i64;
                let reply = PlaybackLatency {
                    sink_usec: latency,
                    source_usec: 0,
                    playing: voice.played > 0 && !voice.corked && !paused,
                    local_time: it.now,
                    remote_time: SystemTime::now(),
                    write_offset: voice.written * size,
                    read_offset: voice.read * size,
                    underrun_for: voice.silent * size as u64,
                    playing_for: voice.played * size as u64,
                };
                client.reply(seq, &reply);
            }
            // The answer to these comes after asking for more data, so that a client that waits
            // for it knows how much it can write.
            Command::CorkPlaybackStream(it) => {
                self.change(id, client, it.channel, |voice| voice.corked = it.cork)?;
                client.done(seq);
            }
            Command::FlushPlaybackStream(channel) => {
                self.change(id, client, channel, Voice::flush)?;
                client.done(seq);
            }
            Command::PrebufPlaybackStream(channel) => {
                self.change(id, client, channel, Voice::hold)?;
                client.done(seq);
            }
            Command::TriggerPlaybackStream(channel) => {
                self.change(id, client, channel, Voice::release)?;
                client.done(seq);
            }
            Command::UpdatePlaybackStreamSampleRate(it) => {
                let rate = it.sample_rate;
                if !(1..=sample_spec::MAX_RATE).contains(&rate) {
                    return Err(PulseError::Invalid);
                }
                self.change(id, client, it.index, |voice| voice.rate = rate)?;
                client.done(seq);
            }
            // Answered when everything was heard.
            Command::DrainPlaybackStream(channel) => {
                self.change(id, client, channel, |voice| voice.drain(seq))?;
            }
            Command::SetPlaybackStreamBufferAttr(it) => {
                let decoder = client.decoders.get(&it.index).ok_or(PulseError::NoEntity)?;
                let size = decoder.frame_size() as u32;
                let mut buffer_attr = it.buffer_attr;
                self.change(id, client, it.index, |voice| {
                    buffer_attr = buffer(buffer_attr, voice.rate, size, it.early_requests);
                    set_buffer(voice, &buffer_attr, size);
                })?;
                let configured_sink_latency = engine.mixer().latency().as_micros() as u64;
                let reply = SetPlaybackStreamBufferAttrReply { buffer_attr, configured_sink_latency };
                client.reply(seq, &reply);
            }
            Command::SetSinkInputVolume(it) => {
                find_any(&mut engine.mixer(), it.index)?.gain = gain(&it.volume);
                client.done(seq);
            }
            Command::SetSinkInputMute(it) => {
                find_any(&mut engine.mixer(), it.index)?.muted = it.mute;
                client.done(seq);
            }

            // There are none of these, and the answer to that is empty.
            Command::GetSourceInfoList
            | Command::GetCardInfoList
            | Command::GetModuleInfoList
            | Command::GetClientInfoList
            | Command::GetSinkInputInfoList
            | Command::GetSourceOutputInfoList
            | Command::GetSampleInfoList
            // And this is only for looks, or for events that do not come.
            | Command::Subscribe(_)
            | Command::SetPlaybackStreamName(_)
            | Command::UpdatePlaybackStreamProplist(_)
            | Command::UpdateClientProplist(_) => client.done(seq),
            Command::Extension(_) => return Err(PulseError::NoExtension),
            other => {
                log::info!("sound: client {id} wants {:?}", other.tag());
                return Err(PulseError::NotImplemented);
            }
        }
        Ok(())
    }

    fn create(
        &mut self,
        id: u32,
        client: &mut Client,
        seq: u32,
        params: PlaybackStreamParams,
    ) -> Result<(), PulseError> {
        if !is_sink(params.sink_index, params.sink_name.as_ref()) {
            return Err(PulseError::NoEntity);
        }
        let (flags, mut spec, mut map) = (params.flags, params.sample_spec, params.channel_map);
        if flags.fix_format {
            spec.format = sink_spec().format;
        }
        if flags.fix_rate {
            spec.sample_rate = RATE;
        }
        if flags.fix_channels {
            (spec.channels, map) = (2, ChannelMap::stereo());
        }
        let decoder = Decoder::new(spec.format, &map).ok_or(PulseError::NotSupported)?;
        if map.num_channels() != spec.channels
            || !(1..=sample_spec::MAX_RATE).contains(&spec.sample_rate)
        {
            return Err(PulseError::Invalid);
        }

        let index = self.next;
        let size = decoder.frame_size() as u32;
        let buffer_attr = buffer(params.buffer_attr, spec.sample_rate, size, flags.early_requests);
        let mut voice = Voice::new(id, index, spec.sample_rate);
        set_buffer(&mut voice, &buffer_attr, size);
        voice.corked = flags.start_corked;
        voice.gain = params.cvolume.as_ref().map_or([1.0; 2], gain);
        voice.muted = flags.start_muted == Some(true);

        let mut mixer = self.engine.mixer();
        if mixer.voices.len() >= MAX_STREAMS {
            return Err(PulseError::TooLarge);
        }
        let requested = voice.request(mixer.largest).unwrap_or(0) as u32 * size;
        let latency = mixer.latency().as_micros() as u64;
        mixer.voices.push(voice);
        drop(mixer);

        self.next += 1;
        client.decoders.insert(index, decoder);
        let reply = CreatePlaybackStreamReply {
            channel: index,
            stream_index: index,
            requested_bytes: requested,
            buffer_attr,
            sample_spec: spec,
            channel_map: map,
            stream_latency: latency,
            sink_index: SINK,
            sink_name: text(SINK_NAME),
            suspended: false,
            format: FormatInfo::new(FormatEncoding::Pcm),
        };
        client.reply(seq, &reply);
        Ok(())
    }

    fn change(
        &mut self,
        id: u32,
        client: &mut Client,
        channel: u32,
        change: impl FnOnce(&mut Voice),
    ) -> Result<(), PulseError> {
        let mixer = &mut *self.engine.mixer();
        let largest = mixer.largest;
        let voice = find(mixer, id, channel)?;
        change(voice);
        request(client, voice, largest);
        Ok(())
    }
}

fn request(client: &mut Client, voice: &mut Voice, largest: usize) {
    let Some(decoder) = client.decoders.get(&voice.index) else { return };
    let size = decoder.frame_size() as u32;
    if let Some(frames) = voice.request(largest) {
        let (channel, length) = (voice.index, frames as u32 * size);
        client.event(Command::Request(pulse::Request { channel, length }));
    }
}

fn forget(engine: &Engine, client: u32) {
    let mut mixer = engine.mixer();
    let gone: Vec<Voice> = mixer.voices.extract_if(.., |it| it.client == client).collect();
    drop(mixer);
    drop(gone);
}

fn find(mixer: &mut Mixer, client: u32, index: u32) -> Result<&mut Voice, PulseError> {
    let voice = find_any(mixer, index)?;
    if voice.client == client {
        Ok(voice)
    } else {
        Err(PulseError::NoEntity)
    }
}

fn find_any(mixer: &mut Mixer, index: u32) -> Result<&mut Voice, PulseError> {
    mixer.voices.iter_mut().find(|it| it.index == index).ok_or(PulseError::NoEntity)
}

/// Fills in what the client leaves to us, the way PulseAudio does it.
fn buffer(asked: BufferAttr, rate: u32, size: u32, early_requests: bool) -> BufferAttr {
    let bytes = |milliseconds: u32| (rate as u64 * milliseconds as u64 / 1000) as u32 * size;
    let whole = |it: u32| (it - it % size).max(size);
    let or = |it: u32, default: u32| if it == u32::MAX { default } else { it };
    let limit = MAX_MEMBLOCKQ_LENGTH as u32;

    let max_length = whole(asked.max_length.min(limit));
    let mut target = whole(or(asked.target_length, bytes(2000)).min(max_length));
    let mut minreq = or(asked.minimum_request_length, bytes(20).min(target / 4));
    if early_requests {
        // This is how Wine finds out the period of the device.
        minreq = minreq.max(bytes(10));
    }
    let minreq = whole(minreq.min(limit / 4));
    target = target.max(2 * minreq + size);
    BufferAttr {
        max_length: max_length.max(target),
        target_length: target,
        // 0 has a meaning of its own.
        pre_buffering: match asked.pre_buffering {
            0 => 0,
            it => whole(it.min(target)),
        },
        minimum_request_length: minreq,
        ..asked
    }
}

fn set_buffer(voice: &mut Voice, buffer: &BufferAttr, size: u32) {
    let frames = |bytes: u32| (bytes / size) as i64;
    voice.set_buffer(
        frames(buffer.max_length),
        frames(buffer.target_length),
        frames(buffer.pre_buffering),
        frames(buffer.minimum_request_length),
    );
}

fn text(it: &str) -> Option<CString> {
    CString::new(it).ok()
}

fn is_sink(index: Option<u32>, name: Option<&CString>) -> bool {
    match (index, name.map(|it| it.to_bytes())) {
        (Some(index), _) => index == SINK,
        (_, None) => true,
        (_, Some(name)) => name == SINK_NAME.as_bytes() || name == DEFAULT_SINK.to_bytes(),
    }
}

fn sink_spec() -> SampleSpec {
    SampleSpec { format: SampleFormat::Float32Le, channels: 2, sample_rate: RATE }
}

fn sink(mixer: &Mixer) -> SinkInfo {
    let state = if mixer.is_running() { SinkState::Running } else { SinkState::Idle };
    let mut props = Props::new();
    if let Some(description) = text(SINK_DESCRIPTION) {
        props.set(Prop::DeviceDescription, description);
    }
    SinkInfo {
        index: SINK,
        name: text(SINK_NAME).unwrap_or_default(),
        description: text(SINK_DESCRIPTION),
        props,
        state,
        sample_spec: sink_spec(),
        channel_map: ChannelMap::stereo(),
        cvolume: ChannelVolume::norm(2),
        muted: mixer.muted,
        flags: SinkFlags::LATENCY | SinkFlags::DECIBEL_VOLUME,
        actual_latency: mixer.latency().as_micros() as u64,
        configured_latency: duration(mixer.largest, RATE).as_micros() as u64,
        driver: text("AAudio"),
        base_volume: Volume::NORM,
        volume_steps: Some(Volume::NORM.as_u32() + 1),
        formats: vec![FormatInfo::new(FormatEncoding::Pcm)],
        ..Default::default()
    }
}

/// Whether everything in a message has the length that it says, as the reader allocates that much.
fn is_whole(mut message: &[u8]) -> bool {
    while let Some((tag, rest)) = message.split_first() {
        let size = match tag {
            b't' => rest.iter().position(|it| *it == 0).map(|it| it + 1),
            b'L' | b'V' => Some(4),
            b'B' => Some(1),
            b'R' | b'r' | b'U' | b'T' => Some(8),
            b'a' => Some(6),
            b'x' => rest.first_chunk().map(|it| 4 + u32::from_be_bytes(*it) as usize),
            b'm' => rest.first().map(|it| 1 + *it as usize),
            b'v' => rest.first().map(|it| 1 + 4 * *it as usize),
            _ => Some(0),
        };
        match size.and_then(|it| rest.get(it..)) {
            Some(rest) => message = rest,
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    const S16: SampleSpec =
        SampleSpec { format: SampleFormat::S16Le, channels: 2, sample_rate: 44100 };

    fn server(name: &str) -> (Sound, PathBuf) {
        let socket = std::env::temp_dir().join(format!("arcade-{name}-{}", std::process::id()));
        let sound = Sound::start_with(&socket, Box::new(|_| anyhow::bail!("no output"))).unwrap();
        (sound, socket)
    }

    struct Program {
        socket: BufReader<UnixStream>,
        events: Vec<Command>,
    }

    impl Program {
        fn new(socket: &Path) -> Self {
            let socket = UnixStream::connect(socket).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut program = Self { socket: BufReader::new(socket), events: Vec::new() };
            let auth = AuthParams {
                version: MAX_VERSION,
                supports_shm: true,
                supports_memfd: true,
                cookie: vec![0; 256],
            };
            let reply: AuthReply = program.ask(Command::Auth(auth)).unwrap();
            assert!(!reply.use_shm && !reply.use_memfd);
            let _: SetClientNameReply = program.ask(Command::SetClientName(Props::new())).unwrap();
            program
        }

        fn send(&mut self, command: Command) {
            write_command_message(self.socket.get_mut(), 7, &command, MAX_VERSION).unwrap();
        }

        /// The next message. Events are kept for later.
        fn receive(&mut self) -> Option<Vec<u8>> {
            let header = read_descriptor(&mut self.socket).unwrap();
            let mut message = vec![0; header.length as usize];
            self.socket.read_exact(&mut message).unwrap();
            match Command::read_tag_prefixed(&mut &message[..], MAX_VERSION).unwrap().1 {
                Command::Reply | Command::Error(_) => Some(message),
                event => {
                    self.events.push(event);
                    None
                }
            }
        }

        fn answer(&mut self) -> Vec<u8> {
            loop {
                if let Some(it) = self.receive() {
                    return it;
                }
            }
        }

        fn ask<T: CommandReply>(&mut self, command: Command) -> Result<T, ProtocolError> {
            self.send(command);
            let message = self.answer();
            let mut whole = Vec::new();
            let header = Descriptor {
                length: message.len() as u32,
                channel: COMMAND,
                offset: 0,
                flags: DescriptorFlags::empty(),
            };
            write_descriptor(&mut whole, &header).unwrap();
            whole.extend(message);
            read_reply_message(&mut &whole[..], MAX_VERSION).map(|it| it.1)
        }

        fn order(&mut self, command: Command) {
            self.send(command);
            assert_eq!(self.answer().len(), 10);
        }

        fn stream(&mut self, corked: bool) -> CreatePlaybackStreamReply {
            let params = PlaybackStreamParams {
                sample_spec: S16,
                channel_map: ChannelMap::stereo(),
                buffer_attr: BufferAttr {
                    max_length: u32::MAX,
                    target_length: 4 * 4410,
                    pre_buffering: 4,
                    minimum_request_length: 4 * 441,
                    ..Default::default()
                },
                cvolume: Some(ChannelVolume::norm(2)),
                flags: pulse::stream::StreamFlags { start_corked: corked, ..Default::default() },
                ..Default::default()
            };
            self.ask(Command::CreatePlaybackStream(params)).unwrap()
        }

        fn write(&mut self, channel: u32, size: usize) {
            write_memblock(self.socket.get_mut(), channel, &vec![1; size], 0).unwrap();
        }

        fn latency(&mut self, channel: u32) -> PlaybackLatency {
            self.ask(Command::GetPlaybackLatency(LatencyParams { channel, now: SystemTime::now() }))
                .unwrap()
        }
    }

    #[test]
    fn plays_in_real_time_when_asked_for_data() {
        let (_sound, socket) = server("time");
        let mut program = Program::new(&socket);
        let stream = program.stream(false);
        assert_eq!(stream.requested_bytes, 4 * 4410);
        let start = Instant::now();
        let (mut asked, mut sent) = (stream.requested_bytes as usize, 0);
        let all = 4 * 44100 / 2;
        while sent < all {
            program.write(stream.channel, asked);
            sent += asked;
            asked = 0;
            while asked == 0 && sent < all {
                assert!(program.receive().is_none());
                if let Some(Command::Request(it)) = program.events.last() {
                    asked = (it.length as usize).min(all - sent);
                    program.events.clear();
                }
            }
        }
        // It holds 0.1 s and the rest had to wait for its turn.
        assert!((0.3..0.6).contains(&start.elapsed().as_secs_f32()), "{:?}", start.elapsed());
        program.order(Command::DrainPlaybackStream(stream.channel));
        assert!((0.45..0.7).contains(&start.elapsed().as_secs_f32()), "{:?}", start.elapsed());
        assert!(!program.events.iter().any(|it| matches!(it, Command::Underflow(_))));
        let end = program.latency(stream.channel);
        assert_eq!((end.read_offset, end.write_offset), (all as i64, all as i64));
        program.order(Command::DeletePlaybackStream(stream.channel));
        assert!(program
            .ask::<PlaybackLatency>(Command::CorkPlaybackStream(CorkStreamParams {
                channel: stream.channel,
                cork: true
            }))
            .is_err());
    }

    #[test]
    fn corked_and_paused_streams_stand_still() {
        let (sound, socket) = server("cork");
        let mut program = Program::new(&socket);
        let channel = program.stream(true).channel;
        program.write(channel, 4 * 4410);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(program.latency(channel).read_offset, 0);

        program.order(Command::CorkPlaybackStream(CorkStreamParams { channel, cork: false }));
        thread::sleep(Duration::from_millis(50));
        sound.pause();
        thread::sleep(Duration::from_millis(20));
        let paused = program.latency(channel);
        assert!(paused.read_offset > 0);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(program.latency(channel).read_offset, paused.read_offset);
        sound.resume();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(program.latency(channel).read_offset, 4 * 4410);
        assert!(program.events.iter().any(|it| matches!(it, Command::Started(_))));
        assert!(program.events.iter().any(|it| matches!(it, Command::Underflow(_))));

        // What is flushed is asked for again, before the answer.
        program.order(Command::CorkPlaybackStream(CorkStreamParams { channel, cork: true }));
        program.write(channel, 400);
        program.events.clear();
        program.order(Command::FlushPlaybackStream(channel));
        assert!(matches!(program.events[..], [Command::Request(it)] if it.length == 400));
    }

    #[test]
    fn describes_the_sink() {
        let (sound, socket) = server("sink");
        sound.set_muted(true);
        let mut program = Program::new(&socket);
        let info: ServerInfo = program.ask(Command::GetServerInfo).unwrap();
        let sinks: Vec<SinkInfo> = program.ask(Command::GetSinkInfoList).unwrap();
        assert_eq!(info.default_sink_name.as_ref(), Some(&sinks[0].name));
        assert!(sinks[0].muted);
        program.order(Command::GetSourceInfoList);
        let missing = GetSinkInfo { index: Some(5), name: None };
        assert!(program.ask::<SinkInfo>(Command::GetSinkInfo(missing)).is_err());
    }

    #[test]
    fn bad_clients_do_no_harm() {
        let (_sound, socket) = server("bad");
        let mut good = Program::new(&socket);
        let channel = good.stream(true).channel;

        // Too long, cut off, an unknown tag, a length without the bytes for it, and nothing.
        let header = |length: u32| [&length.to_be_bytes()[..], &[0xff; 4], &[0; 12]].concat();
        let start = [b'L', 0, 0, 0, 8, b'L', 0, 0, 0, 1];
        let huge = [&start[..], &[b'L', 0, 0, 0, 35, b'x', 0xff, 0xff, 0xff, 0xff]].concat();
        // Hello, and then a time with more microseconds than fit.
        let hello = [&start[..], &[b'L', 0, 0, 0, 35, b'x', 0, 0, 0, 0]].concat();
        let time = [&[b'L', 0, 0, 0, 14, b'L', 0, 0, 0, 2, b'L', 0, 0, 0, 0, b'T'], &[0xff; 8][..]];
        let time = time.concat();
        for bytes in [
            header(u32::MAX),
            header(3),
            [&header(3)[..], b"abc"].concat(),
            [&header(10)[..], &[b'L', 9, 9, 9, 9, b'L', 0, 0, 0, 1]].concat(),
            [&header(20)[..], &huge].concat(),
            [&header(hello.len() as u32)[..], &hello, &header(24)[..], &time[..]].concat(),
            Vec::new(),
        ] {
            UnixStream::connect(&socket).unwrap().write_all(&bytes).unwrap();
        }
        // The streams of others are out of reach.
        let mut other = Program::new(&socket);
        assert!(other.ask::<PlaybackLatency>(Command::DeletePlaybackStream(channel)).is_err());
        other.write(channel, 400);
        other.write(12345, 7);
        assert_eq!(good.latency(channel).write_offset, 0);
    }

    #[test]
    fn the_output_is_opened_again() {
        let socket = std::env::temp_dir().join(format!("arcade-again-{}", std::process::id()));
        let opened = Arc::new(Mutex::new(Vec::new()));
        let log = opened.clone();
        let open: Open = Box::new(move |engine| {
            log.lock().unwrap().push(Instant::now());
            let engine = engine.clone();
            // Plays a little, and then its device goes away.
            thread::spawn(move || {
                engine.fill(&mut [[0.0; 2]; 480], Duration::ZERO);
                engine.lost();
            });
            Ok(Box::new(()))
        });
        let sound = Sound::start_with(&socket, open).unwrap();
        let mut program = Program::new(&socket);
        let channel = program.stream(false).channel;
        program.write(channel, 4 * 44100 * 3);
        thread::sleep(Duration::from_millis(2500));
        // The timer stands in, so the clock goes on.
        let played = program.latency(channel).read_offset / 4;
        assert!((105_000..115_000).contains(&played), "{played}");
        drop(sound);
        assert_eq!(opened.lock().unwrap().len(), 2);
        assert!(!socket.exists());
    }
}
