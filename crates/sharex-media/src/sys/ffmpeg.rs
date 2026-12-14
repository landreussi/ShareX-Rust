//! Linux and macOS: the FFmpeg executable ShareX already needs (screen recording, the trimmer's export) decodes, and the
//! system's sound output plays the sound ([`super::audio`]: PulseAudio's client library on Linux, an Audio Queue on macOS).
//! C# ShareX has no player off Windows (`WindowsMediaPlayer.LoadAsync` throws `PlatformNotSupportedException`); this
//! goes further so the Video player and the Video trimmer work there.
//!
//! - Opening runs `ffmpeg -i` once and reads its report ([`crate::ffmpeg_info`]).
//! - Paused, a seek or a frame step decodes one frame with an `ffmpeg` of its own.
//! - Playing is a session: one `ffmpeg` writes BGRA frames to a pipe, another writes float samples for the sound output.
//!   The sound's clock (samples played minus the output's latency) paces the pictures; without sound, the wall clock.
//!   Pausing ends the session, playing starts a new one where the last stopped.
//!
//! As on Windows, every call returns at once: an engine thread takes the commands and runs the processes.

use super::audio::Output;
use crate::ffmpeg_info::{self, Probe};
use crate::{Frame, MediaInfo, Status};
use anyhow::{Context, Result, anyhow, bail};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const SUPPORTED: bool = true;

/// The sound the output gets: 48 kHz stereo floats, whatever the file has.
const RATE: u32 = 48_000;
const CHANNELS: u8 = 2;
/// Sound held ahead by the output, in seconds: short, so pausing and seeking are heard at once.
const AUDIO_BUFFER: f64 = 0.1;
/// Frames of sound read and written at a time (about 21 ms).
const AUDIO_CHUNK: usize = 1024;
/// Frame rate assumed when FFmpeg reports none.
const DEFAULT_FPS: f64 = 30.0;
/// The most output latency playback believes, in seconds. AirPlay reports about 2 s and Bluetooth less; a wrong report
/// past this can't hold the pictures back or the end of the clip longer.
const MAX_OUTPUT_LATENCY: f64 = 5.0;
/// How long the sound may take to start once the first picture is ready, on top of the output's latency, before the
/// pictures start without it: FFmpeg decoding the sound and the output starting up.
const SOUND_START_GRACE: f64 = 1.5;

/// FFmpeg's input option for the file being played: FFmpeg may read local files and pipes for it and nothing else, so
/// a playlist or another file that names further inputs inside it, under a video's name, can't make FFmpeg fetch a
/// network address or open one of its other protocols. It goes before the `-i` it is for.
const LOCAL_INPUT: [&str; 2] = ["-protocol_whitelist", "file,pipe"];

/// The output's reported latency, in seconds, as far as playback believes it: not negative and at most
/// [`MAX_OUTPUT_LATENCY`].
fn believed_latency(latency: f64) -> f64 {
    if latency.is_finite() { latency.clamp(0.0, MAX_OUTPUT_LATENCY) } else { 0.0 }
}

/// Whether the pictures should start without the sound: nothing has been heard `waited` after the first picture, on an
/// output that reports `latency` seconds. A sample takes the output's latency to be heard, so the wait grows with it.
fn sound_overdue(waited: Duration, latency: f64) -> bool {
    waited.as_secs_f64() > SOUND_START_GRACE + believed_latency(latency)
}

/// Seconds of sound heard: what was `written` less what the output still holds before it is heard (its latency, or
/// while draining, the time left). Not positive until the first sample is heard.
fn heard(written: f64, held: f64) -> f64 {
    written - held
}

/// How long to keep the output open after the last sample was written, so the sound it still holds is heard: its
/// latency.
fn drain_time(latency: f64) -> Duration {
    Duration::from_secs_f64(believed_latency(latency))
}

enum Op {
    Play,
    Pause,
    Seek(f64),
    Step(bool),
    Volume(f64),
    Muted(bool),
    Close,
}

#[derive(Default)]
struct Shared {
    status: Status,
    playing: bool,
    ended: bool,
    position: f64,
    frame: Option<Frame>,
    /// When the frame shown last was in the video (a frame step moves from here).
    shown: f64,
    /// The session allowed to hand frames in; older sessions' late frames are dropped.
    generation: u64,
    version: u64,
}

type State = Arc<Mutex<Shared>>;

/// Locks `m`, carrying on past a panic in another holder (the state stays usable).
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn update(state: &State, f: impl FnOnce(&mut Shared)) {
    let mut s = lock(state);
    f(&mut s);
    s.version += 1;
}

pub struct Player {
    ops: Sender<Op>,
    shared: State,
}

