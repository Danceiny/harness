//! Executable specification only. Abstract units, serialized ledger transitions,
//! exact byte strings in place of digests. No filesystem writes or production locks.
#[path = "../../rust/src/disk_budget.rs"]
mod disk_budget;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Pool {
    free: u64,
    reserved: u64,
    low: u64,
    high: u64,
    pressure: bool,
}

fn admit(pools: &mut [Pool], requests: &[u64]) -> bool {
    if pools.is_empty() || pools.len() != requests.len() {
        return false;
    }
    let mut allowed = true;
    for (p, &b) in pools.iter_mut().zip(requests) {
        let resume = if p.pressure { p.high } else { 0 };
        let needed = p
            .low
            .checked_add(b)
            .and_then(|n| n.max(resume).checked_add(p.reserved));
        if p.high <= p.low || !needed.is_some_and(|n| n <= p.free) {
            p.pressure = true;
            allowed = false;
        }
    }
    if allowed {
        for (p, &b) in pools.iter_mut().zip(requests) {
            p.reserved += b;
            p.pressure = false;
        }
    }
    allowed
}

fn pool(free: u64) -> Pool {
    let (low, high) = disk_budget::watermarks(100, Some(2), Some(5)).unwrap();
    Pool {
        free,
        reserved: 0,
        low,
        high,
        pressure: false,
    }
}

#[test]
fn last_grant_and_pressure_latch() {
    let mut p = [pool(10)];
    assert!(admit(&mut p, &[4]));
    assert!(!admit(&mut p, &[4]));
    assert_eq!(p[0].reserved, 4);
    p[0].reserved = 0;
    let resume = p[0].high;
    for free in [resume - 2, resume - 1, resume] {
        p[0].free = free;
        assert_eq!(admit(&mut p, &[4]), free == resume);
    }
}

#[test]
fn same_free_space_changes_decision_after_a_burst() {
    let mut p = [pool(10)];
    let (low, high) = disk_budget::watermarks(100, Some(8), Some(2)).unwrap();
    p[0].low = low;
    p[0].high = high;
    assert!(!admit(&mut p, &[4]));
    assert_eq!(p[0].reserved, 0);
}

#[test]
fn second_pool_veto_never_leaks_a_grant() {
    let mut p = [pool(100), pool(4)];
    assert!(!admit(&mut p, &[8, 2]));
    assert_eq!([p[0].reserved, p[1].reserved], [0, 0]);
    assert!(p[1].pressure);
    assert!(!admit(&mut p, &[1]));
    assert!(!admit(&mut p, &[u64::MAX, 1]));
}

#[test]
fn exhaustive_serial_orders_respect_floor() {
    for free in 0..=40 {
        for a in 1..=16 {
            for b in 1..=16 {
                for order in [[a, b], [b, a]] {
                    let mut p = [pool(free)];
                    for request in order {
                        let before = p[0].reserved;
                        if admit(&mut p, &[request]) {
                            assert_eq!(p[0].reserved, before + request);
                            assert!(p[0].reserved + p[0].low <= free);
                        } else {
                            assert_eq!(before, p[0].reserved);
                        }
                    }
                }
            }
        }
    }
}

type Block = Vec<u8>;
type Manifest = Vec<Block>;
type Store = BTreeMap<Block, Block>;

fn publish(store: &mut Store, bytes: &[u8]) -> Manifest {
    bytes
        .chunks(4)
        .map(|chunk| {
            store.insert(chunk.to_vec(), chunk.to_vec());
            chunk.to_vec()
        })
        .collect()
}

fn restore(store: &Store, manifest: &Manifest) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for key in manifest {
        let block = store.get(key)?;
        if block != key {
            return None;
        }
        bytes.extend(block);
    }
    Some(bytes)
}

fn mark(roots: &[Option<&Manifest>]) -> Option<BTreeSet<Block>> {
    let mut live = BTreeSet::new();
    for root in roots {
        live.extend((*root)?.iter().cloned());
    }
    Some(live)
}

#[test]
fn surviving_manifest_needs_no_ancestor() {
    let mut objects = Store::new();
    let old = publish(&mut objects, b"aaaabbbbcccc");
    let new = publish(&mut objects, b"aaaaxxxxcccc");
    assert_eq!(objects.len(), 4);
    assert!(mark(&[Some(&new), None]).is_none());
    assert_eq!(mark(&[Some(&old), Some(&new)]).unwrap().len(), 4);
    drop(old);
    let live = mark(&[Some(&new)]).unwrap();
    objects.retain(|k, _| live.contains(k));
    assert_eq!(objects.len(), 3);
    assert_eq!(restore(&objects, &new).unwrap(), b"aaaaxxxxcccc");
    objects.insert(new[1].clone(), b"bad!".to_vec());
    assert!(restore(&objects, &new).is_none());
    objects.remove(&new[1]);
    assert!(restore(&objects, &new).is_none());
}

#[test]
fn insertion_can_destroy_fixed_boundary_reuse() {
    let mut objects = Store::new();
    publish(&mut objects, b"abcdefghijkl");
    publish(&mut objects, b"!abcdefghijkl");
    assert_eq!(objects.len(), 7);
}
