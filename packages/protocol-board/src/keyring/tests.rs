// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The ring's identities and how long each is kept, against Configurations
//! built by the platform's own code. Identities are compared by their public
//! keys.

use super::*;
use crate::{generate_manager, Committee, DkgBoard, RawTrusteeRecord};
use uuid::Uuid;

/// A deadline no test reaches.
const DEADLINE: u64 = 1_900_000_000;

fn keys(secrets: &TrusteeSecrets) -> TrusteePublicKeys {
    secrets.public_keys().unwrap()
}

/// Which identity the ring answered with, by its public keys.
fn identity_of(found: Option<&TrusteeSecrets>) -> Option<TrusteePublicKeys> {
    found.map(keys)
}

/// The Configuration of a key generation among `members`, in this order.
fn configuration(members: &[&TrusteeSecrets]) -> Configuration<Ctx> {
    let records: Vec<RawTrusteeRecord> = members
        .iter()
        .enumerate()
        .map(|(position, secrets)| {
            let public = keys(secrets);
            RawTrusteeRecord {
                name: format!("trustee{position}"),
                signing_public_key: Some(public.signing_public_key),
                share_encryption_public_key: Some(
                    public.share_encryption_public_key,
                ),
            }
        })
        .collect();
    let committee = Committee::new(&records).unwrap();
    DkgBoard::new(&Uuid::new_v4(), &generate_manager(), &committee, 2)
        .unwrap()
        .configuration()
        .unwrap()
}

fn tally_board(batch: i64) -> BoardName {
    BoardName::for_tally(&Uuid::from_u128(7), batch)
}

#[test]
fn a_configuration_finds_the_identity_it_lists_out_of_several() {
    let first = TrusteeSecrets::generate();
    let second = TrusteeSecrets::generate();
    let outsider = TrusteeSecrets::generate();
    let mut ring = KeyRing::default();
    ring.add_fresh(first.clone()).unwrap();
    ring.add_fresh(second.clone()).unwrap();

    assert_eq!(
        identity_of(ring.listed_in(&configuration(&[&outsider, &second]))),
        Some(keys(&second))
    );
    assert_eq!(
        identity_of(ring.listed_in(&configuration(&[&first, &outsider]))),
        Some(keys(&first))
    );
    let strangers = configuration(&[&outsider, &TrusteeSecrets::generate()]);
    assert_eq!(identity_of(ring.listed_in(&strangers)), None);

    let permanent = KeyRing::permanent(first.clone());
    assert_eq!(
        identity_of(permanent.listed_in(&configuration(&[&first, &outsider]))),
        Some(keys(&first))
    );
    assert_eq!(
        identity_of(permanent.listed_in(&configuration(&[&second, &outsider]))),
        None
    );
    assert_eq!(
        identity_of(
            KeyRing::default().listed_in(&configuration(&[&first, &second]))
        ),
        None
    );
}

/// A signing key alone, or a share-encryption key alone, names no identity.
#[test]
fn public_keys_find_an_identity_only_when_both_halves_match() {
    let fresh = TrusteeSecrets::generate();
    let permanent = TrusteeSecrets::generate();
    let other = TrusteeSecrets::generate();
    let mut ring = KeyRing::permanent(permanent.clone());
    ring.add_fresh(fresh.clone()).unwrap();

    for identity in [&fresh, &permanent] {
        assert_eq!(
            identity_of(ring.by_public_keys(&keys(identity))),
            Some(keys(identity))
        );
        let halves = [
            TrusteePublicKeys {
                signing_public_key: keys(identity).signing_public_key,
                share_encryption_public_key: keys(&other)
                    .share_encryption_public_key,
            },
            TrusteePublicKeys {
                signing_public_key: keys(&other).signing_public_key,
                share_encryption_public_key: keys(identity)
                    .share_encryption_public_key,
            },
        ];
        for half_and_half in halves {
            assert_eq!(identity_of(ring.by_public_keys(&half_and_half)), None);
        }
    }
    assert_eq!(identity_of(ring.by_public_keys(&keys(&other))), None);
}

/// Rotation adds the new identity before it drops the old one.
#[test]
fn a_fresh_identity_is_kept_until_it_is_dropped() {
    let old = TrusteeSecrets::generate();
    let new = TrusteeSecrets::generate();
    let mut ring = KeyRing::default();
    ring.add_fresh(old.clone()).unwrap();
    ring.add_fresh(new.clone()).unwrap();
    assert_eq!(
        identity_of(ring.by_public_keys(&keys(&old))),
        Some(keys(&old))
    );

    assert!(ring.drop_fresh(&keys(&old)));
    assert_eq!(identity_of(ring.by_public_keys(&keys(&old))), None);
    assert_eq!(
        identity_of(ring.by_public_keys(&keys(&new))),
        Some(keys(&new))
    );
    assert!(!ring.drop_fresh(&keys(&old)), "dropped twice");

    // Both halves name the identity to drop.
    let mut half_and_half = keys(&new);
    half_and_half.share_encryption_public_key =
        keys(&old).share_encryption_public_key;
    assert!(!ring.drop_fresh(&half_and_half));
    assert_eq!(
        identity_of(ring.by_public_keys(&keys(&new))),
        Some(keys(&new))
    );
}

