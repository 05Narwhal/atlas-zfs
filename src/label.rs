// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! The vdev label: four copies of 256 KiB, two at the start of a device and two at its end. Each
//! holds the pool's description (an nvlist, 112 KiB at 16 KiB) and a ring of uberblocks (the
//! last 128 KiB). Both are checksummed against their own place on the device.

use atlas_fs_core::error::Result;
use atlas_fs_core::io::block::BlockSource;
use sha2::{Digest, Sha256};

use crate::nvlist::{self, List, Value};

pub(crate) const LABEL: u64 = 256 * 1024;
pub(crate) const PHYS_AT: u64 = 16 * 1024;
pub(crate) const PHYS_LEN: usize = 112 * 1024;
pub(crate) const RING_AT: u64 = 128 * 1024;
pub(crate) const RING_LEN: usize = 128 * 1024;
/// The checksum trailer of a self-checksummed block: a magic and four words.
pub(crate) const TRAILER: usize = 40;
pub(crate) const TRAILER_MAGIC: u64 = 0x0210_da7a_b10c_7a11;
pub(crate) const UBERBLOCK_MAGIC: u64 = 0x00ba_b10c;
/// The most devices one vdev is made of that a label describes (112 KiB cannot hold more).
const MAX_CHILDREN: usize = 1024;
/// How deep a vdev tree goes (a mirror under a raidz does not exist; a replacing disk does).
const MAX_VDEV_DEPTH: u8 = 4;

/// What the label says the pool was doing when it was last written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PoolState {
    /// In use, or not exported when its host stopped.
    Active,
    /// Exported.
    Exported,
    /// A hot spare, not part of the pool's data.
    Spare,
    /// An L2ARC cache device.
    Cache,
    /// A state this crate does not name.
    Other,
}

/// One vdev of the tree a label describes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Vdev {
    /// "disk", "file", "mirror", "raidz", "draid", "replacing", "spare", "hole", "indirect".
    pub kind: String,
    /// Its place among its siblings.
    pub id: u64,
    /// Its identifier.
    pub guid: u64,
    /// The path the pool knew a leaf by.
    pub path: Option<String>,
    /// The parity devices of a raidz or dRAID group.
    pub parity: u64,
    /// True for a separate intent log.
    pub log: bool,
    /// Its usable size in bytes, when the label says (top-level vdevs).
    pub size: u64,
    /// Its children, empty for a leaf.
    pub children: Vec<Vdev>,
}

/// The newest uberblock found: the last state of the pool written to this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Uberblock {
    /// Its transaction group.
    pub txg: u64,
    /// When it was written, in seconds since 1970.
    pub timestamp: u64,
}

/// What a device's labels say it is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Member {
    /// The pool's identifier. 0 for a spare or cache device that belongs to none.
    pub pool_guid: u64,
    /// The pool's name, empty for a spare or cache device.
    pub pool_name: String,
    /// The pool's state.
    pub state: PoolState,
    /// The transaction group of the description.
    pub txg: u64,
    /// This device's identifier.
    pub guid: u64,
    /// The identifier of the top-level vdev this device is in.
    pub top_guid: u64,
    /// How many top-level vdevs the pool has.
    pub vdev_children: u64,
    /// The places among them that hold nothing (removed log devices).
    pub holes: Vec<u64>,
    /// The top-level vdev this device is in.
    pub tree: Option<Vdev>,
    /// Whether a data vdev was ever removed from the pool: the labels do not say which.
    pub removal: bool,
    /// The host that used the pool last.
    pub hostname: Option<String>,
    /// The newest uberblock with a good checksum, if any.
    pub uberblock: Option<Uberblock>,
    /// How many of the four labels did not hold up.
    pub damaged_labels: u8,
    /// Whether a label at the end of the device holds. A pool's device has all four; one made
    /// into something else since, at another size, keeps only the two at the start.
    pub end_labels: bool,
}

