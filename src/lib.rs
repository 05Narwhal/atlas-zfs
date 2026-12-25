// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.

//! ZFS pool discovery: finding the vdev labels on any
//! [`BlockSource`](atlas_fs_core::io::block::BlockSource), and putting the devices of a pool
//! together to say what the pool looks like and which of them are missing. **Datasets and files
//! are not read**, and nothing is ever written.
//!
//! The layout follows Sun's "ZFS On-Disk Specification" and was checked against pools made by
//! OpenZFS and what `zdb -l` and `zpool import -d` say about them; no OpenZFS source was read.
//!
//! - [`probe`] says whether a device or partition is part of a pool. Each device carries four
//!   copies of the label; only a copy whose checksum holds counts.
//! - [`assemble`] takes the members of one pool and describes it.
//!
//! The guide below covers each topic.
#![doc = include_str!("../docs/guide.md")]
// On-disk values are hostile: no unchecked arithmetic, casts or indexing. CI denies warnings, so
// each lint is also the clippy gate. Unit tests are exempt.
#![warn(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unimplemented,
    clippy::unreachable,
    clippy::unwrap_used
)]
#![cfg_attr(
    test,
    allow(
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unwrap_used
    )
)]

mod capabilities;
mod label;
mod nvlist;
mod pool;

/// Hand-built labels, for tests here and in callers.
#[cfg(any(test, feature = "test-util"))]
pub mod testing;

pub use capabilities::CAPABILITIES;
pub use label::{Member, PoolState, Uberblock, Vdev, probe};
pub use pool::{Health, Leaf, Pool, TopVdev, assemble};
