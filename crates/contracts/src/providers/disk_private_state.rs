//! Disk-backed [`PrivateStateProvider`] on top of `redb`.
//!
//! Mirrors the behavior of
//! `@midnight-ntwrk/midnight-js-level-private-state-provider`, but uses
//! redb (pure Rust embedded ACID kv store) instead of `LevelDB`. Every
//! value is encrypted at rest with the AES-256-GCM envelope from
//! [`crate::providers::storage_encryption`] (same wire format as TS),
//! so an export from this provider can be decrypted by the TS `LevelDB`
//! provider and vice versa — the only thing that differs is the on-disk
//! container, not the byte layout of individual ciphertexts.
//!
//! # Storage layout
//!
//! One `redb::Database` file. Three static tables:
//!
//! | Table            | Key                                 | Value              |
//! |------------------|-------------------------------------|--------------------|
//! | `meta`           | `[account_hash(16) || tag]`         | salt(32) / version |
//! | `private_states` | `[account_hash(16) || addr(32) || ps_id_utf8]` | envelope (UTF-8) |
//! | `signing_keys`   | `[account_hash(16) || addr(32)]`    | envelope (UTF-8)   |
//!
//! `account_hash` is `sha256(account_id)[..16]` so the same database
//! file can host multiple wallets without collision. Pass an empty
//! account id to opt out — every operation then maps to the all-zeros
//! account-hash prefix.
//!
//! # Encryption
//!
//! - One **stored salt** per (database, account). Generated on first
//!   write, persisted in the `meta` table.
//! - Each value's ciphertext is wrapped in the standard envelope
//!   `[v||salt||iv||tag||ct]` (base64). The salt in every envelope
//!   matches the stored salt — encrypted-cache hit avoids re-deriving
//!   the AES key with PBKDF2 on every read/write.
//! - Importer path: if a value's envelope reports `V1`, transparently
//!   re-encrypt with `V2` after a successful read. Matches TS
//!   `subLevelMaybeGet`.
//!
//! # Concurrency
//!
//! redb itself serializes writers (one writer at a time, MVCC reads).
//! On top of that we keep a per-instance `tokio::sync::RwLock` over
//! the in-memory cipher cache + current-contract-address scope, so
//! callers can safely share an `Arc<DiskPrivateStateProvider>` across
//! tasks. All redb work happens inside `tokio::task::spawn_blocking`
//! so a slow disk doesn't stall the runtime's reactor.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use moonproof_ledger::signatures::SigningKey;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::serialize::{Deserializable, Serializable};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;

use crate::error::{ContractRuntimeError, Result};
use crate::providers::private_state::{
    ExportPrivateStatesOptions, ExportSigningKeysOptions, ImportConflictStrategy,
    ImportPrivateStatesOptions, ImportPrivateStatesResult, ImportSigningKeysOptions,
    ImportSigningKeysResult, PrivateStateExport, PrivateStateProvider, SigningKeyExport,
    MAX_EXPORT_SIGNING_KEYS, MAX_EXPORT_STATES,
};
use crate::providers::storage_encryption::{
    parse_envelope, Cipher, Salt, StorageEncryptionError, ENCRYPTION_VERSION_V1,
    ENCRYPTION_VERSION_V2, SALT_LENGTH,
};
use crate::types::PrivateStateId;

const PROVIDER_NAME: &str = "DiskPrivateStateProvider";

const PRIVATE_STATE_EXPORT_FORMAT: &str = "midnight-private-state-export";
const SIGNING_KEY_EXPORT_FORMAT: &str = "midnight-signing-key-export";
const PAYLOAD_FORMAT_VERSION: u32 = 1;

const ACCOUNT_HASH_LEN: usize = 16;
const META_TAG_SALT: u8 = 1;
const META_TAG_FORMAT_VERSION: u8 = 2;
const META_TAG_KEY_CHECK: u8 = 3;
/// The plaintext the TS provider encrypts as its key check.
const KEY_CHECK_PLAINTEXT: &str = "midnight-private-state-key-check";
const STORE_FORMAT_VERSION: u32 = 1;

/// Table definitions — names are static so `TableDefinition::new` is happy.
const META_TABLE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("moonproof:meta");
const PRIVATE_STATES_TABLE: TableDefinition<&[u8], &[u8]> =
    TableDefinition::new("moonproof:private_states");
const SIGNING_KEYS_TABLE: TableDefinition<&[u8], &[u8]> =
    TableDefinition::new("moonproof:signing_keys");

/// Every table whose rows are keyed by account and encrypted under the
/// account's key, including the sibling stores sharing this database.
const ACCOUNT_TABLES: [TableDefinition<&[u8], &[u8]>; 5] = [
    PRIVATE_STATES_TABLE,
    SIGNING_KEYS_TABLE,
    crate::providers::disk_pending_tx::TABLE,
    crate::providers::disk_tx_history::TABLE,
    crate::providers::wallet_store::TABLE,
];

/// Source the disk provider consults whenever it needs to derive a
/// fresh AES key (cold-start, password rotation). Implementations can
/// be a static string for tests, a closure that reads from a keystore,
/// a prompt that asks the user, or anything else that produces UTF-8
/// password material.
pub trait PrivateStoragePassword: Send + Sync + std::fmt::Debug {
    /// Return the password used to derive the encryption key.
    fn password(&self) -> Result<String>;
}

/// Static-password source — convenient for tests and CLIs that already
/// resolved the password via [`moonproof_keystore`] / OS keychain.
#[derive(Debug, Clone)]
pub struct StaticPassword(String);

impl StaticPassword {
    #[must_use]
    pub fn new(password: impl Into<String>) -> Self {
        Self(password.into())
    }
}

impl PrivateStoragePassword for StaticPassword {
    fn password(&self) -> Result<String> {
        Ok(self.0.clone())
    }
}

/// Configuration for [`DiskPrivateStateProvider::open`].
pub struct DiskPrivateStateConfig {
    /// Path to the redb database file. Created (with parents) if it
    /// doesn't exist.
    pub db_path: PathBuf,
    /// Account identifier — anything unique per wallet. Hashed into a
    /// 16-byte prefix that namespaces every key. Empty string is
    /// allowed; all keys then live under the all-zeros prefix.
    pub account_id: String,
    /// Password source. The cipher is derived once on first use and
    /// cached; the source is only invoked again on cold start or after
    /// [`DiskPrivateStateProvider::rotate_password`].
    pub password: Arc<dyn PrivateStoragePassword>,
}

impl std::fmt::Debug for DiskPrivateStateConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiskPrivateStateConfig")
            .field("db_path", &self.db_path)
            .field("account_id", &self.account_id)
            .finish_non_exhaustive()
    }
}

/// On-disk redb implementation of [`PrivateStateProvider`].
///
/// Cheap to clone (`Arc` over the inner state). One instance per
/// `(database, account_id)` pair — the cipher cache is keyed on the
/// account, so sharing an instance across accounts would force re-PBKDF2
/// for each switch.
#[derive(Clone)]
pub struct DiskPrivateStateProvider {
    inner: Arc<Inner>,
}

struct Inner {
    db: Arc<Database>,
    account_hash: [u8; ACCOUNT_HASH_LEN],
    password: Arc<dyn PrivateStoragePassword>,
    /// Current contract address set via [`PrivateStateProvider::set_contract_address`].
    /// Applies only to private-state CRUD; signing keys are addressed
    /// explicitly. Per-instance state, never persisted to disk.
    current_address: RwLock<Option<ContractAddress>>,
    /// Cached AES key derived from `(stored salt, password)`. `None`
    /// until first use; populated lazily inside
    /// [`Inner::cipher_for_read_write`].
    cipher_cache: RwLock<Option<CachedCipher>>,
}

#[derive(Clone)]
struct CachedCipher {
    cipher: Cipher,
    salt: Salt,
}

impl std::fmt::Debug for DiskPrivateStateProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiskPrivateStateProvider")
            .field("account_hash", &hex::encode(self.inner.account_hash))
            .finish_non_exhaustive()
    }
}

/// Process-wide registry of open redb handles keyed by canonical
/// database path. redb refuses to open the same file twice within one
/// process — this lets multiple `DiskPrivateStateProvider` instances
/// (e.g. one per `account_id`) share a single underlying handle.
fn db_registry() -> &'static Mutex<HashMap<PathBuf, Weak<Database>>> {
    static REG: OnceLock<Mutex<HashMap<PathBuf, Weak<Database>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn open_or_share_database(path: &std::path::Path) -> Result<Arc<Database>> {
    let canon = registry_key(path)?;
    let mut reg = db_registry().lock().expect("db_registry mutex poisoned");
    if let Some(weak) = reg.get(&canon) {
        if let Some(db) = weak.upgrade() {
            return Ok(db);
        }
    }
    let db = Database::create(path).map_err(|e| disk_error("open database", e))?;
    let arc = Arc::new(db);
    reg.insert(canon, Arc::downgrade(&arc));
    Ok(arc)
}

