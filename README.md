# homelab

[![CI](https://github.com/iamjuli3n-cmd/homelab/actions/workflows/ci.yml/badge.svg)](https://github.com/iamjuli3n-cmd/homelab/actions/workflows/ci.yml)

Small Rust tools that run around a self-hosted home server (Immich + Jellyfin on an old tower):
they protect the data, watch the machine and automate the chores.

## Tools

| Crate | Purpose | Status |
|-------|---------|--------|
| [`notif`](crates/notif) | Send alerts to Telegram, from Rust code or from shell scripts | ✅ released ([v0.1.0](https://github.com/iamjuli3n-cmd/homelab/releases/tag/v0.1.0)) |
| [`smart-scan`](crates/smart-scan) | Warn when a disk starts to fail, from its SMART data | 🚧 in progress (v0.2.0) |
| [`telescreen`](crates/telescreen) | Watch temperatures and memory all day, and shut down before overheating damages the hardware | 🚧 in progress (v0.3.0) |
| [`minitrue`](crates/minitrue) | File films and series under names Jellyfin recognises | 🚧 in progress (v0.4.0) |

More tools (backup, duplicate finder…) will join the
workspace and reuse `notif` to report problems.

All the tools share one version number: each [release](https://github.com/iamjuli3n-cmd/homelab/releases) contains all of them.

The code and docs are in English; the alerts written by the tools are in French, for the people who receive them.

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
