//! Opens Reacher CM vault bundles, as the Sync server stores them, with a
//! user's identity: the web app does this in the browser (WebAssembly), so
//! the server never sees a key or a secret.
//!
//! The formats are the app's own (`src-tauri/src/vault`); the app's tests
//! open bundles it wrote with this crate, so the two cannot drift apart.
//!
//! - The identity's key-encryption key: HKDF-SHA256(salt = the identity's
//!   salt, key = its X25519 secret, info `reach-vault-kek`).
//! - A vault's master key: XChaCha20-Poly1305 under that key (the vault's
//!   owner), or under HKDF(X25519(identity, inviter), `vault-member-dek`)
//!   (a member). Both stored as `{"nonce":[..24],"ciphertext":[..]}`.
//! - The record key: HKDF(master, `reach-sync-record-v1`); the bundle body
//!   key: HKDF(record key, `reach-bundle-v1`).
//! - Each record: format byte 1, nonce, ciphertext; its secret's payload
//!   under its own key, wrapped by the master key.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

pub mod edit;
pub mod enrollment;
pub mod history;
#[cfg(feature = "wasm")]
mod wasm;

const BUNDLE_FORMAT: u8 = 1;
const BODY_LABEL: &str = "reach-bundle-v1";
const RECORD_FORMAT: u8 = 1;

/// Why a vault did not open. Messages carry no secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Not a vault bundle, or damaged.
    Format(String),
    /// Written by a newer app.
    NewerFormat,
    /// This identity has no key for the vault.
    NotMember,
    /// A key or seal does not match.
    Decrypt(String),
    /// The master password does not open the identity.
    WrongPassword,
    /// A shared vault's key was not issued by the owner this identity trusts.
    UntrustedKey,
    /// The account may only read this vault.
    ReadOnly,
}

impl Error {
    /// A short stable code, for the web app to translate.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Format(_) => "format",
            Error::NewerFormat => "newer_format",
            Error::NotMember => "not_member",
            Error::Decrypt(_) => "decrypt",
            Error::WrongPassword => "wrong_password",
            Error::UntrustedKey => "untrusted_key",
            Error::ReadOnly => "read_only",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Format(m) => write!(f, "the vault file is damaged ({m})"),
            Error::NewerFormat => f.write_str("the vault file was written by a newer Reacher CM"),
            Error::NotMember => f.write_str("this identity has no key for the vault"),
            Error::Decrypt(m) => write!(f, "the vault does not open with this identity ({m})"),
            Error::WrongPassword => f.write_str("the master password is not correct"),
            Error::UntrustedKey => f.write_str("the shared vault key was not issued by its owner"),
            Error::ReadOnly => f.write_str("this account may only read the vault"),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) type Result<T> = std::result::Result<T, Error>;

fn format(m: &str) -> Error {
    Error::Format(m.into())
}

/// A user's identity: the keys every vault key is wrapped for.
pub struct Identity {
    pub user_uuid: String,
    salt: [u8; 32],
    secret: StaticSecret,
}

impl Identity {
    pub fn new(user_uuid: impl Into<String>, salt: [u8; 32], secret: [u8; 32]) -> Self {
        Self {
            user_uuid: user_uuid.into(),
            salt,
            secret: StaticSecret::from(secret),
        }
    }

    /// From the base64 text the app's device transfer carries.
    pub fn from_base64(user_uuid: &str, salt: &str, secret: &str) -> Result<Self> {
        let salt: [u8; 32] = decode32(salt).ok_or_else(|| format("identity salt"))?;
        let secret = Zeroizing::new(decode32(secret).ok_or_else(|| format("identity key"))?);
        Ok(Self::new(user_uuid, salt, *secret))
    }

