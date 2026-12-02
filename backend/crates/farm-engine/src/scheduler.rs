//! Which worker owns which field (tech spec §3.2).
//!
//! Rendezvous (highest-random-weight) hashing: each field goes to the worker with the highest
//! score for that `(worker, field)` pair. When a worker joins or leaves, only the fields it wins
//! or loses move; every other field stays where it is. No database locks are involved.

use uuid::Uuid;

/// Stable 64-bit FNV-1a, so every worker computes the same owner.
fn score(worker: &str, field: Uuid) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in worker.as_bytes().iter().chain(field.as_bytes()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // Final avalanche (splitmix64) so similar worker names spread evenly.
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// The worker that owns `field`, or `None` if there are no live workers.
pub fn owner(field: Uuid, workers: &[String]) -> Option<&str> {
    workers
        .iter()
        .max_by_key(|w| score(w, field))
        .map(String::as_str)
}

/// Whether `me` owns `field` given the current live worker set.
pub fn is_mine(me: &str, field: Uuid, workers: &[String]) -> bool {
    owner(field, workers) == Some(me)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workers(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("engine-{i}")).collect()
    }

    #[test]
    fn every_field_has_exactly_one_owner() {
        let ws = workers(4);
        for _ in 0..1000 {
            let f = Uuid::new_v4();
            let owners = ws.iter().filter(|w| is_mine(w, f, &ws)).count();
            assert_eq!(owners, 1);
        }
    }

    #[test]
    fn load_is_roughly_even() {
        let ws = workers(4);
        let mut counts = [0usize; 4];
        for _ in 0..20_000 {
            let o = owner(Uuid::new_v4(), &ws).expect("has workers");
            let i = ws.iter().position(|w| w == o).expect("known worker");
            counts[i] += 1;
        }
        for c in counts {
            assert!((4_000..6_000).contains(&c), "uneven split: {counts:?}");
        }
    }

    #[test]
    fn removing_a_worker_only_moves_its_fields() {
        let before = workers(4);
        let after: Vec<String> = before
            .iter()
            .filter(|w| *w != "engine-2")
            .cloned()
            .collect();
        for _ in 0..2000 {
            let f = Uuid::new_v4();
            let old = owner(f, &before).expect("owner");
            if old != "engine-2" {
                assert_eq!(owner(f, &after), Some(old));
            }
        }
    }
}
