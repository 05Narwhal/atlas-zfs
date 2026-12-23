// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.
//! What this crate can do, as data (Y5 A1). The README table is generated from it;
//! `tests/capabilities.rs` fails when the two drift apart.

use atlas_fs_core::capability::{Capabilities, Cell, Feature as F, Kind, Level as L};

const ZFS_READ: &[Cell] = &[
    Cell::new(F::MultiDevice, L::GeneratedImages)
        .proof("test:pools_say_what_zdb_and_zpool_import_say")
        .note("pool discovery only: name, GUID, state, the vdev tree (disk, mirror, raidz, dRAID, log) and the devices that are missing, from pools made by OpenZFS 2.4; datasets and files are not read"),
    Cell::new(F::Check, L::GeneratedImages)
        .proof("test:labels_that_do_not_hold_up_are_not_believed")
        .note("the SHA-256 checksum of each label and uberblock"),
];

/// What this crate reads and writes, per feature, and how each is known.
pub const CAPABILITIES: &[Capabilities] =
    &[
        Capabilities::new("zfs-pool", "ZFS pools", Kind::Layer, ZFS_READ, &[])
            .crate_name("atlas-zfs"),
    ];
