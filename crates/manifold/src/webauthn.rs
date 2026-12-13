//! The app as a WebAuthn authenticator: the passkeys it makes (ES256, `none` attestation) and the assertions it signs.
//! A pure signer: the keys live in the jar (`Passkey::key`, PKCS#8) and never leave this module and the jar file; a
//! reply carries the public key and signatures only. The ask and Windows Hello that decide *whether* to sign are
//! `tabs::jar_passkeys`; the byte formats here follow WebAuthn Level 3 §6 and were checked against
//! `@simplewebauthn/server` 14.2.0.

use manifold_view_protocol::{b64u, unb64u, PasskeyAsk, PasskeyOp};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::jar::Passkey;

/// The 26 bytes before an uncompressed P-256 point in a SubjectPublicKeyInfo.
const SPKI_PREFIX: [u8; 26] = [
    0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce,
    0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
];

const FLAG_UP: u8 = 0x01;
const FLAG_UV: u8 = 0x04;
/// Backup eligible. BS stays 0: the passkey lives in one jar file on this device.
const FLAG_BE: u8 = 0x08;
const FLAG_AT: u8 = 0x40;

/// The bytes of a credential id.
const ID_LEN: usize = 16;

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// A CBOR byte string header (major type 2) for `len` bytes, then the bytes. Lengths here stay under 64 KiB.
fn cbor_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    match bytes.len() {
        n @ 0..24 => out.push(0x40 | n as u8),
        n @ 24..256 => out.extend([0x58, n as u8]),
        n => out.extend([0x59, (n >> 8) as u8, n as u8]),
    }
    out.extend(bytes);
}

/// The COSE_Key of an ES256 public key as its canonical CBOR map `{1: 2, 3: -7, -1: 1, -2: x, -3: y}`.
fn cose_key(point: &[u8]) -> Vec<u8> {
    let mut out = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21];
    cbor_bytes(&mut out, &point[1..33]);
    out.push(0x22);
    cbor_bytes(&mut out, &point[33..65]);
    out
}

/// The authenticator data: SHA-256(rp) ‖ flags ‖ counter 0, and for a create the attested data (AAGUID of zeros, the
/// id, the COSE key) with AT set.
fn auth_data(rp: &str, uv: bool, attested: Option<(&[u8], &[u8])>) -> Vec<u8> {
    let mut flags = FLAG_UP | FLAG_BE;
    if uv {
        flags |= FLAG_UV;
    }
    if attested.is_some() {
        flags |= FLAG_AT;
    }
    let mut out = sha256(rp.as_bytes()).to_vec();
    out.push(flags);
    out.extend(0u32.to_be_bytes());
    if let Some((id, point)) = attested {
        out.extend([0u8; 16]);
        out.extend((id.len() as u16).to_be_bytes());
        out.extend(id);
        out.extend(cose_key(point));
    }
    out
}

/// `{"fmt": "none", "attStmt": {}, "authData": <bytes>}`, in that key order.
fn attestation_object(auth_data: &[u8]) -> Vec<u8> {
    let mut out = vec![0xa3];
    out.extend([0x63, b'f', b'm', b't', 0x64, b'n', b'o', b'n', b'e']);
    out.extend([0x67, b'a', b't', b't', b'S', b't', b'm', b't', 0xa0]);
    out.extend([0x68, b'a', b'u', b't', b'h', b'D', b'a', b't', b'a']);
    cbor_bytes(&mut out, auth_data);
    out
}

/// The JSON the browser would hand the page as `clientDataJSON`, exactly (no other member, no reordering).
fn client_data(kind: &str, ask: &PasskeyAsk) -> String {
    let s = |text: &str| serde_json::to_string(text).expect("a string serializes");
    format!(
        r#"{{"type":{},"challenge":{},"origin":{},"crossOrigin":false}}"#,
        s(kind),
        s(&ask.challenge),
        s(&ask.origin)
    )
}

fn results(cred_props: bool) -> Value {
    if cred_props {
        json!({"credProps": {"rk": true}})
    } else {
        json!({})
    }
}

/// A new passkey for `ask` (a `Create`) and the reply JSON for the page, or `None` when the op is a `Get` or a field
/// does not decode. `uv` is whether Windows Hello confirmed the user. The record's key is its PKCS#8 bytes.
pub(crate) fn create(ask: &PasskeyAsk, uv: bool) -> Option<(Passkey, String)> {
    let PasskeyOp::Create { user_id, name, cred_props, .. } = &ask.op else { return None };
    unb64u(&ask.challenge)?;
    unb64u(user_id)?;
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).ok()?;
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).ok()?;
    let point = pair.public_key().as_ref();
    let mut id = [0u8; ID_LEN];
    rng.fill(&mut id).ok()?;

    let data = auth_data(&ask.rp, uv, Some((&id, point)));
    let spki = [SPKI_PREFIX.as_slice(), point].concat();
    let id_text = b64u(&id);
    let reply = json!({"credential": {
        "id": id_text,
        "type": "public-key",
        "authenticatorAttachment": "platform",
        "clientExtensionResults": results(*cred_props),
        "response": {
            "clientDataJSON": b64u(client_data("webauthn.create", ask).as_bytes()),
            "attestationObject": b64u(&attestation_object(&data)),
            "authenticatorData": b64u(&data),
            "publicKey": b64u(&spki),
            "publicKeyAlgorithm": -7,
            "transports": ["internal"],
        },
    }});
    let passkey = Passkey {
        id: id_text,
        rp: ask.rp.clone(),
        user_id: user_id.clone(),
        name: name.clone(),
        key: b64u(pkcs8.as_ref()),
        hidden: false,
    };
    Some((passkey, reply.to_string()))
}

/// The reply JSON for `ask` (a `Get`) signed by `passkey`, or `None` when the op is a `Create`, the passkey is for
/// another rp, or a field or the key does not decode.
pub(crate) fn get(ask: &PasskeyAsk, passkey: &Passkey, uv: bool) -> Option<String> {
    let PasskeyOp::Get { .. } = &ask.op else { return None };
    if passkey.rp != ask.rp {
        return None;
    }
    unb64u(&ask.challenge)?;
    unb64u(&passkey.id)?;
    unb64u(&passkey.user_id)?;
    let rng = SystemRandom::new();
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &unb64u(&passkey.key)?, &rng).ok()?;

    let data = auth_data(&ask.rp, uv, None);
    let client = client_data("webauthn.get", ask);
    let signed = [data.as_slice(), &sha256(client.as_bytes())].concat();
    let signature = pair.sign(&rng, &signed).ok()?;
    let reply = json!({"credential": {
        "id": passkey.id,
        "type": "public-key",
        "authenticatorAttachment": "platform",
        "clientExtensionResults": results(false),
        "response": {
            "clientDataJSON": b64u(client.as_bytes()),
            "authenticatorData": b64u(&data),
            "signature": b64u(signature.as_ref()),
            "userHandle": passkey.user_id,
        },
    }});
    Some(reply.to_string())
}

#[cfg(test)]
mod tests;
