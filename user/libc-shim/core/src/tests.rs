//! Compares with the C library of the computer that runs the tests, or with what
//! the C standard says.

use crate::{
    format::{Unknown, format},
    number::{Integer, fraction, integer},
    scan::scan,
};
use std::ffi::{CStr, c_char};

unsafe extern "C" fn ours(out: *mut Vec<u8>, text: *const c_char, mut arguments: ...) -> bool {
    // SAFETY: the tests pass a buffer, a C string and what it asks for.
    unsafe {
        let mut add = |bytes: &[u8]| (*out).extend_from_slice(bytes);
        format(&mut add, CStr::from_ptr(text), &mut arguments) == Ok(())
    }
}

unsafe extern "C" {
    fn snprintf(out: *mut c_char, size: usize, text: *const c_char, ...) -> i32;
    fn sscanf(from: *const c_char, text: *const c_char, ...) -> i32;
}

unsafe extern "C" fn our_scan(from: *const c_char, text: *const c_char, mut arguments: ...) -> i32 {
    // SAFETY: as above.
    unsafe {
        scan(
            CStr::from_ptr(from).to_bytes(),
            CStr::from_ptr(text),
            &mut arguments,
        )
    }
}

macro_rules! same {
    ($text:literal $(, $argument:expr)*) => {{
        let (mut got, mut expected) = (Vec::new(), [0_u8; 1024]);
        // SAFETY: the arguments below match their formats.
        unsafe {
            assert!(ours(&mut got, $text.as_ptr() $(, $argument)*), "{:?}", $text);
            snprintf(expected.as_mut_ptr().cast(), 1024, $text.as_ptr() $(, $argument)*);
        }
        let expected = CStr::from_bytes_until_nul(&expected).unwrap().to_bytes();
        assert_eq!(str::from_utf8(&got), str::from_utf8(expected), "{:?}", $text);
    }};
}

#[test]
fn formats_like_the_real_one() {
    for n in [0, 1, -1, 7, 42, -300, i32::MAX, i32::MIN] {
        same!(c"%d|%i|%5d|%-5d|%05d|%+d|% d", n, n, n, n, n, n, n);
        same!(c"%.2d|%5.3i|%-8.3d|%08.3d|%.0d", n, n, n, n, n);
        same!(c"%u|%o|%#o|%x|%#x|%X|%#010X", n, n, n, n, n, n, n);
        same!(c"%hd|%hhd|%hu|%hhx", n, n, n, n);
        same!(c"%*d|%-*d|%.*d", 9, n, 9, n, 4, n);
    }
    same!(
        c"%ld %lu %lx %zu %lld",
        i64::MIN,
        u64::MAX,
        u64::MAX,
        5_usize,
        -1_i64
    );
    let text = c"Doom".as_ptr();
    same!(
        c"%s|%8s|%-8s|%.2s|%.*s|%8.3s|100%%",
        text,
        text,
        text,
        text,
        3,
        text,
        text
    );
    same!(c"[%c] [%3c] [%-3c]", 65, 66, 67);
    same!(c"plain");
    same!(c"");
    for f in [
        0.0,
        1.0,
        -1.5,
        0.05,
        2.675,
        1e10,
        123456.789,
        -0.0,
        f64::INFINITY,
    ] {
        same!(
            c"%f|%.1f|%.0f|%10.3f|%-10.2f|%010.2f|%+f",
            f,
            f,
            f,
            f,
            f,
            f,
            f
        );
    }
}

#[test]
fn formats_powers_of_ten_like_the_real_one() {
    for f in [
        0.0,
        -0.0,
        1.0,
        0.5,
        9.5,
        100.0,
        999999.5,
        1e6,
        -123456.789,
        0.0001,
        0.00001234,
        1.5e300,
        5e-324,
        f64::MAX,
        f64::NAN,
        f64::NEG_INFINITY,
    ] {
        same!(c"%e|%.0e|%#.0e|%14.3E|%-14.2e|%014.1e", f, f, f, f, f, f);
        same!(c"%g|%.0g|%.3g|%G|%+.10g|%012g|%#.1g", f, f, f, f, f, f, f);
        // glibc leaves out the zeros here, and the C standard doesn't.
        if f != 999999.5 {
            same!(c"%#g", f);
        }
        same!(c"%#.0f|%F", f, f);
    }
}

