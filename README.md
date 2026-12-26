# homelab

[![CI](https://github.com/iamjuli3n-cmd/homelab/actions/workflows/ci.yml/badge.svg)](https://github.com/iamjuli3n-cmd/homelab/actions/workflows/ci.yml)

Small Rust tools that run around a self-hosted home server (Immich + Jellyfin on an old tower):
they protect the data, watch the machine and automate the chores.

## Tools

| Crate | Purpose | Status |
|-------|---------|--------|
| [`notif`](crates/notif) | Send alerts to Telegram, from Rust code or from shell scripts | ✅ released (since [v0.1.0](https://github.com/iamjuli3n-cmd/homelab/releases/tag/v0.1.0)) |
| [`smart-scan`](crates/smart-scan) | Warn when a disk starts to fail, from its SMART data | ✅ released (since [v0.2.0](https://github.com/iamjuli3n-cmd/homelab/releases/tag/v0.2.0)) |
| [`telescreen`](crates/telescreen) | Watch temperatures and memory all day, and shut down before overheating damages the hardware | ✅ released (since [v0.3.0](https://github.com/iamjuli3n-cmd/homelab/releases/tag/v0.3.0)) |
| [`minitrue`](crates/minitrue) | File films and series under names Jellyfin recognises | 🚧 in progress (v0.4.0) |

More tools (backup, duplicate finder…) will join the
workspace and reuse `notif` to report problems.

All the tools share one version number: each [release](https://github.com/iamjuli3n-cmd/homelab/releases) contains all of them.

The code and docs are in English; the alerts written by the tools are in French, for the people who receive them.

## smart-scan

Disks keep error counters (SMART data) that often go up weeks before a failure. `smart-scan` reads them with `smartctl`
and sends a Telegram alert, in French, when something gets worse.

```sh
smart-scan check    # once a day: alerts only for new problems, says nothing otherwise
smart-scan recap    # once a week: one line per disk, silent when all is well
```

| Problem | Priority |
|---------|----------|
| The disk announces its own failure | critical |
| More bad sectors than last time | critical |
| More cable errors than last time, disk above 55 °C, disk no longer detected | warning |
| Disk detected again, device without readable SMART data | info |

- Needs root and `smartctl` 7 or later (package `smartmontools`), and the variables `TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID`.
- `--dry-run` prints the messages without sending them and needs no variable: a good first try.
- The previous values are kept in `/var/lib/smart-scan/state.json` (`--state` to change it).
  When a disk is removed for good, delete its entry there: otherwise the recap keeps listing it as missing.

## telescreen

Runs all day and measures once a minute, or every 10 seconds when a value gets close to a limit.

| Value | Warning | Critical |
|-------|---------|----------|
| Processor | above 85 °C for 1 minute | 95 °C for 1 minute |
| Disk | above 55 °C | 60 °C for 5 minutes |
| Memory | above 90 % for 5 minutes | never: a full memory damages nothing |

```sh
telescreen --status            # current values
telescreen                     # watch and warn
telescreen --allow-shutdown    # also power off when a temperature is critical
```

- **The shutdown is off by default.** A server that powered itself off must be turned on again by hand.
- Messages leave through `notif` (`--notif` to change its path), with the same two variables.
- Disk temperatures need the `drivetemp` kernel module: `sudo modprobe drivetemp`.
- It never opens the network itself and has a single small dependency: under 1 MB on disk and 2 MB in memory, checked at every release.

## Development

```sh
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Test quality checks (before each release):

```sh
cargo llvm-cov --workspace --open        # line-by-line coverage report in the browser
cargo mutants --workspace --in-place     # inject bugs, check that tests catch them
```

`--in-place` mutates the working tree and restores it afterwards: commit your work first.
It avoids a build failure of `aws-lc-sys` when cargo-mutants copies the project to a temporary folder on Windows.

## Deployment

Each release publishes static Linux binaries on the
[Releases](https://github.com/iamjuli3n-cmd/homelab/releases) page.
The server never builds from source: its own deployment setup pins a release version and downloads the binary.

## Credits

`minitrue` finds titles with [TMDB](https://www.themoviedb.org).
This product uses the TMDB API but is not endorsed or certified by TMDB.

## License

[MIT](LICENSE)
