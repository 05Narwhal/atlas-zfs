// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (C) 2026 Julian A. Loy.
//! Pools made by OpenZFS, against what `zdb -l` and `zpool import -d` said about them. Set
//! `DISK_ATLAS_ZFS_FIXTURES` to the directory the fixture script wrote; without it the test does
//! nothing.

use std::path::{Path, PathBuf};

use atlas_fs_core::io::file::FileSource;
use atlas_zfs::{Health, Member, assemble, probe};

/// The first value `zdb -l` prints for `key` at `indent` spaces.
fn zdb(text: &str, indent: usize, key: &str) -> Option<String> {
    let start = format!("{}{key}: ", " ".repeat(indent));
    text.lines()
        .find_map(|line| line.strip_prefix(&start))
        .map(|value| value.trim().trim_matches('\'').to_owned())
}

/// The state `zpool import` gives the pool.
fn import_state(text: &str) -> Option<Health> {
    let state = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("state: "))?;
    Some(match state {
        "ONLINE" => Health::Complete,
        "DEGRADED" => Health::Degraded,
        _ => Health::Unavailable,
    })
}

fn open(path: &Path) -> Option<Member> {
    probe(&FileSource::open(path).unwrap()).unwrap()
}

#[test]
fn pools_say_what_zdb_and_zpool_import_say() {
    let Some(dir) = std::env::var_os("DISK_ATLAS_ZFS_FIXTURES").map(PathBuf::from) else {
        return;
    };
    let mut pools = 0;
    let mut alone = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let Some(case) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix("-1.img"))
            // The whole disk has its pool in a partition; the callers' tests read that.
            .filter(|case| *case != "wholedisk")
        else {
            continue;
        };
        let images: Vec<PathBuf> = (1..)
            .map(|i| dir.join(format!("{case}-{i}.img")))
            .take_while(|p| p.exists())
            .collect();
        let members: Vec<Member> = images
            .iter()
            // A device removed from its pool says so with transaction group 0.
            .filter_map(|p| {
                let text = std::fs::read_to_string(p.with_extension("zdb.txt")).unwrap();
                let found = open(p);
                let out = zdb(&text, 4, "txg").as_deref() == Some("0");
                assert_eq!(found.is_none(), out, "{p:?}");
                found
            })
            .collect();
        for member in &members {
            let image = images
                .iter()
                .find(|p| {
                    let text = std::fs::read_to_string(p.with_extension("zdb.txt")).unwrap();
                    zdb(&text, 4, "guid") == Some(member.guid.to_string())
                })
                .unwrap();
            let text = std::fs::read_to_string(image.with_extension("zdb.txt")).unwrap();
            let want = |indent, key| zdb(&text, indent, key);
            assert_eq!(member.damaged_labels, 0, "{image:?}");
            // A spare has no history of the pool.
            assert!(
                member.tree.is_none() || member.uberblock.is_some(),
                "{image:?}"
            );
            assert_eq!(want(4, "guid"), Some(member.guid.to_string()), "{image:?}");
            let Some(name) = want(4, "name") else {
                continue; // A spare or cache device.
            };
            assert_eq!(name, member.pool_name, "{image:?}");
            assert_eq!(want(4, "pool_guid"), Some(member.pool_guid.to_string()));
            assert_eq!(want(4, "txg"), Some(member.txg.to_string()));
            assert_eq!(want(4, "top_guid"), Some(member.top_guid.to_string()));
            assert_eq!(
                want(4, "vdev_children"),
                Some(member.vdev_children.to_string())
            );
            let tree = member.tree.as_ref().unwrap();
            assert_eq!(want(8, "type"), Some(tree.kind.clone()), "{image:?}");
            assert_eq!(want(8, "id"), Some(tree.id.to_string()), "{image:?}");
        }

        let report = |name: String| std::fs::read_to_string(dir.join(name)).unwrap();
        let all: Vec<&Member> = members.iter().collect();
        let pool = assemble(&all).unwrap();
        let import = report(format!("{case}.import.txt"));
        assert_eq!(Some(pool.health), import_state(&import), "{case}");
        assert!(import.contains(&format!("id: {}", pool.guid)), "{case}");
        for vdev in &pool.vdevs {
            if vdev.kind == "mirror" || vdev.kind == "raidz" {
                assert!(import.contains(&vdev.name), "{case}: {}", vdev.name);
            }
        }
        pools += 1;

        for (index, member) in members.iter().enumerate() {
            let image = images
                .iter()
                .find(|p| open(p).as_ref() == Some(member))
                .unwrap();
            let without = report(format!(
                "{}.without.txt",
                image.file_stem().unwrap().to_str().unwrap()
            ));
            let rest: Vec<&Member> = members
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, m)| m)
                .collect();
            match (assemble(&rest), import_state(&without)) {
                (Ok(pool), Some(theirs)) => assert_eq!(pool.health, theirs, "{image:?}"),
                // Nothing left that holds data: neither sees a pool to import.
                (ours, theirs) => assert!(
                    ours.map_or(true, |p| p.health == Health::Unavailable)
                        && theirs.is_none_or(|h| h == Health::Unavailable),
                    "{image:?}: {without}"
                ),
            }
            alone += 1;
        }
    }
    assert!(pools >= 10, "{pools} pools in {dir:?}");
    assert!(alone >= 20, "{alone}");
}
