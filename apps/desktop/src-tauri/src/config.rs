use serde_json::Value;
use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use std::sync::{Mutex, OnceLock};
use xiaoju_core::{AppConfig, LlmConfig, McpServerEntry};

fn config_io_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

pub fn generate_lan_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let mut h = RandomState::new().build_hasher();
    h.write_u128(nanos);
    h.write_u64(pid.wrapping_mul(2654435761));
    let code = h.finish() % 1_000_000;
    format!("{:06}", code)
}

fn is_valid_short_pin(s: &str) -> bool {
    let t = s.trim();
    t.len() == 6 && t.bytes().all(|b| b.is_ascii_digit())
}

pub fn config_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".xiaoju-desk").join("config.json"))
}

#[cfg(target_os = "windows")]
const ENC_DPAPI_PREFIX: &str = "enc:dpapi:";
#[cfg(target_os = "macos")]
const ENC_KEYCHAIN_PREFIX: &str = "enc:keychain:";

#[cfg(target_os = "windows")]
mod secret_store {
    use super::ENC_DPAPI_PREFIX;
    use std::ffi::c_void;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    fn b64_encode(input: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        for chunk in input.chunks(3) {
            let b0 = chunk[0] as u32;
            let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
            let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
            let n = (b0 << 16) | (b1 << 8) | b2;
            out.push(T[((n >> 18) & 63) as usize] as char);
            out.push(T[((n >> 12) & 63) as usize] as char);
            out.push(if chunk.len() > 1 { T[((n >> 6) & 63) as usize] as char } else { '=' });
            out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
        }
        out
    }

    fn b64_decode(input: &str) -> Option<Vec<u8>> {
        fn val(c: u8) -> Option<u32> {
            match c {
                b'A'..=b'Z' => Some((c - b'A') as u32),
                b'a'..=b'z' => Some((c - b'a' + 26) as u32),
                b'0'..=b'9' => Some((c - b'0' + 52) as u32),
                b'+' => Some(62),
                b'/' => Some(63),
                _ => None,
            }
        }
        let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        if bytes.len() % 4 != 0 {
            return None;
        }
        let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
        for chunk in bytes.chunks_exact(4) {
            let a = val(chunk[0])?;
            let b = val(chunk[1])?;
            let pad2 = chunk[2] == b'=';
            let pad3 = chunk[3] == b'=';
            let c = if pad2 { 0 } else { val(chunk[2])? };
            let d = if pad3 { 0 } else { val(chunk[3])? };
            let n = (a << 18) | (b << 12) | (c << 6) | d;
            out.push(((n >> 16) & 0xFF) as u8);
            if !pad2 {
                out.push(((n >> 8) & 0xFF) as u8);
            }
            if !pad3 {
                out.push((n & 0xFF) as u8);
            }
        }
        Some(out)
    }

    pub fn protect(_slot: &str, plain: &str) -> String {
        if plain.is_empty() || plain.starts_with(ENC_DPAPI_PREFIX) {
            return plain.to_string();
        }
        let mut data = plain.as_bytes().to_vec();
        let blob_in = DataBlob {
            cb_data: data.len() as u32,
            pb_data: data.as_mut_ptr(),
        };
        let mut blob_out = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &blob_in,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut blob_out,
            )
        };
        if ok == 0 || blob_out.pb_data.is_null() || blob_out.cb_data == 0 {
            return plain.to_string();
        }
        let cipher = unsafe {
            let slice = std::slice::from_raw_parts(blob_out.pb_data, blob_out.cb_data as usize);
            let encoded = b64_encode(slice);
            LocalFree(blob_out.pb_data as *mut c_void);
            encoded
        };
        format!("{}{}", ENC_DPAPI_PREFIX, cipher)
    }

    pub fn unprotect(_slot: &str, stored: &str) -> (String, bool) {
        if stored.is_empty() {
            return (String::new(), false);
        }
        let Some(b64) = stored.strip_prefix(ENC_DPAPI_PREFIX) else {
            // Plaintext legacy value -> signal migration on save
            return (stored.to_string(), true);
        };
        let Some(mut cipher) = b64_decode(b64) else {
            return (String::new(), false);
        };
        let blob_in = DataBlob {
            cb_data: cipher.len() as u32,
            pb_data: cipher.as_mut_ptr(),
        };
        let mut blob_out = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &blob_in,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut blob_out,
            )
        };
        if ok == 0 || blob_out.pb_data.is_null() {
            return (String::new(), false);
        }
        let plain = unsafe {
            let slice = std::slice::from_raw_parts(blob_out.pb_data, blob_out.cb_data as usize);
            let s = String::from_utf8_lossy(slice).to_string();
            LocalFree(blob_out.pb_data as *mut c_void);
            s
        };
        (plain, false)
    }
}

