//! One key for each customer, and what is sealed under it.
//!
//! [`KeyRing`] lives in memory, because where keys are kept is not this
//! example's subject. A real one is a key management service, or a database
//! kept apart from the log with backups of its own.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom as _, SystemRandom};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// A value only its customer's key can open, as an event stores it.
///
/// Deserialising one needs no key. That is what lets the log be read, and a
/// decision be taken, by code that can open nothing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Sealed {
    /// The number this encryption used once. Not secret.
    nonce: [u8; NONCE_LEN],
    /// The encrypted value, with the tag that detects a change to it.
    bytes: Vec<u8>,
}

/// What opening a [`Sealed`] value found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Opened<T> {
    /// The key is live, and this is the value.
    Readable(T),
    /// The key was destroyed on purpose. Nobody can read this again.
    Erased,
}

/// Why a value could not be sealed or opened.
///
/// A destroyed key is not here when opening: that is an answer,
/// [`Opened::Erased`], and not a failure.
#[derive(Debug, thiserror::Error)]
pub(crate) enum KeyError {
    /// There is no key, and nothing says there should not be one. The key store
    /// is damaged or is the wrong one, so a caller stops.
    #[error("no key for customer {customer}, and no record that it was destroyed")]
    Lost {
        /// Whose key is missing.
        customer: String,
    },
    /// The customer was erased, so nothing new is sealed for them.
    #[error("the key for customer {customer} was destroyed")]
    Destroyed {
        /// Whose key was destroyed.
        customer: String,
    },
    /// The bytes are not what this customer's key sealed.
    #[error("the details of customer {customer} were changed, or belong to someone else")]
    Rejected {
        /// Whose key was tried.
        customer: String,
    },
    /// The value could not be turned into bytes, or back.
    #[error("the sealed value is not in the expected shape")]
    Shape(#[from] serde_json::Error),
    /// The system's random source, or the encryption itself, failed.
    #[error("the encryption library failed")]
    Library,
}

/// The state of one customer's key.
#[derive(Debug)]
enum Key {
    /// Usable. Boxed because the expanded key is several hundred bytes and the
    /// other variant is empty.
    Live(Box<LessSafeKey>),
    /// Destroyed on purpose. The marker stays for good: without it, an erased
    /// customer and a damaged key store look the same.
    Destroyed,
}

/// Every customer's key.
#[derive(Debug)]
pub(crate) struct KeyRing {
    random: SystemRandom,
    keys: BTreeMap<String, Key>,
}

impl KeyRing {
    /// A ring that holds no keys.
    pub(crate) fn new() -> Self {
        Self {
            random: SystemRandom::new(),
            keys: BTreeMap::new(),
        }
    }

    /// Makes the key for a new `customer`, or keeps the one they have.
    ///
    /// Only for someone the log does not know yet. Called for anyone else it
    /// would replace a lost key with one that opens nothing, and the loss would
    /// show up as a change to the data.
    ///
    /// # Errors
    ///
    /// [`KeyError::Destroyed`] if the customer was erased: a second key would
    /// let new details in under an id that has been forgotten.
    pub(crate) fn create(&mut self, customer: &str) -> Result<(), KeyError> {
        match self.keys.entry(customer.to_owned()) {
            Entry::Vacant(empty) => {
                empty.insert(Key::Live(Box::new(new_key(&self.random)?)));
                Ok(())
            }
            Entry::Occupied(held) => match held.get() {
                Key::Live(_) => Ok(()),
                Key::Destroyed => Err(KeyError::Destroyed {
                    customer: customer.to_owned(),
                }),
            },
        }
    }

    /// Seals `value` for `customer`.
    ///
    /// # Errors
    ///
    /// [`KeyError::Lost`] if there is no key, which this never makes, and
    /// [`KeyError::Destroyed`] if the customer was erased.
    pub(crate) fn seal<T: Serialize>(&self, customer: &str, value: &T) -> Result<Sealed, KeyError> {
        let key = match self.keys.get(customer) {
            Some(Key::Live(key)) => key,
            Some(Key::Destroyed) => {
                return Err(KeyError::Destroyed {
                    customer: customer.to_owned(),
                });
            }
            None => {
                return Err(KeyError::Lost {
                    customer: customer.to_owned(),
                });
            }
        };

        let mut nonce = [0; NONCE_LEN];
        self.random
            .fill(&mut nonce)
            .map_err(|_| KeyError::Library)?;
        let mut bytes = serde_json::to_vec(value)?;
        // The customer's id is authenticated with the value. Separate keys
        // already keep one customer's details out of another's event, and this
        // still does if a key is ever filed under the wrong customer.
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(customer),
            &mut bytes,
        )
        .map_err(|_| KeyError::Library)?;

        Ok(Sealed { nonce, bytes })
    }

