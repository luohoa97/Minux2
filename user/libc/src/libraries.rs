//! Shared libraries. A program has its C library built in, and that loads all others: those
//! that the program was linked with before `main`, and more with `dlopen`.
//!
//! What a library needs from the C library comes from the program. So there is always only
//! one of those, and it's the one that fits what the program was built for.
//!
//! Programs of the system load libraries only from `/usr`, which nobody can change while
//! Minux runs. Installed ones have their own files too. No environment variable adds other
//! places. A library can do whatever the program can, and never more.
//!
//! Nothing unloads a library again, as in musl.

use crate::{
    Local, descriptors, files,
    files::{Failure, Kind, Name},
    heap,
    lock::hold,
    posix::output,
    service, stdlib, threads,
};
use abi::{FRAME_SIZE, access};
use alloc::{boxed::Box, collections::VecDeque, ffi::CString, format, string::String, vec::Vec};
use core::{
    arch::asm,
    cell::{Cell, RefCell},
    ffi::{CStr, c_char, c_int, c_void},
    mem::offset_of,
    ops::Range,
    ptr::{copy_nonoverlapping, null, null_mut},
    slice,
    sync::atomic::{AtomicUsize, Ordering},
};
use elf::{Access, Library as Headers};
use rt::{
    files::{SHARED_PAGES, flags},
    object::{delete, protect, unmap_pages},
};

/// Nothing else in a program uses addresses from here to [`END`].
const START: u64 = 0x73_0000_0000;
const END: u64 = 0x78_0000_0000;
/// Between two libraries, which catches some mistakes.
const GAP: u64 = 16 * FRAME_SIZE;
/// Everything in the program itself is somewhere in here.
const PROGRAM: Range<u64> = elf::LOAD_RANGE.start..0x10_0000_0000;

const PLACES: [&str; 2] = ["/app/lib", "/usr/lib"];

/// How much of a file has all of its headers.
const HEADERS: u64 = 4096;
const HEADER_SIZE: usize = 56;

/// How many libraries with thread-local variables there can be, and the program.
const MODULES: usize = 256;

/// Where the linker put something, or 0 if it isn't in the program. The compiler takes for
/// granted that a `static` is somewhere, so it can't answer this.
macro_rules! place_of_symbol {
    ($name:literal) => {{
        let place: u64;
        // SAFETY: only puts a number in a register.
        unsafe {
            asm!(
                concat!(".weak ", $name),
                concat!("mov {:e}, offset ", $name),
                out(reg) place,
                options(nomem, nostack, preserves_flags),
            );
        }
        place
    }};
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Symbol {
    name: u32,
    info: u8,
    other: u8,
    section: u16,
    value: u64,
    size: u64,
}

impl Symbol {
    const FUNCTION: u8 = 2;
    const THREAD_LOCAL: u8 = 6;
    const CHOSEN_AT_START: u8 = 10;
    const WEAK: u8 = 2;

    fn kind(&self) -> u8 {
        self.info & 15
    }

    fn is_local(&self) -> bool {
        self.info >> 4 == 0
    }

    fn is_weak(&self) -> bool {
        self.info >> 4 == Self::WEAK
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Relocation {
    place: u64,
    kind: u32,
    symbol: u32,
    more: u64,
}

/// What a library's list says about it, as addresses in memory.
#[derive(Clone, Copy, Default)]
struct Dynamic {
    names: usize,
    symbols: usize,
    hash: usize,
    old_hash: usize,
    /// Places and lengths in bytes.
    relocations: [(usize, usize); 2],
    relative: (usize, usize),
    first: usize,
    constructors: (usize, usize),
    last: usize,
    destructors: (usize, usize),
    own_name: Option<usize>,
    /// It looks for symbols in itself first.
    is_symbolic: bool,
    writes_to_code: bool,
}

/// The program or a library in memory. It stays as long as the program runs.
struct Library {
    /// With a zero at the end. Empty for the program.
    path: CString,
    /// The number of its file, so that it's never there twice.
    file: u64,
    base: u64,
    size: u64,
    headers: Vec<u8>,
    dynamic: Dynamic,
    /// The names of those that it needs, and then their places in the list of all.
    needs: RefCell<Vec<usize>>,
    /// Whether all others find what is in it.
    is_global: Cell<bool>,
    /// Its place in the list of what has thread-local variables, or 0.
    module: usize,
    /// Whether the constructors ran, or are running.
    is_ready: Cell<bool>,
}

/// Thread-local variables of one library.
struct Module {
    start: *const u8,
    length: usize,
    size: usize,
    alignment: usize,
    /// How far they are before what `fs` points to, if each thread has them from the start.
    before: Option<usize>,
}

struct Libraries {
    /// The program comes first.
    all: Vec<&'static Library>,
    /// The program has the first place, too, and what is there means nothing.
    modules: Vec<Module>,
    end: u64,
}

static LIBRARIES: Local<Libraries> = Local::new(Libraries {
    all: Vec::new(),
    modules: Vec::new(),
    end: START,
});

/// The same as [`Module::before`], for every module that has it. This is asked for all the
/// time, so it needs no lock.
static BEFORE: [AtomicUsize; MODULES] = [const { AtomicUsize::new(0) }; MODULES];

/// How much room the libraries' variables take in each thread, before those of the program.
static ROOM: AtomicUsize = AtomicUsize::new(0);

/// Why a library can't be used, for people.
type Problem = String;

fn why(failure: Failure) -> &'static str {
    match failure {
        Failure::NotFound | Failure::NotDirectory => "it isn't there",
        Failure::NotAllowed => "this program may not read it",
        Failure::NoMemory => "there is no memory left",
        _ => "it can't be read",
    }
}

/// A text in a library, without the zero at its end.
///
/// # Safety
/// The library must be loaded, and have a text there.
unsafe fn text(at: usize) -> &'static [u8] {
    // SAFETY: the caller guarantees it, and libraries stay.
    unsafe { CStr::from_ptr(at as *const c_char) }.to_bytes()
}

impl Dynamic {
    /// Reads the list. Also returns where the names of the libraries start that it needs.
    ///
    /// # Safety
    /// There must be a list of a library whose addresses count from `base`.
    unsafe fn read(mut list: *const [u64; 2], base: u64) -> Result<(Self, Vec<usize>), Problem> {
        let mut found = Self::default();
        let mut needs = Vec::new();
        loop {
            // SAFETY: the list ends with a zero.
            let [tag, value] = unsafe { list.read() };
            let address = base.wrapping_add(value) as usize;
            let length = value as usize;
            match tag {
                0 => break,
                1 => needs.push(length),
                2 => found.relocations[1].1 = length,
                4 => found.old_hash = address,
                5 => found.names = address,
                6 => found.symbols = address,
                7 => found.relocations[0].0 = address,
                8 => found.relocations[0].1 = length,
                12 => found.first = address,
                13 => found.last = address,
                14 => found.own_name = Some(length),
                16 => found.is_symbolic = true,
                20 if value != 7 => return Err("its relocations have the wrong form".into()),
                22 => found.writes_to_code = true,
                23 => found.relocations[1].0 = address,
                25 => found.constructors.0 = address,
                26 => found.destructors.0 = address,
                27 => found.constructors.1 = length,
                28 => found.destructors.1 = length,
                30 => {
                    found.is_symbolic |= value & 2 != 0;
                    found.writes_to_code |= value & 4 != 0;
                }
                35 => found.relative.1 = length,
                36 => found.relative.0 = address,
                0x6fff_fef5 => found.hash = address,
                _ => {}
            }
            // SAFETY: as above.
            list = unsafe { list.add(1) };
        }
        needs.iter_mut().for_each(|name| *name += found.names);
        if let Some(name) = &mut found.own_name {
            *name += found.names;
        }
        Ok((found, needs))
    }
}

/// A name to look for, with its hash.
#[derive(Clone, Copy)]
struct Wanted<'a> {
    name: &'a [u8],
    hash: u32,
}

