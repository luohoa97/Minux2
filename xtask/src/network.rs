//! What the virtual machine's network card is connected to.

use crate::Result;
use internet::{Internet, Trouble};
use std::{
    fs,
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    /// There is no card.
    None,
    /// The tiny internet from the `internet` crate.
    Fake,
    /// QEMU's own network, which only has a router.
    Router,
}

/// Ends the fake internet when a test does.
pub struct Connected {
    socket: PathBuf,
    ended: Arc<AtomicBool>,
}

impl Drop for Connected {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Relaxed);
        let _ = fs::remove_file(&self.socket);
    }
}

fn add_card(qemu: &mut Command) {
    // There is nothing to boot from the network, so it needs no firmware.
    qemu.args([
        "-device",
        "virtio-net-pci,netdev=net,disable-legacy=on,romfile=",
    ]);
}

/// Connects to the internet of this computer, as programs on it do.
pub fn add_real(qemu: &mut Command) {
    qemu.args(["-netdev", "user,id=net"]);
    add_card(qemu);
}

impl Wire {
    /// Keep the result while QEMU runs. `socket` must be a short path that nothing uses.
    pub fn connect(self, qemu: &mut Command, socket: &Path) -> Result<Option<Connected>> {
        match self {
            Self::None => Ok(None),
            Self::Router => {
                // Nothing gets out, so the test is the same everywhere.
                qemu.args(["-netdev", "user,id=net,restrict=on"]);
                add_card(qemu);
                Ok(None)
            }
            Self::Fake => {
                let _ = fs::remove_file(socket);
                let listener = UnixListener::bind(socket)?;
                listener.set_nonblocking(true)?;
                let path = socket.display();
                qemu.arg("-netdev").arg(format!(
                    "stream,id=net,server=off,addr.type=unix,addr.path={path}"
                ));
                add_card(qemu);
                let ended = Arc::new(AtomicBool::new(false));
                let connected = Connected {
                    socket: socket.to_owned(),
                    ended: ended.clone(),
                };
                thread::spawn(move || {
                    while !ended.load(Ordering::Relaxed) {
                        if let Ok((stream, _)) = listener.accept() {
                            // It ends with QEMU.
                            let _ = serve(stream);
                            return;
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                });
                Ok(Some(connected))
            }
        }
    }
}

/// Moves packets between QEMU and the fake internet. Each has its length before it.
fn serve(mut stream: UnixStream) -> Result<()> {
    stream.set_nonblocking(false)?;
    let mut input = stream.try_clone()?;
    let (sender, packets) = mpsc::channel();
    thread::spawn(move || {
        let mut next = || {
            let mut length = [0; 4];
            input.read_exact(&mut length)?;
            let mut packet = vec![0; u32::from_be_bytes(length) as usize];
            input.read_exact(&mut packet)?;
            Ok::<_, std::io::Error>(packet)
        };
        while let Ok(packet) = next() {
            if sender.send(packet).is_err() {
                break;
            }
        }
    });
    let mut internet = Internet::new(Trouble::default());
    let start = Instant::now();
    loop {
        match packets.recv_timeout(Duration::from_millis(5)) {
            Ok(packet) => internet.send(packet),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        for packet in packets.try_iter() {
            internet.send(packet);
        }
        internet.poll(start.elapsed().as_millis() as u64);
        while let Some(packet) = internet.receive() {
            stream.write_all(&(packet.len() as u32).to_be_bytes())?;
            stream.write_all(&packet)?;
        }
    }
}
