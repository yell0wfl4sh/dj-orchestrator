#!/usr/bin/env python3
"""
Studio 4-Stem Separator, Beatgrid, Arrangement & Club Telemetry Analyzer for dj-orchestrator.

Uses Meta Demucs (htdemucs on CUDA GPU when available) to split any track into 4 clean stems:
  - drums.wav
  - bass.wav
  - vocals.wav
  - other.wav (synths / leads / pads / melodic elements)

Then runs octave-safe wide-range (70-185 BPM) beat tracking with sub-frame parabolic lag
refinement directly on the isolated `drums.wav` stem, extracts transient-snapped beat/bar
timestamps, Foote checkerboard novelty structural cues (pick-in, drop, clean loop, mix-out),
ITU-R BS.1770 K-weighted loudness normalization, Camelot key + 12-bin chroma, club acoustic
telemetry, and 160-point per-stem timeline waveforms into `analysis.json`.
"""

import argparse
import hashlib
import json
import math
import sys
from pathlib import Path

import librosa
import numpy as np
import soundfile as sf
import torch
from demucs.apply import apply_model
from demucs.pretrained import get_model
from scipy.signal import butter, sosfilt

TARGET_SR = 44100
WAVEFORM_BUCKETS = 160
ANALYSIS_VERSION = 5


def file_cache_key(path: Path) -> str:
    stat = path.stat()
    # Key by filename + byte size (independent of copy mtime so cached stems stay reusable)
    raw = f"{path.name}|{stat.st_size}".encode("utf-8")
    return hashlib.sha1(raw).hexdigest()[:16]


def load_stereo_audio(path: Path, sr: int = TARGET_SR) -> np.ndarray:
    """Loads audio as float32 shape (2, N) at 44.1 kHz."""
    y, _ = librosa.load(str(path), sr=sr, mono=False)
    if y.ndim == 1:
        y = np.stack([y, y], axis=0)
    elif y.shape[0] > 2:
        y = y[:2, :]
    return np.ascontiguousarray(y, dtype=np.float32)


def separate_stems_gpu(audio_2xn: np.ndarray, model_name: str = "htdemucs") -> dict[str, np.ndarray]:
    """Runs Demucs htdemucs on CUDA GPU (with shifts=1) or CPU fallback -> dict of (2, N) float32 stems."""
    device = "cuda" if torch.cuda.is_available() else "cpu"
    shifts = 1 if device == "cuda" else 0
    model = get_model(model_name)
    model.to(device)
    model.eval()

    wav = torch.from_numpy(audio_2xn).unsqueeze(0).to(device)  # (1, 2, N)
    # Normalize as Demucs expects, then denormalize back to original loudness
    ref = wav.mean(dim=1)
    mean = ref.mean()
    std = ref.std().clamp(min=1e-5)
    wav_norm = (wav - mean) / std

    with torch.no_grad():
        sources = apply_model(
            model,
            wav_norm,
            shifts=shifts,
            split=True,
            overlap=0.25,
            progress=False,
            device=device,
        )[0]  # (S, 2, N)

    sources = sources * std + mean
    sources_np = sources.detach().cpu().numpy().astype(np.float32)

    stems = {}
    for idx, name in enumerate(model.sources):
        stems[name] = np.clip(sources_np[idx], -1.0, 1.0)
    return stems


def _estimate_camelot_chroma_detailed(
    harmonic_mono: np.ndarray, sr: int
) -> tuple[str, list[float], float]:
    """Computes normalized 12-bin chroma, Krumhansl-Schmuckler Camelot key, and max key correlation."""
    max_len = sr * 45
    if len(harmonic_mono) > max_len:
        start = (len(harmonic_mono) - max_len) // 2
        seg = harmonic_mono[start : start + max_len]
    else:
        seg = harmonic_mono

    if len(seg) < 2048 or float(np.max(np.abs(seg))) < 1e-6:
        uniform = [round(1.0 / math.sqrt(12.0), 5)] * 12
        return "8A", uniform, 0.0

    chroma_mat = librosa.feature.chroma_cqt(y=seg, sr=sr, hop_length=2048)
    chroma_vec = np.mean(chroma_mat, axis=1).astype(np.float64)
    norm = float(np.linalg.norm(chroma_vec))
    if norm > 1e-9:
        chroma_norm = chroma_vec / norm
    else:
        chroma_norm = np.ones(12, dtype=np.float64) / math.sqrt(12.0)

    major_profile = np.array(
        [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88]
    )
    minor_profile = np.array(
        [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17]
    )
    major_camelot = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1]
    minor_camelot = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10]

    best_corr = -1.0
    best_key = "8A"
    if float(np.std(chroma_norm)) > 1e-9:
        for root in range(12):
            rotated = np.roll(chroma_norm, -root)
            c_maj = float(np.corrcoef(rotated, major_profile)[0, 1])
            if math.isfinite(c_maj) and c_maj > best_corr:
                best_corr = c_maj
                best_key = f"{major_camelot[root]}B"
            c_min = float(np.corrcoef(rotated, minor_profile)[0, 1])
            if math.isfinite(c_min) and c_min > best_corr:
                best_corr = c_min
                best_key = f"{minor_camelot[root]}A"
    else:
        best_corr = 0.0

    return best_key, [round(float(x), 5) for x in chroma_norm], float(max(0.0, best_corr))


def estimate_camelot_and_chroma(harmonic_mono: np.ndarray, sr: int) -> tuple[str, list[float]]:
    """Computes normalized 12-bin chroma + Krumhansl-Schmuckler Camelot key from harmonic stems."""
    best_key, chroma, _ = _estimate_camelot_chroma_detailed(harmonic_mono, sr)
    return best_key, chroma


def _k_weighting_sos(sr: int) -> np.ndarray:
    """Builds 2-stage ITU-R BS.1770-4 K-weighting SOS filter (high-shelf + RLB high-pass) for sample rate `sr`."""
    fs = float(sr)

    # Stage 1: Acoustic head-effect high-shelf (+4 dB above ~1681.97 Hz)
    f0_shelf = 1681.974450955533
    g_db = 3.999843853973347
    q_shelf = 0.7071752369554196
    k1 = math.tan(math.pi * f0_shelf / fs)
    vh = 10.0 ** (g_db / 20.0)
    vb = vh ** 0.4996667741545416
    a0_1 = 1.0 + k1 / q_shelf + k1 * k1
    b0_1 = (vh + vb * k1 / q_shelf + k1 * k1) / a0_1
    b1_1 = 2.0 * (k1 * k1 - vh) / a0_1
    b2_1 = (vh - vb * k1 / q_shelf + k1 * k1) / a0_1
    a1_1 = 2.0 * (k1 * k1 - 1.0) / a0_1
    a2_1 = (1.0 - k1 / q_shelf + k1 * k1) / a0_1

    # Stage 2: Revised Low-frequency B-weighting (RLB) 2nd-order high-pass (~38.14 Hz)
    f0_hp = 38.13547087602444
    q_hp = 0.5003270373238773
    k2 = math.tan(math.pi * f0_hp / fs)
    a0_2 = 1.0 + k2 / q_hp + k2 * k2
    b0_2 = 1.0 / a0_2
    b1_2 = -2.0 / a0_2
    b2_2 = 1.0 / a0_2
    a1_2 = 2.0 * (k2 * k2 - 1.0) / a0_2
    a2_2 = (1.0 - k2 / q_hp + k2 * k2) / a0_2

    return np.array(
        [
            [b0_1, b1_1, b2_1, 1.0, a1_1, a2_1],
            [b0_2, b1_2, b2_2, 1.0, a1_2, a2_2],
        ],
        dtype=np.float64,
    )


