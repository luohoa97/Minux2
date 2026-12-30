//! Turns the computer off and restarts it, with what the firmware's tables say. Only
//! init can do this.

use abi::{Error, FRAME_SIZE, init};
use acpi::{BUTTON, Memory, Power};
use core::ptr;
use rt::{
    clock,
    loader::WINDOW,
    object::{firmware_tables, map_firmware, port_read_16, port_write, port_write_16, unmap},
    sleep,
};

/// How long the firmware may take to hand over, and the computer to turn off, in
/// milliseconds.
const WITHIN: u64 = 1000;

/// The firmware's memory, one page at a time.
struct Firmware;

impl Memory for Firmware {
    fn read(&mut self, mut address: u64, mut to: &mut [u8]) -> Option<()> {
        while !to.is_empty() {
            let offset = address % FRAME_SIZE;
            let length = to.len().min((FRAME_SIZE - offset) as usize);
            let (part, rest) = to.split_at_mut(length);
            // SAFETY: init loads no program right now, so nothing uses the window, and
            // it has page tables. The bytes are inside the page, which goes away again.
            unsafe {
                map_firmware(init::SPACE, init::REGISTERS, WINDOW, address / FRAME_SIZE).ok()?;
                let from = (WINDOW + offset) as *const u8;
                ptr::copy_nonoverlapping(from, part.as_mut_ptr(), length);
                unmap(init::SPACE, WINDOW).ok()?;
            }
            address = address.checked_add(length as u64)?;
            to = rest;
        }
        Some(())
    }
}

/// Finds out how this computer turns off, and starts to listen to its power button. Nothing
/// if it doesn't say.
pub fn find() -> Option<Power> {
    let power = acpi::find(firmware_tables(init::REGISTERS).ok()?, &mut Firmware)?;
    if let Some((happened, counts)) = power.button {
        // What is set gets cleared by writing it back. Nobody listens to the interrupt,
        // because looking now and then is enough for a button.
        port_write_16(init::PORTS, happened, BUTTON).ok()?;
        port_write_16(init::PORTS, counts, BUTTON).ok()?;
    }
    Some(power)
}

/// Which page has the registers of the TPM, if the firmware says that there is one.
pub fn find_tpm() -> Option<u64> {
    let start = firmware_tables(init::REGISTERS).ok()?;
    let address = acpi::find_tpm(start, &mut Firmware)?;
    Some(address / FRAME_SIZE)
}

/// Whether someone pressed the button since the last time.
pub fn was_pressed(power: &Power) -> Result<bool, Error> {
    let Some((happened, _)) = power.button else {
        return Ok(false);
    };
    let pressed = port_read_16(init::PORTS, happened)? & BUTTON != 0;
    if pressed {
        port_write_16(init::PORTS, happened, BUTTON)?;
    }
    Ok(pressed)
}

/// Only returns if it didn't work.
pub fn turn_off(power: &Power) -> Result<(), Error> {
    let read = |port| port_read_16(init::PORTS, port);
    if let (Some(first), Some((port, value))) = (power.control[0], power.enable)
        && !Power::works(read(first)?)
    {
        port_write(init::PORTS, port, value)?;
        let start = clock();
        while !Power::works(read(first)?) && clock() - start < WITHIN {
            sleep(1);
        }
    }
    for (i, port) in power.control.into_iter().enumerate() {
        if let Some(port) = port {
            port_write_16(init::PORTS, port, power.off(i, read(port)?))?;
        }
    }
    sleep(WITHIN);
    Ok(())
}

/// Only returns if it didn't work.
pub fn restart(power: Option<&Power>) -> Result<(), Error> {
    if let Some((port, value)) = power.and_then(|power| power.reset) {
        port_write(init::PORTS, port, value)?;
        sleep(WITHIN);
    }
    // The old way: the keyboard controller has a wire for it.
    port_write(init::PORTS, 0x64, 0xfe)?;
    sleep(WITHIN);
    Ok(())
}