impl Player {
    pub fn open(path: &Path, ffmpeg: &Path) -> Result<Player> {
        anyhow::ensure!(path.is_file(), "{} does not exist", path.display());
        let (ops, rx) = channel();
        let shared = State::default();
        let state = shared.clone();
        let (path, ffmpeg) = (path.to_path_buf(), ffmpeg.to_path_buf());
        std::thread::Builder::new()
            .name("media-ffmpeg".into())
            .spawn(move || {
                if let Err(e) = run(&path, &ffmpeg, &rx, &state) {
                    log::warn!("video playback failed: {e:#}");
                    update(&state, |s| {
                        if !matches!(s.status, Status::Invalid) {
                            s.status = Status::Failed(format!("{e:#}"));
                        }
                        s.playing = false;
                    });
                }
            })
            .context("starting the playback thread")?;
        Ok(Player { ops, shared })
    }

    fn send(&self, op: Op) {
        let _ = self.ops.send(op);
    }

    pub fn status(&self) -> Status {
        lock(&self.shared).status.clone()
    }

    pub fn play(&self) {
        self.send(Op::Play);
    }

    pub fn pause(&self) {
        self.send(Op::Pause);
    }

    pub fn is_playing(&self) -> bool {
        lock(&self.shared).playing
    }

    pub fn is_ended(&self) -> bool {
        lock(&self.shared).ended
    }

    pub fn position(&self) -> f64 {
        lock(&self.shared).position
    }

    pub fn seek(&self, seconds: f64) {
        self.send(Op::Seek(seconds));
    }

    pub fn step(&self, forward: bool) {
        self.send(Op::Step(forward));
    }

    pub fn set_volume(&self, volume: f64) {
        self.send(Op::Volume(volume));
    }

    pub fn set_muted(&self, muted: bool) {
        self.send(Op::Muted(muted));
    }

    pub fn take_frame(&self) -> Option<Frame> {
        lock(&self.shared).frame.take()
    }

    pub fn version(&self) -> u64 {
        lock(&self.shared).version
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.send(Op::Close);
    }
}

/// Where a thread keeps the FFmpeg it runs, so another thread can kill it early. Once killed, the slot stays closed:
/// a process registered after that is killed at once, so its reader sees the end of its output.
#[derive(Default)]
struct SlotState {
    child: Option<Child>,
    closed: bool,
}

type Slot = Arc<Mutex<SlotState>>;

fn register(slot: &Slot, mut child: Child) {
    let mut s = lock(slot);
    if s.closed {
        let _ = child.kill();
    }
    s.child = Some(child);
}

fn kill(slot: &Slot) {
    let mut s = lock(slot);
    s.closed = true;
    if let Some(child) = s.child.as_mut() {
        let _ = child.kill();
    }
}

