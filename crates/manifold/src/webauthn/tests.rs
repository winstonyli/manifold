use super::*;
use manifold_view_protocol::Uv;
use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};

/// The CBOR the authenticator writes: unsigned and negative integers, byte and text strings, maps. Definite lengths
/// only, as the canonical form has.
#[derive(Debug, PartialEq)]
enum Cbor {
    Int(i64),
    Bytes(Vec<u8>),
    Text(String),
    Map(Vec<(Cbor, Cbor)>),
}

/// Reads one item from `bytes` at `*at`, moving `*at` past it.
fn read(bytes: &[u8], at: &mut usize) -> Cbor {
    let head = bytes[*at];
    *at += 1;
    let (major, info) = (head >> 5, head & 0x1f);
    let n = match info {
        0..24 => u64::from(info),
        24 => {
            *at += 1;
            u64::from(bytes[*at - 1])
        }
        25 => {
            *at += 2;
            u64::from(u16::from_be_bytes([bytes[*at - 2], bytes[*at - 1]]))
        }
        _ => panic!("length form {info} is not used"),
    };
    let take = |at: &mut usize| {
        let slice = bytes[*at..*at + n as usize].to_vec();
        *at += n as usize;
        slice
    };
    match major {
        0 => Cbor::Int(n as i64),
        1 => Cbor::Int(-1 - n as i64),
        2 => Cbor::Bytes(take(at)),
        3 => Cbor::Text(String::from_utf8(take(at)).unwrap()),
        5 => Cbor::Map((0..n).map(|_| (read(bytes, at), read(bytes, at))).collect()),
        _ => panic!("major type {major} is not used"),
    }
}

/// The whole of `bytes` as one item: no byte may trail.
fn read_all(bytes: &[u8]) -> Cbor {
    let mut at = 0;
    let item = read(bytes, &mut at);
    assert_eq!(at, bytes.len(), "no bytes trail");
    item
}

fn challenge() -> String {
    b64u(&[7u8; 32])
}

fn create_ask(cred_props: bool) -> PasskeyAsk {
    PasskeyAsk {
        origin: "https://a.test".into(),
        rp: "a.test".into(),
        challenge: challenge(),
        uv: Uv::Preferred,
        op: PasskeyOp::Create { user_id: b64u(b"user-1"), name: "alice".into(), exclude: vec![], cred_props },
    }
}

fn get_ask() -> PasskeyAsk {
    PasskeyAsk { op: PasskeyOp::Get { allow: vec![] }, ..create_ask(false) }
}

/// The reply's `credential` as JSON.
fn credential(reply: &str) -> Value {
    serde_json::from_str::<Value>(reply).unwrap()["credential"].clone()
}

fn field(v: &Value, name: &str) -> Vec<u8> {
    unb64u(v["response"][name].as_str().unwrap()).unwrap()
}

/// A passkey made for `a.test` and its create reply.
fn made(uv: bool) -> (Passkey, Value) {
    let (passkey, reply) = create(&create_ask(false), uv).unwrap();
    (passkey, credential(&reply))
}

/// The uncompressed point of the SPKI a create reply carries.
fn point_of(created: &Value) -> Vec<u8> {
    let spki = field(created, "publicKey");
    assert_eq!(spki[..26], SPKI_PREFIX);
    assert_eq!(spki.len(), 91);
    spki[26..].to_vec()
}

#[test]
fn a_create_reply_carries_a_valid_attestation() {
    let (passkey, created) = made(false);
    assert_eq!(created["type"], "public-key");
    assert_eq!(created["authenticatorAttachment"], "platform");
    assert_eq!(created["response"]["publicKeyAlgorithm"], -7);
    assert_eq!(created["response"]["transports"], json!(["internal"]));
    assert_eq!(created["id"], passkey.id.as_str());

    let Cbor::Map(entries) = read_all(&field(&created, "attestationObject")) else { panic!("a map") };
    let keys: Vec<&Cbor> = entries.iter().map(|(k, _)| k).collect();
    let names = ["fmt", "attStmt", "authData"].map(|k| Cbor::Text(k.into()));
    assert_eq!(keys, names.iter().collect::<Vec<_>>(), "canonical key order");
    assert_eq!(entries[0].1, Cbor::Text("none".into()), "fmt");
    assert_eq!(entries[1].1, Cbor::Map(vec![]), "attStmt is empty");
    let Cbor::Bytes(data) = &entries[2].1 else { panic!("authData is bytes") };
    assert_eq!(*data, field(&created, "authenticatorData"), "the response repeats it");

    assert_eq!(data[..32], sha256(b"a.test"), "rpIdHash");
    assert_eq!(data[32], 0x49, "UP, BE and AT, no UV");
    assert_eq!(data[33..37], [0, 0, 0, 0], "counter 0");
    assert_eq!(data[37..53], [0u8; 16], "AAGUID");
    assert_eq!(u16::from_be_bytes([data[53], data[54]]), 16);
    assert_eq!(data[55..71], unb64u(&passkey.id).unwrap()[..], "the attested id is the credential id");
    let Cbor::Map(cose) = read_all(&data[71..]) else { panic!("the key is a map") };
    let (x, y) = (Cbor::Bytes(point_of(&created)[1..33].to_vec()), Cbor::Bytes(point_of(&created)[33..].to_vec()));
    let expected = vec![
        (Cbor::Int(1), Cbor::Int(2)),
        (Cbor::Int(3), Cbor::Int(-7)),
        (Cbor::Int(-1), Cbor::Int(1)),
        (Cbor::Int(-2), x),
        (Cbor::Int(-3), y),
    ];
    assert_eq!(cose, expected, "the COSE key is the SPKI's point, in canonical order");

    assert_eq!((passkey.rp.as_str(), passkey.user_id.as_str(), passkey.name.as_str()), ("a.test", "dXNlci0x", "alice"));
    assert!(!passkey.hidden);
    let pkcs8 = unb64u(&passkey.key).unwrap();
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &pkcs8, &SystemRandom::new()).unwrap();
    assert_eq!(pair.public_key().as_ref(), point_of(&created), "the stored key is the attested one");
}

