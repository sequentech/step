// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
//! # Examples
//!
//! ```
//! // This example shows how to serialize and deserialize data.
//! use strand::context::Ctx;
//! use strand::backend::ristretto::RistrettoCtx;
//! use strand::elgamal::{PrivateKey, PublicKey};
//! use strand::serialization::{StrandDeserialize, StrandSerialize};
//! use strand::elgamal::Ciphertext;
//!
//! let ctx = RistrettoCtx;
//! let mut rng = ctx.get_rng();
//! // generate an ElGamal keypair
//! let sk1 = PrivateKey::gen(&ctx);
//! let pk1 = sk1.get_pk();
//!
//! // generate a random plaintext
//! let plaintext = ctx.rnd_plaintext(&mut rng);
//! let encoded = ctx.encode(&plaintext).unwrap();
//!
//! // encrypt
//! let ciphertext = pk1.encrypt(&encoded);
//! // serialize
//! let serialized = ciphertext.strand_serialize().unwrap();
//! // deserialize
//! let deserialized = Ciphertext::<RistrettoCtx>::strand_deserialize(&serialized).unwrap();
//!
//! // decrypt
//! let decrypted = sk1.decrypt(&deserialized);
//! let plaintext_ = ctx.decode(&decrypted);
//! assert_eq!(plaintext, plaintext_);
//! ```

use borsh::{BorshDeserialize, BorshSerialize};
use std::io::{Error, ErrorKind};

use crate::util::{Par, StrandError};
#[cfg(feature = "rayon")]
use rayon::prelude::*;

/// Serialization frontend trait.
pub trait StrandSerialize {
    /// Serializes to bytes. Currently only supports the borsh backend.
    fn strand_serialize(&self) -> Result<Vec<u8>, StrandError>;
}

/// Deserialization frontend trait.
pub trait StrandDeserialize {
    /// Serializes from bytes. Currently only supports the borsh backend.
    fn strand_deserialize(bytes: &[u8]) -> Result<Self, StrandError>
    where
        Self: Sized;
}

/// Any implementer of borshserialize implements strandserialize
impl<T: BorshSerialize> StrandSerialize for T {
    fn strand_serialize(&self) -> Result<Vec<u8>, StrandError> {
        borsh::to_vec(self).map_err(|e| e.into())
    }
}

/// Any implementer of borshdeserialize implements stranddeserialize
impl<T: BorshDeserialize> StrandDeserialize for T {
    fn strand_deserialize(bytes: &[u8]) -> Result<Self, StrandError>
    where
        Self: Sized,
    {
        let value = T::try_from_slice(bytes);
        value.map_err(|e| e.into())
    }
}

/// Vectors with fewer elements than this are (de)serialized on the calling
/// thread instead of in parallel.
///
/// Handing work to rayon from a thread outside its pool blocks the caller
/// until a pool thread is free, which can take as long as the longest job
/// queued there. Below this size the sequential work takes a few
/// milliseconds at most, so it is not worth that wait. The bytes are the same
/// either way.
pub const PARALLEL_SERIALIZATION_THRESHOLD: usize = 1024;