impl<'a> Wanted<'a> {
    fn new(name: &'a [u8]) -> Self {
        let add = |hash: u32, byte: &u8| hash.wrapping_mul(33).wrapping_add(u32::from(*byte));
        Self {
            name,
            hash: name.iter().fold(5381, add),
        }
    }
}

/// The symbol that the last relocation asked for, whether that was a copy, and who has it. The
/// next one often asks for the same.
type Last = (u32, bool, Option<(usize, &'static Symbol)>);

/// What a symbol is good for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Address,
    /// It must really be there. The program can also have the address of a function that is
    /// in a library, which all others use too, so that there is only one.
    Contents,
}

impl Library {
    fn symbol(&self, number: usize) -> &'static Symbol {
        // SAFETY: the callers have the number from the library's own tables.
        unsafe { &*(self.dynamic.symbols as *const Symbol).add(number) }
    }

    fn name_of(&self, symbol: &Symbol) -> &'static [u8] {
        // SAFETY: that's where a library has the names of its symbols.
        unsafe { text(self.dynamic.names + symbol.name as usize) }
    }

    fn address(&self, symbol: &Symbol) -> u64 {
        match symbol.section {
            // It doesn't move with the library.
            0xfff1 => symbol.value,
            _ => self.base.wrapping_add(symbol.value),
        }
    }

    fn fits(&self, symbol: &Symbol, wanted: Wanted, for_what: Use) -> bool {
        !symbol.is_local()
            && match symbol.section {
                0 => for_what == Use::Address && symbol.value != 0,
                _ => true,
            }
            && self.name_of(symbol) == wanted.name
    }

    fn find(&self, wanted: Wanted, for_what: Use) -> Option<&'static Symbol> {
        if self.dynamic.hash != 0 {
            return self.find_by_hash(wanted, for_what);
        }
        if self.dynamic.old_hash == 0 {
            return None;
        }
        (1..self.count_symbols())
            .map(|number| self.symbol(number))
            .find(|symbol| self.fits(symbol, wanted, for_what))
    }

    fn find_by_hash(&self, wanted: Wanted, for_what: Use) -> Option<&'static Symbol> {
        let start = self.dynamic.hash as *const u32;
        // SAFETY: this is what the table looks like. The linker made it.
        unsafe {
            let [buckets, first, words, shift] = start.cast::<[u32; 4]>().read();
            let filter = start.add(4).cast::<u64>();
            let word = filter.add((wanted.hash / 64 % words) as usize).read();
            let bits = 1 << (wanted.hash % 64) | 1 << ((wanted.hash >> shift) % 64);
            if word & bits != bits {
                return None;
            }
            let table = filter.add(words as usize).cast::<u32>();
            let mut number = table.add((wanted.hash % buckets) as usize).read();
            if number < first {
                return None;
            }
            let hashes = table.add(buckets as usize);
            loop {
                let hash = hashes.add((number - first) as usize).read();
                if hash | 1 == wanted.hash | 1 {
                    let symbol = self.symbol(number as usize);
                    if self.fits(symbol, wanted, for_what) {
                        return Some(symbol);
                    }
                }
                if hash & 1 != 0 {
                    return None;
                }
                number += 1;
            }
        }
    }

    fn count_symbols(&self) -> usize {
        if self.dynamic.old_hash != 0 {
            // SAFETY: the second number in that table is this one.
            return unsafe { (self.dynamic.old_hash as *const u32).add(1).read() } as usize;
        }
        if self.dynamic.hash == 0 {
            return 0;
        }
        let start = self.dynamic.hash as *const u32;
        // SAFETY: as in `find_by_hash`. The last symbol of the last list is the last of all.
        unsafe {
            let [buckets, first, words, _] = start.cast::<[u32; 4]>().read();
            let table = start.add(4 + 2 * words as usize);
            let starts = slice::from_raw_parts(table, buckets as usize);
            let mut last = starts.iter().copied().max().unwrap_or(0);
            if last < first {
                return first as usize;
            }
            let hashes = table.add(buckets as usize);
            while hashes.add((last - first) as usize).read() & 1 == 0 {
                last += 1;
            }
            last as usize + 1
        }
    }

    /// The function or variable that an address is in.
    fn symbol_at(&self, address: u64) -> Option<&'static Symbol> {
        let symbols = (1..self.count_symbols()).map(|number| self.symbol(number));
        let is_place = |symbol: &&Symbol| {
            let start = self.address(symbol);
            symbol.section != 0
                && symbol.kind() <= Symbol::FUNCTION
                && start <= address
                && (address < start + symbol.size || start == address)
        };
        symbols
            .filter(is_place)
            .max_by_key(|symbol| self.address(symbol))
    }

    fn own_name(&self) -> Option<&'static [u8]> {
        // SAFETY: `Dynamic::read` found it there.
        self.dynamic.own_name.map(|name| unsafe { text(name) })
    }
}

