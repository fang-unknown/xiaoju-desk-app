use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const POKE_CLIPS: &[&[u8]] = &[
    include_bytes!("../../assets/pet_voice/poke_1.mp3"),
    include_bytes!("../../assets/pet_voice/poke_2.mp3"),
    include_bytes!("../../assets/pet_voice/poke_3.mp3"),
    include_bytes!("../../assets/pet_voice/poke_4.mp3"),
];

const PAT_CLIPS: &[&[u8]] = &[
    include_bytes!("../../assets/pet_voice/pat_1.mp3"),
    include_bytes!("../../assets/pet_voice/pat_2.mp3"),
    include_bytes!("../../assets/pet_voice/pat_3.mp3"),
];

const CHASE_MOUSE_CLIP: &[u8] = include_bytes!("../../assets/pet_voice/chase_mouse.mp3");
const WELCOME_BACK_CLIP: &[u8] = include_bytes!("../../assets/pet_voice/welcome_back.mp3");
const HYDRATE_CLIP: &[u8] = include_bytes!("../../assets/pet_voice/hydrate.mp3");

static PLAY_GEN: AtomicU64 = AtomicU64::new(0);

fn pick_clip(event: &str, count: u32) -> Option<&'static [u8]> {
    let idx = (count.saturating_sub(1)) as usize;
    match event {
        "poke_eye" | "poke_cat" => Some(POKE_CLIPS[idx % POKE_CLIPS.len()]),
        "pat_head" | "pat_cat" => Some(PAT_CLIPS[idx % PAT_CLIPS.len()]),
        "chase_mouse" => Some(CHASE_MOUSE_CLIP),
        "welcome_back" => Some(WELCOME_BACK_CLIP),
        "hydrate" => Some(HYDRATE_CLIP),
        _ => None,
    }
}

/// Cross-platform (macOS / Windows / Linux) in-memory MP3 playback with instant interruption.
pub fn trigger_pet_voice(event: String, count: u32) {
    let Some(mp3) = pick_clip(&event, count) else {
        return;
    };
    let my_gen = PLAY_GEN.fetch_add(1, Ordering::SeqCst) + 1;

    std::thread::spawn(move || {
        let Ok((_stream, handle)) = rodio::OutputStream::try_default() else {
            return;
        };
        let Ok(sink) = rodio::Sink::try_new(&handle) else {
            return;
        };
        let Ok(source) = rodio::Decoder::new(Cursor::new(mp3)) else {
            return;
        };
        sink.append(source);
        while !sink.empty() {
            if PLAY_GEN.load(Ordering::SeqCst) != my_gen {
                sink.stop();
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    });
}