/// The registry key for `path`: its canonical parent joined with the
/// file name. The file itself cannot be canonicalised before its first
/// open, and keying on the raw path instead makes a path through a
/// symlinked directory (macOS's `/var` -> `/private/var`) register
/// under two keys, so the second open hits redb's lock.
fn registry_key(path: &std::path::Path) -> Result<PathBuf> {
    let file = path
        .file_name()
        .ok_or_else(|| disk_error("open database", format!("{} names no file", path.display())))?;
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    std::fs::create_dir_all(parent).map_err(|e| io_error("create_dir_all", e))?;
    let parent = parent
        .canonicalize()
        .map_err(|e| io_error("canonicalize database directory", e))?;
    Ok(parent.join(file))
}

impl DiskPrivateStateProvider {
    /// Open or create the database at `config.db_path`. Initialises
    /// the table schema on first run; idempotent on subsequent calls.
    pub fn open(config: DiskPrivateStateConfig) -> Result<Self> {
        let db = open_or_share_database(&config.db_path)?;
        // Ensure tables exist + write the format version on first
        // open. Cheap on subsequent opens (empty write tx).
        {
            let write = db
                .begin_write()
                .map_err(|e| disk_error("begin_write (init)", e))?;
            {
                let mut meta = write
                    .open_table(META_TABLE)
                    .map_err(|e| disk_error("open meta table", e))?;
                let key = meta_format_version_key();
                if meta
                    .get(key.as_slice())
                    .map_err(|e| disk_error("read meta version", e))?
                    .is_none()
                {
                    meta.insert(
                        key.as_slice(),
                        STORE_FORMAT_VERSION.to_le_bytes().as_slice(),
                    )
                    .map_err(|e| disk_error("write meta version", e))?;
                }
                let _ = write
                    .open_table(PRIVATE_STATES_TABLE)
                    .map_err(|e| disk_error("open private_states", e))?;
                let _ = write
                    .open_table(SIGNING_KEYS_TABLE)
                    .map_err(|e| disk_error("open signing_keys", e))?;
            }
            write
                .commit()
                .map_err(|e| disk_error("commit init tx", e))?;
        }
        let account_hash = hash_account_id(&config.account_id);
        Ok(Self {
            inner: Arc::new(Inner {
                db,
                account_hash,
                password: config.password,
                current_address: RwLock::new(None),
                cipher_cache: RwLock::new(None),
            }),
        })
    }

    /// Rotate the storage password. Reads + decrypts every value with
    /// the current cipher, re-encrypts each with a fresh cipher derived
    /// from `new_password` and a *new* random salt, writes everything
    /// back atomically (single redb commit) and updates the cached
    /// cipher.
    ///
    /// Holds the cipher-cache write lock for the duration of the
    /// operation, so concurrent CRUD is blocked until rotation finishes.
    pub async fn rotate_password(&self, new_password: &str) -> Result<usize> {
        let inner = self.inner.clone();
        let new_password = new_password.to_owned();
        run_blocking(move || {
            let mut cache = inner.cipher_cache.blocking_write();
            let old_cached = if let Some(c) = cache.as_ref() { c.clone() } else {
                let pw = inner.password.password()?;
                let (cipher, salt) =
                    Inner::derive_or_init(&inner.db, &inner.account_hash, &pw)?;
                CachedCipher { cipher, salt }
            };
            let new_salt = random_salt();
            let new_cipher = Cipher::derive_with_salt(
                &new_password,
                &new_salt,
                crate::providers::storage_encryption::PBKDF2_ITERATIONS_V2,
            );

            let write = inner
                .db
                .begin_write()
                .map_err(|e| disk_error("rotate begin_write", e))?;
            let mut migrated = 0usize;
            {
                // Every table keyed by the account shares its salt, so
                // all of them move to the new key in one transaction.
                let prefix = inner.account_hash.to_vec();
                for table_def in ACCOUNT_TABLES {
                    let mut table = write
                        .open_table(table_def)
                        .map_err(|e| disk_error("rotate open table", e))?;
                    for (key, envelope) in collect_envelope_rows(&table, &prefix)? {
                        let plain = decrypt_envelope_with_cipher(&inner, &old_cached, &envelope)?;
                        let new_envelope = encrypt_value(&new_cipher, &plain);
                        table
                            .insert(key.as_slice(), new_envelope.as_bytes())
                            .map_err(|e| disk_error("rotate write table", e))?;
                        migrated += 1;
                    }
                }
                let mut meta = write
                    .open_table(META_TABLE)
                    .map_err(|e| disk_error("rotate open meta", e))?;
                meta.insert(
                    meta_salt_key(&inner.account_hash).as_slice(),
                    new_salt.as_slice(),
                )
                .map_err(|e| disk_error("rotate write salt", e))?;
                let key_check = new_cipher.encrypt(&mut rand::thread_rng(), KEY_CHECK_PLAINTEXT);
                meta.insert(
                    meta_key_check_key(&inner.account_hash).as_slice(),
                    key_check.as_bytes(),
                )
                .map_err(|e| disk_error("rotate write key check", e))?;
            }
            write.commit().map_err(|e| disk_error("rotate commit", e))?;
            *cache = Some(CachedCipher {
                cipher: new_cipher,
                salt: new_salt,
            });
            Ok::<usize, ContractRuntimeError>(migrated)
        })
        .await
    }

    /// Convenience: expose the resolved 16-byte account hash so callers
    /// can correlate storage namespaces across the wallet (e.g. the
    /// snapshot store also keyed off the same `account_id`).
    #[must_use]
    pub fn account_hash(&self) -> [u8; ACCOUNT_HASH_LEN] {
        self.inner.account_hash
    }

    async fn current_address_or_error(&self) -> Result<ContractAddress> {
        self.inner
            .current_address
            .read()
            .await
            .ok_or_else(|| ContractRuntimeError::Provider {
                provider: PROVIDER_NAME,
                message: "set_contract_address must be called before any state CRUD operation"
                    .to_owned(),
            })
    }
}

/// The cipher for `account_hash` under `password`, refusing a password
/// that does not match the one the account's data was written with.
///
/// AES-GCM only notices a wrong password on the first read, so a write
/// under the wrong one used to succeed and leave records no later
/// session can open. A key check — a known plaintext encrypted under the
/// account's key, as the TS provider stores since midnight-js 5.0.1 —
/// catches it before anything is written. A store written before the
/// check existed is verified against one of its records, then gets one.
pub(crate) fn account_cipher(
    db: &Database,
    account_hash: &[u8; ACCOUNT_HASH_LEN],
    password: &str,
) -> Result<(Cipher, Salt)> {
    let salt = load_or_init_salt_for_account(db, account_hash)?;
    let cipher = Cipher::derive_with_salt(
        password,
        &salt,
        crate::providers::storage_encryption::PBKDF2_ITERATIONS_V2,
    );
    let check_key = meta_key_check_key(account_hash);
    let stored = {
        let read = db
            .begin_read()
            .map_err(|e| disk_error("begin_read key check", e))?;
        match read.open_table(META_TABLE) {
            Ok(meta) => meta
                .get(check_key.as_slice())
                .map_err(|e| disk_error("read key check", e))?
                .map(|v| String::from_utf8(v.value().to_vec()).map_err(|_| corruption_error()))
                .transpose()?,
            Err(redb::TableError::TableDoesNotExist(_)) => None,
            Err(e) => return Err(disk_error("open meta", e)),
        }
    };
    match stored {
        Some(envelope) => {
            if cipher.decrypt(&envelope).ok().as_deref() != Some(KEY_CHECK_PLAINTEXT) {
                return Err(wrong_password_error());
            }
        }
        None => {
            if let Some(envelope) = first_account_envelope(db, account_hash)? {
                if !envelope_opens(password, &envelope) {
                    return Err(wrong_password_error());
                }
            }
            let key_check = cipher.encrypt(&mut rand::thread_rng(), KEY_CHECK_PLAINTEXT);
            let write = db
                .begin_write()
                .map_err(|e| disk_error("begin_write key check", e))?;
            {
                let mut meta = write
                    .open_table(META_TABLE)
                    .map_err(|e| disk_error("open meta", e))?;
                meta.insert(check_key.as_slice(), key_check.as_bytes())
                    .map_err(|e| disk_error("write key check", e))?;
            }
            write
                .commit()
                .map_err(|e| disk_error("commit key check", e))?;
        }
    }
    Ok((cipher, salt))
}