#[test]
fn a_get_signature_verifies_with_ring() {
    let (passkey, created) = made(false);
    let point = point_of(&created);
    let reply = credential(&get(&get_ask(), &passkey, false).unwrap());
    assert_eq!(reply["id"], passkey.id.as_str());
    assert_eq!(field(&reply, "userHandle"), b"user-1", "the user handle is the record's user id");
    let (client, data, signature) =
        (field(&reply, "clientDataJSON"), field(&reply, "authenticatorData"), field(&reply, "signature"));
    assert_eq!(data.len(), 37, "no attested data on a get");
    let signed = [data.as_slice(), &sha256(&client)].concat();
    let key = UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &point);
    key.verify(&signed, &signature).expect("the signature verifies");
    for i in [0, 36, data.len() + 31] {
        let mut bad = signed.clone();
        bad[i] ^= 1;
        assert!(key.verify(&bad, &signature).is_err(), "a changed byte {i} fails");
    }
}

#[test]
fn client_data_is_exact() {
    let (passkey, created) = made(false);
    let text = |v: Vec<u8>| String::from_utf8(v).unwrap();
    let c = challenge();
    assert_eq!(
        text(field(&created, "clientDataJSON")),
        format!(r#"{{"type":"webauthn.create","challenge":"{c}","origin":"https://a.test","crossOrigin":false}}"#)
    );
    let reply = credential(&get(&get_ask(), &passkey, false).unwrap());
    assert_eq!(
        text(field(&reply, "clientDataJSON")),
        format!(r#"{{"type":"webauthn.get","challenge":"{c}","origin":"https://a.test","crossOrigin":false}}"#)
    );
    let odd = PasskeyAsk { origin: "http://x.localhost:8080".into(), ..get_ask() };
    let reply = credential(&get(&odd, &Passkey { rp: "a.test".into(), ..passkey }, false).unwrap());
    assert!(text(field(&reply, "clientDataJSON")).contains(r#""origin":"http://x.localhost:8080""#));
}

#[test]
fn uv_sets_its_bit() {
    let (passkey, created) = made(true);
    assert_eq!(field(&created, "authenticatorData")[32], 0x4d, "UP, UV, BE, AT");
    for (uv, flags) in [(false, 0x09), (true, 0x0d)] {
        let reply = credential(&get(&get_ask(), &passkey, uv).unwrap());
        assert_eq!(field(&reply, "authenticatorData")[32], flags, "uv {uv}");
    }
}

#[test]
fn cred_props_only_when_asked() {
    let (_, reply) = create(&create_ask(true), false).unwrap();
    assert_eq!(credential(&reply)["clientExtensionResults"], json!({"credProps": {"rk": true}}));
    let (passkey, reply) = create(&create_ask(false), false).unwrap();
    assert_eq!(credential(&reply)["clientExtensionResults"], json!({}));
    let reply = credential(&get(&get_ask(), &passkey, false).unwrap());
    assert_eq!(reply["clientExtensionResults"], json!({}));
}

#[test]
fn bad_fields_give_none() {
    let (passkey, _) = made(false);
    assert!(create(&get_ask(), false).is_none(), "a get is not a create");
    assert!(get(&create_ask(false), &passkey, false).is_none(), "a create is not a get");
    assert!(create(&PasskeyAsk { challenge: "not base64!".into(), ..create_ask(false) }, false).is_none());
    assert!(create(&PasskeyAsk { challenge: format!("{}=", challenge()), ..create_ask(false) }, false).is_none());
    let bad_user = PasskeyOp::Create { user_id: "!".into(), name: String::new(), exclude: vec![], cred_props: false };
    assert!(create(&PasskeyAsk { op: bad_user, ..create_ask(false) }, false).is_none());
    assert!(get(&PasskeyAsk { challenge: "!".into(), ..get_ask() }, &passkey, false).is_none());
    assert!(get(&get_ask(), &Passkey { key: "!".into(), ..passkey.clone() }, false).is_none(), "an undecodable key");
    assert!(get(&get_ask(), &Passkey { key: b64u(b"not pkcs8"), ..passkey.clone() }, false).is_none());
    assert!(get(&get_ask(), &Passkey { id: "!".into(), ..passkey.clone() }, false).is_none());
    assert!(get(&get_ask(), &Passkey { user_id: "!".into(), ..passkey.clone() }, false).is_none());
    assert!(get(&get_ask(), &Passkey { rp: "b.test".into(), ..passkey }, false).is_none(), "another rp's passkey");
}
