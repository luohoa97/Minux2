use crate::{
    Trust,
    fat::{self, Boot, Cache, MAX_CLUSTERS, Problem, Used},
    menu::{self, Menu},
    recipe::{self, Recipe},
};
use ext2::{BLOCK, Block, Broken, Disk};
use std::{
    borrow::ToOwned,
    boxed::Box,
    format,
    io::{Cursor, Read, Write},
    string::{String, ToString},
    vec,
    vec::Vec,
};

#[test]
fn reads_menus() {
    let hash = [7; 64];
    let entry = |id: &str, title: &str| {
        let files = [
            ("kernel", Some(&hash[..])),
            ("init", None),
            ("version", None),
        ];
        let mut text = String::new();
        let directory = format!("versions/{id}");
        menu::write_entry(&mut text, title, directory, "argument=9", files.into_iter()).unwrap();
        text
    };
    let mut text = String::new();
    menu::write_settings(&mut text, 2, "serial: yes\n").unwrap();
    text += &format!("\n{}\n{}", entry("aa", "A"), entry("bb", "B"));
    let menu = Menu::parse(&text);
    assert_eq!(menu.to_string(), text);
    let ids = |menu: &Menu| {
        let ids = menu.entries().map(|entry| entry.id().to_owned());
        ids.collect::<Vec<_>>()
    };
    assert_eq!(ids(&menu), ["aa", "bb"]);
    assert!(menu.entries().all(|entry| entry.is_known()));
    assert_eq!(menu.entries().nth(1).unwrap().title(), "B");
    // The one from before, or the one that runs if another comes next.
    assert_eq!(menu.previous("aa").unwrap().id(), "bb");
    assert_eq!(menu.previous("bb").unwrap().id(), "bb");
    assert!(menu.previous("cc").is_none());

    // The third is older, but it's the one that runs.
    let (c, d, e) = (entry("cc", "C"), entry("dd", "D"), entry("ee", "E"));
    let mut new = menu;
    new.put_first(Menu::entry(&c), "bb");
    assert_eq!(ids(&new), ["cc", "aa", "bb"]);
    new.put_first(Menu::entry(&d), "bb");
    assert_eq!(ids(&new), ["dd", "cc", "bb"]);
    new.put_first(new.find("bb").unwrap(), "bb");
    assert_eq!(ids(&new), ["bb", "dd", "cc"]);
    new.put_first(Menu::entry(&e), "bb");
    assert!(new.drop_oldest("bb") && !new.drop_oldest("bb"));
    assert_eq!(ids(&new), ["ee", "bb"]);
    let shown = new.to_string();
    assert!(shown.contains("serial: yes") && shown.contains("timeout: 3"));
    assert_eq!(Menu::parse(&shown).to_string(), shown);

    assert!(menu::is_title("Tophat 1 from 2026-12-29 18:00:00"));
    for bad in ["", " ", "a\nb", "a/b", "a#b", "${A}"] {
        assert!(!menu::is_title(bad), "{bad}");
    }
}

#[test]
fn recipes_survive() {
    let file = |byte, size| store::File {
        hash: [byte; 32],
        size,
    };
    let files = [("kernel", file(1, 2)), ("init", file(3, 4))];
    let digest = format!("sha256:{}", "ab".repeat(32));
    let image = ("example.com/a:b", &*digest);
    for trust in [None, Some([5; 32])] {
        let mut text = String::new();
        let signature = "minux version\nrest\n";
        recipe::write(&mut text, "", image, trust, files.into_iter(), signature).unwrap();
        let recipe = Recipe::parse(&text).unwrap();
        assert_eq!((recipe.image, recipe.digest), image);
        assert_eq!((recipe.trust, recipe.signature), (trust, signature));
        assert!(recipe.files().eq(files));
        for (old, new) in [
            ("signature\n", ""),
            ("sha256", "md5"),
            (" 4 ", " x "),
            ("a:b", "a b"),
        ] {
            assert!(Recipe::parse(&text.replace(old, new)).is_none(), "{old}");
        }
    }
    let origin = format!("image {}\ndigest {digest}\n", image.0);
    assert_eq!(recipe::parse_origin(&origin), Some(image));
    let trust = Trust {
        key: [9; 32],
        newest: 77,
    };
    assert_eq!(Trust::parse(&trust.to_string()), Some(trust));
}

/// A disk in memory that loses its power after a number of writes.
#[derive(Clone)]
struct Memory {
    data: Vec<u8>,
    writes_left: usize,
    writes: usize,
}

impl Disk for &mut Memory {
    fn read(&mut self, block: u32, to: &mut Block) -> Result<(), Broken> {
        let at = block as usize * BLOCK;
        to.copy_from_slice(self.data.get(at..at + BLOCK).ok_or(Broken)?);
        Ok(())
    }

    fn write(&mut self, block: u32, from: &Block) -> Result<(), Broken> {
        self.writes_left = self.writes_left.checked_sub(1).ok_or(Broken)?;
        self.writes += 1;
        let at = block as usize * BLOCK;
        self.data[at..at + BLOCK].copy_from_slice(from);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Broken> {
        Ok(())
    }
}

type Volume<'a> = fatfs::FileSystem<Cursor<&'a mut Vec<u8>>>;

fn volume(data: &mut Vec<u8>) -> Volume<'_> {
    fatfs::FileSystem::new(Cursor::new(data), fatfs::FsOptions::new()).unwrap()
}

