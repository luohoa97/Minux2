//! Shows whether programs can use the graphics card of the computer around this one: a cube
//! that turns, drawn by that card. Without windows, it draws one picture and checks that.

#![no_std]
#![no_main]

mod cube;
mod virgl;

use abi::{Error, FRAME_SIZE, kind};
use core::fmt::{self, Write};
use cube::{COLORS, VERTICES, Vertex, color_of, cube};
use minux_libc::text;
use rt::{
    Endpoint, Notification, clock,
    gpu3d::{Failure, Gpu, MOST_PAGES, Part, Shape},
    object::make,
    pool::{Account, Supply},
    shell::{COMPOSITOR, GPU, MEMORY, POOL, SPACE},
    start::capability,
};
use virgl::{
    BGRX, BUFFER, Commands, DEPTH_24, FOR_DEPTH, FOR_DRAWING, FOR_VERTICES, TEXTURE, VERTEX,
};
use window::{Input, Window};

rt::entry!(main);

const SIZE: (u32, u32) = (480, 360);
const BACKGROUND: u32 = 0x18_1c_24;

/// Where the memory for the card is. Neither the C library nor anything else here uses
/// addresses like that. There is room for two connections.
const SHARED: u64 = 0x40_0000_0000;

/// The pages: commands, what the card can do, vertices, and the picture.
const COMMAND_PAGES: u64 = 2;
const DESCRIPTION: u64 = COMMAND_PAGES;
const DESCRIPTION_PAGES: u64 = 2;
const CORNERS: u64 = DESCRIPTION + DESCRIPTION_PAGES;
const PICTURE: u64 = CORNERS + 1;
const PIXELS: usize = (SIZE.0 * SIZE.1) as usize;
const PICTURE_PAGES: u64 = (4 * PIXELS as u64).div_ceil(FRAME_SIZE);
const _: () = assert!(VERTICES * VERTEX <= FRAME_SIZE as usize);

/// How long the card can take for one picture, in milliseconds.
const PATIENCE: u32 = 10_000;

/// Where the name of the real card is in virgl's second description of what it can do.
const NAME: usize = 696;
const NAME_LENGTH: usize = 64;

/// How long the window stays that only says why there is no 3D, in milliseconds.
const READING: u64 = 8000;

/// How many milliseconds one turn takes, and one nod.
const TURN: u64 = 6000;
const NOD: u64 = 10_000;

fn main(_: usize) -> u64 {
    let result = if capability(COMPOSITOR).is_ok() {
        show()
    } else {
        // SAFETY: nothing else ran yet, and there is one thread.
        let Ok((mut console, mut problems)) = (unsafe { text::start() }) else {
            return 2;
        };
        check(&mut console).inspect_err(|failure| {
            let _ = writeln!(problems, "gpu-test: {}", Why(*failure));
        })
    };
    result.is_err().into()
}

/// A failure in words.
struct Why(Failure);

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self.0 {
            Failure::NoCard => "this computer shares no graphics card for 3D",
            Failure::Busy => "the graphics card is busy",
            Failure::Refused => "the driver of the graphics card doesn't allow that",
            Failure::Kernel(Error::BadHandle) => "this program may not use the graphics card",
            Failure::Kernel(error) => return write!(f, "{error:?}"),
        })
    }
}

/// The cube on the card.
struct Scene {
    gpu: Gpu,
    /// The picture, and the vertices.
    picture: u32,
    corners: u32,
}

/// Connects to the card, with memory in one of the two places.
fn connect(place: u64) -> Result<Gpu, Failure> {
    let may_draw = Endpoint(capability(GPU)?);
    let news = Notification(make(capability(MEMORY)?, kind::NOTIFICATION)?);
    let pool = Account(capability(POOL)?);
    let start = SHARED + place * MOST_PAGES * FRAME_SIZE;
    // SAFETY: nothing else uses these addresses. Before there is another connection in the
    // same place, the last one gets closed.
    unsafe { Gpu::connect(may_draw, (news, 1), capability(SPACE)?, pool, start) }
}

