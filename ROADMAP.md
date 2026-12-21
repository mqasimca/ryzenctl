# ryzenctl roadmap

The next priority is helping Ryzen users evaluate BIOS tuning from Linux.
Hardware access stays read-only. ryzenctl will leave firmware settings,
CPU affinity, power policy and kernel modules under the user's control.

Checked items are implemented in the development build. See the
[diagnostic guide](README.md#passive-diagnostics) and
[hardware reports](README.md#hardware-reports) for coverage and limits.
Unchecked items are proposals. Release scope may change as we test hardware.

## v0.2.0 priorities

- [x] **Hardware errors and Curve Optimizer** (`errors`, `stability`).
  Summarize machine check events by time and severity. Where the kernel
  provides a reliable CPU identifier, map it to a physical core and show
  the stored Curve Optimizer offset alongside it. Keep unattributed errors
  visible. An event alone cannot establish its cause, and an empty log
  cannot prove stability.
- [x] **Clock stretching analysis** (`stretching`). Extend the current
  single-sample clock gap with repeated measurements under sustained load.
  Show reported and effective clocks, sample counts and persistent gaps
  per core. Flag gaps for investigation and explain when counters are missing.
- [x] **X3D process placement** (`x3d`). Show where a process's threads
  run over time, grouped by shared L3 cache. Identify the V-Cache chiplet
  only when the topology supports that conclusion.
- [x] **Stored memory timings** (`timings`). Group primary, refresh,
  turnaround and other stored settings. Preserve Auto selectors.
- [x] **Sensors** (`sensors`). Combine read-only hwmon inputs and report
  unreadable channels separately.
- [x] **PBO configuration** (`pbo`). Separate stored selectors from
  experimental SMU power readings.
- [x] **Infinity Fabric** (`fabric`). Show nominal MCLK and calculate
  ratios only from a supported live clock sample.
- [x] **Passive efficiency** (`efficiency`). Estimate busy thread-seconds
  per joule when package energy is readable.
- [ ] **Trained DDR5 timings**. Verify live primary, secondary and tertiary
  timing mappings against an independent reference.
- [ ] **Arch and CachyOS installation**. Package the Linux release archive
  as `ryzenctl-bin` for the AUR. Verify checksums and test installation,
  upgrades and removal in a clean environment.
- [x] **Per-core telemetry** (`cores`). Show preferred ranks, loaded clock
  order and an effective MHz per watt estimate for each SMT sibling set.

## Further hardware diagnostics

- [ ] **Per-core ranking** (`cores`). Compare measured performance and
  efficiency with firmware preferred-core rankings under comparable loads.
- [ ] **Precision Boost Overdrive** (`pbo`). Report PPT, TDC and EDC usage,
  limits and utilization where both readings and limits are verified.
- [x] **Thermal throttling** (`throttling`). Track counter changes alongside
  temperatures and load. Account for resets and missing counters.
- [ ] **Live SMU validation**. Verify FCLK, UCLK, MCLK and power readings
  on hardware with a supported PM table.
- [ ] **Power efficiency** (`efficiency`). Compare work per joule across
  matching benchmark runs using energy measured during each workload.

## Monitoring and reporting

- [ ] Record timestamped telemetry and replay it offline.
- [ ] Add interactive history graphs for temperature, clocks, power and load.
- [ ] Add configurable temperature and power alerts.
- [ ] Extend `doctor` with a health summary that separates detected problems
  from unavailable sensors and permission restrictions.
- [ ] Extend `bios diff` with human-readable before and after values from
  two decoded exports. Keep existing checksum baselines usable.
- [ ] Provide an opt-in Prometheus exporter for Grafana dashboards.
- [ ] Add Waybar JSON output with configurable text and tooltips.

## Distribution and project maintenance

- [ ] Test a static musl build and publish Debian and RPM packages.
- [x] Include section 1 manuals and five shell completion files in release archives.
- [ ] Install manuals and completions automatically through distro packages.
- [x] Automate dependency updates with Dependabot and add CodeQL and
  `cargo audit` checks to CI.
- [x] Generate GitHub build provenance for release archives and checksums.
- [x] Add CI, release, license and download badges to the README.

## Hardware validation

For each new sensor or firmware mapping, document the tested platform,
data source, units and access requirements. Compare readings with an
independent reference and test missing, malformed and unsupported inputs.
Use synthetic fixtures in the repository and keep raw firmware exports,
hardware identifiers and personal diagnostic logs private.
