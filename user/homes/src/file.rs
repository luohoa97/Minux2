//! Containers in files of the file service.

use core::borrow::BorrowMut;

use crate::{Failure, Problem, Storage};
use rt::{
    files::{self, Files, Open},
    random,
};

/// An open file with a container.
pub struct File<F> {
    pub files: F,
    pub open: Open,
}

fn why(failure: files::Failure) -> Failure {
    match failure {
        files::Failure::NoSpace => Failure::Full,
        _ => Failure::Broken,
    }
}

impl<F: BorrowMut<Files>> Storage for File<F> {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure> {
        match self
            .files
            .borrow_mut()
            .read(self.open, at, to)
            .map_err(why)?
        {
            count if count == to.len() => Ok(()),
            _ => Err(Failure::Broken),
        }
    }

    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure> {
        match self
            .files
            .borrow_mut()
            .write(self.open, at, from)
            .map_err(why)?
        {
            (count, _) if count == from.len() => Ok(()),
            _ => Err(Failure::Full),
        }
    }

    fn flush(&mut self) -> Result<(), Failure> {
        self.files.borrow_mut().save(self.open).map_err(why)
    }
}

/// Random numbers from the CPU.
pub fn random(to: &mut [u8]) -> Result<(), Problem> {
    random::fill(to).map_err(|_| Problem::NotRandom)
}