/// Applies `f` to every item, in parallel only when there are at least
/// [`PARALLEL_SERIALIZATION_THRESHOLD`] items. Results keep the input order.
fn map_items<'a, T, R, F>(items: &'a [T], f: F) -> std::io::Result<Vec<R>>
where
    T: Sync + 'a,
    R: Send,
    F: Fn(&'a T) -> std::io::Result<R> + Sync + Send,
{
    if items.len() < PARALLEL_SERIALIZATION_THRESHOLD {
        items.iter().map(f).collect()
    } else {
        items.par().map(f).collect()
    }
}

#[derive(Clone, Debug)]
/// Parallel serialization vector
pub struct StrandVector<T: BorshSerialize + BorshDeserialize>(pub Vec<T>);

/// Parallel serialization for vectors
impl<T: BorshSerialize + BorshDeserialize + Send + Sync> BorshSerialize
    for StrandVector<T>
{
    fn serialize<W: std::io::Write>(
        &self,
        writer: &mut W,
    ) -> std::io::Result<()> {
        let inside = map_items(self.0.as_slice(), |t| borsh::to_vec(t))?;

        inside.serialize(writer)
    }
}

/// Parallel serialization for vectors
impl<T: BorshSerialize + BorshDeserialize + Send + Sync> BorshDeserialize
    for StrandVector<T>
{
    /*fn deserialize(buf: &mut &[u8]) -> std::io::Result<Self> {
        let vectors = <Vec<Vec<u8>>>::deserialize(buf)?;

        let results: std::io::Result<Vec<T>> =
            vectors.par().map(|v| T::try_from_slice(&v)).collect();

        Ok(StrandVector(results?))
    }*/
    fn deserialize_reader<R: std::io::Read>(
        reader: &mut R,
    ) -> Result<Self, std::io::Error> {
        let vectors = <Vec<Vec<u8>>>::deserialize_reader(reader)?;

        let results = map_items(vectors.as_slice(), |v| T::try_from_slice(v))?;

        Ok(StrandVector(results))
    }
}

cfg_if::cfg_if! {
if #[cfg(not(feature = "wasm"))] {
use crate::shuffler_product::StrandRectangle;

/// Parallel serialization for rectangles
impl<T: Send + Sync + BorshSerialize> BorshSerialize for StrandRectangle<T> {
    fn serialize<W: std::io::Write>(
        &self,
        writer: &mut W,
    ) -> std::io::Result<()> {
        let inside = map_items(self.rows().as_slice(), |t| borsh::to_vec(t))?;

        inside.serialize(writer)
    }
}

/// Parallel serialization for rectangles
impl<T: Send + Sync + BorshDeserialize> BorshDeserialize
    for StrandRectangle<T>
{
    fn deserialize_reader<R: std::io::Read>(
        reader: &mut R,
    ) -> Result<Self, std::io::Error> {
        let vectors = <Vec<Vec<u8>>>::deserialize_reader(reader)?;
        let results =
            map_items(vectors.as_slice(), |v| Vec::<T>::try_from_slice(v))?;

        StrandRectangle::new(results).map_err(|_| {
            Error::new(ErrorKind::Other, "Parsed bytes were not rectangular")
        })
    }

}

}}

#[cfg(test)]
pub(crate) mod tests {
    use super::StrandDeserialize;
    use super::StrandSerialize;
    use crate::context::Ctx;
    use crate::elgamal::{Ciphertext, PrivateKey, PublicKey};
    use crate::util;
    use crate::zkp::{ChaumPedersen, Schnorr, Zkp};

    pub(crate) fn test_borsh_element<C: Ctx>(ctx: &C) {
        let mut rng = ctx.get_rng();
        let e = ctx.rnd(&mut rng);

        let encoded_e = e.strand_serialize().unwrap();
        let decoded_e = C::E::strand_deserialize(&encoded_e).unwrap();
        assert!(e == decoded_e);
    }

    pub(crate) fn test_borsh_elements<C: Ctx>(ctx: &C) {
        let mut rng = ctx.get_rng();
        let elements: Vec<C::E> =
            (0..10).into_iter().map(|_| ctx.rnd(&mut rng)).collect();

        let encoded_e = elements.strand_serialize().unwrap();
        let decoded_e = Vec::<C::E>::strand_deserialize(&encoded_e).unwrap();
        assert!(elements == decoded_e);
    }

    pub(crate) fn test_borsh_exponent<C: Ctx>(ctx: &C) {
        let mut rng = ctx.get_rng();
        let x = ctx.rnd_exp(&mut rng);

        let encoded_x = x.strand_serialize().unwrap();
        let decoded_x = C::X::strand_deserialize(&encoded_x).unwrap();
        assert!(x == decoded_x);
    }

    pub(crate) fn test_ciphertext_borsh_generic<C: Ctx>(ctx: &C) {
        let c = util::random_ciphertexts(1, ctx).remove(0);
        let bytes = c.strand_serialize().unwrap();
        let back = Ciphertext::<C>::strand_deserialize(&bytes).unwrap();

        assert!(c.mhr == back.mhr && c.gr == back.gr);
    }

