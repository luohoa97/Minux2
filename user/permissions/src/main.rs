//! Shows what the user allowed downloaded programs to do and what not, and forgets that for
//! a program, so that it asks again. The service `permissions` has the answers. This can't
//! allow anything, because only the user can, in the question on the screen.

#![no_std]
#![no_main]
#![expect(
    clippy::result_large_err,
    reason = "it runs once, and there is no allocator for a box"
)]

use commands::{Permissions, PermissionsAction, run};
use core::ffi::CStr;
use minux_libc::text;
use rt::{
    Endpoint, line,
    line::Line,
    permissions::Manager,
    shell::PERMISSIONS,
    start::{self, capability},
};

rt::entry!(main);

fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    let Ok((mut results, mut problems)) = (unsafe { text::start() }) else {
        return 2;
    };
    let print = move |text: &[u8]| {
        // It has nothing to do if nobody reads that.
        let _ = results.print(text);
    };
    let words = start::page().arguments().skip(1).map(CStr::to_bytes);
    run(words, &mut results, &mut problems, |permissions| {
        do_it(permissions, print)
    })
}

fn do_it(permissions: Permissions, print: impl Fn(&[u8])) -> Result<(), Line> {
    let connection =
        capability(PERMISSIONS).map_err(|_| line!("nothing here asks for permissions"))?;
    let manager = Manager(Endpoint(connection));
    let silent = |_| line!("the service doesn't answer");
    if let Some(PermissionsAction::Forget { name }) = permissions.action {
        if manager.forget(name).map_err(silent)? == 0 {
            return Err(line!("no answer about {name}"));
        }
        print(
            line!("{name} asks again when it starts next\n")
                .as_str()
                .as_bytes(),
        );
        return Ok(());
    }
    let mut any = false;
    let list = manager.list(|part| {
        any = true;
        print(part);
    });
    list.map_err(silent)?;
    if !any {
        print(b"no downloaded program asked for anything yet\n");
    }
    Ok(())
}
