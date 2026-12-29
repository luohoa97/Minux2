//! The driver for the second serial port. It reaches the port only through the
//! capabilities that init grants.

#![no_std]
#![no_main]

use abi::{Error, FRAME_SIZE, kind, rights};
use rt::{
    Message, Notification, Received,
    loader::read_shared,
    object::{acknowledge, bind, copy, delete, make, port_read, port_write},
    serial::{OK, REFUSED, WRITE, WRITE_SHARED},
    service::{self, CALLS, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const PORTS: u64 = EXTRAS;
const INTERRUPT: u64 = EXTRAS + 1;
const SPACE: u64 = EXTRAS + 2;
const MEMORY: u64 = EXTRAS + 3;

const BASE: u16 = 0x2f8;
const DATA: u16 = BASE;
const INTERRUPT_ENABLE: u16 = BASE + 1;
const INTERRUPT_ID: u16 = BASE + 2;
const FIFO_CONTROL: u16 = BASE + 2;
const LINE_CONTROL: u16 = BASE + 3;
const MODEM_CONTROL: u16 = BASE + 4;
const LINE_STATUS: u16 = BASE + 5;

const TRANSMIT_EMPTY: u8 = 1 << 5;
/// The transmit buffer holds this many bytes.
const FIFO: usize = 16;

struct Port {
    interrupts: Notification,
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run() -> Result<(), Error> {
    let port = Port::set_up()?;
    let mut buffer = [0; FRAME_SIZE as usize];
    service::ready()?;
    let mut next = CALLS.recv_with(true)?;
    loop {
        let label = match text(&next, &mut buffer) {
            Some(text) => {
                port.write(text)?;
                OK
            }
            None => REFUSED,
        };
        if let Some(handle) = next.capability {
            delete(handle)?;
        }
        let reply = Message {
            label,
            ..Message::default()
        };
        let extra = rt::Extra {
            send: None,
            accept: true,
        };
        next = CALLS.reply_recv_with(reply, extra)?;
    }
}

/// Copies the text of a request to the buffer.
fn text<'a>(request: &Received, buffer: &'a mut [u8]) -> Option<&'a [u8]> {
    let Message { label, words } = request.message;
    let length = match label & 0xffff_ffff {
        WRITE => {
            for (bytes, word) in buffer.as_chunks_mut::<8>().0.iter_mut().zip(words) {
                *bytes = word.to_le_bytes();
            }
            let length = (label >> 32) as usize;
            (length <= rt::serial::SHORT).then_some(length)?
        }
        WRITE_SHARED => {
            let length = usize::try_from(words[0]).ok()?;
            let copy = buffer.get_mut(..length)?;
            read_shared(SPACE, request.capability?, copy).ok()?;
            length
        }
        _ => return None,
    };
    Some(&buffer[..length])
}

impl Port {
    fn set_up() -> Result<Self, Error> {
        let notification = make(MEMORY, kind::NOTIFICATION)?;
        port_write(PORTS, INTERRUPT_ENABLE, 0)?;
        port_write(PORTS, LINE_CONTROL, 0x80)?; // next two set the speed
        port_write(PORTS, DATA, 1)?; // 115200 baud
        port_write(PORTS, INTERRUPT_ENABLE, 0)?;
        port_write(PORTS, LINE_CONTROL, 0x03)?; // 8 bits, no parity, 1 stop bit
        port_write(PORTS, FIFO_CONTROL, 0x07)?; // on and empty
        port_write(PORTS, MODEM_CONTROL, 0x0b)?; // ready, interrupts connected
        bind(INTERRUPT, copy(notification, rights::SEND, 1)?)?;
        Ok(Self {
            interrupts: Notification(notification),
        })
    }

    fn write(&self, text: &[u8]) -> Result<(), Error> {
        for chunk in text.chunks(FIFO) {
            self.wait_until_empty()?;
            for &byte in chunk {
                port_write(PORTS, DATA, byte)?;
            }
        }
        Ok(())
    }

    /// Sleeps until the port asks for more.
    fn wait_until_empty(&self) -> Result<(), Error> {
        while port_read(PORTS, LINE_STATUS)? & TRANSMIT_EMPTY == 0 {
            port_write(PORTS, INTERRUPT_ENABLE, 1 << 1)?;
            self.interrupts.wait()?;
            port_read(PORTS, INTERRUPT_ID)?; // tells the port it was seen
            port_write(PORTS, INTERRUPT_ENABLE, 0)?;
            acknowledge(INTERRUPT)?;
        }
        Ok(())
    }
}