/// Whether the block `bytes`, read at `offset` of the device, matches its checksum trailer: the
/// SHA-256 of the block with the offset standing where the checksum is stored, in the byte order
/// of whoever wrote it.
pub(crate) fn checksum_ok(bytes: &mut [u8], offset: u64) -> bool {
    let Some(at) = bytes.len().checked_sub(TRAILER) else {
        return false;
    };
    let mut trailer = [0u8; TRAILER];
    let Some(tail) = bytes.get(at..) else {
        return false;
    };
    trailer.copy_from_slice(tail);
    let Some((magic, stored)) = trailer.split_first_chunk::<8>() else {
        return false;
    };
    let big = match *magic {
        m if m == TRAILER_MAGIC.to_be_bytes() => true,
        m if m == TRAILER_MAGIC.to_le_bytes() => false,
        _ => return false,
    };
    let word = |v: u64| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let Some(verifier) = at.checked_add(8).and_then(|from| bytes.get_mut(from..)) else {
        return false;
    };
    for (slot, value) in verifier
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip([offset, 0, 0, 0])
    {
        slot.copy_from_slice(&word(value));
    }
    let digest = Sha256::digest(&*bytes);
    let good = digest
        .as_chunks::<8>()
        .0
        .iter()
        .zip(stored.as_chunks::<8>().0)
        .all(|(d, s)| word(u64::from_be_bytes(*d)) == *s);
    if let Some(tail) = bytes.get_mut(at..) {
        tail.copy_from_slice(&trailer);
    }
    good
}

/// Where the four labels of a device of `len` bytes lie. `None` when it is too small for them.
pub(crate) fn label_offsets(len: u64) -> Option<[u64; 4]> {
    let end = len.checked_div(LABEL)?.checked_mul(LABEL)?;
    let back = end.checked_sub(LABEL.checked_mul(2)?)?;
    (back >= LABEL.checked_mul(2)?).then_some([0, LABEL, back, back.saturating_add(LABEL)])
}

/// The description block of the label at `at`, when it is there and holds up.
fn description(source: &dyn BlockSource, at: u64) -> Result<Option<Option<List>>> {
    let phys = at.saturating_add(PHYS_AT);
    // Two small reads decide on a disk that has nothing to do with ZFS.
    let mut head = [0u8; 4];
    source.read_at(phys, &mut head)?;
    let mut magic = [0u8; 8];
    source.read_at(phys.saturating_add((PHYS_LEN - TRAILER) as u64), &mut magic)?;
    if head.first() != Some(&1)
        || (magic != TRAILER_MAGIC.to_le_bytes() && magic != TRAILER_MAGIC.to_be_bytes())
    {
        return Ok(None);
    }
    let mut block = vec![0u8; PHYS_LEN];
    source.read_at(phys, &mut block)?;
    Ok(Some(if checksum_ok(&mut block, phys) {
        nvlist::parse(&block)
    } else {
        None
    }))
}

/// The newest good uberblock of the ring of the label at `at`. Slots are as large as the pool's
/// sectors, at least 1 KiB and at most 8 KiB.
fn newest_uberblock(source: &dyn BlockSource, at: u64, ashift: u64) -> Result<Option<Uberblock>> {
    let slot = 1usize << ashift.clamp(10, 13);
    let start = at.saturating_add(RING_AT);
    let mut ring = vec![0u8; RING_LEN];
    source.read_at(start, &mut ring)?;
    let mut newest: Option<Uberblock> = None;
    for (index, block) in ring.chunks_exact_mut(slot).enumerate() {
        let big = match block.first_chunk::<8>() {
            Some(m) if *m == UBERBLOCK_MAGIC.to_be_bytes() => true,
            Some(m) if *m == UBERBLOCK_MAGIC.to_le_bytes() => false,
            _ => continue,
        };
        let word = |n: usize| {
            let bytes: Option<[u8; 8]> = block
                .get(n.saturating_mul(8)..)
                .and_then(|b| b.first_chunk().copied());
            bytes.map(|b| {
                if big {
                    u64::from_be_bytes(b)
                } else {
                    u64::from_le_bytes(b)
                }
            })
        };
        // magic, version, txg, guid sum, timestamp.
        let (Some(txg), Some(timestamp)) = (word(2), word(4)) else {
            continue;
        };
        let found = Uberblock { txg, timestamp };
        if newest.is_some_and(|have| (have.txg, have.timestamp) >= (txg, timestamp)) {
            continue;
        }
        let offset = start.saturating_add((index as u64).saturating_mul(slot as u64));
        if checksum_ok(block, offset) {
            newest = Some(found);
        }
    }
    Ok(newest)
}

