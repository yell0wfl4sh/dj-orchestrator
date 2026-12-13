use std::f32::consts::PI;
use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::analysis::analyze_buffer;
use crate::deck_player::LoadedTrack;
use crate::dsp::Biquad;
use crate::mixer::AutoDjEngine;
use crate::{AudioBuffer, AudioError, AudioResult, ENGINE_SAMPLE_RATE};

/// Decodes MP3, WAV, FLAC, OGG, or M4A/AAC from disk into a 44.1 kHz stereo [`AudioBuffer`].
pub fn decode_audio_file(path: &Path) -> AudioResult<AudioBuffer> {
    let file = File::open(path).map_err(|e| AudioError::Io(format!("{}: {e}", path.display())))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| AudioError::Decode(format!("{}: {e}", path.display())))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| AudioError::Decode(format!("{}: no audio track found", path.display())))?;

    let track_id = track.id;
    let sample_rate = track.codec_params.sample_rate.unwrap_or(ENGINE_SAMPLE_RATE);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| AudioError::Decode(format!("{}: {e}", path.display())))?;

    let mut frames: Vec<[f32; 2]> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        };

        let spec = *decoded.spec();
        let channels = spec.channels.count();
        if channels == 0 {
            continue;
        }

        let duration = decoded.capacity() as u64;
        let buf = sample_buf.get_or_insert_with(|| SampleBuffer::<f32>::new(duration, spec));
        if buf.capacity() < decoded.frames() * channels {
            *buf = SampleBuffer::<f32>::new(duration, spec);
        }
        buf.copy_interleaved_ref(decoded);

        let samples = buf.samples();
        if channels == 1 {
            for &s in samples {
                frames.push([s, s]);
            }
        } else {
            for chunk in samples.chunks_exact(channels) {
                frames.push([chunk[0], chunk[1]]);
            }
        }
    }

    if frames.is_empty() {
        return Err(AudioError::InvalidAudio(format!(
            "{}: decoded 0 audio frames",
            path.display()
        )));
    }

    let raw = AudioBuffer::new(sample_rate, frames);
    Ok(raw.resample_to(ENGINE_SAMPLE_RATE))
}

/// Decodes and analyzes an audio file on disk into a ready-to-mix [`LoadedTrack`].
pub fn load_and_analyze_file(
    path: &Path,
    title_override: Option<String>,
) -> AudioResult<LoadedTrack> {
    let buffer = decode_audio_file(path)?;
    let analysis = analyze_buffer(&buffer);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track");
    let title = title_override.unwrap_or_else(|| stem.to_string());
    let id = stem.to_lowercase().replace(' ', "-");
    let metadata = analysis.into_metadata(
        id,
        title,
        "Crate",
        path.to_string_lossy().to_string(),
        buffer.duration_secs(),
    );

    Ok(LoadedTrack::from_stereo(
        metadata,
        analysis,
        Arc::new(buffer),
    ))
}

