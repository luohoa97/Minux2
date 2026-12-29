//! What programs can ask of the kernel. See the `abi` crate for the interface.

use crate::{
    process::Process,
    serial,
    thread::{self, ExitStatus},
    trap::TrapFrame,
};
use abi::Error;
use kcore::capability::{Capability, LookupError, Object, Rights};

pub fn handle(frame: &mut TrapFrame) {
    let result = match frame.rax {
        abi::EXIT => thread::exit(ExitStatus::Exited(frame.rdi)),
        abi::YIELD => {
            thread::yield_now();
            Ok(())
        }
        abi::LOG => log(frame.rdi, frame.rsi, frame.rdx),
        _ => Err(Error::UnknownSyscall),
    };
    frame.rax = match result {
        Ok(()) => 0,
        Err(error) => error as u64,
    };
}

fn log(handle: u64, address: u64, length: u64) -> Result<(), Error> {
    let mut buffer = [0; abi::MAX_LOG];
    let text = usize::try_from(length)
        .ok()
        .and_then(|length| buffer.get_mut(..length))
        .ok_or(Error::TooLong)?;
    thread::with_process(|process| {
        match find(process, handle, Rights::WRITE)?.object {
            Object::Log => {}
        }
        process.read(address, text).map_err(|_| Error::BadAddress)
    })?;
    serial::write_untrusted(text);
    Ok(())
}

fn find(process: &Process, handle: u64, needed: Rights) -> Result<Capability, Error> {
    process
        .capabilities
        .lookup(handle, needed)
        .map_err(|error| match error {
            LookupError::NoCapability => Error::BadHandle,
            LookupError::MissingRight => Error::MissingRight,
        })
}