/// Reads a whole file, or a part of it, to memory.
struct File(rt::files::Open);

impl File {
    fn read(&self, mut offset: u64, mut to: &mut [u8]) -> Result<(), Failure> {
        while !to.is_empty() {
            let count = service::with(|files| files.read(self.0, offset, to))?;
            if count == 0 {
                // Someone made it shorter.
                return Err(Failure::Broken);
            }
            offset += count as u64;
            to = &mut to[count..];
        }
        Ok(())
    }
}

impl File {
    /// Maps pages of the file that all programs share. If that doesn't work, nothing is mapped,
    /// and the program needs its own.
    fn share(&self, first: u64, count: u64, address: u64, access: u64) -> bool {
        let mut done = 0;
        while done < count {
            let page = first + done;
            let start = page - page % SHARED_PAGES;
            let Ok((region, there)) = service::with(|files| files.pages(self.0, start)) else {
                break;
            };
            let end = (first + count).min(start + there);
            let part = end.saturating_sub(page);
            let place = address + done * FRAME_SIZE;
            let result = heap::add_shared_pages(place, region, 1 + page - start, part, access);
            let _ = delete(region);
            if part == 0 || result.is_err() {
                break;
            }
            done += part;
        }
        if done < count && done > 0 {
            let (space, _) = heap::source();
            // SAFETY: they were mapped above, and nobody knows of them yet.
            let _ = unsafe { unmap_pages(space, address, done) };
        }
        done == count
    }
}

impl Drop for File {
    fn drop(&mut self) {
        service::close(self.0);
    }
}

/// Whether the program came from a hatpak, which has its own files there.
fn is_hatpak() -> bool {
    rt::start::capability("/app").is_ok()
}

/// Whether this program loads libraries from there.
fn is_allowed(name: &Name) -> bool {
    let path = name.get();
    if path.starts_with(b"usr/") {
        return true;
    }
    let is_own = |variable| {
        let home = rt::start::variable(variable).and_then(|home| Name::new(home.as_bytes()).ok());
        home.is_some_and(|home| name.inside(&home).is_some())
    };
    is_hatpak() && (path.starts_with(b"app/") || is_own("HOME"))
}

/// Opens a file, and also returns its number and size.
fn open(name: &Name) -> Result<(File, rt::files::Status), Failure> {
    let Some(Kind::Served(at, rest)) = files::find_own(name)? else {
        return Err(Failure::NotFound);
    };
    let file = File(service::with(|files| {
        files.open(at, rest.get(), flags::READ)
    })?);
    let status = service::with(|files| files.status(file.0, b""))?;
    if status.is_directory {
        return Err(Failure::NotFound);
    }
    Ok((file, status))
}

/// Changes what the program may do with its own pages.
fn change(start: u64, end: u64, access: u64) -> Result<(), Problem> {
    let (space, _) = heap::source();
    for part in (start..end).step_by((abi::MOST_PAGES * FRAME_SIZE) as usize) {
        let count = ((end - part) / FRAME_SIZE).min(abi::MOST_PAGES);
        // SAFETY: only this module uses these addresses so far, or they're what the linker
        // meant for this.
        unsafe { protect(space, part, count, access) }
            .map_err(|_| String::from("its memory can't be protected"))?;
    }
    Ok(())
}

