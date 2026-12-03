//! Reach: `mlkem768nistp256-sha256` and `mlkem1024nistp384-sha384`, the
//! ML-KEM hybrids with a NIST curve from draft-ietf-sshm-mlkem-hybrid-kex.
//!
//! The same exchange as `mlkem768x25519-sha256` (hybrid_mlkem.rs), with the
//! curve and the hash swapped: the client sends C_INIT = ML-KEM public key ||
//! its ECDH point (SEC1, uncompressed), the server answers S_REPLY = ML-KEM
//! ciphertext || its ECDH point, and the shared secret is
//! K = HASH(K_PQ || K_CL), K_CL being the ECDH x-coordinate at its fixed
//! length, encoded as an SSH string. Messages 30/31 (KEX_HYBRID_INIT/REPLY).

use std::ops::Deref;

use byteorder::{BigEndian, ByteOrder};
use elliptic_curve::Generate;
use elliptic_curve::ecdh::{EphemeralSecret, SharedSecret as EcShared};
use log::debug;
use ml_kem::Kem;
use ml_kem::{
    KeyExport, MlKem1024, MlKem768, TryKeyInit,
    kem::{Decapsulate, DecapsulationKey, Encapsulate, EncapsulationKey},
};
use p256::NistP256;
use p384::NistP384;
use sha2::{Digest, Sha256, Sha384};
use ssh_encoding::{Encode, Writer};

use super::{KexAlgorithm, KexAlgorithmImplementor, KexType, SharedSecret, compute_keys};
use crate::session::Exchange;
use crate::{CryptoVec, Error, cipher, mac, msg};

