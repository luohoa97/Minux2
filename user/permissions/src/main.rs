//! Shows what the user allowed downloaded programs to do and what not, and forgets that for
//! a program, so that it asks again. The service `permissions` has the answers. This can't
//! allow anything, because only the user can, in the question on the screen.

#![no_std]
#![no_main]

use minux_libc::text;
use rt::{
    Endpoint, line,
    permissions::Manager,
    shell::PERMISSIONS,
    start::{self, capability},
};

rt::entry!(main);

const HELP: &str = "permissions: shows what downloaded programs may do
permissions forget NAME: the program asks again
";

fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    let Ok((results, problems)) = (unsafe { text::start() }) else {
        return 2;
    };
    // It has nothing to do if nobody reads that.
    let print = |text: &[u8]| {
        let _ = results.print(text);
    };
    let complain = |text: &str| {
        let _ = problems.print(text.as_bytes());
    };
    let words = start::page().arguments().skip(1);
    let mut words = words.map(|word| word.to_str().unwrap_or(""));
    let command = [words.next(), words.next(), words.next()];
    if !matches!(command, [None, ..] | [Some("forget"), Some(_), None]) {
        complain(HELP);
        return 1;
    }
    let Ok(connection) = capability(PERMISSIONS) else {
        complain("permissions: nothing here asks for permissions\n");
        return 1;
    };
    let manager = Manager(Endpoint(connection));
    let result = match command {
        [_, Some(name), _] => manager.forget(name).map(|count| {
            if count == 0 {
                complain(line!("permissions: no answer about {name}\n").as_str());
                return 1;
            }
            print(
                line!("{name} asks again when it starts next\n")
                    .as_str()
                    .as_bytes(),
            );
            0
        }),
        _ => {
            let mut any = false;
            let result = manager.list(|part| {
                any = true;
                print(part);
            });
            if result.is_ok() && !any {
                print(b"no downloaded program asked for anything yet\n");
            }
            result.map(|()| 0)
        }
    };
    result.unwrap_or_else(|_| {
        complain("permissions: the service doesn't answer\n");
        1
    })
}
