# atlas-zfs

Finding ZFS pools, in safe Rust, on any
[`atlas-fs-core`](https://github.com/05Narwhal/atlas-fs-core) block source: a whole disk, a
partition, or an image of either. **Pool and vdev discovery only: datasets and files are not
read, and nothing is written.**

- `probe` reads the four vdev labels of a device and describes it: pool name and GUID, state,
  the vdev tree, the newest uberblock. Only a label whose checksum holds counts.
- `assemble` puts the members of one pool together: each top-level vdev, its devices, which of
  them are missing, and whether the pool is complete, degraded or unavailable.

A device that was a member once keeps its labels when something else is made on it (ZFS leaves
the first 8 KiB alone and other formatters may leave the rest), so a caller that also knows
filesystems has to decide which of the two it believes.

The layout follows Sun's "ZFS On-Disk Specification" and was checked against pools made by
OpenZFS 2.4 and against what `zdb -l` and `zpool import -d` say about them. No OpenZFS source was
read.

## Quick start

Give it every disk you have, as `atlas-fs-core` block sources.

```rust,no_run
use std::collections::BTreeMap;
use std::sync::Arc;

use atlas_fs_core::io::block::BlockSource;

fn pools(disks: Vec<Arc<dyn BlockSource>>) -> atlas_fs_core::error::Result<()> {
    let mut groups = BTreeMap::new();
    for disk in disks {
        if let Some(member) = atlas_zfs::probe(disk.as_ref())? {
            groups.entry(member.pool_guid).or_insert_with(Vec::new).push((member, disk));
        }
    }
    for members in groups.values() {
        let found: Vec<_> = members.iter().map(|(member, _)| member).collect();
        let pool = atlas_zfs::assemble(&found)?;
        println!("{}: {:?}, {} of {} devices", pool.name, pool.health, pool.present, pool.devices);
    }
    Ok(())
}
```

## Capabilities

<!-- capabilities:zfs-pool -->
**ZFS pools** (layer)

| Feature | Read | Write |
|---|---|---|
| Multi-device | generated images (`test:pools_say_what_zdb_and_zpool_import_say`): pool discovery only: name, GUID, state, the vdev tree (disk, mirror, raidz, dRAID, log) and the devices that are missing, from pools made by OpenZFS 2.4; datasets and files are not read | - |
| Check | generated images (`test:labels_that_do_not_hold_up_are_not_believed`): the SHA-256 checksum of each label and uberblock | - |
<!-- /capabilities:zfs-pool -->

## Licence

MIT OR Apache-2.0, at your option.