impl Scene {
    fn new() -> Result<Self, Failure> {
        let mut gpu = connect(0)?;
        // It's gone for good, but that's one piece of memory each time the driver restarts.
        let supply = Supply::new(Account(capability(POOL)?));
        gpu.grow(&supply, PICTURE + PICTURE_PAGES)?;
        if u64::from(gpu.kind().size) > DESCRIPTION_PAGES * FRAME_SIZE {
            return Err(Failure::NoCard);
        }
        let described = gpu.describe(DESCRIPTION)?;
        let (width, height) = SIZE;
        let texture = Shape {
            target: TEXTURE,
            width,
            height: height as u16,
            depth: 1,
            layers: 1,
            ..Shape::default()
        };
        let picture = Shape {
            format: BGRX,
            bind: FOR_DRAWING,
            ..texture
        };
        let picture = gpu.make(picture, PICTURE, PICTURE_PAGES)?;
        let depth = Shape {
            format: DEPTH_24,
            bind: FOR_DEPTH,
            ..texture
        };
        let depth = gpu.make(depth, 0, 0)?;
        let corners = Shape {
            target: BUFFER,
            // Single bytes.
            format: 64,
            bind: FOR_VERTICES,
            width: FRAME_SIZE as u32,
            height: 1,
            depth: 1,
            layers: 1,
            ..Shape::default()
        };
        let corners = gpu.make(corners, CORNERS, 1)?;
        let scene = Self {
            gpu,
            picture,
            corners,
        };
        scene.wait(described)?;
        let mut commands = scene.commands();
        commands.set_up(SIZE, [picture, depth, corners]);
        scene.wait(scene.gpu.run(0, commands.bytes())?)?;
        Ok(scene)
    }

    fn wait(&self, number: u64) -> Result<(), Failure> {
        match self.gpu.wait(number, PATIENCE)? {
            true => Ok(()),
            false => Err(Failure::Busy),
        }
    }

    /// New commands in place of the last ones, which must be done.
    fn commands(&self) -> Commands {
        let room = (COMMAND_PAGES * FRAME_SIZE) as usize / size_of::<u32>();
        // SAFETY: these pages are only for commands, and there is one user at a time.
        unsafe { Commands::new(self.gpu.address(0).cast(), room) }
    }

    /// What the real card is called.
    fn name(&self) -> [u8; NAME_LENGTH] {
        if self.gpu.kind().set < 2 {
            return [0; NAME_LENGTH];
        }
        let start = self.gpu.address(DESCRIPTION);
        // SAFETY: the card wrote that before `new` returned, and doesn't write there again.
        unsafe { start.add(NAME).cast::<[u8; NAME_LENGTH]>().read() }
    }

    /// Lets the card draw the cube, and copies the picture.
    fn draw(&self, turn: f32, tilt: f32, pixels: &mut [u32; PIXELS]) -> Result<(), Failure> {
        let place = self.gpu.address(CORNERS).cast::<Vertex>();
        let wide = SIZE.0 as f32 / SIZE.1 as f32;
        for (i, vertex) in cube(turn, tilt, wide).enumerate() {
            // SAFETY: there is room for them, and the card is done with the last ones.
            unsafe { place.add(i).write_volatile(vertex) };
        }
        self.gpu.to_card(Part {
            resource: self.corners,
            width: (VERTICES * VERTEX) as u32,
            height: 1,
            depth: 1,
            ..Part::default()
        })?;
        let mut commands = self.commands();
        commands.clear(color_of(BACKGROUND));
        commands.draw(VERTICES as u32);
        let drawn = self.gpu.run(0, commands.bytes())?;
        let copied = self.gpu.from_card(Part {
            resource: self.picture,
            width: SIZE.0,
            height: SIZE.1 as u16,
            depth: 1,
            ..Part::default()
        })?;
        self.wait(drawn)?;
        self.wait(copied)?;
        // SAFETY: the card is done with it, and the picture has that many pixels.
        let picture = unsafe { &*self.gpu.address(PICTURE).cast::<[u32; PIXELS]>() };
        pixels.copy_from_slice(picture);
        Ok(())
    }
}

/// The pixels are too many for the stack.
fn pixels() -> &'static mut [u32; PIXELS] {
    static mut SPACE_FOR_PIXELS: [u32; PIXELS] = [0; PIXELS];
    let pixels = &raw mut SPACE_FOR_PIXELS;
    // SAFETY: `show` and `check` call this once, and only one of them runs.
    unsafe { &mut *pixels }
}

/// Text that ends with a zero, or at the end. Some have spaces around it.
fn text_of(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|byte| *byte == 0);
    str::from_utf8(&bytes[..end.unwrap_or(bytes.len())])
        .unwrap_or("?")
        .trim()
}