fn wrong_password_error() -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: PROVIDER_NAME,
        message: "the password does not match this store".to_owned(),
    }
}

/// Any one encrypted record of the account, to verify a password
/// against on a store that predates the key check.
fn first_account_envelope(
    db: &Database,
    account_hash: &[u8; ACCOUNT_HASH_LEN],
) -> Result<Option<String>> {
    let read = db
        .begin_read()
        .map_err(|e| disk_error("begin_read records", e))?;
    for table_def in [PRIVATE_STATES_TABLE, SIGNING_KEYS_TABLE] {
        let table = match read.open_table(table_def) {
            Ok(t) => t,
            Err(redb::TableError::TableDoesNotExist(_)) => continue,
            Err(e) => return Err(disk_error("open records", e)),
        };
        if let Some((_, envelope)) = collect_envelope_rows(&table, account_hash)?
            .into_iter()
            .next()
        {
            return Ok(Some(envelope));
        }
    }
    Ok(None)
}

/// Whether `password` opens `envelope`, deriving the cipher from the
/// envelope's own salt and version.
fn envelope_opens(password: &str, envelope: &str) -> bool {
    parse_envelope(envelope)
        .and_then(|parts| Cipher::derive_for_version(password, &parts.salt, parts.version))
        .is_ok_and(|cipher| cipher.decrypt(envelope).is_ok())
}

/// Read the per-account salt from the `meta` table, generating + writing
/// a fresh salt on cold start. Exposed at crate scope so sibling modules
/// (e.g. [`crate::providers::disk_tx_history`]) can share the same
/// encryption salt namespace with the private-state provider — one
/// PBKDF2 derivation per account per process.
/// Whether `salt` is still the account's salt. Another provider over
/// the same database may have rotated the password since a cipher was
/// cached; writing under the stale key would leave rows no session can
/// open, so a cache is only trusted while its salt is current.
pub(crate) fn salt_is_current(
    db: &Database,
    account_hash: &[u8; ACCOUNT_HASH_LEN],
    salt: &Salt,
) -> Result<bool> {
    let read = db
        .begin_read()
        .map_err(|e| disk_error("begin_read meta", e))?;
    let meta = match read.open_table(META_TABLE) {
        Ok(meta) => meta,
        Err(redb::TableError::TableDoesNotExist(_)) => return Ok(false),
        Err(e) => return Err(disk_error("open meta", e)),
    };
    let current = meta
        .get(meta_salt_key(account_hash).as_slice())
        .map_err(|e| disk_error("read salt", e))?
        .is_some_and(|v| v.value() == salt.as_slice());
    Ok(current)
}

pub(crate) fn load_or_init_salt_for_account(
    db: &Database,
    account_hash: &[u8; ACCOUNT_HASH_LEN],
) -> Result<Salt> {
    let salt_key = meta_salt_key(account_hash);
    {
        let read = db
            .begin_read()
            .map_err(|e| disk_error("begin_read meta", e))?;
        if let Ok(meta) = read.open_table(META_TABLE) {
            if let Some(value) = meta
                .get(salt_key.as_slice())
                .map_err(|e| disk_error("read salt", e))?
            {
                let bytes = value.value();
                if bytes.len() == SALT_LENGTH {
                    let mut salt = [0u8; SALT_LENGTH];
                    salt.copy_from_slice(bytes);
                    return Ok(salt);
                }
                return Err(ContractRuntimeError::Provider {
                    provider: PROVIDER_NAME,
                    message: format!(
                        "stored salt has unexpected length {} (expected {SALT_LENGTH})",
                        bytes.len()
                    ),
                });
            }
        }
    }
    let salt = random_salt();
    let write = db
        .begin_write()
        .map_err(|e| disk_error("begin_write meta", e))?;
    let mut existing_salt: Option<Salt> = None;
    {
        let mut meta = write
            .open_table(META_TABLE)
            .map_err(|e| disk_error("open meta", e))?;
        if let Some(existing) = meta
            .get(salt_key.as_slice())
            .map_err(|e| disk_error("recheck salt", e))?
        {
            let bytes = existing.value();
            if bytes.len() == SALT_LENGTH {
                let mut found = [0u8; SALT_LENGTH];
                found.copy_from_slice(bytes);
                existing_salt = Some(found);
            }
        }
        if existing_salt.is_none() {
            meta.insert(salt_key.as_slice(), salt.as_slice())
                .map_err(|e| disk_error("write salt", e))?;
        }
    }
    write.commit().map_err(|e| disk_error("commit meta", e))?;
    Ok(existing_salt.unwrap_or(salt))
}

impl Inner {
    /// Resolve the cached cipher, deriving + persisting a fresh salt
    /// on cold start.
    fn cipher_for_read_write(&self) -> Result<CachedCipher> {
        if let Some(c) = self.cipher_cache.blocking_read().as_ref() {
            if salt_is_current(&self.db, &self.account_hash, &c.salt)? {
                return Ok(CachedCipher {
                    cipher: c.cipher.clone(),
                    salt: c.salt,
                });
            }
        }
        let mut cache = self.cipher_cache.blocking_write();
        if let Some(c) = cache.as_ref() {
            if salt_is_current(&self.db, &self.account_hash, &c.salt)? {
                return Ok(CachedCipher {
                    cipher: c.cipher.clone(),
                    salt: c.salt,
                });
            }
        }
        let pw = self.password.password()?;
        let (cipher, salt) = Self::derive_or_init(&self.db, &self.account_hash, &pw)?;
        let copy = CachedCipher {
            cipher: cipher.clone(),
            salt,
        };
        *cache = Some(CachedCipher { cipher, salt });
        Ok(copy)
    }

    /// Read-or-write the per-account salt from the `meta` table and
    /// derive the AES key from the password. Delegates the salt
    /// management to [`load_or_init_salt_for_account`] so sibling
    /// stores in the same DB file share one salt per account.
    fn derive_or_init(
        db: &Database,
        account_hash: &[u8; ACCOUNT_HASH_LEN],
        password: &str,
    ) -> Result<(Cipher, Salt)> {
        account_cipher(db, account_hash, password)
    }
}

#[async_trait]
impl PrivateStateProvider for DiskPrivateStateProvider {
    async fn set_contract_address(&self, address: &ContractAddress) -> Result<()> {
        *self.inner.current_address.write().await = Some(*address);
        Ok(())
    }

    async fn set(&self, private_state_id: &PrivateStateId, state: Vec<u8>) -> Result<()> {
        let address = self.current_address_or_error().await?;
        let inner = self.inner.clone();
        let id = private_state_id.clone();
        run_blocking(move || {
            let cached = inner.cipher_for_read_write()?;
            let envelope = encrypt_value(&cached.cipher, &state);
            let key = ps_key(&inner.account_hash, &address, &id);
            let write = inner
                .db
                .begin_write()
                .map_err(|e| disk_error("set begin_write", e))?;
            {
                let mut table = write
                    .open_table(PRIVATE_STATES_TABLE)
                    .map_err(|e| disk_error("set open_table", e))?;
                table
                    .insert(key.as_slice(), envelope.as_bytes())
                    .map_err(|e| disk_error("set insert", e))?;
            }
            write.commit().map_err(|e| disk_error("set commit", e))?;
            Ok(())
        })
        .await
    }

    async fn get(&self, private_state_id: &PrivateStateId) -> Result<Option<Vec<u8>>> {
        let address = self.current_address_or_error().await?;
        let inner = self.inner.clone();
        let id = private_state_id.clone();
        run_blocking(move || {
            let cached = inner.cipher_for_read_write()?;
            let key = ps_key(&inner.account_hash, &address, &id);
            let read = inner
                .db
                .begin_read()
                .map_err(|e| disk_error("get begin_read", e))?;
            let table = read
                .open_table(PRIVATE_STATES_TABLE)
                .map_err(|e| disk_error("get open_table", e))?;
            let Some(value) = table
                .get(key.as_slice())
                .map_err(|e| disk_error("get lookup", e))?
            else {
                return Ok(None);
            };
            let envelope = std::str::from_utf8(value.value()).map_err(|_| corruption_error())?;
            let plain = decrypt_envelope_with_cipher(&inner, &cached, envelope)?;
            // V1 envelopes stay readable forever via the password
            // fallback in decrypt_envelope_with_cipher; we don't rewrite
            // on read because that would force a write lock for every
            // get(). rotate_password() handles batch upgrades.
            Ok(Some(plain))
        })
        .await
    }