    /// The identity the master password opens: the copy of the key the app
    /// keeps sealed under Argon2id(password, salt) (64 MiB, 3 passes, 4 lanes).
    /// `public_key` must match, so a wrong copy is not taken for the key.
    pub fn unlock(
        user_uuid: &str,
        salt: &str,
        encrypted_key: &str,
        nonce: &str,
        public_key: &str,
        password: &str,
    ) -> Result<Self> {
        use argon2::{Algorithm, Argon2, Params, Version};
        let salt: [u8; 32] = decode32(salt).ok_or_else(|| format("identity salt"))?;
        let nonce: [u8; 24] = BASE64
            .decode(nonce.trim())
            .ok()
            .and_then(|n| n.try_into().ok())
            .ok_or_else(|| format("identity nonce"))?;
        let sealed = BASE64
            .decode(encrypted_key.trim())
            .map_err(|_| format("identity key"))?;
        let params = Params::new(65536, 3, 4, Some(32)).map_err(|_| format("password key"))?;
        let mut kek = Zeroizing::new([0u8; 32]);
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password.as_bytes(), &salt, kek.as_mut())
            .map_err(|_| format("password key"))?;
        let secret = Zeroizing::new(
            XChaCha20Poly1305::new((&*kek).into())
                .decrypt(&XNonce::from(nonce), sealed.as_slice())
                .map_err(|_| Error::WrongPassword)?,
        );
        let secret: [u8; 32] = secret.as_slice().try_into().map_err(|_| format("identity key"))?;
        let identity = Self::new(user_uuid, salt, secret);
        if Some(identity.public_key()) != decode32(public_key) {
            return Err(format("identity public key"));
        }
        Ok(identity)
    }

    pub fn public_key(&self) -> [u8; 32] {
        PublicKey::from(&self.secret).to_bytes()
    }

    fn kek(&self) -> Zeroizing<[u8; 32]> {
        let mut kek = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(Some(&self.salt), self.secret.as_bytes())
            .expand(b"reach-vault-kek", kek.as_mut())
            .expect("32 bytes is a valid HKDF length");
        kek
    }

    fn member_key(&self, inviter: &[u8; 32]) -> Zeroizing<[u8; 32]> {
        let shared = self.secret.diffie_hellman(&PublicKey::from(*inviter));
        let mut key = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(None, shared.as_bytes())
            .expand(b"vault-member-dek", key.as_mut())
            .expect("32 bytes is a valid HKDF length");
        key
    }
}

fn decode32(text: &str) -> Option<[u8; 32]> {
    let bytes = Zeroizing::new(BASE64.decode(text.trim()).ok()?);
    bytes.as_slice().try_into().ok()
}

/// A key wrapped with XChaCha20-Poly1305, as the app stores it.
#[derive(Deserialize)]
struct Wrapped {
    nonce: [u8; 24],
    ciphertext: Vec<u8>,
}

fn unwrap_key(key: &[u8; 32], wrapped_json: &str) -> Result<Zeroizing<[u8; 32]>> {
    let wrapped: Wrapped = serde_json::from_str(wrapped_json).map_err(|_| format("wrapped key"))?;
    unwrap_wrapped(key, &wrapped)
}

fn unwrap_wrapped(key: &[u8; 32], wrapped: &Wrapped) -> Result<Zeroizing<[u8; 32]>> {
    let plain = Zeroizing::new(
        XChaCha20Poly1305::new(key.into())
            .decrypt(&XNonce::from(wrapped.nonce), wrapped.ciphertext.as_slice())
            .map_err(|_| Error::Decrypt("wrapped key".into()))?,
    );
    let mut out = Zeroizing::new([0u8; 32]);
    if plain.len() != 32 {
        return Err(format("wrapped key length"));
    }
    out.copy_from_slice(&plain);
    Ok(out)
}

/// The bundle file as stored: header and members in the clear, sealed body.
#[derive(Deserialize, Serialize)]
struct File {
    format: u8,
    header: Vec<serde_json::Value>,
    #[serde(default)]
    members: Vec<Vec<serde_json::Value>>,
    body: String,
}