impl Libraries {
    /// Finds a library that is loaded, or loads it. Returns its place in the list, but
    /// doesn't look at what it needs.
    fn add(&mut self, wanted: &[u8], is_global: bool) -> Result<usize, Problem> {
        if !wanted.contains(&b'/') {
            let known = |library: &&'static Library| library.own_name() == Some(wanted);
            if let Some(place) = self.all.iter().position(known) {
                return Ok(place);
            }
        }
        let title = String::from_utf8_lossy(wanted);
        let fail = |failure| format!("{title}: {}", why(failure));
        let mut found = Err(Failure::NotFound);
        if wanted.contains(&b'/') {
            let name = Name::new(wanted).map_err(fail)?;
            if !is_allowed(&name) {
                return Err(format!(
                    "{title}: programs load libraries only from /usr/lib and their own files"
                ));
            }
            found = open(&name).map(|file| (file, name));
        } else {
            for place in PLACES.iter().skip(usize::from(!is_hatpak())) {
                let name = Name::TOP
                    .join(place.as_bytes())
                    .and_then(|place| place.join(wanted))
                    .map_err(fail)?;
                match open(&name) {
                    Ok(file) => {
                        found = Ok((file, name));
                        break;
                    }
                    // That says more than that the last one isn't there.
                    Err(Failure::NotFound) => {}
                    Err(failure) => found = Err(failure),
                }
            }
        }
        let ((file, status), name) = found.map_err(fail)?;
        let same = |library: &&'static Library| library.file == status.number;
        if let Some(place) = self.all.iter().position(same) {
            return Ok(place);
        }
        let library = self
            .load(&file, &status, &name, is_global)
            .map_err(|problem| format!("{title}: {problem}"))?;
        self.all.push(Box::leak(Box::new(library)));
        Ok(self.all.len() - 1)
    }

    fn load(
        &mut self,
        file: &File,
        status: &rt::files::Status,
        name: &Name,
        is_global: bool,
    ) -> Result<Library, Problem> {
        let fail = |failure| String::from(why(failure));
        let mut start = alloc::vec![0; status.size.min(HEADERS) as usize];
        file.read(0, &mut start).map_err(fail)?;
        let headers = Headers::parse_start(&start, status.size)
            .map_err(|_| String::from("it isn't a shared library for Minux"))?;
        let base = self.end;
        if headers.size() > END - base {
            return Err("there is no room for it".into());
        }
        // If something goes wrong, these addresses stay unused.
        self.end = base + headers.size() + GAP;
        for segment in headers.segments() {
            let pages = segment.pages();
            let access = match segment.access {
                Access::ReadWrite => access::READ_WRITE,
                Access::Read => access::READ,
                Access::Execute => access::EXECUTE,
            };
            // Memory that all programs share, if there is any.
            let start = segment.address - pages.start;
            let is_whole = segment.offset >= start && (segment.offset - start) % FRAME_SIZE == 0;
            if access != access::READ_WRITE && is_whole {
                let count = (pages.end - pages.start) / FRAME_SIZE;
                let first = (segment.offset - start) / FRAME_SIZE;
                if file.share(first, count, base + pages.start, access) {
                    continue;
                }
            }
            for page in pages.clone().step_by(FRAME_SIZE as usize) {
                heap::add_page_at(base + page).map_err(|_| why(Failure::NoMemory))?;
            }
            let to = (base + segment.address) as *mut u8;
            // SAFETY: these pages are new, and all of the segment is in there.
            let to = unsafe { slice::from_raw_parts_mut(to, segment.length as usize) };
            file.read(segment.offset, to).map_err(fail)?;
            if access == access::READ_WRITE {
                continue;
            }
            change(base + pages.start, base + pages.end, access)?;
        }
        let list = headers.dynamic().expect("`parse_start` checked it");
        let list = (base + list.place.start) as *const [u64; 2];
        // SAFETY: it's in memory now. A file that lies about what is in there can break the
        // program, but so could its code.
        let (dynamic, needs) = unsafe { Dynamic::read(list, base) }?;
        if dynamic.writes_to_code {
            return Err("it was built without -fPIC".into());
        }
        let mut module = 0;
        if let Some(variables) = headers.thread_local() {
            module = self.modules.len();
            if module >= MODULES {
                return Err("too many libraries have thread-local variables".into());
            }
            self.modules.push(Module {
                start: (base + variables.place.start) as *const u8,
                length: variables.length as usize,
                size: (variables.place.end - variables.place.start) as usize,
                alignment: variables.alignment as usize,
                before: None,
            });
        }
        let path = [b"/", name.get()].concat();
        Ok(Library {
            path: CString::new(path).map_err(|_| "its name makes no sense")?,
            file: status.number,
            base,
            size: headers.size(),
            headers: headers.raw_headers().into(),
            dynamic,
            needs: RefCell::new(needs),
            is_global: Cell::new(is_global),
            module,
            is_ready: Cell::new(false),
        })
    }

    /// Loads everything that the libraries from this place on need, and what that needs.
    fn add_needed(&mut self, first: usize, is_global: bool) -> Result<(), Problem> {
        let mut next = first;
        while next < self.all.len() {
            let library = self.all[next];
            for need in library.needs.borrow_mut().iter_mut() {
                // SAFETY: `Dynamic::read` found it there.
                let name = unsafe { text(*need) };
                *need = self.add(name, is_global).map_err(|problem| {
                    let by = library.path.to_string_lossy();
                    match next {
                        0 => problem,
                        _ => format!("{problem} (needed by {by})"),
                    }
                })?;
            }
            next += 1;
        }
        Ok(())
    }

    /// A library and all that it needs, those that are closer first.
    fn family(&self, root: usize) -> Vec<usize> {
        let mut found = Vec::from([root]);
        let mut next = 0;
        while let Some(place) = found.get(next).copied() {
            for need in self.all[place].needs.borrow().iter() {
                if !found.contains(need) {
                    found.push(*need);
                }
            }
            next += 1;
        }
        found
    }