#[test]
fn a_held_identity_is_kept_for_its_boards_until_each_is_released() {
    let opened = TrusteeSecrets::generate();
    let other = TrusteeSecrets::generate();
    let first = tally_board(1);
    let second = tally_board(2);
    let mut ring = KeyRing::default();
    ring.hold(opened.clone(), first.clone(), DEADLINE).unwrap();
    ring.hold(opened.clone(), second.clone(), DEADLINE).unwrap();
    assert!(ring.holds(&first));
    assert!(ring.holds(&second));
    assert_eq!(
        identity_of(ring.listed_in(&configuration(&[&opened, &other]))),
        Some(keys(&opened))
    );

    ring.release(&first);
    assert!(!ring.holds(&first));
    assert!(ring.holds(&second));
    assert!(ring.by_public_keys(&keys(&opened)).is_some());
    ring.release(&second);
    assert!(!ring.holds(&second));
    assert!(ring.by_public_keys(&keys(&opened)).is_none());

    // One identity holds a board: holding it with another ends the first.
    ring.hold(opened.clone(), first.clone(), DEADLINE).unwrap();
    ring.hold(other.clone(), first.clone(), DEADLINE).unwrap();
    assert!(ring.holds(&first));
    assert!(ring.by_public_keys(&keys(&opened)).is_none());
    assert!(ring.by_public_keys(&keys(&other)).is_some());
}

#[test]
fn a_fresh_identity_outlives_its_holds_and_a_held_one_outlives_drop_fresh() {
    let identity = TrusteeSecrets::generate();
    let board = tally_board(1);
    let mut ring = KeyRing::default();
    ring.add_fresh(identity.clone()).unwrap();
    ring.hold(identity.clone(), board.clone(), DEADLINE)
        .unwrap();
    ring.release(&board);
    assert!(ring.by_public_keys(&keys(&identity)).is_some(), "fresh");

    ring.hold(identity.clone(), board.clone(), DEADLINE)
        .unwrap();
    assert!(ring.drop_fresh(&keys(&identity)));
    assert!(ring.by_public_keys(&keys(&identity)).is_some(), "held");
    ring.release(&board);
    assert!(ring.by_public_keys(&keys(&identity)).is_none());
}

/// A hold ends at its deadline, not a second later.
#[test]
fn holds_end_at_their_deadline_and_the_ring_names_their_boards() {
    let sooner = TrusteeSecrets::generate();
    let later = TrusteeSecrets::generate();
    let first = tally_board(1);
    let second = tally_board(2);
    let mut ring = KeyRing::default();
    ring.hold(sooner.clone(), first.clone(), 100).unwrap();
    ring.hold(later.clone(), second.clone(), 200).unwrap();

    assert!(ring.drop_expired(99).is_empty());
    assert!(ring.holds(&first));
    assert_eq!(ring.drop_expired(100), vec![first.clone()]);
    assert!(!ring.holds(&first));
    assert!(ring.by_public_keys(&keys(&sooner)).is_none());
    assert!(ring.holds(&second));
    assert_eq!(ring.drop_expired(u64::MAX), vec![second]);
    assert!(ring.by_public_keys(&keys(&later)).is_none());
}

/// What waits for keys is tried again only when the generation changes, so it
/// changes with every change of the ring's identities or holds, and with
/// nothing else.
#[test]
fn the_generation_changes_exactly_when_the_ring_does() {
    let identity = TrusteeSecrets::generate();
    let other = TrusteeSecrets::generate();
    let first = tally_board(1);
    let second = tally_board(2);
    let mut ring = KeyRing::default();
    let mut seen = ring.generation();
    let mut changed = |ring: &KeyRing, expected: bool, step: &str| {
        let now = ring.generation();
        assert_eq!(now != seen, expected, "{step}");
        seen = now;
    };

    ring.add_fresh(identity.clone()).unwrap();
    changed(&ring, true, "a fresh identity");
    ring.add_fresh(identity.clone()).unwrap();
    changed(&ring, false, "the same fresh identity again");

    ring.hold(identity.clone(), first.clone(), 100).unwrap();
    changed(&ring, true, "a hold");
    ring.hold(identity.clone(), first.clone(), 100).unwrap();
    changed(&ring, false, "the same hold again");
    ring.hold(identity.clone(), first.clone(), 200).unwrap();
    changed(&ring, true, "a later deadline");
    ring.hold(other.clone(), first.clone(), 200).unwrap();
    changed(&ring, true, "the board held by another identity");

    ring.release(&second);
    changed(&ring, false, "releasing a board nobody holds");
    assert!(ring.drop_expired(199).is_empty());
    changed(&ring, false, "no deadline reached");
    assert_eq!(ring.drop_expired(200), vec![first.clone()]);
    changed(&ring, true, "a deadline reached");

    assert!(!ring.drop_fresh(&keys(&other)));
    changed(&ring, false, "dropping an identity that is not fresh");
    assert!(ring.drop_fresh(&keys(&identity)));
    changed(&ring, true, "dropping the fresh identity");
    assert!(!ring.drop_fresh(&keys(&identity)));
    changed(&ring, false, "dropping it twice");
}

#[test]
fn only_the_ring_of_a_keys_file_has_a_permanent_identity() {
    let identity = TrusteeSecrets::generate();
    assert!(KeyRing::permanent(identity.clone()).has_permanent());
    let mut ring = KeyRing::default();
    assert!(!ring.has_permanent());
    ring.add_fresh(identity.clone()).unwrap();
    ring.hold(identity, tally_board(1), DEADLINE).unwrap();
    assert!(!ring.has_permanent());
}

#[test]
fn the_permanent_identity_is_kept_whatever_is_dropped() {
    let identity = TrusteeSecrets::generate();
    let mut ring = KeyRing::permanent(identity.clone());
    assert!(!ring.drop_fresh(&keys(&identity)));
    assert!(ring.drop_expired(u64::MAX).is_empty());
    ring.release(&tally_board(1));
    let listing = configuration(&[&identity, &TrusteeSecrets::generate()]);
    assert_eq!(identity_of(ring.listed_in(&listing)), Some(keys(&identity)));
    assert_eq!(
        identity_of(ring.by_public_keys(&keys(&identity))),
        Some(keys(&identity))
    );
}