    async fn remove(&self, private_state_id: &PrivateStateId) -> Result<()> {
        let address = self.current_address_or_error().await?;
        let inner = self.inner.clone();
        let id = private_state_id.clone();
        run_blocking(move || {
            let key = ps_key(&inner.account_hash, &address, &id);
            let write = inner
                .db
                .begin_write()
                .map_err(|e| disk_error("remove begin_write", e))?;
            {
                let mut table = write
                    .open_table(PRIVATE_STATES_TABLE)
                    .map_err(|e| disk_error("remove open_table", e))?;
                table
                    .remove(key.as_slice())
                    .map_err(|e| disk_error("remove delete", e))?;
            }
            write.commit().map_err(|e| disk_error("remove commit", e))?;
            Ok(())
        })
        .await
    }

    async fn clear(&self) -> Result<()> {
        let inner = self.inner.clone();
        run_blocking(move || {
            let write = inner
                .db
                .begin_write()
                .map_err(|e| disk_error("clear begin_write", e))?;
            {
                let mut table = write
                    .open_table(PRIVATE_STATES_TABLE)
                    .map_err(|e| disk_error("clear open_table", e))?;
                let prefix = inner.account_hash.to_vec();
                let keys = collect_keys_with_prefix(&table, &prefix)?;
                for k in keys {
                    table
                        .remove(k.as_slice())
                        .map_err(|e| disk_error("clear delete", e))?;
                }
            }
            write.commit().map_err(|e| disk_error("clear commit", e))?;
            Ok(())
        })
        .await
    }

    async fn set_signing_key(
        &self,
        address: &ContractAddress,
        signing_key: SigningKey,
    ) -> Result<()> {
        let inner = self.inner.clone();
        let address = *address;
        run_blocking(move || {
            let cached = inner.cipher_for_read_write()?;
            let mut sk_bytes = Vec::new();
            Serializable::serialize(&signing_key, &mut sk_bytes).map_err(|e| {
                ContractRuntimeError::Provider {
                    provider: PROVIDER_NAME,
                    message: format!("serialize signing key: {e}"),
                }
            })?;
            let envelope = encrypt_value(&cached.cipher, &sk_bytes);
            let key = sk_key(&inner.account_hash, &address);
            let write = inner
                .db
                .begin_write()
                .map_err(|e| disk_error("set_signing_key begin_write", e))?;
            {
                let mut table = write
                    .open_table(SIGNING_KEYS_TABLE)
                    .map_err(|e| disk_error("set_signing_key open_table", e))?;
                table
                    .insert(key.as_slice(), envelope.as_bytes())
                    .map_err(|e| disk_error("set_signing_key insert", e))?;
            }
            write
                .commit()
                .map_err(|e| disk_error("set_signing_key commit", e))?;
            Ok(())
        })
        .await
    }

    async fn get_signing_key(&self, address: &ContractAddress) -> Result<Option<SigningKey>> {
        let inner = self.inner.clone();
        let address = *address;
        run_blocking(move || {
            let cached = inner.cipher_for_read_write()?;
            let key = sk_key(&inner.account_hash, &address);
            let read = inner
                .db
                .begin_read()
                .map_err(|e| disk_error("get_signing_key begin_read", e))?;
            let table = read
                .open_table(SIGNING_KEYS_TABLE)
                .map_err(|e| disk_error("get_signing_key open_table", e))?;
            let Some(value) = table
                .get(key.as_slice())
                .map_err(|e| disk_error("get_signing_key lookup", e))?
            else {
                return Ok(None);
            };
            let envelope = std::str::from_utf8(value.value()).map_err(|_| corruption_error())?;
            let plain = decrypt_envelope_with_cipher(&inner, &cached, envelope)?;
            let mut cursor = plain.as_slice();
            let sk: SigningKey = Deserializable::deserialize(&mut cursor, 0).map_err(|_| {
                ContractRuntimeError::Provider {
                    provider: PROVIDER_NAME,
                    message: "stored signing key failed to deserialise".to_owned(),
                }
            })?;
            Ok(Some(sk))
        })
        .await
    }

    async fn remove_signing_key(&self, address: &ContractAddress) -> Result<()> {
        let inner = self.inner.clone();
        let address = *address;
        run_blocking(move || {
            let key = sk_key(&inner.account_hash, &address);
            let write = inner
                .db
                .begin_write()
                .map_err(|e| disk_error("remove_signing_key begin_write", e))?;
            {
                let mut table = write
                    .open_table(SIGNING_KEYS_TABLE)
                    .map_err(|e| disk_error("remove_signing_key open_table", e))?;
                table
                    .remove(key.as_slice())
                    .map_err(|e| disk_error("remove_signing_key delete", e))?;
            }
            write
                .commit()
                .map_err(|e| disk_error("remove_signing_key commit", e))?;
            Ok(())
        })
        .await
    }

    async fn clear_signing_keys(&self) -> Result<()> {
        let inner = self.inner.clone();
        run_blocking(move || {
            let write = inner
                .db
                .begin_write()
                .map_err(|e| disk_error("clear_signing_keys begin_write", e))?;
            {
                let mut table = write
                    .open_table(SIGNING_KEYS_TABLE)
                    .map_err(|e| disk_error("clear_signing_keys open_table", e))?;
                let prefix = inner.account_hash.to_vec();
                let keys = collect_keys_with_prefix(&table, &prefix)?;
                for k in keys {
                    table
                        .remove(k.as_slice())
                        .map_err(|e| disk_error("clear_signing_keys delete", e))?;
                }
            }
            write
                .commit()
                .map_err(|e| disk_error("clear_signing_keys commit", e))?;
            Ok(())
        })
        .await
    }

    async fn export_private_states(
        &self,
        options: &ExportPrivateStatesOptions,
    ) -> Result<PrivateStateExport> {
        let password = options
            .password
            .as_deref()
            .ok_or_else(|| missing_password_error("export_private_states"))?
            .to_owned();
        let max_states = options.max_states.unwrap_or(MAX_EXPORT_STATES);
        let address = self.current_address_or_error().await?;
        let inner = self.inner.clone();
        run_blocking(move || {
            let cached = inner.cipher_for_read_write()?;
            let read = inner
                .db
                .begin_read()
                .map_err(|e| disk_error("export begin_read", e))?;
            let table = read
                .open_table(PRIVATE_STATES_TABLE)
                .map_err(|e| disk_error("export open_table", e))?;
            let prefix = ps_scope_prefix(&inner.account_hash, &address);
            let mut states: HashMap<String, String> = HashMap::new();
            for entry in table.iter().map_err(|e| disk_error("export iter", e))? {
                let (k, v) = entry.map_err(|e| disk_error("export entry", e))?;
                let key_bytes = k.value();
                if !key_bytes.starts_with(&prefix) {
                    continue;
                }
                let id_bytes = &key_bytes[prefix.len()..];
                let id_str = std::str::from_utf8(id_bytes)
                    .map_err(|_| corruption_error())?
                    .to_owned();
                let envelope = std::str::from_utf8(v.value()).map_err(|_| corruption_error())?;
                let plain = decrypt_envelope_with_cipher(&inner, &cached, envelope)?;
                states.insert(id_str, hex::encode(&plain));
            }
            if states.is_empty() {
                return Err(ContractRuntimeError::Provider {
                    provider: PROVIDER_NAME,
                    message: "no private states to export for the current scope".to_owned(),
                });
            }
            if states.len() > max_states {
                return Err(ContractRuntimeError::Provider {
                    provider: PROVIDER_NAME,
                    message: format!(
                        "too many states to export ({}); max_states = {max_states}",
                        states.len()
                    ),
                });
            }
            let payload = PrivateStatePayload {
                version: PAYLOAD_FORMAT_VERSION,
                exported_at_unix_secs: now_unix_secs(),
                state_count: states.len(),
                states,
            };
            let payload_json =
                serde_json::to_string(&payload).map_err(|e| ContractRuntimeError::Provider {
                    provider: PROVIDER_NAME,
                    message: format!("serialize export payload: {e}"),
                })?;
            let mut rng = rand::thread_rng();
            let cipher = Cipher::derive(&mut rng, &password);
            let envelope = cipher.encrypt(&mut rng, &payload_json);
            Ok(PrivateStateExport {
                format: PRIVATE_STATE_EXPORT_FORMAT.to_owned(),
                encrypted_payload: envelope,
                salt: hex::encode(cipher.salt()),
            })
        })
        .await
    }

