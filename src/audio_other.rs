//! Listening for the visualizers on Linux (PulseAudio or PipeWire, via `parec`)
//! and Windows (WASAPI loopback). Both hear the whole system's output rather
//! than only the player; nothing is played or stored.

use crate::dsp::{Analyzer, FFT, Spectrum};
use std::{
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub uid: String,
    pub name: String,
}

/// Device choice isn't offered here; the player uses the system default.
pub fn outputs() -> Vec<Output> {
    vec![]
}

pub fn describe(_: &Option<String>) -> String {
    "System default".into()
}

#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
pub enum TapState {
    Off,
    Waiting,
    Running,
    NeedsPermission,
    Failed(String),
}

#[allow(dead_code)]
pub struct Want {
    pub tap: bool,
    pub pid: Option<u32>,
    pub playing: bool,
    pub output: Option<String>,
    pub match_rate: bool,
}

struct Ring {
    samples: Vec<f32>,
    head: usize,
}

/// Latest mono samples.
pub struct Shared {
    ring: Mutex<Ring>,
    rate: AtomicU32,
}

impl Shared {
    fn push(&self, frames: impl Iterator<Item = f32>) {
        let mut r = self.ring.lock().unwrap();
        for s in frames {
            let h = r.head;
            r.samples[h] = s;
            r.head = (h + 1) % FFT;
        }
    }
}

pub struct Audio {
    shared: Arc<Shared>,
    want: AtomicBool,
    quit: AtomicBool,
    done: AtomicBool,
    retry: AtomicBool,
    state: Mutex<TapState>,
}

impl Audio {
    pub fn new() -> Arc<Audio> {
        let audio = Arc::new(Audio {
            shared: Arc::new(Shared { ring: Mutex::new(Ring { samples: vec![0.; FFT], head: 0 }), rate: AtomicU32::new(44_100) }),
            want: AtomicBool::new(false), quit: AtomicBool::new(false), done: AtomicBool::new(false),
            retry: AtomicBool::new(false), state: Mutex::new(TapState::Off),
        });
        let this = audio.clone();
        std::thread::spawn(move || this.control());
        audio
    }

    pub fn set(&self, want: Want) {
        self.want.store(want.tap && want.playing, Relaxed);
    }

    pub fn state(&self) -> TapState {
        self.state.lock().unwrap().clone()
    }

    pub fn retry(&self) {
        self.retry.store(true, Relaxed);
    }

    pub fn shutdown(&self) {
        self.quit.store(true, Relaxed);
        let until = Instant::now() + Duration::from_secs(1);
        while !self.done.load(Relaxed) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn spectrum(&self, analyzer: &mut Analyzer) -> Option<Spectrum> {
        if self.state() != TapState::Running {
            return None;
        }
        let mono: Vec<f32> = {
            let r = self.shared.ring.lock().unwrap();
            (0..FFT).map(|i| r.samples[(r.head + i) % FFT]).collect()
        };
        Some(analyzer.analyze(&mono, self.shared.rate.load(Relaxed) as f32))
    }

    fn control(&self) {
        let mut capture: Option<Capture> = None;
        let mut not_before = Instant::now();
        while !self.quit.load(Relaxed) {
            if self.retry.swap(false, Relaxed) {
                not_before = Instant::now();
            }
            let state = if !self.want.load(Relaxed) {
                capture = None;
                Some(TapState::Off)
            } else if capture.as_mut().is_some_and(|c| !c.alive()) {
                capture = None;
                not_before = Instant::now() + Duration::from_secs(3);
                Some(TapState::Failed("Lost the system's audio output".into()))
            } else if capture.is_none() && Instant::now() >= not_before {
                match Capture::open(self.shared.clone()) {
                    Ok(c) => {
                        capture = Some(c);
                        Some(TapState::Running)
                    }
                    Err(e) => {
                        not_before = Instant::now() + Duration::from_secs(15);
                        Some(TapState::Failed(e.to_string()))
                    }
                }
            } else {
                None
            };
            if let Some(s) = state {
                *self.state.lock().unwrap() = s;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        drop(capture);
        self.done.store(true, Relaxed);
    }
}

#[cfg(not(windows))]
struct Capture(std::process::Child);

#[cfg(not(windows))]
impl Capture {
    fn open(shared: Arc<Shared>) -> anyhow::Result<Capture> {
        use std::{io::Read as _, process::{Command, Stdio}};
        shared.rate.store(44_100, Relaxed);
        let mut child = Command::new("parec")
            .args(["-d", "@DEFAULT_MONITOR@", "--raw", "--format=float32le", "--rate=44100", "--channels=1", "--latency-msec=30"])
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn()
            .map_err(|_| anyhow::anyhow!("Visualizers need “parec” (install pulseaudio-utils)"))?;
        let mut out = child.stdout.take().unwrap();
        // Ends when the child does.
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut held = 0;
            while let Ok(n @ 1..) = out.read(&mut buf[held..]) {
                let len = held + n;
                let whole = len / 4 * 4;
                shared.push(buf[..whole].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())));
                buf.copy_within(whole..len, 0);
                held = len - whole;
            }
        });
        Ok(Capture(child))
    }

    fn alive(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

#[cfg(not(windows))]
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(windows)]
struct Capture {
    _stream: cpal::Stream,
    failed: Arc<AtomicBool>,
}

#[cfg(windows)]
impl Capture {
    fn open(shared: Arc<Shared>) -> anyhow::Result<Capture> {
        use anyhow::{Context as _, bail};
        use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
        let device = cpal::default_host().default_output_device().context("No audio output")?;
        let config = device.default_output_config()?;
        if config.sample_format() != cpal::SampleFormat::F32 {
            bail!("Unsupported audio format");
        }
        let channels = config.channels().max(1) as usize;
        shared.rate.store(config.sample_rate().0, Relaxed);
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        // An input stream on an output device is a WASAPI loopback.
        let stream = device.build_input_stream(
            &config.config(),
            move |data: &[f32], _| shared.push(data.chunks_exact(channels).map(|f| f.iter().sum::<f32>() / channels as f32)),
            move |_| flag.store(true, Relaxed),
            None,
        )?;
        stream.play()?;
        Ok(Capture { _stream: stream, failed })
    }

    fn alive(&mut self) -> bool {
        !self.failed.load(Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ring_keeps_the_latest() {
        let a = Audio::new();
        a.shared.push((0..FFT + 3).map(|i| i as f32));
        let r = a.shared.ring.lock().unwrap();
        assert_eq!((r.samples[r.head], r.samples[(r.head + FFT - 1) % FFT]), (3., (FFT + 2) as f32));
        drop(r);
        a.shutdown();
    }
}
