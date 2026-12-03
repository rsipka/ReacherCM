use super::*;

fn device(id: &str) -> (DeviceSecret, DeviceRecord) {
    let secret = DeviceSecret::generate(id).unwrap();
    let record = DeviceRecord {
        device_id: id.to_string(),
        label: format!("device {id}"),
        platform: "linux".into(),
        public_key: secret.public().unwrap(),
        updated_at: 0,
    };
    (secret, record)
}

fn sealed_for(key_id: &str, plain: &[u8], devices: &[DeviceRecord]) -> SealedKey {
    let (nonce, ciphertext, wraps) = seal(key_id, plain, devices).unwrap();
    SealedKey { nonce, ciphertext, wraps, algo: None, fingerprint: None, public_key: None, encrypted: false, has_passphrase: false, origin: None }
}

#[test]
fn each_chosen_device_opens_the_key_and_no_other_does() {
    let (a, ra) = device("a");
    let (b, rb) = device("b");
    let (c, _) = device("c");
    let sealed = sealed_for("k1", b"secret material", &[ra, rb]);
    assert_eq!(open("k1", &sealed, &a).unwrap().unwrap().as_slice(), b"secret material");
    assert_eq!(open("k1", &sealed, &b).unwrap().unwrap().as_slice(), b"secret material");
    assert!(open("k1", &sealed, &c).unwrap().is_none());
}

#[test]
fn a_device_whose_key_changed_is_not_let_in() {
    let (_, ra) = device("a");
    let sealed = sealed_for("k1", b"x", &[ra]);
    // Same device id, new key pair (its device-only vault was lost).
    let (a2, _) = device("a");
    assert!(open("k1", &sealed, &a2).unwrap().is_none());
}

#[test]
fn a_wrap_moved_to_another_key_or_device_does_not_open() {
    let (a, ra) = device("a");
    let (b, rb) = device("b");
    let sealed = sealed_for("k1", b"x", &[ra.clone(), rb]);
    // The same ciphertext presented as another key id.
    assert!(open("k2", &sealed, &a).is_err());
    // b's wrap relabelled as a's.
    let mut tampered = sealed.clone();
    let mut w = tampered.wraps[1].clone();
    w.device_id = "a".into();
    w.device_public = ra.public_key.clone();
    tampered.wraps = vec![w];
    assert!(open("k1", &tampered, &a).is_err());
    drop(b);
}

#[test]
fn sealing_twice_gives_different_ciphertext() {
    let (_, ra) = device("a");
    let one = sealed_for("k1", b"same", std::slice::from_ref(&ra));
    let two = sealed_for("k1", b"same", &[ra]);
    assert_ne!(one.ciphertext, two.ciphertext);
    assert_ne!(one.wraps[0].ephemeral, two.wraps[0].ephemeral);
}

#[test]
fn no_devices_is_refused() {
    assert!(seal("k1", b"x", &[]).is_err());
}

#[test]
fn a_damaged_ciphertext_is_an_error_not_garbage() {
    let (a, ra) = device("a");
    let mut sealed = sealed_for("k1", b"secret", &[ra]);
    let mut raw = B64.decode(&sealed.ciphertext).unwrap();
    raw[0] ^= 1;
    sealed.ciphertext = B64.encode(raw);
    assert!(open("k1", &sealed, &a).is_err());
}