macro_rules! mlkem_nist {
    ($kind:ident, $kex:ident, $kem:ty, $curve:ty, $hash:ty, $pk:expr, $ct:expr, $point:expr, $label:expr) => {
        pub struct $kind {}

        impl KexType for $kind {
            fn make(&self) -> KexAlgorithm {
                $kex { kem_secret: None, ec_secret: None, k_pq: None, k_cl: None }.into()
            }
        }

        #[doc(hidden)]
        pub struct $kex {
            kem_secret: Option<Box<DecapsulationKey<$kem>>>,
            ec_secret: Option<EphemeralSecret<$curve>>,
            k_pq: Option<ml_kem::SharedKey>,
            k_cl: Option<EcShared<$curve>>,
        }

        impl std::fmt::Debug for $kex {
            fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                write!(f, "{} {{ [hidden] }}", $label)
            }
        }

        impl $kex {
            /// HASH(K_PQ || K_CL)
            fn combined(&self) -> Result<Vec<u8>, Error> {
                let k_pq = self.k_pq.as_ref().ok_or(Error::KexInit)?;
                let k_cl = self.k_cl.as_ref().ok_or(Error::KexInit)?;
                let mut h = <$hash>::new();
                h.update(k_pq);
                h.update(k_cl.raw_secret_bytes().deref());
                Ok(h.finalize().to_vec())
            }
        }

        impl KexAlgorithmImplementor for $kex {
            fn skip_exchange(&self) -> bool {
                false
            }

            fn server_dh(&mut self, exchange: &mut Exchange, payload: &[u8]) -> Result<(), Error> {
                debug!("server_dh ({})", $label);
                if payload.first() != Some(&msg::KEX_HYBRID_INIT) {
                    return Err(Error::Inconsistent);
                }
                if payload.len() < 5 {
                    return Err(Error::Inconsistent);
                }
                #[allow(clippy::indexing_slicing)]
                let len = BigEndian::read_u32(&payload[1..]) as usize;
                if payload.len() < 5 + len {
                    return Err(Error::Inconsistent);
                }
                if len != $pk + $point {
                    return Err(Error::Kex);
                }
                #[allow(clippy::indexing_slicing)]
                let c_init = &payload[5..5 + len];
                #[allow(clippy::indexing_slicing)]
                let (c_pk2, c_pk1) = c_init.split_at($pk);

                let c_pk2 = EncapsulationKey::<$kem>::new_from_slice(c_pk2).map_err(|_| Error::Kex)?;
                let c_pk1 = elliptic_curve::PublicKey::<$curve>::from_sec1_bytes(c_pk1).map_err(|_| Error::Kex)?;

                let (s_ct2, k_pq) = c_pk2.encapsulate_with_rng(&mut rand::rng());
                let s_secret = EphemeralSecret::<$curve>::generate_from_rng(&mut rand::rng());
                let s_pk1 = s_secret.public_key();
                let k_cl = s_secret.diffie_hellman(&c_pk1);

                exchange.server_ephemeral.clear();
                exchange.server_ephemeral.extend_from_slice(s_ct2.as_slice());
                exchange.server_ephemeral.extend_from_slice(&s_pk1.to_sec1_bytes());

                self.k_pq = Some(k_pq);
                self.k_cl = Some(k_cl);
                Ok(())
            }

            fn client_dh(&mut self, client_ephemeral: &mut Vec<u8>, writer: &mut impl Writer) -> Result<(), Error> {
                let (kem_sk, kem_pk) = <$kem>::generate_keypair_from_rng(&mut rand::rng());
                let ec_secret = EphemeralSecret::<$curve>::generate_from_rng(&mut rand::rng());
                let ec_pk = ec_secret.public_key().to_sec1_bytes();

                client_ephemeral.clear();
                client_ephemeral.extend(&kem_pk.to_bytes());
                client_ephemeral.extend(ec_pk.iter());

                msg::KEX_HYBRID_INIT.encode(writer)?;
                client_ephemeral.as_slice().encode(writer)?;

                self.kem_secret = Some(Box::new(kem_sk));
                self.ec_secret = Some(ec_secret);
                Ok(())
            }

            fn compute_shared_secret(&mut self, remote: &[u8]) -> Result<(), Error> {
                if remote.len() != $ct + $point {
                    return Err(Error::Kex);
                }
                let (s_ct2, s_pk1) = remote.split_at($ct);
                let s_ct2 = ml_kem::Ciphertext::<$kem>::try_from(s_ct2).map_err(|_| Error::KexInit)?;
                let s_pk1 = elliptic_curve::PublicKey::<$curve>::from_sec1_bytes(s_pk1).map_err(|_| Error::Kex)?;

                let kem_secret = self.kem_secret.take().ok_or(Error::KexInit)?;
                let ec_secret = self.ec_secret.take().ok_or(Error::KexInit)?;
                self.k_pq = Some(kem_secret.decapsulate(&s_ct2));
                self.k_cl = Some(ec_secret.diffie_hellman(&s_pk1));
                Ok(())
            }

            fn shared_secret_bytes(&self) -> Option<&[u8]> {
                // As hybrid_mlkem: the classical part; the hybrid secret is
                // only formed in compute_keys.
                self.k_cl.as_ref().map(|k| k.raw_secret_bytes().deref().as_ref())
            }

            fn compute_exchange_hash(&self, key: &[u8], exchange: &Exchange, buffer: &mut CryptoVec) -> Result<Vec<u8>, Error> {
                buffer.clear();
                exchange.client_id.encode(buffer)?;
                exchange.server_id.encode(buffer)?;
                exchange.client_kex_init.encode(buffer)?;
                exchange.server_kex_init.encode(buffer)?;
                buffer.extend(key);
                exchange.client_ephemeral.encode(buffer)?;
                exchange.server_ephemeral.encode(buffer)?;
                self.combined()?.as_slice().encode(buffer)?;
                let mut h = <$hash>::new();
                h.update(&buffer);
                Ok(h.finalize().to_vec())
            }

            fn compute_keys(
                &self,
                session_id: &[u8],
                exchange_hash: &[u8],
                cipher: cipher::Name,
                remote_to_local_mac: mac::Name,
                local_to_remote_mac: mac::Name,
                is_server: bool,
            ) -> Result<super::cipher::CipherPair, Error> {
                let shared = SharedSecret::from_string(&self.combined()?)?;
                compute_keys::<$hash>(Some(&shared), session_id, exchange_hash, cipher, remote_to_local_mac, local_to_remote_mac, is_server)
            }
        }
    };
}