    /// Where a library that was opened with `root` looks for symbols.
    fn scope(&self, root: usize) -> Vec<usize> {
        let mut scope: Vec<_> = (0..self.all.len())
            .filter(|place| self.all[*place].is_global.get())
            .collect();
        for place in self.family(root) {
            if !self.all[place].is_global.get() {
                scope.push(place);
            }
        }
        scope
    }

    fn find_in(
        &self,
        scope: impl IntoIterator<Item = usize>,
        wanted: Wanted,
        for_what: Use,
    ) -> Option<(usize, &'static Symbol)> {
        // As in other systems, a weak one is as good as any.
        scope.into_iter().find_map(|place| {
            let symbol = self.all[place].find(wanted, for_what)?;
            Some((place, symbol))
        })
    }

    /// Puts the right addresses everywhere in a library.
    fn relocate(&self, place: usize, scope: &[usize]) -> Result<(), Problem> {
        let library = self.all[place];
        let (start, length) = library.dynamic.relative;
        // SAFETY: the list says that so many words are there.
        unsafe {
            relocate_relative(
                slice::from_raw_parts(non_null(start), length / 8),
                library.base,
            );
        }
        // Many in a row are for the same symbol.
        let mut last = None;
        for (start, length) in library.dynamic.relocations {
            let count = length / size_of::<Relocation>();
            // SAFETY: as above.
            for relocation in unsafe { slice::from_raw_parts(non_null(start), count) } {
                self.relocate_one(place, scope, relocation, &mut last)
                    .map_err(|problem| match place {
                        0 => problem,
                        _ => format!("{}: {problem}", library.path.to_string_lossy()),
                    })?;
            }
        }
        Ok(())
    }

    fn relocate_one(
        &self,
        own: usize,
        scope: &[usize],
        relocation: &Relocation,
        last: &mut Option<Last>,
    ) -> Result<(), Problem> {
        const NONE: u32 = 0;
        const WORD: u32 = 1;
        const COPY: u32 = 5;
        const ADDRESS: u32 = 6;
        const JUMP: u32 = 7;
        const RELATIVE: u32 = 8;
        const MODULE: u32 = 16;
        const OFFSET_IN_MODULE: u32 = 17;
        const OFFSET_FROM_THREAD: u32 = 18;

        let library = self.all[own];
        let to = library.base.wrapping_add(relocation.place) as *mut u64;
        // SAFETY: the linker made this list for memory of the library that it can write to.
        // Not all of it is aligned.
        let write = |value: u64| unsafe { to.write_unaligned(value) };
        match relocation.kind {
            NONE => return Ok(()),
            RELATIVE => {
                write(library.base.wrapping_add(relocation.more));
                return Ok(());
            }
            _ => {}
        }
        // Without a symbol, it's about the library itself.
        let mut found = Some((own, 0));
        let mut symbol = None;
        if relocation.symbol != 0 {
            let own_symbol = library.symbol(relocation.symbol as usize);
            let for_what = match relocation.kind {
                COPY | JUMP => Use::Contents,
                _ => Use::Address,
            };
            let is_strict = for_what == Use::Contents;
            let known = last.filter(|(number, strict, _)| {
                (*number, *strict) == (relocation.symbol, is_strict) && relocation.kind != COPY
            });
            let result = match known {
                Some((.., result)) => result,
                None if own_symbol.is_local() => Some((own, own_symbol)),
                None => {
                    let wanted = Wanted::new(library.name_of(own_symbol));
                    let first = library.dynamic.is_symbolic.then_some(own);
                    // The copy is of what another one has.
                    let skipped = usize::from(relocation.kind == COPY);
                    let scope = scope.iter().copied().skip(skipped);
                    self.find_in(first.into_iter().chain(scope), wanted, for_what)
                }
            };
            *last = Some((relocation.symbol, is_strict, result));
            if result.is_none() && !own_symbol.is_weak() {
                let name = String::from_utf8_lossy(library.name_of(own_symbol));
                return Err(format!("nothing has {name}"));
            }
            found = result.map(|(place, symbol)| (place, symbol.value));
            symbol = result.map(|(_, symbol)| symbol);
            if symbol.is_some_and(|symbol| symbol.kind() == Symbol::CHOSEN_AT_START) {
                return Err("it chooses functions at the start, which Minux doesn't do".into());
            }
        }
        let address = match (found, symbol) {
            (Some((place, _)), Some(symbol)) => self.all[place].address(symbol),
            (Some(_), None) => library.base,
            (None, _) => 0,
        };
        match relocation.kind {
            WORD => write(address.wrapping_add(relocation.more)),
            ADDRESS | JUMP => write(address),
            COPY => {
                let size = library.symbol(relocation.symbol as usize).size;
                if let Some(symbol) = symbol {
                    let size = size.min(symbol.size) as usize;
                    // SAFETY: the linker left so much room for it.
                    unsafe { copy_nonoverlapping(address as *const u8, to.cast(), size) };
                }
            }
            // Those of a weak one that nobody has are never used.
            MODULE => write(found.map_or(0, |(place, _)| self.all[place].module as u64)),
            OFFSET_IN_MODULE => {
                write(found.map_or(0, |(_, value)| value.wrapping_add(relocation.more)));
            }
            OFFSET_FROM_THREAD => {
                let Some((place, value)) = found else {
                    write(0);
                    return Ok(());
                };
                let module = self.all[place].module;
                let before = match (place, self.modules.get(module)) {
                    (0, _) => crate::tls::own_length(),
                    (_, Some(module)) if module.before.is_some() => {
                        module.before.expect("just checked")
                    }
                    _ => {
                        return Err(
                            "its thread-local variables only work if a program is linked with it"
                                .into(),
                        );
                    }
                };
                let value = value.wrapping_add(relocation.more);
                write(value.wrapping_sub(before as u64));
            }
            kind => return Err(format!("unknown relocation {kind}")),
        }
        Ok(())
    }

