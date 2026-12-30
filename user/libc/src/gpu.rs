//! The graphics card as a file, which is how Linux has it: `/dev/dri/renderD128`. Mesa and
//! libdrm ask that for everything with `ioctl`, and here [`rt::gpu3d`] does it. What the
//! structures and numbers mean is in Linux's `virtgpu_drm.h`.
//!
//! The file is only there for programs that were handed the card, or that can ask the user for
//! it. Those ask when they open it, see [`wants`]. Each time that one opens
//! it, that's a connection of its own to the driver.
//!
//! A buffer can become a file of its own, as with Linux's dma-buf: a [`Picture`]. A program
//! sends that to the compositor, which can use it as a buffer of its own connection.
//!
//! This says that it's an old version of Linux's driver, before that had fences. Then Mesa
//! makes a tiny buffer after each batch of commands, and waits for that.

use crate::{
    Local,
    descriptors::{self, Open, What},
    files::{Failure, Name},
    heap, lock, wants,
};
use abi::{Error, FRAME_SIZE, kind};
use alloc::{
    collections::BTreeMap,
    rc::{Rc, Weak},
    vec::Vec,
};
use core::{
    cell::{Cell, RefCell},
    num::NonZeroU32,
    ptr, slice,
};
use rt::{
    Endpoint, Notification,
    gpu3d::{self, Gpu, MOST_AT_ONCE, MOST_PAGES, Part, Shape},
    object::{delete, make},
    pool::USABLE,
    shell::GPU,
    start,
};

const NAME: &[u8] = b"dev/dri/renderD128";
/// Linux's number for it, as `makedev(226, 128)`.
pub const DEVICE: u64 = 226 << 8 | 128;

/// Nothing else in a program uses addresses from here on, up to [`MOST_OPEN`] connections.
const START: u64 = 0x60_0000_0000;
const ROOM: u64 = MOST_PAGES * FRAME_SIZE;
const MOST_OPEN: u32 = 8;

/// What `mmap` takes for the first page. Zero would look like a mistake.
const FIRST_OFFSET: u64 = 1 << 32;

/// How long a program sleeps at most before it asks the driver again, in milliseconds.
/// Another thread may have taken the news.
const CHECK_EVERY: NonZeroU32 = NonZeroU32::new(10).unwrap();

pub(crate) fn is_card(name: &Name) -> bool {
    name.get() == NAME && (start::capability(GPU).is_ok() || wants::has_gpu())
}

/// What the user said yes to.
static GRANT: Local<Option<Endpoint>> = Local::new(None);

/// The way to connect. If the program has none, this asks the user first.
fn may_draw() -> Result<Endpoint, Failure> {
    if let Ok(own) = start::capability(GPU) {
        return Ok(Endpoint(own));
    }
    if let Some(grant) = GRANT.with(|grant| *grant) {
        return Ok(grant);
    }
    // Another thread can have got it in the meantime.
    let new = wants::gpu()?;
    GRANT.with(|grant| {
        *grant = grant.or(new);
        grant.ok_or(Failure::NotAllowed)
    })
}

/// Pages one after another, by their number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    first: u64,
    count: u64,
}

/// Which pages nothing uses.
#[derive(Default)]
struct Free {
    /// In order, and with something between them.
    ranges: Vec<Range>,
}

impl Free {
    fn take(&mut self, count: u64) -> Option<Range> {
        let fitting = self.ranges.iter_mut().filter(|range| range.count >= count);
        // The smallest, so that large ones stay whole.
        let from = fitting.min_by_key(|range| range.count)?;
        let taken = Range {
            first: from.first,
            count,
        };
        from.first += count;
        from.count -= count;
        self.ranges.retain(|range| range.count > 0);
        Some(taken)
    }

    fn put(&mut self, new: Range) {
        if new.count == 0 {
            return;
        }
        let next = self.ranges.partition_point(|range| range.first < new.first);
        self.ranges.insert(next, new);
        self.ranges.dedup_by(|next, range| {
            let is_next = range.first + range.count == next.first;
            if is_next {
                range.count += next.count;
            }
            is_next
        });
    }
}

struct Buffer {
    /// What the program calls it, while it does.
    handle: Option<u32>,
    /// How many [`Picture`]s there are of it.
    pictures: usize,
    size: u32,
    pages: Range,
    /// The last thing that the card does with it.
    last: u64,
}

