// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.
//! Pools put together from hand-built labels, and labels that must not be believed.

use atlas_fs_core::io::block::MemSource;
use atlas_zfs::testing::{Device, Tree, group};
use atlas_zfs::{Health, Member, assemble, probe};

const LEN: usize = 2 * 1024 * 1024;

fn member(device: &Device) -> Option<Member> {
    probe(&MemSource::new(device.image(LEN))).unwrap()
}

#[test]
fn a_raidz_and_a_mirror_say_what_is_missing() {
    let raidz = group("raidz", 1, 0, 100, &[1, 2, 3]);
    let mirror = group("mirror", 0, 1, 200, &[4, 5]);
    let device = |guid, tree: &Tree| member(&Device::new(guid, 2, tree.clone())).unwrap();
    let all = [
        device(1, &raidz),
        device(2, &raidz),
        device(3, &raidz),
        device(4, &mirror),
        device(5, &mirror),
    ];
    let pool = assemble(&all.iter().collect::<Vec<_>>()).unwrap();
    assert_eq!(
        (pool.name.as_str(), pool.guid, pool.health),
        ("tank", 7, Health::Complete)
    );
    assert_eq!((pool.devices, pool.present, pool.txg), (5, 5, 20));
    assert_eq!(pool.vdevs[0].name, "raidz1-0");
    assert_eq!(pool.vdevs[1].name, "mirror-1");

    let pool = assemble(&[&all[0], &all[1], &all[3]]).unwrap();
    assert_eq!(pool.health, Health::Degraded);
    assert_eq!(pool.present, 3);

    let pool = assemble(&[&all[0], &all[3]]).unwrap();
    assert_eq!(pool.health, Health::Unavailable);

    // Nothing of the mirror at hand: it is counted and named as unknown.
    let pool = assemble(&[&all[0], &all[1], &all[2]]).unwrap();
    assert_eq!(pool.health, Health::Unavailable);
    assert_eq!((pool.devices, pool.vdevs[1].name.as_str()), (4, ""));
}

#[test]
fn labels_that_do_not_hold_up_are_not_believed() {
    let device = Device::new(1, 1, group("mirror", 0, 0, 100, &[1, 2]));
    let good = device.image(LEN);
    assert_eq!(member(&device).unwrap().damaged_labels, 0);

    // One flipped byte in the first label: the other three still say it.
    let mut one = good.clone();
    one[16 * 1024 + 40] ^= 1;
    let found = probe(&MemSource::new(one)).unwrap().unwrap();
    assert_eq!((found.damaged_labels, found.end_labels), (1, true));

    // Only the front labels: what a smaller filesystem over an old pool leaves.
    let mut front = good.clone();
    front[LEN - 512 * 1024..].fill(0);
    let found = probe(&MemSource::new(front)).unwrap().unwrap();
    assert_eq!((found.damaged_labels, found.end_labels), (2, false));

    // All four: not a member.
    let mut all = good.clone();
    for at in [0, 256 * 1024, LEN - 512 * 1024, LEN - 256 * 1024] {
        all[at + 16 * 1024 + 40] ^= 1;
    }
    assert!(probe(&MemSource::new(all)).unwrap().is_none());

    // A label copied to where it was not written does not pass its checksum.
    let mut moved = vec![0u8; LEN];
    moved[256 * 1024..512 * 1024].copy_from_slice(&good[..256 * 1024]);
    assert!(probe(&MemSource::new(moved)).unwrap().is_none());

    let mut destroyed = device.clone();
    destroyed.state = 2;
    assert!(member(&destroyed).is_none());

    // Too short for four labels.
    assert!(probe(&MemSource::new(vec![0u8; 4096])).unwrap().is_none());
}
