//! The service list: which programs run, and what each may use.

/// Something init gives a program directly.
#[derive(Clone, Copy)]
pub enum Extra {
    /// The kernel's log.
    Log,
    /// I/O ports, first and last.
    Ports(u16, u16),
    /// An interrupt line.
    Interrupt(u16),
    /// Its own address space, to map memory.
    OwnSpace,
    /// Untyped memory of its own, in frames.
    Memory(u64),
}

/// Lets a program find another one.
pub struct Use {
    /// What the program calls it. This is a role such as "display".
    pub role: &'static str,
    /// The service that plays the role. Only this list decides which.
    pub provider: &'static str,
}

pub struct Service {
    pub name: &'static str,
    pub file: &'static [u8],
    pub argument: u64,
    /// Everything it has comes from this many frames, its extra memory included.
    pub frames: u64,
    /// It starts once all of these are ready.
    pub uses: &'static [Use],
    /// Handles from [`rt::service::EXTRAS`] on, in this order.
    pub extras: &'static [Extra],
    /// Whether it should always run. Otherwise it runs once.
    pub restart: bool,
}

const NAMES: &[u8] = include_bytes!(env!("PROGRAM_NAMES"));
const SERIAL: &[u8] = include_bytes!(env!("PROGRAM_SERIAL"));
const ADDER: &[u8] = include_bytes!(env!("PROGRAM_ADDER"));
const DEMO: &[u8] = include_bytes!(env!("PROGRAM_DEMO"));

/// The first must be the name server, since every other program uses it.
const NAME_SERVER: Service = Service {
    name: "names",
    file: NAMES,
    argument: 0,
    frames: 64,
    uses: &[],
    extras: &[],
    restart: true,
};

const ADDER_SERVICE: Service = Service {
    name: "adder",
    file: ADDER,
    ..NAME_SERVER
};

/// Listed before the services it needs, to show that the order doesn't matter.
const DEMO_CLIENT: Service = Service {
    name: "demo",
    file: DEMO,
    argument: 0,
    frames: 96,
    uses: &[
        Use {
            role: "adder",
            provider: "adder",
        },
        Use {
            role: "display",
            provider: "serial",
        },
    ],
    extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(8)],
    restart: false,
};

pub const NORMAL: &[Service] = &[
    NAME_SERVER,
    DEMO_CLIENT,
    ADDER_SERVICE,
    Service {
        name: "serial",
        file: SERIAL,
        frames: 96,
        extras: &[
            Extra::Ports(0x2f8, 0x2ff),
            Extra::Interrupt(3),
            Extra::OwnSpace,
            Extra::Memory(4),
        ],
        ..NAME_SERVER
    },
];

/// One service crashes when asked to, and another whenever it starts.
pub const CRASHES: &[Service] = &[
    NAME_SERVER,
    ADDER_SERVICE,
    Service {
        name: "crasher",
        argument: 1,
        uses: &[Use {
            role: "adder",
            provider: "adder",
        }],
        ..DEMO_CLIENT
    },
    Service {
        name: "hopeless",
        argument: 2,
        uses: &[],
        restart: true,
        ..DEMO_CLIENT
    },
];

/// These two wait for each other.
pub const CIRCLE: &[Service] = &[
    NAME_SERVER,
    Service {
        name: "chicken",
        uses: &[Use {
            role: "egg",
            provider: "egg",
        }],
        ..ADDER_SERVICE
    },
    Service {
        name: "egg",
        uses: &[Use {
            role: "chicken",
            provider: "chicken",
        }],
        ..ADDER_SERVICE
    },
];
