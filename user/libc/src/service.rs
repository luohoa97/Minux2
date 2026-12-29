//! The program's connection to the file service, once it was handed something there.

use crate::{Local, files::Failure, heap};
use rt::{
    Endpoint,
    files::{self, BUFFER_SIZE, Files, Open},
};

/// Where the buffer for file contents goes, right behind the heap.
const BUFFER: u64 = heap::END;
/// Where that ends.
pub const BUFFER_END: u64 = BUFFER + BUFFER_SIZE as u64;
const _: () = assert!(BUFFER.is_multiple_of(BUFFER_SIZE as u64));

static SERVICE: Local<Option<Files>> = Local::new(None);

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

/// Opens a grant, and connects first if this is the first one.
pub fn open_grant(grant: Endpoint) -> Result<Open, Failure> {
    SERVICE.with(|service| {
        if let Some(files) = service {
            return Ok(files.adopt(grant)?);
        }
        let (space, memory) = heap::source();
        // SAFETY: only this uses these addresses. If it fails, nothing tries again
        // with memory there, since mapping it twice fails too.
        let (files, open) = unsafe { Files::connect(grant, space, memory, BUFFER) }?;
        *service = Some(files);
        Ok(open)
    })
}

/// Runs `f` with the connection. It must not use this again.
pub fn with<R>(f: impl FnOnce(&mut Files) -> Result<R, files::Failure>) -> Result<R, Failure> {
    SERVICE.with(|service| Ok(f(service.as_mut().ok_or(Failure::Broken)?)?))
}

pub fn close(open: Open) {
    // If the service is gone, so is the file.
    let _ = with(|files| files.close(open));
}
