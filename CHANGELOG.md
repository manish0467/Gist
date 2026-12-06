# Changelog

## 0.2.1 — 2026-12-06

### Changed
- Package and command renamed to `gist-mail`; `gist` is the official
  GitHub Gist CLI package. The app is still called Gist, and settings, mail
  and keyring entries carry over. Hyprland window rules that match the class
  `gist` need to use `gist-mail`.

### Added
- AUR packaging: builds from the release tarball with locked dependencies.

## 0.2.0 — 2026-12-06

First release that works as a daily mail client.

### Added
- IMAP sync for Inbox, Sent, Archive and Trash across accounts, with server
  folder detection (Gmail, Microsoft 365, Fastmail, iCloud, Yahoo, others).
- Real-time new mail via IMAP IDLE, with polling fallback.
- Read, star, archive, delete and move sync back to the server; changes made
  offline are queued and replayed.
- Sending over SMTP with correct reply threading; sent mail saved to Sent.
- Browser sign-in (OAuth2 + PKCE) for Gmail and Microsoft 365.
- Passwords, tokens and API keys stored in the Secret Service keyring.
- AI summaries, reply drafts and questions about an email, streamed from
  Ollama, Anthropic Claude, OpenAI-compatible servers or Google Gemini.
- Desktop notifications for new mail (all, important only, or off).
- HTML mail rendering with a strict sanitizer; remote images blocked until
  loaded or the sender is trusted; inline images shown.
- Attachments: open, save, attach files (picker or drag and drop), forward
  with attachments. `mailto:` links open the composer.
- Settings for accounts, AI providers, notifications and OAuth client IDs.

### Changed
- Database schema upgraded to v3. Existing passwords move from the database
  to the keyring; the local mail cache is rebuilt on first start.

## 0.1.0 — 2026-11-21

- Initial scaffold: Qt 6/QML interface with demo data and a Rust core for
  IMAP sync and SQLite storage.