struct State {
    gpu: Gpu,
    free: Free,
    /// Pages that are free once the card is done with these numbers. They are in order.
    leaving: Vec<(u64, Range)>,
    /// The resources, by the handles that the program uses.
    handles: BTreeMap<u32, u32>,
    /// By the resource.
    buffers: BTreeMap<u32, Buffer>,
    next_handle: u32,
    /// The last thing that the card was asked to do, and that is known to be done.
    last: u64,
    done: u64,
    /// What the card says about itself.
    description: Vec<u8>,
}

/// A connection.
pub struct Card {
    /// Always there, up to the end.
    state: RefCell<Option<State>>,
    news: Notification,
    place: u32,
    /// Only for the first [`Self::set_up`].
    has_context: Cell<bool>,
}

/// Which places have a connection, as bits.
static PLACES: Local<u32> = Local::new(0);
/// Those that are open, the oldest first.
static CARDS: Local<Vec<Weak<Card>>> = Local::new(Vec::new());
/// What is mapped, by its address. A mapping keeps the connection.
static MAPPINGS: Local<Vec<(usize, Rc<Card>)>> = Local::new(Vec::new());

fn failure(why: gpu3d::Failure) -> Failure {
    match why {
        gpu3d::Failure::NoCard => Failure::NotFound,
        gpu3d::Failure::Busy => Failure::Busy,
        gpu3d::Failure::Kernel(Error::OutOfMemory) => Failure::NoMemory,
        gpu3d::Failure::Refused | gpu3d::Failure::Kernel(_) => Failure::Broken,
    }
}

impl From<gpu3d::Failure> for Failure {
    fn from(why: gpu3d::Failure) -> Self {
        failure(why)
    }
}

fn page_count(size: u32) -> u64 {
    u64::from(size).div_ceil(FRAME_SIZE)
}

impl State {
    /// Whether the card is done with this.
    fn is_done(&mut self, number: u64) -> Result<bool, Failure> {
        if number > self.done && self.gpu.is_done(number)? {
            self.done = number;
        }
        Ok(number <= self.done)
    }

    fn started(&mut self, number: u64) -> u64 {
        self.last = self.last.max(number);
        number
    }

    /// Takes back the pages that the card is done with.
    fn collect(&mut self) -> Result<(), Failure> {
        while let Some(&(number, range)) = self.leaving.first()
            && self.is_done(number)?
        {
            self.leaving.remove(0);
            self.free.put(range);
        }
        Ok(())
    }

    /// Returns pages, or what to wait for before there could be some.
    fn try_take(&mut self, count: u64) -> Result<Result<Range, u64>, Failure> {
        self.collect()?;
        if let Some(range) = self.free.take(count) {
            return Ok(Ok(range));
        }
        // Whole regions, because the rest of one would be lost.
        let more = count.next_multiple_of(USABLE);
        match self.gpu.grow(heap::source().1, more) {
            Ok(first) => {
                self.free.put(Range { first, count: more });
                self.free.take(count).map(Ok).ok_or(Failure::NoMemory)
            }
            Err(why) => {
                let oldest = self.leaving.first().ok_or(failure(why))?;
                Ok(Err(oldest.0))
            }
        }
    }

    fn resource(&self, handle: u32) -> Result<u32, Failure> {
        self.handles.get(&handle).copied().ok_or(Failure::NotFound)
    }

    fn buffer(&mut self, handle: u32) -> Result<&mut Buffer, Failure> {
        let resource = self.resource(handle)?;
        self.buffers.get_mut(&resource).ok_or(Failure::NotFound)
    }

    /// Returns the handle of a buffer. There is never more than one, as with Linux.
    fn handle(&mut self, resource: u32) -> Result<u32, Failure> {
        let buffer = self.buffers.get_mut(&resource).ok_or(Failure::NotFound)?;
        Ok(*buffer.handle.get_or_insert_with(|| {
            let handle = self.next_handle;
            self.next_handle += 1;
            self.handles.insert(handle, resource);
            handle
        }))
    }

    /// Lets go of a buffer if nothing in the program has it any more.
    fn tidy(&mut self, resource: u32) -> Result<(), Failure> {
        let is_used = |buffer: &Buffer| buffer.handle.is_some() || buffer.pictures > 0;
        if self.buffers.get(&resource).is_none_or(is_used) {
            return Ok(());
        }
        let old = self.buffers.remove(&resource).ok_or(Failure::NotFound)?;
        let number = self.gpu.forget(resource)?;
        self.started(number);
        if old.pages.count > 0 {
            self.leaving.push((number, old.pages));
        }
        Ok(())
    }
}