fn check(console: &mut text::Text) -> Result<(), Failure> {
    let failed = |_| Failure::Kernel(Error::Disconnected);
    let scene = Scene::new()?;
    writeln!(console, "3D by {}", text_of(&scene.name())).map_err(failed)?;
    let pixels = pixels();
    // One side fills the middle, and the corners show what is behind.
    scene.draw(0.0, 0.0, pixels)?;
    let (width, height) = SIZE;
    let middle = pixels[(height / 2 * width + width / 2) as usize] & 0xff_ff_ff;
    let corner = pixels[0] & 0xff_ff_ff;
    if (middle, corner) != (COLORS[0], BACKGROUND) {
        writeln!(console, "The picture is wrong: {middle:06x}, {corner:06x}").map_err(failed)?;
        return Err(Failure::Refused);
    }
    writeln!(console, "The card drew a cube").map_err(failed)?;
    // A half turn shows the back.
    scene.draw(core::f32::consts::PI, 0.0, pixels)?;
    let middle = pixels[(height / 2 * width + width / 2) as usize] & 0xff_ff_ff;
    if middle != COLORS[1] {
        writeln!(console, "The other side is wrong: {middle:06x}").map_err(failed)?;
        return Err(Failure::Refused);
    }
    writeln!(console, "And its back").map_err(failed)?;
    // Another connection must not reach any of that, even if it knows the number.
    let other = connect(1)?;
    let theirs = Part {
        resource: scene.picture,
        width: 1,
        height: 1,
        depth: 1,
        ..Part::default()
    };
    if other.from_card(theirs) != Err(Failure::Refused)
        || other.forget(scene.picture) != Err(Failure::Refused)
        || other.run(PICTURE, 4) != Err(Failure::Refused)
    {
        writeln!(console, "Another program could reach it!").map_err(failed)?;
        return Err(Failure::Refused);
    }
    writeln!(console, "Nobody else can reach it").map_err(failed)?;
    Ok(())
}

/// Shows the cube until someone closes the window.
fn show() -> Result<(), Failure> {
    let mut scene = Scene::new();
    let title = title(&scene);
    // SAFETY: this is the only one.
    let window = unsafe { Window::from_shell(title, SIZE) }?;
    let mut window = window.ok_or(Error::NoDevice)?;
    window.allow_resize()?;
    let pixels = pixels();
    pixels.fill(BACKGROUND);
    let start = clock();
    loop {
        while let Some(input) = window.next_input()? {
            if input == Input::Close {
                window.close()?;
                return Ok(());
            }
        }
        let now = clock();
        let angle = |time| (now % time) as f32 / time as f32 * 2.0 * core::f32::consts::PI;
        let drawn = match &scene {
            Ok(scene) => scene.draw(angle(TURN), angle(NOD), pixels),
            Err(_) => Ok(()),
        };
        if drawn == Err(Failure::Refused) {
            // The driver restarted, so the card has forgotten everything.
            if let Ok(old) = scene {
                // SAFETY: nothing uses its memory between two pictures.
                unsafe { old.gpu.close() }?;
            }
            scene = Ok(Scene::new()?);
            continue;
        }
        drawn?;
        window.show_picture(pixels)?;
        if let Err(failure) = scene {
            // There is only the title to read.
            rt::sleep(50);
            if now > start + READING {
                window.close()?;
                return Err(failure);
            }
        }
    }
}

/// Says in the window's title which card draws, or why none does.
fn title(scene: &Result<Scene, Failure>) -> &'static str {
    static mut TITLE: Title = Title {
        bytes: [0; 96],
        length: 0,
    };
    let title = &raw mut TITLE;
    // SAFETY: only `show` calls this, and only once.
    let title = unsafe { &mut *title };
    let _ = match scene {
        Ok(scene) => write!(title, "3D by {}", text_of(&scene.name())),
        Err(failure) => write!(title, "No 3D: {}", Why(*failure)),
    };
    text_of(&title.bytes)
}

struct Title {
    bytes: [u8; 96],
    length: usize,
}

impl fmt::Write for Title {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        // What doesn't fit is missing.
        let mut room = self.bytes[self.length..].iter_mut();
        for (place, byte) in room.by_ref().zip(text.bytes()) {
            *place = byte;
        }
        self.length = self.bytes.len().min(self.length + text.len());
        Ok(())
    }
}
