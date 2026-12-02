//! Partition editing tests on disk-image files, cross-checked with
//! `sfdisk --dump` when it is installed.

use super::io;
use super::*;
use std::path::PathBuf;

fn kind(label: &str) -> Kind {
    *KINDS.iter().find(|k| k.label == label).unwrap()
}

fn scratch(name: &str, size: u64) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest");
    std::fs::create_dir_all(&dir).unwrap();
    // Same value for every test, so parallel tests do not race on it.
    unsafe { std::env::set_var("DISKSCOPE_BACKUP_DIR", dir.join("backups")) };
    let p = dir.join(format!("{name}-{}.img", std::process::id()));
    let _ = std::fs::remove_file(&p);
    let f = std::fs::File::create(&p).unwrap();
    f.set_len(size).unwrap(); // sparse
    p
}

/// (start, size, type) per partition from `sfdisk --dump`, or None if
/// sfdisk is not installed.
type Dump = (String, Vec<(u64, u64, String)>);

fn sfdisk(img: &PathBuf) -> Option<Dump> {
    let out = std::process::Command::new("sfdisk").arg("--dump").arg(img).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let label = text
        .lines()
        .find_map(|l| l.strip_prefix("label: "))
        .unwrap_or("none")
        .to_string();
    let field = |l: &str, k: &str| -> Option<String> {
        let i = l.find(&format!("{k}="))? + k.len() + 1;
        Some(l[i..].split(',').next()?.trim().to_string())
    };
    let parts = text
        .lines()
        .filter(|l| l.contains("start="))
        .map(|l| {
            (
                field(l, "start").unwrap().parse().unwrap(),
                field(l, "size").unwrap().parse().unwrap(),
                field(l, "type").unwrap(),
            )
        })
        .collect();
    Some((label, parts))
}

#[test]
fn gpt_create_grow_delete_restore() {
    let img = scratch("gpt", 64 * MIB);
    let mut ed = Editor::open(Target::image(&img).unwrap()).unwrap();
    assert_eq!(ed.original.style, None);
    assert!(ed.original.read_only.is_none());

    ed.push(Op::NewTable(Style::Gpt)).unwrap();
    let f = ed.current.free()[0];
    assert_eq!(f.start, 2048);
    ed.push(Op::Create { start: f.start, sectors: 16 * 2048, kind: kind("EFI System"), name: "EFI".into() })
        .unwrap();
    let f = ed.current.free()[0];
    ed.push(Op::Create { start: f.start, sectors: 8 * 2048, kind: kind("Linux filesystem"), name: "data".into() })
        .unwrap();
    assert_eq!(ed.describe_ops().len(), 3);

    let plan = ed.plan();
    assert!(plan.ok(), "{:?}", plan.blockers);
    let r1 = io::apply(&plan).unwrap();
    assert!(r1.backup.exists());

    if let Some((label, parts)) = sfdisk(&img) {
        assert_eq!(label, "gpt");
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], (2048, 32768, "C12A7328-F81F-11D2-BA4B-00A0C93EC93B".into()));
        assert_eq!(parts[1], (34816, 16384, "0FC63DAF-8483-4772-8E79-3D69D8477DE4".into()));
    }

    // Re-read: same table, then grow #2 to the end and delete #1.
    let mut ed = Editor::open(Target::image(&img).unwrap()).unwrap();
    assert!(io::same(&ed.original, &plan.after));
    assert_eq!(ed.original.entry(2).unwrap().name, "data");
    let max = ed.current.max_end(2).unwrap();
    assert!(ed.push(Op::Grow { number: 2, end: ed.current.entry(2).unwrap().end - 1 }).is_err(), "shrink refused");
    assert!(ed.push(Op::Grow { number: 2, end: max + 1 }).is_err(), "past the end refused");
    ed.push(Op::Grow { number: 2, end: max }).unwrap();
    ed.push(Op::Delete { number: 1 }).unwrap();
    ed.push(Op::Rename { number: 2, name: "bigger".into() }).unwrap();
    let plan2 = ed.plan();
    io::apply(&plan2).unwrap();

    if let Some((_, parts)) = sfdisk(&img) {
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].0, 34816);
        assert_eq!(parts[0].0 + parts[0].1 - 1, max);
    }

    // Restore the backup taken before the very first write: no table.
    let target = Target::image(&img).unwrap();
    let rp = io::restore_plan(&r1.backup, &target).unwrap();
    assert!(rp.ok(), "{:?}", rp.blockers);
    assert_eq!(rp.restored.style, None);
    io::restore(&rp).unwrap();
    assert_eq!(io::read_table(&target).unwrap().style, None);
    if let Some((label, _)) = sfdisk(&img) {
        assert_eq!(label, "none");
    }
    std::fs::remove_file(img).unwrap();
}