    async fn import_private_states(
        &self,
        export: &PrivateStateExport,
        options: &ImportPrivateStatesOptions,
    ) -> Result<ImportPrivateStatesResult> {
        if export.format != PRIVATE_STATE_EXPORT_FORMAT {
            return Err(invalid_export_format(&export.format));
        }
        let password = options
            .password
            .as_deref()
            .ok_or_else(|| missing_password_error("import_private_states"))?
            .to_owned();
        let max_states = options.max_states.unwrap_or(MAX_EXPORT_STATES);
        let conflict_strategy = options.conflict_strategy;
        let address = self.current_address_or_error().await?;
        let envelope = export.encrypted_payload.clone();
        let salt_hex = export.salt.clone();
        let inner = self.inner.clone();
        run_blocking(move || {
            let payload_json = decrypt_export_envelope(&envelope, &salt_hex, &password)?;
            let payload: PrivateStatePayload =
                serde_json::from_str(&payload_json).map_err(|_| decrypt_failed_error())?;
            if payload.version != PAYLOAD_FORMAT_VERSION
                || payload.states.len() != payload.state_count
            {
                return Err(decrypt_failed_error());
            }
            if payload.states.len() > max_states {
                return Err(invalid_export_format(&format!(
                    "too many states ({}); max_states = {max_states}",
                    payload.states.len()
                )));
            }
            let cached = inner.cipher_for_read_write()?;
            let read = inner
                .db
                .begin_read()
                .map_err(|e| disk_error("import begin_read", e))?;
            let read_table = read
                .open_table(PRIVATE_STATES_TABLE)
                .map_err(|e| disk_error("import open_table", e))?;
            let prefix = ps_scope_prefix(&inner.account_hash, &address);
            let mut existing_ids: std::collections::HashSet<String> =
                std::collections::HashSet::new();
            for entry in read_table
                .iter()
                .map_err(|e| disk_error("import iter", e))?
            {
                let (k, _) = entry.map_err(|e| disk_error("import entry", e))?;
                let key_bytes = k.value();
                if !key_bytes.starts_with(&prefix) {
                    continue;
                }
                let id = std::str::from_utf8(&key_bytes[prefix.len()..])
                    .map_err(|_| corruption_error())?
                    .to_owned();
                existing_ids.insert(id);
            }
            drop(read_table);
            drop(read);
            if conflict_strategy == ImportConflictStrategy::Error {
                let conflicts = payload
                    .states
                    .keys()
                    .filter(|k| existing_ids.contains(k.as_str()))
                    .count();
                if conflicts > 0 {
                    return Err(ContractRuntimeError::Provider {
                        provider: PROVIDER_NAME,
                        message: format!(
                            "import would conflict with {conflicts} existing private state(s); \
                             use Skip or Overwrite to proceed"
                        ),
                    });
                }
            }
            let mut imported = 0usize;
            let mut skipped = 0usize;
            let mut overwritten = 0usize;
            let write = inner
                .db
                .begin_write()
                .map_err(|e| disk_error("import begin_write", e))?;
            {
                let mut table = write
                    .open_table(PRIVATE_STATES_TABLE)
                    .map_err(|e| disk_error("import open_table_w", e))?;
                for (id_str, hex_bytes) in &payload.states {
                    let bytes = hex::decode(hex_bytes).map_err(|_| decrypt_failed_error())?;
                    let key = ps_key(
                        &inner.account_hash,
                        &address,
                        &PrivateStateId::new(id_str.as_str()),
                    );
                    let exists = existing_ids.contains(id_str.as_str());
                    match (exists, conflict_strategy) {
                        (true, ImportConflictStrategy::Skip) => {
                            skipped += 1;
                            continue;
                        }
                        (true, ImportConflictStrategy::Overwrite) => {
                            overwritten += 1;
                        }
                        (true, ImportConflictStrategy::Error) => {
                            return Err(ContractRuntimeError::Provider {
                                provider: PROVIDER_NAME,
                                message: format!("conflict on private state id '{id_str}'"),
                            });
                        }
                        (false, _) => {
                            imported += 1;
                        }
                    }
                    let env = encrypt_value(&cached.cipher, &bytes);
                    table
                        .insert(key.as_slice(), env.as_bytes())
                        .map_err(|e| disk_error("import insert", e))?;
                }
            }
            write.commit().map_err(|e| disk_error("import commit", e))?;
            Ok(ImportPrivateStatesResult {
                imported,
                skipped,
                overwritten,
            })
        })
        .await
    }

    async fn export_signing_keys(
        &self,
        options: &ExportSigningKeysOptions,
    ) -> Result<SigningKeyExport> {
        let password = options
            .password
            .as_deref()
            .ok_or_else(|| missing_password_error("export_signing_keys"))?
            .to_owned();
        let max_keys = options.max_keys.unwrap_or(MAX_EXPORT_SIGNING_KEYS);
        let inner = self.inner.clone();
        run_blocking(move || {
            let cached = inner.cipher_for_read_write()?;
            let read = inner
                .db
                .begin_read()
                .map_err(|e| disk_error("export_signing_keys begin_read", e))?;
            let table = read
                .open_table(SIGNING_KEYS_TABLE)
                .map_err(|e| disk_error("export_signing_keys open_table", e))?;
            let prefix = inner.account_hash.to_vec();
            let mut keys: HashMap<String, String> = HashMap::new();
            for entry in table
                .iter()
                .map_err(|e| disk_error("export_signing_keys iter", e))?
            {
                let (k, v) = entry.map_err(|e| disk_error("export_signing_keys entry", e))?;
                let key_bytes = k.value();
                if !key_bytes.starts_with(&prefix) {
                    continue;
                }
                let addr_bytes = &key_bytes[prefix.len()..];
                if addr_bytes.len() != 32 {
                    continue;
                }
                let envelope = std::str::from_utf8(v.value()).map_err(|_| corruption_error())?;
                let plain = decrypt_envelope_with_cipher(&inner, &cached, envelope)?;
                keys.insert(hex::encode(addr_bytes), hex::encode(&plain));
            }
            if keys.is_empty() {
                return Err(ContractRuntimeError::Provider {
                    provider: PROVIDER_NAME,
                    message: "no signing keys to export".to_owned(),
                });
            }
            if keys.len() > max_keys {
                return Err(ContractRuntimeError::Provider {
                    provider: PROVIDER_NAME,
                    message: format!(
                        "too many keys to export ({}); max_keys = {max_keys}",
                        keys.len()
                    ),
                });
            }
            let payload = SigningKeyPayload {
                version: PAYLOAD_FORMAT_VERSION,
                exported_at_unix_secs: now_unix_secs(),
                key_count: keys.len(),
                keys,
            };
            let payload_json =
                serde_json::to_string(&payload).map_err(|e| ContractRuntimeError::Provider {
                    provider: PROVIDER_NAME,
                    message: format!("serialize signing-key export payload: {e}"),
                })?;
            let mut rng = rand::thread_rng();
            let cipher = Cipher::derive(&mut rng, &password);
            let envelope = cipher.encrypt(&mut rng, &payload_json);
            Ok(SigningKeyExport {
                format: SIGNING_KEY_EXPORT_FORMAT.to_owned(),
                encrypted_payload: envelope,
                salt: hex::encode(cipher.salt()),
            })
        })
        .await
    }

