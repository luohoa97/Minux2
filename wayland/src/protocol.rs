//! The numbers of the requests and events that Minux uses.

macro_rules! numbers {
    ($($(#[$doc:meta])* $module:ident: $type:ty { $($name:ident = $value:expr,)* })*) => {
        $($(#[$doc])* pub mod $module { $(pub const $name: $type = $value;)* })*
    };
}

numbers! {
    /// Requests, by the interface without its `wl_`.
    display: u16 { SYNC = 0, GET_REGISTRY = 1, }
    registry: u16 { BIND = 0, }
    compositor: u16 { CREATE_SURFACE = 0, CREATE_REGION = 1, }
    shm: u16 { CREATE_POOL = 0, }
    shm_pool: u16 { CREATE_BUFFER = 0, DESTROY = 1, RESIZE = 2, }
    buffer: u16 { DESTROY = 0, }
    region: u16 { DESTROY = 0, ADD = 1, SUBTRACT = 2, }
    surface: u16 {
        DESTROY = 0, ATTACH = 1, DAMAGE = 2, FRAME = 3, SET_OPAQUE_REGION = 4,
        SET_INPUT_REGION = 5, COMMIT = 6, SET_BUFFER_TRANSFORM = 7, SET_BUFFER_SCALE = 8,
        DAMAGE_BUFFER = 9,
    }
    seat: u16 { GET_POINTER = 0, GET_KEYBOARD = 1, GET_TOUCH = 2, RELEASE = 3, }
    pointer: u16 { SET_CURSOR = 0, RELEASE = 1, }
    keyboard: u16 { RELEASE = 0, }
    wm_base: u16 { DESTROY = 0, CREATE_POSITIONER = 1, GET_XDG_SURFACE = 2, PONG = 3, }
    positioner: u16 { DESTROY = 0, SET_OFFSET = 6, }
    xdg_surface: u16 {
        DESTROY = 0, GET_TOPLEVEL = 1, GET_POPUP = 2, SET_WINDOW_GEOMETRY = 3, ACK_CONFIGURE = 4,
    }
    toplevel: u16 {
        DESTROY = 0, SET_PARENT = 1, SET_TITLE = 2, SET_APP_ID = 3, SHOW_WINDOW_MENU = 4,
        MOVE = 5, RESIZE = 6, SET_MAX_SIZE = 7, SET_MIN_SIZE = 8, SET_MAXIMIZED = 9,
        UNSET_MAXIMIZED = 10, SET_FULLSCREEN = 11, UNSET_FULLSCREEN = 12, SET_MINIMIZED = 13,
    }
    popup: u16 { DESTROY = 0, GRAB = 1, }

    display_event: u16 { ERROR = 0, DELETE_ID = 1, }
    registry_event: u16 { GLOBAL = 0, }
    callback_event: u16 { DONE = 0, }
    shm_event: u16 { FORMAT = 0, }
    buffer_event: u16 { RELEASE = 0, }
    surface_event: u16 { ENTER = 0, }
    seat_event: u16 { CAPABILITIES = 0, NAME = 1, }
    pointer_event: u16 { ENTER = 0, LEAVE = 1, MOTION = 2, BUTTON = 3, FRAME = 5, }
    keyboard_event: u16 {
        KEYMAP = 0, ENTER = 1, LEAVE = 2, KEY = 3, MODIFIERS = 4, REPEAT_INFO = 5,
    }
    output_event: u16 { GEOMETRY = 0, MODE = 1, DONE = 2, SCALE = 3, }
    wm_base_event: u16 { PING = 0, }
    xdg_surface_event: u16 { CONFIGURE = 0, }
    toplevel_event: u16 {
        CONFIGURE = 0, CLOSE = 1, CONFIGURE_BOUNDS = 2, WM_CAPABILITIES = 3,
    }
    popup_event: u16 { POPUP_DONE = 1, }

    /// Pixel formats. Both have blue in the lowest byte.
    format: u32 { ARGB = 0, XRGB = 1, }
    /// The state of a toplevel.
    state: u32 { MAXIMIZED = 1, FULLSCREEN = 2, ACTIVATED = 4, }
    /// What a compositor can do with windows.
    capability: u32 { MAXIMIZE = 2, FULLSCREEN = 3, }
    /// The edges of a window that someone drags, as bits.
    edge: u32 { TOP = 1, BOTTOM = 2, LEFT = 4, RIGHT = 8, }
    /// Modifier keys, as bits. They have the usual places, because there is no
    /// keymap that says where they are.
    modifier: u32 { SHIFT = 1 << 0, CAPS_LOCK = 1 << 1, CONTROL = 1 << 2, ALT = 1 << 3, }
    /// Mouse buttons.
    button: u32 { LEFT = 0x110, RIGHT = 0x111, MIDDLE = 0x112, }
}

/// The object that every client has from the start.
pub const DISPLAY: u32 = 1;