    /// Opens what was sealed for `customer`.
    ///
    /// # Errors
    ///
    /// [`KeyError::Lost`] if there is no key and no record of destroying one,
    /// and [`KeyError::Rejected`] if the key does not fit.
    pub(crate) fn open<T: DeserializeOwned>(
        &self,
        customer: &str,
        sealed: &Sealed,
    ) -> Result<Opened<T>, KeyError> {
        let key = match self.keys.get(customer) {
            Some(Key::Live(key)) => key,
            Some(Key::Destroyed) => return Ok(Opened::Erased),
            None => {
                return Err(KeyError::Lost {
                    customer: customer.to_owned(),
                });
            }
        };

        // Decrypted where it stands, so this copy is the plaintext.
        let mut bytes = sealed.bytes.clone();
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(sealed.nonce),
                Aad::from(customer),
                &mut bytes,
            )
            .map_err(|_| KeyError::Rejected {
                customer: customer.to_owned(),
            })?;

        Ok(Opened::Readable(serde_json::from_slice(plain)?))
    }

    /// Destroys the key for `customer`, and says what there was to destroy.
    /// Doing it twice changes nothing.
    ///
    /// Overwriting the map's entry drops the key and does not scrub the memory
    /// it was in, nor any backup. A key management service is where a real
    /// guarantee of destruction comes from.
    pub(crate) fn destroy(&mut self, customer: &str) -> Destroyed {
        match self.keys.insert(customer.to_owned(), Key::Destroyed) {
            Some(Key::Live(_)) => Destroyed::Now,
            Some(Key::Destroyed) => Destroyed::Before,
            None => Destroyed::NeverHeld,
        }
    }
}

/// What [`KeyRing::destroy`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Destroyed {
    /// A live key, now gone.
    Now,
    /// The marker from an earlier call.
    Before,
    /// No key at all. Expected where details are never read, and a sign of the
    /// wrong key store anywhere else.
    NeverHeld,
}

/// A new random key.
fn new_key(random: &SystemRandom) -> Result<LessSafeKey, KeyError> {
    let mut bytes = [0; 32];
    random.fill(&mut bytes).map_err(|_| KeyError::Library)?;
    let key = UnboundKey::new(&AES_256_GCM, &bytes).map_err(|_| KeyError::Library)?;
    Ok(LessSafeKey::new(key))
}

#[cfg(test)]
mod tests {
    use super::{Destroyed, KeyError, KeyRing, Opened};

    fn ring_with(customers: &[&str]) -> KeyRing {
        let mut ring = KeyRing::new();
        for customer in customers {
            ring.create(customer).expect("a new customer gets a key");
        }
        ring
    }

    fn open(
        ring: &KeyRing,
        customer: &str,
        sealed: &super::Sealed,
    ) -> Result<Opened<String>, KeyError> {
        ring.open(customer, sealed)
    }

    #[test]
    fn a_sealed_value_opens_for_its_own_customer_only() {
        let ring = ring_with(&["c-1", "c-2"]);
        let ada = ring.seal("c-1", &"Ada").expect("the key is live");

        assert_eq!(
            open(&ring, "c-1", &ada).expect("the key is live"),
            Opened::Readable("Ada".to_owned())
        );
        assert!(matches!(
            open(&ring, "c-2", &ada),
            Err(KeyError::Rejected { .. })
        ));
    }

    /// One key filed under two customers. Rejects sealing without the id,
    /// which two different keys would hide.
    #[test]
    fn the_id_is_checked_even_when_the_key_fits() {
        let mut ring = ring_with(&["c-1"]);
        let ada = ring.seal("c-1", &"Ada").expect("the key is live");
        let misfiled = ring.keys.remove("c-1").expect("just made");
        ring.keys.insert("c-2".to_owned(), misfiled);

        assert!(matches!(
            open(&ring, "c-2", &ada),
            Err(KeyError::Rejected { .. })
        ));
    }

    /// Rejects a `seal` that returns what it was given.
    #[test]
    fn the_sealed_bytes_do_not_hold_the_value() {
        let ring = ring_with(&["c-1"]);
        let sealed = ring.seal("c-1", &"Ada Lovelace").expect("the key is live");

        for part in [&b"Ada"[..], b"Love", b"lace"] {
            assert!(!sealed.bytes.windows(part.len()).any(|seen| seen == part));
        }
    }

    #[test]
    fn a_destroyed_key_reads_as_erased_and_is_never_replaced() {
        let mut ring = ring_with(&["c-1"]);
        let ada = ring.seal("c-1", &"Ada").expect("the key is live");

        assert_eq!(ring.destroy("c-1"), Destroyed::Now);
        assert_eq!(ring.destroy("c-1"), Destroyed::Before);
        assert_eq!(ring.destroy("c-2"), Destroyed::NeverHeld);

        assert_eq!(
            open(&ring, "c-1", &ada).expect("destroyed is an answer"),
            Opened::Erased
        );
        for refused in [ring.create("c-1"), ring.seal("c-1", &"Ada").map(drop)] {
            assert!(matches!(refused, Err(KeyError::Destroyed { .. })));
        }
    }

    /// Rejects a `seal` that makes a missing key, after which the loss would
    /// read as a change to the data.
    #[test]
    fn a_missing_key_is_an_error_and_not_an_erasure() {
        let ada = ring_with(&["c-1"])
            .seal("c-1", &"Ada")
            .expect("the key is live");
        let empty = KeyRing::new();

        for lost in [
            open(&empty, "c-1", &ada).map(drop),
            empty.seal("c-1", &"Ada").map(drop),
        ] {
            assert!(matches!(lost, Err(KeyError::Lost { .. })));
        }
    }
}