def compute_k_weighted_loudness(full_2xn: np.ndarray, sr: int) -> tuple[float, float]:
    """
    Computes ITU-R BS.1770 K-weighted integrated active loudness (`lufs_db`) and peak-safe
    `auto_gain` targeting -11.5 dBFS K-weighted active RMS (~0.266 linear), capped by p99
    peak headroom (0.88 / p99) and clamped to [0.45, 2.4].
    """
    n_samples = full_2xn.shape[1]
    if n_samples < 64:
        return -70.0, 1.0

    sos_k = _k_weighting_sos(sr)
    k_sig = sosfilt(sos_k, full_2xn.astype(np.float64), axis=1)
    chan_sq = k_sig[0] * k_sig[0] + k_sig[1] * k_sig[1]

    # BS.1770 400 ms gating blocks with 75% overlap (100 ms hop)
    block_len = max(1, int(round(0.400 * sr)))
    hop_len = max(1, int(round(0.100 * sr)))

    if n_samples >= block_len:
        cumsum = np.concatenate(([0.0], np.cumsum(chan_sq, dtype=np.float64)))
        starts = np.arange(0, n_samples - block_len + 1, hop_len)
        z_blocks = (cumsum[starts + block_len] - cumsum[starts]) / float(block_len)
        l_blocks = -0.691 + 10.0 * np.log10(np.maximum(z_blocks, 1e-12))

        abs_mask = l_blocks > -70.0
        if np.any(abs_mask):
            z_abs_mean = float(np.mean(z_blocks[abs_mask]))
            rel_thresh = -0.691 + 10.0 * math.log10(max(z_abs_mean, 1e-12)) - 10.0
            rel_mask = abs_mask & (l_blocks > rel_thresh)
            if np.any(rel_mask):
                z_gated = float(np.mean(z_blocks[rel_mask]))
            else:
                z_gated = z_abs_mean
        else:
            z_gated = float(np.mean(z_blocks))
    else:
        z_gated = float(np.mean(chan_sq))

    if z_gated <= 1e-12:
        lufs_db = -70.0
        k_rms = 1e-6
    else:
        lufs_db = float(-0.691 + 10.0 * math.log10(z_gated))
        # Per-channel active K-weighted RMS (matches mono RMS scale for centered club mixes)
        k_rms = math.sqrt(0.5 * z_gated)

    # p99 stereo peak headroom guard so transient peaks remain cleanly below limiter ceiling
    stereo_abs = np.maximum(np.abs(full_2xn[0]), np.abs(full_2xn[1]))
    p99 = float(np.percentile(stereo_abs, 99))
    peak_cap = 0.88 / max(p99, 1e-4)
    target_gain = 0.266 / max(k_rms, 1e-6)
    auto_gain = float(np.clip(min(target_gain, peak_cap), 0.45, 2.4))
    return lufs_db, auto_gain


def refine_beats_to_drum_transients(
    beat_times: list[float], drums_mono: np.ndarray, sr: int
) -> list[float]:
    """
    Snaps each beat timestamp within +-38 ms to the exact peak drum/kick transient
    attack (<320 Hz) on the isolated `drums.wav` stem for sub-2 ms phase alignment.
    """
    if len(beat_times) < 4 or len(drums_mono) < sr:
        return beat_times

    # Low-mid kick/snare punch envelope (40..320 Hz) for sharp transient detection
    sos = butter(4, [40.0, 320.0], btype="bandpass", fs=sr, output="sos")
    punch = sosfilt(sos, drums_mono).astype(np.float32)

    # ~1.45 ms RMS attack energy envelope + positive half-wave derivative (onset attack peak)
    hop = 64
    n_frames = len(punch) // hop
    if n_frames < 16:
        return beat_times
    framed = punch[: n_frames * hop].reshape(n_frames, hop)
    env = np.sqrt(np.mean(framed * framed, axis=1) + 1e-12)
    diff = np.maximum(0.0, np.diff(env, prepend=env[0]))

    med_diff = float(np.median(diff[diff > 0])) if np.any(diff > 0) else 1e-4
    threshold = med_diff * 2.4
    max_shift_frames = int((0.038 * sr) / hop)  # +-38 ms window

    refined = list(beat_times)
    offsets_ms = []
    for i, t in enumerate(beat_times):
        center = int(round((t * sr) / hop))
        lo = max(0, center - max_shift_frames)
        hi = min(n_frames - 1, center + max_shift_frames)
        if hi <= lo:
            continue
        seg = diff[lo : hi + 1]
        best_rel = int(np.argmax(seg))
        if float(seg[best_rel]) >= threshold:
            # Walk back 1 frame (~1.5 ms) from max slope to true transient start
            snapped_frame = max(0, lo + best_rel - 1)
            snapped_t = (snapped_frame * hop) / float(sr)
            offsets_ms.append((snapped_t - t) * 1000.0)
            refined[i] = snapped_t

    # Apply median global phase bias to un-snapped (quiet intro/breakdown) beats
    if len(offsets_ms) >= 8:
        med_bias_s = float(np.median(offsets_ms)) / 1000.0
        for i in range(len(refined)):
            if refined[i] == beat_times[i]:
                refined[i] = max(0.0, beat_times[i] + med_bias_s)

    # Guarantee strictly monotonic beat intervals adapted to the track's tempo (70..185 BPM)
    diffs = [beat_times[i] - beat_times[i - 1] for i in range(1, len(beat_times)) if beat_times[i] > beat_times[i - 1]]
    med_ibi = float(np.median(diffs)) if diffs else 0.45
    min_step = max(0.15, med_ibi * 0.65)
    for i in range(1, len(refined)):
        if refined[i] <= refined[i - 1] + min_step:
            refined[i] = refined[i - 1] + med_ibi

    return refined


def _unbiased_norm_ac(env: np.ndarray, max_size: int) -> np.ndarray:
    """Zero-mean unbiased normalized autocorrelation up to `max_size` lags."""
    n = len(env)
    ms = min(max_size, n - 1)
    if ms < 8:
        return np.zeros(max(8, ms), dtype=np.float64)
    centered = env.astype(np.float64) - float(np.mean(env))
    ac = librosa.autocorrelate(centered, max_size=ms)
    counts = np.maximum(1.0, n - np.arange(len(ac), dtype=np.float64))
    ac = ac / counts
    ac0 = float(ac[0])
    if ac0 <= 1e-12:
        return np.zeros_like(ac)
    return ac / ac0


def _sample_ac(ac: np.ndarray, lag: float) -> float:
    i0 = int(lag)
    if i0 < 1 or i0 + 1 >= len(ac):
        return 0.0
    frac = lag - i0
    return float(ac[i0] * (1.0 - frac) + ac[i0 + 1] * frac)


def _parabolic_peak_lag(ac: np.ndarray, approx_lag: float, search_rad: int = 2) -> tuple[float, float]:
    """Sub-frame parabolic (Gaussian log-quadratic when positive) interpolation around local AC maximum."""
    n = len(ac)
    c = int(round(approx_lag))
    lo = max(1, c - search_rad)
    hi = min(n - 2, c + search_rad)
    if hi < lo:
        return approx_lag, 0.0
    seg = ac[lo : hi + 1]
    p = lo + int(np.argmax(seg))
    ym, y0, yp = float(ac[p - 1]), float(ac[p]), float(ac[p + 1])
    if ym > 1e-6 and y0 > 1e-6 and yp > 1e-6:
        lm, l0, lp = math.log(ym), math.log(y0), math.log(yp)
        denom = lm - 2.0 * l0 + lp
        if denom < -1e-12:
            delta = float(np.clip(0.5 * (lm - lp) / denom, -0.5, 0.5))
            peak_val = math.exp(l0 - 0.25 * (lm - lp) * delta)
            return float(p) + delta, float(peak_val)
    denom = ym - 2.0 * y0 + yp
    if denom < -1e-12:
        delta = float(np.clip(0.5 * (ym - yp) / denom, -0.5, 0.5))
        peak_val = y0 - 0.25 * (ym - yp) * delta
        return float(p) + delta, float(peak_val)
    return float(p), y0