#[test]
fn refuses_what_it_does_not_know() {
    let mut out = Vec::new();
    // SAFETY: neither reads an argument.
    unsafe {
        assert!(!ours(&mut out, c"a%q".as_ptr()));
        assert!(!ours(&mut out, c"b%".as_ptr()));
    }
    assert_eq!(out, b"ab");
    assert_eq!(Err::<(), _>(Unknown), Err(Unknown));
}

#[test]
fn scans_like_the_real_one() {
    let formats = [
        c" 0x%x", c" 0X%x", c" 0%o", c" %d", c"%i", c"%u", c"%3d", c"%x", c"a%d", c"%*d %d",
        c"%d%%",
    ];
    let texts = [
        c"",
        c" ",
        c"0x1f",
        c"  0X1F",
        c"017",
        c"42",
        c"-42",
        c"abc",
        c"a7",
        c"12345",
        c"1 2",
        c"5%",
        c"4294967295",
        c"+9",
        c"-",
        c"0x",
        c"09",
    ];
    for format in formats {
        for text in texts {
            let (mut got, mut expected) = (77_i32, 77_i32);
            // SAFETY: every format stores at most one int.
            let counts = unsafe {
                (
                    our_scan(text.as_ptr(), format.as_ptr(), &raw mut got),
                    sscanf(text.as_ptr(), format.as_ptr(), &raw mut expected),
                )
            };
            // Real ones disagree about a prefix with nothing after it.
            if text != c"0x" {
                assert_eq!(
                    (counts.0, got),
                    (counts.1, expected),
                    "{text:?} as {format:?}"
                );
            }
        }
    }
    let (mut a, mut b) = ([1_u8; 8], [1_u8; 8]);
    let mut read = 0_i32;
    // SAFETY: the widths leave room.
    let count = unsafe {
        let (a, b) = (a.as_mut_ptr(), b.as_mut_ptr());
        our_scan(
            c"  key value!".as_ptr(),
            c"%7s %3s%n".as_ptr(),
            a,
            b,
            &raw mut read,
        )
    };
    assert_eq!(
        (count, &a[..4], &b[..4], read),
        (2, &b"key\0"[..], &b"val\0"[..], 9)
    );
}

#[test]
fn reads_integers() {
    let read =
        |text: &str, base| integer(text.as_bytes(), base).map(|n: Integer| (n.signed(), n.length));
    assert_eq!(read("12ab", 10), Some((12, 2)));
    assert_eq!(read("-0x1Fg", 0), Some((-31, 5)));
    assert_eq!(read("0x", 16), Some((0, 1)));
    assert_eq!(read("0755", 0), Some((0o755, 4)));
    assert_eq!(read("z", 36), Some((35, 1)));
    assert_eq!(read("+", 10), None);
    assert_eq!(read("99999999999999999999", 10), Some((i64::MAX, 20)));
    assert_eq!(read("-99999999999999999999", 10), Some((i64::MIN, 21)));
    assert_eq!(integer(b"-1", 10).unwrap().unsigned(), u64::MAX);
    // Nothing at all isn't a number.
    assert_eq!(integer(b"", 10), None);
    assert_eq!(integer(b"-", 0), None);
}

#[test]
fn reads_fractions() {
    let read = |text: &str| fraction(text.as_bytes());
    assert_eq!(read("1.5x"), Some((1.5, 3)));
    assert_eq!(read("-.25"), Some((-0.25, 4)));
    assert_eq!(read("3."), Some((3.0, 2)));
    assert_eq!(read("2e3"), Some((2000.0, 3)));
    assert_eq!(read("2e+"), Some((2.0, 1)));
    assert_eq!(read("."), None);
    assert_eq!(read("e5"), None);
    assert_eq!(read(""), None);
}