fn vdev(list: &List, depth: u8) -> Option<Vdev> {
    if depth > MAX_VDEV_DEPTH {
        return None;
    }
    let children = match list.get("children") {
        Some(Value::Lists(lists)) if lists.len() <= MAX_CHILDREN => lists
            .iter()
            .map(|child| vdev(child, depth.saturating_add(1)))
            .collect::<Option<_>>()?,
        Some(_) => return None,
        None => Vec::new(),
    };
    Some(Vdev {
        kind: list.text("type")?.to_owned(),
        id: list.number("id").unwrap_or(0),
        guid: list.number("guid")?,
        path: list.text("path").map(str::to_owned),
        parity: list.number("nparity").unwrap_or(0),
        log: list.number("is_log").unwrap_or(0) != 0,
        size: list.number("asize").unwrap_or(0),
        children,
    })
}

/// The member a description makes, or `None` for one that describes none: a destroyed pool, or
/// a list that is not a label's.
fn member(list: &List) -> Option<Member> {
    let state = match list.number("state")? {
        0 => PoolState::Active,
        1 => PoolState::Exported,
        // Destroyed: `zpool import` does not offer it either.
        2 => return None,
        3 => PoolState::Spare,
        4 => PoolState::Cache,
        _ => PoolState::Other,
    };
    let guid = list.number("guid")?;
    let loose = matches!(state, PoolState::Spare | PoolState::Cache);
    let tree = match list.get("vdev_tree") {
        Some(Value::List(tree)) => Some(vdev(tree, 0)?),
        _ => None,
    };
    // Transaction group 0 is a device that was taken out of the pool (or never got into it).
    let out = list.number("txg").unwrap_or(0) == 0;
    if !loose && (out || tree.is_none() || list.number("pool_guid").is_none()) {
        return None;
    }
    Some(Member {
        pool_guid: list.number("pool_guid").unwrap_or(0),
        pool_name: list.text("name").unwrap_or("").to_owned(),
        state,
        txg: list.number("txg").unwrap_or(0),
        guid,
        top_guid: list.number("top_guid").unwrap_or(guid),
        vdev_children: list.number("vdev_children").unwrap_or(1),
        holes: match list.get("hole_array") {
            Some(Value::Numbers(holes)) => holes.clone(),
            _ => Vec::new(),
        },
        tree,
        removal: match list.get("features_for_read") {
            Some(Value::List(features)) => features.get("com.delphix:device_removal").is_some(),
            _ => false,
        },
        hostname: list.text("hostname").map(str::to_owned),
        uberblock: None,
        damaged_labels: 0,
        end_labels: false,
    })
}

/// The member `source` is, if it carries a label that holds up. An error only when reading fails.
/// When the labels disagree, the pool is the one of the first good label and the newest
/// description of that pool wins.
pub fn probe(source: &dyn BlockSource) -> Result<Option<Member>> {
    let Some(offsets) = label_offsets(source.len()) else {
        return Ok(None);
    };
    let mut best: Option<(Member, List)> = None;
    let mut good: Vec<u64> = Vec::new();
    for at in offsets {
        let Some(Some(list)) = description(source, at)? else {
            continue;
        };
        let Some(found) = member(&list) else { continue };
        match &best {
            Some((have, _)) if have.pool_guid != found.pool_guid => continue,
            Some((have, _)) if have.txg >= found.txg => {}
            _ => best = Some((found, list)),
        }
        good.push(at);
    }
    let Some((mut found, list)) = best else {
        return Ok(None);
    };
    let ashift = match list.get("vdev_tree") {
        Some(Value::List(tree)) => tree.number("ashift").unwrap_or(9),
        _ => 9,
    };
    for &at in &good {
        let ring = newest_uberblock(source, at, ashift)?;
        let better = ring.is_some_and(|new| {
            found
                .uberblock
                .is_none_or(|have| (new.txg, new.timestamp) > (have.txg, have.timestamp))
        });
        if better {
            found.uberblock = ring;
        }
    }
    found.damaged_labels = u8::try_from(4usize.saturating_sub(good.len())).unwrap_or(4);
    found.end_labels = good.iter().any(|&at| at > LABEL);
    Ok(Some(found))
}
