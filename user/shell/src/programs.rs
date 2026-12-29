//! The programs that the shell starts, one at a time.

use crate::directories::{self, Directories};
use abi::{Error, rights};
use rt::{
    Endpoint, line,
    loader::{Child, LoadError, map_whole_file},
    network::{self, Failure, MAX_RULES, host_in, www_form},
    object::{Source, Status, copy, delete, status, watch},
    pool::{Account, FOREVER, NO_LIMIT, Supply},
    shell::{
        COMPOSITOR, CONSOLE, MEMORY, NEEDS, NETWORK, POOL, POWER, RESTART, SERVICES, SOUND, SPACE,
    },
    start::{self, Builder, Environment, Full, Needs, Network, Page, Words, capability},
    terminal::{FIRST_FREE_BIT, Terminal},
};

/// Where program files go, and how much room there is for each. Nothing else here
/// uses addresses like that.
const FILES_START: u64 = 0x40_0000_0000;
const FILE_ROOM: u64 = 1 << 26;
/// The handles of files must be below this.
const MAX_HANDLES: usize = 64;

/// What a program calls the directory where it starts.
const CURRENT: &str = ".";

/// Set when the program ended.
const ENDED: u64 = FIRST_FREE_BIT;
/// The group of the program that runs, for the terminal.
const PROGRAM: u32 = 1;

/// Undoes what a program may have done to the terminal: colors and a hidden cursor.
const TIDY: &str = "\x1b[0m\x1b[?25h";
/// Leaves the second screen, if the program couldn't do that itself.
const FIRST_SCREEN: &str = "\x1b[?1047l";

pub struct Programs {
    /// Opens windows, if there are any.
    compositor: Option<Endpoint>,
    /// A grant for all of the internet, if there is any.
    network: Option<Endpoint>,
    sound: Option<Endpoint>,
    space: u64,
    memory: u64,
    /// Each program gets everything from an account of its own in here, which ends with it.
    pool: Account,
    /// Gets [`ENDED`].
    events: u64,
    /// The files that are mapped, by handle.
    files: [Option<&'static [u8]>; MAX_HANDLES],
}

/// All programs that this shell can start.
fn names() -> impl Iterator<Item = &'static str> {
    let all = start::page().capabilities();
    all.filter_map(|(name, _)| Page::file_name(name)?.strip_suffix(NEEDS))
}

impl Programs {
    /// `events` is the notification that the terminal uses too.
    pub fn new(events: u64, compositor: Option<Endpoint>) -> Result<Self, Error> {
        Ok(Self {
            compositor,
            network: capability(NETWORK).ok().map(Endpoint),
            sound: capability(SOUND).ok().map(Endpoint),
            space: capability(SPACE)?,
            memory: capability(MEMORY)?,
            pool: Account(capability(POOL)?),
            events,
            files: [None; MAX_HANDLES],
        })
    }

