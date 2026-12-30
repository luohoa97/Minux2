extern crate std;

use super::*;
use std::{collections::BTreeSet, vec::Vec};

const NO_LIMIT: u32 = u32::MAX;

fn pool(pieces: usize) -> Pool<16> {
    let mut pool = Pool::new();
    for number in 0..pieces {
        assert_eq!(pool.add(), Some(number));
    }
    pool
}

fn always(_: usize) -> bool {
    true
}

#[test]
fn memory_goes_back_and_forth() {
    let mut pool = pool(4);
    let a = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let b = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let mut all: BTreeSet<_> = (0..3)
        .map(|i| pool.take(a, i / 2, always).unwrap())
        .collect();
    all.insert(pool.take(b, 0, always).unwrap());
    assert_eq!(all.len(), 4);
    assert_eq!(pool.take(b, 0, always), Err(Refusal::NothingLeft));

    // Only those with this mark, and only its own.
    assert_eq!(pool.give_back(a, 0, always), Ok(0));
    assert_eq!(pool.usage(a, |_| true).unwrap().own, 1);
    assert_eq!(pool.usage(b, |_| true).unwrap().own, 1);
    assert_eq!(pool.usage(b, |_| true).unwrap().free, 2);
    pool.take(b, 0, always).unwrap();
    assert_eq!(pool.end(Opener::Root, b, always), Ok(0));
    assert_eq!(pool.usage(a, |_| true).unwrap().free, 3);
}

#[test]
fn what_is_in_use_stays_with_the_account() {
    let mut pool = pool(2);
    let a = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let first = pool.take(a, 7, always).unwrap();
    pool.take(a, 7, always).unwrap();
    assert_eq!(pool.give_back(a, 7, |number| number != first), Ok(1));
    assert_eq!(pool.usage(a, |_| true).unwrap().own, 1);
    assert_eq!(pool.give_back(a, 7, always), Ok(0));
    assert_eq!(pool.usage(a, |_| true).unwrap().own, 0);
}

#[test]
fn limits_count_for_all_below() {
    let mut pool = pool(10);
    let shell = pool.open(Opener::Root, 5).unwrap();
    let opener = Opener::Account(shell);
    let small = pool.open(opener, 2).unwrap();
    let large = pool.open(opener, NO_LIMIT).unwrap();
    pool.take(small, 0, always).unwrap();
    pool.take(small, 0, always).unwrap();
    assert_eq!(pool.take(small, 0, always), Err(Refusal::NothingLeft));
    for _ in 0..3 {
        pool.take(large, 0, always).unwrap();
    }
    assert_eq!(pool.take(large, 0, always), Err(Refusal::NothingLeft));
    assert_eq!(pool.take(shell, 0, always), Err(Refusal::NothingLeft));
    assert_eq!(pool.usage(shell, |_| true).unwrap().own, 5);
    assert_eq!(pool.end(opener, small, always), Ok(0));
    assert_eq!(pool.usage(shell, |_| true).unwrap().own, 3);
    assert_eq!(pool.usage(large, |_| true).unwrap().available, 2);
}

#[test]
fn some_is_only_for_services() {
    let mut pool = pool(4);
    pool.set_reserve(1);
    let service = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let hog = pool.open(Opener::Account(service), NO_LIMIT).unwrap();
    for _ in 0..3 {
        pool.take(hog, 0, always).unwrap();
    }
    assert_eq!(pool.take(hog, 0, always), Err(Refusal::NothingLeft));
    pool.take(service, 0, always).unwrap();
    assert_eq!(pool.take(service, 0, always), Err(Refusal::NothingLeft));
}

#[test]
fn only_the_opener_ends_an_account() {
    let mut pool = pool(4);
    let shell = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let other = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let program = pool.open(Opener::Account(shell), NO_LIMIT).unwrap();
    let below = pool.open(Opener::Account(program), NO_LIMIT).unwrap();
    pool.take(below, 0, always).unwrap();
    for wrong in [
        Opener::Root,
        Opener::Account(other),
        Opener::Account(program),
    ] {
        assert_eq!(pool.end(wrong, program, always), Err(Refusal::NotAllowed));
    }
    assert_eq!(pool.opener(shell), Some(Opener::Root));
    assert_eq!(pool.opener(program), Some(Opener::Account(shell)));
    // Everything below ends too, and the old names mean nothing any more.
    assert_eq!(pool.end(Opener::Root, shell, always), Ok(0));
    for name in [shell, program, below] {
        assert_eq!(pool.take(name, 0, always), Err(Refusal::NotAllowed));
        assert_eq!(pool.opener(name), None);
        assert_eq!(pool.usage(name, |_| true), Err(Refusal::NotAllowed));
    }
    let new = pool.open(Opener::Root, NO_LIMIT).unwrap();
    assert_eq!(new.place(), shell.place());
    assert_eq!(pool.opener(shell), None);
    assert_eq!(pool.take(shell, 0, always), Err(Refusal::NotAllowed));
    assert_eq!(pool.usage(other, |_| true).unwrap().free, 4);
}

/// The first piece has the space where the frames in the others are mapped, so the others
/// only go after it.
#[test]
fn pieces_that_use_each_other_all_go() {
    let mut pool = pool(4);
    let a = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let mut mine: Vec<_> = (0..4).map(|_| pool.take(a, 0, always).unwrap()).collect();
    mine.sort_unstable();
    let last = mine[3];
    let mut gone = false;
    let result = pool.end(Opener::Root, a, |number| {
        gone |= number == last;
        gone
    });
    assert_eq!(result, Ok(0));
}

#[test]
fn what_others_use_comes_back_later() {
    let mut pool = pool(3);
    let a = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let b = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let shared = pool.take(a, 0, always).unwrap();
    pool.take(a, 0, always).unwrap();
    assert_eq!(pool.end(Opener::Root, a, |number| number != shared), Ok(1));
    let clear = |number| number != shared;
    pool.take(b, 0, clear).unwrap();
    pool.take(b, 0, clear).unwrap();
    assert_eq!(pool.take(b, 0, clear), Err(Refusal::NothingLeft));
    assert_eq!(pool.take(b, 0, always), Ok(shared));
}

/// Whoever looks at an account sees what it has itself, and nothing once it's gone.
#[test]
fn says_what_an_account_holds() {
    let mut pool = pool(4);
    let a = pool.open(Opener::Root, NO_LIMIT).unwrap();
    let b = pool.open(Opener::Account(a), NO_LIMIT).unwrap();
    assert_eq!(pool.held(a), Some(0));
    pool.take(a, 0, always).unwrap();
    pool.take(b, 0, always).unwrap();
    pool.take(b, 0, always).unwrap();
    assert_eq!((pool.held(a), pool.held(b)), (Some(1), Some(2)));
    pool.end(Opener::Account(a), b, always).unwrap();
    assert_eq!((pool.held(a), pool.held(b)), (Some(1), None));
}