    async fn import_signing_keys(
        &self,
        export: &SigningKeyExport,
        options: &ImportSigningKeysOptions,
    ) -> Result<ImportSigningKeysResult> {
        if export.format != SIGNING_KEY_EXPORT_FORMAT {
            return Err(invalid_export_format(&export.format));
        }
        let password = options
            .password
            .as_deref()
            .ok_or_else(|| missing_password_error("import_signing_keys"))?
            .to_owned();
        let max_keys = options.max_keys.unwrap_or(MAX_EXPORT_SIGNING_KEYS);
        let conflict_strategy = options.conflict_strategy;
        let envelope = export.encrypted_payload.clone();
        let salt_hex = export.salt.clone();
        let inner = self.inner.clone();
        run_blocking(move || {
            let payload_json = decrypt_export_envelope(&envelope, &salt_hex, &password)?;
            let payload: SigningKeyPayload =
                serde_json::from_str(&payload_json).map_err(|_| decrypt_failed_error())?;
            if payload.version != PAYLOAD_FORMAT_VERSION || payload.keys.len() != payload.key_count
            {
                return Err(decrypt_failed_error());
            }
            if payload.keys.len() > max_keys {
                return Err(invalid_export_format(&format!(
                    "too many keys ({}); max_keys = {max_keys}",
                    payload.keys.len()
                )));
            }
            let cached = inner.cipher_for_read_write()?;
            let read = inner
                .db
                .begin_read()
                .map_err(|e| disk_error("import_signing_keys begin_read", e))?;
            let read_table = read
                .open_table(SIGNING_KEYS_TABLE)
                .map_err(|e| disk_error("import_signing_keys open_table", e))?;
            let prefix = inner.account_hash.to_vec();
            let mut existing_addrs: std::collections::HashSet<[u8; 32]> =
                std::collections::HashSet::new();
            for entry in read_table
                .iter()
                .map_err(|e| disk_error("import_signing_keys iter", e))?
            {
                let (k, _) = entry.map_err(|e| disk_error("import_signing_keys entry", e))?;
                let key_bytes = k.value();
                if !key_bytes.starts_with(&prefix) {
                    continue;
                }
                let addr_bytes = &key_bytes[prefix.len()..];
                if addr_bytes.len() != 32 {
                    continue;
                }
                let mut buf = [0u8; 32];
                buf.copy_from_slice(addr_bytes);
                existing_addrs.insert(buf);
            }
            drop(read_table);
            drop(read);
            if conflict_strategy == ImportConflictStrategy::Error {
                let mut conflicts = 0usize;
                for addr_hex in payload.keys.keys() {
                    if let Some(addr_bytes) = parse_addr_hex(addr_hex) {
                        if existing_addrs.contains(&addr_bytes) {
                            conflicts += 1;
                        }
                    }
                }
                if conflicts > 0 {
                    return Err(ContractRuntimeError::Provider {
                        provider: PROVIDER_NAME,
                        message: format!(
                            "import would conflict with {conflicts} existing signing key(s); \
                             use Skip or Overwrite to proceed"
                        ),
                    });
                }
            }
            let mut imported = 0usize;
            let mut skipped = 0usize;
            let mut overwritten = 0usize;
            let write = inner
                .db
                .begin_write()
                .map_err(|e| disk_error("import_signing_keys begin_write", e))?;
            {
                let mut table = write
                    .open_table(SIGNING_KEYS_TABLE)
                    .map_err(|e| disk_error("import_signing_keys open_table_w", e))?;
                for (addr_hex, sk_hex) in &payload.keys {
                    let addr_bytes = parse_addr_hex(addr_hex).ok_or_else(decrypt_failed_error)?;
                    let sk_bytes = hex::decode(sk_hex).map_err(|_| decrypt_failed_error())?;
                    // Round-trip through Deserializable to validate
                    // the bytes parse as a SigningKey before writing
                    // them under the wallet's encryption.
                    let mut cursor = sk_bytes.as_slice();
                    let _: SigningKey = Deserializable::deserialize(&mut cursor, 0)
                        .map_err(|_| decrypt_failed_error())?;
                    let exists = existing_addrs.contains(&addr_bytes);
                    match (exists, conflict_strategy) {
                        (true, ImportConflictStrategy::Skip) => {
                            skipped += 1;
                            continue;
                        }
                        (true, ImportConflictStrategy::Overwrite) => {
                            overwritten += 1;
                        }
                        (true, ImportConflictStrategy::Error) => {
                            return Err(ContractRuntimeError::Provider {
                                provider: PROVIDER_NAME,
                                message: format!("conflict on signing key for address {addr_hex}"),
                            });
                        }
                        (false, _) => {
                            imported += 1;
                        }
                    }
                    let env = encrypt_value(&cached.cipher, &sk_bytes);
                    let mut key_bytes = inner.account_hash.to_vec();
                    key_bytes.extend_from_slice(&addr_bytes);
                    table
                        .insert(key_bytes.as_slice(), env.as_bytes())
                        .map_err(|e| disk_error("import_signing_keys insert", e))?;
                }
            }
            write
                .commit()
                .map_err(|e| disk_error("import_signing_keys commit", e))?;
            Ok(ImportSigningKeysResult {
                imported,
                skipped,
                overwritten,
            })
        })
        .await
    }
}

// =====================================================================
// Internal helpers
// =====================================================================

/// Run a blocking body on tokio's blocking pool. Wraps the `JoinError` +
/// inner result into a single `Result<T>` so call sites stay flat.
async fn run_blocking<T, F>(f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ContractRuntimeError::Provider {
            provider: PROVIDER_NAME,
            message: format!("blocking task panicked: {e}"),
        })?
}

fn random_salt() -> Salt {
    use rand::RngCore;
    let mut salt = [0u8; SALT_LENGTH];
    rand::thread_rng().fill_bytes(&mut salt);
    salt
}

fn hash_account_id(account_id: &str) -> [u8; ACCOUNT_HASH_LEN] {
    let mut h = Sha256::new();
    h.update(account_id.as_bytes());
    let digest = h.finalize();
    let mut out = [0u8; ACCOUNT_HASH_LEN];
    out.copy_from_slice(&digest[..ACCOUNT_HASH_LEN]);
    out
}

fn meta_salt_key(account_hash: &[u8; ACCOUNT_HASH_LEN]) -> Vec<u8> {
    let mut k = Vec::with_capacity(1 + ACCOUNT_HASH_LEN);
    k.push(META_TAG_SALT);
    k.extend_from_slice(account_hash);
    k
}

fn meta_key_check_key(account_hash: &[u8; ACCOUNT_HASH_LEN]) -> Vec<u8> {
    let mut k = Vec::with_capacity(1 + ACCOUNT_HASH_LEN);
    k.push(META_TAG_KEY_CHECK);
    k.extend_from_slice(account_hash);
    k
}

fn meta_format_version_key() -> Vec<u8> {
    vec![META_TAG_FORMAT_VERSION]
}

fn ps_scope_prefix(account_hash: &[u8; ACCOUNT_HASH_LEN], address: &ContractAddress) -> Vec<u8> {
    let mut k = Vec::with_capacity(ACCOUNT_HASH_LEN + 32);
    k.extend_from_slice(account_hash);
    k.extend_from_slice(&address.0 .0);
    k
}

fn ps_key(
    account_hash: &[u8; ACCOUNT_HASH_LEN],
    address: &ContractAddress,
    id: &PrivateStateId,
) -> Vec<u8> {
    let mut k = ps_scope_prefix(account_hash, address);
    k.extend_from_slice(id.as_str().as_bytes());
    k
}

fn sk_key(account_hash: &[u8; ACCOUNT_HASH_LEN], address: &ContractAddress) -> Vec<u8> {
    let mut k = Vec::with_capacity(ACCOUNT_HASH_LEN + 32);
    k.extend_from_slice(account_hash);
    k.extend_from_slice(&address.0 .0);
    k
}

fn parse_addr_hex(h: &str) -> Option<[u8; 32]> {
    let bytes = hex::decode(h).ok()?;
    if bytes.len() != 32 {
        return None;
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes);
    Some(out)
}

fn collect_keys_with_prefix<T>(table: &T, prefix: &[u8]) -> Result<Vec<Vec<u8>>>
where
    T: ReadableTable<&'static [u8], &'static [u8]>,
{
    let mut out = Vec::new();
    for entry in table.iter().map_err(|e| disk_error("iter prefix", e))? {
        let (k, _) = entry.map_err(|e| disk_error("entry prefix", e))?;
        let kb = k.value();
        if kb.starts_with(prefix) {
            out.push(kb.to_vec());
        }
    }
    Ok(out)
}

fn collect_envelope_rows<T>(table: &T, prefix: &[u8]) -> Result<Vec<(Vec<u8>, String)>>
where
    T: ReadableTable<&'static [u8], &'static [u8]>,
{
    let mut out = Vec::new();
    for entry in table.iter().map_err(|e| disk_error("iter envelopes", e))? {
        let (k, v) = entry.map_err(|e| disk_error("entry envelopes", e))?;
        let kb = k.value();
        if !kb.starts_with(prefix) {
            continue;
        }
        let env = std::str::from_utf8(v.value())
            .map_err(|_| corruption_error())?
            .to_owned();
        out.push((kb.to_vec(), env));
    }
    Ok(out)
}

fn encrypt_value(cipher: &Cipher, plain_bytes: &[u8]) -> String {
    let mut rng = rand::thread_rng();
    // The Cipher API takes UTF-8 — values aren't UTF-8 in general, so
    // hex-encode them. The TS LevelDB provider takes the same approach
    // (`superjson` over a hex-encoded `Buffer`); the round trip is
    // value bytes ↔ hex string ↔ encrypted envelope.
    let hex_payload = hex::encode(plain_bytes);
    cipher.encrypt(&mut rng, &hex_payload)
}