    pub(crate) fn test_key_borsh_generic<C: Ctx + Eq>(ctx: &C) {
        let sk = PrivateKey::gen(ctx);
        let pk = PublicKey::from_element(&sk.pk_element, ctx);

        let bytes = sk.strand_serialize().unwrap();
        let back = PrivateKey::<C>::strand_deserialize(&bytes).unwrap();

        assert!(sk == back);

        let bytes = pk.strand_serialize().unwrap();
        let back = PublicKey::<C>::strand_deserialize(&bytes).unwrap();

        assert!(pk == back);
    }

    pub(crate) fn test_schnorr_borsh_generic<C: Ctx + Eq>(ctx: &C) {
        let mut rng = ctx.get_rng();
        let zkp = Zkp::new(ctx);
        let g = ctx.generator();
        let secret = ctx.rnd_exp(&mut rng);
        let public = ctx.gmod_pow(&secret);
        let schnorr = zkp
            .schnorr_prove(&secret, &public, Some(&g), &vec![])
            .unwrap();
        let verified = zkp.schnorr_verify(&public, Some(&g), &schnorr, &vec![]);
        assert!(verified);

        let bytes = schnorr.strand_serialize().unwrap();
        let back = Schnorr::<C>::strand_deserialize(&bytes).unwrap();
        assert!(schnorr == back);

        let verified = zkp.schnorr_verify(&public, Some(&g), &back, &vec![]);
        assert!(verified);
    }

    pub(crate) fn test_cp_borsh_generic<C: Ctx + Eq>(ctx: &C) {
        let mut rng = ctx.get_rng();
        let zkp = Zkp::new(ctx);
        let g1 = ctx.generator();
        let g2 = ctx.rnd(&mut rng);
        let secret = ctx.rnd_exp(&mut rng);
        let public1 = ctx.emod_pow(g1, &secret);
        let public2 = ctx.emod_pow(&g2, &secret);
        let proof = zkp
            .cp_prove(&secret, &public1, &public2, None, &g2, &vec![])
            .unwrap();
        let verified =
            zkp.cp_verify(&public1, &public2, None, &g2, &proof, &vec![]);
        assert!(verified);

        let bytes = proof.strand_serialize().unwrap();
        let back = ChaumPedersen::<C>::strand_deserialize(&bytes).unwrap();
        assert!(proof == back);

        let verified =
            zkp.cp_verify(&public1, &public2, None, &g2, &back, &vec![]);
        assert!(verified);
    }

    /// The sequential and parallel paths write the same format: a borsh
    /// `Vec<Vec<u8>>` holding each element's borsh bytes.
    #[cfg(not(feature = "wasm"))]
    #[test]
    fn strand_vector_bytes_are_the_same_on_both_sides_of_the_threshold() {
        use super::{StrandVector, PARALLEL_SERIALIZATION_THRESHOLD};
        use crate::backend::ristretto::RistrettoCtx;
        use crate::shuffler_product::StrandRectangle;

        let ctx = RistrettoCtx;
        let max = PARALLEL_SERIALIZATION_THRESHOLD + 1;
        let all = util::random_ciphertexts(max, &ctx);
        for len in [
            0,
            1,
            2,
            PARALLEL_SERIALIZATION_THRESHOLD - 1,
            PARALLEL_SERIALIZATION_THRESHOLD,
            max,
        ] {
            let ciphertexts = all[..len].to_vec();
            let elements: Vec<Vec<u8>> = ciphertexts
                .iter()
                .map(|c| c.strand_serialize().unwrap())
                .collect();
            let expected = elements.strand_serialize().unwrap();

            let bytes = StrandVector(ciphertexts.clone())
                .strand_serialize()
                .unwrap();
            assert_eq!(bytes, expected, "StrandVector of {len} elements");
            let back =
                StrandVector::<Ciphertext<RistrettoCtx>>::strand_deserialize(
                    &bytes,
                )
                .unwrap();
            assert!(back.0 == ciphertexts, "StrandVector of {len} elements");

            // A rectangle has at least one row.
            if len == 0 {
                continue;
            }
            let rows: Vec<Vec<Ciphertext<RistrettoCtx>>> =
                ciphertexts.iter().map(|c| vec![c.clone()]).collect();
            let row_bytes: Vec<Vec<u8>> = rows
                .iter()
                .map(|row| row.strand_serialize().unwrap())
                .collect();
            let expected = row_bytes.strand_serialize().unwrap();
            let bytes = StrandRectangle::new_unchecked(rows.clone())
                .strand_serialize()
                .unwrap();
            assert_eq!(bytes, expected, "StrandRectangle of {len} rows");
            let back =
                StrandRectangle::<Ciphertext<RistrettoCtx>>::strand_deserialize(
                    &bytes,
                )
                .unwrap();
            assert!(*back.rows() == rows, "StrandRectangle of {len} rows");
        }
    }

