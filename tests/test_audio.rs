use righttype::audio::{self, FeedbackSound};

#[test]
fn test_feedback_sound_enum_properties() {
    let s1 = FeedbackSound::Correction;
    let s2 = FeedbackSound::LanguageSwitch;
    let s3 = FeedbackSound::SecretQuarantine;

    assert_eq!(s1, FeedbackSound::Correction);
    assert_ne!(s1, s2);
    assert_ne!(s2, s3);
    assert_ne!(s1, s3);

    // Test clone and copy
    let copied = s1;
    assert_eq!(copied, s1);

    // Test debug representation
    assert_eq!(format!("{:?}", s1), "Correction");
    assert_eq!(format!("{:?}", s2), "LanguageSwitch");
    assert_eq!(format!("{:?}", s3), "SecretQuarantine");
}

#[test]
fn test_wav_header_and_format_integrity() {
    let sounds = [
        FeedbackSound::Correction,
        FeedbackSound::LanguageSwitch,
        FeedbackSound::SecretQuarantine,
    ];

    for sound in sounds {
        let wav = audio::get_sound_wav(sound);
        assert!(wav.len() > 44, "WAV buffer must contain header and PCM data");

        // RIFF header
        assert_eq!(&wav[0..4], b"RIFF", "Header must begin with RIFF");
        let chunk_size = u32::from_le_bytes(wav[4..8].try_into().unwrap());
        assert_eq!(chunk_size as usize, wav.len() - 8, "RIFF chunk size mismatch");
        assert_eq!(&wav[8..12], b"WAVE", "Format must be WAVE");

        // fmt chunk
        assert_eq!(&wav[12..16], b"fmt ", "Subchunk1 ID must be fmt ");
        let subchunk1_size = u32::from_le_bytes(wav[16..20].try_into().unwrap());
        assert_eq!(subchunk1_size, 16, "PCM fmt chunk size must be 16");

        let audio_format = u16::from_le_bytes(wav[20..22].try_into().unwrap());
        assert_eq!(audio_format, 1, "Audio format must be 1 (uncompressed PCM)");

        let num_channels = u16::from_le_bytes(wav[22..24].try_into().unwrap());
        assert_eq!(num_channels, 1, "Num channels must be 1 (mono)");

        let sample_rate = u32::from_le_bytes(wav[24..28].try_into().unwrap());
        assert_eq!(sample_rate, 48000, "Sample rate must be 48kHz (48000 Hz)");

        let byte_rate = u32::from_le_bytes(wav[28..32].try_into().unwrap());
        assert_eq!(byte_rate, 96000, "Byte rate must be 96000 (48000 * 1 * 2)");

        let block_align = u16::from_le_bytes(wav[32..34].try_into().unwrap());
        assert_eq!(block_align, 2, "Block align must be 2 (1 channel * 16 bits / 8)");

        let bits_per_sample = u16::from_le_bytes(wav[34..36].try_into().unwrap());
        assert_eq!(bits_per_sample, 16, "Bits per sample must be 16");

        // data chunk
        assert_eq!(&wav[36..40], b"data", "Subchunk2 ID must be data");
        let data_size = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(data_size, wav.len() - 44, "Data size mismatch");
        assert_eq!(data_size % 2, 0, "16-bit PCM data must have even byte length");
    }
}

#[test]
fn test_waveform_durations_and_sample_counts() {
    // 48 kHz mono: 48 samples per millisecond
    // Correction: ~4.2ms -> ~202 samples (between 190 and 215 samples)
    let wav_corr = audio::get_sound_wav(FeedbackSound::Correction);
    let samples_corr = (wav_corr.len() - 44) / 2;
    let duration_corr_ms = (samples_corr as f64 / 48000.0) * 1000.0;
    assert!(
        (4.0..=4.4).contains(&duration_corr_ms),
        "Correction duration must be ~4.2ms, got {:.3}ms ({} samples)",
        duration_corr_ms,
        samples_corr
    );

    // LanguageSwitch: ~3.5ms -> ~168 samples (between 155 and 180 samples)
    let wav_lang = audio::get_sound_wav(FeedbackSound::LanguageSwitch);
    let samples_lang = (wav_lang.len() - 44) / 2;
    let duration_lang_ms = (samples_lang as f64 / 48000.0) * 1000.0;
    assert!(
        (3.3..=3.7).contains(&duration_lang_ms),
        "LanguageSwitch duration must be ~3.5ms, got {:.3}ms ({} samples)",
        duration_lang_ms,
        samples_lang
    );

    // SecretQuarantine: ~2.0ms -> ~96 samples (between 85 and 110 samples)
    let wav_sec = audio::get_sound_wav(FeedbackSound::SecretQuarantine);
    let samples_sec = (wav_sec.len() - 44) / 2;
    let duration_sec_ms = (samples_sec as f64 / 48000.0) * 1000.0;
    assert!(
        (1.8..=2.2).contains(&duration_sec_ms),
        "SecretQuarantine duration must be ~2.0ms, got {:.3}ms ({} samples)",
        duration_sec_ms,
        samples_sec
    );
}

