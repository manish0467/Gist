# Changelog

## Unreleased

### Added
- Conversations. The message list shows one row per conversation, with how
  many messages it has, and your replies from Sent are part of it. Earlier
  and later messages are folded around the one you read; click one, or press
  N / P, to open it. Archive, delete and mark read act on the conversation's
  messages in the folder you are in, so your sent copies stay in Sent.
  Messages are grouped by their reply headers, and replies without them by
  subject and correspondent. The gist, drafted replies and questions take
  the earlier messages into account.
- Gist can be the system mail app: it handles `mailto:` links, and a second
  launch hands the link to the running Gist instead of starting another one.
  Make it the default with
  `xdg-mime default gist-mail.desktop x-scheme-handler/mailto`.

### Changed
- The sidebar and message list narrow in small windows.
- The Inbox count is of unread conversations.
- Database schema upgraded to v5. Existing mail is grouped into
  conversations on first start (about a second for 20,000 messages).

### Fixed
- Opening a `mailto:` link from an email threw a script error and left the
  composer without focus.

## 0.3.0 — 2026-12-06

### Fixed
- Google and Microsoft sign-in failed after the browser step with "no TLS
  backend is configured", and AI requests to Claude, OpenAI and Gemini failed
  the same way: HTTPS requests had no TLS set up. Ollama was not affected.
- The composer could keep the previous message's fields: its reset function
  clashed with the dialog's own reset signal.

### Changed
- New interface. Colours come from the whole Omarchy theme (background,
  text, selection, light or dark), not just the accent, and follow theme
  changes live. IBM Plex Sans and Plex Mono are bundled.
- The gist appears above the email instead of in a side panel, with reply
  drafts and questions underneath.
- A status line replaces the reading toolbar: sync state on the left, the
  keys for the open message on the right (each can be clicked).
- First sync is much lighter: each message is fetched up to 32 KB. Larger
  messages get their headers and a preview, and the rest is downloaded when
  they are opened. Mail shows up while the sync is still running, with
  progress in the status line.
- Database schema upgraded to v4. Mail already downloaded stays as it is.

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