impl Card {
    pub fn open() -> Result<Rc<Self>, Failure> {
        let may_draw = may_draw()?;
        let pool = heap::pool().ok_or(Failure::NoMemory)?;
        let (space, memory) = heap::source();
        let place = PLACES.with(|places| {
            let place = places.trailing_ones();
            (place < MOST_OPEN).then(|| {
                *places |= 1 << place;
                place
            })
        });
        let place = place.ok_or(Failure::TooManyOpen)?;
        let start = START + u64::from(place) * ROOM;
        let connect = || {
            let news = Notification(make(memory, kind::NOTIFICATION)?);
            // SAFETY: nothing else uses these addresses, and the last connection there is
            // closed, because its place is free.
            unsafe { Gpu::connect(may_draw, (news, 1), space, pool, start) }
                .map(|gpu| (gpu, news))
                .inspect_err(|_| {
                    let _ = delete(news.0);
                })
        };
        let (gpu, news) = connect().map_err(|why| {
            PLACES.with(|places| *places &= !(1 << place));
            failure(why)
        })?;
        let card = Rc::new(Self {
            state: RefCell::new(Some(State {
                gpu,
                free: Free::default(),
                leaving: Vec::new(),
                handles: BTreeMap::new(),
                buffers: BTreeMap::new(),
                next_handle: 1,
                last: 0,
                done: 0,
                description: Vec::new(),
            })),
            news,
            place,
            has_context: Cell::new(false),
        });
        card.describe()?;
        CARDS.with(|all| {
            all.retain(|card| card.strong_count() > 0);
            all.push(Rc::downgrade(&card));
        });
        Ok(card)
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> Result<R, Failure>) -> Result<R, Failure> {
        f(self.state.borrow_mut().as_mut().ok_or(Failure::Broken)?)
    }

    fn start(&self) -> u64 {
        START + u64::from(self.place) * ROOM
    }

    fn address(&self, page: u64) -> *mut u8 {
        (self.start() + page * FRAME_SIZE) as *mut u8
    }

    /// Waits until the card is done with something. Other threads can go on meanwhile.
    fn wait(&self, number: u64) -> Result<(), Failure> {
        while !self.with(|state| state.is_done(number))? {
            let _paused = lock::pause();
            match self.news.wait_for(CHECK_EVERY) {
                Ok(_) | Err(Error::TimedOut) => {}
                Err(_) => return Err(Failure::Broken),
            }
        }
        Ok(())
    }

    fn take(&self, count: u64) -> Result<Range, Failure> {
        loop {
            match self.with(|state| state.try_take(count))? {
                Ok(range) => return Ok(range),
                Err(number) => self.wait(number)?,
            }
        }
    }

    fn describe(&self) -> Result<(), Failure> {
        let size = self.with(|state| Ok(state.gpu.kind().size))?;
        let pages = self.take(page_count(size))?;
        let number = self.with(|state| {
            let number = state.gpu.describe(pages.first)?;
            Ok(state.started(number))
        })?;
        self.wait(number)?;
        // SAFETY: that much is there, and the card is done with it.
        let bytes = unsafe { slice::from_raw_parts(self.address(pages.first), size as usize) };
        self.with(|state| {
            state.description = bytes.into();
            state.free.put(pages);
            Ok(())
        })
    }

    /// Maps a buffer. All of them always are, so this only says where.
    pub fn map(self: &Rc<Self>, offset: u64, length: usize) -> Result<*mut u8, Failure> {
        let page = offset.checked_sub(FIRST_OFFSET).map(|at| at / FRAME_SIZE);
        let page = page.ok_or(Failure::BadArgument)?;
        self.with(|state| {
            let fits = |buffer: &Buffer| {
                buffer.pages.first == page
                    && length as u64 <= buffer.pages.count * FRAME_SIZE
                    && buffer.pages.count > 0
            };
            let any = state.buffers.values().any(fits);
            any.then_some(()).ok_or(Failure::BadArgument)
        })?;
        let start = self.address(page);
        MAPPINGS.with(|all| all.push((start as usize, self.clone())));
        Ok(start)
    }

