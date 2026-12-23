// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! Device images with vdev labels built by hand, for tests here and in callers. A test can only
//! be as right as this and the reader agree; the reader is checked against real pools apart
//! from it.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    clippy::unwrap_used
)]

use sha2::{Digest, Sha256};

use crate::label::{
    LABEL, PHYS_AT, PHYS_LEN, RING_AT, TRAILER, TRAILER_MAGIC, UBERBLOCK_MAGIC, label_offsets,
};

/// A value of a hand-built list.
#[derive(Debug, Clone)]
pub enum Value {
    /// A uint64.
    Number(u64),
    /// A string.
    Text(String),
    /// A list in the list.
    List(Vec<(String, Value)>),
    /// An array of lists.
    Lists(Vec<Vec<(String, Value)>>),
}

fn word(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn text(out: &mut Vec<u8>, s: &str) {
    word(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
    out.resize(out.len() + (s.len().wrapping_neg() & 3), 0);
}

fn list(out: &mut Vec<u8>, pairs: &[(String, Value)]) {
    word(out, 0);
    word(out, 1);
    for (name, value) in pairs {
        let mut body = Vec::new();
        text(&mut body, name);
        match value {
            Value::Number(n) => {
                word(&mut body, 8);
                word(&mut body, 1);
                body.extend_from_slice(&n.to_be_bytes());
            }
            Value::Text(s) => {
                word(&mut body, 9);
                word(&mut body, 1);
                text(&mut body, s);
            }
            Value::List(inner) => {
                word(&mut body, 19);
                word(&mut body, 1);
                list(&mut body, inner);
            }
            Value::Lists(all) => {
                word(&mut body, 20);
                word(&mut body, all.len() as u32);
                for inner in all {
                    list(&mut body, inner);
                }
            }
        }
        word(out, body.len() as u32 + 8);
        word(out, body.len() as u32 + 8);
        out.extend_from_slice(&body);
    }
    word(out, 0);
    word(out, 0);
}

fn pair(name: &str, value: Value) -> (String, Value) {
    (name.to_owned(), value)
}

/// A vdev of a hand-built tree: a disk when it has no children.
#[derive(Debug, Clone)]
pub struct Tree {
    /// "disk", "mirror", "raidz" and the like.
    pub kind: String,
    /// Its place among its siblings.
    pub id: u64,
    /// Its identifier.
    pub guid: u64,
    /// Parity devices.
    pub parity: u64,
    /// A separate intent log.
    pub log: bool,
    /// Its children.
    pub children: Vec<Tree>,
}

/// A disk.
#[must_use]
pub fn disk(id: u64, guid: u64) -> Tree {
    Tree {
        kind: "disk".into(),
        id,
        guid,
        parity: 0,
        log: false,
        children: Vec::new(),
    }
}

/// A group of disks: a mirror, or raidz with its parity.
#[must_use]
pub fn group(kind: &str, parity: u64, id: u64, guid: u64, children: &[u64]) -> Tree {
    Tree {
        kind: kind.into(),
        parity,
        children: (0..).zip(children).map(|(i, g)| disk(i, *g)).collect(),
        ..disk(id, guid)
    }
}

fn tree_list(tree: &Tree) -> Vec<(String, Value)> {
    let mut out = vec![
        pair("type", Value::Text(tree.kind.clone())),
        pair("id", Value::Number(tree.id)),
        pair("guid", Value::Number(tree.guid)),
    ];
    if tree.children.is_empty() {
        out.push(pair("path", Value::Text(format!("/dev/disk{}", tree.guid))));
    } else {
        out.push(pair(
            "children",
            Value::Lists(tree.children.iter().map(tree_list).collect()),
        ));
    }
    if tree.parity != 0 {
        out.push(pair("nparity", Value::Number(tree.parity)));
    }
    out.push(pair("is_log", Value::Number(u64::from(tree.log))));
    out.push(pair("ashift", Value::Number(12)));
    out.push(pair("asize", Value::Number(1 << 24)));
    out
}

/// What one device's labels say.
#[derive(Debug, Clone)]
pub struct Device {
    /// The pool's identifier.
    pub pool_guid: u64,
    /// The pool's name.
    pub name: String,
    /// 0 active, 1 exported, 2 destroyed.
    pub state: u64,
    /// The transaction group.
    pub txg: u64,
    /// This device's identifier.
    pub guid: u64,
    /// How many top-level vdevs the pool has.
    pub vdev_children: u64,
    /// The top-level vdev it is in.
    pub tree: Tree,
}

impl Device {
    /// A device of the pool "tank" in the vdev `tree`.
    #[must_use]
    pub fn new(guid: u64, vdev_children: u64, tree: Tree) -> Self {
        Self {
            pool_guid: 7,
            name: "tank".into(),
            state: 0,
            txg: 20,
            guid,
            vdev_children,
            tree,
        }
    }

    /// The description block, unsealed.
    #[must_use]
    pub fn description(&self) -> Vec<u8> {
        let pairs = [
            pair("version", Value::Number(5000)),
            pair("name", Value::Text(self.name.clone())),
            pair("state", Value::Number(self.state)),
            pair("txg", Value::Number(self.txg)),
            pair("pool_guid", Value::Number(self.pool_guid)),
            pair("hostname", Value::Text("host".into())),
            pair("top_guid", Value::Number(self.tree.guid)),
            pair("guid", Value::Number(self.guid)),
            pair("vdev_children", Value::Number(self.vdev_children)),
            pair("vdev_tree", Value::List(tree_list(&self.tree))),
        ];
        let mut out = vec![1, 1, 0, 0];
        list(&mut out, &pairs);
        out
    }

    /// A device of `len` bytes with its four labels, each with one uberblock.
    #[must_use]
    pub fn image(&self, len: usize) -> Vec<u8> {
        let mut image = vec![0u8; len];
        let description = self.description();
        for at in label_offsets(len as u64).unwrap() {
            assert!(at + LABEL <= len as u64);
            let phys = (at + PHYS_AT) as usize;
            let block = &mut image[phys..phys + PHYS_LEN];
            block[..description.len()].copy_from_slice(&description);
            seal(block, phys as u64);
            let ring = (at + RING_AT) as usize;
            let slot = &mut image[ring..ring + 4096];
            for (i, v) in [UBERBLOCK_MAGIC, 5000, self.txg, 0, 1_700_000_000]
                .iter()
                .enumerate()
            {
                slot[i * 8..i * 8 + 8].copy_from_slice(&v.to_le_bytes());
            }
            seal(slot, ring as u64);
        }
        image
    }
}

/// Writes the little-endian checksum trailer of a block that lies at `offset` of its device.
pub fn seal(block: &mut [u8], offset: u64) {
    let at = block.len() - TRAILER;
    block[at..at + 8].copy_from_slice(&TRAILER_MAGIC.to_le_bytes());
    for (i, v) in [offset, 0, 0, 0].iter().enumerate() {
        block[at + 8 + i * 8..at + 16 + i * 8].copy_from_slice(&v.to_le_bytes());
    }
    let digest = Sha256::digest(&*block);
    for (i, chunk) in digest.as_chunks::<8>().0.iter().enumerate() {
        let v = u64::from_be_bytes(*chunk);
        block[at + 8 + i * 8..at + 16 + i * 8].copy_from_slice(&v.to_le_bytes());
    }
}
