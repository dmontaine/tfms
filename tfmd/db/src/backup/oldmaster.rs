// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! The master key an OLDER backup was made under, found through its lock (`cleanroom/shared/recovery-k2-names.md` K19 / K21).
//!
//! A routine rotation keeps the recovery kit: every backup, old and new, carries a lock that the SAME recovery secret opens
//! (the stored K).  So a backup made before the rotation is not `needs kit`: its own lock, opened with the K this installation
//! keeps, gives the master key it was sealed under, and the backup is read with that.  A backup whose kit this installation
//! no longer holds (a `--new-kit` removed the secret) is `needs kit N`.
//!
//! The K of the kit in use is registered by the system database's owner (`register`), and forgotten when a new kit replaces it
//! (`forget`).  Nothing here is stored; the list is memory of this process.

use super::manifest::Manifest;
use crypto::SecretKey;
use std::sync::Mutex;

static KS: Mutex<Vec<(String, SecretKey)>> = Mutex::new(Vec::new());

/// Remembers the K of kit `kit_id` for this process.
pub fn register(kit_id: &str, k: &SecretKey) {
    let mut v = KS.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|(i, _)| !i.eq_ignore_ascii_case(kit_id));
    v.push((kit_id.to_ascii_uppercase(), k.clone()));
}

/// Forgets the K of kit `kit_id` (a new kit replaced it).
pub fn forget(kit_id: &str) {
    KS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(i, _)| !i.eq_ignore_ascii_case(kit_id));
}

fn id_of(master: &SecretKey) -> String {
    crate::keyfile::fingerprint_text(&crate::keyfile::fingerprint(master))
}

/// The master key a backup's key file is sealed under: `current` when the manifest names it, else the key the backup's own lock
/// gives under a registered K (whose fingerprint must be the manifest's); None when the kit that made it is not held (`needs kit N`).
pub fn master_of(man: &Manifest, current: &SecretKey) -> Option<SecretKey> {
    master_from(&man.master_id, man.recovery.as_ref(), current)
}

/// As `master_of`, from the two members of a manifest it reads.
pub fn master_from(master_id: &str, recovery: Option<&crate::recovery::Member>, current: &SecretKey) -> Option<SecretKey> {
    if master_id == id_of(current) {
        return Some(current.clone());
    }
    let member = recovery?;
    let k = KS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(i, _)| i.eq_ignore_ascii_case(&member.kit_id)).map(|(_, k)| k.clone())?;
    let master = crate::recovery::open_lock(&member.lock, &k).ok()?;
    (id_of(&master) == master_id).then_some(master)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backups_lock_gives_its_master_under_the_registered_k_and_not_without_it() {
        let (k, old, new) = (SecretKey::generate(), SecretKey::generate(), SecretKey::generate());
        let params = crate::recovery::Params { salt: [9; 16], ops: 3, memory: 67_108_864 };
        let lock = crate::recovery::make_lock(&k, &params, 1, &old, 1);
        let member = crate::recovery::Member::of_lock(&lock).expect("a member");
        let (mid, rec) = (id_of(&old), Some(member.clone()));
        assert!(master_from(&mid, rec.as_ref(), &new).is_none(), "no K is registered: the backup needs its kit");
        register(&member.kit_id, &k);
        let got = master_from(&mid, rec.as_ref(), &new).expect("opened through the lock");
        assert!(crypto::ct_eq(got.as_bytes(), old.as_bytes()));
        assert!(crypto::ct_eq(master_from(&id_of(&new), rec.as_ref(), &new).expect("current").as_bytes(), new.as_bytes()));
        assert!(master_from("00000000", rec.as_ref(), &new).is_none(), "a lock that opens to another fingerprint than the manifest's is refused");
        forget(&member.kit_id);
    }
}
