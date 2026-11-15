//! Psychoacoustic Micro-Click Engine.
//!
//! Provides ultra-low-latency, tactile auditory feedback for typing events:
//! - [`FeedbackSound::Correction`]: ~4.2ms exponential decay pulse at 2.8kHz with subtle white noise onset.
//! - [`FeedbackSound::LanguageSwitch`]: ~3.5ms low-frequency resonant thud at 850Hz.
//! - [`FeedbackSound::SecretQuarantine`]: Muted ~2.0ms high-pitch tick at 4.2kHz.
//! - [`FeedbackSound::Offer`]: Soft ~2.0ms tick at 3.4kHz when an offer is held.
//!
//! Operates with zero dynamic heap allocation in the trigger call path (`play`),
//! embedding valid 16-bit 48kHz mono RIFF WAVE memory buffers.
//! Fails gracefully (no panic, no hang) when audio hardware is unavailable.

use std::sync::OnceLock;

/// Feedback sound varieties supported by the micro-click engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedbackSound {
    /// Tactile mechanical switch transient on auto-correction (~4.2ms at 2.8kHz).
    Correction,
    /// Low-frequency resonant thud on language switch (~3.5ms at 850Hz).
    LanguageSwitch,
    /// Subtle muted tick when typing in a password field or high-entropy token (~2.0ms at 4.2kHz).
    SecretQuarantine,
    /// Soft tick when an offer is held for the Accept key (~2.0ms at 3.4kHz,
    /// quieter than a correction).
    Offer,
}

impl FeedbackSound {
    /// Returns the static RIFF WAVE byte slice for this sound.
    #[inline]
    pub fn wav_bytes(self) -> &'static [u8] {
        get_sound_wav(self)
    }

    /// Approximate duration in milliseconds.
    #[inline]
    pub const fn duration_ms(self) -> f32 {
        match self {
            Self::Correction => 4.208,
            Self::LanguageSwitch => 3.500,
            Self::SecretQuarantine => 2.000,
            Self::Offer => 2.000,
        }
    }

    /// Number of 48kHz mono audio samples.
    #[inline]
    pub const fn sample_count(self) -> usize {
        match self {
            Self::Correction => 202,
            Self::LanguageSwitch => 168,
            Self::SecretQuarantine => 96,
            Self::Offer => 96,
        }
    }
}

/// Static sound bank caching synthesized 16-bit 48kHz RIFF WAVE payloads.
struct SoundBank {
    correction: Vec<u8>,
    language_switch: Vec<u8>,
    secret_quarantine: Vec<u8>,
    offer: Vec<u8>,
}

static SOUND_BANK: OnceLock<SoundBank> = OnceLock::new();

/// Returns the static RIFF WAVE byte buffer for the requested sound.
#[inline]
pub fn get_sound_wav(sound: FeedbackSound) -> &'static [u8] {
    let bank = SOUND_BANK.get_or_init(synthesize_sound_bank);
    match sound {
        FeedbackSound::Correction => &bank.correction,
        FeedbackSound::LanguageSwitch => &bank.language_switch,
        FeedbackSound::SecretQuarantine => &bank.secret_quarantine,
        FeedbackSound::Offer => &bank.offer,
    }
}

/// Pre-warms the static sound bank if not yet initialized.
#[inline]
pub fn ensure_sound_bank() {
    let _ = SOUND_BANK.get_or_init(synthesize_sound_bank);
}