/// Writes a stereo [`AudioBuffer`] to a 16-bit PCM WAV file.
pub fn write_wav(path: &Path, buffer: &AudioBuffer) -> AudioResult<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| AudioError::Io(format!("create_dir_all: {e}")))?;
        }
    }

    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: buffer.sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };

    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|e| AudioError::Io(format!("wav create {}: {e}", path.display())))?;

    for &[l, r] in &buffer.frames {
        let li = (l.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        let ri = (r.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        writer
            .write_sample(li)
            .map_err(|e| AudioError::Io(e.to_string()))?;
        writer
            .write_sample(ri)
            .map_err(|e| AudioError::Io(e.to_string()))?;
    }

    writer
        .finalize()
        .map_err(|e| AudioError::Io(format!("wav finalize: {e}")))?;
    Ok(())
}

/// Renders `duration_secs` from an [`AutoDjEngine`] directly into a stereo [`AudioBuffer`].
pub fn render_engine_to_buffer(engine: &mut AutoDjEngine, duration_secs: f64) -> AudioBuffer {
    let total_frames = (duration_secs * f64::from(ENGINE_SAMPLE_RATE)).round() as usize;
    let mut frames = vec![[0.0_f32; 2]; total_frames];
    let chunk_size = 2048;
    for chunk in frames.chunks_mut(chunk_size) {
        engine.process_block(chunk);
    }
    AudioBuffer::new(ENGINE_SAMPLE_RATE, frames)
}

#[inline]
fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// Synthesizes a band-limited international acid-techno demo track for testing and offline demos.
///
/// Uses a key-locked 909 kick, mono rolling sub-bassline in natural minor, PolyBLEP anti-aliased
/// resonant acid sequence, and filtered 909 percussion so beat-sync, phrase locks, and sub-bass
/// swaps can be audited cleanly with zero aliasing artifacts.
pub fn synth_club_demo_track(
    bpm: f32,
    root_hz: f32,
    duration_secs: f64,
    pattern_seed: u32,
) -> AudioBuffer {
    let sr = ENGINE_SAMPLE_RATE as f32;
    let total = (duration_secs * f64::from(ENGINE_SAMPLE_RATE)).round() as usize;
    let mut frames = Vec::with_capacity(total);

    // Natural minor / Dorian club scale ratios (1, 2, b3, 4, 5, b6, b7, 8)
    const MINOR_RATIOS: [f32; 8] = [1.0, 1.1225, 1.1892, 1.3348, 1.4983, 1.5874, 1.7818, 2.0];
    let beat_secs = 60.0 / bpm.clamp(80.0, 180.0);

    let mut noise_state = pattern_seed.wrapping_mul(747_796_405).wrapping_add(28913);
    let mut saw_phase = 0.0_f32;
    let mut acid_lp = Biquad::lowpass(sr, 950.0, 2.2);
    let mut hat_hp = Biquad::highpass(sr, 6_400.0, 0.8);
    let mut hat_lp = Biquad::lowpass(sr, 11_500.0, 0.707);

    // Fold kick pitch tightly into 54..68 Hz locked to root_hz
    let mut kick_f0 = root_hz;
    while kick_f0 > 72.0 {
        kick_f0 *= 0.5;
    }
    while kick_f0 < 48.0 {
        kick_f0 *= 2.0;
    }
    kick_f0 = kick_f0.clamp(52.0, 68.0);

    for i in 0..total {
        let t = i as f32 / sr;
        let beat_pos = t / beat_secs;
        let bar_pos = beat_pos * 0.25;
        let beat_in_bar = (beat_pos as usize) % 4;
        let beat_frac = beat_pos.fract();
        let step16 = (beat_pos * 4.0) as usize;
        let step16_frac = (beat_pos * 4.0).fract();
        let st = step16_frac * (beat_secs * 0.25);

        // 1) Mono club 909 kick on every quarter note
        let kt = beat_frac * beat_secs;
        let kick = if kt < (beat_secs * 0.42).min(0.22) {
            let p_env = (-kt * 44.0).exp();
            let a_env = (-kt * 14.5).exp();
            let ph = 2.0 * PI * (kick_f0 * kt + (130.0 / 44.0) * (1.0 - p_env));
            (ph.sin() * a_env * 1.18 + (-kt * 320.0).exp() * 0.22).tanh() * 0.56
        } else {
            0.0
        };

        // 2) Rolling mono offbeat sub-bassline ducked cleanly behind kick
        let bass_deg = match (step16 + pattern_seed as usize) % 8 {
            6 => 6,
            7 => 4,
            _ => 0,
        };
        let mut bass_freq = root_hz * 0.25 * MINOR_RATIOS[bass_deg];
        while bass_freq < 45.0 {
            bass_freq *= 2.0;
        }
        while bass_freq > 105.0 {
            bass_freq *= 0.5;
        }
        let bass_duck = if beat_frac < 0.24 {
            0.0
        } else {
            ((beat_frac - 0.24) / 0.14).min(1.0)
        };
        let bass_env = bass_duck * (-((beat_frac - 0.24).max(0.0)) * 3.8).exp() * 0.28;
        let bass = (2.0 * PI * bass_freq * t).sin() * bass_env;

        // 3) Band-limited PolyBLEP resonant acid 303 sequence
        let seq_idx = (step16 * 3 + pattern_seed as usize * 5) % MINOR_RATIOS.len();
        let accent = matches!(step16 % 16, 0 | 3 | 6 | 11 | 14);
        let acid_freq = (root_hz * 0.5 * MINOR_RATIOS[seq_idx]).clamp(90.0, 900.0);
        let dt = (acid_freq / sr).clamp(0.0001, 0.45);
        saw_phase += dt;
        if saw_phase >= 1.0 {
            saw_phase -= 1.0;
        }
        let saw_blep = (2.0 * saw_phase - 1.0) - poly_blep(saw_phase, dt);
        if i % 64 == 0 {
            let sweep = 0.5 - 0.5 * (2.0 * PI * (bar_pos / 8.0)).cos();
            let env_boost = if accent { 1.55 } else { 1.0 };
            let cutoff = (320.0 + 1_450.0 * sweep * env_boost).clamp(240.0, 3_600.0);
            acid_lp.set_lowpass(sr, cutoff, if accent { 2.6 } else { 1.8 });
        }
        let acid_env =
            (-st * if accent { 13.0 } else { 20.0 }).exp() * if accent { 0.19 } else { 0.11 };
        let acid_f = acid_lp.process([saw_blep * acid_env, saw_blep * acid_env]);

        // 4) Filtered 909 offbeat open hi-hat + crisp 16th closed hat
        noise_state ^= noise_state << 13;
        noise_state ^= noise_state >> 17;
        noise_state ^= noise_state << 5;
        let noise = ((noise_state as f32) / (u32::MAX as f32)) * 2.0 - 1.0;
        let hat_t = ((beat_frac - 0.5).rem_euclid(1.0)) * beat_secs;
        let open_hat = if hat_t < 0.11 {
            noise * (-hat_t * 32.0).exp() * 0.11
        } else {
            0.0
        };
        let closed_hat = noise * (-st * 75.0).exp() * 0.035;
        let hat = hat_lp.process(hat_hp.process([
            (open_hat + closed_hat) * 0.94,
            (open_hat + closed_hat) * 1.06,
        ]));

        // Keep sub (<120 Hz) strictly centered; pan acid & hats subtly for club width
        let pan = if beat_in_bar.is_multiple_of(2) {
            0.58
        } else {
            0.42
        };
        let mono_low = kick + bass;
        let l = mono_low + acid_f[0] * pan + hat[0];
        let r = mono_low + acid_f[1] * (1.0 - pan) + hat[1];
        frames.push([l.clamp(-0.96, 0.96), r.clamp(-0.96, 0.96)]);
    }

    AudioBuffer::new(ENGINE_SAMPLE_RATE, frames)
}

/// Real-time speaker playback handle backed by `cpal` (enabled by the default `live-audio` feature).
///
/// Uses a dedicated producer thread + ~370 ms stereo ring buffer + linear 48 kHz resampler so
/// the real-time WASAPI/CoreAudio/ALSA callback never blocks on UI/queue locks.
#[cfg(feature = "live-audio")]
pub struct LiveAudioOutput {
    _stream: cpal::Stream,
    running: Arc<std::sync::atomic::AtomicBool>,
    producer: Option<std::thread::JoinHandle<()>>,
}

#[cfg(feature = "live-audio")]
impl Drop for LiveAudioOutput {
    fn drop(&mut self) {
        self.running
            .store(false, std::sync::atomic::Ordering::Relaxed);
        if let Some(handle) = self.producer.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(feature = "live-audio")]
struct StereoRingBuffer {
    buf: Vec<[f32; 2]>,
    read_idx: usize,
    write_idx: usize,
    count: usize,
}

#[cfg(feature = "live-audio")]
impl StereoRingBuffer {
    fn new(capacity: usize) -> Self {
        Self {
            buf: vec![[0.0; 2]; capacity],
            read_idx: 0,
            write_idx: 0,
            count: 0,
        }
    }

    fn free_space(&self) -> usize {
        self.buf.len() - self.count
    }

    fn push_slice(&mut self, frames: &[[f32; 2]]) {
        let cap = self.buf.len();
        for &f in frames {
            if self.count >= cap {
                break;
            }
            self.buf[self.write_idx] = f;
            self.write_idx = (self.write_idx + 1) % cap;
            self.count += 1;
        }
    }

    fn pop_frame(&mut self) -> Option<[f32; 2]> {
        if self.count == 0 {
            return None;
        }
        let f = self.buf[self.read_idx];
        self.read_idx = (self.read_idx + 1) % self.buf.len();
        self.count -= 1;
        Some(f)
    }
}

#[cfg(feature = "live-audio")]
impl LiveAudioOutput {
    /// Starts streaming stereo audio directly from `engine` to the default system audio output.
    /// If `recorder` is provided, every rendered stereo frame is also appended for live WAV export.
    pub fn start(
        engine: Arc<Mutex<AutoDjEngine>>,
        recorder: Option<Arc<Mutex<Vec<[f32; 2]>>>>,
    ) -> AudioResult<Self> {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| AudioError::Playback("no default audio output device found".into()))?;

        let default_cfg = device
            .default_output_config()
            .map_err(|e| AudioError::Playback(e.to_string()))?;

        let channels = default_cfg.channels() as usize;
        let device_sr = default_cfg.sample_rate().0;
        let config: cpal::StreamConfig = default_cfg.into();

        const RING_CAP: usize = 16_384;
        const TARGET_FILL: usize = 11_025;
        let ring = Arc::new(Mutex::new(StereoRingBuffer::new(RING_CAP)));
        let running = Arc::new(AtomicBool::new(true));

        {
            let mut init_chunk = vec![[0.0_f32; 2]; 5_120];
            if let Ok(mut guard) = engine.lock() {
                guard.process_block(&mut init_chunk);
            }
            if let Ok(mut rb) = ring.lock() {
                rb.push_slice(&init_chunk);
            }
        }

        let prod_ring = Arc::clone(&ring);
        let prod_running = Arc::clone(&running);
        let producer = std::thread::Builder::new()
            .name("dj-audio-producer".to_string())
            .spawn(move || {
                let mut block = vec![[0.0_f32; 2]; 512];
                while prod_running.load(Ordering::Relaxed) {
                    let needs_more = prod_ring
                        .lock()
                        .map(|rb| rb.count < TARGET_FILL && rb.free_space() >= block.len())
                        .unwrap_or(false);
                    if !needs_more {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }

                    {
                        let mut guard = match engine.lock() {
                            Ok(g) => g,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        guard.process_block(&mut block);
                    }

                    if let Some(rec) = &recorder {
                        if let Ok(mut rec_guard) = rec.lock() {
                            rec_guard.extend_from_slice(&block);
                        }
                    }

                    if let Ok(mut rb) = prod_ring.lock() {
                        rb.push_slice(&block);
                    }
                }
            })
            .map_err(|e| AudioError::Playback(format!("spawn audio producer: {e}")))?;

        let ratio = f64::from(ENGINE_SAMPLE_RATE) / f64::from(device_sr.max(8_000));
        let mut frac_accum = 0.0_f64;
        let mut prev_frame = [0.0_f32; 2];
        let mut curr_frame = [0.0_f32; 2];

        let err_fn = |err| {
            eprintln!("[audio stream error] {err}");
        };

        let cb_ring = Arc::clone(&ring);
        let stream = device
            .build_output_stream(
                &config,
                move |data: &mut [f32], _| {
                    let mut rb = match cb_ring.lock() {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };

                    for out_frame in data.chunks_mut(channels) {
                        frac_accum += ratio;
                        while frac_accum >= 1.0 {
                            prev_frame = curr_frame;
                            curr_frame = rb.pop_frame().unwrap_or([0.0, 0.0]);
                            frac_accum -= 1.0;
                        }
                        let a = frac_accum as f32;
                        let interp = [
                            prev_frame[0] + (curr_frame[0] - prev_frame[0]) * a,
                            prev_frame[1] + (curr_frame[1] - prev_frame[1]) * a,
                        ];

                        if channels == 1 {
                            out_frame[0] = (interp[0] + interp[1]) * 0.5;
                        } else if channels >= 2 {
                            out_frame[0] = interp[0];
                            out_frame[1] = interp[1];
                            for ch in out_frame.iter_mut().skip(2) {
                                *ch = 0.0;
                            }
                        }
                    }
                },
                err_fn,
                None,
            )
            .map_err(|e| AudioError::Playback(e.to_string()))?;

        stream
            .play()
            .map_err(|e| AudioError::Playback(e.to_string()))?;

        Ok(Self {
            _stream: stream,
            running,
            producer: Some(producer),
        })
    }
}
