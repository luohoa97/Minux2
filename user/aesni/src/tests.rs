use super::Aes256;
use cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};

/// The example of FIPS 197, C.3.
#[test]
fn as_in_the_standard() {
    let key = core::array::from_fn(|i| i as u8);
    let Some(aes) = Aes256::new(&key) else {
        return;
    };
    let plain = core::array::from_fn(|i| 0x11 * i as u8);
    let mut block = Array(plain);
    aes.encrypt_block(&mut block);
    let expected = 0x8ea2_b7ca_5167_45bf_eafc_4990_4b49_6089_u128;
    assert_eq!(block.0, expected.to_be_bytes());
    aes.decrypt_block(&mut block);
    assert_eq!(block.0, plain);
}

/// Does the same as the other library, whatever the key.
#[test]
fn as_the_other_one() {
    let mut key = [7; 32];
    let mut block = Array([9; 16]);
    for _ in 0..1000 {
        let Some(ours) = Aes256::new(&key) else {
            return;
        };
        let other = aes::Aes256::new(&Array(key));
        let before = block;
        let mut same = block;
        ours.encrypt_block(&mut block);
        other.encrypt_block(&mut same);
        assert_eq!(block, same);
        let mut back = block;
        ours.decrypt_block(&mut back);
        assert_eq!(back, before);
        ours.decrypt_block(&mut same);
        ours.decrypt_block(&mut same);
        let mut twice = before;
        other.decrypt_block(&mut twice);
        assert_eq!(same, twice);
        // The next key is made of what came out.
        key.rotate_left(5);
        key[..16].copy_from_slice(&block);
    }
}
