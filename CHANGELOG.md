# Changelog

## Unreleased

### Added
- The Inbox is split into Important (mail from people) and Other
  (newsletters, notifications, mail from machines). Lists are recognised by
  their `List-Id`, `List-Unsubscribe`, `Precedence` and `Auto-Submitted`
  headers and noreply-style addresses; sign-in alerts and codes stay in
  Important. `g o` opens Other. Settings → General turns the split off.
- Snooze (`h`, or the clock in the reading pane): later today, this evening,
  tomorrow, this weekend or next week. Snoozed conversations wait in a
  Snoozed folder, come back to the top of the Inbox unread with a
  notification, and come back at once when a new reply arrives.
- Undo (`z`, `Ctrl+Z`, or the bar at the bottom) for archive, delete, move
  and snooze. Moves wait ten seconds before they reach the server.
- Undo send: a sent message waits 5 seconds before it goes out, and Undo
  puts it back in the composer. Settings → General sets 0, 5, 10 or 20 s.
- Command palette (`Ctrl+K`): every action by name, plus mail from every
  folder as you type.
- One account at a time: click an account in the sidebar or press
  `Ctrl+1…9`; `Ctrl+0` shows all again. Each account shows its unread count.
- Sender avatars with initials, in a steady colour per sender.
- Tracker blocking: open-tracking pixels from 30 known services and any
  invisible image are blocked even when images are loaded, and each message
  says "No trackers found" or which trackers were blocked.
- Unsubscribe link for mailing lists (their `List-Unsubscribe` web page, or
  a prepared message to their unsubscribe address).
- `gist-mcp`, an MCP server for AI apps (Claude Desktop, Claude Code, Cursor,
  …): list, search and read conversations; archive, trash, star, mark read
  and snooze; draft replies and new mail, which open in Gist's composer to
  check and send; and send, only if allowed. Settings → AI apps sets what
  they may do and which accounts they see. Trash, sign-in codes and security
  messages are never shared. A running Gist shows the changes at once and
  pushes them. Add it with `claude mcp add gist -- gist-mcp`.

### Changed
- Database schema upgraded to v6. Existing mail is sorted into Important and
  Other on first start, from the stored headers where there are any.
- The status line offers `H` Snooze and `Ctrl+K` Commands.


## 0.4.0 — 2026-12-07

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
- Mail arriving in a folder that was empty at the first sync (a new
  account's Inbox, for one) was stored but never announced.
- New mail could stop arriving for up to about 15 minutes after a suspend or
  a network change: the IDLE connection had died silently and nothing
  noticed. TCP keepalive now detects it within two minutes and Gist
  reconnects.
- A server refusing IDLE stopped the new-mail watch for that account until
  Gist was restarted; Gist now checks every five minutes and tries IDLE
  again.
- A server whose replies to the 32 KB first-sync fetch cannot be read no
  longer fails every sync: Gist reconnects and fetches whole messages.
- Servers whose name resolves to several addresses are tried address by
  address, so a broken IPv6 route no longer blocks the connection.
- A message in two folders (sent to yourself, a list you post to) counted
  twice in its conversation.

### Tests
- `bin/test-live` runs Gist against a real IMAP/SMTP server (GreenMail in
  Podman or Docker): sending, saving to Sent, new mail arriving through IDLE
  in about half a second, and replies joining their conversation.
  `--restart` also stops the server for 20 seconds and checks that the IDLE
  watch reconnects by itself.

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