fn reap(slot: &Slot) {
    if let Some(mut child) = lock(slot).child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Fills `buf` from `from`; false at the end of the stream (a partial last block is dropped).
fn read_full(from: &mut impl Read, buf: &mut [u8]) -> std::io::Result<bool> {
    let mut filled = 0;
    while filled < buf.len() {
        match from.read(&mut buf[filled..]) {
            Ok(0) => return Ok(false),
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

/// `ffmpeg -i <input>`, which reports what the file holds.
fn probe_command(ffmpeg: &Path, input: &std::ffi::OsStr) -> Command {
    let mut c = Command::new(ffmpeg);
    c.args(["-nostdin", "-hide_banner"]).args(LOCAL_INPUT).arg("-i").arg(input);
    c
}

/// A file FFmpeg can read, and what it said about it.
struct Source {
    ffmpeg: PathBuf,
    /// `file:<path>`, so a name with a colon is not taken for a protocol.
    input: OsString,
    probe: Probe,
    video: usize,
    duration: f64,
    fps: f64,
}

impl Source {
    /// `ffmpeg -i`, read. An error when FFmpeg is missing or cannot read the file; `Ok(None)` when the file has no
    /// picture or no length (`VideoTrimmer_InvalidVideo`).
    fn open(path: &Path, ffmpeg: &Path) -> Result<Option<Source>> {
        let mut input = OsString::from("file:");
        input.push(path.as_os_str());
        let output = probe_command(ffmpeg, &input)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => anyhow!("FFmpeg was not found at {}", ffmpeg.display()),
                _ => anyhow!("running FFmpeg ({}): {e}", ffmpeg.display()),
            })?;
        let text = String::from_utf8_lossy(&output.stderr);
        let Some(probe) = ffmpeg_info::parse(&text) else {
            // FFmpeg's own reason, without the input name it starts with.
            let reason = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("FFmpeg could not read the file");
            let reason = reason.rsplit_once(": ").map_or(reason, |(_, r)| r);
            bail!("{}", reason.trim());
        };
        let (Some(video), Some(duration)) = (probe.video, probe.duration) else { return Ok(None) };
        if duration <= 0.0 || probe.width == 0 || probe.height == 0 {
            return Ok(None);
        }
        let fps = if probe.fps > 0.0 { probe.fps } else { DEFAULT_FPS };
        Ok(Some(Source { ffmpeg: ffmpeg.to_path_buf(), input, probe, video, duration, fps }))
    }

    /// `ffmpeg` started at `start` seconds (an accurate seek: decoding begins at the key frame before and frames before
    /// `start` are dropped). `copyts` keeps the file's own frame times, so `showinfo` reports them exactly rather than
    /// against the seek.
    fn command(&self, start: f64, loglevel: &str, copyts: bool) -> Command {
        let mut c = Command::new(&self.ffmpeg);
        c.args(["-nostdin", "-hide_banner", "-nostats", "-loglevel", loglevel, "-ss", &format!("{:.6}", start.max(0.0))]);
        if copyts {
            c.arg("-copyts");
        }
        c.args(LOCAL_INPUT).arg("-i").arg(&self.input).stdin(Stdio::null());
        c
    }

    /// Decodes from the first frame at or after `start`, `limit` frames at most, scaled to `size`, and hands each
    /// to `each` with its time in the video until it answers false. The number of frames decoded, or FFmpeg's error
    /// when it gave none.
    /// `only_from` passes on only the frames from that time, so FFmpeg converts no frame before it.
    fn decode(&self, start: f64, only_from: Option<f64>, limit: Option<u32>, size: (u32, u32), slot: &Slot, mut each: impl FnMut(Frame) -> bool) -> Result<usize> {
        let start = start.max(0.0);
        let mut c = self.command(start, "level+info", true);
        c.args(["-map", &format!("0:v:{}", self.video), "-an", "-sn", "-dn"]);
        if let Some(n) = limit {
            c.args(["-frames:v", &n.to_string()]);
        }
        // `showinfo` reports each frame's time; the scale is a no-op unless the size changes mid-stream.
        // `select`'s `t` is the file's own time with `-copyts`.
        let select = only_from.map(|t| format!("select=gte(t\\,{:.6}),", t + self.probe.start)).unwrap_or_default();
        c.args(["-vf", &format!("{select}showinfo,scale={}:{}:flags=bilinear", size.0, size.1), "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"]);
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().with_context(|| format!("running FFmpeg ({})", self.ffmpeg.display()))?;
        let mut stdout = child.stdout.take().context("FFmpeg's output")?;
        let stderr = child.stderr.take().context("FFmpeg's messages")?;
        register(slot, child);
        let (times, times_rx) = channel();
        let origin = self.probe.start;
        let messages = std::thread::spawn(move || {
            let mut error = String::new();
            let mut info = ffmpeg_info::ShowInfo::default();
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Some(t) = info.line(&line) {
                    let _ = times.send(t - origin);
                } else if let Some(i) = line.find("[error] ").or_else(|| line.find("[fatal] ")) {
                    error = line[i + 8..].trim().to_owned();
                }
            }
            error
        });
        let result = self.read_frames(&mut stdout, &times_rx, start, size, &mut each);
        reap(slot);
        drop(stdout);
        let error = messages.join().unwrap_or_default();
        match result {
            Ok(0) if !error.is_empty() => bail!("{error}"),
            other => other,
        }
    }

    fn read_frames(&self, stdout: &mut ChildStdout, times: &Receiver<f64>, start: f64, size: (u32, u32), each: &mut impl FnMut(Frame) -> bool) -> Result<usize> {
        let bytes = size.0 as usize * size.1 as usize * 4;
        let mut count = 0;
        let mut last = start - 1.0 / self.fps;
        loop {
            let mut bgra = vec![0u8; bytes];
            if !read_full(stdout, &mut bgra).context("reading frames from FFmpeg")? {
                return Ok(count);
            }
            // `showinfo` prints before the frame is written, so its time is there already or about to be.
            let position = times.recv_timeout(Duration::from_secs(2)).unwrap_or(last + 1.0 / self.fps);
            last = position;
            // Video is opaque, as on Windows.
            for px in bgra.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            count += 1;
            if !each(Frame { width: size.0, height: size.1, bgra, position }) {
                return Ok(count);
            }
        }
    }

    /// The first frame at or after `t`, at the video's size.
    fn first_at(&self, t: f64) -> Result<Option<Frame>> {
        let mut found = None;
        self.decode(t, None, Some(1), (self.probe.width, self.probe.height), &Slot::default(), |f| {
            found = Some(f);
            false
        })?;
        Ok(found)
    }

    /// The times of the frames from `from` up to `to`, decoded but not converted or copied out. Killing `slot` stops it.
    fn frame_times(&self, from: f64, to: f64, slot: &Slot) -> Result<Vec<f64>> {
        let from = from.max(0.0);
        if to <= from {
            return Ok(Vec::new());
        }
        let mut c = self.command(from, "level+info", true);
        c.args(["-map", &format!("0:v:{}", self.video), "-an", "-sn", "-dn", "-vf", "showinfo", "-fps_mode", "passthrough", "-f", "null", "-"]);
        let mut child = c.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().with_context(|| format!("running FFmpeg ({})", self.ffmpeg.display()))?;
        let stderr = child.stderr.take().context("FFmpeg's messages")?;
        register(slot, child);
        // Read until the first frame past `to`, then stop FFmpeg (`-t` counts differently with `-copyts`).
        let mut info = ffmpeg_info::ShowInfo::default();
        let mut times = Vec::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(t) = info.line(&line).map(|t| t - self.probe.start) {
                if t > to {
                    break;
                }
                times.push(t);
            }
        }
        reap(slot);
        Ok(times)
    }

    /// The frame that starts at `p`, a time [`Self::frame_times`] listed from `from`. Decoding starts from the same
    /// seek, since a seek nearer `p` can land past it (MPEG-TS); the frame is checked to be that one.
    fn frame_at(&self, from: f64, p: f64) -> Result<Option<Frame>> {
        let mut found = None;
        self.decode(from, Some(p - 0.0001), Some(1), (self.probe.width, self.probe.height), &Slot::default(), |f| {
            found = Some(f);
            false
        })?;
        Ok(found.filter(|f| {
            let right = (f.position - p).abs() < 0.0005;
            if !right {
                log::debug!("asked FFmpeg for the frame at {p:.6}s and got {:.6}s", f.position);
            }
            right
        }))
    }

    /// Where to decode from to show the frame at `t` first, and that frame's time: the last frame starting at or
    /// before `t`, found by the frames' own times (the frame rate can vary), or `None` when none starts by `t`. The
    /// seek point reaches back far enough that decoding from it lists that frame, since a seek nearer `t` can land past
    /// it (MPEG-TS).
    fn start_point(&self, t: f64, slot: &Slot) -> Result<(f64, Option<f64>)> {
        let mut back = (4.0 / self.fps).max(0.5);
        loop {
            let from = (t - back).max(0.0);
            if let Some(&p) = self.frame_times(from, t + 0.000001, slot)?.last() {
                return Ok((from, Some(p)));
            }
            if from <= 0.0 {
                return Ok((0.0, None));
            }
            back *= 4.0;
        }
    }

    /// The frame shown at `t`, or the first one when none starts before `t`.
    fn still(&self, t: f64) -> Result<Option<Frame>> {
        match self.start_point(t, &Slot::default())? {
            (from, Some(p)) => self.frame_at(from, p),
            (_, None) => self.first_at(t),
        }
    }

    /// `steps` frames on (or back, when negative) from the frame at `shown`, by the frames' own times. `None` past the
    /// last frame.
    fn step(&self, shown: f64, steps: i32) -> Result<Option<Frame>> {
        let n = steps.unsigned_abs() as usize;
        let mut span = ((n + 2) as f64 * 2.0 / self.fps).max(0.5);
        let mut back = span;
        let target = loop {
            if steps > 0 {
                // From before the frame shown: a seek can land past where it was asked to, so the list must reach back
                // to the frame shown for the frames after it to be its neighbours.
                let from = (shown - back).max(0.0);
                let times = self.frame_times(from, shown + span, &Slot::default())?;
                if from > 0.0 && times.first().is_none_or(|&t| t > shown + 0.000001) {
                    back *= 4.0;
                    continue;
                }
                let after: Vec<f64> = times.into_iter().filter(|&t| t > shown + 0.000001).collect();
                if after.len() >= n {
                    break Some((from, after[n - 1]));
                }
                if shown + span >= self.duration + 1.0 {
                    break after.last().map(|&p| (from, p));
                }
            } else {
                let from = (shown - span).max(0.0);
                let times = self.frame_times(from, shown - 0.000001, &Slot::default())?;
                if times.len() >= n {
                    break Some((from, times[times.len() - n]));
                }
                if from <= 0.0 {
                    break times.first().map(|&p| (from, p));
                }
            }
            span *= 4.0;
        };
        match target {
            Some((from, p)) => self.frame_at(from, p),
            None => Ok(None),
        }
    }
}

