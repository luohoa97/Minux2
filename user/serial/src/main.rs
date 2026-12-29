//! The driver for the second serial port. Programs can print to it, and a shell can
//! use it as its terminal. It reaches the port only through the
//! capabilities that init grants.

#![no_std]
#![no_main]

use abi::{Error, FRAME_SIZE, kind, rights};
use rt::{
    Event, Extra, Notification,
    object::{acknowledge, bind, copy, make, port_read, port_write},
    service::{self, CALLS, EXTRAS},
    terminal::{Answer, Input, message, reply_and_forget},
    text::{self, OK, REFUSED},
};

rt::entry!(main);

/// What init's service list grants.
const PORTS: u64 = EXTRAS;
const INTERRUPT: u64 = EXTRAS + 1;
const SPACE: u64 = EXTRAS + 2;
const MEMORY: u64 = EXTRAS + 3;
/// Only for shells, which share the port with their programs.
const OWN_ENDPOINT: u64 = EXTRAS + 4;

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

/// Something was received.
const RECEIVED: u8 = 1 << 0;
const NO_INTERRUPT: u8 = 1 << 0;

const RECEIVE_INTERRUPTS: u8 = 1 << 0;
const TRANSMIT_INTERRUPTS: u8 = 1 << 1;

/// Nobody can say how large the terminal at the other end is, so this is what they
/// always were.
const SIZE: [u64; 4] = [80, 24, 0, 0];

struct Port {
    interrupts: Notification,
    /// What the other end sent.
    input: Input,
    /// The last byte that went out.
    last: u8,
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run() -> Result<(), Error> {
    let mut port = Port::set_up()?;
    let mut buffer = [0; FRAME_SIZE as usize];
    service::ready()?;
    loop {
        // Also after each interrupt, because the next one only comes for something
        // new.
        port.receive()?;
        let request = match CALLS.recv_or_wait(true, port.interrupts, None)? {
            Event::Call(request) => request,
            Event::Bits(_) => {
                port.handle_interrupt()?;
                continue;
            }
        };
        let (reply, extra) = match port.input.answer(&request, OWN_ENDPOINT) {
            Answer::Reply(message, extra) => (message, extra),
            Answer::Size => (message(OK, SIZE), Extra::default()),
            // There is nothing to close, and the next shell can go on here.
            Answer::End => (message(OK, [0; 4]), Extra::default()),
            Answer::Other => {
                let label = match text::take(SPACE, &request, &mut buffer) {
                    Some(text) => {
                        port.write(text)?;
                        OK
                    }
                    None => REFUSED,
                };
                (message(label, [0; 4]), Extra::default())
            }
        };
        reply_and_forget(reply, extra)?;
    }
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
        port_write(PORTS, INTERRUPT_ENABLE, RECEIVE_INTERRUPTS)?;
        Ok(Self {
            interrupts: Notification(notification),
            input: Input::new(),
            last: 0,
        })
    }

    /// Takes everything that came in.
    fn receive(&mut self) -> Result<(), Error> {
        while port_read(PORTS, LINE_STATUS)? & RECEIVED != 0 {
            let byte = port_read(PORTS, DATA)?;
            self.input.push(&[byte]);
        }
        Ok(())
    }

    fn handle_interrupt(&mut self) -> Result<(), Error> {
        // The line must go down, or the next interrupt can't raise it.
        while port_read(PORTS, INTERRUPT_ID)? & NO_INTERRUPT == 0 {
            self.receive()?;
        }
        acknowledge(INTERRUPT)
    }

    fn write(&mut self, text: &[u8]) -> Result<(), Error> {
        for line in text.split_inclusive(|byte| *byte == b'\n') {
            let (line, end) = match line.strip_suffix(b"\n") {
                Some(line) => (line, true),
                None => (line, false),
            };
            self.send(line)?;
            if end {
                // Terminals only go down with a line feed, and not to the left.
                let end: &[u8] = if self.last == b'\r' { b"\n" } else { b"\r\n" };
                self.send(end)?;
            }
        }
        Ok(())
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), Error> {
        for chunk in bytes.chunks(FIFO) {
            self.wait_until_empty()?;
            for &byte in chunk {
                port_write(PORTS, DATA, byte)?;
            }
        }
        self.last = bytes.last().copied().unwrap_or(self.last);
        Ok(())
    }

    /// Sleeps until the port asks for more.
    fn wait_until_empty(&mut self) -> Result<(), Error> {
        while port_read(PORTS, LINE_STATUS)? & TRANSMIT_EMPTY == 0 {
            let both = RECEIVE_INTERRUPTS | TRANSMIT_INTERRUPTS;
            port_write(PORTS, INTERRUPT_ENABLE, both)?;
            self.interrupts.wait()?;
            port_write(PORTS, INTERRUPT_ENABLE, RECEIVE_INTERRUPTS)?;
            self.handle_interrupt()?;
            self.receive()?;
        }
        Ok(())
    }
}