    /// Maps a file, unless it is already.
    fn open(&mut self, handle: u64) -> Result<&'static [u8], Error> {
        let file = self.files.get_mut(handle as usize);
        let file = file.ok_or(Error::TableFull)?;
        if let Some(file) = file {
            return Ok(file);
        }
        let start = FILES_START + handle * FILE_ROOM;
        // SAFETY: each handle has its own addresses, and comes here once.
        let new = unsafe { map_whole_file(handle, self.space, self.memory, start) }?;
        *file = Some(new);
        Ok(new)
    }

    /// Reads what a program needs. Fails with the line that makes no sense.
    fn needs(&mut self, name: &str) -> Result<Result<Needs<'static>, usize>, Error> {
        let file = start::file(line!("{name}{NEEDS}").as_str())?;
        let text = str::from_utf8(self.open(file)?).unwrap_or("?");
        Ok(Needs::parse(text))
    }

    /// Prints the names of all programs and their commands, behind a word.
    pub fn show_names(&mut self, terminal: &mut Terminal) -> Result<(), Error> {
        let (columns, _) = terminal.size()?;
        let mut column = "Programs:".len();
        let mut show = |name: &str| {
            column += 1 + name.len();
            let space = if column < columns {
                " "
            } else {
                column = name.len();
                "\n"
            };
            terminal.print(space)?;
            terminal.print(name)
        };
        for name in names() {
            show(name)?;
            if let Ok(needs) = self.needs(name)? {
                needs.commands().try_for_each(&mut show)?;
            }
        }
        terminal.print("\n")
    }

    /// The program that a command is for.
    fn find(&mut self, command: &str) -> Result<Option<&'static str>, Error> {
        if let Some(name) = names().find(|name| *name == command) {
            return Ok(Some(name));
        }
        for name in names() {
            if let Ok(needs) = self.needs(name)?
                && needs.commands().any(|other| other == command)
            {
                return Ok(Some(name));
            }
        }
        Ok(None)
    }

    /// Runs a program until it ends, or until someone presses control and C.
    pub fn run(
        &mut self,
        terminal: &mut Terminal,
        words: Words,
        environment: &Environment,
        directories: Option<&mut Directories>,
    ) -> Result<(), Error> {
        let name = words.iter().next().unwrap_or("");
        let say = |text: &str| {
            terminal.print(name)?;
            terminal.print(text)
        };
        let Some(program) = self.find(name)? else {
            return say(": no such command. Try help\n");
        };
        let needs = match self.needs(program)? {
            Ok(needs) => needs,
            Err(line) => return say(line!("{NEEDS}: line {line} makes no sense\n").as_str()),
        };
        if needs.window && !needs.console && self.compositor.is_none() {
            return say(" needs windows\n");
        }
        let program = needs.program.unwrap_or(program);
        let Ok(file) = start::file(program) else {
            return say(line!(" needs {program}, which isn't there\n").as_str());
        };
        let file = self.open(file)?;
        terminal.catch_interrupts(true)?;
        let opened = self.pool.open(NO_LIMIT)?;
        let supply = Supply::new(opened.account);
        let started = self.start(
            &supply,
            terminal,
            file,
            &needs,
            words,
            environment,
            directories,
        );
        drop(supply);
        delete(opened.account.0)?;
        let thread = match started {
            Ok(thread) => thread,
            Err(error) => {
                self.pool.end(opened.number)?;
                terminal.catch_interrupts(false)?;
                return match error {
                    // The file service is about to come back, and so is this shell.
                    LoadError::Kernel(Error::Disconnected) => Err(Error::Disconnected),
                    LoadError::Kernel(Error::OutOfMemory) => say(": not enough memory\n"),
                    error => say(line!(": can't start it: {error:?}\n").as_str()),
                };
            }
        };
        let interrupted = wait(terminal, thread)?;
        let how = status(thread)?;
        delete(thread)?;
        // This ends the program too, if it still runs.
        self.pool.end(opened.number)?;
        terminal.catch_interrupts(false)?;
        // It could come at the last moment.
        terminal.take_interrupt();
        if needs.console {
            if !matches!(how, Status::Exited(_)) {
                terminal.print(FIRST_SCREEN)?;
            }
            terminal.print(TIDY)?;
            terminal.listen()?;
        }
        if interrupted {
            terminal.print("^C\n")?;
        } else if how != Status::Exited(0)
            // Commands say what is wrong themselves, and for some it's an answer.
            && !(matches!(how, Status::Exited(_)) && needs.is_for_commands())
        {
            terminal.print(line!("{name}: {how:?}\n").as_str())?;
        }
        Ok(())
    }

    /// Returns the new program's thread.
    #[expect(
        clippy::too_many_arguments,
        reason = "all of them come from the command"
    )]
    fn start(
        &self,
        supply: &Supply,
        terminal: &Terminal,
        file: &[u8],
        needs: &Needs,
        words: Words,
        environment: &Environment,
        directories: Option<&mut Directories>,
    ) -> Result<u64, LoadError> {
        let child = Child::load(self.space, supply, file)?;
        let mut page = Builder::new();
        let mut fits = Ok(());
        // The first one is the command.
        for argument in words.iter() {
            fits = fits.and(page.argument(argument));
        }
        for (name, value) in environment.iter() {
            fits = fits.and(page.variable(name, value));
        }
        let mut give = |page: &mut Builder, name, handle, rights| {
            let handle = child.grant(handle, rights, 0)?;
            fits = fits.and(page.capability(name, handle));
            Ok::<_, Error>(())
        };
        match self.compositor {
            Some(compositor) if needs.window => {
                give(&mut page, COMPOSITOR, compositor.0, rights::SEND)?;
            }
            _ if needs.console => {
                let shared = terminal.share(PROGRAM)?;
                terminal.pass_to(PROGRAM)?;
                give(&mut page, CONSOLE, shared, rights::SEND)?;
                delete(shared)?;
            }
            _ => {}
        }
        give(&mut page, SPACE, child.space, rights::WRITE)?;
        for (name, needed, rights) in [
            (SERVICES, needs.services, rights::READ),
            (RESTART, needs.restart, rights::SEND),
            (POWER, needs.power, rights::SEND),
        ] {
            // Without it, the program can say best what it misses.
            if needed && let Ok(handle) = capability(name) {
                give(&mut page, name, handle, rights)?;
            }
        }
        if needs.memory.is_some() {
            let memory = supply.account.take(FOREVER)?;
            give(&mut page, MEMORY, memory, rights::WRITE)?;
            delete(memory)?;
            give(&mut page, POOL, supply.account.0, rights::SEND)?;
        }
        if let Some(network) = self.network
            && let Some(grant) = self.grant_network(supply, network, needs.network, words)?
        {
            give(&mut page, NETWORK, grant, rights::SEND)?;
            delete(grant)?;
        }
        if needs.sound
            && let Some(sound) = self.sound
        {
            give(&mut page, SOUND, sound.0, rights::SEND)?;
        }
        for name in needs.files() {
            let handle = child.grant(start::file(name)?, rights::READ, 0)?;
            fits = fits.and(page.file(name, handle));
        }
        // Fish hands over only the files in the arguments. This shell is only for tests,
        // and doesn't look at them.
        if needs.has_arguments() {
            for (path, handle) in directories::given() {
                let handle = child.grant(handle, rights::SEND, 0)?;
                fits = fits.and(page.capability(path, handle));
            }
        }
        if let Some(directories) = directories {
            if needs.directory
                && let Some(current) = directories.share_current()?
            {
                let handle = child.grant(current.0, rights::SEND, 0)?;
                delete(current.0)?;
                fits = fits.and(page.capability(CURRENT, handle));
            }
            for path in needs.only() {
                // Without one, the program can say best what it misses.
                if let Ok((path, grant)) = directories.share(path, environment.get("HOME")) {
                    let handle = child.grant(grant.0, rights::SEND, 0)?;
                    delete(grant.0)?;
                    fits = fits.and(page.capability(path.as_str(), handle));
                }
            }
        }
        fits.map_err(|Full| Error::TooLong)?;
        child.describe(self.space, &page)?;
        let ended = copy(self.events, rights::SEND, ENDED)?;
        watch(child.thread, ended)?;
        delete(ended)?;
        child.start(0)?;
        child.forget_all_but_thread()?;
        Ok(child.thread)
    }
}

