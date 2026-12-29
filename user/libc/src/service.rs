//! The program's connections to the file services, once it was handed something there.
//! Usually that is only one. An encrypted home has its own.

use crate::{Local, files::Failure, heap};
use rt::{
    Endpoint,
    files::{self, BUFFER_SIZE, Open, Services},
};

/// Where the buffers for file contents go, right behind the heap.
const BUFFER: u64 = heap::END;
/// Where that ends.
pub const BUFFER_END: u64 = BUFFER + Services::ROOM as u64;
const _: () = assert!(BUFFER.is_multiple_of(BUFFER_SIZE as u64));

static SERVICES: Local<Services> = Local::new(Services::NONE);

impl From<files::Failure> for Failure {
    fn from(failure: files::Failure) -> Self {
        match failure {
            files::Failure::NotFound => Self::NotFound,
            files::Failure::Exists => Self::Exists,
            files::Failure::NotDirectory => Self::NotDirectory,
            files::Failure::IsDirectory => Self::IsDirectory,
            files::Failure::NotEmpty => Self::NotEmpty,
            files::Failure::NotAllowed => Self::NotAllowed,
            files::Failure::NoSpace => Self::NoSpace,
            files::Failure::NameTooLong => Self::NameTooLong,
            files::Failure::TooManyOpen => Self::TooManyOpen,
            files::Failure::BadArgument => Self::BadArgument,
            files::Failure::Unreachable | files::Failure::Broken => Self::Broken,
            files::Failure::Elsewhere => Self::Elsewhere,
        }
    }
}

/// Opens a grant, and connects first if this is the first one from its service.
pub fn open_grant(grant: Endpoint) -> Result<Open, Failure> {
    SERVICES.with(|services| {
        let (space, memory) = heap::source();
        // SAFETY: only this uses these addresses.
        Ok(unsafe { services.open_grant(grant, space, memory, BUFFER) }?)
    })
}

/// Runs `f` with the connections. It must not use this again.
pub fn with<R>(f: impl FnOnce(&mut Services) -> Result<R, files::Failure>) -> Result<R, Failure> {
    SERVICES.with(|services| Ok(f(services)?))
}

pub fn close(open: Open) {
    // If the service is gone, so is the file.
    let _ = with(|files| files.close(open));
}
