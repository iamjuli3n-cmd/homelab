# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.4.0] - 2026-12-26

### Added

- `minitrue`: new tool that files finished films and series under names Jellyfin recognises, with their French title from TMDB.
  - `import` only shows what it would do; `--apply` moves the files and their subtitles.
  - Asks on Telegram when it is not sure of a title: choose with a button, or write it.
  - Never overwrites anything: duplicates and unusable files are set aside.
- `notif` library: questions with buttons or a text field, and reading of the answers.

The other tools did not change.

## [0.3.0] - 2026-12-26

### Added

- `telescreen`: new tool that watches the temperatures of the processor and of the disks, and the memory, all day long.
  - Warns on Telegram when a value stays too high, when it is back to normal, and when a sensor stops answering.
  - `--allow-shutdown` powers the server off when a temperature becomes dangerous for the hardware. Off by default.
  - `--status` prints the current values, `--dry-run` prints the messages instead of sending them.

### Changed

- Every binary is much smaller: the release build now optimises for size.

## [0.2.0] - 2026-12-26

From this release on, one version number covers all the tools.

### Added

- `smart-scan`: new tool that warns on Telegram when a disk starts to fail, from the data read by `smartctl`.
  - `check` compares each disk with the previous run and reports only what is new: failure announced by the disk,
    bad sectors going up, cable errors, temperature above 55 °C, disk that disappeared or came back.
  - `recap` sends a summary of every disk, without sound when all is well.
  - `--dry-run` prints the messages instead of sending them, and changes nothing.

`notif` did not change.

## [0.1.0] - 2026-12-23

### Added

- `notif` library: Telegram client that sends a notification and reports failures without leaking the bot token.
- Three priorities: `info` (delivered silently), `warning` and `critical`.
- Configuration through the `TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID` environment variables.
- `notif send` command, which exits with a non-zero code when the message could not be sent.
- Message read from standard input when it is not given as an argument.

[0.4.0]: https://github.com/iamjuli3n-cmd/homelab/releases/tag/v0.4.0
[0.3.0]: https://github.com/iamjuli3n-cmd/homelab/releases/tag/v0.3.0
[0.2.0]: https://github.com/iamjuli3n-cmd/homelab/releases/tag/v0.2.0
[0.1.0]: https://github.com/iamjuli3n-cmd/homelab/releases/tag/v0.1.0