    fn create(&self, new: &mut Create) -> Result<(), Failure> {
        fn small<T: TryFrom<u32>>(number: u32) -> Result<T, Failure> {
            number.try_into().map_err(|_| Failure::BadArgument)
        }
        let shape = Shape {
            target: small(new.target)?,
            format: small(new.format)?,
            bind: new.bind,
            width: new.width,
            height: small(new.height)?,
            depth: small(new.depth)?,
            layers: small(new.array_size)?,
            last_level: small(new.last_level)?,
            samples: small(new.samples)?,
            flags: small(new.flags)?,
        };
        let pages = match page_count(new.size) {
            // Pictures with several samples are only on the card.
            0 => Range { first: 0, count: 0 },
            count => self.take(count)?,
        };
        if pages.count > 0 {
            // Linux promises zeros. Another buffer may have been there.
            // SAFETY: nothing uses these pages, and they are mapped.
            unsafe {
                let length = (pages.count * FRAME_SIZE) as usize;
                self.address(pages.first).write_bytes(0, length);
            }
        }
        self.with(|state| {
            let resource = match state.gpu.make(shape, pages.first, pages.count) {
                Ok(resource) => resource,
                Err(why) => {
                    state.free.put(pages);
                    return Err(why.into());
                }
            };
            let buffer = Buffer {
                handle: None,
                pictures: 0,
                size: new.size,
                pages,
                // Mesa waits for a new one to wait for everything before it.
                last: state.last,
            };
            state.buffers.insert(resource, buffer);
            (new.handle, new.resource) = (state.handle(resource)?, resource);
            Ok(())
        })
    }

    fn close(&self, handle: u32) -> Result<(), Failure> {
        self.with(|state| {
            let resource = state.handles.remove(&handle);
            let resource = resource.ok_or(Failure::BadArgument)?;
            if let Some(buffer) = state.buffers.get_mut(&resource) {
                buffer.handle = None;
            }
            state.tidy(resource)
        })
    }

    /// Uses what `capability` stands for, and returns the resource. Whoever calls this has to
    /// add a handle or a picture.
    fn take_picture(&self, capability: u64) -> Result<u32, Failure> {
        self.with(|state| {
            let (resource, size) = state.gpu.take(Endpoint(capability))?;
            // It may be here already, or even be from here.
            state.buffers.entry(resource).or_insert(Buffer {
                handle: None,
                pictures: 0,
                size,
                pages: Range { first: 0, count: 0 },
                last: 0,
            });
            Ok(resource)
        })
    }

    /// Makes a file from a buffer.
    fn export(self: &Rc<Self>, handle: u32, flags: u32) -> Result<i32, Failure> {
        let (resource, capability) = self.with(|state| {
            let resource = state.resource(handle)?;
            // What another program handed over is not for the next one.
            let capability = state.gpu.hand_over(resource)?;
            Ok((resource, capability))
        })?;
        let picture = Picture::new(self.clone(), resource, capability)?;
        let open = Open::new(What::Picture(picture), true, flags & 2 != 0);
        descriptors::add(Rc::new(open))
    }

    /// Makes a buffer from a file.
    fn import(&self, number: i32) -> Result<u32, Failure> {
        let open = descriptors::get(number)?;
        let What::Picture(picture) = &open.what else {
            return Err(Failure::BadArgument);
        };
        let resource = match ptr::eq(&*picture.card, self) {
            true => picture.resource,
            false => self.take_picture(picture.capability)?,
        };
        self.with(|state| state.handle(resource))
    }

    /// # Safety
    /// What `run` points to must be there.
    unsafe fn run(&self, run: &Run) -> Result<(), Failure> {
        /// Fences as files, which only newer versions have.
        const FENCES: u32 = 1 | 2;
        if run.flags & FENCES != 0 || run.ring != 0 && run.flags != 0 {
            return Err(Failure::BadArgument);
        }
        let count = page_count(run.size);
        if count > MOST_AT_ONCE {
            return Err(Failure::NoMemory);
        }
        // SAFETY: the caller guarantees that they are there, and C code always has them at
        // whole addresses.
        let handles = unsafe { list(run.handles as *const u32, run.handle_count) };
        self.with(|state| {
            let all = handles.iter().all(|h| state.handles.contains_key(h));
            all.then_some(()).ok_or(Failure::NotFound)
        })?;
        if count == 0 {
            return Ok(());
        }
        let pages = self.take(count)?;
        // SAFETY: the caller guarantees the first, and nothing uses these pages.
        unsafe {
            let from = run.commands as *const u8;
            ptr::copy_nonoverlapping(from, self.address(pages.first), run.size as usize);
        }
        self.with(|state| {
            let number = match state.gpu.run(pages.first, run.size.into()) {
                Ok(number) => state.started(number),
                Err(why) => {
                    state.free.put(pages);
                    return Err(why.into());
                }
            };
            state.leaving.push((number, pages));
            for handle in handles {
                state.buffer(*handle)?.last = number;
            }
            Ok(())
        })
    }