/// Decrypt a value envelope written by [`encrypt_value`] back into the
/// raw byte payload. Returns the post-hex-decode bytes — values are
/// arbitrary binary, so callers MUST treat the output as `Vec<u8>` and
/// never as a UTF-8 string.
fn decrypt_envelope_with_cipher(
    inner: &Inner,
    cached: &CachedCipher,
    envelope: &str,
) -> Result<Vec<u8>> {
    let parts = parse_envelope(envelope).map_err(map_storage_err)?;
    let cipher = if parts.salt == cached.salt && parts.version == ENCRYPTION_VERSION_V2 {
        cached.cipher.clone()
    } else if parts.version == ENCRYPTION_VERSION_V1 || parts.version == ENCRYPTION_VERSION_V2 {
        // Salt mismatch or V1 envelope — re-derive the cipher from the
        // configured password and the envelope's own salt + version.
        // PBKDF2 hits here, but only for legacy / mid-rotation rows;
        // V2 rows under the cached salt skip this branch entirely.
        let pw = inner.password.password()?;
        Cipher::derive_for_version(&pw, &parts.salt, parts.version).map_err(map_storage_err)?
    } else {
        return Err(map_storage_err(StorageEncryptionError::UnsupportedVersion(
            parts.version,
        )));
    };
    let plain_hex = cipher.decrypt(envelope).map_err(map_storage_err)?;
    hex::decode(&plain_hex).map_err(|_| corruption_error())
}

/// Decrypt one of the wrapped exports (`PrivateStateExport` /
/// `SigningKeyExport`). These envelopes carry their own salt in the
/// wrapper field (parsed with `salt_hex`).
fn decrypt_export_envelope(envelope: &str, salt_hex: &str, password: &str) -> Result<String> {
    let parts = parse_envelope(envelope).map_err(map_storage_err)?;
    let wrapper_salt = parse_salt_hex(salt_hex)?;
    if parts.salt != wrapper_salt {
        return Err(decrypt_failed_error());
    }
    let cipher = Cipher::derive_for_version(password, &parts.salt, parts.version)
        .map_err(map_storage_err)?;
    cipher.decrypt(envelope).map_err(map_storage_err)
}

fn parse_salt_hex(salt_hex: &str) -> Result<Salt> {
    let bytes = hex::decode(salt_hex).map_err(|_| invalid_export_format("salt is not hex"))?;
    if bytes.len() != SALT_LENGTH {
        return Err(invalid_export_format(&format!(
            "salt length is {} bytes, expected {SALT_LENGTH}",
            bytes.len()
        )));
    }
    let mut out = [0u8; SALT_LENGTH];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn map_storage_err(err: StorageEncryptionError) -> ContractRuntimeError {
    match err {
        StorageEncryptionError::TooShort(_)
        | StorageEncryptionError::UnsupportedVersion(_)
        | StorageEncryptionError::InvalidBase64(_) => invalid_export_format(&err.to_string()),
        StorageEncryptionError::Decrypt => decrypt_failed_error(),
    }
}

fn invalid_export_format(detail: &str) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: PROVIDER_NAME,
        message: format!("invalid export format: {detail}"),
    }
}

fn decrypt_failed_error() -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: PROVIDER_NAME,
        message: "decryption failed (wrong password or corrupted export)".to_owned(),
    }
}

fn corruption_error() -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: PROVIDER_NAME,
        message: "stored value is corrupted (non-UTF-8 envelope or non-hex plaintext)".to_owned(),
    }
}

fn missing_password_error(method: &'static str) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: PROVIDER_NAME,
        message: format!("{method} requires a password (set options.password)"),
    }
}

fn disk_error(context: &'static str, err: impl std::fmt::Display) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: PROVIDER_NAME,
        message: format!("{context}: {err}"),
    }
}