#[cfg(target_os = "macos")]
mod secret_store {
    use super::ENC_KEYCHAIN_PREFIX;
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;
    use std::time::{SystemTime, UNIX_EPOCH};

    const ENC_DEV_PREFIX: &str = "enc:v1:";
    const KEYCHAIN_SERVICE: &str = "com.xiaoju.desk.secrets";

    fn sha256(data: &[u8]) -> [u8; 32] {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
            0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
            0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
            0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
            0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
            0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
            0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
        ];
        let mut h: [u32; 8] = [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
            0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
        ];
        let bit_len = (data.len() as u64) * 8;
        let mut msg = data.to_vec();
        msg.push(0x80);
        while (msg.len() % 64) != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&bit_len.to_be_bytes());
        for chunk in msg.chunks_exact(64) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
            }
            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let t2 = s0.wrapping_add(maj);
                hh = g; g = f; f = e; e = d.wrapping_add(t1);
                d = c; c = b; b = a; a = t1.wrapping_add(t2);
            }
            for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
                *slot = slot.wrapping_add(delta);
            }
        }
        let mut out = [0u8; 32];
        for (i, v) in h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
        }
        out
    }

    fn device_key() -> &'static [u8; 32] {
        static KEY: OnceLock<[u8; 32]> = OnceLock::new();
        KEY.get_or_init(|| {
            let uuid = Command::new("/usr/sbin/ioreg")
                .args(["-rd1", "-c", "IOPlatformExpertDevice"])
                .stderr(Stdio::null())
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                .and_then(|s| {
                    s.lines()
                        .find(|l| l.contains("IOPlatformUUID"))
                        .and_then(|l| l.split('"').nth(3))
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "macos-local-fallback".into());
            let home = dirs::home_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let material = format!("xiaoju-desk-v1|{}|{}", uuid, home);
            sha256(material.as_bytes())
        })
    }

    fn keystream_xor(key: &[u8; 32], nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(data.len());
        let mut counter: u32 = 0;
        for chunk in data.chunks(32) {
            let mut blk_in = [0u8; 52];
            blk_in[0..32].copy_from_slice(key);
            blk_in[32..48].copy_from_slice(nonce);
            blk_in[48..52].copy_from_slice(&counter.to_be_bytes());
            let ks = sha256(&blk_in);
            for (i, &b) in chunk.iter().enumerate() {
                out.push(b ^ ks[i]);
            }
            counter = counter.wrapping_add(1);
        }
        out
    }

    fn to_hex(bytes: &[u8]) -> String {
        const H: &[u8; 16] = b"0123456789abcdef";
        let mut s = String::with_capacity(bytes.len() * 2);
        for &b in bytes {
            s.push(H[(b >> 4) as usize] as char);
            s.push(H[(b & 0x0f) as usize] as char);
        }
        s
    }

    fn from_hex(s: &str) -> Option<Vec<u8>> {
        if s.len() % 2 != 0 {
            return None;
        }
        let mut out = Vec::with_capacity(s.len() / 2);
        let bytes = s.as_bytes();
        for pair in bytes.chunks_exact(2) {
            let hi = (pair[0] as char).to_digit(16)?;
            let lo = (pair[1] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
        }
        Some(out)
    }

    pub fn protect(_slot: &str, plain: &str) -> String {
        if plain.is_empty() || plain.starts_with(ENC_DEV_PREFIX) {
            return plain.to_string();
        }
        let mut nonce = [0u8; 16];
        let mut filled = false;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            use std::io::Read;
            if f.read_exact(&mut nonce).is_ok() {
                filled = true;
            }
        }
        if !filled {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            nonce.copy_from_slice(&nanos.to_le_bytes());
        }
        let key = device_key();
        let ct = keystream_xor(key, &nonce, plain.as_bytes());
        let mut mac_in = Vec::with_capacity(32 + 16 + ct.len());
        mac_in.extend_from_slice(key);
        mac_in.extend_from_slice(&nonce);
        mac_in.extend_from_slice(&ct);
        let tag = sha256(&mac_in);

        let mut payload = Vec::with_capacity(16 + 16 + ct.len());
        payload.extend_from_slice(&nonce);
        payload.extend_from_slice(&tag[..16]);
        payload.extend_from_slice(&ct);
        format!("{}{}", ENC_DEV_PREFIX, to_hex(&payload))
    }

    pub fn unprotect(slot: &str, stored: &str) -> (String, bool) {
        if stored.is_empty() {
            return (String::new(), false);
        }
        if let Some(hex) = stored.strip_prefix(ENC_DEV_PREFIX) {
            let Some(raw) = from_hex(hex) else {
                return (String::new(), false);
            };
            if raw.len() < 32 {
                return (String::new(), false);
            }
            let mut nonce = [0u8; 16];
            nonce.copy_from_slice(&raw[..16]);
            let tag = &raw[16..32];
            let ct = &raw[32..];
            let key = device_key();
            let mut mac_in = Vec::with_capacity(32 + 16 + ct.len());
            mac_in.extend_from_slice(key);
            mac_in.extend_from_slice(&nonce);
            mac_in.extend_from_slice(ct);
            let expected = sha256(&mac_in);
            if tag != &expected[..16] {
                return (String::new(), false);
            }
            let plain = keystream_xor(key, &nonce, ct);
            return (String::from_utf8_lossy(&plain).to_string(), false);
        }
        // One-time silent migration away from legacy keychain reference so macOS never prompts again
        if let Some(account) = stored.strip_prefix(ENC_KEYCHAIN_PREFIX) {
            let acct = if account.is_empty() { slot } else { account };
            let out = Command::new("/usr/bin/security")
                .args(["find-generic-password", "-s", KEYCHAIN_SERVICE, "-a", acct, "-w"])
                .stderr(Stdio::null())
                .output();
            if let Ok(o) = out {
                if o.status.success() {
                    let val = String::from_utf8_lossy(&o.stdout)
                        .trim_end_matches(['\r', '\n'])
                        .to_string();
                    let _ = Command::new("/usr/bin/security")
                        .args(["delete-generic-password", "-s", KEYCHAIN_SERVICE, "-a", acct])
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                    return (val, true);
                }
            }
            return (String::new(), false);
        }
        // Legacy plaintext -> auto-migrate to enc:v1: on save
        (stored.to_string(), true)
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
mod secret_store {
    pub fn protect(_slot: &str, plain: &str) -> String {
        plain.to_string()
    }
    pub fn unprotect(_slot: &str, stored: &str) -> (String, bool) {
        (stored.to_string(), false)
    }
}

fn unprotect_config_secrets(cfg: &mut AppConfig) -> bool {
    let mut needs_migrate = false;
    let (k, m) = secret_store::unprotect("llm_api_key", &cfg.llm.api_key);
    cfg.llm.api_key = k;
    needs_migrate |= m;
    let (k, m) = secret_store::unprotect("voice_asr_api_key", &cfg.voice.asr_api_key);
    cfg.voice.asr_api_key = k;
    needs_migrate |= m;
    let (k, m) = secret_store::unprotect("voice_tts_api_key", &cfg.voice.tts_api_key);
    cfg.voice.tts_api_key = k;
    needs_migrate |= m;
    for node in &mut cfg.camp_nodes {
        let slot = format!("camp_node_token_{}", node.id);
        let (k, m) = secret_store::unprotect(&slot, &node.token);
        node.token = k;
        needs_migrate |= m;
    }
    needs_migrate
}

fn protect_config_for_disk(cfg: &AppConfig) -> AppConfig {
    let mut disk = cfg.clone();
    disk.llm.api_key = secret_store::protect("llm_api_key", &cfg.llm.api_key);
    disk.voice.asr_api_key = secret_store::protect("voice_asr_api_key", &cfg.voice.asr_api_key);
    disk.voice.tts_api_key = secret_store::protect("voice_tts_api_key", &cfg.voice.tts_api_key);
    for node in &mut disk.camp_nodes {
        let slot = format!("camp_node_token_{}", node.id);
        node.token = secret_store::protect(&slot, &node.token);
    }
    disk
}

pub fn load_config() -> AppConfig {
    let mut cfg = {
        let _guard = config_io_lock().lock().ok();
        config_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<AppConfig>(&s).ok())
            .unwrap_or_default()
    };

    // A previous opt-out from the combined switch must survive migration.
    if !cfg.telemetry.enabled && cfg.telemetry.statistics.is_none() {
        cfg.telemetry.statistics = Some(false);
    }
    let mut dirty = unprotect_config_secrets(&mut cfg);
    if cfg.workspace_root.trim().is_empty() {
        if let Some(h) = dirs::home_dir() {
            let ws = h.join("workspace");
            cfg.workspace_root = if ws.is_dir() {
                ws.display().to_string()
            } else {
                h.display().to_string()
            };
        }
    }
    if !is_valid_short_pin(&cfg.lan_pair_token) {
        cfg.lan_pair_token = generate_lan_token();
        dirty = true;
    }
    if dirty {
        let _ = save_config(&cfg);
    }
    cfg
}

