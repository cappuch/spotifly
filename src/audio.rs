//! Routes the player's sound through the equalizer.
//!
//! Spotify's player exposes no audio, so this uses a Core Audio process tap
//! (macOS 14.2+): macOS hands us that one process's output and silences the
//! original; we equalize it and play it on the same device. Nothing is stored.
//! When neither EQ nor visualizers are wanted, the tap isn't created and the
//! player's output goes to the hardware untouched.

use crate::dsp::{Analyzer, Eq, Equalizer, FFT, Spectrum};
use anyhow::{Result, anyhow, bail};
use objc2::{msg_send, rc::Retained, runtime::{AnyClass, AnyObject}};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUUID};
use std::{
    ffi::c_void,
    ptr,
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed}},
    time::{Duration, Instant},
};

type ObjectId = u32;
type Status = i32;
type IoProc = unsafe extern "C" fn(ObjectId, *const c_void, *const BufferList, *const c_void, *mut BufferList, *const c_void, *mut c_void) -> Status;
type IoProcId = *const c_void;

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[repr(C)]
struct Buffer {
    channels: u32,
    bytes: u32,
    data: *mut c_void,
}

#[repr(C)]
struct BufferList {
    count: u32,
    first: Buffer,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyData(id: ObjectId, addr: *const Address, qs: u32, q: *const c_void, size: *mut u32, data: *mut c_void) -> Status;
    fn AudioObjectGetPropertyDataSize(id: ObjectId, addr: *const Address, qs: u32, q: *const c_void, size: *mut u32) -> Status;
    fn AudioObjectSetPropertyData(id: ObjectId, addr: *const Address, qs: u32, q: *const c_void, size: u32, data: *const c_void) -> Status;
    fn AudioHardwareCreateAggregateDevice(desc: *const AnyObject, out: *mut ObjectId) -> Status;
    fn AudioHardwareDestroyAggregateDevice(id: ObjectId) -> Status;
    fn AudioDeviceCreateIOProcID(id: ObjectId, proc_: IoProc, client: *mut c_void, out: *mut IoProcId) -> Status;
    fn AudioDeviceDestroyIOProcID(id: ObjectId, proc_: IoProcId) -> Status;
    fn AudioDeviceStart(id: ObjectId, proc_: IoProcId) -> Status;
    fn AudioDeviceStop(id: ObjectId, proc_: IoProcId) -> Status;
}

// Absent before macOS 14.2, so looked up at run time rather than linked.
unsafe extern "C" {
    fn dlsym(handle: *mut c_void, name: *const std::ffi::c_char) -> *mut c_void;
}
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

const SYSTEM: ObjectId = 1;

