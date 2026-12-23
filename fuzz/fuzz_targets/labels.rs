// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.
//! Arbitrary bytes as the description block and the uberblock ring of a device's labels, sealed
//! with good checksums so they reach the parsers, and as a raw device. Probe, then assemble.
#![no_main]

use atlas_fs_core::io::block::MemSource;
use atlas_zfs::testing::seal;
use libfuzzer_sys::fuzz_target;

const LEN: usize = 1024 * 1024;

fuzz_target!(|data: &[u8]| {
    let mut members = Vec::new();
    for chunk in [data, data.get(data.len() / 2..).unwrap_or(&[])] {
        let mut image = vec![0u8; LEN];
        let (description, ring) = chunk.split_at(chunk.len() - chunk.len() / 4);
        for at in [0usize, 256 * 1024] {
            let phys = at + 16 * 1024;
            let block = &mut image[phys..phys + 112 * 1024];
            let n = description.len().min(64 * 1024);
            block[..n].copy_from_slice(&description[..n]);
            seal(block, phys as u64);
            let start = at + 128 * 1024;
            let slot = &mut image[start..start + 4096];
            slot[..8].copy_from_slice(&0x00ba_b10c_u64.to_le_bytes());
            let n = ring.len().min(4096 - 48);
            slot[8..8 + n].copy_from_slice(&ring[..n]);
            seal(slot, start as u64);
        }
        if let Ok(Some(member)) = atlas_zfs::probe(&MemSource::new(image)) {
            members.push(member);
        }
    }
    let _ = atlas_zfs::assemble(&members.iter().collect::<Vec<_>>());
    let _ = atlas_zfs::probe(&MemSource::new(data.to_vec()));
});