    /// What nobody has to change any more becomes read-only.
    fn finish(&self, place: usize) -> Result<(), Problem> {
        let library = self.all[place];
        for header in library.headers.as_chunks::<HEADER_SIZE>().0 {
            let word = |at: usize| u64::from_le_bytes(core::array::from_fn(|i| header[at + i]));
            const RELOCATED: u32 = 0x6474_e552;
            if word(0) as u32 == RELOCATED {
                let start = library.base + word(16);
                let end = start + word(40);
                let start = start - start % FRAME_SIZE;
                change(start, end - end % FRAME_SIZE, access::READ)?;
            }
        }
        Ok(())
    }

    /// Links those from this place on, which were opened with `root`.
    fn link(&self, first: usize, root: usize) -> Result<(), Problem> {
        let scope = self.scope(root);
        // The program comes last, because it copies variables from the others.
        for place in (first..self.all.len()).rev() {
            self.relocate(place, &scope)?;
        }
        for place in first.max(1)..self.all.len() {
            self.finish(place)?;
        }
        Ok(())
    }

    /// Which constructors have to run before a library can be used, in that order. They count
    /// as done from now on.
    fn take_constructors(&self, root: usize) -> Vec<&'static Library> {
        // Each comes after all that it needs. Where they need each other, one has to be first.
        let mut order = Vec::new();
        let mut stack = Vec::from([(root, 0)]);
        let mut seen = alloc::vec![false; self.all.len()];
        seen[root] = true;
        while let Some((place, next)) = stack.pop() {
            match self.all[place].needs.borrow().get(next).copied() {
                Some(need) => {
                    stack.push((place, next + 1));
                    if !seen[need] {
                        seen[need] = true;
                        stack.push((need, 0));
                    }
                }
                None => order.push(place),
            }
        }
        let libraries = order.into_iter().map(|place| self.all[place]);
        libraries
            .filter(|library| !library.is_ready.replace(true))
            .collect()
    }
}

/// So that an empty list can start at null.
fn non_null<T>(start: usize) -> *const T {
    match start {
        0 => core::ptr::dangling(),
        start => start as *const T,
    }
}

/// Moves addresses of the library itself, from the short form of that list.
///
/// # Safety
/// It must be the list of a library that is there.
unsafe fn relocate_relative(list: &[u64], base: u64) {
    let mut place = null_mut::<u64>();
    for entry in list {
        // SAFETY: that's what the list means: an address, or 63 bits for the words after the
        // last one.
        unsafe {
            let add = |place: *mut u64| {
                place.write_unaligned(place.read_unaligned().wrapping_add(base));
            };
            if entry & 1 == 0 {
                place = base.wrapping_add(*entry) as *mut u64;
                add(place);
                place = place.wrapping_add(1);
            } else {
                for bit in 0..63 {
                    if entry >> (bit + 1) & 1 != 0 {
                        add(place.wrapping_add(bit));
                    }
                }
                place = place.wrapping_add(63);
            }
        }
    }
}