/// The time playback is at: frozen until the sound (or the first picture) starts, then running.
#[derive(Default)]
struct Clock {
    at: Mutex<Option<(f64, Instant)>>,
    /// The sound output's latency in seconds (`f64` bits), as it reported it last: how long the pictures wait for the
    /// sound to be heard.
    latency: AtomicU64,
}

impl Clock {
    fn now(&self) -> Option<f64> {
        lock(&self.at).map(|(at, since)| at + since.elapsed().as_secs_f64())
    }

    fn run_from(&self, at: f64) {
        *lock(&self.at) = Some((at, Instant::now()));
    }

    fn latency(&self) -> f64 {
        f64::from_bits(self.latency.load(Ordering::Relaxed))
    }

    fn set_latency(&self, latency: f64) {
        self.latency.store(latency.to_bits(), Ordering::Relaxed);
    }

    /// Follows the sound: moves only when it drifted more than a few milliseconds, so pictures don't jitter.
    fn follow(&self, at: f64) {
        let mut c = lock(&self.at);
        let drift = c.map_or(f64::INFINITY, |(a, s)| (a + s.elapsed().as_secs_f64() - at).abs());
        if drift > 0.015 {
            *c = Some((at, Instant::now()));
        }
    }
}

/// The volume and mute the sound thread applies, shared with the engine.
#[derive(Default)]
struct Gain {
    volume: AtomicU64,
    muted: AtomicBool,
}