fn io_error(context: &'static str, err: impl std::fmt::Display) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: PROVIDER_NAME,
        message: format!("{context}: {err}"),
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct PrivateStatePayload {
    version: u32,
    exported_at_unix_secs: u64,
    state_count: usize,
    states: HashMap<String, String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SigningKeyPayload {
    version: u32,
    exported_at_unix_secs: u64,
    key_count: usize,
    keys: HashMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_ledger::base_crypto::hash::HashOutput;
    use tempfile::TempDir;

    fn addr(byte: u8) -> ContractAddress {
        ContractAddress(HashOutput([byte; 32]))
    }

    #[cfg(unix)]
    #[test]
    fn one_database_through_a_symlinked_directory() {
        let dir = TempDir::new().unwrap();
        let real = dir.path().join("real");
        let link = dir.path().join("link");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let first = open_or_share_database(&link.join("db.redb")).expect("first open");
        let second = open_or_share_database(&real.join("db.redb")).expect("second open");
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn opening_creates_the_missing_directory() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("a").join("b").join("db.redb");
        open_or_share_database(&path).expect("open under a missing directory");
        assert!(path.exists());
    }

    fn signing_key_bytes(byte: u8) -> SigningKey {
        moonproof_ledger::signatures::schnorr_signing_key(&[byte; 32]).expect("32 bytes parse into SigningKey")
    }

    fn make_provider(dir: &TempDir, account: &str, password: &str) -> DiskPrivateStateProvider {
        let cfg = DiskPrivateStateConfig {
            db_path: dir.path().join("disk-private-state.redb"),
            account_id: account.to_owned(),
            password: Arc::new(StaticPassword::new(password)),
        };
        DiskPrivateStateProvider::open(cfg).expect("open redb")
    }

    #[tokio::test]
    async fn set_then_get_round_trips_under_same_scope() {
        let dir = TempDir::new().unwrap();
        let p = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        p.set_contract_address(&addr(0xAA)).await.unwrap();
        let id = PrivateStateId::new("ps");
        p.set(&id, vec![1, 2, 3, 4, 5]).await.unwrap();
        assert_eq!(p.get(&id).await.unwrap(), Some(vec![1, 2, 3, 4, 5]));
    }

    #[tokio::test]
    async fn a_write_under_the_wrong_password_is_refused() {
        let dir = TempDir::new().unwrap();
        let right = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        right.set_contract_address(&addr(0xAA)).await.unwrap();
        right
            .set(&PrivateStateId::new("ps"), vec![1, 2, 3])
            .await
            .unwrap();

        let wrong = make_provider(&dir, "alice", "NotTheSamePassword-999!");
        wrong.set_contract_address(&addr(0xAA)).await.unwrap();
        assert!(wrong
            .set(&PrivateStateId::new("other"), vec![9])
            .await
            .is_err());
        assert_eq!(
            right.get(&PrivateStateId::new("other")).await.unwrap(),
            None,
            "nothing was written under the wrong password"
        );
    }

    /// A store written before the key check existed has no check to
    /// compare against, so the password is verified against one of its
    /// records before a check is written.
    #[tokio::test]
    async fn a_store_without_a_key_check_is_verified_against_its_records() {
        let dir = TempDir::new().unwrap();
        let right = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        right.set_contract_address(&addr(0xAA)).await.unwrap();
        right
            .set(&PrivateStateId::new("ps"), vec![1, 2, 3])
            .await
            .unwrap();
        {
            let db = open_or_share_database(&dir.path().join("disk-private-state.redb")).unwrap();
            let write = db.begin_write().unwrap();
            {
                let mut meta = write.open_table(META_TABLE).unwrap();
                let hash = hash_account_id("alice");
                meta.remove(meta_key_check_key(&hash).as_slice()).unwrap();
            }
            write.commit().unwrap();
        }

        let wrong = make_provider(&dir, "alice", "NotTheSamePassword-999!");
        wrong.set_contract_address(&addr(0xAA)).await.unwrap();
        assert!(wrong.get(&PrivateStateId::new("ps")).await.is_err());

        let again = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        again.set_contract_address(&addr(0xAA)).await.unwrap();
        assert_eq!(
            again.get(&PrivateStateId::new("ps")).await.unwrap(),
            Some(vec![1, 2, 3])
        );
    }

    #[tokio::test]
    async fn set_without_contract_address_errors() {
        let dir = TempDir::new().unwrap();
        let p = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        let err = p
            .set(&PrivateStateId::new("ps"), vec![1])
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("set_contract_address must be called"));
    }

    #[tokio::test]
    async fn private_state_is_scoped_by_contract_address() {
        let dir = TempDir::new().unwrap();
        let p = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        let id = PrivateStateId::new("shared");
        p.set_contract_address(&addr(0x01)).await.unwrap();
        p.set(&id, b"for-01".to_vec()).await.unwrap();
        p.set_contract_address(&addr(0x02)).await.unwrap();
        p.set(&id, b"for-02".to_vec()).await.unwrap();
        assert_eq!(p.get(&id).await.unwrap(), Some(b"for-02".to_vec()));
        p.set_contract_address(&addr(0x01)).await.unwrap();
        assert_eq!(p.get(&id).await.unwrap(), Some(b"for-01".to_vec()));
    }

    #[tokio::test]
    async fn account_namespace_is_isolated_in_one_db_file() {
        let dir = TempDir::new().unwrap();
        let alice = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        let bob = make_provider(&dir, "bob", "TheQuickBrownFox-12345!");
        alice.set_contract_address(&addr(0x01)).await.unwrap();
        bob.set_contract_address(&addr(0x01)).await.unwrap();
        alice
            .set(&PrivateStateId::new("ps"), b"alice".to_vec())
            .await
            .unwrap();
        bob.set(&PrivateStateId::new("ps"), b"bob".to_vec())
            .await
            .unwrap();
        assert_eq!(
            alice.get(&PrivateStateId::new("ps")).await.unwrap(),
            Some(b"alice".to_vec())
        );
        assert_eq!(
            bob.get(&PrivateStateId::new("ps")).await.unwrap(),
            Some(b"bob".to_vec())
        );
    }

    #[tokio::test]
    async fn signing_keys_round_trip() {
        let dir = TempDir::new().unwrap();
        let p = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        let a = addr(0xBB);
        let sk = signing_key_bytes(0x01);
        p.set_signing_key(&a, sk.clone()).await.unwrap();
        let got = p.get_signing_key(&a).await.unwrap();
        assert!(got.is_some());
    }

    #[tokio::test]
    async fn remove_only_affects_current_scope() {
        let dir = TempDir::new().unwrap();
        let p = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        let id = PrivateStateId::new("ps");
        p.set_contract_address(&addr(0x01)).await.unwrap();
        p.set(&id, b"keep".to_vec()).await.unwrap();
        p.set_contract_address(&addr(0x02)).await.unwrap();
        p.set(&id, b"drop".to_vec()).await.unwrap();
        p.remove(&id).await.unwrap();
        assert_eq!(p.get(&id).await.unwrap(), None);
        p.set_contract_address(&addr(0x01)).await.unwrap();
        assert_eq!(p.get(&id).await.unwrap(), Some(b"keep".to_vec()));
    }

    #[tokio::test]
    async fn clear_wipes_only_account_scope() {
        let dir = TempDir::new().unwrap();
        let alice = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        let bob = make_provider(&dir, "bob", "TheQuickBrownFox-12345!");
        alice.set_contract_address(&addr(0x01)).await.unwrap();
        bob.set_contract_address(&addr(0x01)).await.unwrap();
        alice.set(&PrivateStateId::new("a"), vec![1]).await.unwrap();
        bob.set(&PrivateStateId::new("b"), vec![2]).await.unwrap();
        alice.clear().await.unwrap();
        assert_eq!(alice.get(&PrivateStateId::new("a")).await.unwrap(), None);
        assert_eq!(
            bob.get(&PrivateStateId::new("b")).await.unwrap(),
            Some(vec![2])
        );
    }

    /// The pending-transaction and history stores share the account's
    /// salt and key; rotating only the private states left them under a
    /// key no session could derive any more.
    #[tokio::test]
    async fn rotate_password_moves_every_store_of_the_account() {
        use crate::providers::disk_pending_tx::{
            DiskPendingTransactionsConfig, DiskPendingTransactionsStorage,
        };
        use crate::providers::disk_tx_history::{
            DiskTransactionHistoryConfig, DiskTransactionHistoryStorage,
        };
        use moonproof_wallet::pending_tx::{PendingTransactionEntry, PendingTransactionsStorage};
        use moonproof_wallet::tx_history::{
            TransactionHistoryEntry, TransactionHistoryStatus, TransactionHistoryStorage,
        };

        const OLD: &str = "TheQuickBrownFox-12345!";
        const NEW: &str = "AnotherStrongPassword!9999";
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("wallet.redb");
        let pending_at = |password: &str| {
            DiskPendingTransactionsStorage::open(DiskPendingTransactionsConfig {
                db_path: path.clone(),
                account_id: "alice".to_owned(),
                password: Arc::new(StaticPassword::new(password)),
            })
            .unwrap()
        };
        let history_at = |password: &str| {
            DiskTransactionHistoryStorage::open(DiskTransactionHistoryConfig {
                db_path: path.clone(),
                account_id: "alice".to_owned(),
                password: Arc::new(StaticPassword::new(password)),
            })
            .unwrap()
        };
        let pending_entry = |hash: &str| PendingTransactionEntry {
            hash: hash.to_owned(),
            creation_time_ms: 1_700_000_000_000,
            segment_ids: vec![0],
            ttl_secs: Some(3600),
            raw_tx_hex: None,
            result: None,
        };

        let states = DiskPrivateStateProvider::open(DiskPrivateStateConfig {
            db_path: path.clone(),
            account_id: "alice".to_owned(),
            password: Arc::new(StaticPassword::new(OLD)),
        })
        .unwrap();
        states.set_contract_address(&addr(0x01)).await.unwrap();
        states
            .set(&PrivateStateId::new("ps"), b"payload".to_vec())
            .await
            .unwrap();
        let stale_pending = pending_at(OLD);
        stale_pending.upsert(pending_entry("aa")).await.unwrap();
        history_at(OLD)
            .upsert(TransactionHistoryEntry {
                hash: "aa".to_owned(),
                protocol_version: moonproof_wallet::ProtocolVersion(9),
                status: TransactionHistoryStatus::Success,
                identifiers: None,
                timestamp_ms: None,
                fees: None,
                shielded: None,
                unshielded: None,
                dust: None,
                extra: serde_json::Value::Null,
            })
            .await
            .unwrap();

        let migrated = states.rotate_password(NEW).await.unwrap();
        assert_eq!(migrated, 3);

        assert!(pending_at(NEW).get("aa").await.unwrap().is_some());
        assert!(history_at(NEW).get("aa").await.unwrap().is_some());
        // An instance that cached the old key must not keep writing
        // under it.
        assert!(stale_pending.upsert(pending_entry("bb")).await.is_err());
        assert!(pending_at(NEW).get("bb").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn rotate_password_keeps_data_readable() {
        let dir = TempDir::new().unwrap();
        let p = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        p.set_contract_address(&addr(0x01)).await.unwrap();
        p.set(&PrivateStateId::new("ps"), b"payload".to_vec())
            .await
            .unwrap();
        let migrated = p
            .rotate_password("AnotherStrongPassword!9999")
            .await
            .unwrap();
        assert!(migrated >= 1);
        assert_eq!(
            p.get(&PrivateStateId::new("ps")).await.unwrap(),
            Some(b"payload".to_vec())
        );
    }

    #[tokio::test]
    async fn data_persists_across_reopen() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("disk-private-state.redb");
        let cfg = DiskPrivateStateConfig {
            db_path: path.clone(),
            account_id: "alice".to_owned(),
            password: Arc::new(StaticPassword::new("TheQuickBrownFox-12345!")),
        };
        let p1 = DiskPrivateStateProvider::open(cfg).unwrap();
        p1.set_contract_address(&addr(0xAA)).await.unwrap();
        p1.set(&PrivateStateId::new("ps"), b"persisted".to_vec())
            .await
            .unwrap();
        drop(p1);
        let cfg = DiskPrivateStateConfig {
            db_path: path,
            account_id: "alice".to_owned(),
            password: Arc::new(StaticPassword::new("TheQuickBrownFox-12345!")),
        };
        let p2 = DiskPrivateStateProvider::open(cfg).unwrap();
        p2.set_contract_address(&addr(0xAA)).await.unwrap();
        assert_eq!(
            p2.get(&PrivateStateId::new("ps")).await.unwrap(),
            Some(b"persisted".to_vec())
        );
    }

    #[tokio::test]
    async fn export_then_import_round_trips_through_envelope() {
        let dir = TempDir::new().unwrap();
        let p = make_provider(&dir, "alice", "TheQuickBrownFox-12345!");
        p.set_contract_address(&addr(0x05)).await.unwrap();
        p.set(&PrivateStateId::new("ps1"), b"one".to_vec())
            .await
            .unwrap();
        p.set(&PrivateStateId::new("ps2"), b"two".to_vec())
            .await
            .unwrap();
        let export = p
            .export_private_states(&ExportPrivateStatesOptions {
                password: Some("EnvelopeBackupPassword!".to_owned()),
                max_states: None,
            })
            .await
            .unwrap();
        assert_eq!(export.format, "midnight-private-state-export");

        let dir2 = TempDir::new().unwrap();
        let p2 = make_provider(&dir2, "alice", "TheQuickBrownFox-12345!");
        p2.set_contract_address(&addr(0x05)).await.unwrap();
        let result = p2
            .import_private_states(
                &export,
                &ImportPrivateStatesOptions {
                    password: Some("EnvelopeBackupPassword!".to_owned()),
                    conflict_strategy: ImportConflictStrategy::Error,
                    max_states: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(result.imported, 2);
        assert_eq!(
            p2.get(&PrivateStateId::new("ps1")).await.unwrap(),
            Some(b"one".to_vec())
        );
    }
}