/// Everything on it, as another implementation sees it.
fn everything(data: &[u8]) -> Vec<(String, Vec<u8>)> {
    fn look(
        directory: fatfs::Dir<Cursor<&mut Vec<u8>>>,
        path: &str,
        all: &mut Vec<(String, Vec<u8>)>,
    ) {
        for entry in directory.iter() {
            let entry = entry.unwrap();
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let path = format!("{path}/{name}");
            if entry.is_dir() {
                look(entry.to_dir(), &path, all);
            } else {
                let mut contents = Vec::new();
                entry.to_file().read_to_end(&mut contents).unwrap();
                all.push((path, contents));
            }
        }
    }
    let mut data = data.to_vec();
    let mut all = Vec::new();
    look(volume(&mut data).root_dir(), "", &mut all);
    all.sort();
    all
}

fn partition() -> Memory {
    let mut data = vec![0; 40 << 20];
    let options = fatfs::FormatVolumeOptions::new()
        .fat_type(fatfs::FatType::Fat32)
        .bytes_per_cluster(512);
    fatfs::format_volume(Cursor::new(&mut data), options).unwrap();
    let disk = volume(&mut data);
    let root = disk.root_dir();
    for (name, text) in [("limine.conf", "old menu"), ("trust", "old trust")] {
        root.create_file(name)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
    root.create_file("limine-bios.sys")
        .unwrap()
        .write_all(&[1; 3000])
        .unwrap();
    let old = root
        .create_dir("versions")
        .unwrap()
        .create_dir("aa")
        .unwrap();
    old.create_file("kernel")
        .unwrap()
        .write_all(&[2; 5000])
        .unwrap();
    drop((old, root));
    drop(disk);
    Memory {
        data,
        writes_left: usize::MAX,
        writes: 0,
    }
}

/// Adds a version beside the one that is there.
fn update(disk: &mut Memory, kernel: &[u8]) -> Result<(), Problem> {
    let (mut cache, mut used) = (Box::new(Cache::EMPTY), Box::new([0u8; MAX_CLUSTERS / 8]));
    let mut contents = Box::new(fat::Contents::EMPTY);
    contents.clear();
    let mut boot = Boot::open(disk, &mut cache)?;
    boot.note_used(&mut used)?;
    let root = boot.root();
    let versions = boot.find(root, "versions")?.ok_or(Problem::Damaged)?;
    let old = boot.find(versions, "aa")?.ok_or(Problem::Damaged)?;
    let file = |boot: &mut Boot<_>, used: &mut Used, from: &[u8]| {
        boot.write(used, from.len() as u32, false, |at, to| {
            to.copy_from_slice(&from[at..][..to.len()]);
            Ok::<_, Problem>(())
        })
    };
    let kernel = file(&mut boot, &mut used, kernel)?;
    let empty = file(&mut boot, &mut used, b"")?;
    let menu = file(&mut boot, &mut used, b"new menu, which is longer")?;
    let trust = file(&mut boot, &mut used, b"new trust")?;
    contents.add("kernel", kernel)?;
    contents.add("a-long-name.With_everything-0123456789", empty)?;
    let new = boot.write_directory(&mut used, &mut contents, versions)?;
    contents.clear();
    contents.add("bb", new)?;
    contents.add("aa", old)?;
    let versions = boot.write_directory(&mut used, &mut contents, root)?;
    boot.switch(&[
        ("limine.conf", menu),
        ("trust", trust),
        ("versions", versions),
    ])?;
    boot.tidy(&mut used, versions)
}

#[test]
fn changes_the_boot_partition() {
    let mut disk = partition();
    let before = everything(&disk.data);
    let kernel: Vec<_> = (0..20_000u32).map(|i| i as u8).collect();
    let mut changed = disk.clone();
    update(&mut changed, &kernel).unwrap();
    let after = everything(&changed.data);
    let expected: Vec<(String, Vec<u8>)> = vec![
        ("/limine-bios.sys".into(), vec![1; 3000]),
        ("/limine.conf".into(), b"new menu, which is longer".into()),
        ("/trust".into(), b"new trust".into()),
        ("/versions/aa/kernel".into(), vec![2; 5000]),
        (
            "/versions/bb/a-long-name.With_everything-0123456789".into(),
            Vec::new(),
        ),
        ("/versions/bb/kernel".into(), kernel.clone()),
    ];
    assert_eq!(after, expected);

    // Whenever the power goes, it's all from before or all new, and the next try works.
    let count = changed.writes;
    assert!(count > 5);
    let mut was_new = false;
    for writes in 0..count {
        let mut cut = Memory {
            writes_left: writes,
            ..disk.clone()
        };
        assert_eq!(update(&mut cut, &kernel), Err(Problem::Broken));
        let found = everything(&cut.data);
        assert!(
            found == before && !was_new || found == after,
            "after {writes} writes"
        );
        was_new |= found == after;
        cut.writes_left = usize::MAX;
        update(&mut cut, &kernel).unwrap();
        assert_eq!(everything(&cut.data), after);
    }

    // What isn't needed any more becomes free again.
    for i in 0..30u8 {
        update(&mut disk, &vec![i; 3 << 20]).unwrap();
    }
    assert_eq!(update(&mut disk, &vec![0; 39 << 20]), Err(Problem::Full));
    assert_eq!(everything(&disk.data).len(), 6);
}

#[test]
fn survives_nonsense_on_the_boot_partition() {
    let good = partition();
    let mut damaged = good.clone();
    damaged.data[510] = 0;
    assert_eq!(update(&mut damaged, b"x"), Err(Problem::Damaged));
    // Anything can happen, but it has to end, and never panic.
    for seed in 0..200usize {
        let mut bad = good.clone();
        for i in 0..40 {
            let at = (seed * 7919 + i * 104_729) % (900 << 10);
            bad.data[at] ^= (seed + i) as u8 | 1;
        }
        let _ = update(&mut bad, b"x");
    }
}