// Only update the telemetry field on disk, keeping encrypted credentials intact.
pub fn edit_telemetry(edit: impl FnOnce(&mut xiaoju_core::TelemetryConfig)) -> Result<(), String> {
    let _guard = config_io_lock().lock().map_err(|e| e.to_string())?;
    let path = config_path().ok_or("无法定位配置")?;
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    let mut doc: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e|e.to_string())?;
    let mut prefs: xiaoju_core::TelemetryConfig = serde_json::from_value(
        doc.get("telemetry").cloned().unwrap_or_else(|| serde_json::json!({}))
    ).map_err(|e| e.to_string())?;
    if !prefs.enabled && prefs.statistics.is_none() { prefs.statistics = Some(false); }
    edit(&mut prefs);
    doc["telemetry"] = serde_json::to_value(prefs).map_err(|e| e.to_string())?;
    write_config_bytes(&path, &serde_json::to_vec_pretty(&doc).map_err(|e|e.to_string())?)
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let _guard = config_io_lock().lock().ok();
    let path = config_path().ok_or("无法定位用户主目录")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let disk_cfg = protect_config_for_disk(cfg);
    let body = serde_json::to_string_pretty(&disk_cfg).map_err(|e| e.to_string())?;
    write_config_bytes(&path, body.as_bytes())
}