    fn transfer(&self, copy: &Transfer, to_card: bool) -> Result<(), Failure> {
        let small = |number: u32| u16::try_from(number).map_err(|_| Failure::BadArgument);
        let mut part = Part {
            resource: 0,
            level: copy.level.try_into().map_err(|_| Failure::BadArgument)?,
            x: copy.x,
            y: small(copy.y)?,
            z: small(copy.z)?,
            width: copy.width,
            height: small(copy.height)?,
            depth: small(copy.depth)?,
            offset: copy.offset,
            stride: copy.stride,
            layer_stride: copy.layer_stride,
        };
        self.with(|state| {
            part.resource = state.resource(copy.handle)?;
            let number = match to_card {
                true => state.gpu.to_card(part)?,
                false => state.gpu.from_card(part)?,
            };
            state.started(number);
            state.buffer(copy.handle)?.last = number;
            Ok(())
        })
    }

    /// # Safety
    /// `ask.to` must have room for `ask.size` bytes.
    unsafe fn tell(&self, ask: &Description) -> Result<(), Failure> {
        self.with(|state| {
            let kind = state.gpu.kind();
            if ask.set != kind.set || ask.version > kind.version {
                return Err(Failure::BadArgument);
            }
            let count = state.description.len().min(ask.size as usize);
            // SAFETY: the caller guarantees that there is room.
            unsafe { ptr::copy_nonoverlapping(state.description.as_ptr(), ask.to, count) };
            Ok(())
        })
    }

    fn parameter(&self, number: u64) -> Result<i32, Failure> {
        const HAS_3D: u64 = 1;
        const TELLS_SIZE: u64 = 2;
        /// Things that this doesn't have: memory of the card in the program, and so on.
        const MISSING: [u64; 3] = [3, 4, 5];
        const HAS_KINDS: u64 = 6;
        const KINDS: u64 = 7;
        match number {
            HAS_3D | TELLS_SIZE | HAS_KINDS => Ok(1),
            KINDS => self.with(|state| Ok(1 << state.gpu.kind().set)),
            _ if MISSING.contains(&number) => Ok(0),
            _ => Err(Failure::BadArgument),
        }
    }

    /// Chooses the kind of commands. There is only one here, and the connection has it.
    ///
    /// # Safety
    /// What `new` points to must be there.
    unsafe fn set_up(&self, new: &Context) -> Result<(), Failure> {
        const KIND: u64 = 1;
        // SAFETY: the caller guarantees it.
        let settings = unsafe { list(new.settings as *const [u64; 2], new.count) };
        let set = self.with(|state| Ok(state.gpu.kind().set))?;
        if settings.iter().any(|s| *s != [KIND, set.into()]) {
            return Err(Failure::BadArgument);
        }
        if self.has_context.replace(true) {
            return Err(Failure::Exists);
        }
        Ok(())
    }

