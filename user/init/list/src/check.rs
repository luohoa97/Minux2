use crate::{
    ACCOUNTS, BUS, COMPOSITOR, Extra, FILES, MAX_EXTRAS, MAX_OPENERS, MAX_SERVICES, MAX_USES,
    MEMORY, NETWORK, PICKER, SOUND, Service, When, in_home,
};

/// Looks for mistakes in a service list. Returns which service has one, and what it is.
pub fn check(services: &[Service]) -> Result<(), (usize, &'static str)> {
    if services.is_empty() {
        return Err((0, "there are no services"));
    }
    if services.len() > MAX_SERVICES {
        return Err((MAX_SERVICES, "too many services"));
    }
    let mut openers = 0;
    let mut uses = 0;
    for (i, service) in services.iter().enumerate() {
        let is_opener = |extra: &&Extra| matches!(extra, Extra::Opener(_));
        openers += service.extras.iter().filter(is_opener).count();
        if openers > MAX_OPENERS {
            return Err((i, "too many openers"));
        }
        uses += service.uses.len();
        if uses > MAX_USES {
            return Err((i, "the services use each other too often"));
        }
        check_one(services, i, service).map_err(|problem| (i, problem))?;
    }
    // Start them in theory, until nothing changes.
    let mut started = [false; MAX_SERVICES];
    for _ in services {
        for (i, service) in services.iter().enumerate() {
            let ready = |provider| find(services, provider).is_some_and(|p| started[p]);
            started[i] = service.uses.iter().all(|u| ready(u.provider));
        }
    }
    match started[..services.len()].iter().position(|s| !s) {
        Some(i) => Err((i, "services wait for each other in a circle")),
        None => Ok(()),
    }
}

fn find(services: &[Service], name: &str) -> Option<usize> {
    services.iter().position(|s| s.name == name)
}

fn check_one(services: &[Service], i: usize, service: &Service) -> Result<(), &'static str> {
    if find(services, service.name) != Some(i) {
        return Err("two services have the same name");
    }
    if service.extras.len() > MAX_EXTRAS {
        return Err("too many extras");
    }
    if i == 0 && !service.uses.is_empty() {
        return Err("the first service is the name server, and can't use another one");
    }
    for (j, used) in service.uses.iter().enumerate() {
        if find(services, used.provider).is_none() {
            return Err("a service uses one that doesn't exist");
        }
        if service.uses[..j].iter().any(|u| u.role == used.role) {
            return Err("a role has two providers");
        }
    }
    let has = |role| service.uses.iter().any(|used| used.role == role);
    let mut memory = 0u64;
    let mut devices = 0;
    for (j, extra) in service.extras.iter().enumerate() {
        match extra {
            Extra::Directory(..) if !has(FILES) => {
                return Err("a service has a directory, but doesn't use files");
            }
            Extra::Directory(path, _)
                if in_home(path).is_some()
                    && !matches!(service.when, When::LoggedIn | When::WithUser) =>
            {
                return Err("a service has files of the user, but doesn't work for them");
            }
            Extra::Accounts
            | Extra::LogIn
            | Extra::Confirm
            | Extra::Approvals
            | Extra::LogOut
            | Extra::HomeKey
                if !has(ACCOUNTS) =>
            {
                return Err("a service has to do with accounts, but doesn't use them");
            }
            Extra::HomeKey => {
                let mut others = services[..i].iter().flat_map(|s| s.extras);
                if others.any(|other| *other == Extra::HomeKey) {
                    return Err("two services have the encrypted home");
                }
                if service.when != When::LoggedIn || in_any_home(service) {
                    return Err("the service with the encrypted home has to wait for a login");
                }
            }
            Extra::Tpm => {
                let mut others = services[..i].iter().flat_map(|s| s.extras);
                if others.any(|other| *other == Extra::Tpm) {
                    return Err("two services have the TPM");
                }
            }
            Extra::Sessions => {
                let mut others = services[..i].iter().flat_map(|s| s.extras);
                if others.any(|other| *other == Extra::Sessions) {
                    return Err("two services say who is logged in");
                }
                if service.when != When::Always {
                    return Err("a service says who is logged in, but waits for that");
                }
            }
            Extra::Network(_) if !has(NETWORK) => {
                return Err("a service has internet, but doesn't use the network");
            }
            Extra::Sound if !has(SOUND) => {
                return Err("a service may play sound, but doesn't use the sound service");
            }
            Extra::Picker | Extra::AskForFiles | Extra::AskForOthers if !has(PICKER) => {
                return Err("a service has to do with the picker, but doesn't use it");
            }
            Extra::Bus(_) if !has(BUS) => {
                return Err("a service has names on the bus, but doesn't use it");
            }
            Extra::Window if !has(COMPOSITOR) => {
                return Err("a service has windows, but doesn't use a compositor");
            }
            Extra::Calls(name) | Extra::Gpu(name) | Extra::Volume(name)
                if find(services, name).is_none() =>
            {
                return Err("a service calls one that doesn't exist");
            }
            Extra::Drives(role) if !has(role) => {
                return Err("a service drives the device of one that it doesn't use");
            }
            Extra::Opener(names) => {
                // Init skips those that run already.
                if names.is_empty() || names.iter().any(|name| find(services, name).is_none()) {
                    return Err("a service opens one that doesn't exist");
                }
            }
            Extra::Pool => {
                let mut uses = service.uses.iter();
                let used = uses.find(|used| used.role == MEMORY);
                let provider = used.and_then(|used| find(services, used.provider));
                if !provider.is_some_and(|i| services[i].extras.contains(&Extra::AllMemory)) {
                    return Err("a service gets memory from the pool, but uses none");
                }
                if service.extras[..j].contains(&Extra::Pool) {
                    return Err("a service has two accounts in the pool");
                }
            }
            Extra::AllMemory => {
                let mut others = services[..i].iter().flat_map(|s| s.extras);
                if others.any(|other| *other == Extra::AllMemory)
                    || service.extras[..j].contains(&Extra::AllMemory)
                {
                    return Err("two services have all memory");
                }
            }
            Extra::Memory(frames) => memory = memory.saturating_add(*frames),
            Extra::Virtio(kind, skip) => {
                devices += 1;
                let others = services[..i].iter().flat_map(|s| s.extras);
                let mut others = others.chain(&service.extras[..j]);
                if others.any(|other| *other == Extra::Virtio(*kind, *skip)) {
                    return Err("two services have the same device");
                }
            }
            _ => {}
        }
    }
    if devices > 1 {
        return Err("a service has two devices");
    }
    if memory >= service.frames {
        return Err("a service has more memory in its extras than in total");
    }
    Ok(())
}

fn in_any_home(service: &Service) -> bool {
    let mut extras = service.extras.iter();
    extras.any(|extra| matches!(extra, Extra::Directory(path, _) if in_home(path).is_some()))
}
