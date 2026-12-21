# ryzenctl

[![CI](https://github.com/mqasimca/ryzenctl/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/mqasimca/ryzenctl/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/mqasimca/ryzenctl)](https://github.com/mqasimca/ryzenctl/releases/latest)
[![License](https://img.shields.io/github/license/mqasimca/ryzenctl)](LICENSE)
[![Asset downloads](https://img.shields.io/github/downloads/mqasimca/ryzenctl/total)](https://github.com/mqasimca/ryzenctl/releases)

Read stored firmware settings and current AMD Ryzen telemetry on Linux.
The CLI prints text, JSON or CSV. It has no tuning commands, daemon, installer or
firmware write path.

Version 0.2.0 adds [passive diagnostics](#passive-diagnostics) and
[hardware reports](#hardware-reports). See the [roadmap](ROADMAP.md) for
planned features.

## Install on x86-64 Linux

Download `ryzenctl-linux-x86_64.tar.gz` and `checksums.txt` from the same
[GitHub release](https://github.com/mqasimca/ryzenctl/releases). In a fresh
directory containing both files, run these commands.

```sh
sha256sum -c checksums.txt &&
  tar -xzf ryzenctl-linux-x86_64.tar.gz &&
  install -Dm755 ryzenctl "$HOME/.local/bin/ryzenctl"
"$HOME/.local/bin/ryzenctl" doctor
```

### Manuals and shell completions

Archives built with the new packaging workflow include section 1 manuals
and five shell completion files. These extras are absent from v0.1.0.
From the extracted directory, read a page directly or install all pages
for your user.

```sh
man -l man/man1/ryzenctl-bios-diff.1
install -Dm644 -t "$HOME/.local/share/man/man1" man/man1/*.1
man ryzenctl
man ryzenctl-profile-validate
```

For Zsh, install the completion file and add the directory to `fpath`
before your existing `compinit` call in `~/.zshrc`.

```zsh
install -Dm644 completions/_ryzenctl "$HOME/.local/share/zsh/site-functions/_ryzenctl"
```

```zsh
fpath=("$HOME/.local/share/zsh/site-functions" $fpath)
```

For Bash with bash-completion or Fish, install the matching file.

```sh
install -Dm644 completions/ryzenctl.bash "$HOME/.local/share/bash-completion/completions/ryzenctl"
install -Dm644 completions/ryzenctl.fish "$HOME/.config/fish/completions/ryzenctl.fish"
```

For PowerShell, dot-source `completions/ryzenctl.ps1` in your profile.
For Elvish, install `completions/ryzenctl.elv` in your module directory
and load it with `use ryzenctl`.

## Build from source

Use stable Rust with Cargo. Development and testing used Rust 1.100.1.

```sh
cargo build --release --locked
./target/release/ryzenctl doctor
./target/release/ryzenctl monitor
./target/release/ryzenctl bios
./target/release/ryzenctl bios curve
./target/release/ryzenctl bios memory --json
```

Run as your regular user. The firmware variables were readable without
elevation on the reference system. No BIOS export or external schema is
required for the decoder.

## Supported hardware

Run `ryzenctl bios identify` to check the detected board, BIOS version,
physical core count and layout availability without accessing EFI variables.
The generic decoder selects a layout by exact DMI board name and BIOS version.
The following combination is the only one tested on real hardware so far.

| Component | Tested value |
| --- | --- |
| Board | ASUS ROG CROSSHAIR X870E HERO |
| BIOS | 2604 |
| CPU | AMD Ryzen 9 9950X3D 16-Core Processor |

The selection uses the board and firmware version. Other systems can use
`status` with whichever Linux sensors are available.
Firmware commands reject unrecognized hardware and unexpected block sizes.
When a selector has an unknown value, the output includes its numeric code.

## Commands

| Command | Output |
| --- | --- |
| `info` | CPU identity, CPUID brand on x86-64, kernel, board and RAM |
| `doctor` | Access checks, firmware support, sensor and driver availability |
| `status` or no arguments | Linux sensors, CPU policy and X3D preference |
| `cpu` | Logical CPU load, clock samples, idle state residency and preferred ranks |
| `errors` | Current-boot kernel hardware error records and severity counts |
| `stability` | Reporting CPUs, physical cores and stored Curve Optimizer offsets |
| `stretching` | Persistent clock gap screening under existing load |
| `cores` | Per-core activity, preference, loaded clock order and MHz per watt |
| `x3d` | Shared L3 domains and optional process thread placement |
| `throttling` | Thermal counter changes, temperature and load |
| `topology` | Physical cores, SMT siblings, preferred threads and L3 sharing domains |
| `cache` | Each cache instance, line size, ways, capacity and logical CPU list |
| `memory` | SMBIOS modules, stored timings, DIMM temperatures and available memory clocks |
| `sensors` | Live hwmon readings and unavailable channels grouped by unit |
| `timings` | Stored primary, refresh, turnaround and other memory timings |
| `pbo` | Stored Precision Boost Overdrive configuration and available SMU readings |
| `fabric` | Configured memory rate, nominal clock and available live clock ratios |
| `efficiency` | Passive CPU activity and package energy over the same interval |
| `thermal` | Temperatures, fan speeds and available thermal throttle counters |
| `voltage` | Voltage and current readings from hwmon and optional SMU data |
| `power` | Package and per-core watts, hwmon power including PSU readings, optional SMU data |
| `smu` | Experimental Granite Ridge PM table metrics or a capability status |
| `monitor` | Interactive terminal dashboard or streaming status and CPU samples |
| `benchmark` | Short CPU and memory benchmarks with optional comparison |
| `completions SHELL` | Shell code for bash, zsh, fish, powershell or elvish |

### Hardware reports

```sh
./target/release/ryzenctl sensors --filter fans_rpm
./target/release/ryzenctl timings --filter stored.primary
./target/release/ryzenctl pbo --json
./target/release/ryzenctl fabric
./target/release/ryzenctl efficiency --watch 1 --count 10 --format csv
```

These commands use existing read permissions. They do not load drivers,
change CPU settings or run benchmarks.

- **Sensors.** Read hwmon temperature, fan, voltage, current and power
  inputs in °C, RPM, V, A and W. Keys include the driver and device so
  PSU and CPU readings remain distinct. A channel returning zero stays
  in its group. Unreadable inputs appear under `unavailable`.
- **Timings.** The `stored` groups come from the matching firmware profile.
  `Auto` means the firmware chooses a value. The live trained timings
  remain unavailable. Check `firmware_error` if stored fields are missing.
- **PBO.** Use `bios pbo` for just the stored selectors. The top-level
  `pbo` command also reports experimental PPT and socket watts when a
  supported SMU table is readable. Live TDC, EDC, limit values and
  utilization percentages lack verified mappings.
- **Fabric.** The nominal MCLK in MHz is half the configured DDR transfer
  rate in MT/s. This calculation cannot establish running clocks. The
  ratios use FCLK, UCLK and MCLK from one supported SMU sample. An
  unavailable table leaves the ratios null even with a known DDR rate.
- **Efficiency.** Over about 250 ms, sum busy time across package 0's
  logical CPUs using Linux CPU counters. Divide those busy thread-seconds
  by the corresponding RAPL package energy in joules. This measures CPU
  activity per joule. It cannot tell how much useful work was completed.
  If energy access is denied, `energy_status` explains why power and the
  ratio are null. PSU power is never substituted for package power.

### Passive diagnostics

These commands observe the running system. They never start a stress test,
change affinity, reset counters, load drivers or write firmware. They use
the same text, JSON, CSV, filtering and streaming options as `status`.

```sh
./target/release/ryzenctl errors --json
./target/release/ryzenctl stability
./target/release/ryzenctl stretching --filter threads.0 --watch 2 --count 5
./target/release/ryzenctl cores --format csv
./target/release/ryzenctl x3d --pid "$$" --watch 1 --count 5
./target/release/ryzenctl throttling --watch 2 --count 10 --envelope
```

**Errors and stability.** Both commands query the current boot with
`/usr/bin/journalctl`. They summarize up to 200 recent matching kernel
headers, including [AMD MCA records](https://github.com/torvalds/linux/blob/master/drivers/edac/mce_amd.c),
generic machine checks, notices and APEI severity records. Times are Unix
microseconds. Several messages can describe one incident. Unrecognized
messages, expired logs and prior boots are outside this view. The CLI
omits raw log messages. An unavailable journal yields null records.

`stability` adds stored offsets when one CPU package has unique, contiguous
core IDs matching the decoded profile. The reporting CPU may differ from
the source of a fault. Neither an error nor an empty log establishes whether
a particular offset is stable.

**Clocks and cores.** Each `stretching` report covers five roughly 200 ms
intervals. A logical CPU needs three consecutive samples at 95% load or
higher with estimated active MHz at least 5% below scaling MHz to trigger
`persistent_gap`. This screening heuristic can also flag normal frequency
transitions. Missing counters or low load interrupt the sequence. Each
report starts a new sequence.

`cores` groups logical CPUs by SMT sibling list. Peak values select the
highest sibling reading in one interval. The loaded clock order uses
active MHz only at 95% load or higher. The MHz per watt order uses the same
load requirement. Both lists are highest first and exclude missing readings.
Preferred rank comes from the kernel.
Effective MHz per watt uses the highest sibling effective clock and the
core's measured power over approximately the same interval. This proxy
depends on workload and idle time. It cannot measure completed work per
joule. Restricted MSR access can leave these fields null.

**X3D placement.** On an X3D processor, a unique 96 MiB L3 domain alone
or alongside a 32 MiB domain is a V-Cache candidate. Other layouts leave
the estimate unknown. `--pid` samples the last CPU of each thread from
[Linux task stat](https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html).
The `thread_ids_by_last_l3` field groups thread IDs by that CPU's L3 domain.
A sleeping thread can retain an earlier CPU. Repeated snapshots cannot
measure time on each chiplet. Use the task start ticks to detect reused IDs.

**Throttling.** The first sample establishes a baseline. Further samples
show changes, resets or wraps. Counters exposed on multiple CPUs can refer
to the same hardware, so the CLI keeps them separate. An unavailable
counter cannot rule out throttling.

### Terminal dashboard and streaming

```sh
./target/release/ryzenctl monitor
./target/release/ryzenctl status --watch 2 --count 10 --filter cpu.temperature --stats
./target/release/ryzenctl cpu --filter 0 --watch 1 --count 3 --envelope
./target/release/ryzenctl thermal --format csv --watch 2 --count 5
./target/release/ryzenctl topology --filter l3_domains --json
./target/release/ryzenctl completions zsh
```

Use the up and down arrows or j/k to scroll and q or Esc to quit. The chart shows
mean logical CPU load. MHz shows the kernel average or scaling frequency.
Eff MHz uses APERF over elapsed time, including idle. CO displays the stored
offset when core IDs can be matched. `--no-color` and `NO_COLOR` disable TUI
colors. In a pipe or with JSON, CSV, filters or statistics, monitor streams
until interrupted or until `--count` is reached. Use `--filter cpu.temperature`
with `status` or `--filter status.cpu.temperature` with `monitor`.

An empty `idle_pct` means the CPU idle counters were unavailable, changed
states, reset or reported more idle time than the sample interval. This can
happen when a CPU wakes from a sleep that began before sampling started.

- Use `--format text|json|csv` or `--json`. The flags are mutually exclusive.
  CSV has sample, field and value
  columns. Set `--compact` for compact output or `--pretty` for indented JSON.
- `--watch SECONDS` accepts fractional seconds from 0.1 through 86400. Samples
  run sequentially. Slow reads can lengthen the interval. A count alone
  defaults to a one-second interval. Streaming JSON defaults to one document
  per line. Minimum intervals apply between sample starts.
- `--envelope` emits JSON with `schema_version` (currently 1), `sample`,
  `unix_ms` and `data`. The timestamp marks sample completion.
  Filtering runs first, followed by statistics and then the envelope.
- `--filter` accepts a dot path such as `cores.0.threads` or a JSON Pointer
  such as `/temperatures_c/0000:00:18.3 Tctl` for names containing dots.
  Sensor keys depend on the host. Inspect `status --json` for the actual keys.
- `--stats` wraps the selected data in `current` and `statistics`. Numeric
  samples accumulate count, minimum, mean and maximum for this process.
  Nulls and strings are skipped. Filter first for meaningful measures.

### Stored firmware settings

| Command | Output |
| --- | --- |
| `bios identify` | Local identity and layout coverage |
| `bios` or `bios settings` | All currently decoded stored settings |
| `bios cpu` | Base clock and Curve Optimizer mode |
| `bios curve` | Signed offsets for physical cores in per-core mode |
| `bios pbo` | Precision Boost Overdrive, scalar, boost and limit selectors |
| `bios memory` | EXPO, primary through tertiary timings and voltage selectors |
| `bios fans` | Fan profiles with firmware header names |
| `bios devices` | Fast Boot, Above 4G, CSM, Bluetooth, Wi-Fi and SATA |
| `bios boot` | Fast Boot, CSM and NumLock |
| `bios export` | Decoded settings as JSON on stdout |
| `bios baseline` | Board, version and SHA-256 fingerprints of the selected blocks |
| `bios diff FILE` | Compare current firmware blocks with a local JSON baseline |

The JSON export covers a subset of the setup menus and cannot restore firmware.
Stored options can be inactive. Auto leaves actual trained timings and effective
limits unknown. A blank curve means per-core mode was inactive or unrecognized.

### Offline profile tools

```sh
./target/release/ryzenctl profile detect
./target/release/ryzenctl profile list
./target/release/ryzenctl profile validate
./target/release/ryzenctl profile inspect BIOS.CMO
./target/release/ryzenctl profile generate BIOS.CMO > layout.json
./target/release/ryzenctl profile validate layout.json
```

`detect` matches the running host. `list` shows compiled coverage.
`validate` checks the embedded catalog, an external catalog or a generated
offline layout. Use a trusted ASUS CMO export for the last three commands.
The parser supports the tested EFI-compressed format up to 4 MiB, recognizes
catalogued structures, and verifies packed sizes against stored hex blocks.
`generate` outputs offsets, element widths and counts. It omits setting
values and the password block. The resulting file is for review. It cannot
authorize firmware reads or establish the meaning of unfamiliar fields.
Keep CMO files and machine-specific reports private. Save local reports in
`reports/`, which Git ignores. Git also ignores JSON, JSONL and CSV output
in the repository root. Review `git status --short --untracked-files=all`
before staging new files.

### Repeatable benchmarks

```sh
./target/release/ryzenctl benchmark --json > benchmark.json
./target/release/ryzenctl benchmark --compare benchmark.json
```

The CPU tests measure dependent integer operations on one thread and up to 64
workers. The memory tests report a single-thread triad median over five runs
and a 16 MiB dependent pointer chase. These workloads can fit in CPU cache.
Results are workload-specific and do not measure peak DRAM bandwidth.
Compare release builds under similar idle and power conditions. The reference
must have the same workload version, thread count and build mode.
A negative latency delta means the new run completed each access faster.
The command uses CPU and RAM briefly and leaves affinity and power policy alone.

### Compare firmware settings

```sh
./target/release/ryzenctl bios baseline > baseline.json
./target/release/ryzenctl bios diff baseline.json
```

Save the baseline once before making changes. The shell redirection writes
the local file. Keep it private. The root baseline file is ignored by Git.
A match means the stored payload bytes are identical, excluding the four EFI
attribute bytes. A change can also come from reserved bytes or inactive fields.
The bundled layout compares ten blocks and decodes fields from three of them.
The password-bearing setup block is excluded.

A successful comparison exits 0 for a match and 2 for differences. Operational
errors exit 1. Invalid command syntax also exits 2 with a usage diagnostic.

### Telemetry coverage

The CLI reads [Linux CPU frequency](https://docs.kernel.org/admin-guide/pm/cpufreq.html),
[CPU idle](https://docs.kernel.org/admin-guide/pm/cpuidle.html) and
[hwmon](https://docs.kernel.org/hwmon/sysfs-interface.html) data.
SMBIOS fields come from the systemd udev DMI cache. Unknown or inaccessible
interfaces can produce empty maps or null readings. Missing throttle counters
cannot rule out throttling. Linux cache sharing lists describe logical CPU
groups and do not guarantee a specific chiplet numbering scheme.

CPU activity is sampled for about 200 ms. When the MSR device permits reads,
active MHz estimates the APERF/MPERF ratio times nominal MHz. The loaded
clock gap compares that estimate to a scaling-frequency snapshot at 95%
usage or higher. It cannot diagnose clock stretching by itself.
AMD core energy counters are sampled once per sibling set when accessible.
See the [Linux MSR definitions](https://github.com/torvalds/linux/blob/master/arch/x86/include/asm/msr-index.h).

CPU package power uses the RAPL energy delta over about 250 ms. It can be
unavailable when the energy counter is restricted. Missing readings are null
or absent in JSON. The optional memory-clock reader accepts only Granite Ridge
PM table version `0x00620205` with exactly 613 floats. That branch has synthetic
tests only. It reads the [ryzen_smu interface](https://github.com/amkillam/ryzen_smu)
using [TuxTimings indices](https://github.com/Death4two/TuxTimings/blob/main/Linux/docs/PM_TABLE_INDICES.md).
The reader checks clock values before reporting the UCLK/MCLK ratio,
PPT, socket power, IOD hotspot and selected voltages. No confirmed live
TDC/EDC or trained timing mapping is included. The program does not install
or load a kernel module, elevate privileges or change access permissions.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo rustdoc --locked --lib -- -D warnings -D missing-docs
```

Open `target/doc/ryzenctl/index.html` after building the API docs.

The [library](src/lib.rs) separates Linux telemetry from firmware inspection.
The [CLI](src/main.rs) and [manual generator](examples/manpages.rs) share
the [Clap command definitions](src/cli.rs). Run `scripts/package.sh` on
x86-64 Linux to build and verify the release archive under `target/dist/`.
To generate just the manuals, run
`cargo run --locked --example manpages -- target/man/man1`.
The [EFI reader](src/firmware/mod.rs) validates identity, opens only compiled
variable names with read-only handles and strips the
[efivarfs prefix](https://docs.kernel.org/filesystems/efivarfs.html).
Baseline files supply hashes only. They cannot direct reads to arbitrary
firmware variables.

### Adding firmware support

The [profile loader](src/firmware/profile.rs) validates the bundled
[layout catalog](profiles/layouts.json). The [decoder](src/firmware/decode.rs)
uses that data without board-specific Rust branches. Add a verified entry to
the catalog and rebuild for new boards using the supported encodings.

1. Record the DMI board name and validated BIOS versions. Match each pair to
   exactly one layout. Confirm identical offsets and encodings before sharing
   a layout between versions.
2. List the permitted EFI variable names, GUIDs and exact payload sizes after
   the four-byte attribute prefix. Set `structure` to the matching CMO type
   name for offline inspection. Exclude secrets and password blocks.
3. Describe each scalar by section, label, payload offset and little-endian
   width (1, 2 or 4 bytes). Optionally specify one of `labels` for selectors,
   `divisor` for scaled values or `auto_zero` for the Auto sentinel.
4. For compatible Curve Optimizer arrays, specify the mode byte and per-core
   value, the sign and magnitude offsets, and array capacity. Signs are bytes
   and magnitudes are little-endian u16 values. Linux supplies the physical
   core count for a single package. Unknown or excessive counts stop decoding.
5. Test with synthetic buffers and verify the decoded output against the
   matching vendor export. Keep raw firmware dumps and personal settings
   out of the repository.

A new storage format may require a new decoder. An unknown board or BIOS
version never falls back to the nearest known profile.

## Maintenance and security

[Dependabot](.github/dependabot.yml) checks Cargo dependencies and GitHub
Actions weekly. The [Security workflow](.github/workflows/security.yml)
runs CodeQL for Rust and GitHub Actions and audits `Cargo.lock` against
RustSec advisories on pull requests, pushes to `main` and Mondays.
To check the lockfile locally with cargo-audit installed, run `cargo audit`.

## Releases

CI checks formatting, Clippy, tests and API documentation on pull requests
and pushes to `main`. To publish a version, update `Cargo.toml` and
`Cargo.lock`, then publish a GitHub release from the tested commit using
a matching tag such as `v0.2.0` or `v0.2.0-rc.1`.

Publishing a release or prerelease starts the Release workflow. Pushing a
tag alone does not start it. The workflow builds and tests the tagged source
on Ubuntu 24.04 x86-64, then attaches the archive and SHA-256 checksum.
The archive contains the binary, README, license, manuals and completions.

The release workflow generates GitHub build provenance for the archive
and checksum file before upload. For releases using this workflow, verify
both downloads before extraction with the GitHub CLI. Replace the example
tag with the release you downloaded. The v0.1.0 files predate attestations.

```sh
tag=v0.2.0
verify_ryzenctl_asset() {
  gh attestation verify "$1" --repo mqasimca/ryzenctl \
    --signer-workflow mqasimca/ryzenctl/.github/workflows/release.yml \
    --source-ref "refs/tags/$tag"
}
verify_ryzenctl_asset ryzenctl-linux-x86_64.tar.gz &&
  verify_ryzenctl_asset checksums.txt &&
  sha256sum -c checksums.txt
```

To retry a build, rerun the original release workflow or dispatch it at
the existing release tag with `gh workflow run release.yml --ref "$tag" -f tag="$tag"`.
The workflow checks the tag and source commit before building. Uploads
preserve existing assets. If an earlier upload partially succeeded, remove
the incomplete pair before retrying.

## License

Licensed under the [MIT License](LICENSE).
