use crate::db::get_setting;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
use x11rb::protocol::Event;

type Worker = (Arc<AtomicBool>, std::thread::JoinHandle<()>);

fn active_worker() -> &'static Mutex<Option<Worker>> {
    static WORKER: OnceLock<Mutex<Option<Worker>>> = OnceLock::new();
    WORKER.get_or_init(|| Mutex::new(None))
}
fn parse_hotkey(spec: &str) -> Option<(u16, u32)> {
    let mut mods: u16 = 0;
    let mut key_part = "";

    for raw in spec.split('+') {
        let tok = raw.trim().trim_matches(|c| c == '<' || c == '>');
        if tok.is_empty() {
            continue;
        }
        match tok.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= u16::from(ModMask::CONTROL),
            "alt" | "mod1" => mods |= u16::from(ModMask::M1),
            "shift" => mods |= u16::from(ModMask::SHIFT),
            "super" | "win" | "mod4" => mods |= u16::from(ModMask::M4),
            _ => key_part = tok,
        }
    }

    let keysym: u32 = match key_part.to_ascii_lowercase().as_str() {
        "f1" => 0xffbe,
        "f2" => 0xffbf,
        "f3" => 0xffc0,
        "f4" => 0xffc1,
        "f5" => 0xffc2,
        "f6" => 0xffc3,
        "f7" => 0xffc4,
        "f8" => 0xffc5,
        "f9" => 0xffc6,
        "f10" => 0xffc7,
        "f11" => 0xffc8,
        "f12" => 0xffc9,
        "grave" | "`" | "~" => 0x0060,
        "space" => 0x0020,
        "return" | "enter" => 0xff0d,
        "escape" | "esc" => 0xff1b,
        "tab" => 0xff09,
        s if s.chars().count() == 1 => s.to_ascii_lowercase().chars().next().unwrap() as u32,
        _ => return None,
    };

    Some((mods, keysym))
}

pub fn reload_x11_hotkey<F>(on_trigger: F)
where
    F: Fn() + Send + 'static,
{
    // wait for the old grab to be released before grabbing again
    if let Ok(mut guard) = active_worker().lock() {
        if let Some((stop, handle)) = guard.take() {
            stop.store(true, Ordering::SeqCst);
            let _ = handle.join();
        }
    }

    if get_setting("dropdown_mode").as_deref() != Some("true") {
        return;
    }

    let hk_str = get_setting("dropdown_hotkey").unwrap_or_else(|| "F12".to_string());
    let Some((mods, target_keysym)) = parse_hotkey(hk_str.trim()) else {
        return;
    };

    let stop = Arc::new(AtomicBool::new(false));
    let stop_for_caller = stop.clone();
    let handle = std::thread::spawn(move || {
        let Ok((conn, screen_num)) = x11rb::connect(None) else { eprintln!("[coil] X11 connect failed"); return };
        let root = conn.setup().roots[screen_num].root;
        let min_kc = conn.setup().min_keycode;
        let max_kc = conn.setup().max_keycode;
        let count = max_kc.saturating_sub(min_kc) + 1;

        let Ok(cookie) = conn.get_keyboard_mapping(min_kc, count) else { return };
        let Ok(reply) = cookie.reply() else { return };
        let syms_per_kc = reply.keysyms_per_keycode as usize;
        if syms_per_kc == 0 {
            return;
        }

        let mut keycode: Option<u8> = None;
        for (i, chunk) in reply.keysyms.chunks(syms_per_kc).enumerate() {
            if chunk.contains(&target_keysym) {
                keycode = Some(min_kc + i as u8);
                break;
            }
        }
        let Some(kc) = keycode else { return };

        // Grab with NumLock (M2) and CapsLock (LOCK) permutations so lock keys don't break it
        let lock_masks: [u16; 4] = [
            0,
            u16::from(ModMask::LOCK),
            u16::from(ModMask::M2),
            u16::from(ModMask::LOCK) | u16::from(ModMask::M2),
        ];
        for extra in lock_masks {
            if let Ok(ck) = conn.grab_key(true, root, ModMask::from(mods | extra), kc, GrabMode::ASYNC, GrabMode::ASYNC) {
                if extra == 0 {
                    if let Err(e) = ck.check() { eprintln!("[coil] X11 grab_key({hk_str}) failed (already grabbed by WM?): {e:?}"); }
                }
            }
        }
        let _ = conn.flush();

        while !stop.load(Ordering::SeqCst) {
            match conn.poll_for_event() {
                Ok(Some(Event::KeyPress(ev))) if ev.detail == kc => {
                    on_trigger();
                }
                Ok(Some(_)) => {}
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
                Err(_) => break,
            }
        }

        for extra in lock_masks {
            let _ = conn.ungrab_key(kc, root, ModMask::from(mods | extra));
        }
        let _ = conn.flush();
        if let Ok(cookie) = conn.get_input_focus() {
            let _ = cookie.reply();
        };
    });
    if let Ok(mut guard) = active_worker().lock() {
        *guard = Some((stop_for_caller, handle));
    }
}
