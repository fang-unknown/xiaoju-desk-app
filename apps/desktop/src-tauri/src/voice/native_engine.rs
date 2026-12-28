#[cfg(has_native_sherpa)]
mod imp {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use pinyin::ToPinyin;
    use std::collections::{HashSet, VecDeque};
    use std::ffi::{c_char, c_float, c_int, c_void, CStr, CString};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, Mutex, OnceLock};
    use std::time::Duration;

    use crate::state::{now_secs, AppState};
    use crate::voice::model_manager::{are_core_models_ready, models_root_dir};

    const SAMPLE_RATE: usize = 16000;
    const CHUNK_SAMPLES: usize = 1600; // 100ms @ 16kHz

    const INITIALS: &[&str] = &[
        "zh", "ch", "sh", "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x",
        "r", "z", "c", "s", "y", "w",
    ];

    extern "C" {
        fn xj_kws_create(
            tokens: *const c_char,
            encoder: *const c_char,
            decoder: *const c_char,
            joiner: *const c_char,
            keywords_file: *const c_char,
            num_threads: c_int,
            keywords_score: c_float,
            keywords_threshold: c_float,
        ) -> *mut c_void;
        fn xj_kws_feed(
            handle: *mut c_void,
            samples: *const c_float,
            n: c_int,
            out_buf: *mut c_char,
            out_cap: c_int,
        ) -> c_int;
        fn xj_kws_reset(handle: *mut c_void);
        fn xj_kws_destroy(handle: *mut c_void);

        fn xj_asr_create(
            tokens: *const c_char,
            model: *const c_char,
            num_threads: c_int,
        ) -> *mut c_void;
        fn xj_asr_decode(
            handle: *mut c_void,
            samples: *const c_float,
            n: c_int,
            out_buf: *mut c_char,
            out_cap: c_int,
        ) -> c_int;
        fn xj_asr_destroy(handle: *mut c_void);

        fn xj_vad_create(model: *const c_char, threshold: c_float, num_threads: c_int)
            -> *mut c_void;
        fn xj_vad_feed(handle: *mut c_void, samples: *const c_float, n: c_int) -> c_int;
        fn xj_vad_reset(handle: *mut c_void);
        fn xj_vad_destroy(handle: *mut c_void);
    }

    fn stop_flag_slot() -> &'static Mutex<Option<Arc<AtomicBool>>> {
        static SLOT: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();
        SLOT.get_or_init(|| Mutex::new(None))
    }

    static ENGINE_GEN: AtomicU64 = AtomicU64::new(0);
    static PROACTIVE_FOLLOWUP_REQ: AtomicBool = AtomicBool::new(false);

    pub fn request_followup_window() {
        PROACTIVE_FOLLOWUP_REQ.store(true, Ordering::SeqCst);
    }

    pub fn is_native_voice_running() -> bool {
        stop_flag_slot()
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
    }

    fn remote_tx_slot() -> &'static Mutex<Option<(u64, mpsc::SyncSender<Vec<f32>>)>> {
        static SLOT: OnceLock<Mutex<Option<(u64, mpsc::SyncSender<Vec<f32>>)>>> = OnceLock::new();
        SLOT.get_or_init(|| Mutex::new(None))
    }

    static LAST_REMOTE_PCM_MS: AtomicU64 = AtomicU64::new(0);

    fn now_epoch_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    fn is_remote_mic_active() -> bool {
        let last = LAST_REMOTE_PCM_MS.load(Ordering::Relaxed);
        last > 0 && now_epoch_ms().saturating_sub(last) < 2000
    }

    struct VirtualMicState {
        ring: VecDeque<f32>,
        max_samples: usize,
        last_sample: f32,
        in_rate: u32,
        out_rate: u32,
    }

    struct VirtualMicBridge {
        _stream: cpal::Stream,
        state: Arc<Mutex<VirtualMicState>>,
    }

    // SAFETY: cpal::Stream on macOS/Windows is kept alive inside a static OnceLock
    // for the lifetime of the app; we never mutate it from multiple threads.
    unsafe impl Send for VirtualMicBridge {}
    unsafe impl Sync for VirtualMicBridge {}

    #[cfg(target_os = "macos")]
    fn macos_ensure_blackhole_unmuted() {
        use std::ffi::{c_char, c_void, CStr};

        #[repr(C)]
        struct AudioObjectPropertyAddress {
            selector: u32,
            scope: u32,
            element: u32,
        }
        #[link(name = "CoreAudio", kind = "framework")]
        extern "C" {
            fn AudioObjectGetPropertyDataSize(
                in_object_id: u32,
                in_address: *const AudioObjectPropertyAddress,
                in_qualifier_data_size: u32,
                in_qualifier_data: *const c_void,
                out_data_size: *mut u32,
            ) -> i32;
            fn AudioObjectGetPropertyData(
                in_object_id: u32,
                in_address: *const AudioObjectPropertyAddress,
                in_qualifier_data_size: u32,
                in_qualifier_data: *const c_void,
                io_data_size: *mut u32,
                out_data: *mut c_void,
            ) -> i32;
            fn AudioObjectHasProperty(
                in_object_id: u32,
                in_address: *const AudioObjectPropertyAddress,
            ) -> u8;
            fn AudioObjectSetPropertyData(
                in_object_id: u32,
                in_address: *const AudioObjectPropertyAddress,
                in_qualifier_data_size: u32,
                in_qualifier_data: *const c_void,
                in_data_size: u32,
                in_data: *const c_void,
            ) -> i32;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        extern "C" {
            fn CFStringGetCString(
                the_string: *const c_void,
                buffer: *mut c_char,
                buffer_size: isize,
                encoding: u32,
            ) -> bool;
            fn CFRelease(cf: *const c_void);
        }

        const K_AUDIO_OBJECT_SYSTEM_OBJECT: u32 = 1;
        const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
        let glob = u32::from_be_bytes(*b"glob");
        let outp = u32::from_be_bytes(*b"outp");
        let inpt = u32::from_be_bytes(*b"inpt");

        let addr_devs = AudioObjectPropertyAddress {
            selector: u32::from_be_bytes(*b"dev#"),
            scope: glob,
            element: 0,
        };
        let mut size: u32 = 0;
        if unsafe {
            AudioObjectGetPropertyDataSize(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr_devs,
                0,
                std::ptr::null(),
                &mut size,
            )
        } != 0
            || size == 0
        {
            return;
        }
        let count = (size as usize) / std::mem::size_of::<u32>();
        let mut devs = vec![0u32; count];
        if unsafe {
            AudioObjectGetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr_devs,
                0,
                std::ptr::null(),
                &mut size,
                devs.as_mut_ptr() as *mut c_void,
            )
        } != 0
        {
            return;
        }
        let addr_name = AudioObjectPropertyAddress {
            selector: u32::from_be_bytes(*b"lnam"),
            scope: glob,
            element: 0,
        };
        for dev in devs {
            let mut cf_str: *const c_void = std::ptr::null();
            let mut nsz = std::mem::size_of::<*const c_void>() as u32;
            if unsafe {
                AudioObjectGetPropertyData(
                    dev,
                    &addr_name,
                    0,
                    std::ptr::null(),
                    &mut nsz,
                    &mut cf_str as *mut *const c_void as *mut c_void,
                )
            } != 0
                || cf_str.is_null()
            {
                continue;
            }
            let mut buf = [0i8; 256];
            let ok = unsafe {
                CFStringGetCString(
                    cf_str,
                    buf.as_mut_ptr() as *mut c_char,
                    buf.len() as isize,
                    K_CF_STRING_ENCODING_UTF8,
                )
            };
            unsafe { CFRelease(cf_str) };
            if !ok {
                continue;
            }
            let name = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) }
                .to_string_lossy()
                .to_lowercase();
            if name.contains("blackhole 2ch") {
                let zero: u32 = 0;
                for scope in [outp, inpt] {
                    for elem in [0u32, 1, 2] {
                        let addr_m = AudioObjectPropertyAddress {
                            selector: u32::from_be_bytes(*b"mute"),
                            scope,
                            element: elem,
                        };
                        if unsafe { AudioObjectHasProperty(dev, &addr_m) } != 0 {
                            let _ = unsafe {
                                AudioObjectSetPropertyData(
                                    dev,
                                    &addr_m,
                                    0,
                                    std::ptr::null(),
                                    std::mem::size_of::<u32>() as u32,
                                    &zero as *const u32 as *const c_void,
                                )
                            };
                        }
                    }
                }
                break;
            }
        }
    }

    static VIRTUAL_MIC_BROKEN: AtomicBool = AtomicBool::new(false);
    static VIRTUAL_MIC_LAST_RETRY_MS: AtomicU64 = AtomicU64::new(0);

    impl VirtualMicBridge {
        fn try_open() -> Option<Self> {
            let host = cpal::default_host();
            let devices = host.output_devices().ok()?;
            let device = devices.into_iter().find(|d| {
                let name = d.name().unwrap_or_default().to_lowercase();
                name.contains("blackhole 2ch") || name.contains("cable input")
            })?;
            let dev_name = device.name().unwrap_or_else(|_| "VirtualMic".into());
            #[cfg(target_os = "macos")]
            if dev_name.to_lowercase().contains("blackhole 2ch") {
                macos_ensure_blackhole_unmuted();
            }
            let supported = device.default_output_config().ok()?;
            let out_rate = supported.sample_rate().0;
            let channels = supported.channels() as usize;
            let sample_fmt = supported.sample_format();
            let config: cpal::StreamConfig = supported.into();

            let state = Arc::new(Mutex::new(VirtualMicState {
                ring: VecDeque::with_capacity((out_rate as usize) / 2),
                max_samples: (out_rate as usize) / 3, // cap ~330ms for low latency
                last_sample: 0.0,
                in_rate: SAMPLE_RATE as u32,
                out_rate,
            }));
            let st_cb = state.clone();
            let err_fn = |err| {
                VIRTUAL_MIC_BROKEN.store(true, Ordering::Relaxed);
                log_line(&format!("virtual mic output error: {}", err));
            };

            let fill_f32 = move |out: &mut [f32]| {
                if let Ok(mut g) = st_cb.lock() {
                    for frame in out.chunks_mut(channels.max(1)) {
                        let s = g.ring.pop_front().unwrap_or(0.0);
                        for ch in frame {
                            *ch = s;
                        }
                    }
                } else {
                    out.fill(0.0);
                }
            };

            let st_cb_i16 = state.clone();
            let fill_i16 = move |out: &mut [i16]| {
                if let Ok(mut g) = st_cb_i16.lock() {
                    for frame in out.chunks_mut(channels.max(1)) {
                        let s = (g.ring.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0) as i16;
                        for ch in frame {
                            *ch = s;
                        }
                    }
                } else {
                    out.fill(0);
                }
            };

            let st_cb_u16 = state.clone();
            let fill_u16 = move |out: &mut [u16]| {
                if let Ok(mut g) = st_cb_u16.lock() {
                    for frame in out.chunks_mut(channels.max(1)) {
                        let f = g.ring.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
                        let s = ((f + 1.0) * 32768.0).clamp(0.0, 65535.0) as u16;
                        for ch in frame {
                            *ch = s;
                        }
                    }
                } else {
                    out.fill(32768);
                }
            };

            let stream = match sample_fmt {
                cpal::SampleFormat::F32 => {
                    device.build_output_stream(&config, move |d: &mut [f32], _| fill_f32(d), err_fn, None)
                }
                cpal::SampleFormat::I16 => {
                    device.build_output_stream(&config, move |d: &mut [i16], _| fill_i16(d), err_fn, None)
                }
                cpal::SampleFormat::U16 => {
                    device.build_output_stream(&config, move |d: &mut [u16], _| fill_u16(d), err_fn, None)
                }
                _ => return None,
            }
            .ok()?;

            stream.play().ok()?;
            log_line(&format!(
                "Virtual mic bridge locked onto '{}' ({}Hz {}ch)",
                dev_name, out_rate, channels
            ));
            Some(Self {
                _stream: stream,
                state,
            })
        }

        fn push_16k_mono(&self, samples: &[f32]) {
            if samples.is_empty() {
                return;
            }
            if let Ok(mut g) = self.state.lock() {
                let ratio = (g.out_rate as f64) / (g.in_rate as f64);
                let out_len = ((samples.len() as f64) * ratio).round() as usize;
                let prev = g.last_sample;
                for i in 0..out_len {
                    let src_pos = (i as f64) / ratio;
                    let idx = src_pos.floor() as usize;
                    let frac = (src_pos - (idx as f64)) as f32;
                    let s0 = if idx == 0 {
                        prev
                    } else {
                        samples[(idx - 1).min(samples.len() - 1)]
                    };
                    let s1 = samples[idx.min(samples.len() - 1)];
                    g.ring.push_back(s0 + (s1 - s0) * frac);
                }
                g.last_sample = *samples.last().unwrap();
                while g.ring.len() > g.max_samples {
                    g.ring.pop_front();
                }
            }
        }
    }

    fn virtual_mic_slot() -> &'static Mutex<Option<VirtualMicBridge>> {
        static BRIDGE: OnceLock<Mutex<Option<VirtualMicBridge>>> = OnceLock::new();
        BRIDGE.get_or_init(|| Mutex::new(VirtualMicBridge::try_open()))
    }

    fn push_virtual_mic_16k_mono(samples: &[f32]) {
        if let Ok(mut guard) = virtual_mic_slot().lock() {
            let need_reopen = guard.is_none() || VIRTUAL_MIC_BROKEN.load(Ordering::Relaxed);
            if need_reopen {
                let now = now_epoch_ms();
                let last = VIRTUAL_MIC_LAST_RETRY_MS.load(Ordering::Relaxed);
                if now.saturating_sub(last) >= 2000 {
                    VIRTUAL_MIC_LAST_RETRY_MS.store(now, Ordering::Relaxed);
                    VIRTUAL_MIC_BROKEN.store(false, Ordering::Relaxed);
                    *guard = None;
                    *guard = VirtualMicBridge::try_open();
                }
            }
            if let Some(vm) = guard.as_ref() {
                vm.push_16k_mono(samples);
            }
        }
    }

    /// Feed 16kHz / 16-bit signed LE mono PCM from a paired mobile app directly into
    /// the native Sherpa-ONNX KWS + SenseVoice pipeline AND virtual mic (BlackHole/VB-CABLE).
    pub fn push_remote_pcm_le(bytes: &[u8]) -> bool {
        if bytes.len() < 2 {
            return false;
        }
        let mut samples = Vec::with_capacity(bytes.len() / 2);
        let mut has_signal = false;
        for pair in bytes.chunks_exact(2) {
            let s = i16::from_le_bytes([pair[0], pair[1]]);
            if s != 0 {
                has_signal = true;
            }
            samples.push(s as f32 / 32768.0);
        }
        if !has_signal {
            return false;
        }
        push_virtual_mic_16k_mono(&samples);
        let tx = match remote_tx_slot().lock() {
            Ok(guard) => guard.as_ref().map(|(_, tx)| tx.clone()),
            Err(_) => return false,
        };
        let Some(tx) = tx else {
            return false;
        };
        LAST_REMOTE_PCM_MS.store(now_epoch_ms(), Ordering::Relaxed);
        for slice in samples.chunks(CHUNK_SAMPLES) {
            if !slice.is_empty() {
                let _ = tx.try_send(slice.to_vec());
            }
        }
        true
    }

    fn log_line(msg: &str) {
        if let Some(home) = dirs::home_dir() {
            let p = home.join(".xiaoju-desk/runtime/voice_native.log");
            if let Some(par) = p.parent() {
                let _ = fs::create_dir_all(par);
            }
            if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&p) {
                use std::io::Write;
                let _ = writeln!(f, "[voice_native] {}", msg);
            }
        }
    }

    /// Pure-Rust cross-platform Mandarin -> tone-marked pinyin converter (works on macOS, Windows, Linux).
    fn mandarin_to_pinyin_tones(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for ch in text.chars() {
            if let Some(py) = ch.to_pinyin() {
                out.push(py.with_tone().to_lowercase());
            } else if ch.is_ascii_alphabetic() {
                out.push(ch.to_ascii_lowercase().to_string());
            }
        }
        out
    }

    fn load_tokens(path: &Path) -> HashSet<String> {
        let mut set = HashSet::new();
        if let Ok(txt) = fs::read_to_string(path) {
            for line in txt.lines() {
                if let Some(tok) = line.split_whitespace().next() {
                    set.insert(tok.to_string());
                }
            }
        }
        set
    }

    fn split_syllable(syl: &str, tokens: &HashSet<String>) -> Vec<String> {
        let cleaned: String = syl.chars().filter(|c| c.is_alphabetic()).collect();
        if cleaned.is_empty() {
            return Vec::new();
        }
        if tokens.contains(&cleaned) {
            return vec![cleaned];
        }
        for &ini in INITIALS {
            if let Some(fin) = cleaned.strip_prefix(ini) {
                if !fin.is_empty() && tokens.contains(ini) && tokens.contains(fin) {
                    return vec![ini.to_string(), fin.to_string()];
                }
            }
        }
        vec![cleaned]
    }

    fn build_keywords_lines(wake_word_raw: &str, tokens_path: &Path) -> Vec<String> {
        let tokens = load_tokens(tokens_path);
        let replaced = wake_word_raw
            .replace('，', ",")
            .replace('/', ",")
            .replace('|', ",")
            .replace('\n', ",");
        let mut words: Vec<String> = Vec::new();
        for item in replaced.split(',') {
            let w = item.trim();
            if !w.is_empty() && !words.iter().any(|x| x == w) {
                words.push(w.to_string());
            }
        }
        if words.is_empty() {
            words.push("小橘".into());
        }

        let mut lines = Vec::new();
        for word in &words {
            let pys = mandarin_to_pinyin_tones(word);
            let mut toks = Vec::new();
            for p in pys {
                toks.extend(split_syllable(&p, &tokens));
            }
            let valid: Vec<String> = toks.into_iter().filter(|t| tokens.contains(t)).collect();
            if !valid.is_empty() {
                lines.push(format!("{} @{}", valid.join(" "), word));
            }
        }
        if lines.is_empty() {
            lines.push("x iǎo j ú @小橘".into());
        }
        lines
    }

    fn find_model_file(dir: &Path, predicates: &[&dyn Fn(&str) -> bool]) -> Option<PathBuf> {
        if !dir.is_dir() {
            return None;
        }
        let mut dirs_to_scan = vec![dir.to_path_buf()];
        if let Ok(rd) = fs::read_dir(dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    dirs_to_scan.push(p);
                }
            }
        }
        for pred in predicates {
            for d in &dirs_to_scan {
                if let Ok(rd) = fs::read_dir(d) {
                    let mut matches: Vec<PathBuf> = rd
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| {
                            p.is_file()
                                && p.file_name()
                                    .and_then(|n| n.to_str())
                                    .map(|s| pred(s))
                                    .unwrap_or(false)
                        })
                        .collect();
                    matches.sort();
                    if let Some(first) = matches.into_iter().next() {
                        return Some(first);
                    }
                }
            }
        }
        None
    }

    fn chunk_rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum: f32 = samples.iter().map(|v| v * v).sum();
        (sum / samples.len() as f32).sqrt()
    }

    /// Cross-platform soft wake chime synthesized in memory via rodio (no OS sound files required).
    fn play_chime() {
        std::thread::spawn(|| {
            use rodio::Source;
            let Ok((_stream, handle)) = rodio::OutputStream::try_default() else {
                return;
            };
            let Ok(sink) = rodio::Sink::try_new(&handle) else {
                return;
            };
            let tone1 = rodio::source::SineWave::new(880.0)
                .take_duration(Duration::from_millis(90))
                .amplify(0.18);
            let tone2 = rodio::source::SineWave::new(1174.66)
                .take_duration(Duration::from_millis(120))
                .amplify(0.16);
            sink.append(tone1);
            sink.append(tone2);
            sink.sleep_until_end();
        });
    }

    fn clean_transcript(raw: &str, wake_words: &[String]) -> String {
        let mut t = raw.trim().to_string();
        for w in wake_words {
            if let Some(rest) = t.strip_prefix(w.as_str()) {
                t = rest
                    .trim_start_matches([' ', '，', ',', '。', '！', '!', '？', '?', '、', '…', '.'])
                    .to_string();
            }
        }
        let cleaned = t
            .trim_matches([
                ' ', '\t', '\r', '\n', '，', ',', '。', '！', '!', '？', '?', '、', '…', '.', '~',
                '～', '-', '—',
            ])
            .to_string();
        let has_content = cleaned
            .chars()
            .any(|ch| ch.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&ch));
        if !has_content {
            return String::new();
        }
        // Ignore single-word English filler/lyric noise (e.g. "The", "Oh", "Yeah") from music bleed
        let has_cjk = cleaned.chars().any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch));
        if !has_cjk && cleaned.split_whitespace().count() <= 1 && cleaned.len() <= 5 {
            let low = cleaned.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "the" | "a" | "an" | "i" | "it" | "is" | "in" | "of" | "to" | "on" | "at" | "and" | "or" | "so" | "oh" | "ah" | "um" | "uh" | "hmm" | "yeah" | "yes" | "no" | "hey" | "hi" | "bye" | "la"
            ) {
                return String::new();
            }
        }
        cleaned
    }

    fn set_phase(state: &AppState, status: &str, transcript: &str, last_reply: Option<&str>) {
        let mut vs = state.get_voice_state();
        vs.models_ready = true;
        vs.status = status.to_string();
        if !transcript.is_empty() || status == "listening_kws" {
            vs.last_transcript = transcript.to_string();
        }
        if let Some(rep) = last_reply {
            vs.last_reply = rep.to_string();
        }
        vs.ts = now_secs();
        state.set_voice_state(vs);
    }

    fn recv_chunk(rx: &mpsc::Receiver<Vec<f32>>, stop: &AtomicBool) -> Option<Vec<f32>> {
        loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(v) => return Some(v),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    fn flush_mic(rx: &mpsc::Receiver<Vec<f32>>, stop: &AtomicBool, dur_sec: f32) -> f32 {
        let mut vals = Vec::new();
        let mut elapsed = 0.0f32;
        while elapsed < dur_sec {
            let Some(s) = recv_chunk(rx, stop) else {
                break;
            };
            elapsed += (s.len() as f32) / (SAMPLE_RATE as f32);
            vals.push(chunk_rms(&s));
        }
        if vals.is_empty() {
            return 0.0;
        }
        vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        vals[vals.len() / 2]
    }

    /// Lightweight adaptive gain normalization for low-gain / distant mobile microphones.
    /// Keeps loud mics untouched (1.0x) while lifting quiet mics up to 6x without boosting loud room noise.
    fn apply_adaptive_gain(samples: &[f32], noise_floor: f32) -> Vec<f32> {
        let target_floor = 0.012f32;
        let gain = if noise_floor > 0.0002 {
            (target_floor / noise_floor).clamp(1.0, 6.0)
        } else {
            4.0
        };
        if (gain - 1.0).abs() < 0.05 {
            return samples.to_vec();
        }
        samples
            .iter()
            .map(|&s| (s * gain).clamp(-0.98, 0.98))
            .collect()
    }

    fn record_utterance(
        state: &AppState,
        rx: &mpsc::Receiver<Vec<f32>>,
        stop: &AtomicBool,
        vad_handle: *mut c_void,
        noise_floor: f32,
        max_wait_sec: f32,
        max_record_sec: f32,
        silence_end_sec: f32,
    ) -> Vec<f32> {
        let use_vad = !vad_handle.is_null();
        if use_vad {
            unsafe { xj_vad_reset(vad_handle) };
        }
        let threshold = (noise_floor * 2.2 + 0.0018).clamp(0.0038, 0.040);
        let mut pre_roll: Vec<Vec<f32>> = Vec::with_capacity(4);
        let mut captured: Vec<f32> = Vec::new();
        let mut started = false;
        let mut waited = 0.0f32;
        let mut recorded = 0.0f32;
        let mut silent_dur = 0.0f32;
        let mut peak_rms = 0.0f32;

        while !stop.load(Ordering::Relaxed) {
            if state.is_external_mic_busy() {
                state.set_mic_level(0.0);
                while rx.try_recv().is_ok() {}
                return Vec::new();
            }
            let Some(samples) = recv_chunk(rx, stop) else {
                return Vec::new();
            };
            if state.is_external_mic_busy() {
                state.set_mic_level(0.0);
                while rx.try_recv().is_ok() {}
                return Vec::new();
            }
            // Suppress capture while XiaoJu itself is speaking TTS (e.g. background task alert
            // firing during the follow-up window) so it never records its own voice as user input.
            if crate::voice::pipeline::is_tts_speaking() {
                state.set_mic_level(0.0);
                while rx.try_recv().is_ok() {}
                if !started {
                    pre_roll.clear();
                    if use_vad {
                        unsafe { xj_vad_reset(vad_handle) };
                    }
                }
                continue;
            }
            let chunk_dur = (samples.len() as f32) / (SAMPLE_RATE as f32);
            let norm_samples = apply_adaptive_gain(&samples, noise_floor);
            let rms = chunk_rms(&samples);
            if rms > peak_rms {
                peak_rms = rms;
            }
            state.set_mic_level((chunk_rms(&norm_samples) * 10.0).clamp(0.0, 1.0));
            let is_speech = if use_vad {
                unsafe {
                    xj_vad_feed(
                        vad_handle,
                        norm_samples.as_ptr(),
                        norm_samples.len() as c_int,
                    ) != 0
                }
            } else if !started {
                rms >= threshold
            } else {
                rms >= threshold * 0.72
            };
            if !started {
                pre_roll.push(norm_samples);
                let max_pre_samples = SAMPLE_RATE * 3 / 10;
                let mut pre_total: usize = pre_roll.iter().map(|v| v.len()).sum();
                while pre_roll.len() > 1 && pre_total > max_pre_samples {
                    pre_total -= pre_roll.remove(0).len();
                }
                if is_speech {
                    started = true;
                    for pr in pre_roll.drain(..) {
                        captured.extend_from_slice(&pr);
                    }
                    recorded = (captured.len() as f32) / (SAMPLE_RATE as f32);
                    silent_dur = 0.0;
                } else {
                    waited += chunk_dur;
                    if waited >= max_wait_sec {
                        log_line(&format!(
                            "Utterance wait timeout ({:.1}s, vad={}): peak_rms={:.5} threshold={:.5} nf={:.5}",
                            max_wait_sec,
                            if use_vad { "silero" } else { "rms" },
                            peak_rms,
                            threshold,
                            noise_floor
                        ));
                        return Vec::new();
                    }
                }
            } else {
                captured.extend_from_slice(&norm_samples);
                recorded += chunk_dur;
                if !is_speech {
                    silent_dur += chunk_dur;
                } else {
                    silent_dur = 0.0;
                }
                if silent_dur >= silence_end_sec || recorded >= max_record_sec {
                    break;
                }
            }
        }
        captured
    }

    struct LinearResampler {
        step: f64,
        pos: f64,
        prev_sample: f32,
        has_prev: bool,
        out_buf: Vec<f32>,
    }

    impl LinearResampler {
        fn new(in_rate: u32, out_rate: u32) -> Self {
            Self {
                step: (in_rate as f64) / (out_rate as f64),
                pos: 0.0,
                prev_sample: 0.0,
                has_prev: false,
                out_buf: Vec::with_capacity(CHUNK_SAMPLES * 2),
            }
        }

        fn push_mono(&mut self, mono: &[f32], tx: &mpsc::SyncSender<Vec<f32>>) {
            if mono.is_empty() {
                return;
            }
            if (self.step - 1.0).abs() < 1e-6 {
                self.out_buf.extend_from_slice(mono);
            } else {
                let mut combined = Vec::with_capacity(mono.len() + 1);
                if self.has_prev {
                    combined.push(self.prev_sample);
                } else {
                    combined.push(mono[0]);
                }
                combined.extend_from_slice(mono);
                let limit = (combined.len() - 1) as f64;
                while self.pos < limit {
                    let idx = self.pos.floor() as usize;
                    let frac = (self.pos - (idx as f64)) as f32;
                    let s0 = combined[idx];
                    let s1 = combined[(idx + 1).min(combined.len() - 1)];
                    self.out_buf.push(s0 + (s1 - s0) * frac);
                    self.pos += self.step;
                }
                self.pos -= (mono.len()) as f64;
                if self.pos < 0.0 {
                    self.pos = 0.0;
                }
                self.prev_sample = *mono.last().unwrap();
                self.has_prev = true;
            }

            while self.out_buf.len() >= CHUNK_SAMPLES {
                let chunk: Vec<f32> = self.out_buf.drain(..CHUNK_SAMPLES).collect();
                if !is_remote_mic_active() {
                    let _ = tx.try_send(chunk);
                }
            }
        }
    }

    fn build_cpal_stream(
        tx: mpsc::SyncSender<Vec<f32>>,
        broken_flag: Arc<AtomicBool>,
        last_cb_ms: Arc<AtomicU64>,
    ) -> Result<(cpal::Stream, String, u32, u16), String> {
        let host = cpal::default_host();
        let device = host
            .default_input_device()
            .ok_or_else(|| "未检测到默认麦克风输入设备".to_string())?;
        let dev_name = device.name().unwrap_or_else(|_| "Default Mic".into());
        let supported = device
            .default_input_config()
            .map_err(|e| format!("读取麦克风配置失败: {}", e))?;
        let in_rate = supported.sample_rate().0;
        let channels = supported.channels();
        let sample_fmt = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();

        let err_flag = broken_flag.clone();
        let err_fn = move |err| {
            log_line(&format!("cpal stream error: {}", err));
            err_flag.store(true, Ordering::Relaxed);
        };

        let mut resampler = LinearResampler::new(in_rate, SAMPLE_RATE as u32);
        let ch = channels as usize;
        let cb_ts = last_cb_ms.clone();
        last_cb_ms.store(now_epoch_ms(), Ordering::Relaxed);

        let stream = match sample_fmt {
            cpal::SampleFormat::F32 => device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    cb_ts.store(now_epoch_ms(), Ordering::Relaxed);
                    if is_remote_mic_active() {
                        return;
                    }
                    let mut mono = Vec::with_capacity(data.len() / ch.max(1));
                    for frame in data.chunks(ch.max(1)) {
                        let avg = frame.iter().copied().sum::<f32>() / (frame.len() as f32);
                        mono.push(avg);
                    }
                    resampler.push_mono(&mono, &tx);
                },
                err_fn,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    cb_ts.store(now_epoch_ms(), Ordering::Relaxed);
                    if is_remote_mic_active() {
                        return;
                    }
                    let mut mono = Vec::with_capacity(data.len() / ch.max(1));
                    for frame in data.chunks(ch.max(1)) {
                        let avg = frame.iter().map(|&v| v as f32 / 32768.0).sum::<f32>()
                            / (frame.len() as f32);
                        mono.push(avg);
                    }
                    resampler.push_mono(&mono, &tx);
                },
                err_fn,
                None,
            ),
            cpal::SampleFormat::U16 => device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    cb_ts.store(now_epoch_ms(), Ordering::Relaxed);
                    if is_remote_mic_active() {
                        return;
                    }
                    let mut mono = Vec::with_capacity(data.len() / ch.max(1));
                    for frame in data.chunks(ch.max(1)) {
                        let avg = frame
                            .iter()
                            .map(|&v| (v as f32 / 32768.0) - 1.0)
                            .sum::<f32>()
                            / (frame.len() as f32);
                        mono.push(avg);
                    }
                    resampler.push_mono(&mono, &tx);
                },
                err_fn,
                None,
            ),
            other => return Err(format!("不支持的麦克风采样格式: {:?}", other)),
        }
        .map_err(|e| format!("打开麦克风输入流失败: {}", e))?;

        stream
            .play()
            .map_err(|e| format!("启动麦克风采集失败: {}", e))?;
        Ok((stream, dev_name, in_rate, channels))
    }

    pub fn stop_native_voice() {
        ENGINE_GEN.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut guard) = stop_flag_slot().lock() {
            if let Some(flag) = guard.take() {
                flag.store(true, Ordering::Relaxed);
            }
        }
        if let Ok(mut guard) = remote_tx_slot().lock() {
            *guard = None;
        }
    }

    fn transcribe_online_wav(
        audio: &[f32],
        base_url: &str,
        api_key: &str,
        model: &str,
    ) -> Result<String, String> {
        let raw_base = base_url.trim().trim_end_matches('/');
        if raw_base.is_empty() {
            return Err("未配置在线语音识别接口地址".into());
        }
        let endpoint = if raw_base.ends_with("/audio/transcriptions") {
            raw_base.to_string()
        } else if raw_base.ends_with("/v1") {
            format!("{}/audio/transcriptions", raw_base)
        } else {
            format!("{}/v1/audio/transcriptions", raw_base)
        };
        let model_name = if model.trim().is_empty() {
            "whisper-1"
        } else {
            model.trim()
        };

        let mut wav = Vec::with_capacity(44 + audio.len() * 2);
        let data_len = (audio.len() * 2) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&(SAMPLE_RATE as u32).to_le_bytes());
        wav.extend_from_slice(&((SAMPLE_RATE * 2) as u32).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for &s in audio {
            let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            wav.extend_from_slice(&v.to_le_bytes());
        }

        let part = reqwest::blocking::multipart::Part::bytes(wav)
            .file_name("audio.wav")
            .mime_str("audio/wav")
            .map_err(|e| format!("构造音频表单失败: {}", e))?;
        let form = reqwest::blocking::multipart::Form::new()
            .part("file", part)
            .text("model", model_name.to_string());

        let mut rb = crate::http_client::blocking_client()
            .post(&endpoint)
            .timeout(Duration::from_secs(15))
            .multipart(form);
        if !api_key.trim().is_empty() {
            rb = rb.bearer_auth(api_key.trim());
        }

        let resp = rb
            .send()
            .map_err(|e| format!("调用在线识别接口失败: {}", e))?;
        let status = resp.status();
        let body = resp.text().unwrap_or_default();
        if !status.is_success() {
            return Err(if body.trim().is_empty() {
                format!("在线识别接口返回 HTTP {}", status)
            } else {
                body.trim().to_string()
            });
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(txt) = v.get("text").and_then(|x| x.as_str()) {
                return Ok(txt.to_string());
            }
        }
        Ok(body.trim().to_string())
    }

    pub fn restart_native_voice(state: AppState) {
        stop_native_voice();

        if !are_core_models_ready() {
            let mut vs = state.get_voice_state();
            vs.models_ready = false;
            vs.status = "idle".into();
            vs.ts = now_secs();
            state.set_voice_state(vs);
            return;
        }

        let my_gen = ENGINE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        let stop = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = stop_flag_slot().lock() {
            *guard = Some(stop.clone());
        }

        let full_cfg = crate::config::load_config();
        let cfg = full_cfg.voice;
        let online_asr: Option<(String, String, String)> = if cfg.asr_mode.trim() == "online" {
            let (base, key) = if cfg.asr_reuse_llm {
                (full_cfg.llm.base_url.clone(), full_cfg.llm.api_key.clone())
            } else {
                (cfg.asr_base_url.clone(), cfg.asr_api_key.clone())
            };
            Some((base, key, cfg.asr_model.clone()))
        } else {
            None
        };
        let wake_word_raw = if cfg.wake_word.trim().is_empty() {
            "小橘".to_string()
        } else {
            cfg.wake_word.trim().to_string()
        };
        let followup_sec = cfg.followup_window_sec.clamp(3, 15) as f32;
        let models_dir = models_root_dir();

        std::thread::spawn(move || {
            let kws_dir = models_dir.join("kws-wenetspeech-3.3m");
            let asr_dir = models_dir.join("asr-sense-voice-int8");

            let kws_tokens = find_model_file(&kws_dir, &[&|n| n == "tokens.txt"]);
            let kws_encoder = find_model_file(
                &kws_dir,
                &[
                    &|n| n.starts_with("encoder") && n.ends_with(".int8.onnx"),
                    &|n| n.starts_with("encoder") && n.ends_with(".onnx"),
                ],
            );
            let kws_decoder = find_model_file(
                &kws_dir,
                &[
                    &|n| n.starts_with("decoder") && n.ends_with(".int8.onnx"),
                    &|n| n.starts_with("decoder") && n.ends_with(".onnx"),
                ],
            );
            let kws_joiner = find_model_file(
                &kws_dir,
                &[
                    &|n| n.starts_with("joiner") && n.ends_with(".int8.onnx"),
                    &|n| n.starts_with("joiner") && n.ends_with(".onnx"),
                ],
            );

            let (Some(kws_tokens), Some(kws_encoder), Some(kws_decoder), Some(kws_joiner)) =
                (kws_tokens, kws_encoder, kws_decoder, kws_joiner)
            else {
                log_line("KWS model files incomplete");
                set_phase(&state, "error", "", Some("唤醒词模型未就绪"));
                return;
            };

            let asr_files = if online_asr.is_none() {
                let asr_tokens = find_model_file(&asr_dir, &[&|n| n == "tokens.txt"]);
                let asr_model = find_model_file(
                    &asr_dir,
                    &[&|n| n == "model.int8.onnx", &|n| n == "model.onnx"],
                );
                match (asr_tokens, asr_model) {
                    (Some(t), Some(m)) => Some((t, m)),
                    _ => {
                        log_line("Offline ASR model files incomplete");
                        set_phase(&state, "error", "", Some("请先下载离线语音包或切换在线识别"));
                        return;
                    }
                }
            } else {
                None
            };

            let kw_lines = build_keywords_lines(&wake_word_raw, &kws_tokens);
            let runtime_dir = dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".xiaoju-desk/runtime");
            let _ = fs::create_dir_all(&runtime_dir);
            let kw_file = runtime_dir.join("keywords.txt");
            let _ = fs::write(&kw_file, kw_lines.join("\n") + "\n");

            let c_kws_tokens = CString::new(kws_tokens.to_string_lossy().as_ref()).unwrap();
            let c_kws_enc = CString::new(kws_encoder.to_string_lossy().as_ref()).unwrap();
            let c_kws_dec = CString::new(kws_decoder.to_string_lossy().as_ref()).unwrap();
            let c_kws_join = CString::new(kws_joiner.to_string_lossy().as_ref()).unwrap();
            let c_kw_file = CString::new(kw_file.to_string_lossy().as_ref()).unwrap();

            let kws_handle = unsafe {
                xj_kws_create(
                    c_kws_tokens.as_ptr(),
                    c_kws_enc.as_ptr(),
                    c_kws_dec.as_ptr(),
                    c_kws_join.as_ptr(),
                    c_kw_file.as_ptr(),
                    1,
                    1.4,
                    0.30,
                )
            };
            if kws_handle.is_null() {
                log_line("xj_kws_create returned null");
                set_phase(&state, "error", "", Some("初始化本地唤醒词引擎失败"));
                return;
            }

            struct SendAsrHandle(*mut c_void);
            unsafe impl Send for SendAsrHandle {}

            // Lazy-load offline SenseVoice ASR on wake-word trigger (preloaded in background
            // while the user speaks so wake latency stays ~0ms, and unloaded after 5m idle).
            let asr_c_paths: Option<(CString, CString)> = if let Some((asr_tokens, asr_model)) = asr_files {
                let c_asr_tokens = CString::new(asr_tokens.to_string_lossy().as_ref()).unwrap();
                let c_asr_model = CString::new(asr_model.to_string_lossy().as_ref()).unwrap();
                Some((c_asr_tokens, c_asr_model))
            } else {
                crate::voice::model_manager::ensure_vad_model_background(state.clone());
                None
            };
            let mut asr_handle: *mut c_void = std::ptr::null_mut();
            let mut asr_last_used: Option<std::time::Instant> = None;
            let mut asr_preload: Option<std::thread::JoinHandle<Option<SendAsrHandle>>> = None;
            const ASR_IDLE_UNLOAD_SECS: u64 = 300;

            let vad_dir = models_dir.join("vad-silero");
            let vad_handle = if let Some(vad_model) =
                find_model_file(&vad_dir, &[&|n| n == "silero_vad.onnx", &|n| n.ends_with(".onnx")])
            {
                let c_vad = CString::new(vad_model.to_string_lossy().as_ref()).unwrap();
                let h = unsafe { xj_vad_create(c_vad.as_ptr(), 0.35, 1) };
                if h.is_null() {
                    log_line("xj_vad_create returned null; falling back to RMS gate");
                }
                h
            } else {
                crate::voice::model_manager::ensure_vad_model_background(state.clone());
                std::ptr::null_mut()
            };

            let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(64);
            if let Ok(mut guard) = remote_tx_slot().lock() {
                if ENGINE_GEN.load(Ordering::SeqCst) == my_gen {
                    *guard = Some((my_gen, tx.clone()));
                }
            }
            let local_stream_broken = Arc::new(AtomicBool::new(false));
            let local_last_cb_ms = Arc::new(AtomicU64::new(0));
            let (mut _stream, mut cur_dev_name, dev_desc) = match build_cpal_stream(
                tx.clone(),
                local_stream_broken.clone(),
                local_last_cb_ms.clone(),
            ) {
                Ok((stream, dev_name, in_rate, channels)) => (
                    Some(stream),
                    Some(dev_name.clone()),
                    format!("local='{}' ({}Hz {}ch) + remote Android mic", dev_name, in_rate, channels),
                ),
                Err(e) => {
                    log_line(&format!(
                        "No local mic ({}); running in remote Android App mic mode",
                        e
                    ));
                    (None, None, "remote Android App mic (/api/audio/chunk)".to_string())
                }
            };
            let mut last_dev_check_ms = now_epoch_ms();

            let wake_words: Vec<String> = wake_word_raw
                .replace('，', ",")
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();

            log_line(&format!(
                "Pure-Rust native voice engine ready! source=[{}] vad={} kw={:?}",
                dev_desc,
                if vad_handle.is_null() { "rms" } else { "silero" },
                kw_lines
            ));
            set_phase(&state, "listening_kws", "", None);

            let mut noise_floor: f32 = 0.008;
            let mut diag_chunks = 0u32;
            let mut diag_peak = 0.0f32;
            let mut was_ext_busy = false;
            let mut was_ext_paused = false;
            let mut ext_cooldown_until: f64 = 0.0;
            let mut kw_buf = vec![0u8; 256];
            let mut asr_buf = vec![0u8; 4096];

            while !stop.load(Ordering::Relaxed) {
                if !asr_handle.is_null()
                    && asr_last_used
                        .map(|t0| t0.elapsed().as_secs() >= ASR_IDLE_UNLOAD_SECS)
                        .unwrap_or(false)
                {
                    unsafe { xj_asr_destroy(asr_handle) };
                    asr_handle = std::ptr::null_mut();
                    asr_last_used = None;
                    log_line("Unloaded idle offline ASR model (5m idle) to save RAM");
                }
                // Periodically recover local cpal mic stream if it errored, stalled, or system default input switched
                let now_ms = now_epoch_ms();
                if now_ms.saturating_sub(last_dev_check_ms) >= 3000 {
                    last_dev_check_ms = now_ms;
                    let broken = local_stream_broken.swap(false, Ordering::Relaxed);
                    let last_cb = local_last_cb_ms.load(Ordering::Relaxed);
                    let stalled = _stream.is_some()
                        && !is_remote_mic_active()
                        && last_cb > 0
                        && now_ms.saturating_sub(last_cb) >= 4000;
                    let sys_dev_name = cpal::default_host()
                        .default_input_device()
                        .and_then(|d| d.name().ok());
                    let dev_changed = sys_dev_name.is_some() && sys_dev_name != cur_dev_name;
                    if broken || stalled || dev_changed || (_stream.is_none() && sys_dev_name.is_some()) {
                        _stream = None;
                        match build_cpal_stream(
                            tx.clone(),
                            local_stream_broken.clone(),
                            local_last_cb_ms.clone(),
                        ) {
                            Ok((new_stream, dev_name, in_rate, channels)) => {
                                log_line(&format!(
                                    "Reopened local mic stream: '{}' ({}Hz {}ch) [broken={} stalled={} changed={}]",
                                    dev_name, in_rate, channels, broken, stalled, dev_changed
                                ));
                                _stream = Some(new_stream);
                                cur_dev_name = Some(dev_name);
                            }
                            Err(e) => {
                                cur_dev_name = None;
                                log_line(&format!("Local mic reopen failed: {}", e));
                            }
                        }
                    }
                }
                let samples = match rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(v) => v,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let ext_busy = state.is_external_mic_busy();
                if ext_busy {
                    ext_cooldown_until = now_secs() + 1.2;
                }
                let in_cooldown = now_secs() < ext_cooldown_until;
                // Suppress local wake-word while user is in a meeting, using external voice input
                // (plus a 1.2s post-dictation drain/cooldown), or while XiaoJu is playing TTS.
                if ext_busy || in_cooldown || crate::voice::pipeline::is_tts_speaking() {
                    state.set_mic_level(0.0);
                    while rx.try_recv().is_ok() {}
                    if !was_ext_busy {
                        unsafe { xj_kws_reset(kws_handle) };
                        was_ext_busy = true;
                    }
                    if ext_busy && !was_ext_paused {
                        set_phase(&state, "paused_external_mic", "", None);
                        was_ext_paused = true;
                    }
                    continue;
                } else if was_ext_busy {
                    unsafe { xj_kws_reset(kws_handle) };
                    was_ext_busy = false;
                    if was_ext_paused {
                        set_phase(&state, "listening_kws", "", None);
                        was_ext_paused = false;
                    }
                }
                let rms = chunk_rms(&samples);
                state.set_mic_level((rms * 14.0).clamp(0.0, 1.0));
                if diag_chunks < 20 {
                    diag_chunks += 1;
                    if rms > diag_peak {
                        diag_peak = rms;
                    }
                    if diag_chunks == 20 {
                        log_line(&format!(
                            "Mic 2s check: peak_rms={:.6} (noise_floor={:.6})",
                            diag_peak, noise_floor
                        ));
                    }
                }
                if rms < 0.04 {
                    noise_floor = noise_floor * 0.96 + rms * 0.04;
                }

                let proactive_fu = PROACTIVE_FOLLOWUP_REQ.swap(false, Ordering::SeqCst);
                if !proactive_fu {
                    let hit = unsafe {
                        xj_kws_feed(
                            kws_handle,
                            samples.as_ptr(),
                            samples.len() as c_int,
                            kw_buf.as_mut_ptr() as *mut c_char,
                            kw_buf.len() as c_int,
                        )
                    };
                    if hit == 0 {
                        continue;
                    }

                    let triggered = unsafe {
                        CStr::from_ptr(kw_buf.as_ptr() as *const c_char)
                            .to_string_lossy()
                            .to_string()
                    };
                    log_line(&format!("Wake word triggered: {}", triggered));
                    unsafe { xj_kws_reset(kws_handle) };
                    // Start preloading offline ASR in background while user is speaking (zero perceived delay).
                    if asr_handle.is_null() && asr_preload.is_none() {
                        if let Some((ref ct, ref cm)) = asr_c_paths {
                            let ct_bg = ct.clone();
                            let cm_bg = cm.clone();
                            asr_preload = Some(std::thread::spawn(move || {
                                let h = unsafe { xj_asr_create(ct_bg.as_ptr(), cm_bg.as_ptr(), 2) };
                                if h.is_null() {
                                    None
                                } else {
                                    Some(SendAsrHandle(h))
                                }
                            }));
                        }
                    }
                    set_phase(&state, "listening", "我在听，请说…", None);
                    play_chime();
                    let _ = flush_mic(&rx, &stop, 0.25);
                    if state.is_external_mic_busy() {
                        ext_cooldown_until = now_secs() + 1.2;
                        was_ext_busy = true;
                        was_ext_paused = true;
                        set_phase(&state, "paused_external_mic", "", None);
                        continue;
                    }
                } else {
                    log_line("Proactive follow-up window triggered after report");
                    unsafe { xj_kws_reset(kws_handle) };
                    if asr_handle.is_null() && asr_preload.is_none() {
                        if let Some((ref ct, ref cm)) = asr_c_paths {
                            let ct_bg = ct.clone();
                            let cm_bg = cm.clone();
                            asr_preload = Some(std::thread::spawn(move || {
                                let h = unsafe { xj_asr_create(ct_bg.as_ptr(), cm_bg.as_ptr(), 2) };
                                if h.is_null() {
                                    None
                                } else {
                                    Some(SendAsrHandle(h))
                                }
                            }));
                        }
                    }
                    let _ = flush_mic(&rx, &stop, 0.15);
                }

                let mut handle_audio = |audio: &[f32], nf: &mut f32| -> bool {
                    if state.is_external_mic_busy() {
                        return false;
                    }
                    if audio.len() < (SAMPLE_RATE as f32 * 0.35) as usize {
                        return false;
                    }
                    set_phase(&state, "thinking", "正在识别…", None);
                    let raw = if let Some((ref base, ref key, ref model)) = online_asr {
                        match transcribe_online_wav(audio, base, key, model) {
                            Ok(txt) => txt,
                            Err(e) => {
                                log_line(&format!("Online ASR error: {}", e));
                                return false;
                            }
                        }
                    } else {
                        if let Some(jh) = asr_preload.take() {
                            if let Ok(Some(SendAsrHandle(h))) = jh.join() {
                                asr_handle = h;
                            }
                        }
                        if asr_handle.is_null() {
                            if let Some((ref ct, ref cm)) = asr_c_paths {
                                asr_handle = unsafe { xj_asr_create(ct.as_ptr(), cm.as_ptr(), 2) };
                            }
                        }
                        if asr_handle.is_null() {
                            log_line("Offline ASR handle unavailable");
                            return false;
                        }
                        asr_last_used = Some(std::time::Instant::now());
                        let ok = unsafe {
                            xj_asr_decode(
                                asr_handle,
                                audio.as_ptr(),
                                audio.len() as c_int,
                                asr_buf.as_mut_ptr() as *mut c_char,
                                asr_buf.len() as c_int,
                            )
                        };
                        if ok == 0 || state.is_external_mic_busy() {
                            return false;
                        }
                        unsafe {
                            CStr::from_ptr(asr_buf.as_ptr() as *const c_char)
                                .to_string_lossy()
                                .to_string()
                        }
                    };
                    if state.is_external_mic_busy() {
                        return false;
                    }
                    let transcript = clean_transcript(&raw, &wake_words);
                    log_line(&format!("ASR raw={:?} cleaned={:?}", raw, transcript));
                    if transcript.is_empty() {
                        return false;
                    }
                    set_phase(&state, "thinking", &transcript, None);

                    let done = Arc::new(AtomicBool::new(false));
                    let done_bg = done.clone();
                    let st_bg = state.clone();
                    let tx_text = transcript.clone();
                    tauri::async_runtime::spawn(async move {
                        let vs = crate::voice::pipeline::handle_voice_utterance_ex(
                            st_bg, tx_text, true, true,
                        )
                        .await;
                        log_line(&format!("Reply: {:?}", vs.last_reply));
                        done_bg.store(true, Ordering::Relaxed);
                    });

                    while !done.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                        let _ = recv_chunk(&rx, &stop);
                    }
                    let _ = flush_mic(&rx, &stop, 0.25);
                    let _ = nf;
                    true
                };

                let enter_followup = if proactive_fu {
                    true
                } else {
                    let audio = record_utterance(
                        &state,
                        &rx,
                        &stop,
                        vad_handle,
                        noise_floor,
                        5.2,
                        12.0,
                        1.45,
                    );
                    !audio.is_empty() && handle_audio(&audio, &mut noise_floor)
                };
                if enter_followup {
                    while !stop.load(Ordering::Relaxed) && !state.is_external_mic_busy() {
                        set_phase(&state, "followup_window", "继续说，我在听…", None);
                        let fu = record_utterance(
                            &state,
                            &rx,
                            &stop,
                            vad_handle,
                            noise_floor,
                            followup_sec,
                            12.0,
                            1.45,
                        );
                        if fu.is_empty() {
                            break;
                        }
                        if !handle_audio(&fu, &mut noise_floor) {
                            break;
                        }
                    }
                }

                unsafe { xj_kws_reset(kws_handle) };
                if state.is_external_mic_busy() {
                    ext_cooldown_until = now_secs() + 1.2;
                    was_ext_busy = true;
                    was_ext_paused = true;
                    set_phase(&state, "paused_external_mic", "", None);
                } else {
                    set_phase(&state, "listening_kws", "", None);
                }
            }

            state.set_mic_level(0.0);
            if let Ok(mut guard) = remote_tx_slot().lock() {
                if guard.as_ref().map(|(g, _)| *g) == Some(my_gen) {
                    *guard = None;
                }
            }
            if let Some(jh) = asr_preload.take() {
                if let Ok(Some(SendAsrHandle(h))) = jh.join() {
                    if !h.is_null() {
                        unsafe { xj_asr_destroy(h) };
                    }
                }
            }
            unsafe {
                if !vad_handle.is_null() {
                    xj_vad_destroy(vad_handle);
                }
                if !asr_handle.is_null() {
                    xj_asr_destroy(asr_handle);
                }
                xj_kws_destroy(kws_handle);
            }
            log_line("Pure-Rust native voice engine stopped cleanly");
        });
    }
}

#[cfg(has_native_sherpa)]
pub use imp::{
    is_native_voice_running, push_remote_pcm_le, request_followup_window, restart_native_voice,
    stop_native_voice,
};

#[cfg(not(has_native_sherpa))]
pub fn push_remote_pcm_le(_bytes: &[u8]) -> bool {
    false
}

#[cfg(not(has_native_sherpa))]
pub fn stop_native_voice() {}

#[cfg(not(has_native_sherpa))]
pub fn restart_native_voice(_state: crate::state::AppState) {}

#[cfg(not(has_native_sherpa))]
pub fn request_followup_window() {}

#[cfg(not(has_native_sherpa))]
pub fn is_native_voice_running() -> bool {
    false
}