def estimate_true_kick_bpm(drums_mono: np.ndarray, sr: int) -> float:
    """
    Octave-safe wide-range (70.0..=185.0 BPM) tempo estimator fusing:
      - Low-end kick envelope (35-135 Hz bandpass RMS positive diff)
      - Backbeat snare/clap envelope (200-2500 Hz bandpass onset)
      - Full drum stem onset strength autocorrelation

    Applies harmonic verification (1/2x, 2/3x, 3/4x, 4/3x, 3/2x, 2x) against 1-beat kick
    periodicity and 2-beat backbeat periodicity, followed by multi-multiple parabolic
    sub-frame lag refinement for <= 0.05 BPM precision.
    """
    hop = 512
    fps = sr / float(hop)
    n_f = len(drums_mono) // hop
    if n_f < 64:
        return 126.0

    # 1) Low-end kick envelope (35-135 Hz bandpass RMS positive diff)
    sos_kick = butter(4, [35.0, 135.0], btype="bandpass", fs=sr, output="sos")
    kick = sosfilt(sos_kick, drums_mono).astype(np.float32)
    env_k_rms = np.sqrt(np.mean(kick[: n_f * hop].reshape(n_f, hop) ** 2, axis=1) + 1e-12)
    env_k = np.maximum(0.0, np.diff(env_k_rms, prepend=env_k_rms[0]))

    # 2) Backbeat snare/clap envelope (200-2500 Hz bandpass RMS positive diff;
    #    linear RMS preserves true snare/clap backbeat prominence over softer ghost hats)
    sos_snare = butter(4, [200.0, 2500.0], btype="bandpass", fs=sr, output="sos")
    snare = sosfilt(sos_snare, drums_mono).astype(np.float32)
    env_s_rms = np.sqrt(np.mean(snare[: n_f * hop].reshape(n_f, hop) ** 2, axis=1) + 1e-12)
    env_s = np.maximum(0.0, np.diff(env_s_rms, prepend=env_s_rms[0]))

    # 3) Full drum stem onset envelope
    env_d = librosa.onset.onset_strength(y=drums_mono, sr=sr, hop_length=hop, aggregate=np.median)

    drums_rms = float(np.sqrt(np.mean(drums_mono * drums_mono))) + 1e-9
    kick_rms = float(np.sqrt(np.mean(kick * kick)))
    snare_rms = float(np.sqrt(np.mean(snare * snare)))
    kick_w = float(np.clip((kick_rms / drums_rms) / 0.14, 0.15, 1.0))
    snare_w = float(np.clip((snare_rms / drums_rms) / 0.12, 0.0, 1.0))

    max_lag = min(n_f - 1, int(fps * 5.2))
    ac_k = _unbiased_norm_ac(env_k, max_lag)
    ac_s = _unbiased_norm_ac(env_s, max_lag)
    ac_d = _unbiased_norm_ac(env_d, max_lag)

    w_k = 0.56 * kick_w
    w_s = 0.22 * snare_w
    w_d = 0.22
    w_sum = w_k + w_s + w_d

    # Fused curves for sub-frame parabolic refinement (mild Gaussian smoothing removes
    # triangular discrete-impulse bias so 3-point log-parabolic lag refinement is unbiased):
    # 1-beat lag aligns with kick + full drums; 2/4/8-beat lags also align with backbeat snare
    g_kern = np.array([0.135335, 0.606531, 1.0, 0.606531, 0.135335], dtype=np.float64)
    g_kern /= float(np.sum(g_kern))
    ac_fuse_1_raw = (w_k * ac_k + w_d * ac_d) / max(w_k + w_d, 1e-6)
    ac_fuse_2_raw = (w_k * ac_k + w_s * ac_s + w_d * ac_d) / max(w_sum, 1e-6)
    ac_fuse_1 = np.convolve(np.maximum(0.0, ac_fuse_1_raw), g_kern, mode="same")
    ac_fuse_2 = np.convolve(np.maximum(0.0, ac_fuse_2_raw), g_kern, mode="same")
    # Preserve peak scale relative to center tap (g_kern[2] ~ 0.4026)
    ac_fuse_1 /= float(g_kern[2])
    ac_fuse_2 /= float(g_kern[2])

    def refine_bpm_parabolic(cand_bpm: float) -> float:
        lag_est = fps * 60.0 / cand_bpm
        num = 0.0
        den = 0.0
        for mult, curve, rad in ((1, ac_fuse_1, 2), (2, ac_fuse_2, 3), (4, ac_fuse_2, 4), (8, ac_fuse_2, 5)):
            target = lag_est * mult
            if target < 4.0 or target + rad + 2 >= len(curve):
                continue
            ref_lag, pk_val = _parabolic_peak_lag(curve, target, search_rad=rad)
            unit_lag = ref_lag / float(mult)
            if pk_val > 0.12 and abs(unit_lag - lag_est) / max(lag_est, 1.0) <= 0.025:
                # Inverse-variance weighting: unit-lag variance scales as 1 / mult^2
                weight = pk_val * float(mult * mult)
                num += unit_lag * weight
                den += weight
        if den <= 1e-9:
            return float(np.clip(cand_bpm, 70.0, 185.0))
        refined_lag = num / den
        return float(np.clip(fps * 60.0 / max(refined_lag, 1.0), 70.0, 185.0))

    def eval_features(cand_bpm: float) -> tuple[float, dict[str, float]]:
        if cand_bpm < 70.0 or cand_bpm > 185.0:
            return -1.0, {}
        lag = fps * 60.0 / cand_bpm
        k1 = max(0.0, _sample_ac(ac_k, lag))
        k2 = max(0.0, _sample_ac(ac_k, lag * 2.0))
        k4 = max(0.0, _sample_ac(ac_k, lag * 4.0))
        k_half = max(0.0, _sample_ac(ac_k, lag * 0.5))

        s1 = max(0.0, _sample_ac(ac_s, lag))
        s2 = max(0.0, _sample_ac(ac_s, lag * 2.0))
        # Backbeat snare peaks at 2-beat lag while remaining weaker at 1-beat lag
        backbeat = max(0.0, s2 - 0.55 * s1)

        d1 = max(0.0, _sample_ac(ac_d, lag))
        d2 = max(0.0, _sample_ac(ac_d, lag * 2.0))

        kick_term = k1 * 0.58 + k2 * 0.28 + k4 * 0.14
        drum_term = d1 * 0.65 + d2 * 0.35
        base = (w_k * kick_term + w_s * backbeat + w_d * drum_term) / max(w_sum, 1e-6)

        # Suppress half-tempo aliases when kicks repeat cleanly every half-beat (true pulse is 2x)
        if cand_bpm * 2.0 <= 185.0 and k1 > 0.15 and kick_w > 0.25:
            half_ratio = k_half / (k1 + 1e-6)
            if half_ratio > 0.55:
                base -= 0.24 * min(1.0, (half_ratio - 0.55) / 0.35) * k1

        # Suppress double-tempo aliases where both 1-beat kick and 2-beat backbeat are absent
        if cand_bpm * 0.5 >= 70.0 and k1 < 0.18 and s2 < 0.25 and k2 > 0.40:
            base *= 0.80

        # Mild log-tempo prior centered at 128 BPM (<1% tilt across 105..160 BPM)
        prior = 1.0 + 0.035 * math.exp(-0.5 * (math.log2(cand_bpm / 128.0) / 0.48) ** 2)
        feats = {
            "k1": k1,
            "k2": k2,
            "k4": k4,
            "k_half": k_half,
            "s1": s1,
            "s2": s2,
            "backbeat": backbeat,
            "d1": d1,
        }
        return base * prior, feats

    # Fine grid search across 70.0..=185.0 BPM (0.1 BPM step)
    bpm_grid = np.linspace(70.0, 185.0, 1151)
    scores = np.array([eval_features(float(b))[0] for b in bpm_grid], dtype=np.float64)

    # Collect top 4 well-separated local peaks from the grid
    seed_bpms: list[float] = []
    order = np.argsort(scores)[::-1]
    for idx in order:
        b = float(bpm_grid[idx])
        if all(abs(b - prev) > 3.5 for prev in seed_bpms):
            seed_bpms.append(b)
            if len(seed_bpms) >= 4:
                break
    if not seed_bpms:
        return 126.0

    # Expand full harmonic candidate family (1/2, 2/3, 3/4, 1, 4/3, 3/2, 2x) with parabolic refinement
    harmonic_ratios = (1.0, 0.5, 2.0, 2.0 / 3.0, 3.0 / 2.0, 0.75, 4.0 / 3.0)
    candidates: list[float] = []
    for sb in seed_bpms:
        for r in harmonic_ratios:
            cb = sb * r
            if 70.0 <= cb <= 185.0:
                rb = refine_bpm_parabolic(cb)
                if all(abs(rb - prev) > 0.35 for prev in candidates):
                    candidates.append(rb)

    # Evaluate refined candidates and pick best
    scored_cands: list[tuple[float, float, dict[str, float]]] = []
    for cb in candidates:
        sc, feats = eval_features(cb)
        scored_cands.append((sc, cb, feats))
    scored_cands.sort(key=lambda item: item[0], reverse=True)

    best_score, best_bpm, best_feats = scored_cands[0]

    # Explicit octave & subharmonic safety guard (3/4, 2/3, 1/2, 3/2, 2x):
    # Ensure 135-160+ BPM club tracks are never pulled to 3:4, 2:3, or 1:2 subharmonics,
    # and double-time aliases never beat a cleaner 1-beat kick + 2-beat backbeat fundamental.
    for ratio in (2.0, 1.5, 4.0 / 3.0, 0.75, 2.0 / 3.0, 0.5):
        target_bpm = best_bpm * ratio
        if not (70.0 <= target_bpm <= 185.0):
            continue
        rel_bpm = refine_bpm_parabolic(target_bpm)
        rel_score, rel_feats = eval_features(rel_bpm)
        if not rel_feats:
            continue

        if ratio > 1.0:
            # Prefer higher harmonic (2x, 3/2x, 4/3x) if it has clearly superior 1-beat kick
            # periodicity or true 2-beat backbeat periodicity while within close score range
            stronger_kick = (
                rel_feats["k1"] >= 0.30
                and rel_feats["k1"] >= best_feats["k1"] + 0.18
                and rel_score >= best_score * 0.85
            )
            octave_kick_present = (
                ratio == 2.0
                and rel_feats["k1"] >= 0.35
                and rel_feats["k1"] >= 0.75 * best_feats["k1"]
                and rel_feats["k_half"] < 0.45 * rel_feats["k1"]
                and rel_score >= best_score * 0.90
            )
            cleaner_backbeat = (
                snare_w >= 0.30
                and rel_feats["backbeat"] >= 0.45
                and rel_feats["backbeat"] >= best_feats["backbeat"] + 0.25
                and rel_score >= best_score * 0.88
            )
            half_time_backbeat = (
                ratio == 2.0
                and snare_w >= 0.30
                and best_feats["k1"] < 0.25
                and best_feats["s1"] >= 0.45
                and best_feats["s1"] >= 0.55 * max(best_feats["s2"], 1e-6)
                and rel_feats["s2"] >= 0.45
                and rel_feats["s1"] < 0.55 * rel_feats["s2"]
                and rel_feats["k4"] >= 0.45
                and rel_feats["d1"] >= 0.15
                and rel_feats["d1"] >= 0.35 * max(best_feats["d1"], 1e-6)
                and rel_score >= best_score * 0.48
            )
            if stronger_kick or octave_kick_present or cleaner_backbeat or half_time_backbeat:
                best_score, best_bpm, best_feats = rel_score, rel_bpm, rel_feats
        else:
            # Only step down to a lower harmonic if current peak lacks both 1-beat kick & backbeat
            # while the lower harmonic locks onto strong 1-beat kick + backbeat
            if (
                best_feats["k1"] < 0.16
                and best_feats["backbeat"] < 0.22
                and rel_feats["k1"] >= 0.45
                and rel_score >= best_score * 0.95
            ):
                best_score, best_bpm, best_feats = rel_score, rel_bpm, rel_feats

    return round(float(best_bpm), 2)