impl Gain {
    fn get(&self) -> f32 {
        if self.muted.load(Ordering::Relaxed) { 0.0 } else { f64::from_bits(self.volume.load(Ordering::Relaxed)) as f32 }
    }
}

/// Playback from one place: the picture and sound processes and their threads.
struct Session {
    start: f64,
    stop: Arc<AtomicBool>,
    clock: Arc<Clock>,
    slots: Vec<Slot>,
    video: JoinHandle<()>,
    /// Set when the sound thread has played everything out; `None` without sound. The sound thread is not joined: a
    /// write to a stalled sound output can block it, and it ends by itself once its FFmpeg is killed and the write returns.
    sound_done: Option<Arc<AtomicBool>>,
    /// Set when the pictures ran out, with the last one's time.
    video_end: Arc<Mutex<Option<Result<f64, String>>>>,
    /// The highest position reported, so it never steps back.
    reported: f64,
    /// Since when the pictures have ended and the sound hasn't.
    waiting: Option<Instant>,
}

impl Session {
    fn start(source: &Arc<Source>, at: f64, gain: &Arc<Gain>, state: &State) -> Session {
        let generation = {
            let mut s = lock(state);
            s.generation += 1;
            s.generation
        };
        let stop = Arc::new(AtomicBool::new(false));
        let clock = Arc::new(Clock::default());
        let video_end = Arc::new(Mutex::new(None));
        let (video_slot, audio_slot) = (Slot::default(), Slot::default());
        // Set once the first picture is decoded (or there is none): finding it can take a while after a seek, and the
        // sound waits for it.
        let pictured = Arc::new(AtomicBool::new(false));
        // Sound first, so the output is ready by the first picture. Without sound the first picture starts the clock.
        let sound = source.probe.has_audio.then(|| Output::open(RATE, CHANNELS, AUDIO_BUFFER, "Video")).flatten();
        let has_sound = sound.is_some();
        let sound_done = sound.map(|mut out| {
            // What the output reports before anything is written (on macOS the device's own latency, #1604); the
            // sound thread keeps it current.
            clock.set_latency(believed_latency(out.latency()));
            let done = Arc::new(AtomicBool::new(false));
            let (source, stop, clock, gain, slot, flag, pictured) = (source.clone(), stop.clone(), clock.clone(), gain.clone(), audio_slot.clone(), done.clone(), pictured.clone());
            std::thread::spawn(move || {
                play_sound(&source, at, out, &stop, &pictured, &clock, &gain, &slot);
                flag.store(true, Ordering::Relaxed);
            });
            done
        });
        let video = {
            let (source, stop, clock, state, slot, end, pictured) = (source.clone(), stop.clone(), clock.clone(), state.clone(), video_slot.clone(), video_end.clone(), pictured.clone());
            std::thread::spawn(move || {
                let size = (source.probe.width, source.probe.height);
                // When the first picture was decoded: the sound has had since then to start the clock.
                let mut first: Option<Instant> = None;
                let mut last = at;
                // From the seek point that reaches the frame shown at `at` (a direct seek can land past it), passing
                // on frames from that one.
                let start = source.start_point(at, &slot);
                let result = start.and_then(|(from, p)| source.decode(from, Some(p.unwrap_or(at) - 0.0001), None, size, &slot, |frame| {
                    let due = frame.position;
                    let first = *first.get_or_insert_with(|| {
                        pictured.store(true, Ordering::Relaxed);
                        Instant::now()
                    });
                    loop {
                        if stop.load(Ordering::Relaxed) {
                            return false;
                        }
                        match clock.now() {
                            Some(now) if now + 0.002 >= due => break,
                            Some(now) => std::thread::sleep(Duration::from_secs_f64((due - now).min(0.01))),
                            None if !has_sound || sound_overdue(first.elapsed(), clock.latency()) => clock.run_from(at),
                            None => std::thread::sleep(Duration::from_millis(2)),
                        }
                    }
                    last = due;
                    let mut s = lock(&state);
                    if s.generation != generation {
                        return false;
                    }
                    s.shown = due;
                    s.frame = Some(frame);
                    s.version += 1;
                    true
                }));
                pictured.store(true, Ordering::Relaxed);
                if !stop.load(Ordering::Relaxed) {
                    *lock(&end) = Some(result.map(|_| last).map_err(|e| format!("{e:#}")));
                }
            })
        };
        Session { start: at, stop, clock, slots: vec![video_slot, audio_slot], video, sound_done, video_end, reported: at, waiting: None }
    }

