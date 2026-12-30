use super::*;
use std::{format, fs, path::PathBuf, process::Command, string::String, vec};

/// A container in memory. It can stop after some number of writes.
#[derive(Clone)]
struct Fake {
    data: Vec<u8>,
    writes: usize,
    limit: usize,
}

impl Fake {
    fn new(size: u64) -> Self {
        Self {
            data: vec![0; size as usize],
            writes: 0,
            limit: usize::MAX,
        }
    }
}

impl Storage for Fake {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure> {
        let from = self.data.get(at as usize..).and_then(|d| d.get(..to.len()));
        to.copy_from_slice(from.ok_or(Failure::Broken)?);
        Ok(())
    }

    /// Stops between two sectors, too.
    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure> {
        for (i, sector) in from.chunks(BLOCK).enumerate() {
            if self.writes == self.limit {
                return Err(Failure::Broken);
            }
            self.writes += 1;
            self.data[at as usize + i * BLOCK..][..sector.len()].copy_from_slice(sector);
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Failure> {
        Ok(())
    }
}

fn random(to: &mut [u8]) -> Result<(), Problem> {
    use std::io::Read;
    let mut file = fs::File::open("/dev/urandom").unwrap();
    file.read_exact(to).map_err(|_| Problem::NotRandom)
}

const SIZE: u64 = CONTENTS + (1 << 20);

fn new(password: &[u8]) -> (Fake, Key) {
    let mut disk = Fake::new(SIZE);
    let key = create(&mut disk, password, Cost::NONE, None, &mut random).unwrap();
    (disk, key)
}

#[test]
fn only_the_password_unlocks() {
    let (mut disk, key) = new(b"secret");
    assert_eq!(unlock(&mut disk, b"secret", None).unwrap(), key);
    for wrong in [&b""[..], b"Secret", b"secret ", b"secret\0"] {
        assert_eq!(unlock(&mut disk, wrong, None), Err(Problem::WrongPassword));
    }
    // Nor is the key or the password in there as it is.
    assert!(!disk.data.windows(8).any(|part| part == &key[..8]));
    assert!(!disk.data.windows(6).any(|part| part == b"secret"));
    let (_, other) = new(b"secret");
    assert_ne!(key, other);
}

#[test]
fn contents_come_back() {
    let (mut disk, key) = new(b"a");
    let contents = open(&mut disk, &key).unwrap();
    let text = [7; BLOCK];
    let (mut first, mut second) = (text, text);
    contents.encrypt(0, &mut first);
    contents.encrypt(1, &mut second);
    assert!(first != text && first != second);
    contents.decrypt(1, &mut second);
    assert_eq!(second, text);
    let (_, other) = new(b"a");
    assert!(open(&mut disk, &other).is_err());
}

#[test]
fn a_new_password_replaces_the_old_one() {
    let (mut disk, key) = new(b"one");
    let mut old = b"one".to_vec();
    for i in 0..20 {
        let next = format!("password {i}").into_bytes();
        let wrong = change_password(&mut disk, b"no", b"x", Cost::NONE, None, &mut random);
        assert_eq!(wrong, Err(Problem::WrongPassword));
        change_password(&mut disk, &old, &next, Cost::NONE, None, &mut random).unwrap();
        assert_eq!(unlock(&mut disk, &old, None), Err(Problem::WrongPassword));
        assert_eq!(unlock(&mut disk, &next, None).unwrap(), key);
        old = next;
    }
}

#[test]
fn a_change_can_stop_anywhere() {
    let (disk, key) = new(b"old");
    let mut whole = disk.clone();
    let start = whole.writes;
    change_password(&mut whole, b"old", b"new", Cost::NONE, None, &mut random).unwrap();
    let (mut before, mut after) = (0, 0);
    for limit in start..whole.writes {
        let mut disk = disk.clone();
        disk.limit = limit;
        assert!(change_password(&mut disk, b"old", b"new", Cost::NONE, None, &mut random).is_err());
        disk.limit = usize::MAX;
        let works = |disk: &mut Fake, password: &[u8]| match unlock(disk, password, None) {
            Ok(found) => found == key,
            Err(problem) => {
                assert_eq!(problem, Problem::WrongPassword);
                false
            }
        };
        let (old, new) = (works(&mut disk, b"old"), works(&mut disk, b"new"));
        assert!(old != new, "after {limit} writes: {old} {new}");
        *if old { &mut before } else { &mut after } += 1;
        // The next change works, and leaves only its own password.
        let current: &[u8] = if old { b"old" } else { b"new" };
        change_password(&mut disk, current, b"third", Cost::NONE, None, &mut random).unwrap();
        assert!(works(&mut disk, b"third") && !works(&mut disk, current));
        assert!(Header::read(&mut disk).unwrap().1);
    }
    assert!(before > 0 && after > 0);
}

#[test]
fn a_destroyed_key_is_gone() {
    let (mut disk, _) = new(b"a");
    let old = disk.data.clone();
    destroy(&mut disk, None, &mut random).unwrap();
    assert_eq!(unlock(&mut disk, b"a", None), Err(Problem::Damaged));
    for (at, (new, old)) in disk.data.chunks(BLOCK).zip(old.chunks(BLOCK)).enumerate() {
        let is_contents = (at * BLOCK) as u64 >= CONTENTS;
        assert_eq!(new == old, is_contents);
    }
}

#[test]
fn damage_is_noticed() {
    let (disk, key) = new(b"a");
    for at in [0, 100, 5000, HEADER, HEADER + 5000] {
        let mut disk = disk.clone();
        disk.data[at] ^= 1;
        assert_eq!(unlock(&mut disk, b"a", None).unwrap(), key, "{at}");
    }
    let mut both = disk.clone();
    both.data[5000] ^= 1;
    both.data[HEADER + 5000] ^= 1;
    assert_eq!(unlock(&mut both, b"a", None), Err(Problem::Damaged));
    assert_eq!(
        unlock(&mut Fake::new(SIZE), b"a", None),
        Err(Problem::Damaged)
    );
    // Headers that make no sense, but have the right checksum.
    let paths = [
        (
            "/keyslots/0/kdf/memory",
            serde_json::json!(4_000_000_000u32),
        ),
        ("/keyslots/0/kdf/time", serde_json::json!(0)),
        ("/keyslots/0/kdf/salt", serde_json::json!("?")),
        ("/keyslots/0/area/offset", serde_json::json!("99999999999")),
        ("/keyslots", serde_json::json!([])),
        ("/digests", serde_json::json!({})),
    ];
    for (path, value) in paths {
        let mut disk = disk.clone();
        let (mut header, _) = Header::read(&mut disk).unwrap();
        header.replace(path, value);
        header.write(&mut disk, &mut random).unwrap();
        assert!(unlock(&mut disk, b"a", None).is_err(), "{path}");
        let changed = change_password(&mut disk, b"a", b"b", Cost::NONE, None, &mut random);
        assert!(changed.is_err(), "{path}");
    }
}

/// Forgets everything if it's dropped.
#[derive(Default)]
struct Safe {
    kept: Vec<(Secret, Secret)>,
    asked: usize,
}

impl Keeper for Safe {
    fn keep(&mut self, answer: &Secret, secret: &Secret) -> Result<u32, Problem> {
        self.kept.push((answer.clone(), secret.clone()));
        Ok(self.kept.len() as u32 - 1)
    }

    fn get(&mut self, place: u32, answer: &Secret) -> Result<Secret, Problem> {
        self.asked += 1;
        match self.kept.get(place as usize) {
            Some((_, secret)) if secret[..] == [0; SECRET] => Err(Problem::NoKeeper),
            Some((right, secret)) if right == answer => Ok(secret.clone()),
            Some(_) => Err(Problem::WrongPassword),
            None => Err(Problem::NoKeeper),
        }
    }

    fn forget(&mut self, place: u32) -> Result<(), Problem> {
        self.kept[place as usize].1.fill(0);
        Ok(())
    }
}

const RECOVERY: &[u8] = b"0123-4567-89ab-cdef-0123-4567-89ab-cdef";

fn help(keeper: &mut Safe) -> Option<Help<'_>> {
    Some(Help {
        keeper: Some(keeper),
        recovery: RECOVERY,
    })
}

fn kept(password: &[u8]) -> (Fake, Key, Safe) {
    let (mut disk, mut safe) = (Fake::new(SIZE), Safe::default());
    let key = create(
        &mut disk,
        password,
        Cost::NONE,
        help(&mut safe),
        &mut random,
    )
    .unwrap();
    (disk, key, safe)
}

#[test]
fn a_keeper_and_the_password_are_both_needed() {
    let (mut disk, key, mut safe) = kept(b"a");
    assert_eq!(unlock(&mut disk, b"a", Some(&mut safe)).unwrap(), key);
    let wrong = unlock(&mut disk, b"b", Some(&mut safe));
    assert_eq!(wrong, Err(Problem::WrongPassword));
    assert_eq!(unlock(&mut disk, b"a", None), Err(Problem::NoKeeper));
    let other = unlock(&mut disk, b"a", Some(&mut Safe::default()));
    assert_eq!(other, Err(Problem::NoKeeper));
    // What the keeper has opens nothing by itself.
    for (answer, secret) in safe.kept.clone() {
        for stolen in [&answer[..], &secret[..]] {
            assert!(unlock(&mut disk, stolen, None).is_err());
            assert!(unlock(&mut disk, stolen, Some(&mut safe)).is_err());
        }
    }
    // A keeper that gives its secret to anyone still doesn't say whether the password is right.
    struct Open(Secret);
    impl Keeper for Open {
        fn keep(&mut self, _: &Secret, _: &Secret) -> Result<u32, Problem> {
            Err(Problem::Broken)
        }
        fn get(&mut self, _: u32, _: &Secret) -> Result<Secret, Problem> {
            Ok(self.0.clone())
        }
        fn forget(&mut self, _: u32) -> Result<(), Problem> {
            Ok(())
        }
    }
    let mut open = Open(safe.kept[0].1.clone());
    let wrong = unlock(&mut disk, b"b", Some(&mut open));
    assert_eq!(wrong, Err(Problem::WrongPassword));
    assert_eq!(unlock(&mut disk, b"a", Some(&mut open)).unwrap(), key);
}

#[test]
fn recovery_works_without_the_keeper() {
    let (mut disk, key, mut safe) = kept(b"a");
    assert_eq!(unlock(&mut disk, RECOVERY, None).unwrap(), key);
    // The keeper never counts it as a wrong password.
    assert_eq!(unlock(&mut disk, RECOVERY, Some(&mut safe)).unwrap(), key);
    assert_eq!(safe.asked, 0);
    // With another keeper, it stays the same.
    let mut next = Safe::default();
    let change = help(&mut next);
    let is_new = change_password(&mut disk, RECOVERY, b"b", Cost::NONE, change, &mut random);
    assert_eq!(is_new, Ok(false));
    assert_eq!(unlock(&mut disk, b"b", Some(&mut next)).unwrap(), key);
    assert!(unlock(&mut disk, b"a", Some(&mut safe)).is_err());
    // And without one, the password is enough.
    change_password(&mut disk, RECOVERY, b"c", Cost::NONE, None, &mut random).unwrap();
    assert_eq!(unlock(&mut disk, b"c", None).unwrap(), key);
    assert_eq!(unlock(&mut disk, RECOVERY, None).unwrap(), key);
    assert!(unlock(&mut disk, b"b", Some(&mut next)).is_err());
}

#[test]
fn recovery_can_change() {
    const NEXT: &[u8] = b"fedc-ba98-7654-3210-fedc-ba98-7654-3210";
    let (mut disk, key, mut safe) = kept(b"a");
    let wrong = change_recovery(&mut disk, b"b", NEXT, Some(&mut safe), &mut random);
    assert_eq!(wrong, Err(Problem::WrongPassword));
    change_recovery(&mut disk, b"a", NEXT, Some(&mut safe), &mut random).unwrap();
    assert!(unlock(&mut disk, RECOVERY, None).is_err());
    assert_eq!(unlock(&mut disk, NEXT, None).unwrap(), key);
    assert_eq!(unlock(&mut disk, b"a", Some(&mut safe)).unwrap(), key);
    // One can also replace itself, and there needn't be one before.
    change_recovery(&mut disk, NEXT, RECOVERY, None, &mut random).unwrap();
    assert!(unlock(&mut disk, NEXT, None).is_err());
    let (mut disk, key) = new(b"a");
    change_recovery(&mut disk, b"a", RECOVERY, None, &mut random).unwrap();
    assert_eq!(unlock(&mut disk, RECOVERY, None).unwrap(), key);
    assert_eq!(unlock(&mut disk, b"a", None).unwrap(), key);
}

#[test]
fn recovery_needs_no_keeper() {
    let help = || {
        Some(Help {
            keeper: None,
            recovery: RECOVERY,
        })
    };
    let mut disk = Fake::new(SIZE);
    let key = create(&mut disk, b"a", Cost::NONE, help(), &mut random).unwrap();
    assert_eq!(has_keeper(&mut disk), Ok(false));
    assert_eq!(unlock(&mut disk, b"a", None).unwrap(), key);
    assert_eq!(unlock(&mut disk, RECOVERY, None).unwrap(), key);
    let is_new = change_password(&mut disk, b"a", b"b", Cost::NONE, help(), &mut random);
    assert_eq!(is_new, Ok(false));
    assert!(unlock(&mut disk, b"a", None).is_err());
    assert_eq!(unlock(&mut disk, b"b", None).unwrap(), key);
}

#[test]
fn an_old_container_can_get_a_keeper() {
    let (mut disk, key) = new(b"a");
    let mut safe = Safe::default();
    assert_eq!(has_keeper(&mut disk), Ok(false));
    let is_new = change_password(
        &mut disk,
        b"a",
        b"b",
        Cost::NONE,
        help(&mut safe),
        &mut random,
    );
    assert_eq!(is_new, Ok(true));
    assert_eq!(has_keeper(&mut disk), Ok(true));
    assert_eq!(unlock(&mut disk, b"b", Some(&mut safe)).unwrap(), key);
    assert_eq!(unlock(&mut disk, b"b", None), Err(Problem::NoKeeper));
    assert_eq!(unlock(&mut disk, RECOVERY, None).unwrap(), key);
}

#[test]
fn old_copies_are_worth_nothing() {
    let (mut disk, _, mut safe) = kept(b"a");
    let mut copy = disk.clone();
    let change = help(&mut safe);
    change_password(&mut disk, b"a", b"b", Cost::NONE, change, &mut random).unwrap();
    let old = unlock(&mut copy, b"a", Some(&mut safe));
    assert_eq!(old, Err(Problem::NoKeeper));
    let mut copy = disk.clone();
    destroy(&mut disk, Some(&mut safe), &mut random).unwrap();
    let old = unlock(&mut copy, b"b", Some(&mut safe));
    assert_eq!(old, Err(Problem::NoKeeper));
}

#[test]
fn a_change_with_a_keeper_can_stop_anywhere() {
    let (disk, key, mut safe) = kept(b"old");
    let mut whole = disk.clone();
    let start = whole.writes;
    let change = help(&mut safe);
    change_password(&mut whole, b"old", b"new", Cost::NONE, change, &mut random).unwrap();
    // Each write takes a while here, so only some of them, and all of the last ones.
    let last = whole.writes - 40;
    for limit in (start..last).step_by(50).chain(last..whole.writes) {
        let (mut disk, mut safe) = (disk.clone(), Safe::default());
        kept_again(&mut disk, &key, &mut safe);
        disk.limit = disk.writes + (limit - start);
        let change = help(&mut safe);
        let _ = change_password(&mut disk, b"old", b"new", Cost::NONE, change, &mut random);
        disk.limit = usize::MAX;
        let old = unlock(&mut disk, b"old", Some(&mut safe)).is_ok_and(|found| found == key);
        let new = unlock(&mut disk, b"new", Some(&mut safe)).is_ok_and(|found| found == key);
        assert!(old != new, "after {limit}: {old} {new}");
        assert_eq!(unlock(&mut disk, RECOVERY, None).unwrap(), key);
    }
}

/// The same container with a keeper of its own.
fn kept_again(disk: &mut Fake, key: &Key, safe: &mut Safe) {
    let change = help(safe);
    change_password(disk, RECOVERY, b"old", Cost::NONE, change, &mut random).unwrap();
    assert_eq!(unlock(disk, b"old", Some(safe)).unwrap(), *key);
}

// Linux's own tool, if this computer has it.

fn cryptsetup(arguments: &[&str], input: &str) -> Option<bool> {
    use std::io::Write;
    let mut command = Command::new("cryptsetup");
    command.args(arguments).stdin(std::process::Stdio::piped());
    let mut child = command.spawn().ok()?;
    child.stdin.take()?.write_all(input.as_bytes()).unwrap();
    Some(child.wait().unwrap().success())
}

fn place(name: &str) -> (PathBuf, String) {
    let path = std::env::temp_dir().join(format!("minux-luks-{}-{name}", std::process::id()));
    let text = path.to_str().unwrap().into();
    (path, text)
}

#[test]
fn linux_opens_ours() {
    let (path, text) = place("ours");
    let mut disk = Fake::new(SIZE);
    create(&mut disk, b"secret", Cost::NORMAL, None, &mut random).unwrap();
    change_password(
        &mut disk,
        b"secret",
        b"better",
        Cost::NONE,
        None,
        &mut random,
    )
    .unwrap();
    fs::write(&path, &disk.data).unwrap();
    let test = ["open", "--test-passphrase", "--key-file", "-", &text];
    if let Some(works) = cryptsetup(&test, "better") {
        assert!(works);
        assert_eq!(cryptsetup(&test, "secret"), Some(false));
        // It adds a way to unlock, and ours finds that, and leaves it alone.
        let (new_path, new) = place("password");
        fs::write(&new_path, "from linux").unwrap();
        let cost = ["--pbkdf-memory", "32", "--pbkdf-force-iterations", "4"];
        let add = [
            &["luksAddKey", "-q", "--key-file", "-"][..],
            &cost,
            &[text.as_str(), new.as_str()],
        ];
        assert_eq!(cryptsetup(&add.concat(), "better"), Some(true));
        disk.data = fs::read(&path).unwrap();
        let key = unlock(&mut disk, b"from linux", None).unwrap();
        assert_eq!(unlock(&mut disk, b"better", None).unwrap(), key);
        change_password(&mut disk, b"better", b"best", Cost::NONE, None, &mut random).unwrap();
        assert_eq!(unlock(&mut disk, b"from linux", None).unwrap(), key);
        fs::write(&path, &disk.data).unwrap();
        assert_eq!(cryptsetup(&test, "best"), Some(true));
        assert_eq!(cryptsetup(&test, "from linux"), Some(true));
        fs::remove_file(new_path).unwrap();
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn linux_opens_ours_with_the_recovery_password() {
    let (path, text) = place("kept");
    let (disk, ..) = kept(b"secret");
    fs::write(&path, &disk.data).unwrap();
    let test = ["open", "--test-passphrase", "--key-file", "-", &text];
    if let Some(works) = cryptsetup(&test, str::from_utf8(RECOVERY).unwrap()) {
        assert!(works);
        assert_eq!(cryptsetup(&test, "secret"), Some(false));
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn ours_opens_those_of_linux() {
    let (path, text) = place("theirs");
    fs::write(&path, vec![0; 20 << 20]).unwrap();
    let make = [
        &["luksFormat", "-q", "--type", "luks2", "--key-file", "-"][..],
        &["--cipher", "aes-xts-plain64", "--key-size", "512"],
        &["--sector-size", "4096", "--pbkdf-memory", "1024"],
        &["--pbkdf-force-iterations", "4", &text],
    ];
    if cryptsetup(&make.concat(), "secret").is_some() {
        let mut disk = Fake::new(0);
        disk.data = fs::read(&path).unwrap();
        let key = unlock(&mut disk, b"secret", None).unwrap();
        assert_eq!(
            unlock(&mut disk, b"other", None),
            Err(Problem::WrongPassword)
        );
        assert_eq!(open(&mut disk, &key).unwrap().place(0), 16 << 20);
    }
    fs::remove_file(path).unwrap();
}