/// Runs the constructors of libraries, and has [`stdlib::exit`] run what they do at the end. The
/// caller may not have the lock, since they can start threads.
fn construct(libraries: &[&'static Library]) {
    type Function = unsafe extern "C" fn();
    extern "C" fn destruct(library: *mut c_void) {
        // SAFETY: that's what is passed below.
        let Library { dynamic, .. } = unsafe { &*library.cast::<Library>() };
        let (start, length) = dynamic.destructors;
        // SAFETY: as in `construct`.
        unsafe {
            for function in slice::from_raw_parts(non_null::<Function>(start), length / 8)
                .iter()
                .rev()
            {
                function();
            }
            if dynamic.last != 0 {
                core::mem::transmute::<usize, Function>(dynamic.last)();
            }
        }
    }
    for library in libraries {
        let dynamic = &library.dynamic;
        if dynamic.destructors.1 != 0 || dynamic.last != 0 {
            let library: *const Library = *library;
            stdlib::at_exit(destruct, library.cast_mut().cast());
        }
        let (start, length) = dynamic.constructors;
        // SAFETY: the library has its functions there, and is ready for them. They have the
        // arguments of `main` on Linux, but nobody should rely on that.
        unsafe {
            if dynamic.first != 0 {
                core::mem::transmute::<usize, Function>(dynamic.first)();
            }
            for function in slice::from_raw_parts(non_null::<Function>(start), length / 8) {
                function();
            }
        }
    }
}

/// Loads what the program was linked with. This does nothing for a program without shared
/// libraries.
///
/// # Safety
/// Call this once, before the program has a second thread.
///
/// # Errors
/// It has told the user already what is wrong.
#[allow(clippy::result_unit_err)]
pub unsafe fn load() -> Result<(), ()> {
    // The linker makes this if a program uses shared libraries.
    let list = place_of_symbol!("_DYNAMIC");
    if list == 0 {
        return Ok(());
    }
    let result = LIBRARIES.with(|libraries| {
        // SAFETY: the linker put it there.
        let (dynamic, needs) = unsafe { Dynamic::read(list as *const _, 0) }?;
        libraries.all.push(Box::leak(Box::new(Library {
            path: CString::default(),
            file: 0,
            base: 0,
            size: 0,
            headers: Vec::new(),
            dynamic,
            needs: RefCell::new(needs),
            is_global: Cell::new(true),
            module: 0,
            is_ready: Cell::new(true),
        })));
        libraries.modules.push(Module {
            start: null(),
            length: 0,
            size: 0,
            alignment: 1,
            before: Some(crate::tls::own_length()),
        });
        libraries.add_needed(0, true)?;
        // From here on, every new thread has their variables.
        let mut room = crate::tls::own_length();
        BEFORE[0].store(room, Ordering::Relaxed);
        for (number, module) in libraries.modules.iter_mut().enumerate().skip(1) {
            room = (room + module.size).next_multiple_of(module.alignment);
            module.before = Some(room);
            BEFORE[number].store(room, Ordering::Relaxed);
        }
        ROOM.store(room, Ordering::Relaxed);
        // The linker script has these around what nobody writes to later.
        let start = place_of_symbol!("__relocated_start");
        let end = place_of_symbol!("__relocated_end");
        change(start, end, access::READ_WRITE)?;
        libraries.link(0, 0)?;
        change(start, end, access::READ)
    });
    result.map_err(|problem| {
        let program = rt::start::page().arguments().next();
        let program = program.and_then(|name| name.to_str().ok()).unwrap_or("?");
        let text = format!("{program}: {problem}\n");
        match descriptors::get(2) {
            Ok(errors) => drop(descriptors::write_to(&errors, text.as_bytes())),
            Err(_) => output(text.as_bytes()),
        }
    })
}

/// Runs the constructors of the libraries that [`load`] loaded.
pub(crate) fn run_constructors() {
    let order = LIBRARIES.with(|libraries| match libraries.all.is_empty() {
        true => Vec::new(),
        false => libraries.take_constructors(0),
    });
    construct(&order);
}

// Thread-local variables.

/// How much a thread needs for all variables that it has from the start, those of the program
/// included. 0 if there are only those.
pub fn room() -> usize {
    ROOM.load(Ordering::Relaxed)
}

/// The largest alignment of any library's variables.
pub fn alignment() -> usize {
    LIBRARIES.with(|libraries| {
        let used = libraries.modules.iter().filter(|m| m.before.is_some());
        used.map(|module| module.alignment).max().unwrap_or(1)
    })
}

/// Gives a new thread the first values of the libraries' variables. The rest is zeros already.
///
/// # Safety
/// `pointer` must be what `fs` will point to, with [`room`] before it.
pub unsafe fn fill(pointer: usize) {
    LIBRARIES.with(|libraries| {
        for module in libraries.modules.iter().skip(1) {
            if let Some(before) = module.before {
                let to = (pointer - before) as *mut u8;
                // SAFETY: the caller guarantees it.
                unsafe { copy_nonoverlapping(module.start, to, module.length) };
            }
        }
    });
}

#[repr(C)]
struct Variable {
    module: usize,
    offset: usize,
}

/// The compiler calls this to find a thread-local variable of a library.
///
/// # Safety
/// The dynamic linker, so this module, must have filled in the argument.
#[unsafe(no_mangle)]
unsafe extern "C" fn __tls_get_addr(variable: *const Variable) -> *mut c_void {
    // SAFETY: the caller guarantees it.
    let Variable { module, offset } = unsafe { variable.read() };
    let start = match BEFORE[module].load(Ordering::Relaxed) {
        0 => own_variables(module),
        before => threads::pointer() - before,
    };
    start.wrapping_add(offset) as *mut c_void
}

/// Where the calling thread has the variables of a library that came later. It gets them now
/// if it never used any.
#[cold]
fn own_variables(module: usize) -> usize {
    let _lock = hold();
    let own = &threads::current().variables;
    // SAFETY: only this thread uses it, and nothing in here comes back to it.
    let own = unsafe { &mut *own.get() };
    if own.len() <= module {
        own.resize(module + 1, null_mut());
    }
    if own[module].is_null() {
        own[module] = LIBRARIES.with(|libraries| {
            let module = &libraries.modules[module];
            let start = heap::allocate(module.size.max(1), module.alignment);
            assert!(!start.is_null(), "no memory for thread-local variables");
            // SAFETY: the block is new and that large.
            unsafe {
                start.write_bytes(0, module.size);
                copy_nonoverlapping(module.start, start, module.length);
            }
            start
        });
    }
    own[module] as usize
}

// Opening libraries while the program runs. `modules` has the functions for C.

/// What `dlopen` returns.
pub type Handle = *mut c_void;

/// Loads a library and all that it needs, or finds it, or without a path the program itself.
pub fn open_library(
    path: Option<&[u8]>,
    is_global: bool,
    only_loaded: bool,
) -> Result<Handle, Problem> {
    let (handle, order) = LIBRARIES.with(|libraries| {
        if libraries.all.is_empty() {
            return Err("this program was built without shared libraries".into());
        }
        let first = libraries.all.len();
        let modules = libraries.modules.len();
        let root = match path {
            None => 0,
            Some(path) if only_loaded => {
                let name = path.rsplit(|byte| *byte == b'/').next();
                let mut all = libraries.all.iter();
                let place = all.position(|library| library.own_name() == name);
                place.ok_or("not loaded")?
            }
            Some(path) => libraries.add(path, is_global)?,
        };
        if root >= first {
            let result = libraries
                .add_needed(first, is_global)
                .and_then(|()| libraries.link(first, root));
            if let Err(problem) = result {
                // Their addresses are lost, but nothing uses them, and no thread has any of
                // their variables yet.
                libraries.all.truncate(first);
                libraries.modules.truncate(modules);
                return Err(problem);
            }
        } else if is_global {
            for place in libraries.family(root) {
                libraries.all[place].is_global.set(true);
            }
        }
        let handle: Handle = (&raw const *libraries.all[root]).cast_mut().cast();
        Ok((handle, libraries.take_constructors(root)))
    })?;
    construct(&order);
    Ok(handle)
}

/// Which place a handle has, if it's one.
fn place_of(libraries: &Libraries, handle: Handle) -> Option<usize> {
    let is_it = |library: &&'static Library| (&raw const **library).cast() == handle.cast_const();
    libraries.all.iter().position(is_it)
}

/// Finds a symbol in a library and what it needs, or with null in all that everyone sees.
pub fn find_symbol(handle: Handle, name: &[u8]) -> Result<*const c_void, Problem> {
    let found = LIBRARIES.with(|libraries| {
        let scope = if handle.is_null() {
            (0..libraries.all.len())
                .filter(|place| libraries.all[*place].is_global.get())
                .collect()
        } else {
            match place_of(libraries, handle) {
                // The program stands for all that everyone sees.
                Some(0) => libraries.scope(0),
                Some(place) => libraries.family(place),
                None => return Err("that isn't a library".into()),
            }
        };
        let found = libraries.find_in(scope, Wanted::new(name), Use::Address);
        found
            .map(|(place, symbol)| {
                let library = libraries.all[place];
                (library.module, library.address(symbol), *symbol)
            })
            .ok_or_else(|| format!("nothing has {}", String::from_utf8_lossy(name)))
    });
    let (module, address, symbol) = found?;
    if symbol.kind() != Symbol::THREAD_LOCAL {
        return Ok(address as *const c_void);
    }
    let variable = Variable {
        module,
        offset: symbol.value as usize,
    };
    // SAFETY: the library has this variable.
    Ok(unsafe { __tls_get_addr(&raw const variable) })
}

/// A `Dl_info`.
#[repr(C)]
pub struct Info {
    path: *const c_char,
    base: *const c_void,
    name: *const c_char,
    address: *const c_void,
}

/// Says which library an address is in, and what is there. Knows nothing about the program
/// itself.
///
/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn dladdr(address: *const c_void, result: *mut Info) -> c_int {
    let address = address as u64;
    LIBRARIES.with(|libraries| {
        let is_in = |library: &&&'static Library| {
            (library.base..library.base + library.size).contains(&address)
        };
        let Some(library) = libraries.all.iter().find(is_in) else {
            return 0;
        };
        let symbol = library.symbol_at(address);
        let info = Info {
            path: library.path.as_ptr(),
            base: library.base as *const c_void,
            name: symbol.map_or(null(), |symbol| library.name_of(symbol).as_ptr().cast()),
            address: symbol.map_or(null(), |symbol| library.address(symbol) as *const c_void),
        };
        // SAFETY: the caller guarantees it.
        unsafe { result.write(info) };
        1
    })
}