/// Builds a 44-byte standard RIFF WAVE header for 48kHz mono 16-bit PCM.
fn make_wav_header(pcm_len: usize) -> [u8; 44] {
    let mut header = [0u8; 44];
    let file_size_minus_8 = (36 + pcm_len) as u32;
    let subchunk2_size = pcm_len as u32;
    let sample_rate = 48000u32;
    let num_channels = 1u16;
    let bits_per_sample = 16u16;
    let byte_rate = sample_rate * (num_channels as u32) * (bits_per_sample as u32 / 8);
    let block_align = num_channels * (bits_per_sample / 8);

    header[0..4].copy_from_slice(b"RIFF");
    header[4..8].copy_from_slice(&file_size_minus_8.to_le_bytes());
    header[8..12].copy_from_slice(b"WAVE");
    header[12..16].copy_from_slice(b"fmt ");
    header[16..20].copy_from_slice(&16u32.to_le_bytes());
    header[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    header[22..24].copy_from_slice(&num_channels.to_le_bytes());
    header[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    header[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    header[32..34].copy_from_slice(&block_align.to_le_bytes());
    header[34..36].copy_from_slice(&bits_per_sample.to_le_bytes());
    header[36..40].copy_from_slice(b"data");
    header[40..44].copy_from_slice(&subchunk2_size.to_le_bytes());

    header
}

/// Synthesizes the full sound bank into valid RIFF WAVE byte arrays.
fn synthesize_sound_bank() -> SoundBank {
    SoundBank {
        correction: synthesize_correction_wav(),
        language_switch: synthesize_language_switch_wav(),
        secret_quarantine: synthesize_secret_quarantine_wav(),
        offer: synthesize_offer_wav(),
    }
}

/// Synthesize ~4.2ms exponential decay pulse at 2.8kHz with subtle white noise onset.
fn synthesize_correction_wav() -> Vec<u8> {
    const SAMPLE_COUNT: usize = 202; // ~4.208 ms at 48kHz
    let mut pcm = Vec::with_capacity(SAMPLE_COUNT * 2);
    let mut lcg: u32 = 0x48a513c9;

    for n in 0..SAMPLE_COUNT {
        let t = n as f64 / 48000.0;
        // Deterministic pseudo-random white noise generator
        lcg = lcg.wrapping_mul(1664525).wrapping_add(1013904223);
        let raw_noise = (lcg as f64 / u32::MAX as f64) * 2.0 - 1.0;
        // Noise is concentrated in the first ~0.4ms
        let noise_env = (-t / 0.00035).exp();
        let noise = raw_noise * noise_env * 0.22;

        // Carrier at 2.8 kHz
        let carrier = (2.0 * std::f64::consts::PI * 2800.0 * t).sin();
        // Exponential decay envelope
        let decay_env = (-t / 0.0011).exp();

        let mut signal = (0.78 * carrier + noise) * decay_env;

        // Smooth windowing to zero over the last 8 samples to eliminate boundary click
        if n >= SAMPLE_COUNT - 8 {
            let fade = (SAMPLE_COUNT - 1 - n) as f64 / 8.0;
            signal *= fade;
        }

        let sample = (signal * 24000.0).clamp(-32767.0, 32767.0) as i16;
        pcm.extend_from_slice(&sample.to_le_bytes());
    }

    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(&make_wav_header(pcm.len()));
    wav.extend_from_slice(&pcm);
    wav
}

/// Synthesize ~3.5ms low-frequency resonant thud at 850Hz.
fn synthesize_language_switch_wav() -> Vec<u8> {
    const SAMPLE_COUNT: usize = 168; // 3.500 ms at 48kHz
    let mut pcm = Vec::with_capacity(SAMPLE_COUNT * 2);

    for n in 0..SAMPLE_COUNT {
        let t = n as f64 / 48000.0;
        // Resonant wood-like thud with fundamental 850Hz and 1700Hz harmonic
        let tone = 0.82 * (2.0 * std::f64::consts::PI * 850.0 * t).sin()
            + 0.18 * (2.0 * std::f64::consts::PI * 1700.0 * t).sin();

        // Attack ramp over first 8 samples (~0.17ms)
        let attack = if n < 8 { n as f64 / 8.0 } else { 1.0 };
        // Resonant exponential decay
        let decay = (-t / 0.0013).exp();

        let mut signal = tone * attack * decay;

        // Smooth tail windowing
        if n >= SAMPLE_COUNT - 8 {
            let fade = (SAMPLE_COUNT - 1 - n) as f64 / 8.0;
            signal *= fade;
        }

        let sample = (signal * 26000.0).clamp(-32767.0, 32767.0) as i16;
        pcm.extend_from_slice(&sample.to_le_bytes());
    }

    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(&make_wav_header(pcm.len()));
    wav.extend_from_slice(&pcm);
    wav
}

/// Synthesize muted ~2.0ms high-pitch tick at 4.2kHz.
fn synthesize_secret_quarantine_wav() -> Vec<u8> {
    const SAMPLE_COUNT: usize = 96; // 2.000 ms at 48kHz
    let mut pcm = Vec::with_capacity(SAMPLE_COUNT * 2);

    for n in 0..SAMPLE_COUNT {
        let t = n as f64 / 48000.0;
        // High-pitch tick at 4.2 kHz
        let tone = (2.0 * std::f64::consts::PI * 4200.0 * t).sin();
        // Sharp decay
        let decay = (-t / 0.00055).exp();

        let mut signal = tone * decay;

        // Smooth tail windowing
        if n >= SAMPLE_COUNT - 6 {
            let fade = (SAMPLE_COUNT - 1 - n) as f64 / 6.0;
            signal *= fade;
        }

        // Muted amplitude (~-10dB vs standard clicks)
        let sample = (signal * 8000.0).clamp(-32767.0, 32767.0) as i16;
        pcm.extend_from_slice(&sample.to_le_bytes());
    }

    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(&make_wav_header(pcm.len()));
    wav.extend_from_slice(&pcm);
    wav
}

/// Synthesize a soft ~2.0ms tick at 3.4kHz (about -7dB against a correction).
fn synthesize_offer_wav() -> Vec<u8> {
    const SAMPLE_COUNT: usize = 96; // 2.000 ms at 48kHz
    let mut pcm = Vec::with_capacity(SAMPLE_COUNT * 2);

    for n in 0..SAMPLE_COUNT {
        let t = n as f64 / 48000.0;
        let tone = (2.0 * std::f64::consts::PI * 3400.0 * t).sin();
        // Short attack so it does not click, then a quick decay.
        let attack = if n < 6 { n as f64 / 6.0 } else { 1.0 };
        let decay = (-t / 0.0007).exp();

        let mut signal = tone * attack * decay;

        if n >= SAMPLE_COUNT - 6 {
            let fade = (SAMPLE_COUNT - 1 - n) as f64 / 6.0;
            signal *= fade;
        }

        let sample = (signal * 10500.0).clamp(-32767.0, 32767.0) as i16;
        pcm.extend_from_slice(&sample.to_le_bytes());
    }

    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(&make_wav_header(pcm.len()));
    wav.extend_from_slice(&pcm);
    wav
}

// ---------------------------------------------------------------------------
// Platform-specific audio playback dispatcher
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod platform {
    use super::FeedbackSound;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(psz_sound: *const u8, hmod: *mut core::ffi::c_void, fdw_sound: u32) -> i32;
    }

    const SND_ASYNC: u32 = 0x00000001;
    const SND_NODEFAULT: u32 = 0x00000002;
    const SND_MEMORY: u32 = 0x00000004;
    const SND_PURGE: u32 = 0x00000040;

    static IS_INITIALIZED: AtomicBool = AtomicBool::new(false);

    pub fn init() {
        super::ensure_sound_bank();
        IS_INITIALIZED.store(true, Ordering::Release);
    }

    pub fn play(sound: FeedbackSound) {
        let wav = super::get_sound_wav(sound);
        // PlaySoundW with SND_MEMORY | SND_ASYNC | SND_NODEFAULT is non-blocking,
        // performs zero dynamic memory allocation, and fails gracefully without
        // panicking if the audio device is muted or unavailable.
        unsafe {
            let flags = SND_MEMORY | SND_ASYNC | SND_NODEFAULT;
            let _ = PlaySoundW(wav.as_ptr(), std::ptr::null_mut(), flags);
        }
    }

    pub fn shutdown() {
        unsafe {
            let _ = PlaySoundW(std::ptr::null(), std::ptr::null_mut(), SND_PURGE);
        }
        IS_INITIALIZED.store(false, Ordering::Release);
    }
}

#[cfg(not(windows))]
mod platform {
    use super::FeedbackSound;

    pub fn init() {
        // Pre-warm the sound bank even on non-Windows so data is verified
        super::ensure_sound_bank();
    }

    pub fn play(_sound: FeedbackSound) {
        // No-op fallback for non-Windows platforms
    }

    pub fn shutdown() {
        // No-op fallback
    }
}

/// Initializes the psychoacoustic audio engine and pre-warms the static sound bank.
pub fn init() {
    platform::init();
}

/// Triggers ultra-low latency, non-blocking playback of the specified feedback sound.
///
/// Guaranteed zero dynamic heap allocation in the hot path.
/// Fails gracefully if the audio endpoint is unavailable.
#[inline]
pub fn play(sound: FeedbackSound) {
    platform::play(sound);
}

/// Shuts down the audio engine and purges any currently playing asynchronous audio.
pub fn shutdown() {
    platform::shutdown();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unit_sound_wav_matches_sample_counts() {
        for sound in [
            FeedbackSound::Correction,
            FeedbackSound::LanguageSwitch,
            FeedbackSound::SecretQuarantine,
            FeedbackSound::Offer,
        ] {
            let wav = get_sound_wav(sound);
            assert_eq!(&wav[0..4], b"RIFF");
            let pcm_len = wav.len() - 44;
            assert_eq!(pcm_len, sound.sample_count() * 2);
            assert_eq!(wav, sound.wav_bytes());
        }
    }

    #[test]
    fn test_unit_sound_bank_idempotence() {
        ensure_sound_bank();
        let ptr1 = get_sound_wav(FeedbackSound::Correction).as_ptr();
        ensure_sound_bank();
        let ptr2 = get_sound_wav(FeedbackSound::Correction).as_ptr();
        assert_eq!(ptr1, ptr2, "Static pointer must be identical across accesses");
    }

    #[test]
    fn test_unit_playback_no_panic() {
        init();
        play(FeedbackSound::Correction);
        play(FeedbackSound::LanguageSwitch);
        play(FeedbackSound::SecretQuarantine);
        shutdown();
    }
}