#[derive(Deserialize)]
struct Body {
    #[serde(default)]
    counter: i64,
    records: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct Sealed {
    id: String,
    version: i64,
    deleted: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    nonce: String,
    #[serde(default)]
    ciphertext: String,
    #[serde(default)]
    wrapped_dek: String,
    #[serde(default)]
    created_at: i64,
    #[serde(default)]
    updated_at: i64,
}

fn text(v: Option<&serde_json::Value>) -> Option<&str> {
    v?.get("t")?.as_str()
}

/// What a bundle says about its vault without any key.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct VaultInfo {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub vault_type: String,
}

/// One secret of a vault, decrypted.
#[derive(Clone, Serialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    /// What the item is, such as `session`, `credential` or `setting`.
    pub category: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// The decrypted payload: JSON for sessions and most other items.
    #[serde(skip)]
    pub data: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Item")
            .field("id", &self.id)
            .field("category", &self.category)
            .finish_non_exhaustive()
    }
}

/// An opened vault.
#[derive(Debug)]
pub struct Vault {
    pub info: VaultInfo,
    /// The body's counter: grows with every write of the file.
    pub counter: i64,
    pub items: Vec<Item>,
}

fn parse(data: &[u8]) -> Result<File> {
    let file: File = serde_json::from_slice(data).map_err(|_| format("not a vault file"))?;
    if file.format > BUNDLE_FORMAT {
        return Err(Error::NewerFormat);
    }
    if file.format != BUNDLE_FORMAT || file.header.len() != 7 {
        return Err(format("header"));
    }
    Ok(file)
}

/// The vault a bundle holds, without opening it.
pub fn read_info(data: &[u8]) -> Result<VaultInfo> {
    info(&parse(data)?)
}

fn info(file: &File) -> Result<VaultInfo> {
    let h = &file.header;
    Ok(VaultInfo {
        id: text(h.first())
            .ok_or_else(|| format("vault id"))?
            .to_string(),
        name: text(h.get(1)).unwrap_or_default().to_string(),
        owner: text(h.get(3)).ok_or_else(|| format("owner"))?.to_string(),
        vault_type: text(h.get(5))
            .map(|raw| serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.to_string()))
            .unwrap_or_default(),
    })
}

/// The vault's master key for `identity`: as its owner, or as a member.
fn master_key(file: &File, vault: &VaultInfo, identity: &Identity) -> Result<Zeroizing<[u8; 32]>> {
    if vault.owner == identity.user_uuid {
        let wrapped = text(file.header.get(6)).ok_or_else(|| format("owner key"))?;
        return unwrap_key(&identity.kek(), wrapped);
    }
    let member = file
        .members
        .iter()
        .find(|m| text(m.first()) == Some(identity.user_uuid.as_str()))
        .ok_or(Error::NotMember)?;
    let wrapped = text(member.get(2)).ok_or_else(|| format("member key"))?;
    let inviter = text(member.get(5))
        .and_then(decode32)
        .ok_or_else(|| format("inviter key"))?;
    unwrap_key(&identity.member_key(&inviter), wrapped)
}

fn derive(key: &[u8], salt: Option<&[u8]>, info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(salt, key)
        .expand(info, out.as_mut())
        .expect("32 bytes is a valid HKDF length");
    out
}

fn remote_id(record_key: &[u8; 32], vault_id: &str, id: &str) -> String {
    let mut out = [0u8; 16];
    Hkdf::<Sha256>::new(Some(b"reach-sync-id-v1"), record_key)
        .expand_multi_info(&[vault_id.as_bytes(), b"\0", id.as_bytes()], &mut out)
        .expect("16 bytes is a valid HKDF length");
    out.iter().map(|b| format!("{b:02x}")).collect()
}

fn body_aad(file: &File, vault_id: &str) -> Result<Vec<u8>> {
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(&file.header).map_err(|_| format("header"))?);
    digest.update([0]);
    digest.update(serde_json::to_vec(&file.members).map_err(|_| format("members"))?);
    let mut out = vec![BUNDLE_FORMAT];
    out.extend_from_slice(BODY_LABEL.as_bytes());
    out.push(0);
    out.extend_from_slice(vault_id.as_bytes());
    out.push(0);
    out.extend_from_slice(&digest.finalize());
    Ok(out)
}

