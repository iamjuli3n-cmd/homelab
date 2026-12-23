# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-23

### Added

- `notif` library: Telegram client that sends a notification and reports failures without leaking the bot token.
- Three priorities: `info` (delivered silently), `warning` and `critical`.
- Configuration through the `TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID` environment variables.
- `notif send` command, which exits with a non-zero code when the message could not be sent.
- Message read from standard input when it is not given as an argument.

[0.1.0]: https://github.com/iamjuli3n-cmd/homelab/releases/tag/v0.1.0
