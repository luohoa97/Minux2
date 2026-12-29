//! Drawing the screen.

use super::{Buffer, Fault, Host, MAX_WIDTH, Server, Window, send};
use crate::{cursor, geometry::Rect, list::List};
use wayland::{protocol::callback_event, wire::Writer};

const BACKGROUND: u32 = 0x2b_3a_4a;

impl Server {
    /// Whether [`Self::frame`] has anything to do.
    pub fn needs_frame(&self) -> bool {
        let waits = |window| !self.surface(window).callbacks.is_empty();
        self.changed || self.windows.iter().any(waits)
    }

    /// Draws what changed, and tells clients that they can draw again. The host
    /// decides how often this happens. The time is in milliseconds.
    pub fn frame(&mut self, host: &mut impl Host, time: u32) {
        if core::mem::take(&mut self.changed) {
            // It misses everything since the last time it was its turn.
            let damage = core::mem::replace(&mut self.damage[self.picture], List::EMPTY);
            for area in damage.iter() {
                self.draw(host, area);
            }
            host.show(self.picture);
            self.picture = (self.picture + 1) % self.pictures;
        }
        let windows = self.windows;
        for window in windows.iter() {
            // Dropping one client can drop others.
            if !self.is_connected(window.client) {
                continue;
            }
            if let Err(fault) = self.finish_callbacks(host, window, time) {
                self.drop_client(host, window.client, fault);
            }
        }
    }

    fn finish_callbacks(
        &mut self,
        host: &mut impl Host,
        window: Window,
        time: u32,
    ) -> Result<(), Fault> {
        let callbacks = core::mem::replace(&mut self.surface_mut(window).callbacks, List::EMPTY);
        for callback in callbacks.iter() {
            let mut event = Writer::new(callback, callback_event::DONE).uint(time);
            send(host, window.client, &mut event)?;
            self.delete(host, window.client, callback)?;
        }
        Ok(())
    }

    /// Draws part of the next picture, row by row.
    fn draw(&self, host: &mut impl Host, area: Rect) {
        let mut row = [0; MAX_WIDTH];
        let row = &mut row[..(area.right - area.left) as usize];
        for y in area.top..area.bottom {
            row.fill(BACKGROUND);
            let line = Rect {
                top: y,
                bottom: y + 1,
                ..area
            };
            for window in self.windows.iter() {
                self.draw_window(host, window, line, row);
            }
            self.draw_cursor(line, row);
            host.draw(self.picture, area.left as usize, y as usize, row);
        }
    }

    fn draw_window(&self, host: &impl Host, window: Window, line: Rect, row: &mut [u32]) {
        let surface = self.surface(window);
        let (Some(buffer), Some(area)) = (surface.buffer, self.area(window)) else {
            return;
        };
        let Some(part) = area.intersection(line) else {
            return;
        };
        let memory = self.memory(window.client, buffer);
        let x = (part.left - surface.x) as usize;
        let y = (part.top - surface.y) as usize;
        let mut offset = buffer.offset + y * buffer.stride + x * 4;
        let row = &mut row[(part.left - line.left) as usize..(part.right - line.left) as usize];
        if !buffer.alpha {
            host.read(window.client, memory, offset, row);
            return;
        }
        for row in row.chunks_mut(64) {
            let mut pixels = [0; 64];
            let pixels = &mut pixels[..row.len()];
            host.read(window.client, memory, offset, pixels);
            for (below, above) in row.iter_mut().zip(pixels) {
                *below = blend(*below, *above);
            }
            offset += row.len() * 4;
        }
    }

    fn memory(&self, client: usize, buffer: Buffer) -> u32 {
        self.clients[client]
            .as_ref()
            .and_then(|client| client.pools[usize::from(buffer.pool)])
            .expect("a buffer keeps its pool")
            .memory
    }

    fn draw_cursor(&self, line: Rect, row: &mut [u32]) {
        let Some(part) = self.cursor_area().intersection(line) else {
            return;
        };
        let (left, top) = self.input.position();
        for x in part.left..part.right {
            if let Some(color) = cursor::pixel(x - left, line.top - top) {
                row[(x - line.left) as usize] = color;
            }
        }
    }

    pub(super) fn cursor_area(&self) -> Rect {
        let (x, y) = self.input.position();
        Rect::new(x, y, cursor::WIDTH, cursor::HEIGHT).expect("the cursor isn't empty")
    }
}

/// Wayland's colors are already multiplied by how solid the pixel is.
fn blend(below: u32, above: u32) -> u32 {
    let rest = 255 - (above >> 24);
    if rest == 0 {
        return above;
    }
    let mix = |shift: u32| {
        let part = |color: u32| color >> shift & 0xff;
        // Nothing stops a client from sending colors that are too bright.
        (part(above) + part(below) * rest / 255).min(255) << shift
    };
    mix(16) | mix(8) | mix(0)
}
