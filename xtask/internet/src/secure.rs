//! Encryption for the web server, with TLS from another library than on Minux. Each name
//! has its own certificate, and most of them are bad.

use crate::store;
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair, KeyUsagePurpose,
    date_time_ymd,
};
use rustls::{
    ServerConfig, ServerConnection,
    pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer},
    server::Acceptor,
    version::{TLS12, TLS13},
};
use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    sync::{Arc, LazyLock},
};

struct Host {
    name: &'static str,
    /// What the certificate says.
    certificate_for: &'static str,
    /// The first and last year in which that counts.
    years: (i32, i32),
    trusted: bool,
    /// Only speaks TLS 1.2, with an RSA key.
    is_old: bool,
}

/// Before 1971, nothing here is valid. So the guest must know the date.
const GOOD: Host = Host {
    name: "example.com",
    certificate_for: "example.com",
    years: (2020, 2999),
    trusted: true,
    is_old: false,
};

const HOSTS: &[Host] = &[
    GOOD,
    Host {
        name: "www.example.com",
        certificate_for: "www.example.com",
        ..GOOD
    },
    // Where fish's `help` leads.
    Host {
        name: "fishshell.com",
        certificate_for: "fishshell.com",
        ..GOOD
    },
    Host {
        name: store::START,
        certificate_for: store::START,
        ..GOOD
    },
    Host {
        name: store::STORE,
        certificate_for: store::STORE,
        ..GOOD
    },
    Host {
        name: "styles.example.com",
        certificate_for: "styles.example.com",
        ..GOOD
    },
    Host {
        name: "pictures.example.com",
        certificate_for: "pictures.example.com",
        ..GOOD
    },
    Host {
        name: "old.example.com",
        certificate_for: "old.example.com",
        is_old: true,
        ..GOOD
    },
    Host {
        name: "liar.example.com",
        ..GOOD
    },
    Host {
        name: "expired.example.com",
        certificate_for: "expired.example.com",
        years: (2020, 2021),
        ..GOOD
    },
    Host {
        name: "early.example.com",
        certificate_for: "early.example.com",
        years: (2998, 2999),
        ..GOOD
    },
    Host {
        name: "stranger.example.com",
        certificate_for: "stranger.example.com",
        trusted: false,
        ..GOOD
    },
];

pub fn knows(name: &str) -> bool {
    HOSTS.iter().any(|host| host.name == name)
}

struct World {
    authority: String,
    servers: HashMap<&'static str, Arc<ServerConfig>>,
}

/// New for each run, so the keys are worth nothing.
static WORLD: LazyLock<World> = LazyLock::new(World::new);

/// The certificate to trust, as a PEM file.
pub fn authority() -> &'static str {
    &WORLD.authority
}

fn make_authority(name: &str) -> CertifiedIssuer<'static, KeyPair> {
    let mut parameters = CertificateParams::default();
    let subject = &mut parameters.distinguished_name;
    subject.push(DnType::CommonName, name);
    parameters.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    parameters.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    parameters.not_before = date_time_ymd(2020, 1, 1);
    parameters.not_after = date_time_ymd(2999, 1, 1);
    let key = KeyPair::generate().expect("there are random numbers");
    CertifiedIssuer::self_signed(parameters, key).expect("it makes sense")
}

impl World {
    fn new() -> Self {
        let trusted = make_authority("Tiny Internet Trust");
        // The name is the same, to see that only the key counts.
        let stranger = make_authority("Tiny Internet Trust");
        // Mbed TLS can't do what is missing there either.
        #[expect(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let servers = HOSTS.iter().map(|host| {
            let key = match host.is_old {
                true => KeyPair::from_pem(include_str!("old-server.pem")),
                false => KeyPair::generate(),
            };
            let key = key.expect("it's a good key");
            let names = [host.certificate_for.to_owned()];
            let mut parameters = CertificateParams::new(names).expect("it's a name");
            parameters.not_before = date_time_ymd(host.years.0, 1, 1);
            parameters.not_after = date_time_ymd(host.years.1, 1, 1);
            let issuer = if host.trusted { &trusted } else { &stranger };
            let certificate = parameters.signed_by(&key, issuer).expect("it makes sense");
            let version = if host.is_old { &TLS12 } else { &TLS13 };
            let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
            let config = ServerConfig::builder_with_provider(provider.clone())
                .with_protocol_versions(&[version])
                .expect("it has suites for these")
                .with_no_client_auth()
                .with_single_cert(vec![certificate.der().clone()], key)
                .expect("they belong together");
            (host.name, Arc::new(config))
        });
        Self {
            servers: servers.collect(),
            authority: trusted.pem(),
        }
    }
}

/// One connection.
pub enum Secure {
    /// Before the client said which server it wants.
    Hello(Box<Acceptor>),
    Open(Box<ServerConnection>),
}

impl Secure {
    pub fn new() -> Self {
        Self::Hello(Box::default())
    }

    /// Takes data from the wire. Adds what it says to `request`, and what to send to
    /// `out`. Returns whether to go on.
    pub fn receive(&mut self, mut data: &[u8], request: &mut Vec<u8>, out: &mut Vec<u8>) -> bool {
        while !data.is_empty() {
            let connection = match self {
                Self::Hello(acceptor) => {
                    acceptor.read_tls(&mut data).expect("it's in memory");
                    let accepted = match acceptor.accept() {
                        Ok(None) => continue,
                        Ok(Some(accepted)) => accepted,
                        Err((_, mut alert)) => {
                            alert.write_all(out).expect("it's in memory");
                            return false;
                        }
                    };
                    let name = accepted.client_hello().server_name().map(str::to_owned);
                    let config = name.and_then(|name| WORLD.servers.get(name.as_str()));
                    let Some(config) = config else {
                        return false;
                    };
                    match accepted.into_connection(config.clone()) {
                        Ok(mut connection) => {
                            connection.set_buffer_limit(None);
                            *self = Self::Open(Box::new(connection));
                        }
                        Err((_, mut alert)) => {
                            alert.write_all(out).expect("it's in memory");
                            return false;
                        }
                    }
                    let Self::Open(connection) = self else {
                        unreachable!("it was just opened")
                    };
                    connection
                }
                Self::Open(connection) => {
                    connection.read_tls(&mut data).expect("it's in memory");
                    connection
                }
            };
            let result = connection.process_new_packets();
            write_all(connection, out);
            if result.is_err() {
                return false;
            }
            match connection.reader().read_to_end(request) {
                Err(error) if error.kind() != ErrorKind::WouldBlock => return false,
                _ => {}
            }
        }
        true
    }

    /// Encrypts something, and says that it's all if it should.
    pub fn send(&mut self, data: &[u8], is_end: bool, out: &mut Vec<u8>) {
        if let Self::Open(connection) = self {
            connection.writer().write_all(data).expect("no limit");
            if is_end {
                connection.send_close_notify();
            }
            write_all(connection, out);
        }
    }
}

fn write_all(connection: &mut ServerConnection, out: &mut Vec<u8>) {
    while connection.wants_write() {
        connection.write_tls(out).expect("it's in memory");
    }
}
