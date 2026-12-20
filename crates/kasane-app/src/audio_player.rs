//! Preview audio playback via cpal (48kHz stereo mixdown buffer).

use std::sync::{Arc, Mutex};

pub struct Shared {
    pub samples: Vec<f32>, // interleaved stereo 48k
    pub pos: usize,        // frame position
    pub playing: bool,
}

pub struct AudioPlayer {
    shared: Arc<Mutex<Shared>>,
    _stream: Option<cpal::Stream>,
    pub available: bool,
}

impl AudioPlayer {
    pub fn new() -> AudioPlayer {
        let shared = Arc::new(Mutex::new(Shared {
            samples: Vec::new(),
            pos: 0,
            playing: false,
        }));
        let stream = build_stream(Arc::clone(&shared));
        AudioPlayer {
            available: stream.is_some(),
            shared,
            _stream: stream,
        }
    }

    pub fn play(&self, samples: Vec<f32>, start_frame: usize) {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.samples = samples;
        s.pos = start_frame;
        s.playing = true;
    }

    pub fn stop(&self) {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).playing = false;
    }

    /// Current playback position in sample frames, if playing.
    pub fn position(&self) -> Option<usize> {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if s.playing {
            Some(s.pos)
        } else {
            None
        }
    }

    #[allow(dead_code)]
    pub fn finished(&self) -> bool {
        let s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        !s.samples.is_empty() && s.pos * 2 >= s.samples.len()
    }
}

fn build_stream(shared: Arc<Mutex<Shared>>) -> Option<cpal::Stream> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host.default_output_device()?;
    // Prefer 48kHz f32 like Kirihari; fall back to default config.
    let mut chosen: Option<(u32, usize, cpal::SampleFormat)> = None;
    if let Ok(configs) = device.supported_output_configs() {
        for range in configs {
            let rate_ok = range.min_sample_rate().0 <= 48000 && 48000 <= range.max_sample_rate().0;
            if rate_ok && range.sample_format() == cpal::SampleFormat::F32 {
                chosen = Some((48000, range.channels() as usize, cpal::SampleFormat::F32));
                break;
            }
            if chosen.is_none() {
                chosen = Some((
                    range.max_sample_rate().0.min(48000),
                    range.channels() as usize,
                    range.sample_format(),
                ));
            }
        }
    }
    let (rate, channels, format) = match chosen {
        Some(c) => c,
        None => {
            let d = device.default_output_config().ok()?;
            (d.sample_rate().0, d.channels() as usize, d.sample_format())
        }
    };
    let config = cpal::StreamConfig {
        channels: channels as u16,
        sample_rate: cpal::SampleRate(rate),
        buffer_size: cpal::BufferSize::Default,
    };
    let err_fn = |_e: cpal::StreamError| {};
    // The mixdown is 48kHz; if the device runs at another rate the
    // pitch shifts slightly — acceptable v0.1 fallback, position
    // tracking stays in 48k frames.
    let stream = match format {
        cpal::SampleFormat::F32 => {
            let shared = Arc::clone(&shared);
            device.build_output_stream(
                &config,
                move |data: &mut [f32], _| fill(&shared, data, channels, |v| v),
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let shared = Arc::clone(&shared);
            device.build_output_stream(
                &config,
                move |data: &mut [i16], _| fill(&shared, data, channels, |v| (v * 32767.0) as i16),
                err_fn,
                None,
            )
        }
        cpal::SampleFormat::U16 => {
            let shared = Arc::clone(&shared);
            device.build_output_stream(
                &config,
                move |data: &mut [u16], _| {
                    fill(&shared, data, channels, |v| {
                        ((v * 32767.0) as i32 + 32768) as u16
                    })
                },
                err_fn,
                None,
            )
        }
        _ => return None,
    }
    .ok()?;
    stream.play().ok()?;
    Some(stream)
}

fn fill<T: Copy>(
    shared: &Arc<Mutex<Shared>>,
    data: &mut [T],
    channels: usize,
    convert: impl Fn(f32) -> T,
) {
    let silence = convert(0.0);
    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
    if !s.playing {
        data.fill(silence);
        return;
    }
    let frames = data.len() / channels.max(1);
    for i in 0..frames {
        let idx = s.pos * 2;
        let (l, r) = if idx + 1 < s.samples.len() {
            (s.samples[idx], s.samples[idx + 1])
        } else {
            (0.0, 0.0)
        };
        for ch in 0..channels {
            data[i * channels + ch] = convert(if ch == 0 { l } else { r });
        }
        s.pos += 1;
    }
    if s.pos * 2 >= s.samples.len() {
        s.playing = false;
    }
}
