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

/// Synthesizes a musical Indian-raga + dhol-groove + 909-acid-techno track for testing & demos.
///
/// Uses Bhairav / Phrygian-dominant Indian intervals over a punchy 4/4 kick, offbeat hats,
/// syncopated dhol-like low-mid bounce, and shimmering trance arpeggio so beat-sync,
/// FL kick-loops, and harmonic bass swaps are clearly audible!
pub fn synth_kiki_desi_track(
    bpm: f32,
    root_hz: f32,
    duration_secs: f64,
    pattern_seed: u32,
) -> AudioBuffer {
    let sr = ENGINE_SAMPLE_RATE as f32;
    let total = (duration_secs * f64::from(ENGINE_SAMPLE_RATE)).round() as usize;
    let mut frames = Vec::with_capacity(total);

    // Bhairav / Desi-trance modal ratios (1, b2, 3, 4, 5, b6, 7, 8)
    const RAGA_RATIOS: [f32; 8] = [1.0, 1.0667, 1.25, 1.3333, 1.5, 1.6, 1.875, 2.0];
    let beat_secs = 60.0 / bpm;

    let mut noise_state = pattern_seed.wrapping_mul(747_796_405).wrapping_add(28913);

    for i in 0..total {
        let t = i as f32 / sr;
        let beat_pos = t / beat_secs;
        let beat_in_bar = (beat_pos as usize) % 4;
        let beat_frac = beat_pos.fract();
        let step16 = (beat_pos * 4.0) as usize;
        let step16_frac = (beat_pos * 4.0).fract();

        // 1) Driving 909 kick on every quarter note
        let kt = beat_frac * beat_secs;
        let kick = if kt < 0.24 {
            let p_env = (-kt * 40.0).exp();
            let a_env = (-kt * 13.5).exp();
            let ph = 2.0 * PI * (46.0 * kt + (120.0 / 40.0) * (1.0 - p_env));
            (ph.sin() * a_env + (-kt * 280.0).exp() * 0.28).tanh() * 0.52
        } else {
            0.0
        };

        // 2) Syncopated Dhol / Tabla low-mid bounce (hits on 16th steps 0, 3, 6, 10, 14)
        let dhol_hit = matches!(step16 % 16, 0 | 3 | 6 | 10 | 14);
        let st = step16_frac * (beat_secs * 0.25);
        let dhol = if dhol_hit && st < 0.14 {
            let df = if step16 % 16 == 3 || step16 % 16 == 10 {
                235.0
            } else {
                165.0
            };
            (2.0 * PI * df * st).sin() * (-st * 28.0).exp() * 0.22
        } else {
            0.0
        };

        // 3) Hypnotic rolling offbeat bassline
        let bass_idx = (step16 + pattern_seed as usize) % 4;
        let bass_freq = root_hz * 0.25 * RAGA_RATIOS[if bass_idx == 3 { 4 } else { 0 }];
        let bass_env = if beat_frac > 0.22 {
            (-(beat_frac - 0.22) * 5.0).exp() * 0.20
        } else {
            0.0
        };
        let bass = (2.0 * PI * bass_freq * t).sin() * bass_env;

        // 4) KI/KI Acid / Sitar-like Indian raga trance arp
        let arp_idx = (step16 * 3 + pattern_seed as usize * 2) % RAGA_RATIOS.len();
        let arp_freq = root_hz * RAGA_RATIOS[arp_idx];
        let arp_env = (-st * 16.0).exp() * 0.14;
        let saw = 2.0 * ((arp_freq * t).fract()) - 1.0;
        let sine = (2.0 * PI * arp_freq * t).sin();
        let lead = (saw * 0.45 + sine * 0.55) * arp_env;

        // 5) Crisp offbeat hi-hat
        noise_state ^= noise_state << 13;
        noise_state ^= noise_state >> 17;
        noise_state ^= noise_state << 5;
        let noise = ((noise_state as f32) / (u32::MAX as f32)) * 2.0 - 1.0;
        let hat_t = ((beat_frac - 0.5).rem_euclid(1.0)) * beat_secs;
        let hat = if hat_t < 0.10 {
            noise * (-hat_t * 36.0).exp() * 0.08
        } else {
            0.0
        };

        // Subtle stereo panning on arp & dhol
        let pan = if beat_in_bar.is_multiple_of(2) {
            0.65
        } else {
            0.35
        };
        let l = kick + bass + dhol * 0.9 + lead * pan + hat * 0.85;
        let r = kick + bass + dhol * 1.1 + lead * (1.0 - pan) + hat * 1.15;
        frames.push([l.clamp(-0.98, 0.98), r.clamp(-0.98, 0.98)]);
    }

    AudioBuffer::new(ENGINE_SAMPLE_RATE, frames)
}

/// Real-time speaker playback handle backed by `cpal` (enabled by the default `live-audio` feature).
#[cfg(feature = "live-audio")]
pub struct LiveAudioOutput {
    _stream: cpal::Stream,
}

#[cfg(feature = "live-audio")]
impl LiveAudioOutput {
    /// Starts streaming stereo audio directly from `engine` to the default system audio output.
    /// If `recorder` is provided, every rendered stereo frame is also appended for live WAV export.
    pub fn start(
        engine: Arc<Mutex<AutoDjEngine>>,
        recorder: Option<Arc<Mutex<Vec<[f32; 2]>>>>,
    ) -> AudioResult<Self> {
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

        // Simple sample-rate ratio accumulator if device runs at 48 kHz vs internal 44.1 kHz.
        let ratio = f64::from(ENGINE_SAMPLE_RATE) / f64::from(device_sr.max(8_000));
        let mut frac_accum = 0.0_f64;
        let mut last_frame = [0.0_f32; 2];

        let err_fn = |err| {
            eprintln!("[audio stream error] {err}");
        };

        let stream = device
            .build_output_stream(
                &config,
                move |data: &mut [f32], _| {
                    let mut guard = match engine.lock() {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };

                    let mut rec_guard = recorder.as_ref().and_then(|r| r.lock().ok());

                    for out_frame in data.chunks_mut(channels) {
                        frac_accum += ratio;
                        while frac_accum >= 1.0 {
                            last_frame = guard.next_frame();
                            if let Some(rec) = rec_guard.as_mut() {
                                rec.push(last_frame);
                            }
                            frac_accum -= 1.0;
                        }

                        if channels == 1 {
                            out_frame[0] = (last_frame[0] + last_frame[1]) * 0.5;
                        } else if channels >= 2 {
                            out_frame[0] = last_frame[0];
                            out_frame[1] = last_frame[1];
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

        Ok(Self { _stream: stream })
    }
}