fn write_config_bytes(path: &std::path::Path, body: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, body).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

pub fn apply_llm_preset(preset: &str, current: &LlmConfig) -> LlmConfig {
    let mut next = current.clone();
    next.preset = preset.to_string();
    match preset {
        "openai" => {
            next.base_url = "api.openai.com/v1".into();
            next.model = "gpt-4.1-mini".into();
        }
        "gemini" => {
            next.base_url = "generativelanguage.googleapis.com/v1beta/openai".into();
            next.model = "gemini-2.5-flash".into();
        }
        "deepseek" => {
            next.base_url = "api.deepseek.com/v1".into();
            next.model = "deepseek-chat".into();
        }
        "qwen" => {
            next.base_url = "dashscope.aliyuncs.com/compatible-mode/v1".into();
            next.model = "qwen-plus".into();
        }
        "ollama" => {
            next.base_url = "127.0.0.1:11434/v1".into();
            next.model = "qwen2.5:7b".into();
        }
        _ => {}
    }
    next
}

/// Parse standard Claude Desktop / Cursor `mcp.json` (`{"mcpServers": {...}}`) into `McpServerEntry` list.
pub fn parse_mcp_json(raw: &str) -> Result<Vec<McpServerEntry>, String> {
    let root: Value = serde_json::from_str(raw).map_err(|e| format!("JSON 解析失败: {}", e))?;
    let map = root
        .get("mcpServers")
        .or_else(|| root.get("servers"))
        .and_then(|v| v.as_object())
        .ok_or("未找到 mcpServers 对象")?;

    let mut out = Vec::new();
    for (name, val) in map {
        let Some(obj) = val.as_object() else {
            continue;
        };
        if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
            let headers = obj
                .get("headers")
                .and_then(|v| v.as_object())
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            out.push(McpServerEntry {
                name: name.clone(),
                transport: "http".into(),
                command: None,
                args: Vec::new(),
                url: Some(url.to_string()),
                headers,
                enabled: true,
            });
        } else if let Some(cmd) = obj.get("command").and_then(|v| v.as_str()) {
            let args = obj
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            out.push(McpServerEntry {
                name: name.clone(),
                transport: "stdio".into(),
                command: Some(cmd.to_string()),
                args,
                url: None,
                headers: Default::default(),
                enabled: true,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_mcp_json_stdio_and_http() {
        let sample = r#"{
  "mcpServers": {
    "obsidian": { "command": "npx", "args": ["-y", "mcp-obsidian", "/vault"] },
    "ha": { "url": "192.168.2.20:8123/mcp" }
  }
}"#;
        let list = parse_mcp_json(sample).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|e| e.name == "obsidian" && e.transport == "stdio" && e.args.len() == 3));
        assert!(list.iter().any(|e| e.name == "ha" && e.transport == "http"));
    }
}