    fn position(&mut self, duration: f64) -> f64 {
        let now = self.clock.now().unwrap_or(self.start).clamp(0.0, duration);
        self.reported = self.reported.max(now);
        self.reported
    }

    /// The pictures ran out, the last one has had its time and the sound has played out: `Ok(())` at the end, or
    /// FFmpeg's error.
    /// A stalled sound output can't hold the end past the video's length: the clock runs on without it.
    fn finished(&mut self, fps: f64, duration: f64) -> Option<Result<(), String>> {
        let end = lock(&self.video_end).clone()?;
        match end {
            Ok(last) => {
                let now = self.clock.now();
                let pictures = now.is_none_or(|now| now >= last + 1.0 / fps);
                let since = *self.waiting.get_or_insert_with(Instant::now);
                let stalled = match now {
                    Some(now) => now >= duration + 0.5,
                    // The sound never started: give it a few seconds, and its output's latency.
                    None => since.elapsed() > Duration::from_secs(5) && sound_overdue(since.elapsed(), self.clock.latency()),
                };
                let sound = self.sound_done.as_ref().is_none_or(|d| d.load(Ordering::Relaxed)) || stalled;
                (pictures && sound).then_some(Ok(()))
            }
            Err(e) => Some(Err(e)),
        }
    }

    fn end(self, state: &State) {
        self.stop.store(true, Ordering::Relaxed);
        lock(state).generation += 1;
        for slot in &self.slots {
            kill(slot);
        }
        let _ = self.video.join();
    }
}

/// The sound thread: FFmpeg's samples, at the volume asked for, into the sound output, from when `pictured` is set; the clock
/// follows what is heard.
#[allow(clippy::too_many_arguments)]
fn play_sound(source: &Source, at: f64, mut out: Output, stop: &AtomicBool, pictured: &AtomicBool, clock: &Clock, gain: &Gain, slot: &Slot) {
    let mut c = source.command(at, "error", false);
    // `first_pts=0` with `async` keeps the sound's own timeline: silence where it starts late or has gaps.
    c.args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-af", "aresample=async=1:first_pts=0", "-f", "f32le", "-ac", &CHANNELS.to_string(), "-ar", &RATE.to_string(), "pipe:1"]);
    c.stdout(Stdio::piped()).stderr(Stdio::null());
    let mut stdout = match c.spawn() {
        Ok(mut child) => {
            let stdout = child.stdout.take();
            register(slot, child);
            stdout
        }
        Err(e) => {
            log::warn!("decoding the sound failed: {e}");
            None
        }
    };
    let channels = CHANNELS as usize;
    let mut bytes = vec![0u8; AUDIO_CHUNK * channels * 4];
    let mut samples = vec![0f32; AUDIO_CHUNK * channels];
    let mut written = 0usize;
    let mut broken = false;
    // FFmpeg starts decoding meanwhile; nothing is heard before the first picture is ready.
    while !pictured.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(2));
    }
    while let Some(pipe) = stdout.as_mut()
        && !stop.load(Ordering::Relaxed)
    {
        // The last block may be short: keep whole sample frames.
        let mut filled = 0;
        while filled < bytes.len() {
            match pipe.read(&mut bytes[filled..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => filled += n,
            }
        }
        let frames = filled / (4 * channels);
        if frames == 0 {
            break;
        }
        let level = gain.get();
        for (s, b) in samples.iter_mut().zip(bytes[..frames * channels * 4].as_chunks::<4>().0) {
            *s = f32::from_le_bytes(*b) * level;
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !out.write(&samples[..frames * channels]) {
            broken = true;
            break;
        }
        written += frames;
        let latency = believed_latency(out.latency());
        clock.set_latency(latency);
        let played = heard(written as f64 / RATE as f64, latency);
        if played > 0.0 {
            clock.follow(at + played);
        }
    }
    reap(slot);
    if !stop.load(Ordering::Relaxed) && !broken && written > 0 {
        // Let the last of the sound play out before the stream goes, checking for a pause meanwhile. The clock goes on
        // following what is heard: when less sound was left than the output's latency (a short clip, a seek near the
        // end), none of it was heard before the last write.
        let latency = believed_latency(out.latency());
        clock.set_latency(latency);
        let until = Instant::now() + drain_time(latency);
        while !stop.load(Ordering::Relaxed) {
            let left = until.saturating_duration_since(Instant::now());
            let played = heard(written as f64 / RATE as f64, left.as_secs_f64());
            if played > 0.0 {
                clock.follow(at + played);
            }
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(10)));
        }
    }
    // Nothing was heard (no sound, or the output broke first): the pictures needn't wait for it any longer.
    if !stop.load(Ordering::Relaxed) && clock.now().is_none() {
        clock.run_from(at);
    }
}