    /// # Safety
    /// `argument` must be what the request says.
    pub unsafe fn control(self: &Rc<Self>, request: u64, argument: *mut u8) -> Result<(), Failure> {
        // SAFETY: the caller guarantees that it's a structure of the kind that the request
        // names, and nothing else uses it during the call.
        unsafe {
            // C has the number as 32 bits, and some callers extend the sign.
            match request as u32 {
                VERSION => (*argument.cast::<Version>()).fill(),
                GEM_CLOSE => self.close((*argument.cast::<[u32; 2]>())[0])?,
                GET_CAP => {
                    const PICTURES: u64 = 5;
                    let [what, answer] = &mut *argument.cast::<[u64; 2]>();
                    // Both directions. Nothing else that it could ask about is there.
                    *answer = if *what == PICTURES { 3 } else { 0 };
                }
                EXPORT => {
                    let [handle, flags, file] = &mut *argument.cast::<[u32; 3]>();
                    *file = self.export(*handle, *flags)? as u32;
                }
                IMPORT => {
                    let [handle, _, file] = &mut *argument.cast::<[u32; 3]>();
                    *handle = self.import(*file as i32)?;
                }
                MAP => {
                    let map = &mut *argument.cast::<Map>();
                    let first = self.with(|state| {
                        let pages = state.buffer(map.handle)?.pages;
                        let has_any = pages.count > 0;
                        has_any.then_some(pages.first).ok_or(Failure::BadArgument)
                    })?;
                    map.offset = FIRST_OFFSET + first * FRAME_SIZE;
                }
                RUN => self.run(&*argument.cast())?,
                GET_PARAMETER => {
                    let [number, to] = *argument.cast::<[u64; 2]>();
                    (to as *mut i32).write(self.parameter(number)?);
                }
                CREATE => self.create(&mut *argument.cast())?,
                GET_INFO => {
                    let info = &mut *argument.cast::<[u32; 4]>();
                    self.with(|state| {
                        info[1] = state.resource(info[0])?;
                        (info[2], info[3]) = (state.buffer(info[0])?.size, 0);
                        Ok(())
                    })?;
                }
                FROM_CARD => self.transfer(&*argument.cast(), false)?,
                TO_CARD => self.transfer(&*argument.cast(), true)?,
                WAIT => {
                    const ONLY_LOOK: u32 = 1;
                    let [handle, flags] = *argument.cast::<[u32; 2]>();
                    let last = self.with(|state| Ok(state.buffer(handle)?.last))?;
                    if flags & ONLY_LOOK == 0 {
                        self.wait(last)?;
                    } else if !self.with(|state| state.is_done(last))? {
                        return Err(Failure::Busy);
                    }
                }
                GET_DESCRIPTION => self.tell(&*argument.cast())?,
                SET_UP => self.set_up(&*argument.cast())?,
                _ => return Err(Failure::BadArgument),
            }
        }
        Ok(())
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            // SAFETY: a mapping would have kept this.
            let _ = unsafe { state.gpu.close() };
        }
        let _ = delete(self.news.0);
        PLACES.with(|places| *places &= !(1 << self.place));
    }
}

/// A buffer as a file. The buffer stays as long as this does.
pub struct Picture {
    card: Rc<Card>,
    resource: u32,
    /// For whoever gets this. See [`gpu3d::HAND_OVER`].
    capability: u64,
}

impl Picture {
    fn new(card: Rc<Card>, resource: u32, capability: u64) -> Result<Self, Failure> {
        card.with(|state| {
            let buffer = state.buffers.get_mut(&resource);
            buffer.ok_or(Failure::NotFound)?.pictures += 1;
            Ok(())
        })?;
        Ok(Self {
            card,
            resource,
            capability,
        })
    }

    /// Takes over what another program sent. This program must have the card open, and uses
    /// the picture there from now on, so that it stays.
    pub fn receive(capability: u64) -> Result<Self, Failure> {
        let card = CARDS.with(|all| all.iter().find_map(Weak::upgrade));
        let result = card.ok_or(Failure::NotSupported).and_then(|card| {
            let resource = card.take_picture(capability)?;
            Self::new(card, resource, capability)
        });
        if result.is_err() {
            let _ = delete(capability);
        }
        result
    }

    pub fn capability(&self) -> u64 {
        self.capability
    }

    pub fn size(&self) -> u64 {
        let size = self.card.with(|state| {
            let buffer = state.buffers.get(&self.resource);
            buffer.map(|b| b.size.into()).ok_or(Failure::NotFound)
        });
        size.unwrap_or(0)
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        let _ = delete(self.capability);
        // If the driver restarted, there is nothing to let go of.
        let _ = self.card.with(|state| {
            if let Some(buffer) = state.buffers.get_mut(&self.resource) {
                buffer.pictures -= 1;
            }
            state.tidy(self.resource)
        });
    }
}

/// Does something with the capability of a picture, if the file is one.
pub fn with_picture<T>(file: i32, f: impl FnOnce(Endpoint) -> T) -> Option<T> {
    let open = descriptors::get(file).ok()?;
    match &open.what {
        What::Picture(picture) => Some(f(Endpoint(picture.capability))),
        _ => None,
    }
}

