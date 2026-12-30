use crate::{Extra, KEYBOARD_INTERRUPT, Keep, PANEL, Service};

/// Some services of a list, with a bit for the place of each.
pub type Set = u64;

const _: () = assert!(crate::MAX_SERVICES <= Set::BITS as usize);

/// Everything that can't go on without service `i`, and that one too. A restart only takes
/// some of them along, because the others can wait a moment for the next one. If there is no
/// next one, they would wait forever.
pub fn needing(services: &[Service], i: usize) -> Set {
    if i == 0 {
        // All programs look for the others there, and no list says that.
        return all(services);
    }
    let mut found = 1 << i;
    grow(&mut found, services, |found, j, service| {
        let mut others = (0..services.len()).filter(|k| found & 1 << k != 0);
        others.any(|k| depends(service, &services[k]) || are_partners(services, j, k))
    });
    found
}

/// Whether someone could still start services again, if only those in `running` ran: there
/// has to be a shell that may do it, and people have to be able to see it and type there.
pub fn can_start_again(services: &[Service], running: Set) -> bool {
    let mut shells = (0..services.len()).filter(|i| services[*i].extras.contains(&Extra::Stop));
    shells.any(|shell| {
        let mut needed = 1 << shell;
        grow(&mut needed, services, |needed, j, service| {
            let mut others = (0..services.len()).filter(|k| needed & 1 << k != 0);
            others.any(|k| {
                let other = &services[k];
                let calls = |extra: &Extra| *extra == Extra::Calls(service.name);
                // The driver for the keys finds the compositor, and not the other way round.
                let types = service.extras.contains(&KEYBOARD_INTERRUPT);
                depends(other, service)
                    // A shell also calls some that it only has for its commands.
                    || k != shell && other.extras.iter().any(calls)
                    || types && depends(&services[j], other)
            })
        });
        needed & !running == 0
    })
}

/// Whether two services only run together, because one uses the other and people open and
/// close them.
pub fn are_partners(services: &[Service], i: usize, j: usize) -> bool {
    let uses = |a: &Service, b: &Service| a.uses.iter().any(|used| used.provider == b.name);
    let (a, b) = (&services[i], &services[j]);
    let both = a.keep == Keep::WhenAsked && b.keep == Keep::WhenAsked;
    both && (uses(a, b) || uses(b, a))
}

/// Whether `user` calls `provider`. Those that use a panel only start after it.
fn depends(user: &Service, provider: &Service) -> bool {
    let mut uses = user.uses.iter();
    uses.any(|used| used.provider == provider.name && used.role != PANEL)
}

fn all(services: &[Service]) -> Set {
    (0..services.len()).fold(0, |all, i| all | 1 << i)
}

/// Adds services for which `belongs` is true, until nothing changes.
fn grow(set: &mut Set, services: &[Service], belongs: impl Fn(Set, usize, &Service) -> bool) {
    loop {
        let before = *set;
        for (j, service) in services.iter().enumerate() {
            if *set & 1 << j == 0 && belongs(*set, j, service) {
                *set |= 1 << j;
            }
        }
        if *set == before {
            return;
        }
    }
}
