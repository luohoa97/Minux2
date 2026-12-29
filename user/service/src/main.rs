//! Shows the services that init runs, and restarts one of them. As `poweroff` and
//! `reboot` it turns the computer off or restarts it. Init does all of that. This
//! program only asks, and needs a capability for each. As `pstree` it draws all running
//! programs as a tree.

#![no_std]
#![no_main]

use abi::access;
use minux_libc::text;
use rt::{
    Endpoint, line,
    object::map,
    services::{
        ADDRESS, Answer, List, POWER_OFF, PROGRAMS_ADDRESS, Programs, REBOOT, State, power, restart,
    },
    shell::{POWER, PROGRAMS, RESTART, SERVICES, SPACE},
    start::{self, capability},
};

rt::entry!(main);

const HELP: &str = "service: shows all services
service restart NAME: restarts one
";

fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    let Ok((results, problems)) = (unsafe { text::start() }) else {
        return 2;
    };
    // It has nothing to do if nobody reads that.
    let print = |text: &str| {
        let _ = results.print(text.as_bytes());
    };
    let complain = |text: &str| {
        let _ = problems.print(text.as_bytes());
    };
    let mut words = start::page().arguments().map(|word| word.to_str().ok());
    let command = words.next().flatten().unwrap_or_default();
    let command = command.rsplit('/').next().unwrap_or_default();
    let words = [words.next(), words.next(), words.next()];
    let result = match (command, words) {
        ("poweroff", [None, ..]) => turn_off(POWER_OFF),
        ("reboot", [None, ..]) => turn_off(REBOOT),
        ("pstree", [None, ..]) => show_tree(print),
        ("poweroff" | "reboot" | "pstree", _) => Err("it takes no arguments"),
        (_, [None, ..]) => show(print),
        (_, [Some(Some("restart")), Some(Some(name)), None]) => match restart_one(name) {
            Ok(()) => {
                print(line!("restarting {name}\n").as_str());
                Ok(())
            }
            result => result,
        },
        _ => {
            complain(HELP);
            return 1;
        }
    };
    match result {
        Ok(()) => 0,
        Err(problem) => {
            complain(line!("{command}: {problem}\n").as_str());
            1
        }
    }
}

fn services() -> Result<&'static List, &'static str> {
    const PROBLEM: &str = "this program can't see the services";
    let (Ok(list), Ok(space)) = (capability(SERVICES), capability(SPACE)) else {
        return Err(PROBLEM);
    };
    // SAFETY: nothing else is there, and init's list stays.
    unsafe {
        map(space, list, ADDRESS, access::READ).map_err(|_| PROBLEM)?;
        Ok(List::at(ADDRESS))
    }
}

/// What the shell that started this one runs. No other shell tells.
fn programs() -> Option<Programs> {
    let (page, space) = (capability(PROGRAMS).ok()?, capability(SPACE).ok()?);
    // SAFETY: nothing else is there, and nobody writes to it any more.
    unsafe {
        map(space, page, PROGRAMS_ADDRESS, access::READ).ok()?;
        Some(Programs::at(PROGRAMS_ADDRESS))
    }
}

/// Stopped services aren't running, so they aren't in the tree.
fn show_tree(print: impl Fn(&str)) -> Result<(), &'static str> {
    let list = services()?;
    let programs = programs();
    print("init\n");
    let runs = |(_, state, _): &(&str, State, u32)| *state != State::Stopped;
    let mut all = list.iter().filter(runs).peekable();
    while let Some((name, state, _)) = all.next() {
        let (branch, trunk) = match all.peek() {
            Some(_) => ("|-", "| "),
            None => ("`-", "  "),
        };
        let state = match state {
            State::Waiting => ", waiting for others",
            State::Starting => ", starting",
            State::Ready | State::Stopped => "",
        };
        print(line!("{branch}{name}{state}\n").as_str());
        let Some(programs) = programs.as_ref().filter(|all| all.shell() == name) else {
            continue;
        };
        let mut started = programs.started().peekable();
        while let Some(name) = started.next() {
            let branch = if started.peek().is_some() { "|-" } else { "`-" };
            print(line!("{trunk}{branch}{name}\n").as_str());
        }
    }
    Ok(())
}

fn show(print: impl Fn(&str)) -> Result<(), &'static str> {
    let list = services()?;
    for (name, state, restarts) in list.iter() {
        let state = match state {
            State::Ready => "running",
            State::Waiting => "waiting for others",
            State::Starting => "starting",
            State::Stopped => "stopped",
        };
        print(line!("{name:16} {state}").as_str());
        if restarts > 0 {
            print(line!(", crashed {restarts}x").as_str());
        }
        print("\n");
    }
    Ok(())
}

fn restart_one(name: &str) -> Result<(), &'static str> {
    let init = capability(RESTART).map_err(|_| "this program may not restart services")?;
    explain(restart(Endpoint(init), name))
}

fn turn_off(how: u64) -> Result<(), &'static str> {
    let init = capability(POWER).map_err(|_| "this program may not do that")?;
    explain(power(Endpoint(init), how))
}

fn explain(answer: Result<Answer, abi::Error>) -> Result<(), &'static str> {
    Err(match answer {
        Ok(Answer::Done) => return Ok(()),
        Ok(Answer::NotAllowed) => "init doesn't allow that",
        Ok(Answer::Unknown) => "there is no such service",
        Ok(Answer::NotRunning) => "it isn't running",
        Ok(Answer::Needed) => "files could get lost without it, so it has to keep running",
        Ok(Answer::InUse) => "every program has its memory from it, so all of them would end",
        Ok(Answer::Impossible) => "this computer doesn't say how",
        Err(_) => "init doesn't answer",
    })
}