/// Open a vault bundle with `identity`: every live item, decrypted.
pub fn open(data: &[u8], identity: &Identity) -> Result<Vault> {
    let file = parse(data)?;
    let vault = info(&file)?;
    let master = master_key(&file, &vault, identity)?;
    open_with(&file, vault, &master)
}

/// What the Sync server says about one organization vault for this account:
/// the role, the key's epoch and the key itself, wrapped for this identity.
pub struct OrganizationAccess<'a> {
    pub organization: &'a str,
    pub vault: &'a str,
    pub role: &'a str,
    pub key_epoch: u64,
    /// `None` only for the owner before the first rotation: the bundle's
    /// own header then holds the owner's key.
    pub wrapped_key: Option<&'a str>,
}

#[derive(Deserialize)]
struct Envelope {
    issuer: String,
    wrapped: Wrapped,
    #[serde(default)]
    scope: Option<EnvelopeScope>,
}

#[derive(Deserialize)]
struct EnvelopeScope {
    epoch: u64,
    role: String,
}

/// Open an organization vault. `owner` is the owner's public key (base64)
/// as the approving device verified it: a key issued by anyone else is refused.
pub fn open_organization(
    data: &[u8],
    identity: &Identity,
    access: &OrganizationAccess<'_>,
    owner: &str,
) -> Result<Vault> {
    let file = parse(data)?;
    let vault = info(&file)?;
    let master = organization_master(&file, &vault, identity, access, owner)?;
    open_with(&file, vault, &master)
}

/// An organization vault's master key for `identity` (see `open_organization`).
fn organization_master(
    file: &File,
    vault: &VaultInfo,
    identity: &Identity,
    access: &OrganizationAccess<'_>,
    owner: &str,
) -> Result<Zeroizing<[u8; 32]>> {
    let owner = decode32(owner).ok_or_else(|| format("owner key"))?;
    let Some(encoded) = access.wrapped_key else {
        if access.role != "owner" || access.key_epoch != 0 || owner != identity.public_key() {
            return Err(Error::NotMember);
        }
        return master_key(file, vault, identity);
    };
    organization_key(identity, access, encoded, &owner)
}

/// The master key an organization envelope wraps for `identity`.
#[doc(hidden)]
pub fn organization_key(
    identity: &Identity,
    access: &OrganizationAccess<'_>,
    encoded: &str,
    owner: &[u8; 32],
) -> Result<Zeroizing<[u8; 32]>> {
    let envelope: Envelope = BASE64
        .decode(encoded.trim())
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .ok_or_else(|| format("shared vault key"))?;
    let issuer = decode32(&envelope.issuer).ok_or_else(|| format("shared vault key"))?;
    if &issuer != owner {
        return Err(Error::UntrustedKey);
    }
    let role = if access.role == "owner" { "owner" } else { "member" };
    let info = match &envelope.scope {
        Some(scope) if scope.epoch == access.key_epoch && scope.role == role => {
            let mut info = b"reachercm-organization-vault-envelope-v2\0".to_vec();
            info.extend_from_slice(&scope.epoch.to_be_bytes());
            info.extend_from_slice(scope.role.as_bytes());
            info
        }
        Some(_) => return Err(Error::UntrustedKey),
        None => b"reachercm-organization-vault".to_vec(),
    };
    let organization = uuid::Uuid::parse_str(access.organization).map_err(|_| format("organization"))?;
    let vault_id = uuid::Uuid::parse_str(access.vault).map_err(|_| format("vault id"))?;
    let mut context = [0u8; 32];
    context[..16].copy_from_slice(organization.as_bytes());
    context[16..].copy_from_slice(vault_id.as_bytes());
    let shared = identity.secret.diffie_hellman(&PublicKey::from(issuer));
    if !shared.was_contributory() {
        return Err(format("owner key"));
    }
    let mut key = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(&context), shared.as_bytes())
        .expand(&info, key.as_mut())
        .expect("32 bytes is a valid HKDF length");
    unwrap_wrapped(&key, &envelope.wrapped)
}