fn run(path: &Path, ffmpeg: &Path, ops: &Receiver<Op>, state: &State) -> Result<()> {
    let Some(source) = Source::open(path, ffmpeg)? else {
        update(state, |s| s.status = Status::Invalid);
        bail!("not a playable video");
    };
    let source = Arc::new(source);
    let duration = source.duration;
    let info = MediaInfo { duration, width: source.probe.width, height: source.probe.height };
    let gain = Arc::new(Gain { volume: AtomicU64::new(1f64.to_bits()), muted: AtomicBool::new(false) });
    let mut session: Option<Session> = None;
    let mut position = 0.0;
    let mut ended = false;

    // Paused at the start, showing the first frame, as the media engine does.
    let first = source.still(0.0)?;
    update(state, |s| {
        if let Some(f) = first {
            s.shown = f.position;
            s.frame = Some(f);
        }
        s.status = Status::Ready(info);
    });

    let show_still = |t: f64| match source.still(t) {
        Ok(Some(f)) => {
            let shown = f.position;
            update(state, |s| {
                s.shown = shown;
                s.frame = Some(f);
            });
            Some(shown)
        }
        Ok(None) => None,
        Err(e) => {
            log::debug!("decoding a frame at {t:.3}s failed: {e:#}");
            None
        }
    };

    loop {
        // Every command waiting, taken together: a run of seeks becomes the last one, as `RunPendingOperation` does.
        let wait = if session.is_some() { Duration::from_millis(5) } else { Duration::from_millis(20) };
        let mut batch = Vec::new();
        match ops.recv_timeout(wait) {
            Ok(op) => batch.push(op),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => batch.push(Op::Close),
        }
        batch.extend(ops.try_iter());
        let (mut play, mut seek, mut steps) = (None, None, 0i32);
        for op in batch {
            match op {
                Op::Close => {
                    if let Some(s) = session.take() {
                        s.end(state);
                    }
                    return Ok(());
                }
                Op::Play => play = Some(true),
                Op::Pause => play = Some(false),
                Op::Seek(t) => {
                    seek = Some(t);
                    steps = 0;
                }
                Op::Step(forward) => {
                    play = Some(false);
                    steps = (steps + if forward { 1 } else { -1 }).clamp(-60, 60);
                }
                Op::Volume(v) => gain.volume.store(v.to_bits(), Ordering::Relaxed),
                Op::Muted(m) => gain.muted.store(m, Ordering::Relaxed),
            }
        }
        let playing = play.unwrap_or(session.is_some());
        let stop = |session: &mut Option<Session>, position: &mut f64| {
            if let Some(mut s) = session.take() {
                *position = s.position(duration);
                s.end(state);
            }
        };

        if let Some(t) = seek {
            // Seeking exactly to the end has no frame to show; stop just before it.
            let t = if t.is_finite() { t.clamp(0.0, (duration - 0.000001).max(0.0)) } else { 0.0 };
            stop(&mut session, &mut position);
            position = t;
            ended = false;
            if playing && steps == 0 {
                session = Some(Session::start(&source, t, &gain, state));
            } else {
                show_still(t);
            }
        }
        // Steps queued after a seek run from the frame it showed, as the Windows engine runs them after its seek.
        if steps != 0 {
            stop(&mut session, &mut position);
            ended = false;
            let shown = lock(state).shown;
            match source.step(shown, steps) {
                Ok(Some(f)) => {
                    position = f.position.clamp(0.0, duration);
                    update(state, |s| {
                        s.shown = f.position;
                        s.frame = Some(f);
                    });
                }
                Ok(None) => {}
                Err(e) => log::debug!("stepping {steps} frames from {shown:.3}s failed: {e:#}"),
            }
        }
        // Then the batch's last word on playing.
        if playing && session.is_none() {
            if ended || position >= duration - 0.001 {
                position = 0.0;
            }
            ended = false;
            session = Some(Session::start(&source, position, &gain, state));
        } else if !playing && session.is_some() {
            stop(&mut session, &mut position);
        }

        if let Some(s) = session.as_mut() {
            position = s.position(duration);
            if let Some(done) = s.finished(source.fps, duration) {
                stop(&mut session, &mut position);
                if let Err(e) = done {
                    bail!("{e}");
                }
                ended = true;
                position = duration;
            }
        }
        let is_playing = session.is_some();
        let mut s = lock(state);
        if s.position != position || s.playing != is_playing || s.ended != ended {
            s.position = position;
            s.playing = is_playing;
            s.ended = ended;
            s.version += 1;
        }
    }
}

