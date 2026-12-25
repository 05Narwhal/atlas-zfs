## Finding pool members

[`probe`] looks at one device, partition or image and says whether it belongs to a ZFS pool. `Ok(None)` means it does not. An error means only that reading failed.

```rust,no_run
use std::path::Path;

use atlas_fs_core::io::file::FileSource;

# fn main() -> Result<(), atlas_fs_core::error::Error> {
let source = FileSource::open(Path::new("disk.img"))?;
match atlas_zfs::probe(&source)? {
    Some(member) => println!(
        "{} ({:?}), device {} of pool {}",
        member.pool_name, member.state, member.guid, member.pool_guid
    ),
    None => println!("not part of a ZFS pool"),
}
# Ok(())
# }
```

A pool is often made on a partition, not on the whole disk. Probe each partition too, for example with `atlas-partition`.

### How a device is recognised

ZFS keeps **four copies of the vdev label** on each device, two at the start and two at the end. Each is 256 KiB and holds the pool's description and a ring of uberblocks. Both are checksummed with SHA-256 against their own place on the device, in either byte order.

Only a copy whose checksum holds counts. When the copies disagree, the pool is that of the first good copy, and the newest description of that pool wins.

`probe` returns `None` for:

- a source too small to hold four labels;
- a destroyed pool;
- a device that was taken out of its pool.

A device keeps its old labels when something else is made on it later. A program that also knows filesystems has to decide which of the two it believes. [`Member::end_labels`] helps: it is false when neither label at the end of the device holds.

## What a label says

A [`Member`] is what one device knows about itself and its pool.

| Field | Meaning |
|---|---|
| `pool_name`, `pool_guid` | the pool; empty and 0 for a spare or cache device |
| `state` | [`PoolState`]: active, exported, spare or cache |
| `guid`, `top_guid` | this device, and the top-level vdev it is in |
| `tree` | the top-level [`Vdev`] this device is in |
| `vdev_children`, `holes` | how many top-level vdevs the pool has, and which places are empty |
| `removal` | a data vdev was once removed from the pool |
| `txg` | the transaction group of the description |
| `uberblock` | the newest [`Uberblock`] with a good checksum |
| `damaged_labels`, `end_labels` | how many of the four copies did not hold, and whether an end copy does |
| `hostname` | the host that used the pool last |

A vdev is a tree. A leaf is a disk or a file, and a mirror, raidz or dRAID group has children.

```rust,no_run
use atlas_zfs::Vdev;

fn print_tree(vdev: &Vdev, depth: usize) {
    let path = vdev.path.as_deref().unwrap_or("");
    println!("{}{} {} {path}", "  ".repeat(depth), vdev.kind, vdev.id);
    for child in &vdev.children {
        print_tree(child, depth + 1);
    }
}
```

A label describes only the top-level vdev its own device is in. To see the whole pool, put the members together.

## Putting a pool together

[`assemble`] takes the members of one pool and describes it: every top-level vdev, its devices, and which of them are missing. Group what `probe` found by `pool_guid` first.

```rust,no_run
use atlas_zfs::Member;

fn describe(members: &[&Member]) -> atlas_fs_core::error::Result<()> {
    let pool = atlas_zfs::assemble(members)?;
    println!("{}: {:?}, {} of {} devices", pool.name, pool.health, pool.present, pool.devices);
    for vdev in &pool.vdevs {
        println!("  {} {:?} log={}", vdev.name, vdev.health, vdev.log);
        for disk in &vdev.disks {
            println!("    {:?} present={}", disk.path, disk.present);
        }
    }
    Ok(())
}
```

The newest member describes the pool. Spare and cache devices take no part. `assemble` fails when no member holds pool data, or when the members belong to different pools.

### Health

[`Health`] says what can be told from the devices at hand. It is not the state ZFS would report: a device that was faulted or taken offline counts as present.

| Vdev | Survives missing devices |
|---|---|
| single disk or file | none |
| mirror | all but one |
| raidz, dRAID | as many as its parity |

- A pool is `Complete` when every device is there, `Degraded` when some are missing and the data is all there, and `Unavailable` when too many are missing.
- A missing separate intent log only degrades the pool.
- dRAID can survive more in some layouts. The answer here is the safe one.
- A vdev that no member describes has an empty name and kind. When the pool has had a vdev removed it is marked `maybe_removed` and does not count against the pool.

## Safety and limits

**This crate finds pools. It does not read datasets or files, and it writes nothing.** Encryption, snapshots, compression and resilvering are not looked at.

- **No `unsafe`.** The crate forbids it.
- **On-disk bytes are hostile.** Every length and offset read from a label is checked before use. A damaged label is ignored, never a panic.
- **Bounds.** A vdev tree is at most four levels deep, and a pool is described with at most 1,024 top-level vdevs.
- **Tested** against pools made by OpenZFS 2.4 and what `zdb -l` and `zpool import -d` say about them. Those pools are image files, not physical disks.

The layout follows Sun's *ZFS On-Disk Specification*. No OpenZFS source was read.

The `test-util` feature adds the `testing` module, which builds labels by hand for your tests.

[`CAPABILITIES`] is the same information as data.
