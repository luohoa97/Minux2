use super::*;

/// Memory from address 0 on.
struct Fake(Vec<u8>);

impl Memory for Fake {
    fn read(&mut self, address: u64, to: &mut [u8]) -> Option<()> {
        let start = usize::try_from(address).ok()?;
        to.copy_from_slice(self.0.get(start..start.checked_add(to.len())?)?);
        Some(())
    }
}

const ROOT: usize = 0x100;
const LIST: usize = 0x200;
const FIXED: usize = 0x400;
const MORE: usize = 0x800;

fn put(memory: &mut [u8], at: usize, bytes: &[u8]) {
    memory[at..at + bytes.len()].copy_from_slice(bytes);
}

/// Adds a header with the right sum.
fn seal(memory: &mut [u8], at: usize, name: &[u8; 4], length: usize) {
    put(memory, at, name);
    put(memory, at + 4, &(length as u32).to_le_bytes());
    memory[at + 9] = 0;
    memory[at + 9] = 0u8.wrapping_sub(sum(&memory[at..at + length]));
}

/// A computer like QEMU's, with the package for "off" at some place of the large table.
fn computer(place: usize, package: &[u8]) -> Fake {
    let mut all = vec![0; 0x2000];
    put(&mut all, ROOT, b"RSD PTR ");
    put(&mut all, ROOT + 16, &(LIST as u32).to_le_bytes());
    all[ROOT + 8] = 0u8.wrapping_sub(sum(&all[ROOT..ROOT + 20]));
    put(&mut all, LIST + 36, &(MORE as u32).to_le_bytes());
    put(&mut all, LIST + 40, &(FIXED as u32).to_le_bytes());
    seal(&mut all, LIST, b"RSDT", 44);
    for (at, value) in [(40, MORE as u32), (48, 0xb2), (56, 0x600), (64, 0x604)] {
        put(&mut all, FIXED + at, &value.to_le_bytes());
    }
    all[FIXED + 52] = 2;
    all[FIXED + 88] = 4;
    put(&mut all, FIXED + 112, &(1u32 << 10).to_le_bytes());
    all[FIXED + 116] = 1;
    put(&mut all, FIXED + 120, &0xcf9u64.to_le_bytes());
    all[FIXED + 128] = 0xf;
    seal(&mut all, FIXED, b"FACP", 244);
    put(&mut all, MORE + place, b"_S5_");
    put(&mut all, MORE + place + 4, package);
    seal(&mut all, MORE, b"DSDT", 0x1000);
    Fake(all)
}

const PACKAGE: &[u8] = &[0x12, 6, 4, 0x0a, 5, 1, 0, 0];

#[test]
fn finds_everything() {
    let expected = Power {
        control: [Some(0x604), None],
        kinds: [5, 1],
        enable: Some((0xb2, 2)),
        button: Some((0x600, 0x602)),
        reset: Some((0xcf9, 0xf)),
    };
    // Also where the package lies across the parts that it reads.
    for place in 36..500 {
        assert_eq!(
            find(ROOT as u64, &mut computer(place, PACKAGE)),
            Some(expected)
        );
    }
    assert_eq!(expected.off(0, 0x1c01), 0x3401);
}

#[test]
fn refuses_nonsense() {
    let find = |mut computer: Fake| find(ROOT as u64, &mut computer);
    assert_eq!(find(computer(600, &[0x12, 6, 4, 0x0b, 5, 1])), None);
    assert_eq!(find(computer(600, &[0x14, 6, 4])), None);
    // At the very end, where the package doesn't fit.
    assert_eq!(find(computer(0x1000 - 4, &[])), None);
    for at in [ROOT + 9, LIST + 37, FIXED + 60, MORE + 100] {
        let mut broken = computer(600, PACKAGE);
        broken.0[at] ^= 0x10;
        assert_eq!(find(broken), None, "{at:#x}");
    }
    let mut short = computer(600, PACKAGE);
    short.0.truncate(MORE + 300);
    assert_eq!(find(short), None);
}

#[test]
fn a_complex_button_is_left_alone() {
    let mut computer = computer(600, PACKAGE);
    put(&mut computer.0, FIXED + 112, &(1u32 << 4).to_le_bytes());
    seal(&mut computer.0, FIXED, b"FACP", 244);
    let power = find(ROOT as u64, &mut computer).unwrap();
    assert_eq!((power.button, power.reset), (None, None));
}

#[test]
fn finds_a_tpm() {
    const TPM: usize = 0x600;
    let with = |registers: u64, method: u32, length: usize| {
        let mut computer = computer(600, PACKAGE);
        assert_eq!(find_tpm(ROOT as u64, &mut computer), None);
        let all = &mut computer.0;
        put(all, LIST + 44, &(TPM as u32).to_le_bytes());
        seal(all, LIST, b"RSDT", 48);
        put(all, TPM + 40, &registers.to_le_bytes());
        put(all, TPM + 48, &method.to_le_bytes());
        seal(all, TPM, b"TPM2", length);
        assert!(find(ROOT as u64, &mut computer).is_some());
        find_tpm(ROOT as u64, &mut computer)
    };
    assert_eq!(with(0xfed4_0040, 7, 76), Some(0xfed4_0000));
    // The older way, a buffer elsewhere, and a table that is cut off.
    for (registers, method, length) in [
        (0xfed4_0000, 6, 76),
        (0, 7, 76),
        (0x40, 7, 76),
        (0xfed4_0080, 7, 76),
        (0xfed4_0040, 7, 40),
    ] {
        assert_eq!(with(registers, method, length), None);
    }
}
