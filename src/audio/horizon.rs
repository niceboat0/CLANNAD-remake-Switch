//! Nintendo Switch audio output: rodio mixes every player into one 48 kHz stereo stream, and a
//! Rust-owned thread converts it to 16-bit PCM and queues it on libnx's audout service
//! (switch/nxshim/nxshim.c). Same shape as the android_platform branch's Oboe feeder.
use rodio::mixer::{Mixer, MixerSource, mixer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};

/// Frames per audout buffer: 1024 frames is about 21 ms at 48 kHz.
const FRAMES: usize = 1024;

unsafe extern "C" {
    /// Starts audout with its buffers queued; returns the output sample rate, or 0.
    fn nxshim_audio_open(frames_per_buffer: u32) -> u32;
    /// Returns 0 when queued, 1 to retry the same samples, or -1 on error.
    fn nxshim_audio_write(samples: *const i16, frames: u32) -> i32;
    fn nxshim_audio_close();
}

pub(super) struct HorizonOutput {
    mixer: Mixer,
    running: Arc<AtomicBool>,
    /// HOME menu / sleep: the feeder stops pulling from the mixer, so playback holds its place.
    paused: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl HorizonOutput {
    pub fn open() -> anyhow::Result<Self> {
        // SAFETY: plain libnx service setup in C.
        let rate = unsafe { nxshim_audio_open(FRAMES as u32) };
        anyhow::ensure!(rate != 0, "audout unavailable");
        let (mixer, source) = mixer(2.try_into().unwrap(), rate.try_into().unwrap());
        let running = Arc::new(AtomicBool::new(true));
        let paused = Arc::new(AtomicBool::new(false));
        let (flag, hold) = (running.clone(), paused.clone());
        let worker = thread::Builder::new()
            .name("game-audio".into())
            .spawn(move || play(source, flag, hold))?;
        Ok(Self {
            mixer,
            running,
            paused,
            worker: Some(worker),
        })
    }

    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::SeqCst);
    }
}

impl Drop for HorizonOutput {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        // SAFETY: the feeder thread has stopped writing.
        unsafe { nxshim_audio_close() };
    }
}

fn play(mut source: MixerSource, running: Arc<AtomicBool>, paused: Arc<AtomicBool>) {
    // Keep the feeder off both the render core and the image decoder core.
    clannad_remake::switch::pin_current_thread(2);
    let mut buffer = vec![0i16; FRAMES * 2];
    let mut pending = false;
    while running.load(Ordering::Relaxed) {
        if paused.load(Ordering::Relaxed) {
            // audout plays out what is queued and then idles; nothing is lost from the mix.
            thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        if !pending {
            for sample in buffer.iter_mut() {
                *sample = (source.next().unwrap_or(0.).clamp(-1., 1.) * 32767.).round() as i16;
            }
        }
        // SAFETY: `buffer` holds FRAMES stereo frames.
        match unsafe { nxshim_audio_write(buffer.as_ptr(), FRAMES as u32) } {
            0 => pending = false,
            1 => pending = true,
            _ => {
                eprintln!("audout write failed; audio stopped");
                break;
            }
        }
    }
}