// ML-KEM-768: public key 1184, ciphertext 1088. ML-KEM-1024: 1568 and 1568.
// SEC1 uncompressed points: P-256 65 bytes, P-384 97.
mlkem_nist!(MlKem768NistP256KexType, MlKem768NistP256Kex, MlKem768, NistP256, Sha256, 1184, 1088, 65, "mlkem768nistp256-sha256");
mlkem_nist!(MlKem1024NistP384KexType, MlKem1024NistP384Kex, MlKem1024, NistP384, Sha384, 1568, 1568, 97, "mlkem1024nistp384-sha384");

#[cfg(test)]
mod tests {
    use super::*;

    fn exchange(client_ephemeral: Vec<u8>) -> Exchange {
        Exchange {
            client_id: b"SSH-2.0-Test_Client".to_vec(),
            server_id: b"SSH-2.0-Test_Server".to_vec(),
            client_kex_init: bytes::Bytes::from_static(b"client_kex_init"),
            server_kex_init: bytes::Bytes::from_static(b"server_kex_init"),
            client_ephemeral,
            server_ephemeral: Vec::new(),
            gex: None,
        }
    }

    macro_rules! round_trip {
        ($name:ident, $kex:ident, $init:expr, $reply:expr, $hash_len:expr) => {
            #[test]
            fn $name() {
                let mut client = $kex { kem_secret: None, ec_secret: None, k_pq: None, k_cl: None };
                let mut server = $kex { kem_secret: None, ec_secret: None, k_pq: None, k_cl: None };
                let mut eph = Vec::new();
                let mut init = Vec::new();
                client.client_dh(&mut eph, &mut init).unwrap();
                assert_eq!(eph.len(), $init);
                assert_eq!(init[0], msg::KEX_HYBRID_INIT);
                let mut ex = exchange(eph);
                server.server_dh(&mut ex, &init).unwrap();
                assert_eq!(ex.server_ephemeral.len(), $reply);
                client.compute_shared_secret(&ex.server_ephemeral).unwrap();
                assert_eq!(client.combined().unwrap(), server.combined().unwrap());
                assert_eq!(client.combined().unwrap().len(), $hash_len);
                let mut buf = CryptoVec::new();
                let h1 = client.compute_exchange_hash(b"hostkey", &ex, &mut buf).unwrap();
                let h2 = server.compute_exchange_hash(b"hostkey", &ex, &mut buf).unwrap();
                assert_eq!(h1, h2);
                assert_eq!(h1.len(), $hash_len);

                // Wrong lengths and a point off the curve are refused.
                let mut c2 = $kex { kem_secret: None, ec_secret: None, k_pq: None, k_cl: None };
                c2.client_dh(&mut Vec::new(), &mut Vec::new()).unwrap();
                assert!(c2.compute_shared_secret(&vec![0u8; 100]).is_err());
                let mut bad = ex.server_ephemeral.clone();
                let n = bad.len();
                bad[n - 1] ^= 0xff;
                assert!(c2.compute_shared_secret(&bad).is_err(), "point not on the curve");
                let mut s2 = $kex { kem_secret: None, ec_secret: None, k_pq: None, k_cl: None };
                let mut short = Vec::new();
                msg::KEX_HYBRID_INIT.encode(&mut short).unwrap();
                vec![0u8; 100].encode(&mut short).unwrap();
                assert!(s2.server_dh(&mut Exchange::default(), &short).is_err());
            }
        };
    }

    round_trip!(mlkem768_nistp256_round_trip, MlKem768NistP256Kex, 1184 + 65, 1088 + 65, 32);
    round_trip!(mlkem1024_nistp384_round_trip, MlKem1024NistP384Kex, 1568 + 97, 1568 + 97, 48);
}
