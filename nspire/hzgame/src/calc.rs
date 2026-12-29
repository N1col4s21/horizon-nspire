//! The calculator program: LCD, keypad and the main loop.
use crate::game::{Game, Settings, keys};
use std::io::Write;

#[global_allocator]
static ALLOC: ndless_rt::NdlessAlloc = ndless_rt::NdlessAlloc;

unsafe extern "C" {
    fn hn_lcd_init() -> i32;
    fn hn_lcd_blit(buf: *const u16);
    fn hn_keys() -> u32;
}

const RESOURCES: &str = "/documents/hz";
const LOG: &str = "/documents/hzgame_log.tns";

fn blit(screen: &[u16]) {
    unsafe { hn_lcd_blit(screen.as_ptr()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_entry() -> i32 {
    ndless_rt::install_panic_hook();
    let mut log = std::fs::File::create(LOG).ok();
    let mut say = |line: &str| {
        ndless_rt::serial_line(line);
        if let Some(f) = log.as_mut() {
            let _ = writeln!(f, "{line}");
            let _ = f.flush();
        }
    };
    if unsafe { hn_lcd_init() } == 0 {
        say("lcd_init failed");
        return 1;
    }
    let mut screen = vec![0u16; 320 * 240];
    crate::render::progress_screen(&mut screen, 320, 240, 0, 1);
    blit(&screen);
    let s = Settings { seed: 0, radius: 2, view: 32, width: 160, height: 120 };
    let game = Game::load(std::path::Path::new(RESOURCES), &s, &mut |l| say(l), &mut |done, total| {
        crate::render::progress_screen(&mut screen, 320, 240, done, total);
        blit(&screen);
        ndless_rt::serial_line(&format!("chunk {done}/{total}"));
    });
    let mut game = match game {
        Ok(g) => g,
        Err(e) => {
            say(&format!("error: {e}"));
            return 1;
        }
    };
    say(&format!("world ready: {} KiB", game.world.bytes() / 1024));
    let mut frames = 0u32;
    loop {
        let input = unsafe { hn_keys() };
        if input & keys::QUIT != 0 {
            break;
        }
        game.update(input);
        game.frame(&mut screen, 320, 240);
        blit(&screen);
        frames += 1;
        if frames % 16 == 0 {
            ndless_rt::serial_line(&format!("frame {frames}"));
        }
    }
    say(&format!("quit after {frames} frames"));
    0
}
