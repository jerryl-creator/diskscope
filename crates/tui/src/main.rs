mod app;
mod checks;
mod look;
mod parts;
mod rescue;
mod ui;

use ratatui::crossterm::event::{self, Event, KeyEventKind};
use std::path::PathBuf;
use std::time::Duration;

const USAGE: &str = "\
diskscope — disk usage, drives, SMART health and surface scan

USAGE:
    diskscope [PATH]      browse disk usage of PATH (default: current folder)
    diskscope --selftest  try every feature on this machine and save a report
                          (disks are only read; run as root / Administrator)

OPTIONS:
    --theme NAME          terminal, dark, light, high-contrast or no-color
                          (for this run; Ctrl+T in the app cycles and saves it)

Press ? inside the app for keys. SMART and surface scans need root / Administrator.";

fn selftest() -> anyhow::Result<()> {
    use diskscope_core::selftest;
    println!("diskscope self-test: disks are only read; temporary test files are removed at the end.\n");
    let checks = selftest::run(|c| println!("[{}] {} ({:.1} s)\n       {}", c.outcome.tag(), c.name, c.secs, c.detail));
    let text = selftest::text(&checks);
    let path = selftest::report_path();
    match std::fs::write(&path, &text) {
        Ok(()) => {
            selftest::give_to_sudo_user(&path);
            println!("\n{}\nSaved to {}", text.lines().nth(1).unwrap_or(""), path.display())
        }
        Err(e) => println!("\nCould not save the report to {}: {e}", path.display()),
    }
    // Double-clicked on Windows: keep the window open.
    if cfg!(windows) {
        println!("\nPress Enter to close.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let mut root = None;
    let mut look = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--theme" => {
                let v = args.next().unwrap_or_default();
                look = Some(look::Look::parse(&v).ok_or_else(|| {
                    anyhow::anyhow!("unknown theme {v:?}: use terminal, dark, light, high-contrast or no-color")
                })?);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            "--selftest" => return selftest(),
            "-V" | "--version" => {
                println!("diskscope {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => root = Some(PathBuf::from(arg)),
        }
    }
    let root = match root {
        Some(p) => diskscope_core::scan::clean_path(
            std::fs::canonicalize(&p).map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))?,
        ),
        None => std::env::current_dir()?,
    };

    let mut app = app::App::new(root);
    app.look = look.unwrap_or_else(look::load);
    let mut terminal = ratatui::init();
    let result = (|| -> anyhow::Result<()> {
        while !app.quit {
            app.tick();
            terminal.draw(|f| {
                ui::draw(f, &app);
                app.look.paint(f.buffer_mut());
            })?;
            if event::poll(Duration::from_millis(100))?
                && let Event::Key(k) = event::read()?
                    && k.kind == KeyEventKind::Press {
                        app.key(k);
                    }
        }
        Ok(())
    })();
    ratatui::restore();
    app.on_quit();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    fn render(app: &app::App) -> String {
        let mut t = Terminal::new(TestBackend::new(110, 28)).unwrap();
        t.draw(|f| ui::draw(f, app)).unwrap();
        let buf = t.backend().buffer().clone();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// `cargo test -p diskscope -- --nocapture` prints every view.
    #[test]
    fn renders_all_views() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let mut app = app::App::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."));
        while app.running.is_some() {
            std::thread::sleep(Duration::from_millis(20));
            app.tick();
        }
        app.flash = None;
        let key = |app: &mut app::App, c| app.key(KeyEvent::from(c));
        println!("{}\n", render(&app));
        for c in ['2', '3', '4'] {
            key(&mut app, KeyCode::Char(c));
            println!("{}\n", render(&app));
        }
        key(&mut app, KeyCode::Char('p'));
        println!("{}\n", render(&app));
        key(&mut app, KeyCode::Enter);
        println!("{}\n", render(&app));
        key(&mut app, KeyCode::Esc);

        // Surface scan of a 64 MiB file standing in for a disk.
        let img = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/fake-disk.img");
        std::fs::write(&img, vec![0u8; 64 << 20]).unwrap();
        let mut disk = app.disks[0].clone();
        disk.name = "fake-disk".into();
        disk.path = img.to_string_lossy().into();
        disk.size = 64 << 20;
        let scan = diskscope_core::surface::start(&disk);
        while !scan.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
        }
        app.surface = Some(scan);
        println!("{}\n", render(&app));
        std::fs::remove_file(img).unwrap();
        key(&mut app, KeyCode::Char('6'));
        for c in ['i', 'm', 'd', 'f', 'r'] {
            key(&mut app, KeyCode::Char(c));
            println!("{}\n", render(&app));
        }
        // Tests tab: speed and fill & verify dry runs (nothing is started).
        key(&mut app, KeyCode::Char('4'));
        for c in ['b', 'v'] {
            key(&mut app, KeyCode::Char(c));
            key(&mut app, KeyCode::Enter);
            println!("{}\n", render(&app));
        }
        key(&mut app, KeyCode::Char('x'));
        key(&mut app, KeyCode::Char('s'));
    }

    /// Drives the Partitions tab with keystrokes against an image file.
    #[test]
    fn partitions_tab_on_image() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest");
        std::fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var("DISKSCOPE_BACKUP_DIR", dir.join("backups")) };
        let img = dir.join("tui.img");
        let _ = std::fs::remove_file(&img);
        std::fs::File::create(&img).unwrap().set_len(64 << 20).unwrap();

        let mut app = app::App::new(dir.clone());
        let press = |app: &mut app::App, c: KeyCode| app.key(KeyEvent::from(c));
        let typ = |app: &mut app::App, s: &str| s.chars().for_each(|c| app.key(KeyEvent::from(KeyCode::Char(c))));

        press(&mut app, KeyCode::Char('5'));
        println!("{}\n", render(&app));
        press(&mut app, KeyCode::Char('o'));
        typ(&mut app, img.to_str().unwrap());
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('T'));
        println!("{}\n", render(&app));
        press(&mut app, KeyCode::Char('g'));
        // Row 0 is the free space: new 16M EFI partition.
        press(&mut app, KeyCode::Char('n'));
        for _ in 0..3 {
            press(&mut app, KeyCode::Backspace);
        }
        typ(&mut app, "16M");
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Right); // EFI System
        press(&mut app, KeyCode::Tab);
        typ(&mut app, "boot q5"); // q and 5 must be typed, not act as keys
        println!("{}\n", render(&app));
        press(&mut app, KeyCode::Enter);
        // Rest of the disk as Linux filesystem.
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('n'));
        press(&mut app, KeyCode::Enter);
        app.flash = None;
        println!("{}\n", render(&app));
        press(&mut app, KeyCode::Char('w'));
        println!("{}\n", render(&app));
        press(&mut app, KeyCode::Char('y'));
        println!("{}\n", render(&app));
        assert!(!app.quit);

        let t = diskscope_core::partition::io::read_table(
            &diskscope_core::partition::Target::image(&img).unwrap(),
        )
        .unwrap();
        assert_eq!(t.entries.len(), 2);
        assert_eq!(t.entries[0].name, "boot q5");
        assert_eq!(t.entries[0].ptype.label(), "EFI System");
        assert_eq!(t.entries[0].sectors(), 16 * 2048);
        std::fs::remove_file(img).unwrap();
    }

    /// Recovery tab: wipe an image's partition table, find the lost
    /// partition, restore it through the Partitions tab, check the result.
    #[test]
    fn recovery_tab_restores_a_lost_partition() {
        use diskscope_core::partition::{Target, io};
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest");
        std::fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var("DISKSCOPE_BACKUP_DIR", dir.join("backups")) };
        let img = dir.join("tui-lost.img");
        let f = std::fs::File::create(&img).unwrap();
        f.set_len(64 << 20).unwrap();
        // A bare ext4 superblock for a 20 MiB filesystem at 1 MiB.
        let mut sb = vec![0u8; 1024];
        sb[4..8].copy_from_slice(&(5120u32).to_le_bytes()); // 4 KiB blocks
        sb[0x18..0x1C].copy_from_slice(&2u32.to_le_bytes());
        sb[0x38..0x3A].copy_from_slice(&0xEF53u16.to_le_bytes());
        sb[0x60..0x64].copy_from_slice(&0x40u32.to_le_bytes());
        sb[0x78..0x7C].copy_from_slice(b"home");
        diskscope_core::rawio::write_all_at(&f, &sb, (1 << 20) + 1024).unwrap();
        drop(f);

        let mut app = app::App::new(dir.clone());
        let press = |app: &mut app::App, c: KeyCode| app.key(KeyEvent::from(c));
        let typ = |app: &mut app::App, s: &str| s.chars().for_each(|c| app.key(KeyEvent::from(KeyCode::Char(c))));
        press(&mut app, KeyCode::Char('6'));
        println!("{}\n", render(&app));
        press(&mut app, KeyCode::Enter); // open the first situation
        println!("{}\n", render(&app));
        for c in ['l', 'o'] {
            press(&mut app, KeyCode::Char(c));
        }
        typ(&mut app, img.to_str().unwrap());
        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Enter); // scan
        for _ in 0..200 {
            app.tick();
            if app.rescue.borrow().lost_scan.as_ref().is_some_and(|s| s.is_finished()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        app.tick();
        println!("{}\n", render(&app));
        press(&mut app, KeyCode::Char('w'));
        assert!(app.tab == app::Tab::Partitions, "restore opens the Partitions tab");
        println!("{}\n", render(&app));
        press(&mut app, KeyCode::Char('w'));
        press(&mut app, KeyCode::Char('y'));
        let t = io::read_table(&Target::image(&img).unwrap()).unwrap();
        assert_eq!(t.entries.len(), 1);
        assert_eq!((t.entries[0].start, t.entries[0].sectors()), (2048, 20 * 2048));
        assert_eq!(t.entries[0].name, "home");
        for c in ['6', 'r'] {
            press(&mut app, KeyCode::Char(c));
        }
        println!("{}\n", render(&app));
        std::fs::remove_file(img).unwrap();
    }
}
