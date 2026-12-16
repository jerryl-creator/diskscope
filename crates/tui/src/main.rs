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
DiskSight — disk usage, drives, SMART health and surface scan

USAGE:
    disksight [PATH]      browse disk usage of PATH (default: current folder)
    disksight --selftest  try every feature on this machine and save a report
                          (disks are only read; run as root / Administrator)
    disksight --probe-usb [NAME]
                          show how each USB drive's enclosure answers SMART
                          and Identify commands (read-only; root / Admin)
    disksight --check-health
                          read SMART for every drive, save it to the health
                          history, notify the desktop about new problems
    disksight --install-health-check / --remove-health-check
                          run --check-health daily in the background
                          (systemd timer / Task Scheduler; needs admin)

OPTIONS:
    --theme NAME          terminal, dark, light, high-contrast or no-color
                          (for this run; Ctrl+T in the app cycles and saves it)

Press ? inside the app for keys. SMART and surface scans need root / Administrator.";

fn selftest() -> anyhow::Result<()> {
    use disksight_core::selftest;
    println!("DiskSight self-test: disks are only read; temporary test files are removed at the end.\n");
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

/// `--probe-usb [NAME]`: what each way into a USB enclosure answers.
fn probe_usb(name: Option<String>) -> anyhow::Result<()> {
    use disksight_core::usbsmart::{self, Answer};
    let disks: Vec<_> = disksight_core::drives::list()?
        .into_iter()
        .filter(|d| d.bus == disksight_core::drives::Bus::Usb && name.as_ref().is_none_or(|n| *n == d.name || *n == d.path))
        .collect();
    if disks.is_empty() {
        println!("No USB drive found{}.", name.map_or(String::new(), |n| format!(" named {n}")));
        return Ok(());
    }
    for d in &disks {
        println!("{} ({}, {})", d.name, d.model, disksight_core::units::human(d.size));
        match usbsmart::diagnose(d) {
            Err(e) => println!("  can't open it: {e}"),
            Ok((vid, answers)) => {
                println!("  USB vendor ID: {}", vid.map_or("unknown".into(), |v| format!("{v:04x}")));
                for (r, a) in answers {
                    let what = match a {
                        Answer::Full(m) => format!("identify + SMART OK ({m})"),
                        Answer::IdentifyOnly(m) => format!("identify only, no SMART ({m})"),
                        Answer::Skipped => "skipped (SAT-12 answered)".into(),
                        Answer::Failed(e) => format!("no: {e}"),
                    };
                    println!("  {:<8} {what}", format!("{r:?}"));
                }
            }
        }
        match disksight_core::smart::read(d) {
            Ok(h) => println!("  => SMART read: {}, {} attribute(s), temperature {:?}", h.status.label(), h.attributes.len(), h.temperature_c),
            Err(e) => println!("  => SMART read failed: {e}"),
        }
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    // Before 0.8 the app was called diskscope: take its settings along.
    disksight_core::userdirs::migrate_old_name();
    disksight_core::autocheck::upgrade_old();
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
            "--probe-usb" => return probe_usb(args.next()),
            "--check-health" => std::process::exit(disksight_core::autocheck::main()),
            "--install-health-check" => {
                disksight_core::autocheck::install()?;
                println!("{}", disksight_core::autocheck::describe());
                return Ok(());
            }
            "--remove-health-check" => {
                disksight_core::autocheck::remove()?;
                println!("{}", disksight_core::autocheck::describe());
                return Ok(());
            }
            "-V" | "--version" => {
                println!("DiskSight {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            _ => root = Some(PathBuf::from(arg)),
        }
    }
    let root = match root {
        Some(p) => disksight_core::scan::clean_path(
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
    // "!" pressed: the terminal goes to sudo, which asks for the password.
    #[cfg(unix)]
    if app.restart_admin && result.is_ok() {
        println!("Restarting DiskSight with sudo…");
        let e = disksight_core::elevate::exec_sudo(&app.restart_args());
        return Err(anyhow::anyhow!("could not start sudo: {e}"));
    }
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

    /// `cargo test -p disksight -- --nocapture` prints every view.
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
        let scan = disksight_core::surface::start(&disk);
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
        unsafe { std::env::set_var("DISKSIGHT_BACKUP_DIR", dir.join("backups")) };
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

        let t = disksight_core::partition::io::read_table(
            &disksight_core::partition::Target::image(&img).unwrap(),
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
        use disksight_core::partition::{Target, io};
        use ratatui::crossterm::event::{KeyCode, KeyEvent};
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest");
        std::fs::create_dir_all(&dir).unwrap();
        unsafe { std::env::set_var("DISKSIGHT_BACKUP_DIR", dir.join("backups")) };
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
        disksight_core::rawio::write_all_at(&f, &sb, (1 << 20) + 1024).unwrap();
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
        // Up to 30 s: CI's Windows runners can be slow.
        for _ in 0..3000 {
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

    /// Frames for the README animation (docs/make-screenshots.sh tui).
    /// Renders a scripted session to SVG files named NNN-<tenths>.svg.
    #[test]
    #[ignore]
    fn demo_frames() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let (Some(dir), Some(out)) = (std::env::var_os("DISKSIGHT_DEMO_DIR"), std::env::var_os("DISKSIGHT_FRAMES")) else {
            return;
        };
        let out = PathBuf::from(out);
        std::fs::create_dir_all(&out).unwrap();
        let mut app = app::App::new(PathBuf::from(dir));
        app.look = look::Look::Dark;
        while app.running.is_some() {
            std::thread::sleep(Duration::from_millis(20));
            app.tick();
        }
        app.flash = None;
        let mut n = 0;
        let mut frame = |app: &app::App, tenths: u32| {
            let mut t = Terminal::new(TestBackend::new(104, 26)).unwrap();
            t.draw(|f| {
                ui::draw(f, app);
                app.look.paint(f.buffer_mut());
            })
            .unwrap();
            let svg = to_svg(t.backend().buffer());
            std::fs::write(out.join(format!("{n:03}-{tenths}.svg")), svg).unwrap();
            n += 1;
        };
        let key = |app: &mut app::App, c: KeyCode| app.key(KeyEvent::from(c));
        frame(&app, 22);
        for _ in 0..2 {
            key(&mut app, KeyCode::Down);
            frame(&app, 7);
        }
        key(&mut app, KeyCode::Enter);
        frame(&app, 18);
        key(&mut app, KeyCode::Down);
        frame(&app, 7);
        key(&mut app, KeyCode::Left);
        frame(&app, 9);
        for c in ['2', '4', '6'] {
            key(&mut app, KeyCode::Char(c));
            frame(&app, 16);
        }
        key(&mut app, KeyCode::Char('1'));
        // Ctrl+T through the themes, without saving them to the user's config.
        for look in [look::Look::Light, look::Look::HighContrast, look::Look::Dark] {
            app.look = look;
            app.flash(format!("Theme: {} (Ctrl+T for the next one)", look.label()));
            frame(&app, 14);
        }
        let _ = KeyModifiers::CONTROL;
    }

    /// One terminal frame as an SVG "window" (cells laid out on a grid).
    fn to_svg(buf: &ratatui::buffer::Buffer) -> String {
        use ratatui::style::{Color, Modifier};
        let (cw, ch, pad, bar) = (9.6f32, 20.0f32, 18.0f32, 34.0f32);
        let hex = |c: Color| match c {
            Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
            _ => "#e6e8ee".into(),
        };
        let bg0 = hex(buf[(0, 0)].bg);
        let w = buf.area.width as f32 * cw + 2.0 * pad;
        let h = buf.area.height as f32 * ch + 2.0 * pad + bar;
        let mut s = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}' font-family='JetBrainsMono Nerd Font, DejaVu Sans Mono, monospace' font-size='16'>\
             <rect width='{w}' height='{h}' rx='12' fill='{bg0}'/>\
             <rect width='{w}' height='{bar}' rx='12' fill='#0d0f13'/><rect y='{}' width='{w}' height='12' fill='#0d0f13'/>\
             <circle cx='22' cy='17' r='6' fill='#ff5f57'/><circle cx='42' cy='17' r='6' fill='#febc2e'/><circle cx='62' cy='17' r='6' fill='#28c840'/>\
             <text x='{}' y='22' fill='#7d8494' font-size='13' text-anchor='middle'>disksight</text>",
            bar - 12.0,
            w / 2.0
        );
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let c = &buf[(x, y)];
                let rev = c.modifier.contains(Modifier::REVERSED);
                let (fg, bg) = if rev { (c.bg, c.fg) } else { (c.fg, c.bg) };
                let (px, py) = (pad + x as f32 * cw, bar + pad + y as f32 * ch);
                let bgc = hex(bg);
                if bgc != bg0 {
                    s.push_str(&format!("<rect x='{px}' y='{py}' width='{}' height='{ch}' fill='{bgc}'/>", cw + 0.4));
                }
                let sym = c.symbol();
                if sym.trim().is_empty() {
                    continue;
                }
                // Block elements as rectangles: glyphs leave seams between cells.
                let part = match sym {
                    "█" => Some(1.0),
                    "▉" => Some(0.875),
                    "▊" => Some(0.75),
                    "▋" => Some(0.625),
                    "▌" => Some(0.5),
                    "▍" => Some(0.375),
                    "▎" => Some(0.25),
                    "▏" => Some(0.125),
                    _ => None,
                };
                if let Some(frac) = part {
                    let extra = if frac == 1.0 { 0.4 } else { 0.0 };
                    s.push_str(&format!("<rect x='{px}' y='{py}' width='{}' height='{ch}' fill='{}'/>", cw * frac + extra, hex(fg)));
                    continue;
                }
                let sym = sym.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                let weight = if c.modifier.contains(Modifier::BOLD) { " font-weight='bold'" } else { "" };
                s.push_str(&format!("<text x='{px}' y='{}' fill='{}'{weight}>{sym}</text>", py + ch * 0.75, hex(fg)));
            }
        }
        s.push_str("</svg>");
        s
    }
}