const fn code(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

fn addr(selector: &[u8; 4], scope: &[u8; 4]) -> Address {
    Address { selector: code(selector), scope: code(scope), element: 0 }
}

fn check(s: Status, what: &str) -> Result<()> {
    if s == 0 { Ok(()) } else { Err(anyhow!("{what} (error {s})")) }
}

fn get<T: Copy>(id: ObjectId, a: Address, zero: T) -> Result<T> {
    let (mut out, mut size) = (zero, size_of::<T>() as u32);
    check(unsafe { AudioObjectGetPropertyData(id, &a, 0, ptr::null(), &mut size, &mut out as *mut T as *mut c_void) }, "Core Audio query failed")?;
    Ok(out)
}

fn get_string(id: ObjectId, selector: &[u8; 4]) -> Result<String> {
    let p: *mut NSString = get(id, addr(selector, b"glob"), ptr::null_mut())?;
    // Core Audio returns a retained CFString, bridged to NSString.
    let s = unsafe { Retained::from_raw(p) }.ok_or_else(|| anyhow!("no name"))?;
    Ok(s.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub uid: String,
    pub name: String,
}

/// Every device with output channels.
pub fn outputs() -> Vec<Output> {
    let a = addr(b"dev#", b"glob");
    let mut size = 0;
    if unsafe { AudioObjectGetPropertyDataSize(SYSTEM, &a, 0, ptr::null(), &mut size) } != 0 {
        return vec![];
    }
    let mut ids = vec![0 as ObjectId; size as usize / 4];
    if unsafe { AudioObjectGetPropertyData(SYSTEM, &a, 0, ptr::null(), &mut size, ids.as_mut_ptr() as *mut c_void) } != 0 {
        return vec![];
    }
    ids.truncate(size as usize / 4);
    ids.into_iter().filter_map(|id| {
        let mut n = 0;
        unsafe { AudioObjectGetPropertyDataSize(id, &addr(b"stm#", b"outp"), 0, ptr::null(), &mut n) };
        // Skip our own private aggregate.
        let uid = get_string(id, b"uid ").ok().filter(|u| n > 0 && !u.starts_with("gpui-spot-"))?;
        Some(Output { uid, name: get_string(id, b"lnam").ok()? })
    }).collect()
}

fn default_output() -> Result<ObjectId> {
    get(SYSTEM, addr(b"dOut", b"glob"), 0)
}

fn device(uid: &Option<String>) -> Result<ObjectId> {
    if let Some(uid) = uid {
        let s = NSString::from_str(uid);
        let p: *const NSString = &*s;
        let (mut id, mut size) = (0 as ObjectId, 4);
        let st = unsafe {
            AudioObjectGetPropertyData(SYSTEM, &addr(b"uidd", b"glob"), 8, &p as *const _ as *const c_void, &mut size, &mut id as *mut _ as *mut c_void)
        };
        if st == 0 && id != 0 {
            return Ok(id);
        }
    }
    // Unplugged: fall back to wherever sound goes now.
    default_output()
}

fn rate(id: ObjectId) -> Result<f64> {
    get(id, addr(b"nsrt", b"glob"), 0.)
}

fn set_rate(id: ObjectId, hz: f64) -> Result<()> {
    check(unsafe { AudioObjectSetPropertyData(id, &addr(b"nsrt", b"glob"), 0, ptr::null(), 8, &hz as *const f64 as *const c_void) }, "Couldn't change the sample rate")
}

/// "MacBook Pro Speakers · 48 kHz"
pub fn describe(uid: &Option<String>) -> String {
    let Ok(id) = device(uid) else { return "No output".into() };
    let name = get_string(id, b"lnam").unwrap_or_default();
    match rate(id) {
        Ok(r) if r > 0. => format!("{name} · {} kHz", r / 1000.),
        _ => name,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum TapState {
    Off,
    Waiting,
    Running,
    NeedsPermission,
    Failed(String),
}

#[derive(Clone, PartialEq)]
pub struct Want {
    pub tap: bool,
    pub pid: Option<u32>,
    pub playing: bool,
    pub output: Option<String>,
    pub match_rate: bool,
    pub eq: Eq,
}

const RING: usize = 16_384;

/// Shared with the real-time thread, which must never block on it.
struct Shared {
    eq: Mutex<Eq>,
    ring: Box<[AtomicU32]>,
    head: AtomicUsize,
    frames: AtomicU64,
    /// Set once any non-zero sample has arrived.
    heard: AtomicBool,
    rate: AtomicU32,
}

pub struct Audio {
    shared: Arc<Shared>,
    want: Mutex<Want>,
    state: Mutex<TapState>,
    retry: AtomicBool,
    quit: AtomicBool,
    done: AtomicBool,
}

impl Audio {
    pub fn new() -> Arc<Audio> {
        let shared = Arc::new(Shared {
            eq: Mutex::new(Eq::default()),
            ring: (0..RING).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0),
            frames: AtomicU64::new(0),
            heard: AtomicBool::new(false),
            rate: AtomicU32::new(48_000),
        });
        let want = Want { tap: false, pid: None, playing: false, output: None, match_rate: false, eq: Eq::default() };
        let audio = Arc::new(Audio {
            shared, want: Mutex::new(want), state: Mutex::new(TapState::Off),
            retry: AtomicBool::new(false), quit: AtomicBool::new(false), done: AtomicBool::new(false),
        });
        let this = audio.clone();
        std::thread::spawn(move || this.control());
        audio
    }

    pub fn set(&self, want: Want) {
        if let Ok(mut eq) = self.shared.eq.lock() {
            *eq = want.eq;
        }
        *self.want.lock().unwrap() = want;
    }

    pub fn state(&self) -> TapState {
        self.state.lock().unwrap().clone()
    }

    /// Tries again after permission was granted.
    pub fn retry(&self) {
        self.retry.store(true, Relaxed);
    }

    /// Takes the tap down and restores the sample rate.
    pub fn shutdown(&self) {
        self.quit.store(true, Relaxed);
        let until = Instant::now() + Duration::from_secs(2);
        while !self.done.load(Relaxed) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The current spectrum, if real audio is flowing.
    pub fn spectrum(&self, analyzer: &mut Analyzer) -> Option<Spectrum> {
        if *self.state.lock().unwrap() != TapState::Running {
            return None;
        }
        let head = self.shared.head.load(Relaxed);
        let mono: Vec<f32> = (0..FFT).map(|i| f32::from_bits(self.shared.ring[(head + RING - FFT + i) % RING].load(Relaxed))).collect();
        Some(analyzer.analyze(&mono, self.shared.rate.load(Relaxed) as f32))
    }

    fn control(&self) {
        let mut tap: Option<Tap> = None;
        let mut blocked = false;
        let mut failures = 0u32;
        let mut not_before = Instant::now();
        let mut silent_since: Option<Instant> = None;
        let mut restore: Option<(ObjectId, f64)> = None;
        let mut last_frames = (0u64, Instant::now());
        while !self.quit.load(Relaxed) {
            let want = self.want.lock().unwrap().clone();
            if self.retry.swap(false, Relaxed) {
                blocked = false;
                failures = 0;
                not_before = Instant::now();
            }
            let out = device(&want.output).ok();

            // Match Spotify's 44.1 kHz so the system doesn't resample.
            match (want.match_rate, out, restore) {
                (true, Some(id), None) => {
                    if let Ok(r) = rate(id) {
                        if r != 44_100. && set_rate(id, 44_100.).is_ok() {
                            restore = Some((id, r));
                        }
                    }
                }
                (on, id, Some((old, r))) if !on || id != Some(old) => {
                    let _ = set_rate(old, r);
                    restore = None;
                }
                _ => {}
            }

            let now_rate = out.and_then(|o| rate(o).ok());
            let stale = tap.as_ref().is_some_and(|t| {
                !want.tap || Some(t.pid) != want.pid || Some(t.output) != out || Some(t.rate) != now_rate
            });
            if stale {
                tap = None;
                silent_since = None;
            }
            let state = if !want.tap {
                blocked = false;
                failures = 0;
                TapState::Off
            } else if blocked {
                TapState::NeedsPermission
            } else if tap.is_some() {
                // Frames stopping means the device went to sleep or vanished.
                let frames = self.shared.frames.load(Relaxed);
                if frames != last_frames.0 {
                    last_frames = (frames, Instant::now());
                }
                let heard = self.shared.heard.load(Relaxed);
                if heard || !want.playing {
                    silent_since = None;
                }
                let silent = silent_since.get_or_insert_with(Instant::now).elapsed();
                if last_frames.1.elapsed() > Duration::from_secs(3) {
                    tap = None;
                    last_frames.1 = Instant::now();
                    TapState::Waiting
                } else if want.playing && !heard && silent > Duration::from_millis(3500) {
                    // macOS delivers silence when access is refused. Never leave
                    // the music muted: take the tap down and say so.
                    tap = None;
                    blocked = true;
                    TapState::NeedsPermission
                } else {
                    TapState::Running
                }
            } else {
                match (want.pid, out) {
                    (Some(pid), Some(out)) if Instant::now() >= not_before && want.playing => {
                        self.shared.heard.store(false, Relaxed);
                        silent_since = None;
                        last_frames.1 = Instant::now();
                        match Tap::open(pid, out, self.shared.clone()) {
                            Ok(Some(t)) => {
                                tap = Some(t);
                                failures = 0;
                                TapState::Running
                            }
                            // The player hasn't opened its audio output yet.
                            Ok(None) => TapState::Waiting,
                            Err(e) => {
                                failures += 1;
                                not_before = Instant::now() + Duration::from_secs(2u64.pow(failures.min(5)));
                                if failures >= 3 { TapState::Failed(e.to_string()) } else { TapState::Waiting }
                            }
                        }
                    }
                    _ => match self.state() {
                        s @ TapState::Failed(_) => s,
                        _ => TapState::Waiting,
                    },
                }
            };
            *self.state.lock().unwrap() = state;
            std::thread::sleep(Duration::from_millis(250));
        }
        drop(tap);
        if let Some((id, r)) = restore {
            let _ = set_rate(id, r);
        }
        self.done.store(true, Relaxed);
    }
}

/// Lives on the real-time thread once the device starts.
struct Processor {
    shared: Arc<Shared>,
    eq: Equalizer,
    scratch: Vec<f32>,
}

struct Tap {
    pid: u32,
    output: ObjectId,
    rate: f64,
    tap: ObjectId,
    aggregate: ObjectId,
    io: IoProcId,
    processor: *mut Processor,
}

unsafe impl Send for Tap {}

impl Tap {
    /// `None` if the process isn't known to Core Audio yet.
    fn open(pid: u32, output: ObjectId, shared: Arc<Shared>) -> Result<Option<Tap>> {
        let (mut process, mut size) = (0 as ObjectId, 4);
        let q = pid as i32;
        let st = unsafe {
            AudioObjectGetPropertyData(SYSTEM, &addr(b"id2p", b"glob"), 4, &q as *const i32 as *const c_void, &mut size, &mut process as *mut _ as *mut c_void)
        };
        if st != 0 || process == 0 {
            return Ok(None);
        }
        let Some(cls) = AnyClass::get(c"CATapDescription") else {
            bail!("Equalizing needs macOS 14.2 or later");
        };
        let create = unsafe { dlsym(RTLD_DEFAULT, c"AudioHardwareCreateProcessTap".as_ptr()) };
        if create.is_null() {
            bail!("Equalizing needs macOS 14.2 or later");
        }
        let create: unsafe extern "C" fn(*const AnyObject, *mut ObjectId) -> Status = unsafe { std::mem::transmute(create) };

        let uid = get_string(output, b"uid ")?;
        let rate = rate(output)?;
        let uuid = NSUUID::new();
        let mut t = Tap { pid, output, rate, tap: 0, aggregate: 0, io: ptr::null(), processor: ptr::null_mut() };

        unsafe {
            let processes = NSArray::from_retained_slice(&[NSNumber::new_u32(process)]);
            let desc: Retained<AnyObject> = {
                let raw: *mut AnyObject = msg_send![cls, alloc];
                let raw: *mut AnyObject = msg_send![raw, initStereoMixdownOfProcesses: &*processes];
                Retained::from_raw(raw).ok_or_else(|| anyhow!("Couldn't describe the audio tap"))?
            };
            let _: () = msg_send![&*desc, setUUID: &*uuid];
            let _: () = msg_send![&*desc, setName: &*NSString::from_str("gpui-spot equalizer")];
            let _: () = msg_send![&*desc, setPrivate: true];
            // CATapMutedWhenTapped: the original is audible again the moment we let go.
            let _: () = msg_send![&*desc, setMuteBehavior: 2isize];
            check(create(&*desc, &mut t.tap), "macOS refused access to the player's audio")?;

            let s = |v: &str| -> Retained<AnyObject> { Retained::into_super(Retained::into_super(NSString::from_str(v))) };
            let n = |v: i32| -> Retained<AnyObject> { Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_i32(v)))) };
            let dict = |pairs: &[(&str, Retained<AnyObject>)]| -> Retained<AnyObject> {
                let keys: Vec<_> = pairs.iter().map(|p| NSString::from_str(p.0)).collect();
                let refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
                let vals: Vec<_> = pairs.iter().map(|p| p.1.clone()).collect();
                let d = NSDictionary::from_retained_objects(&refs, &vals);
                Retained::cast_unchecked(d)
            };
            let list = |v: Retained<AnyObject>| -> Retained<AnyObject> { Retained::cast_unchecked(NSArray::from_retained_slice(&[v])) };
            let uuid_text = uuid.UUIDString().to_string();
            let aggregate = dict(&[
                ("uid", s(&format!("gpui-spot-{uuid_text}"))),
                ("name", s("gpui-spot")),
                ("private", n(1)),
                ("stacked", n(0)),
                ("tapautostart", n(1)),
                ("master", s(&uid)),
                // No input channels: we never touch the microphone.
                ("subdevices", list(dict(&[("uid", s(&uid)), ("channels-in", n(0))]))),
                ("taps", list(dict(&[("uid", s(&uuid_text)), ("drift", n(1))]))),
            ]);
            check(AudioHardwareCreateAggregateDevice(&*aggregate, &mut t.aggregate), "Couldn't create the equalizer device")?;

            shared.rate.store(rate as u32, Relaxed);
            let mut eq = Equalizer::new(rate);
            if let Ok(target) = shared.eq.lock() {
                eq.set(*target);
            }
            t.processor = Box::into_raw(Box::new(Processor { shared, eq, scratch: vec![0.; 16_384] }));
            check(AudioDeviceCreateIOProcID(t.aggregate, io_proc, t.processor as *mut c_void, &mut t.io), "Couldn't start the equalizer")?;
            check(AudioDeviceStart(t.aggregate, t.io), "Couldn't start the equalizer")?;
        }
        Ok(Some(t))
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        unsafe {
            if !self.io.is_null() {
                AudioDeviceStop(self.aggregate, self.io);
                AudioDeviceDestroyIOProcID(self.aggregate, self.io);
            }
            if self.aggregate != 0 {
                AudioHardwareDestroyAggregateDevice(self.aggregate);
            }
            if self.tap != 0 {
                let f = dlsym(RTLD_DEFAULT, c"AudioHardwareDestroyProcessTap".as_ptr());
                if !f.is_null() {
                    let f: unsafe extern "C" fn(ObjectId) -> Status = std::mem::transmute(f);
                    f(self.tap);
                }
            }
            if !self.processor.is_null() {
                // The IO proc is gone, so nothing else holds this.
                drop(Box::from_raw(self.processor));
            }
        }
    }
}

unsafe fn buffers<'a>(list: *const BufferList) -> &'a [Buffer] {
    if list.is_null() {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(&raw const (*list).first, (*list).count as usize) }
}

unsafe extern "C" fn io_proc(
    _: ObjectId, _: *const c_void, input: *const BufferList, _: *const c_void, output: *mut BufferList, _: *const c_void, client: *mut c_void,
) -> Status {
    let p = unsafe { &mut *(client as *mut Processor) };
    let (ins, outs) = unsafe { (buffers(input), buffers(output)) };
    for o in outs {
        if !o.data.is_null() {
            unsafe { ptr::write_bytes(o.data as *mut u8, 0, o.bytes as usize) };
        }
    }
    // Tap streams come after any device streams.
    let Some(i) = ins.last().filter(|b| !b.data.is_null() && b.channels > 0) else { return 0 };
    let channels = i.channels as usize;
    let frames = (i.bytes as usize / 4 / channels).min(p.scratch.len() / 2);
    let src = unsafe { std::slice::from_raw_parts(i.data as *const f32, frames * channels) };
    let buf = &mut p.scratch[..frames * 2];
    let mut any = false;
    for (d, s) in buf.chunks_exact_mut(2).zip(src.chunks_exact(channels)) {
        d[0] = s[0];
        d[1] = s[(channels > 1) as usize];
        any |= d[0] != 0. || d[1] != 0.;
    }
    if any {
        p.shared.heard.store(true, Relaxed);
    }
    if let Ok(eq) = p.shared.eq.try_lock() {
        p.eq.set(*eq);
    }
    p.eq.process(buf);

    let mut head = p.shared.head.load(Relaxed);
    for f in buf.chunks_exact(2) {
        p.shared.ring[head].store(((f[0] + f[1]) * 0.5).to_bits(), Relaxed);
        head = (head + 1) % RING;
    }
    p.shared.head.store(head, Relaxed);
    p.shared.frames.fetch_add(frames as u64, Relaxed);

    // Outputs may be one interleaved buffer or one buffer per channel.
    let mut channel = 0;
    for o in outs {
        let n = o.channels as usize;
        if o.data.is_null() || n == 0 {
            continue;
        }
        let dst = unsafe { std::slice::from_raw_parts_mut(o.data as *mut f32, o.bytes as usize / 4) };
        for (d, s) in dst.chunks_exact_mut(n).zip(buf.chunks_exact(2)) {
            for (k, d) in d.iter_mut().enumerate() {
                if channel + k < 2 {
                    *d = s[channel + k];
                }
            }
        }
        channel += n;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_outputs() {
        // Every Mac has at least one; CI machines may not.
        for o in outputs() {
            assert!(!o.uid.is_empty() && device(&Some(o.uid)).is_ok());
        }
        assert!(device(&Some("no-such-device".into())).is_ok() == default_output().is_ok());
    }

    /// Taps a real process: `TAP_PID=… cargo test real_tap -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_tap() {
        let pid: u32 = std::env::var("TAP_PID").unwrap().parse().unwrap();
        let audio = Audio::new();
        audio.set(Want { tap: true, pid: Some(pid), playing: true, output: None, match_rate: false, eq: Eq { on: true, ..Eq::default() } });
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(500));
            println!("{:?} frames={} heard={}", audio.state(), audio.shared.frames.load(Relaxed), audio.shared.heard.load(Relaxed));
        }
        audio.shutdown();
        assert!(audio.done.load(Relaxed));
    }

    #[test]
    fn io_proc_fills_both_layouts() {
        let shared = Arc::new(Shared {
            eq: Mutex::new(Eq::default()),
            ring: (0..RING).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicUsize::new(0), frames: AtomicU64::new(0), heard: AtomicBool::new(false), rate: AtomicU32::new(48_000),
        });
        let mut p = Processor { shared: shared.clone(), eq: Equalizer::new(48_000.), scratch: vec![0.; 1024] };
        let mut src: Vec<f32> = (0..64).map(|i| if i % 2 == 0 { 0.25 } else { -0.5 }).collect();
        let input = BufferList { count: 1, first: Buffer { channels: 2, bytes: 256, data: src.as_mut_ptr() as *mut c_void } };
        // Four interleaved channels: the extra two stay silent.
        let mut dst = vec![9f32; 128];
        let mut out = BufferList { count: 1, first: Buffer { channels: 4, bytes: 512, data: dst.as_mut_ptr() as *mut c_void } };
        let client = &mut p as *mut Processor as *mut c_void;
        unsafe { io_proc(0, ptr::null(), &input, ptr::null(), &mut out, ptr::null(), client) };
        assert_eq!(&dst[..8], &[0.25, -0.5, 0., 0., 0.25, -0.5, 0., 0.]);
        // One buffer per channel.
        #[repr(C)]
        struct Two { count: u32, b: [Buffer; 2] }
        let (mut l, mut r) = (vec![9f32; 32], vec![9f32; 32]);
        let mut out = Two { count: 2, b: [
            Buffer { channels: 1, bytes: 128, data: l.as_mut_ptr() as *mut c_void },
            Buffer { channels: 1, bytes: 128, data: r.as_mut_ptr() as *mut c_void },
        ] };
        unsafe { io_proc(0, ptr::null(), &input, ptr::null(), &mut out as *mut Two as *mut BufferList, ptr::null(), client) };
        assert!(l.iter().all(|s| *s == 0.25) && r.iter().all(|s| *s == -0.5));
        assert!(shared.heard.load(Relaxed) && shared.frames.load(Relaxed) == 64);
        // No input: silence, not stale data.
        let empty = BufferList { count: 0, first: Buffer { channels: 0, bytes: 0, data: ptr::null_mut() } };
        unsafe { io_proc(0, ptr::null(), &empty, ptr::null(), &mut out as *mut Two as *mut BufferList, ptr::null(), client) };
        assert!(l.iter().all(|s| *s == 0.));
    }
}
