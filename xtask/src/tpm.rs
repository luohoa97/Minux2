//! A TPM for the virtual machine, which swtpm emulates.
//!
//! It isn't safe from anyone on this computer: what it keeps is in a directory next to the disk.
//! It's there so that Minux works as on a computer with a real one.

use crate::{Result, qemu_has};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

const NOTE: &str = "\
This is the memory of the emulated TPM that belongs to the disk next to it. Without it, no
password opens the encrypted homes on that disk, only their recovery keys. So keep the two
together: copy both, or delete both.
";

/// Runs until this is dropped.
pub struct Tpm {
    process: Child,
    socket: PathBuf,
}

/// Where the TPM for a disk keeps what it knows.
pub fn directory(disk: &Path) -> PathBuf {
    disk.with_extension("tpm")
}

/// Whether this computer can emulate one.
pub fn is_there() -> bool {
    let swtpm = Command::new("swtpm")
        .args(["socket", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    swtpm.is_ok() && qemu_has("-device", "\"tpm-crb\"")
}

impl Tpm {
    pub fn add(qemu: &mut Command, disk: &Path, socket: PathBuf) -> Result<Self> {
        let directory = directory(disk);
        fs::create_dir_all(&directory)?;
        fs::write(directory.join("README"), NOTE)?;
        let _ = fs::remove_file(&socket);
        let process = Command::new("swtpm")
            .args(["socket", "--tpm2", "--terminate", "--tpmstate"])
            .arg(format!("dir={}", directory.display()))
            .arg("--ctrl")
            .arg(format!("type=unixio,path={}", socket.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| format!("swtpm: {e}"))?;
        let mut tpm = Self { process, socket };
        tpm.wait_until_ready()?;
        qemu.arg("-chardev")
            .arg(format!("socket,id=tpm,path={}", tpm.socket.display()))
            .args(["-tpmdev", "emulator,id=tpm0,chardev=tpm"])
            .args(["-device", "tpm-crb,tpmdev=tpm0"]);
        Ok(tpm)
    }

    fn wait_until_ready(&mut self) -> Result<()> {
        for _ in 0..500 {
            if self.socket.exists() {
                return Ok(());
            }
            if let Some(status) = self.process.try_wait()? {
                return Err(format!("swtpm ended with {status}").into());
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err("swtpm didn't start".into())
    }
}

impl Drop for Tpm {
    fn drop(&mut self) {
        // It ends by itself after QEMU, unless that never started. It saves every change before
        // it answers, so nothing is lost here.
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = fs::remove_file(&self.socket);
    }
}

/// Forgets everything that the TPM for this disk knows.
pub fn remove(disk: &Path) -> io::Result<()> {
    match fs::remove_dir_all(directory(disk)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}