/// A `struct dl_phdr_info`.
#[repr(C)]
struct Loaded {
    base: u64,
    path: *const c_char,
    headers: *const c_void,
    count: u16,
    added: u64,
    removed: u64,
    module: usize,
    variables: *mut c_void,
}

/// The program's own headers aren't in memory. This says as much as those who ask want to know:
/// where it is, and where it has the tables for exceptions.
fn own_headers() -> [[u64; HEADER_SIZE / 8]; 2] {
    const LOAD: u64 = 1;
    const EXCEPTIONS: u64 = 0x6474_e550;
    const READ_AND_EXECUTE: u64 = 5 << 32;
    // These are from the script, too, and 0 if there are none.
    let start = place_of_symbol!("__eh_frame_hdr_start");
    let length = place_of_symbol!("__eh_frame_hdr_end").saturating_sub(start);
    let header =
        |kind, start, length| [kind | READ_AND_EXECUTE, 0, start, start, length, length, 1];
    [
        header(LOAD, PROGRAM.start, PROGRAM.end - PROGRAM.start),
        header(EXCEPTIONS, start, length),
    ]
}

/// Calls a function for the program and each library, until that returns something other than 0.
/// C++ finds the tables for exceptions this way.
///
/// # Safety
/// The function must take such arguments.
#[unsafe(no_mangle)]
unsafe extern "C" fn dl_iterate_phdr(
    function: unsafe extern "C" fn(*mut Loaded, usize, *mut c_void) -> c_int,
    argument: *mut c_void,
) -> c_int {
    let own = own_headers();
    // The function must not run with the list in use.
    let count = if own[1][2] == 0 { 1 } else { own.len() };
    let mut all = VecDeque::from([(0, c"".as_ptr(), own.as_ptr().cast::<c_void>(), count, 0)]);
    LIBRARIES.with(|libraries| {
        all.extend(libraries.all.iter().skip(1).map(|library| {
            let count = library.headers.len() / HEADER_SIZE;
            let headers = library.headers.as_ptr().cast();
            (
                library.base,
                library.path.as_ptr(),
                headers,
                count,
                library.module,
            )
        }));
    });
    let added = all.len() as u64;
    for (base, path, headers, count, module) in all {
        let mut loaded = Loaded {
            base,
            path,
            headers,
            count: count as u16,
            added,
            removed: 0,
            module,
            variables: null_mut(),
        };
        // SAFETY: the caller guarantees it.
        let result = unsafe { function(&raw mut loaded, size_of::<Loaded>(), argument) };
        if result != 0 {
            return result;
        }
    }
    0
}

const _: () = assert!(offset_of!(Loaded, added) == 32 && size_of::<Loaded>() == 64);
const _: () = assert!(size_of::<Symbol>() == 24 && size_of::<Relocation>() == 24);
