use super::*;
use std::{
    fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Child, Stdio},
    thread::sleep,
    time::Duration,
};

/// The emulator that QEMU uses too, if this computer has it.
struct Emulator {
    place: PathBuf,
    process: Child,
    way: UnixStream,
}

impl Emulator {
    fn new(name: &str) -> Option<Self> {
        let name = format!("minux-tpm-{}-{name}", std::process::id());
        let place = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&place);
        fs::create_dir(&place).unwrap();
        let (process, way) = Self::turn_on(&place)?;
        let mut this = Self {
            place,
            process,
            way,
        };
        start(&mut this).unwrap();
        Some(this)
    }

    fn turn_on(place: &std::path::Path) -> Option<(Child, UnixStream)> {
        let socket = place.join("socket");
        let _ = fs::remove_file(&socket);
        let process = std::process::Command::new("swtpm")
            .args(["socket", "--tpm2", "--flags", "not-need-init"])
            .arg("--tpmstate")
            .arg(format!("dir={}", place.display()))
            .arg("--server")
            .arg(format!("type=unixio,path={}", socket.display()))
            .stderr(Stdio::null())
            .spawn();
        let Ok(process) = process else {
            println!("this computer has no swtpm");
            return None;
        };
        loop {
            if let Ok(way) = UnixStream::connect(&socket) {
                return Some((process, way));
            }
            sleep(Duration::from_millis(10));
        }
    }

    /// Like pulling the plug.
    fn restart(&mut self) {
        self.process.kill().unwrap();
        self.process.wait().unwrap();
        (self.process, self.way) = Self::turn_on(&self.place).unwrap();
        start(self).unwrap();
    }
}

impl Drop for Emulator {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = fs::remove_dir_all(&self.place);
    }
}

impl Chip for Emulator {
    fn run(&mut self, command: &[u8], answer: &mut [u8; MAX]) -> Result<usize, Problem> {
        self.way.write_all(command).unwrap();
        Ok(self.way.read(answer).unwrap())
    }

    fn wait(&mut self) {
        sleep(Duration::from_millis(1));
    }
}

fn random(to: &mut [u8]) -> Result<(), Problem> {
    let mut file = fs::File::open("/dev/urandom").unwrap();
    file.read_exact(to).map_err(|_| Problem::NotRandom)
}

fn secret(byte: u8) -> Secret {
    Secret::new([byte; SECRET])
}

#[test]
fn keeps_secrets() {
    let Some(mut chip) = Emulator::new("keeps") else {
        return;
    };
    let first = keep(&mut chip, &secret(1), &secret(2), &mut random).unwrap();
    let second = keep(&mut chip, &secret(3), &secret(4), &mut random).unwrap();
    for _ in 0..2 {
        assert_eq!(get(&mut chip, first, &secret(1)), Ok(secret(2)));
        assert_eq!(get(&mut chip, second, &secret(3)), Ok(secret(4)));
        let wrong = get(&mut chip, first, &secret(3));
        assert_eq!(wrong, Err(Problem::WrongAnswer));
        chip.restart();
    }
    forget(&mut chip, first).unwrap();
    assert_eq!(get(&mut chip, first, &secret(1)), Err(Problem::Missing));
    assert_eq!(forget(&mut chip, first), Err(Problem::Missing));
    assert_eq!(get(&mut chip, second, &secret(3)), Ok(secret(4)));
    // Not something that belongs to others.
    assert_eq!(forget(&mut chip, 0x0100_0000), Err(Problem::Missing));
}

#[test]
fn has_room_for_all_users() {
    let Some(mut chip) = Emulator::new("room") else {
        return;
    };
    // Each has two for a moment when their password changes.
    for i in 0..33 {
        keep(&mut chip, &secret(i + 1), &secret(i + 1), &mut random).unwrap();
    }
}

#[test]
fn a_restart_does_not_forget_wrong_answers() {
    let Some(mut chip) = Emulator::new("wrong") else {
        return;
    };
    let place = keep(&mut chip, &secret(1), &secret(2), &mut random).unwrap();
    // That alone costs nothing.
    for _ in 0..TRIES + 2 {
        assert_eq!(get(&mut chip, place, &secret(1)), Ok(secret(2)));
        chip.restart();
    }
    for i in 0..TRIES {
        assert_eq!(wrong_answers(&mut chip), Ok((i, TRIES)));
        let wrong = get(&mut chip, place, &secret(9));
        assert_eq!(wrong, Err(Problem::WrongAnswer), "{i}");
        if i % 5 == 0 {
            chip.restart();
        }
    }
    for _ in 0..2 {
        // Not even the right one.
        let right = get(&mut chip, place, &secret(1));
        assert_eq!(right, Err(Problem::LockedOut));
        assert_eq!(wrong_answers(&mut chip), Ok((TRIES, TRIES)));
        chip.restart();
    }
    // Someone new still gets a secret. Until the lock ends, it stays in there like the others.
    let new = keep(&mut chip, &secret(3), &secret(4), &mut random).unwrap();
    assert_eq!(get(&mut chip, new, &secret(3)), Err(Problem::LockedOut));
    forget(&mut chip, new).unwrap();
    // Nobody can start the count again.
    let reset = Command::new(0x139).u32(handle::LOCKOUT).password(&[]);
    assert!(run(&mut chip, reset).is_err());
}

/// Says the same whatever it's asked.
struct Broken(Vec<u8>);

impl Chip for Broken {
    fn run(&mut self, _: &[u8], answer: &mut [u8; MAX]) -> Result<usize, Problem> {
        answer[..self.0.len()].copy_from_slice(&self.0);
        Ok(self.0.len())
    }

    fn wait(&mut self) {}
}

#[test]
fn nonsense_is_an_error() {
    let fine = [0x80, 2, 0, 0, 0, 10, 0, 0, 0, 0];
    let busy = [0x80, 1, 0, 0, 0, 10, 0, 0, 9, 0x22];
    let mut long = vec![0x80, 2, 0, 0, 0, 20, 0, 0, 0, 0];
    long.extend([0, 0, 0, 2, 0xff, 0xff, 1, 1, 1, 1]);
    for answer in [&[][..], &fine[..9], &fine, &busy, &long] {
        let mut chip = Broken(answer.to_vec());
        let found = get(&mut chip, PLACES, &secret(1));
        assert_eq!(found, Err(Problem::Broken), "{answer:?}");
        assert!(keep(&mut chip, &secret(1), &secret(1), &mut random).is_err());
    }
}