def track_beats_on_drums(drums_mono: np.ndarray, full_mono: np.ndarray, sr: int) -> tuple[float, list[float]]:
    """High-precision beat tracking anchored to wide-range kick/backbeat tempo with transient snapping."""
    hop = 512
    true_kick_bpm = estimate_true_kick_bpm(drums_mono, sr)

    # Kick + backbeat weighted onset envelope so DP beat tracker locks onto the percussion grid
    sos_kick = butter(4, [35.0, 150.0], btype="bandpass", fs=sr, output="sos")
    kick = sosfilt(sos_kick, drums_mono).astype(np.float32)
    sos_snare = butter(4, [200.0, 2500.0], btype="bandpass", fs=sr, output="sos")
    snare = sosfilt(sos_snare, drums_mono).astype(np.float32)

    onset_kick = librosa.onset.onset_strength(y=kick, sr=sr, hop_length=hop, aggregate=np.median)
    onset_snare = librosa.onset.onset_strength(y=snare, sr=sr, hop_length=hop, aggregate=np.median)
    onset_drums = librosa.onset.onset_strength(y=drums_mono, sr=sr, hop_length=hop, aggregate=np.median)
    onset_full = librosa.onset.onset_strength(y=full_mono, sr=sr, hop_length=hop, aggregate=np.median)

    def norm_env(e: np.ndarray) -> np.ndarray:
        mx = float(np.max(e))
        return e / mx if mx > 1e-6 else e

    drums_rms = float(np.sqrt(np.mean(drums_mono * drums_mono))) + 1e-9
    snare_rms = float(np.sqrt(np.mean(snare * snare)))
    w_snare = 0.14 * float(np.clip((snare_rms / drums_rms) / 0.12, 0.0, 1.0))
    w_kick = 0.56 - 0.5 * w_snare
    w_drums = 0.34 - 0.5 * w_snare
    w_full = 0.10

    onset_env = (
        norm_env(onset_kick) * w_kick
        + norm_env(onset_snare) * w_snare
        + norm_env(onset_drums) * w_drums
        + norm_env(onset_full) * w_full
    )

    _, beat_frames = librosa.beat.beat_track(
        onset_envelope=onset_env,
        sr=sr,
        hop_length=hop,
        bpm=true_kick_bpm,
        tightness=130.0,
        trim=False,
    )
    beat_times = librosa.frames_to_time(beat_frames, sr=sr, hop_length=hop).tolist()

    # Snap every beat to the exact drum transient attack (<320 Hz) at ~1.45 ms precision
    beat_times = refine_beats_to_drum_transients(beat_times, drums_mono, sr)

    # Refine global BPM from multi-bar (16-beat / 8-beat) trimmed median span of transient-snapped beats
    bpm = true_kick_bpm
    span = 16 if len(beat_times) >= 20 else (8 if len(beat_times) >= 10 else 1)
    if len(beat_times) > span:
        span_bpms = []
        for i in range(span, len(beat_times)):
            dt = beat_times[i] - beat_times[i - span]
            if dt > 0.25:
                cand = (60.0 * span) / dt
                if abs(cand - true_kick_bpm) / max(true_kick_bpm, 1.0) <= 0.04:
                    span_bpms.append(cand)
        if span_bpms:
            span_bpms.sort()
            lo = (len(span_bpms) * 3) // 10
            hi = max(lo + 1, (len(span_bpms) * 7) // 10)
            bpm = float(np.mean(span_bpms[lo:hi]))

    # Pick downbeat phase (offset 0..3) maximizing low-end kick energy on Beat 1
    if len(beat_times) >= 16:
        best_off = 0
        best_e = -1.0
        win = int(sr * 0.08)
        for off in range(4):
            e = 0.0
            for t in beat_times[off::4][:128]:
                s = int(t * sr)
                seg = kick[max(0, s) : min(len(kick), s + win)]
                if len(seg) > 0:
                    e += float(np.mean(seg * seg))
            if e > best_e:
                best_e = e
                best_off = off
        beat_times = beat_times[best_off:]

    # Extrapolate beat_times cleanly back toward 0s (in 4-beat bar chunks to preserve downbeat phase)
    # and forward to end of track so there are zero gaps
    duration = len(full_mono) / float(sr)
    beat_period = 60.0 / max(bpm, 60.0)
    if not beat_times:
        beat_times = np.arange(0.0, duration, beat_period).tolist()
    else:
        bar_period = 4.0 * beat_period
        while beat_times[0] - bar_period >= 0.0:
            b0 = beat_times[0] - bar_period
            beat_times = [b0, b0 + beat_period, b0 + 2.0 * beat_period, b0 + 3.0 * beat_period] + beat_times
        while beat_times[-1] + beat_period < duration:
            beat_times.append(beat_times[-1] + beat_period)

    return round(bpm, 2), [round(float(t), 4) for t in beat_times]


def _foote_checkerboard_kernel(half_width: int) -> np.ndarray:
    """Gaussian-tapered Foote checkerboard novelty kernel of size (2L, 2L)."""
    l_hw = max(1, half_width)
    size = 2 * l_hw
    coords = np.arange(size, dtype=np.float64) - (l_hw - 0.5)
    xx, yy = np.meshgrid(coords, coords)
    sigma = l_hw * 0.5
    gauss = np.exp(-(xx * xx + yy * yy) / (2.0 * sigma * sigma))
    checker = np.ones((size, size), dtype=np.float64)
    checker[:l_hw, l_hw:] = -1.0
    checker[l_hw:, :l_hw] = -1.0
    kernel = checker * gauss
    pos_sum = float(np.sum(kernel[kernel > 0]))
    neg_sum = float(-np.sum(kernel[kernel < 0]))
    if pos_sum > 1e-12:
        kernel[kernel > 0] /= pos_sum
    if neg_sum > 1e-12:
        kernel[kernel < 0] /= neg_sum
    return kernel


def compute_foote_novelty(
    bar_drums: list[float],
    bar_bass: list[float],
    bar_vocals: list[float],
    bar_other: list[float],
) -> np.ndarray:
    """
    Computes a bar-level Foote checkerboard novelty curve from L2-normalized 4-stem bar features
    [drums, bass, vocals, other] via cosine self-similarity matrix convolution (half-width 4/8 bars).
    """
    num_bars = len(bar_drums)
    if num_bars < 4:
        return np.zeros(num_bars, dtype=np.float64)

    feat = np.column_stack([bar_drums, bar_bass, bar_vocals, bar_other]).astype(np.float64)
    norms = np.linalg.norm(feat, axis=1, keepdims=True)
    feat_norm = np.divide(feat, norms, out=np.zeros_like(feat), where=norms > 1e-9)
    ssm = feat_norm @ feat_norm.T

    def convolve_diag(half_width: int) -> np.ndarray:
        kernel = _foote_checkerboard_kernel(half_width)
        size = 2 * half_width
        ssm_pad = np.pad(ssm, pad_width=half_width, mode="edge")
        nov = np.zeros(num_bars, dtype=np.float64)
        for b in range(num_bars):
            patch = ssm_pad[b : b + size, b : b + size]
            nov[b] = max(0.0, float(np.sum(patch * kernel)))
        mx = float(np.max(nov))
        return nov / mx if mx > 1e-9 else nov

    if num_bars >= 24:
        nov = 0.5 * convolve_diag(4) + 0.5 * convolve_diag(8)
    elif num_bars >= 8:
        nov = convolve_diag(4)
    else:
        nov = convolve_diag(2)

    mx = float(np.max(nov))
    return nov / mx if mx > 1e-9 else nov


def compute_club_telemetry(
    full_2xn: np.ndarray,
    drums_m: np.ndarray,
    bass_m: np.ndarray,
    vocals_m: np.ndarray,
    other_m: np.ndarray,
    beat_times: list[float],
    pick_in_secs: float,
    mix_out_secs: float,
    key_corr: float,
    sr: int,
) -> dict[str, float]:
    """
    Computes club acoustic telemetry scalars:
      - sub_to_mid_db: 20-120 Hz vs 500-2000 Hz power ratio (dB) on full mix
      - low_mono_corr: Pearson correlation of L/R channels filtered <120 Hz
      - four_on_floor_score: quarter-note <150 Hz kick consistency across track body
      - harmonic_rigidity: tonal concentration (CQT chroma entropy + key salience) & HPR
      - sub_rumble_ratio: off-beat [0.35, 0.85] vs on-beat [0.0, 0.25] <120 Hz sub energy
    """
    n_samples = full_2xn.shape[1]
    full_f64 = full_2xn.astype(np.float64)

    # 1) sub_to_mid_db (20-120 Hz vs 500-2000 Hz stereo power ratio in dB)
    sos_sub = butter(4, [20.0, 120.0], btype="bandpass", fs=sr, output="sos")
    sos_mid = butter(4, [500.0, 2000.0], btype="bandpass", fs=sr, output="sos")
    sub_stereo = sosfilt(sos_sub, full_f64, axis=1)
    mid_stereo = sosfilt(sos_mid, full_f64, axis=1)
    p_sub = float(np.mean(sub_stereo * sub_stereo))
    p_mid = float(np.mean(mid_stereo * mid_stereo))
    sub_to_mid_db = float(np.clip(10.0 * math.log10((p_sub + 1e-12) / (p_mid + 1e-12)), -40.0, 40.0))

    # 2) low_mono_corr (Pearson correlation between L & R filtered <120 Hz)
    sos_lp120 = butter(4, 120.0, btype="lowpass", fs=sr, output="sos")
    l_low = sosfilt(sos_lp120, full_f64[0])
    r_low = sosfilt(sos_lp120, full_f64[1])
    l0 = l_low - float(np.mean(l_low))
    r0 = r_low - float(np.mean(r_low))
    denom = math.sqrt(float(np.dot(l0, l0) * np.dot(r0, r0)))
    if denom > 1e-12:
        low_mono_corr = float(np.clip(float(np.dot(l0, r0)) / denom, -1.0, 1.0))
    else:
        low_mono_corr = 1.0

    # Select track body beats (between pick_in_secs and mix_out_secs, or middle 60% fallback)
    body_indices = [
        i
        for i in range(len(beat_times) - 1)
        if pick_in_secs <= beat_times[i] < mix_out_secs
    ]
    if len(body_indices) < 12 and len(beat_times) >= 6:
        lo_i = len(beat_times) // 5
        hi_i = max(lo_i + 4, (len(beat_times) * 4) // 5)
        body_indices = list(range(lo_i, min(hi_i, len(beat_times) - 1)))

    # 3) four_on_floor_score (<150 Hz kick consistency across all 4 quarter-note beats)
    sos_kick150 = butter(4, [30.0, 150.0], btype="bandpass", fs=sr, output="sos")
    kick150 = sosfilt(sos_kick150, drums_m.astype(np.float64))
    kick_sq = kick150 * kick150

    four_on_floor_score = 0.0
    if len(body_indices) >= 8:
        beat_on_rms: dict[int, float] = {}
        beat_off_rms: dict[int, float] = {}
        for i in body_indices:
            t0 = beat_times[i]
            dt = beat_times[i + 1] - t0
            if not (0.20 <= dt <= 1.25):
                continue
            on_s0 = max(0, int((t0 - 0.020) * sr))
            on_s1 = min(n_samples, int((t0 + min(0.11, 0.30 * dt)) * sr))
            off_s0 = max(0, int((t0 + 0.40 * dt) * sr))
            off_s1 = min(n_samples, int((t0 + 0.80 * dt) * sr))
            if on_s1 > on_s0 + 4 and off_s1 > off_s0 + 4:
                beat_on_rms[i] = math.sqrt(float(np.mean(kick_sq[on_s0:on_s1])) + 1e-15)
                beat_off_rms[i] = math.sqrt(float(np.mean(kick_sq[off_s0:off_s1])) + 1e-15)

        if len(beat_on_rms) >= 8:
            all_on = list(beat_on_rms.values())
            ref_rms = float(np.percentile(all_on, 80))
            if ref_rms > 1e-4:
                # Group into complete 4-beat bars aligned to Beat 1 (index % 4 == 0)
                first_bar_beat = body_indices[0] + ((4 - (body_indices[0] % 4)) % 4)
                bar_scores: list[float] = []
                total_bars_checked = 0
                for b0 in range(first_bar_beat, body_indices[-1] - 2, 4):
                    if all((b0 + k) in beat_on_rms for k in range(4)):
                        total_bars_checked += 1
                        ons = [beat_on_rms[b0 + k] for k in range(4)]
                        offs = [beat_off_rms[b0 + k] for k in range(4)]
                        mx_on = max(ons)
                        if mx_on < 0.15 * ref_rms:
                            continue
                        geom = (ons[0] * ons[1] * ons[2] * ons[3]) ** 0.25
                        evenness = float(np.clip(geom / (mx_on + 1e-12), 0.0, 1.0))
                        mean_on = float(np.mean(ons))
                        mean_off = float(np.mean(offs))
                        contrast = float(np.clip((mean_on / (mean_off + 1e-12) - 1.05) / 0.65, 0.0, 1.0))
                        bar_scores.append(evenness * contrast)

                if bar_scores and total_bars_checked > 0:
                    active_ratio = len(bar_scores) / float(total_bars_checked)
                    active_weight = min(1.0, active_ratio / 0.55)
                    four_on_floor_score = float(np.clip(float(np.mean(bar_scores)) * active_weight, 0.0, 1.0))

    # 4) sub_rumble_ratio (off-beat [0.35, 0.85] vs on-beat [0.0, 0.25] <120 Hz sub energy)
    sub_power = 0.5 * (sub_stereo[0] * sub_stereo[0] + sub_stereo[1] * sub_stereo[1])
    sum_on_sub = 0.0
    sum_off_sub = 0.0
    for i in body_indices:
        t0 = beat_times[i]
        dt = beat_times[i + 1] - t0
        if not (0.20 <= dt <= 1.25):
            continue
        on_s0 = max(0, int(t0 * sr))
        on_s1 = min(n_samples, int((t0 + 0.25 * dt) * sr))
        off_s0 = max(0, int((t0 + 0.35 * dt) * sr))
        off_s1 = min(n_samples, int((t0 + 0.85 * dt) * sr))
        if on_s1 > on_s0 + 4 and off_s1 > off_s0 + 4:
            sum_on_sub += float(np.mean(sub_power[on_s0:on_s1]))
            sum_off_sub += float(np.mean(sub_power[off_s0:off_s1]))
    if sum_on_sub > 1e-12:
        sub_rumble_ratio = float(np.clip(sum_off_sub / sum_on_sub, 0.0, 1.0))
    else:
        sub_rumble_ratio = 0.0

    # 5) harmonic_rigidity (CQT chroma entropy + diatonic salience + harmonic-to-percussive ratio)
    full_m = 0.5 * (full_2xn[0] + full_2xn[1])
    if len(full_m) >= 2048 and float(np.max(np.abs(full_m))) > 1e-6:
        max_len = sr * 30
        if len(full_m) > max_len:
            st = (len(full_m) - max_len) // 2
            seg_c = full_m[st : st + max_len]
        else:
            seg_c = full_m

        chroma_full = librosa.feature.chroma_cqt(y=seg_c, sr=sr, hop_length=2048)
        col_sums = np.sum(chroma_full, axis=0, keepdims=True)
        valid_cols = (col_sums[0] > 1e-6)
        if np.any(valid_cols):
            probs = chroma_full[:, valid_cols] / (col_sums[:, valid_cols] + 1e-12)
            ent = -np.sum(probs * np.log(np.maximum(probs, 1e-12)), axis=0) / math.log(12.0)
            mean_ent = float(np.mean(ent))
            tonal_conc = float(np.clip((1.0 - mean_ent) / 0.55, 0.0, 1.0))
        else:
            tonal_conc = 0.0

        # Harmonic-to-percussive ratio blending Demucs stem energy and STFT HPSS
        e_harm_stems = (
            float(np.mean(other_m * other_m))
            + float(np.mean(vocals_m * vocals_m))
            + 0.45 * float(np.mean(bass_m * bass_m))
        )
        e_perc_stems = float(np.mean(drums_m * drums_m))
        stem_hpr = e_harm_stems / (e_harm_stems + e_perc_stems + 1e-12)

        hpss_len = min(len(seg_c), sr * 15)
        h_start = (len(seg_c) - hpss_len) // 2
        stft_mag = np.abs(librosa.stft(seg_c[h_start : h_start + hpss_len], n_fft=2048, hop_length=512))
        h_mag, p_mag = librosa.decompose.hpss(stft_mag)
        e_h = float(np.sum(h_mag * h_mag))
        e_p = float(np.sum(p_mag * p_mag))
        hpss_ratio = e_h / (e_h + e_p + 1e-12)

        hpr = 0.50 * stem_hpr + 0.50 * hpss_ratio
        key_salience = float(np.clip(key_corr, 0.0, 1.0))
        harmonic_rigidity = float(np.clip(0.45 * tonal_conc + 0.20 * key_salience + 0.35 * hpr, 0.0, 1.0))
    else:
        harmonic_rigidity = 0.0

    return {
        "sub_to_mid_db": round(sub_to_mid_db, 2),
        "low_mono_corr": round(low_mono_corr, 4),
        "four_on_floor_score": round(four_on_floor_score, 3),
        "harmonic_rigidity": round(harmonic_rigidity, 3),
        "sub_rumble_ratio": round(sub_rumble_ratio, 3),
    }


def downsample_waveform(stem_mono: np.ndarray, buckets: int = WAVEFORM_BUCKETS) -> list[float]:
    if len(stem_mono) == 0:
        return [0.0] * buckets
    edges = np.linspace(0, len(stem_mono), buckets + 1, dtype=int)
    peaks = []
    for i in range(buckets):
        seg = stem_mono[edges[i] : edges[i + 1]]
        if len(seg) == 0:
            peaks.append(0.0)
        else:
            peaks.append(float(np.sqrt(np.mean(seg * seg))))
    mx = max(peaks) if peaks else 1.0
    if mx < 1e-6:
        return [0.0] * buckets
    return [round(p / mx, 3) for p in peaks]


def analyze_stems_structure(
    stems: dict[str, np.ndarray],
    full_2xn: np.ndarray,
    sr: int,
) -> dict:
    drums_m = np.mean(stems["drums"], axis=0)
    bass_m = np.mean(stems["bass"], axis=0)
    vocals_m = np.mean(stems["vocals"], axis=0)
    other_m = np.mean(stems["other"], axis=0)
    full_m = np.mean(full_2xn, axis=0)
    duration_secs = float(len(full_m) / sr)

    bpm, beat_times = track_beats_on_drums(drums_m, full_m, sr)
    first_beat_secs = beat_times[0] if beat_times else 0.0
    bar_times = beat_times[::4]

    # Unified ITU-R BS.1770 K-weighted loudness normalization + legacy RMS compatibility
    rms = float(np.sqrt(np.mean(full_m * full_m))) + 1e-7
    rms_db = float(20.0 * math.log10(rms))
    lufs_db, auto_gain = compute_k_weighted_loudness(full_2xn, sr)

    # Stem-based vocal density and native kick dominance
    voc_rms = float(np.sqrt(np.mean(vocals_m * vocals_m)))
    drm_rms = float(np.sqrt(np.mean(drums_m * drums_m)))
    bas_rms = float(np.sqrt(np.mean(bass_m * bass_m)))
    vocal_density = float(np.clip((voc_rms / (rms + 1e-6)) * 1.15, 0.0, 0.96))
    kick_dominance = float(np.clip(((drm_rms * 0.75 + bas_rms * 0.25) / (rms + 1e-6)) * 1.10, 0.10, 0.98))

    # Per-bar true stem RMS on the exact bar grid, plus <150 Hz low-end kick energy
    # so kick-less intros (dry hi-hats / 303 clicks bleeding into `drums`) never fool PickIn.
    nyq = 0.5 * sr
    sos_kick = butter(4, min(150.0 / nyq, 0.99), btype="low", output="sos")
    kick_low = sosfilt(sos_kick, drums_m.astype(np.float64))

    num_bars = max(1, len(bar_times) - 1)
    bar_drums, bar_kick_low, bar_bass, bar_vocals, bar_other = [], [], [], [], []
    for b in range(num_bars):
        s0 = int(max(0.0, bar_times[b]) * sr)
        bar_end = bar_times[b + 1] if b + 1 < len(bar_times) else duration_secs
        s1 = int(min(duration_secs, bar_end) * sr)
        if s1 <= s0 + 16:
            bar_drums.append(0.0)
            bar_kick_low.append(0.0)
            bar_bass.append(0.0)
            bar_vocals.append(0.0)
            bar_other.append(0.0)
            continue
        bar_drums.append(float(np.sqrt(np.mean(drums_m[s0:s1] ** 2))))
        bar_kick_low.append(float(np.sqrt(np.mean(kick_low[s0:s1] ** 2))))
        bar_bass.append(float(np.sqrt(np.mean(bass_m[s0:s1] ** 2))))
        bar_vocals.append(float(np.sqrt(np.mean(vocals_m[s0:s1] ** 2))))
        bar_other.append(float(np.sqrt(np.mean(other_m[s0:s1] ** 2))))

    def norm_list(vals: list[float]) -> list[float]:
        mx = max(vals) if vals else 1.0
        if mx < 1e-6:
            return [0.0 for _ in vals]
        return [round(float(v / mx), 3) for v in vals]

    bd = norm_list(bar_drums)
    bk = norm_list(bar_kick_low)
    bb = norm_list(bar_bass)
    bv = norm_list(bar_vocals)
    bo = norm_list(bar_other)

    # Bar-level Foote checkerboard novelty curve over L2-normalized 4-stem features
    foote_novelty = compute_foote_novelty(bd, bb, bv, bo)

    # Active vocal-hook / chorus blocks: 4-bar phrases where isolated vocals sit prominently over backing.
    # Percentile-aware thresholds handle both lower-headroom classic recordings and modern club masters.
    has_real_vocals = (voc_rms >= 0.04 * rms) and (max(bar_vocals, default=0.0) >= 0.012)
    bar_is_chorus = [False] * num_bars
    if has_real_vocals:
        active_vocs = [v for v in bv if v > 0.12]
        voc_thresh = max(0.36, float(np.percentile(active_vocs, 52)) if active_vocs else 0.45)
        for p in range(0, num_bars, 4):
            p_end = min(num_bars, p + 4)
            avg_v = float(np.mean(bv[p:p_end]))
            avg_d = float(np.mean(bd[p:p_end]))
            avg_o = float(np.mean(bo[p:p_end]))
            backing = avg_d * 0.55 + avg_o * 0.45
            if avg_v >= voc_thresh and backing >= 0.34:
                for i in range(p, p_end):
                    bar_is_chorus[i] = True
        # Bridge brief 4-bar breath inside a sustained vocal chorus
        for b in range(4, max(4, num_bars - 4)):
            if not bar_is_chorus[b] and bar_is_chorus[b - 4] and bar_is_chorus[b + 4]:
                bar_is_chorus[b] = True

    # Find DROP bar strictly within the first 45% of the track using <150 Hz kick + drum + bass energy,
    # energy surge, Foote checkerboard novelty, and 4/8-bar phrase alignment.
    search_start = 2 if num_bars > 12 else 0
    search_limit = min(num_bars, max(search_start + 2, min(num_bars - 4, int(num_bars * 0.45))))
    best_drop_bar = search_start
    best_drop_score = -1.0
    fallback_drop_bar = search_start
    fallback_drop_db = -1.0
    for b in range(search_start, search_limit):
        after_end = min(num_bars, b + 4)
        after_d = float(np.mean(bd[b:after_end]))
        after_k = float(np.mean(bk[b:after_end]))
        after_b = float(np.mean(bb[b:after_end]))
        after_db = after_d * 0.30 + after_k * 0.40 + after_b * 0.30
        if after_db > fallback_drop_db:
            fallback_drop_db = after_db
            fallback_drop_bar = b
        if after_k < 0.30 and after_d < 0.42:
            continue
        before_start = max(0, b - 4)
        before_db = (
            float(
                np.mean(
                    [
                        bd[i] * 0.30 + bk[i] * 0.40 + bb[i] * 0.30
                        for i in range(before_start, b)
                    ]
                )
            )
            if b > before_start
            else 0.0
        )
        surge = max(0.0, after_db - before_db)
        nov = float(foote_novelty[b]) if b < len(foote_novelty) else 0.0
        if b % 8 == 0:
            phrase_bonus = 1.24
        elif b % 4 == 0:
            phrase_bonus = 1.12
        else:
            phrase_bonus = 1.0
        chorus_bonus = 1.08 if bar_is_chorus[b] else 1.0
        score = (after_db * 0.45 + surge * 0.90 + nov * 0.55) * phrase_bonus * chorus_bonus
        if score > best_drop_score:
            best_drop_score = score
            best_drop_bar = b
    if best_drop_score < 0.0:
        best_drop_bar = fallback_drop_bar

    # Find cleanest 2-bar instrumental groove/riff loop using isolated vocals stem
    best_loop_bar = best_drop_bar
    best_loop_score = -1.0
    for b in range(max(1, num_bars - 2)):
        d2 = 0.5 * (bd[b] + bd[b + 1])
        o2 = 0.5 * (bo[b] + bo[b + 1])
        v2 = 0.5 * (bv[b] + bv[b + 1]) if has_real_vocals else 0.0
        if d2 < 0.35 and o2 < 0.35:
            continue
        vocal_cleanliness = max(0.0, 1.0 - v2 * 1.4)
        score = d2 * 0.45 + o2 * 0.35 + vocal_cleanliness * 1.10
        if b % 2 == 0:
            score *= 1.06
        if score > best_loop_score:
            best_loop_score = score
            best_loop_bar = b

    # PickIn: anchor to the earliest sustained opening club groove with real <150 Hz kick punch
    # (4 consecutive bars >= 0.35), snapped to a 4-bar phrase boundary where the kick is already
    # active. Never jumps forward into mid-track breakdowns or enters on kick-less hi-hat intros.
    kick_run = 4 if num_bars >= 8 else max(1, min(2, num_bars))
    kick_search_end = max(1, min(num_bars - kick_run + 1, int(num_bars * 0.40)))
    first_groove = next(
        (
            b
            for b in range(kick_search_end)
            if all(bk[b + k] >= 0.35 for k in range(kick_run))
        ),
        None,
    )
    if first_groove is None:
        first_groove = next(
            (
                b
                for b in range(max(1, min(num_bars - 1, int(num_bars * 0.35))))
                if bk[b] >= 0.28 and bd[b] >= 0.30 and bd[min(num_bars - 1, b + 1)] >= 0.30
            ),
            None,
        )
    if first_groove is None:
        first_groove = next(
            (b for b in range(min(num_bars, best_drop_bar + 1)) if bd[b] >= 0.28 or bo[b] >= 0.30),
            0,
        )

    floor4 = (first_groove // 4) * 4
    ceil4 = min(max(0, num_bars - 4), ((first_groove + 3) // 4) * 4)
    if floor4 < num_bars and (bk[floor4] >= 0.35 or first_groove == floor4):
        pick_bar = floor4
    else:
        pick_bar = ceil4

    max_pick_bar = (max(0, min(num_bars - 4, int(num_bars * 0.35))) // 4) * 4
    pick_bar = min(pick_bar, max_pick_bar)
    # Keep MixIn within the first ~48s when an earlier 4-bar groove with solid kick already exists
    while pick_bar >= 4 and pick_bar < len(bar_times) and bar_times[pick_bar] > 48.0:
        prev4 = pick_bar - 4
        if bk[prev4] >= 0.30 or bd[prev4] >= 0.35:
            pick_bar = prev4
        else:
            break
    pick_bar = (pick_bar // 4) * 4

    # MixOut: clean phrase-aligned (bar % 4 == 0) post-peak exit bar.
    # Holds longer on low-vocal club tracks (32-48 bars) and shorter on vocal-heavy tracks (20-28 bars),
    # snapping to nearby Foote structural phrase boundaries and always skipping past active choruses.
    if vocal_density >= 0.48:
        hold_bars = 20
    elif vocal_density >= 0.36:
        hold_bars = 24
    elif vocal_density >= 0.26:
        hold_bars = 28
    elif vocal_density >= 0.16:
        hold_bars = 36
    else:
        hold_bars = 44

    tail_margin = 8 if num_bars >= 32 else (4 if num_bars >= 16 else 1)
    max_exit = min(num_bars - 1, max(pick_bar + 4, num_bars - tail_margin))
    target_exit = min(max_exit, max(pick_bar + 12, best_drop_bar + hold_bars))
    mix_out_bar = (target_exit // 4) * 4

    # Prefer a strong Foote phrase boundary within [-4, +8] bars if cleanly outside any chorus
    best_exit_bar = mix_out_bar
    best_exit_nov = -1.0
    for cand in range(max(pick_bar + 8, mix_out_bar - 4), min(max_exit, mix_out_bar + 8) + 1):
        if cand % 4 != 0 or bar_is_chorus[cand]:
            continue
        nov_val = float(foote_novelty[cand]) if cand < len(foote_novelty) else 0.0
        bonus = 1.15 if (cand % 8 == 0) else 1.0
        if nov_val * bonus > best_exit_nov and nov_val >= 0.35:
            best_exit_nov = nov_val * bonus
            best_exit_bar = cand
    mix_out_bar = best_exit_bar

    # Advance in 4-bar phrase steps past any active chorus so MixOut never cuts mid-chorus
    cap = min(num_bars - 1, mix_out_bar + 24)
    while mix_out_bar + 4 <= cap and bar_is_chorus[mix_out_bar]:
        mix_out_bar += 4
    mix_out_bar = min(num_bars - 1, max(0, mix_out_bar))

    # Build readable arrangement sections for the timeline viewer
    sections = []
    cur_label = None
    cur_start = 0
    for b in range(num_bars):
        if b < pick_bar:
            lbl = "INTRO"
        elif b == best_drop_bar or (best_drop_bar <= b < best_drop_bar + 4):
            lbl = "DROP"
        elif bar_is_chorus[b]:
            lbl = "CHORUS"
        elif (not has_real_vocals or bv[b] < 0.22) and (bd[b] > 0.35 or bo[b] > 0.35):
            lbl = "INST TUNE"
        elif has_real_vocals and bv[b] >= 0.38:
            lbl = "VERSE"
        else:
            lbl = "GROOVE"
        if lbl != cur_label:
            if cur_label is not None:
                sections.append(
                    {
                        "label": cur_label,
                        "start_bar": cur_start,
                        "end_bar": b,
                        "start_secs": round(bar_times[cur_start], 3),
                        "end_secs": round(bar_times[min(b, len(bar_times) - 1)], 3),
                    }
                )
            cur_label = lbl
            cur_start = b
    if cur_label is not None:
        sections.append(
            {
                "label": cur_label,
                "start_bar": cur_start,
                "end_bar": num_bars,
                "start_secs": round(bar_times[cur_start], 3),
                "end_secs": round(duration_secs, 3),
            }
        )

    key_camelot, chroma, key_corr = _estimate_camelot_chroma_detailed(
        bass_m + other_m + vocals_m * 0.5, sr
    )

    pick_in_secs = round(bar_times[pick_bar], 3)
    drop_secs = round(bar_times[best_drop_bar], 3)
    clean_loop_secs = round(bar_times[best_loop_bar], 3)
    mix_out_secs = round(bar_times[mix_out_bar], 3)

    telemetry = compute_club_telemetry(
        full_2xn=full_2xn,
        drums_m=drums_m,
        bass_m=bass_m,
        vocals_m=vocals_m,
        other_m=other_m,
        beat_times=beat_times,
        pick_in_secs=pick_in_secs,
        mix_out_secs=mix_out_secs,
        key_corr=key_corr,
        sr=sr,
    )

    loud_norm = float(np.clip((lufs_db + 24.0) / 18.0, 0.0, 1.0))
    tempo_norm = float(np.clip((bpm - 80.0) / 90.0, 0.0, 1.0))
    energy = float(np.clip(loud_norm * 0.50 + tempo_norm * 0.30 + kick_dominance * 0.20, 0.15, 0.98))

    return {
        "version": ANALYSIS_VERSION,
        "duration_secs": round(duration_secs, 3),
        "bpm": bpm,
        "first_beat_secs": round(first_beat_secs, 4),
        "beat_times": beat_times,
        "bar_times": [round(float(t), 4) for t in bar_times],
        "key_camelot": key_camelot,
        "chroma": chroma,
        "energy": round(energy, 3),
        "rms_db": round(rms_db, 2),
        "lufs_db": round(lufs_db, 2),
        "auto_gain": round(auto_gain, 3),
        "vocal_density": round(vocal_density, 3),
        "kick_dominance": round(kick_dominance, 3),
        "sub_to_mid_db": telemetry["sub_to_mid_db"],
        "low_mono_corr": telemetry["low_mono_corr"],
        "four_on_floor_score": telemetry["four_on_floor_score"],
        "harmonic_rigidity": telemetry["harmonic_rigidity"],
        "sub_rumble_ratio": telemetry["sub_rumble_ratio"],
        "pick_in_secs": pick_in_secs,
        "drop_secs": drop_secs,
        "clean_loop_secs": clean_loop_secs,
        "mix_out_secs": mix_out_secs,
        "bar_drums": bd,
        "bar_bass": bb,
        "bar_vocals": bv,
        "bar_other": bo,
        "bar_is_chorus": bar_is_chorus,
        "sections": sections,
        "stem_waveforms": {
            "drums": downsample_waveform(drums_m),
            "bass": downsample_waveform(bass_m),
            "vocals": downsample_waveform(vocals_m),
            "other": downsample_waveform(other_m),
        },
    }


def process_track(
    input_path: Path, out_root: Path, force: bool = False, reanalyze_only: bool = False
) -> Path:
    track_dir = out_root / file_cache_key(input_path)
    meta_path = track_dir / "analysis.json"
    stem_names = ("drums", "bass", "vocals", "other")
    have_wavs = all((track_dir / f"{s}.wav").exists() for s in stem_names)

    if not force and not reanalyze_only and meta_path.exists() and have_wavs:
        try:
            existing = json.loads(meta_path.read_text(encoding="utf-8"))
            if existing.get("version", 0) >= ANALYSIS_VERSION:
                return track_dir
        except Exception:
            pass

    track_dir.mkdir(parents=True, exist_ok=True)
    if have_wavs and (reanalyze_only or not force):
        stems = {}
        for name in stem_names:
            data, _ = sf.read(str(track_dir / f"{name}.wav"), dtype="float32", always_2d=True)
            stems[name] = np.ascontiguousarray(data.T, dtype=np.float32)
        min_n = min(s.shape[1] for s in stems.values())
        for name in stem_names:
            stems[name] = stems[name][:, :min_n]
        audio_2xn = np.clip(
            stems["drums"] + stems["bass"] + stems["vocals"] + stems["other"], -1.0, 1.0
        )
    else:
        audio_2xn = load_stereo_audio(input_path, TARGET_SR)
        stems = separate_stems_gpu(audio_2xn)
        for name in stem_names:
            stem_path = track_dir / f"{name}.wav"
            # soundfile expects (N, 2)
            sf.write(str(stem_path), stems[name].T, TARGET_SR, subtype="PCM_16")

    analysis = analyze_stems_structure(stems, audio_2xn, TARGET_SR)
    analysis["version"] = ANALYSIS_VERSION
    analysis["source_file"] = input_path.name
    meta_path.write_text(json.dumps(analysis, indent=2), encoding="utf-8")
    return track_dir


def main() -> None:
    parser = argparse.ArgumentParser(description="GPU Demucs 4-stem & beatgrid analyzer")
    parser.add_argument("input", type=Path, help="Input audio file (.mp3/.wav/.flac/.m4a)")
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=Path("audio") / "stems",
        help="Root directory for cached 4-stem WAVs and analysis.json",
    )
    parser.add_argument("--force", action="store_true", help="Re-run Demucs + analysis even if cached")
    parser.add_argument(
        "--reanalyze",
        action="store_true",
        help="Reuse existing stem WAVs if present and recompute transient-snapped beatgrid + structure",
    )
    args = parser.parse_args()

    if not args.input.exists():
        print(f"ERROR: input not found: {args.input}", file=sys.stderr)
        sys.exit(1)

    track_dir = process_track(args.input, args.out_dir, force=args.force, reanalyze_only=args.reanalyze)
    # Print the resolved stem directory path on stdout for Rust to consume cleanly
    print(str(track_dir.resolve()))


if __name__ == "__main__":
    main()
