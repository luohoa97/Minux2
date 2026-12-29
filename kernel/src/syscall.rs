//! What programs can ask of the kernel. See the `abi` crate for the interface.

use crate::{
    ipc,
    process::Process,
    serial,
    thread::{self, ExitStatus},
    trap::TrapFrame,
};
use abi::Error;
use kcore::capability::{LookupError, Object, Rights};

pub fn handle(frame: *mut TrapFrame) {
    // SAFETY: this is the current thread's frame, and it isn't blocked yet.
    let (number, arguments) = unsafe { ((*frame).rax, [(*frame).rdi, (*frame).rsi, (*frame).rdx]) };
    let [handle, address, length] = arguments;
    let result = match number {
        abi::EXIT => thread::exit(ExitStatus::Exited(arguments[0])),
        abi::YIELD => {
            thread::yield_now();
            Ok(())
        }
        abi::LOG => log(handle, address, length),
        abi::CALL => ipc::call(handle),
        abi::RECV => ipc::receive(handle),
        abi::REPLY => ipc::reply(),
        abi::REPLY_RECV => ipc::reply_receive(handle),
        abi::NOTIFY => ipc::notify(handle),
        abi::WAIT => ipc::wait(handle),
        _ => Err(Error::UnknownSyscall),
    };
    let code = result.map_or_else(|error| error as u64, |()| 0);
    // SAFETY: the thread is running again, so nothing else writes to its frame.
    unsafe { (*frame).rax = code };
}

fn log(handle: u64, address: u64, length: u64) -> Result<(), Error> {
    let mut buffer = [0; abi::MAX_LOG];
    let text = usize::try_from(length)
        .ok()
        .and_then(|length| buffer.get_mut(..length))
        .ok_or(Error::TooLong)?;
    thread::with_process(|process: &Process| {
        let capability = process
            .capabilities
            .lookup(handle, Rights::WRITE)
            .map_err(lookup_error)?;
        if capability.object != Object::Log {
            return Err(Error::BadHandle);
        }
        process.read(address, text).map_err(|_| Error::BadAddress)
    })?;
    serial::write_untrusted(text);
    Ok(())
}

pub fn lookup_error(error: LookupError) -> Error {
    match error {
        LookupError::NoCapability => Error::BadHandle,
        LookupError::MissingRight => Error::MissingRight,
    }
}
