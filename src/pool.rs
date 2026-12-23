// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Putting the members of one pool together: the top-level vdevs, their devices and which of
//! them are not at hand.

use std::collections::HashSet;

use atlas_fs_core::error::{Error, Result};

use crate::label::{Member, PoolState, Vdev};

/// The most top-level vdevs a pool is described with.
const MAX_TOPS: u64 = 1024;

/// How a vdev or a whole pool stands, from what is at hand. It is not ZFS's own runtime state:
/// a device that was faulted or taken offline counts as present.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Health {
    /// Every device is there.
    Complete,
    /// Devices are missing and the data is still all there.
    Degraded,
    /// Too many are missing: the pool cannot be imported.
    Unavailable,
}

/// A device of a vdev.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Leaf {
    /// Its identifier.
    pub guid: u64,
    /// The path the pool knew it by.
    pub path: Option<String>,
    /// Whether it is among the members given.
    pub present: bool,
}

/// One top-level vdev.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TopVdev {
    /// Its place in the pool.
    pub id: u64,
    /// As `zpool status` names it: "mirror-0", "raidz2-1", or the path of a single disk. Empty
    /// when no device of it is at hand.
    pub name: String,
    /// "disk", "file", "mirror", "raidz", "draid" and the like. Empty when unknown.
    pub kind: String,
    /// True for a separate intent log.
    pub log: bool,
    /// Its usable size in bytes, 0 when unknown.
    pub size: u64,
    /// Its devices.
    pub disks: Vec<Leaf>,
    /// How it stands.
    pub health: Health,
    /// No device of it is here and the pool has had a vdev removed: it may be that one, and it
    /// does not count against the pool's health.
    pub maybe_removed: bool,
}

/// A pool put together from the members at hand.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Pool {
    /// The pool's name.
    pub name: String,
    /// Its identifier.
    pub guid: u64,
    /// Whether it was exported.
    pub state: PoolState,
    /// The host that used it last.
    pub hostname: Option<String>,
    /// The newest transaction group any member saw.
    pub txg: u64,
    /// How it stands.
    pub health: Health,
    /// The top-level vdevs, in order.
    pub vdevs: Vec<TopVdev>,
    /// Devices the pool has, counting one for each vdev nothing is known of.
    pub devices: u32,
    /// Devices at hand.
    pub present: u32,
}

/// The leaves under `vdev`.
fn leaves(vdev: &Vdev, present: &HashSet<u64>, out: &mut Vec<Leaf>) {
    if vdev.children.is_empty() {
        out.push(Leaf {
            guid: vdev.guid,
            path: vdev.path.clone(),
            present: present.contains(&vdev.guid),
        });
    }
    for child in &vdev.children {
        leaves(child, present, out);
    }
}

/// How `vdev` stands with the devices in `present`.
fn health(vdev: &Vdev, present: &HashSet<u64>) -> Health {
    if vdev.children.is_empty() {
        return if present.contains(&vdev.guid) {
            Health::Complete
        } else {
            Health::Unavailable
        };
    }
    let children: Vec<Health> = vdev.children.iter().map(|c| health(c, present)).collect();
    let gone = children
        .iter()
        .filter(|h| **h == Health::Unavailable)
        .count() as u64;
    let survives = match vdev.kind.as_str() {
        // dRAID tolerates more in some arrangements; saying less is the safe side.
        "raidz" | "draid" => gone <= vdev.parity,
        _ => gone < children.len() as u64,
    };
    match () {
        () if !survives => Health::Unavailable,
        () if children.iter().all(|h| *h == Health::Complete) => Health::Complete,
        () => Health::Degraded,
    }
}

fn top_name(vdev: &Vdev) -> String {
    match vdev.kind.as_str() {
        "raidz" | "draid" => format!("{}{}-{}", vdev.kind, vdev.parity, vdev.id),
        "mirror" => format!("mirror-{}", vdev.id),
        kind => vdev
            .path
            .clone()
            .unwrap_or_else(|| format!("{kind}-{}", vdev.id)),
    }
}

/// The pool `members` belong to. Those that hold its data must all carry one pool identifier;
/// spare and cache devices, which name no pool, take no part.
pub fn assemble(members: &[&Member]) -> Result<Pool> {
    let data = || {
        members
            .iter()
            .copied()
            .filter(|m| m.tree.is_some() && !matches!(m.state, PoolState::Spare | PoolState::Cache))
    };
    let Some(newest) = data().max_by_key(|m| (m.txg, m.uberblock.map(|u| u.txg))) else {
        return Err(Error::unsupported("no device that holds the pool's data"));
    };
    if data().any(|m| m.pool_guid != newest.pool_guid) {
        return Err(Error::unsupported("members of different pools"));
    }
    let present: HashSet<u64> = data().map(|m| m.guid).collect();
    let mut vdevs = Vec::new();
    let mut state = Health::Complete;
    for id in 0..newest.vdev_children.min(MAX_TOPS) {
        if newest.holes.contains(&id) {
            continue;
        }
        let found = data()
            .filter(|m| m.tree.as_ref().is_some_and(|t| t.id == id))
            .max_by_key(|m| m.txg)
            .and_then(|m| m.tree.as_ref());
        let top = match found {
            // Removed from the pool: nothing of it has to be there.
            Some(tree) if tree.kind == "hole" || tree.kind == "indirect" => continue,
            Some(tree) => {
                let mut disks = Vec::new();
                leaves(tree, &present, &mut disks);
                TopVdev {
                    id,
                    name: top_name(tree),
                    kind: tree.kind.clone(),
                    log: tree.log,
                    size: tree.size,
                    disks,
                    health: health(tree, &present),
                    maybe_removed: false,
                }
            }
            None => TopVdev {
                id,
                name: String::new(),
                kind: String::new(),
                log: false,
                size: 0,
                disks: Vec::new(),
                health: Health::Unavailable,
                maybe_removed: newest.removal,
            },
        };
        // A pool imports without its log, losing only what was not yet written out.
        state = state.max(match () {
            () if top.maybe_removed => Health::Complete,
            () if top.log => top.health.min(Health::Degraded),
            () => top.health,
        });
        vdevs.push(top);
    }
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let devices = vdevs
        .iter()
        .filter(|v| !v.maybe_removed)
        .map(|v| v.disks.len().max(1))
        .sum();
    let at_hand = vdevs
        .iter()
        .flat_map(|v| &v.disks)
        .filter(|d| d.present)
        .count();
    Ok(Pool {
        name: newest.pool_name.clone(),
        guid: newest.pool_guid,
        state: newest.state,
        hostname: newest.hostname.clone(),
        txg: data()
            .map(|m| m.uberblock.map_or(m.txg, |u| u.txg.max(m.txg)))
            .max()
            .unwrap_or(0),
        health: state,
        vdevs,
        devices: count(devices),
        present: count(at_hand),
    })
}
