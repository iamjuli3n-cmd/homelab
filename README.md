# homelab

[![CI](https://github.com/iamjuli3n-cmd/homelab/actions/workflows/ci.yml/badge.svg)](https://github.com/iamjuli3n-cmd/homelab/actions/workflows/ci.yml)

Small Rust tools that run around a self-hosted home server (Nextcloud + Jellyfin on an old tower):
they protect the data, watch the machine and automate the chores.

## Tools

| Crate | Purpose | Status |
|-------|---------|--------|
| [`notif`](crates/notif) | Send alerts to Telegram, from Rust code or from shell scripts | 🚧 in progress (v0.1) |

More tools (disk SMART monitor, system monitor, media renamer, duplicate finder…) will join the
workspace and reuse `notif` to report problems.

## Development

```sh
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

## Deployment

Each release publishes static Linux binaries on the
[Releases](https://github.com/iamjuli3n-cmd/homelab/releases) page.
The server never builds from source: its own deployment setup pins a release version and downloads the binary.

## License

[MIT](LICENSE)
