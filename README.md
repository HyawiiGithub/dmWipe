
<div align="center">

```
██████╗ ███╗   ███╗██╗    ██╗██╗██████╗ ███████╗
██╔══██╗████╗ ████║██║    ██║██║██╔══██╗██╔════╝
██║  ██║██╔████╔██║██║ █╗ ██║██║██████╔╝█████╗
██║  ██║██║╚██╔╝██║██║███╗██║██║██╔═══╝ ██╔══╝
██████╔╝██║ ╚═╝ ██║╚███╔███╔╝██║██║     ███████╗
╚═════╝ ╚═╝     ╚═╝ ╚══╝╚══╝ ╚═╝╚═╝     ╚══════╝
```

**Bulk-delete any DM. Paced to Discord's own delete bucket, filtered how you want, backed up before a single message goes.**

[![Raven](https://img.shields.io/badge/Raven-Wasm%20plugin-5865F2?style=for-the-badge&logo=discord&logoColor=white)](https://github.com/ravenwo/raven)
[![Type](https://img.shields.io/badge/type-plugins--wasm-blue?style=for-the-badge)](#local-installation)
[![Version](https://img.shields.io/badge/version-1.2.0-3BA55D?style=for-the-badge)](#changelog)
[![License](https://img.shields.io/badge/license-GPL--3.0--or--later-9B59B6?style=for-the-badge)](#license)
[![Status](https://img.shields.io/badge/status-active-brightgreen?style=for-the-badge)](#roadmap)

<sub>Deleting · Pacing · Filters · Backups · Card · Summary</sub>

</div>

---

> [!TIP]
> Run a **Dry Run** first. It scans and reports without deleting, so you know exactly what is about to
> go before anything is irreversible.

---

## Contents

<details open>
<summary><b>Expand</b></summary>

**Getting started**
- [Features](#features)
- [Compatibility](#compatibility)
- [Local Installation](#local-installation)
- [Quick start](#quick-start)

**Using it**
- [Commands](#commands)
- [Context menu](#context-menu)
- [Status card](#status-card)
- [Pausing and cancelling](#pausing-and-cancelling)

**Configuration**
- [Settings](#settings)
- [Filters](#filters)

**Internals**
- [Architecture](#architecture)
- [Pacing engine](#pacing-engine)
- [Supervisor](#supervisor)
- [Failure handling](#failure-handling)
- [Data and persistence](#data-and-persistence)
- [Module map](#module-map)

**Reference**
- [Performance notes](#performance-notes)
- [Troubleshooting](#troubleshooting)
- [FAQ](#faq)
- [Roadmap](#roadmap)
- [Changelog](#changelog)
- [Limitations](#limitations)
- [License](#license)

</details>

---

## Features

<table>
<tr><td valign="top" width="50%">

### Deleting
- Every message in a DM, at any age
- Yours, theirs, or a mix
- Group DMs supported
- Individual REST deletes, so the two week bulk window never applies
- Automatic bulk endpoint use where Discord allows it, 100 per request

### Control
- Live progress card with bar, count and pass state
- Pause, resume and cancel from three places
- Dry run mode
- JSON backup to the clipboard
- Summary card at the end

</td><td valign="top" width="50%">

### Pacing
- Waits `retry_after` on every 429
- Exponential backoff on 5xx and thrown requests
- Adjustable floor between requests
- Sequential engine, so nothing can overshoot the bucket

### Resilience
- A failed request can never end a run
- Self-restarting passes
- `404` counted as success, `403` counted and skipped
- Nothing leaves the client, no third party service

</td></tr>
</table>

---

## Compatibility

| | |
|---|---|
| **Client** | Raven (desktop) |
| **Scope** | DMs and group DMs only |
| **Requires** | Rust with the `wasm32-unknown-unknown` target |
| **Persists** | Nothing on disk, state is in memory for the life of the process |
| **Network** | Discord API only, through the client's own session |

---

## Local Installation

1. Clone Raven and install the toolchain.

   ```sh
   git clone https://github.com/ravenwo/raven
   cd raven
   rustup target add wasm32-unknown-unknown
   ```

2. Drop the plugin in. The layout must be exactly:

   ```
   plugins-wasm/dmWipe/Cargo.toml
   plugins-wasm/dmWipe/src/lib.rs
   ```

3. Add `"dmWipe"` to the `members` array in `plugins-wasm/Cargo.toml`.

4. Build.

   ```sh
   cargo test --workspace
   .\installer\build-windows.ps1
   ```

5. Start Raven and enable **dmWipe** under **Settings → Raven → Plugins**.

> [!IMPORTANT]
> The plugin is a Rust component, not a script. It is compiled to `wasm32-unknown-unknown` and
> signed by the build, so a stale `.wasm` copied by hand will not load.

| Rule | Why |
|---|---|
| Crate name and folder name match | The workspace member list and the manifest name must agree |
| `crate-type = ["cdylib"]` | A plugin is a component, not a library |
| `grants: [discord_write]` only | Requests go out as you, through the client's own session |
| No `http` grant | There is no webhook and no report endpoint to reach |

---

## Quick start

| Step | Action |
|---|---|
| 1 | Right-click the DM → **Dry run (preview)** |
| 2 | Set `backup` to `Clipboard` in plugin settings if you want a copy |
| 3 | Right-click → **Delete all messages** |
| 4 | Watch the card. Pause or cancel from it, or run `/wipe` again |
| 5 | Read the summary, or close the card |

> [!WARNING]
> Deleting is permanent. There is no undo. A dry run plus a backup takes about a minute.

---

## Commands

| Command | Arguments | Description |
|---|---|---|
| `/wipe` | `dry` | Delete every message in the current DM. Run again while active to stop it |
| `/wipestats` | none | Show the last summary |

`dry` scans and reports without deleting.

---

## Context menu

Right-click any channel in the sidebar.

| Item | Description |
|---|---|
| **Delete all messages** | Starts the wipe |
| **Dry run (preview)** | Scans and reports without deleting |
| **Pause / Resume wipe** | Holds the run where it is |
| **Cancel wipe** | Stops after the current request |

---

## Status card

A floating panel over Discord's window, updated live. Deletes run newest first, so the card stays
where you put it and never scrolls away.

```
▰▰▰▰▰▰▰▰▰▰▰▰▰▱▱▱▱▱▱▱▱▱  61.4%
4 879 / 7 948 deleted  (12 kept, 0 failed)
pass 2 · delete · running
```

| Field | Meaning |
|---|---|
| Bar and label | Progress against the scan total |
| `deleted / total` | Count so far, plus how many messages the filters are keeping, plus failures |
| `pass` `mode` `state` | Pass number, bulk or individual, running, paused or stopping |

On completion the buttons go away, the detail line carries the reason, and a close button appears:

```
7 936 deleted · 0 failed · 12 kept
all messages gone
```

> [!NOTE]
> The card is a panel the host draws, not a message. It is never sent to Discord, so the wipe never
> deletes it, and it disappears on reload.

---

## Pausing and cancelling

Three independent routes, all landing in the same handler.

| Route | Notes |
|---|---|
| **Pause** / **Cancel** on the card | Fastest, always in view |
| Context menu | Works from anywhere in the client |
| `/wipe` again while running | Cancels |

The engine re-enters once per host turn and checks the pause and cancel flags before every request,
so a cancel lands on the next turn rather than after a backoff timer.

---

## Settings

### Pacing

| Setting | Type | Default | Description |
|---|---|---|---|
| `delay` | slider | `250` | Milliseconds between requests. A floor, not a fixed speed |

### Scanning and output

| Setting | Type | Default | Description |
|---|---|---|---|
| `dryRun` | toggle | off | Count what would go and delete nothing |
| `backup` | select | Off | `Off` or `Clipboard`, copied once the run ends |

### Filters

| Setting | Type | Default | Keeps |
|---|---|---|---|
| `keepPinned` | toggle | on | Pinned messages |
| `keepLast` | number | `0` | The newest N messages |
| `keepLinks` | toggle | off | Messages containing a link |
| `keepAttachments` | toggle | on | Messages with attachments |
| `keepReactions` | toggle | off | Messages that have reactions |
| `keepBots` | toggle | on | Messages sent by bots and webhooks |
| `keepText` | text | empty | Messages containing the substring, case insensitive |

---

## Filters

Filters apply identically while scanning and while deleting, so the count, the bar and the summary
always agree with what actually happened.

| Behaviour | Detail |
|---|---|
| `keepLast` counts from the newest message of the run | A global counter, so pass two cannot delete what pass one kept |
| `keepText` is a plain substring | No pattern syntax, so a typo can never break a run |
| Filtered messages | Reported as `kept` in the summary |

---

## Architecture

```mermaid
flowchart TD
    S([Start]) --> SCAN[Scan page]
    SCAN --> FILT[Apply filters]
    FILT --> PASS[Delete queued ids]
    PASS --> KIND{Bulk allowed?}
    KIND -->|pass one, 2 or more ids| BULK[POST bulk-delete]
    KIND -->|otherwise| ONE[DELETE one]
    BULK -->|400 or 403| ONE
    BULK --> WAIT[Wait the floor]
    ONE --> WAIT
    WAIT --> MORE{Queue empty?}
    MORE -->|no| PASS
    MORE -->|yes, more to scan| SCAN
    MORE -->|yes, scan done| EMPTY{Deleted anything?}
    EMPTY -->|yes| SCAN
    EMPTY -->|no| END([Channel empty])
    ONE -->|429| BACK[Wait retry_after]
    BACK --> PASS
```

---

## Pacing engine

The client's write endpoint returns a status and a body, but no response headers, so the limiter
cannot read `X-RateLimit-Remaining` the way a fetch-based plugin can. It paces on three things
instead:

| Source | Use |
|---|---|
| `delay` setting | Floor in milliseconds, converted to host turns at roughly 16 ms each |
| `retry_after` in a 429 body | Parks the run for exactly that long, capped at 12 s |
| Consecutive failures | Doubles the wait up to the 12 s cap, then retries |

```mermaid
sequenceDiagram
    participant E as Engine
    participant D as Discord
    E->>E: wait the floor in turns
    E->>D: DELETE message
    D-->>E: 204
    E->>E: schedule next turn
    D-->>E: 429 retry_after 3.4
    E->>E: park 3.4 s, put the id back
    E->>D: DELETE message
```

Requests are sequential. There is no worker pool, so there is no way for the plugin to overshoot the
channel bucket on its own; the only ceiling is Discord's, and the `delay` floor is what keeps the
engine from hunting for it.

---

## Supervisor

One sweep of the channel is a pass. If a request throws, it logs, backs off, and the same id is
retried; deletes are counted as they happen, so a thrown request loses no progress.

A run ends only when:

| Condition | Reason string |
|---|---|
| A pass finds nothing left | `all messages gone` |
| Two consecutive passes delete nothing | `all messages gone` |
| The channel cannot be read | `cannot read this channel` |
| A page will not parse | `unreadable page` |
| You cancel | `stopped` |

---

## Failure handling

| Response | Action |
|---|---|
| `200` / `204` | Success |
| `404` | Already gone, counted as success |
| `429` | Wait `retry_after`, put the id back, retry |
| `5xx` or thrown request | Backoff, retry |
| `401` / `403` | No permission, counted as failed, run continues |

Paging uses a `before` cursor taken from the oldest message on the page, so the cursor stays valid
after those messages are deleted. Bulk deletes cover only messages under two weeks old; there is no
clock in the plugin to test age, so bulk is used on pass one only and is disabled for good the first
time Discord rejects it.

---

## Data and persistence

| What | Where | Cleared |
|---|---|---|
| Run state, queue, page buffer | Thread local memory | When the run ends |
| Last summary | Thread local memory | On reload |
| Settings | The host's plugin settings | Reset button on the settings page |

There is no `DataStore` and no resume marker. A run interrupted by a reload is not picked up again,
so restart it from the menu.

---

## Module map

<details>
<summary><b>Internals</b></summary>

| Area | Functions |
|---|---|
| Entry | `start`, `rows` |
| Sweeping | `step`, `scan`, `apply_page`, `end_pass` |
| Requests | `delete`, bulk via `discord_write::send` |
| Pacing | `ticks_for`, `backoff`, `host::defer` |
| Filtering | `Filters::from`, `Filters::keeps` |
| UI | `build_card`, `mount`, `refresh`, `finish` |
| Controls | `toggle_pause`, `cancel` |
| Parsing | `json::parse`, `Json::text`, `Json::flag`, `Json::count` |

</details>

---

## Performance notes

Throughput is bound by Discord's per-channel delete bucket, not by this plugin. The `deleted / total`
readout is a live measurement of your actual ceiling.

| Situation | Expectation |
|---|---|
| Bulk endpoint available | Minutes for thousands of messages |
| Bulk unavailable | Bucket bound, often 2 to 6 per second |
| Slow connection | Lower `delay` to 120, the floor is a timer not a speed limit |

If a run feels slow, watch the pass line. A run that restarts passes quickly is pacing under the
ceiling, and the fix is a lower `delay`.

---

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| Plugin missing from the list | Stale build | Rebuild, the `.wasm` must be regenerated and signed |
| `error: target wasm32-unknown-unknown not installed` | Missing target | `rustup target add wasm32-unknown-unknown` |
| `dmWipe` not in `members` | Workspace list not updated | Add it, the crate is not built otherwise |
| Card never appears | Floating panels are desktop only | Run on desktop |
| Run ends with `cannot read this channel` | Not a DM, or no access | DMs and group DMs only |
| `failed` column not zero | Usually `403` on others' messages in group DMs | Expected, the run continues |
| Cancel does nothing | Card not redrawn | Use the context menu or `/wipe` |
| `keepText` never matches | Substring, not a pattern | Type the literal text |
| Backup empty | `backup` was `Off` | Set it to `Clipboard` before the run |

---

## FAQ

<details>
<summary><b>Can I delete the other person's messages?</b></summary>

Yes. In 1:1 DMs both participants can delete each other's messages, and the same is normally true in
group DMs. Where you lack permission, those messages land in the `failed` column instead of stopping
the run.

</details>

<details>
<summary><b>Does it work on servers?</b></summary>

No, DMs only. Guild channels have their own permission model and are a separate piece of work.

</details>

<details>
<summary><b>Will it delete the card?</b></summary>

No. The card is host drawn, never sent to Discord, so it is not part of the channel history.

</details>

<details>
<summary><b>Can I get the messages back?</b></summary>

Only from the backup, and only if `backup` was on before the run. There is no server side undo.

</details>

<details>
<summary><b>Why is it not instant?</b></summary>

Discord rate limits deletes per channel, and a component cannot read the response headers that would
let it find the exact ceiling. The floor plus `retry_after` keeps it just under instead of bouncing
off 429s.

</details>

<details>
<summary><b>Does it phone home?</b></summary>

No. Every request goes to Discord as you, through the client's own session. No webhook, no report
endpoint, no telemetry.

</details>

---

## Roadmap

- [x] Dry run
- [x] Filters
- [x] Backup before delete
- [x] Pause and cancel
- [x] Bulk endpoint where Discord allows it
- [ ] Delete only your own messages toggle
- [ ] Attachment download alongside the backup
- [ ] Multi-channel queue
- [ ] Resume after a reload
- [ ] Rate limit headers once the write endpoint exposes them

---

## Changelog

<details>
<summary><b>History</b></summary>

| Version | Changes |
|---|---|
| `1.2.0` | Rust component: bulk probe, filters, dry run, backup, summary, three cancel routes |
| `1.1.0` | Live progress card, pause and resume, per request retry ladder |
| `1.0.0` | Initial release |

</details>

---

## Limitations

- DMs only, no guild channels
- No undo
- Bulk delete covers only messages under two weeks old, and only on pass one
- Messages you cannot delete in group DMs are counted as failed
- No queue and no resume, state lives for one run
- Requests are sequential, no concurrency
- The card is a panel, so it is desktop only

---

## License

GPL-3.0-or-later, same as the original dmWipe.

<div align="center">
<sub>Delete responsibly.</sub>
</div>


Two version strings to bump if you want the README's `1.2.0` to match reality: `version` in `Cargo.toml` and `version: "1.0.0"` in the `#[raven_sdk::plugin(...)]` attribute.

The changelog keeps the old Vencord-era entries because the feature history is real and a reviewer will want to see where 1.2.0 came from. Want a `catalog/index.json` entry next so it lists in the client?