    /// Serialization of strand vectors must not depend on the global rayon
    /// pool having a free thread. A caller outside rayon (for example a
    /// tokio blocking thread) that hands a small vector to a busy global pool
    /// blocks until a pool thread is free, which may be never.
    #[cfg(feature = "rayon")]
    mod busy_global_pool {
        use super::super::{StrandDeserialize, StrandSerialize, StrandVector};
        use crate::backend::ristretto::RistrettoCtx;
        use crate::elgamal::Ciphertext;
        use crate::util;
        use std::sync::mpsc;
        use std::sync::{Arc, Barrier, Condvar, Mutex};
        use std::time::Duration;

        const TIMEOUT: Duration = Duration::from_secs(10);

        /// Each test occupies the whole global pool, so they run one at a time.
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

        /// Keeps every thread of the global rayon pool busy until dropped.
        struct GlobalPoolBlocker {
            released: Arc<(Mutex<bool>, Condvar)>,
        }

        impl GlobalPoolBlocker {
            fn occupy() -> Self {
                let threads = rayon::current_num_threads();
                let started = Arc::new(Barrier::new(threads + 1));
                let released = Arc::new((Mutex::new(false), Condvar::new()));
                for _ in 0..threads {
                    let started = Arc::clone(&started);
                    let released = Arc::clone(&released);
                    rayon::spawn(move || {
                        started.wait();
                        let (lock, condvar) = &*released;
                        let mut done = lock.lock().unwrap();
                        while !*done {
                            done = condvar.wait(done).unwrap();
                        }
                    });
                }
                // Returns once every pool thread runs one of the jobs above.
                started.wait();
                GlobalPoolBlocker { released }
            }
        }

        impl Drop for GlobalPoolBlocker {
            fn drop(&mut self) {
                let (lock, condvar) = &*self.released;
                *lock.lock().unwrap() = true;
                condvar.notify_all();
            }
        }

        /// Runs `f` on a new, non-rayon thread and waits at most `TIMEOUT`.
        fn run_with_timeout<T: Send + 'static>(
            f: impl FnOnce() -> T + Send + 'static,
        ) -> Option<T> {
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = sender.send(f());
            });
            receiver.recv_timeout(TIMEOUT).ok()
        }

        #[test]
        fn small_vector_serializes_while_global_pool_is_busy() {
            let ctx = RistrettoCtx;
            let ciphertexts = util::random_ciphertexts(2, &ctx);
            let expected: Vec<Vec<u8>> = ciphertexts
                .iter()
                .map(|c| c.strand_serialize().unwrap())
                .collect();
            let expected = expected.strand_serialize().unwrap();

            let _serial =
                ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            let blocker = GlobalPoolBlocker::occupy();
            let vector = StrandVector(ciphertexts);
            let bytes =
                run_with_timeout(move || vector.strand_serialize().unwrap());
            drop(blocker);

            let bytes = bytes.expect(
                "serializing a 2-element StrandVector blocked on the busy \
                 global rayon pool",
            );
            assert_eq!(bytes, expected);
        }

        #[test]
        fn small_vector_deserializes_while_global_pool_is_busy() {
            let ctx = RistrettoCtx;
            let ciphertexts = util::random_ciphertexts(2, &ctx);
            let bytes = StrandVector(ciphertexts.clone())
                .strand_serialize()
                .unwrap();

            let _serial =
                ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            let blocker = GlobalPoolBlocker::occupy();
            let back = run_with_timeout(move || {
                StrandVector::<Ciphertext<RistrettoCtx>>::strand_deserialize(
                    &bytes,
                )
                .unwrap()
            });
            drop(blocker);

            let back = back.expect(
                "deserializing a 2-element StrandVector blocked on the busy \
                 global rayon pool",
            );
            assert!(back.0 == ciphertexts);
        }
    }
}