/// Returns whether something of the card was mapped there. The connection goes when nothing
/// else has it any more.
pub fn unmap(start: usize) -> bool {
    let old = MAPPINGS.with(|all| {
        let i = all.iter().position(|(at, _)| *at == start)?;
        Some(all.swap_remove(i))
    });
    old.is_some()
}

/// # Safety
/// `start` must point to that many, or there are none.
unsafe fn list<'a, T>(start: *const T, count: u32) -> &'a [T] {
    match count {
        0 => &[],
        // SAFETY: the caller guarantees it.
        _ => unsafe { slice::from_raw_parts(start, count as usize) },
    }
}

/// A number for `ioctl` that takes a `T`, and changes it if `returns`.
const fn request<T>(number: u32, returns: bool) -> u32 {
    let direction = if returns { 3 } else { 1 };
    direction << 30 | (size_of::<T>() as u32) << 16 | (b'd' as u32) << 8 | number
}

const VERSION: u32 = request::<Version>(0, true);
const GEM_CLOSE: u32 = request::<[u32; 2]>(9, false);
const GET_CAP: u32 = request::<[u64; 2]>(0xc, true);
const EXPORT: u32 = request::<[u32; 3]>(0x2d, true);
const IMPORT: u32 = request::<[u32; 3]>(0x2e, true);
const MAP: u32 = request::<Map>(0x41, true);
const RUN: u32 = request::<Run>(0x42, true);
const GET_PARAMETER: u32 = request::<[u64; 2]>(0x43, true);
const CREATE: u32 = request::<Create>(0x44, true);
const GET_INFO: u32 = request::<[u32; 4]>(0x45, true);
const FROM_CARD: u32 = request::<Transfer>(0x46, true);
const TO_CARD: u32 = request::<Transfer>(0x47, true);
const WAIT: u32 = request::<[u32; 2]>(0x48, true);
const GET_DESCRIPTION: u32 = request::<Description>(0x49, true);
const SET_UP: u32 = request::<Context>(0x4b, true);

/// `drm_version`.
#[repr(C)]
struct Version {
    numbers: [i32; 3],
    /// Name, date and description: how much room there is, and where.
    texts: [(usize, *mut u8); 3],
}

impl Version {
    /// # Safety
    /// The texts must have as much room as it says.
    unsafe fn fill(&mut self) {
        // From 0.1.0 on, there would be fences.
        self.numbers = [0, 0, 1];
        let texts: [&[u8]; 3] = [b"virtio_gpu", b"0", b"virtio GPU"];
        for ((room, to), text) in self.texts.iter_mut().zip(texts) {
            if !to.is_null() {
                // SAFETY: the caller guarantees it.
                unsafe { ptr::copy_nonoverlapping(text.as_ptr(), *to, text.len().min(*room)) };
            }
            *room = text.len();
        }
    }
}

/// `drm_virtgpu_map`.
#[repr(C)]
struct Map {
    offset: u64,
    handle: u32,
    padding: u32,
}

/// `drm_virtgpu_execbuffer`.
#[repr(C)]
struct Run {
    flags: u32,
    size: u32,
    commands: u64,
    handles: u64,
    handle_count: u32,
    fence: i32,
    ring: u32,
    /// More about fences.
    unused: [u32; 7],
}

/// `drm_virtgpu_resource_create`.
#[repr(C)]
struct Create {
    target: u32,
    format: u32,
    bind: u32,
    width: u32,
    height: u32,
    depth: u32,
    array_size: u32,
    last_level: u32,
    samples: u32,
    flags: u32,
    handle: u32,
    resource: u32,
    size: u32,
    stride: u32,
}

/// `drm_virtgpu_3d_transfer_to_host`, and the same for the other direction.
#[repr(C)]
struct Transfer {
    handle: u32,
    x: u32,
    y: u32,
    z: u32,
    width: u32,
    height: u32,
    depth: u32,
    level: u32,
    offset: u32,
    stride: u32,
    layer_stride: u32,
}

/// `drm_virtgpu_get_caps`.
#[repr(C)]
struct Description {
    set: u32,
    version: u32,
    to: *mut u8,
    size: u32,
    padding: u32,
}

/// `drm_virtgpu_context_init`.
#[repr(C)]
struct Context {
    count: u32,
    padding: u32,
    settings: u64,
}