impl Programs {
    /// Lets a program reach what it needs, until its memory is freed. Without hosts in
    /// its arguments, that can be nothing.
    fn grant_network(
        &self,
        source: impl Source,
        all: Endpoint,
        needs: Network,
        words: Words,
    ) -> Result<Option<u64>, Error> {
        let mut rules = [0; MAX_RULES];
        let mut length = 0;
        let mut add = |text: &str| {
            let end = length + text.len();
            let place = rules.get_mut(length..end).ok_or(Error::TooLong)?;
            place.copy_from_slice(text.as_bytes());
            length = end;
            Ok::<_, Error>(())
        };
        match needs {
            Network::Nothing => return Ok(None),
            Network::Internet => add("internet")?,
            Network::All => add("*")?,
            Network::Named | Network::NamedWithWww => {
                let mut space = "";
                for host in words.iter().skip(1).filter_map(host_in) {
                    let other = match needs {
                        Network::NamedWithWww => www_form(host),
                        _ => None,
                    };
                    for (before, rest) in [Some(("", host)), other].into_iter().flatten() {
                        add(space)?;
                        add(before)?;
                        add(rest)?;
                        space = " ";
                    }
                }
            }
        }
        let rules = str::from_utf8(&rules[..length]).unwrap_or("");
        if rules.is_empty() {
            return Ok(None);
        }
        match network::share(all, rules, self.space, source) {
            Ok(grant) => Ok(Some(grant)),
            // The service is about to come back, and so is this shell.
            Err(Failure::Unreachable) => Ok(None),
            Err(_) => Err(Error::OutOfMemory),
        }
    }
}

/// Waits until the program ends, or for control and C. Returns whether it was that.
fn wait(terminal: &mut Terminal, thread: u64) -> Result<bool, Error> {
    loop {
        terminal.wait_for_other()?;
        if terminal.take_interrupt() {
            return Ok(true);
        }
        // This may still be from the program before.
        terminal.take_other();
        if status(thread)? != Status::Running {
            return Ok(false);
        }
    }
}
