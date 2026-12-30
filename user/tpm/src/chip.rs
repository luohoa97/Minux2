//! The registers of a TPM with a Command Response Buffer, as the TCG's "PC Client Platform TPM
//! Profile" describes them. That's what QEMU has, and most computers with a TPM in their CPU.
//! There is an older way with a queue, which this doesn't know.

use abi::{Error, FRAME_SIZE};
use rt::{clock, loader::add_tables, object::map_registers, sleep, tpm::REGISTERS_PAGE};
use tpm_core::{Chip, MAX, Problem};

/// Nothing else here uses addresses like this.
const PLACE: u64 = 0x10_0000_0000;

/// Asks for the chip, which the firmware could be using.
const LOCALITY_CONTROL: u64 = 0x08;
const REQUEST_ACCESS: u32 = 1;
const LOCALITY_STATUS: u64 = 0x0c;
const GRANTED: u32 = 1;
/// Says what kind of registers these are.
const KIND: u64 = 0x30;
const HAS_BUFFER: u32 = 1;

const REQUEST: u64 = 0x40;
const GET_READY: u32 = 1 << 0;
const GO_IDLE: u32 = 1 << 1;
const STATUS: u64 = 0x44;
const FATAL: u32 = 1 << 0;
const CANCEL: u64 = 0x48;
const START: u64 = 0x4c;
const COMMAND_SIZE: u64 = 0x58;
const COMMAND_ADDRESS: u64 = 0x5c;
const ANSWER_SIZE: u64 = 0x64;
const ANSWER_ADDRESS: u64 = 0x68;
/// Where the buffer is in the same page. Commands and answers share it.
const BUFFER: u64 = 0x80;

/// How long the chip may take, in milliseconds. Making keys would take longer, but nothing here
/// does that.
const WITHIN: u64 = 5000;

pub struct Registers(());

impl Registers {
    /// Nothing if there is no TPM, or one that this doesn't know. Call it only once.
    pub fn find(registers: u64, space: u64, memory: u64) -> Result<Option<Self>, Error> {
        let Some(page) = rt::start::variable(REGISTERS_PAGE) else {
            return Ok(None);
        };
        let page: u64 = page.parse().map_err(|_| Error::BadArgument)?;
        add_tables(memory, space, PLACE)?;
        // SAFETY: nothing else uses this address, and nothing unmaps it.
        match unsafe { map_registers(space, registers, PLACE, page) } {
            // The firmware says that it needs this page itself, so the kernel keeps it. That's
            // the same at each boot.
            Err(Error::BadArgument) => return Ok(None),
            mapped => mapped?,
        }
        let this = Self(());
        let is_there = |address, size| {
            let at = u64::from(this.read(address)) % FRAME_SIZE;
            at == BUFFER && this.read(size) as usize >= MAX
        };
        let fits = this.read(KIND) & 0xf == HAS_BUFFER
            && is_there(COMMAND_ADDRESS, COMMAND_SIZE)
            && is_there(ANSWER_ADDRESS, ANSWER_SIZE);
        Ok(fits.then_some(this))
    }

    fn read(&self, at: u64) -> u32 {
        // SAFETY: `find` mapped the page, all places here are in it, and any number is fine.
        unsafe { ((PLACE + at) as *const u32).read_volatile() }
    }

    fn write(&self, at: u64, value: u32) {
        // SAFETY: as in `read`. The chip doesn't use this program's memory.
        unsafe { ((PLACE + at) as *mut u32).write_volatile(value) }
    }

    /// Puts this in the buffer, with zeros up to [`MAX`]. So nothing of what was there before
    /// stays.
    fn fill(&self, bytes: &[u8]) {
        for i in 0..MAX {
            let byte = bytes.get(i).copied().unwrap_or(0);
            // SAFETY: `find` checked that there is so much room.
            unsafe { ((PLACE + BUFFER) as *mut u8).add(i).write_volatile(byte) };
        }
    }

    fn wait_for(&self, is_so: impl Fn(&Self) -> bool) -> Result<(), Problem> {
        let start = clock();
        while !is_so(self) {
            if clock() - start > WITHIN {
                return Err(Problem::Broken);
            }
            sleep(1);
        }
        Ok(())
    }

    fn exchange(&self, command: &[u8], answer: &mut [u8; MAX]) -> Result<usize, Problem> {
        if command.len() > MAX {
            return Err(Problem::Broken);
        }
        self.write(LOCALITY_CONTROL, REQUEST_ACCESS);
        self.wait_for(|this| this.read(LOCALITY_STATUS) & GRANTED != 0)?;
        self.write(REQUEST, GET_READY);
        self.wait_for(|this| this.read(REQUEST) & GET_READY == 0)?;
        self.fill(command);
        self.write(CANCEL, 0);
        self.write(START, 1);
        if let Err(problem) = self.wait_for(|this| this.read(START) == 0) {
            self.write(CANCEL, 1);
            // The buffer belongs to the chip until then.
            self.wait_for(|this| this.read(START) == 0)?;
            self.write(CANCEL, 0);
            return Err(problem);
        }
        if self.read(STATUS) & FATAL != 0 {
            return Err(Problem::Broken);
        }
        for (i, byte) in answer.iter_mut().enumerate() {
            // SAFETY: as in `fill`.
            *byte = unsafe { ((PLACE + BUFFER) as *const u8).add(i).read_volatile() };
        }
        let length = u32::from_be_bytes([answer[2], answer[3], answer[4], answer[5]]) as usize;
        match length <= MAX {
            true => Ok(length),
            false => Err(Problem::Broken),
        }
    }
}

impl Chip for Registers {
    fn run(&mut self, command: &[u8], answer: &mut [u8; MAX]) -> Result<usize, Problem> {
        let result = self.exchange(command, answer);
        if self.read(START) == 0 {
            self.fill(&[]);
        }
        self.write(REQUEST, GO_IDLE);
        self.wait_for(|this| this.read(REQUEST) & GO_IDLE == 0)?;
        result
    }

    fn wait(&mut self) {
        sleep(10);
    }
}