#[test]
fn mbr_and_switching_styles() {
    let img = scratch("mbr", 32 * MIB);
    let mut ed = Editor::open(Target::image(&img).unwrap()).unwrap();
    ed.push(Op::NewTable(Style::Mbr)).unwrap();
    for _ in 0..4 {
        let f = ed.current.free()[0];
        ed.push(Op::Create { start: f.start, sectors: 4 * 2048, kind: kind("Linux filesystem"), name: String::new() })
            .unwrap();
    }
    let f = ed.current.free()[0];
    let fifth = Op::Create { start: f.start, sectors: 2048, kind: kind("Linux filesystem"), name: String::new() };
    assert!(ed.push(fifth).is_err(), "MBR has 4 slots");
    assert!(ed.push(Op::Rename { number: 1, name: "x".into() }).is_err(), "no names on MBR");
    assert!(ed.push(Op::SetType { number: 2, kind: kind("EFI System") }).is_ok());
    ed.push(Op::SetBootable { number: 1, on: true }).unwrap();
    io::apply(&ed.plan()).unwrap();

    if let Some((label, parts)) = sfdisk(&img) {
        assert_eq!(label, "dos");
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], (2048, 8192, "83".into()));
        assert_eq!(parts[1].2, "ef");
    }
    let t = io::read_table(&Target::image(&img).unwrap()).unwrap();
    assert!(t.entry(1).unwrap().bootable);

    // MBR → GPT clears the MBR entries and writes a protective MBR.
    let mut ed = Editor::open(Target::image(&img).unwrap()).unwrap();
    ed.push(Op::NewTable(Style::Gpt)).unwrap();
    io::apply(&ed.plan()).unwrap();
    if let Some((label, parts)) = sfdisk(&img) {
        assert_eq!(label, "gpt");
        assert!(parts.is_empty());
    }
    // …and GPT → MBR clears both GPT headers.
    let mut ed = Editor::open(Target::image(&img).unwrap()).unwrap();
    ed.push(Op::NewTable(Style::Mbr)).unwrap();
    io::apply(&ed.plan()).unwrap();
    if let Some((label, _)) = sfdisk(&img) {
        assert_eq!(label, "dos");
    }
    std::fs::remove_file(img).unwrap();
}

#[test]
fn refuses_stale_plans_and_foreign_data() {
    let img = scratch("stale", 16 * MIB);
    let target = Target::image(&img).unwrap();

    let mut a = Editor::open(target.clone()).unwrap();
    a.push(Op::NewTable(Style::Gpt)).unwrap();
    let mut b = Editor::open(target.clone()).unwrap();
    b.push(Op::NewTable(Style::Mbr)).unwrap();
    io::apply(&a.plan()).unwrap();
    let err = io::apply(&b.plan()).unwrap_err();
    assert!(err.contains("changed since it was read"), "{err}");

    // A plan with nothing in it is blocked.
    let c = Editor::open(target.clone()).unwrap();
    assert!(!c.plan().ok());

    // Sector 0 holding non-table data (e.g. a whole-disk filesystem).
    let img2 = scratch("foreign", 8 * MIB);
    std::fs::write(&img2, {
        let mut v = vec![0u8; 8 * MIB as usize];
        v[3..11].copy_from_slice(b"MSWIN4.1");
        v[510] = 0x55;
        v[511] = 0xAA;
        v[446] = 0x29; // invalid boot flag: not an MBR
        v
    })
    .unwrap();
    let mut ed = Editor::open(Target::image(&img2).unwrap()).unwrap();
    assert!(ed.original.read_only.is_some());
    assert!(ed.push(Op::NewTable(Style::Gpt)).is_err());

    std::fs::remove_file(img).unwrap();
    std::fs::remove_file(img2).unwrap();
}

/// The real system disk must always be blocked (no root needed to check).
#[test]
fn system_disk_is_blocked() {
    let Ok(disks) = crate::drives::list() else { return };
    for d in disks.iter().filter(|d| d.is_system) {
        let b = safety::blockers(&Target::disk(d));
        assert!(b.iter().any(|m| m.contains("running operating system")), "{b:?}");
        assert!(b.iter().any(|m| m.contains("mounted")), "{b:?}");
    }
}

#[test]
fn backup_roundtrip_rejects_garbage() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ptest");
    std::fs::create_dir_all(&dir).unwrap();
    let junk = dir.join("junk.ptbak");
    std::fs::write(&junk, b"DSPTBAK1 truncated").unwrap();
    assert!(io::read_backup(&junk).is_err());
    std::fs::remove_file(junk).unwrap();
}

/// Tables written by sfdisk read back the same here.
#[test]
fn reads_sfdisk_tables() {
    for (label, script) in [
        ("gpt", "label: gpt\n,8M,L,\n,4M,U\n"),
        ("dos", "label: dos\n,8M,83,*\n,4M,7\n"),
    ] {
        let img = scratch(&format!("sf-{label}"), 32 * MIB);
        let mut child = match std::process::Command::new("sfdisk")
            .arg("-q")
            .arg(&img)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return, // sfdisk not installed
        };
        use std::io::Write as _;
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        assert!(child.wait().unwrap().success());

        let t = io::read_table(&Target::image(&img).unwrap()).unwrap();
        assert!(t.read_only.is_none(), "{:?}", t.read_only);
        let (_, parts) = sfdisk(&img).unwrap();
        assert_eq!(t.entries.len(), parts.len());
        for (e, (start, size, _)) in t.entries.iter().zip(&parts) {
            assert_eq!((e.start, e.sectors()), (*start, *size));
        }
        if label == "dos" {
            assert_eq!(t.style, Some(Style::Mbr));
            assert!(t.entries[0].bootable);
            assert_eq!(t.entries[1].ptype, PartType::Mbr(0x07));
        } else {
            assert_eq!(t.style, Some(Style::Gpt));
            assert_eq!(t.entries[1].ptype.label(), "EFI System");
        }
        std::fs::remove_file(img).unwrap();
    }
}
