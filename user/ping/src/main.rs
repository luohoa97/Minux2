//! Asks another computer to answer, and says how long that takes.

#![no_std]
#![no_main]

use abi::kind;
use core::{
    fmt::{self, Write},
    net::Ipv4Addr,
};
use rt::{
    Endpoint, Notification, clock,
    network::{Failure, Network, Pong, host_in},
    object::make,
    shell::{CONSOLE, MEMORY, NETWORK, SPACE},
    sleep, start, text,
};

rt::entry!(main);

const USAGE: &str = "usage: ping [-c count] host\n";
/// How many bytes go along, as with other pings.
const DATA: [u8; 56] = [b'm'; 56];
/// How many bytes the start of each packet has.
const HEADER: usize = 8;
/// How long to wait for each answer, and between two pings, in milliseconds.
const WAIT: u64 = 1000;
/// How long to look for the address. Without a network, the service says so before.
const WAIT_FOR_NAME: u64 = 60_000;

/// Nothing else here uses addresses like that.
const BUFFER: u64 = 0x10_0000_0000;

struct Console(Endpoint);

impl Write for Console {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        text::write_all(self.0, text.as_bytes()).map_err(|_| fmt::Error)
    }
}

fn main(_: usize) -> u64 {
    let Ok(console) = start::capability(CONSOLE) else {
        return 2;
    };
    // It has nothing to do if the terminal is gone.
    run(&mut Console(Endpoint(console))).unwrap_or(2)
}

/// Returns 0 if there was any answer.
fn run(console: &mut Console) -> Result<u64, fmt::Error> {
    let page = start::page();
    let mut arguments = page.arguments().skip(1).map(|a| a.to_str().unwrap_or(""));
    let (mut count, mut target) = (4_u16, None);
    while let Some(argument) = arguments.next() {
        if argument == "-c" {
            let number = arguments.next().and_then(|number| number.parse().ok());
            let Some(number) = number.filter(|number| *number > 0) else {
                console.write_str(USAGE)?;
                return Ok(2);
            };
            count = number;
        } else if target.is_none() && !argument.starts_with('-') {
            target = Some(argument);
        } else {
            console.write_str(USAGE)?;
            return Ok(2);
        }
    }
    let Some(target) = target else {
        console.write_str(USAGE)?;
        return Ok(2);
    };
    // Only that has no port, and nothing around it.
    if host_in(target) != Some(target) || target.contains(':') {
        writeln!(console, "ping: {target}: that's no host")?;
        return Ok(2);
    }
    let (mut network, news, address) = match find(target) {
        Ok(found) => found,
        Err(failure) => {
            writeln!(console, "ping: {target}: {}", failure.text())?;
            return Ok(1);
        }
    };
    writeln!(
        console,
        "Pinging {target} ({address}) with {} bytes",
        DATA.len()
    )?;
    let mut answers = 0;
    for number in 1..=count {
        let start = clock();
        let result = network
            .wait(news, WAIT, |network| network.ping(address, number, &DATA))
            .and_then(|()| network.wait(news, WAIT, |network| answer(network, number)));
        match result {
            Ok(Pong {
                from, time, length, ..
            }) => {
                answers += 1;
                let length = length + HEADER;
                write!(console, "{length} bytes from {from}: seq={number} time")?;
                // The clock isn't more exact.
                match time {
                    0 => writeln!(console, "<{} ms", abi::CLOCK_STEP)?,
                    _ => writeln!(console, "={time} ms")?,
                }
            }
            Err(Failure::TimedOut) => writeln!(console, "seq={number} got no answer")?,
            Err(failure) => {
                writeln!(console, "ping: {}", failure.text())?;
                return Ok(1);
            }
        }
        if number < count {
            sleep((start + WAIT).saturating_sub(clock()));
        }
    }
    writeln!(console, "{count} sent, {answers} answered")?;
    Ok((answers == 0).into())
}

fn find(target: &str) -> Result<(Network, Notification, Ipv4Addr), Failure> {
    let grant = start::capability(NETWORK).map_err(|_| Failure::NotAllowed)?;
    let (space, memory) = (start::capability(SPACE)?, start::capability(MEMORY)?);
    let news = Notification(make(memory, kind::NOTIFICATION)?);
    // SAFETY: nothing else uses these addresses.
    let mut network =
        unsafe { Network::connect(Endpoint(grant), (news, 1), space, memory, BUFFER) }?;
    let address = match target.parse() {
        Ok(address) => address,
        Err(_) => {
            let found = network.wait(news, WAIT_FOR_NAME, |network| network.resolve(target))?;
            found.as_slice()[0]
        }
    };
    Ok((network, news, address))
}

/// Skips answers that came too late.
fn answer(network: &mut Network, number: u16) -> Result<Pong, Failure> {
    loop {
        let pong = network.pong()?;
        if pong.number == number {
            return Ok(pong);
        }
    }
}