fn open_with(file: &File, vault: VaultInfo, master: &[u8; 32]) -> Result<Vault> {
    let record_key = derive(master.as_ref(), None, b"reach-sync-record-v1");
    let body_key = derive(record_key.as_ref(), None, BODY_LABEL.as_bytes());

    let sealed = BASE64.decode(&file.body).map_err(|_| format("body"))?;
    if sealed.len() < 24 {
        return Err(format("body"));
    }
    let nonce: [u8; 24] = sealed[..24].try_into().expect("checked length");
    let aad = body_aad(file, &vault.id)?;
    let plain = Zeroizing::new(
        XChaCha20Poly1305::new((&*body_key).into())
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &sealed[24..],
                    aad: &aad,
                },
            )
            .map_err(|_| Error::Decrypt("body".into()))?,
    );
    let body: Body = serde_json::from_slice(&plain).map_err(|_| format("body"))?;

    let record_cipher = XChaCha20Poly1305::new((&*record_key).into());
    let master_cipher = XChaCha20Poly1305::new(master.into());
    let mut items = Vec::new();
    for (remote, sealed) in &body.records {
        let data = BASE64.decode(sealed).map_err(|_| format("record"))?;
        if data.len() < 25 || data[0] != RECORD_FORMAT {
            return Err(format("record"));
        }
        let mut aad = vec![RECORD_FORMAT];
        aad.extend_from_slice(vault.id.as_bytes());
        aad.push(0);
        aad.extend_from_slice(remote.as_bytes());
        let nonce: [u8; 24] = data[1..25].try_into().expect("checked length");
        let plain = Zeroizing::new(
            record_cipher
                .decrypt(
                    &XNonce::from(nonce),
                    Payload {
                        msg: &data[25..],
                        aad: &aad,
                    },
                )
                .map_err(|_| Error::Decrypt("record".into()))?,
        );
        let s: Sealed = serde_json::from_slice(&plain).map_err(|_| format("record"))?;
        if remote_id(&record_key, &vault.id, &s.id) != *remote {
            return Err(Error::Decrypt("record filed under another id".into()));
        }
        if s.deleted {
            continue;
        }
        // The payload, under its own key wrapped by the master key.
        let payload_key = {
            let wrapped: Wrapped =
                serde_json::from_str(&s.wrapped_dek).map_err(|_| format("item key"))?;
            let plain = Zeroizing::new(
                master_cipher
                    .decrypt(&XNonce::from(wrapped.nonce), wrapped.ciphertext.as_slice())
                    .map_err(|_| Error::Decrypt("item key".into()))?,
            );
            let mut key = Zeroizing::new([0u8; 32]);
            if plain.len() != 32 {
                return Err(format("item key length"));
            }
            key.copy_from_slice(&plain);
            key
        };
        let nonce: [u8; 24] = BASE64
            .decode(&s.nonce)
            .ok()
            .and_then(|n| n.try_into().ok())
            .ok_or_else(|| format("item nonce"))?;
        let ciphertext = BASE64.decode(&s.ciphertext).map_err(|_| format("item"))?;
        let data = Zeroizing::new(
            XChaCha20Poly1305::new((&*payload_key).into())
                .decrypt(&XNonce::from(nonce), ciphertext.as_slice())
                .map_err(|_| Error::Decrypt("item".into()))?,
        );
        let _ = s.version;
        items.push(Item {
            id: s.id,
            name: s.name,
            category: s.category,
            created_at: s.created_at,
            updated_at: s.updated_at,
            data,
        });
    }
    Ok(Vault {
        info: vault,
        counter: body.counter,
        items,
    })
}