/// `NativeVideoThumbnails.CreateAsync` through FFmpeg: for each time, the first frame at or after it, scaled to fit
/// `max` as the Windows reader scales. A few FFmpegs run at once.
pub fn thumbnails(path: &Path, ffmpeg: &Path, duration: f64, count: usize, max: (u32, u32), cancel: &AtomicBool) -> Result<Vec<Frame>> {
    let source = Source::open(path, ffmpeg)?.ok_or_else(|| anyhow!("not a playable video"))?;
    let (width, height) = (source.probe.width, source.probe.height);
    let scale = (max.0 as f64 / width as f64).min(max.1 as f64 / height as f64);
    let tw = (((width as f64 * scale) as u32) & !1).max(2);
    let th = (((height as f64 * scale) as u32) & !1).max(2);
    let results: Vec<Mutex<Option<Frame>>> = (0..count).map(|_| Mutex::new(None)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..count.clamp(1, 4) {
            scope.spawn(|| {
                while !cancel.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= count {
                        break;
                    }
                    let target = duration * i as f64 / count as f64;
                    let slot = Slot::default();
                    let mut found = None;
                    let decoded = source.decode(target, None, Some(1), (tw, th), &slot, |mut f| {
                        f.position = target;
                        found = Some(f);
                        false
                    });
                    if let Err(e) = decoded {
                        log::debug!("a filmstrip frame at {target:.3}s failed: {e:#}");
                    }
                    *lock(&results[i]) = found;
                }
            });
        }
    });
    anyhow::ensure!(!cancel.load(Ordering::Relaxed), "cancelled");
    Ok(results.into_iter().map_while(|r| r.into_inner().unwrap_or_else(|e| e.into_inner())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffmpeg_reads_only_local_files_for_the_media() {
        let args = |c: &Command| c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
        assert_eq!(args(&probe_command(Path::new("ffmpeg"), std::ffi::OsStr::new("file:in.mp4"))), "-nostdin -hide_banner -protocol_whitelist file,pipe -i file:in.mp4");
        let source = Source { ffmpeg: "ffmpeg".into(), input: "file:in.mp4".into(), probe: Probe::default(), video: 0, duration: 1.0, fps: 30.0 };
        assert_eq!(args(&source.command(1.5, "error", true)), "-nostdin -hide_banner -nostats -loglevel error -ss 1.500000 -copyts -protocol_whitelist file,pipe -i file:in.mp4");
    }

    #[test]
    fn pictures_wait_for_the_sound_through_the_outputs_latency() {
        let ms = Duration::from_millis;
        // A usual output: the sound has 1.5 s and a little.
        assert!(!sound_overdue(ms(1500), 0.05));
        assert!(sound_overdue(ms(1600), 0.05));
        // AirPlay's 2 s: a sample written at once is heard after 2 s, so 1.5 s is no reason to start without it.
        assert!(!sound_overdue(ms(1500), 2.0));
        assert!(!sound_overdue(ms(3400), 2.0));
        assert!(sound_overdue(ms(3600), 2.0));
        // Nothing reported yet.
        assert!(!sound_overdue(ms(1400), 0.0));
        assert!(sound_overdue(ms(1600), 0.0));
    }

    #[test]
    fn a_wrong_latency_cant_hold_the_pictures() {
        let ms = Duration::from_millis;
        assert!(!sound_overdue(ms(6400), 60.0));
        assert!(sound_overdue(ms(6600), 60.0));
        // Nonsense counts as no latency.
        for nonsense in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, -3.0] {
            assert!(!sound_overdue(ms(1400), nonsense), "{nonsense}");
            assert!(sound_overdue(ms(1600), nonsense), "{nonsense}");
        }
    }

    #[test]
    fn the_end_plays_out_through_the_outputs_latency() {
        assert_eq!(drain_time(0.12), Duration::from_secs_f64(0.12));
        // Past the second the drain used to stop at.
        assert_eq!(drain_time(2.0), Duration::from_secs(2));
        // At most a few seconds, whatever the output says.
        assert_eq!(drain_time(60.0), Duration::from_secs_f64(MAX_OUTPUT_LATENCY));
        assert_eq!(drain_time(f64::INFINITY), Duration::ZERO);
        assert_eq!(drain_time(f64::NEG_INFINITY), Duration::ZERO);
        assert_eq!(drain_time(f64::NAN), Duration::ZERO);
        assert_eq!(drain_time(-1.0), Duration::ZERO);
    }

    #[test]
    fn the_sound_is_heard_through_the_drain() {
        // 1.5 s written to a 2 s output: nothing heard by the last write...
        assert!(heard(1.5, 2.0) <= 0.0);
        // ...so draining carries on from there: with 2 s left it is where the last write left it, and the sound
        // starts being heard half a second later and is all heard when the drain ends.
        assert_eq!(heard(1.5, drain_time(2.0).as_secs_f64()), heard(1.5, 2.0));
        assert!(heard(1.5, 1.6) < 0.0);
        assert!(heard(1.5, 1.4) > 0.0);
        assert_eq!(heard(1.5, 0.0), 1.5);
    }

    #[test]
    fn the_clock_keeps_the_latency_reported_last() {
        let clock = Clock::default();
        assert_eq!(clock.latency(), 0.0);
        clock.set_latency(2.04);
        assert_eq!(clock.latency(), 2.04);
    }
}