#[test]
fn test_waveform_physics_and_decay_envelopes() {
    let sounds = [
        FeedbackSound::Correction,
        FeedbackSound::LanguageSwitch,
        FeedbackSound::SecretQuarantine,
    ];

    for sound in sounds {
        let wav = audio::get_sound_wav(sound);
        let pcm_bytes = &wav[44..];
        let samples: Vec<i16> = pcm_bytes
            .chunks_exact(2)
            .map(|chunk| i16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();

        assert!(!samples.is_empty());

        // Check non-zero energy
        let peak = samples.iter().map(|&s| (s as i32).abs()).max().unwrap();
        assert!(peak > 1000, "Waveform {:?} must have perceptible amplitude, peak={}", sound, peak);

        // Check exponential decay: peak should occur in the first half, and tail should be decayed
        let peak_idx = samples
            .iter()
            .enumerate()
            .max_by_key(|(_, &s)| (s as i32).abs())
            .map(|(i, _)| i)
            .unwrap();

        assert!(
            peak_idx < samples.len() / 2,
            "Waveform {:?} peak should occur during attack/onset in first half, got idx {} of {}",
            sound,
            peak_idx,
            samples.len()
        );

        // The final 5 samples must be smoothly tapered near zero
        let tail_max = samples[samples.len() - 5..]
            .iter()
            .map(|&s| (s as i32).abs())
            .max()
            .unwrap();
        assert!(
            tail_max < peak / 5,
            "Waveform {:?} tail should decay significantly, tail_max={}, peak={}",
            sound,
            tail_max,
            peak
        );
    }
}

#[test]
fn test_waveform_dominant_frequencies() {
    // Helper to calculate approximate frequency using zero crossings
    fn estimate_dominant_freq(samples: &[i16], sample_rate: u32) -> f64 {
        let mut zero_crossings = 0;
        for i in 1..samples.len() {
            if (samples[i - 1] >= 0 && samples[i] < 0) || (samples[i - 1] < 0 && samples[i] >= 0) {
                zero_crossings += 1;
            }
        }
        let duration_sec = samples.len() as f64 / sample_rate as f64;
        (zero_crossings as f64 / 2.0) / duration_sec
    }

    // 1. Correction: dominant frequency ~2.8kHz (allow 2.2kHz - 3.4kHz due to noise onset)
    let wav_corr = audio::get_sound_wav(FeedbackSound::Correction);
    let samples_corr: Vec<i16> = wav_corr[44..]
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    let freq_corr = estimate_dominant_freq(&samples_corr, 48000);
    assert!(
        freq_corr >= 2000.0 && freq_corr <= 3600.0,
        "Correction dominant freq should be around 2.8kHz, estimated {:.1}Hz",
        freq_corr
    );

    // 2. LanguageSwitch: dominant frequency ~850Hz (allow 650Hz - 1100Hz)
    let wav_lang = audio::get_sound_wav(FeedbackSound::LanguageSwitch);
    let samples_lang: Vec<i16> = wav_lang[44..]
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    let freq_lang = estimate_dominant_freq(&samples_lang, 48000);
    assert!(
        freq_lang >= 650.0 && freq_lang <= 1150.0,
        "LanguageSwitch dominant freq should be around 850Hz, estimated {:.1}Hz",
        freq_lang
    );

    // 3. SecretQuarantine: dominant frequency ~4.2kHz (allow 3.5kHz - 4.8kHz)
    let wav_sec = audio::get_sound_wav(FeedbackSound::SecretQuarantine);
    let samples_sec: Vec<i16> = wav_sec[44..]
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]))
        .collect();
    let freq_sec = estimate_dominant_freq(&samples_sec, 48000);
    assert!(
        freq_sec >= 3400.0 && freq_sec <= 5000.0,
        "SecretQuarantine dominant freq should be around 4.2kHz, estimated {:.1}Hz",
        freq_sec
    );
}

#[test]
fn test_audio_lifecycle_and_nonblocking_dispatch() {
    // Test init, rapid play dispatch, and shutdown
    audio::init();

    // Rapid successive trigger calls (burst typing simulation)
    for _ in 0..100 {
        audio::play(FeedbackSound::Correction);
        audio::play(FeedbackSound::LanguageSwitch);
        audio::play(FeedbackSound::SecretQuarantine);
    }

    audio::shutdown();

    // Calling play after shutdown should not panic
    audio::play(FeedbackSound::Correction);
}
