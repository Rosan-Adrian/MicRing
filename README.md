<p align="center"><img src="assets/icon.png" width="96" alt=""></p>

<h1 align="center">MicRing</h1>

<p align="center"><b>Your Discord voice circle, next to the taskbar clock.</b><br>
Muted, deafened or speaking: one glance at the second monitor tells you.</p>

<p align="center"><img src="assets/states.png" alt="MicRing states on dark and light taskbars, 100 % and 150 %"></p>

MicRing draws your Discord avatar in a small circle on the taskbar of your second monitor, just left of the clock, the way Discord draws it in a voice channel:

| State | Looks like |
|---|---|
| Speaking | green ring, as in Discord |
| In a voice channel, quiet | avatar, no ring |
| **Muted** (by you or by the server) | **red ring + red badge with a struck-out microphone** |
| **Deafened** | **red ring + red badge with struck-out headphones** |
| Not in a voice channel | faded grey avatar (red badge too if you are muted) |
| Discord closed or not connected | grey circle (amber `!` when it needs setup or authorization) |

- Reads the state from the Discord app on your PC (local RPC), not from the internet.
- Stays on top of the taskbar, never takes focus, has no taskbar button.
- Hides while something runs full screen on that monitor.
- Drag it anywhere with the mouse; the position is kept. Right-click for the menu: monitor, *Next to the clock*, size, *Start with Windows*, authorize again, Discord app, language, exit.
- One small EXE (about 0.5 MB), no installation, no runtime to download. English and Romanian.
- Light: about 3 MB of private memory, 11 threads, no CPU while nothing changes. Written in Rust since 2.0.0; version 1.0.0 was C# (.NET Framework) and needed about 39 MB and 19 threads.

## Setup (once)

Discord only lets an app read your voice state if you authorize it, through an application of your own:

1. Open **[discord.com/developers/applications](https://discord.com/developers/applications)** → **New Application**, any name (for example *MicRing*).
2. **OAuth2** → **Redirects** → **Add Redirect**: `http://localhost` → **Save Changes**.
3. Copy the **Client ID** and the **Client Secret** (*Reset Secret* if it is hidden).
4. Download `MicRing.exe` from **[Releases](../../releases/latest)** and start it. Windows may show *"Windows protected your PC"* because the EXE is not signed: click **More info → Run anyway**, or build it yourself, see below. The first time it asks for the Client ID and Client Secret.
5. Discord shows an **Authorize** window for MicRing: click **Authorize**.

That is all. The token is renewed by itself; if Discord ever forgets it, right-click the circle → **Authorize again in Discord**.

## Privacy

- The Client Secret and the tokens are stored encrypted with Windows DPAPI in `%APPDATA%\MicRing\secrets.dat`; only your Windows account can read them.
- MicRing talks to the Discord app through `\\.\pipe\discord-ipc-0`, to `discord.com/api/oauth2/token` to get and renew the token, and to `cdn.discordapp.com` once for your avatar (kept in `%APPDATA%\MicRing\avatars`).
- Scopes: `rpc` and `rpc.voice.read` (read-only voice state). It never changes your Discord settings.
- `%APPDATA%\MicRing\micring.log` records what happened (connected, authorized, errors), never secrets, tokens or codes.

## How it works

| File | Does |
|---|---|
| [`src/ipc.rs`](src/ipc.rs) | Discord's local pipe (overlapped I/O): frames `[opcode int32][length int32][JSON]`, answers pings |
| [`src/session.rs`](src/session.rs) | Handshake, `AUTHORIZE` → token → `AUTHENTICATE`, `GET_VOICE_SETTINGS` + `VOICE_SETTINGS_UPDATE` (mute/deaf), `VOICE_CHANNEL_SELECT` + `GET_SELECTED_VOICE_CHANNEL`, `SPEAKING_START`/`STOP` and `VOICE_STATE_UPDATE` on the channel |
| [`src/oauth.rs`](src/oauth.rs), [`src/http.rs`](src/http.rs) | Code → token and token refresh at `discord.com/api/oauth2/token`, through WinHTTP |
| [`src/overlay.rs`](src/overlay.rs) | The layered, topmost, no-activate window; z-order check every 250 ms (back on top after a taskbar click, hidden under full-screen windows); drag; menu; *Start with Windows* |
| [`src/taskbar.rs`](src/taskbar.rs) | Finds `Shell_SecondaryTrayWnd` and the clock on it through UI Automation (estimate if that fails); asks again only when the minute changes |
| [`src/art.rs`](src/art.rs), [`src/gdip.rs`](src/gdip.rs) | Draws the circle, ring and badges with GDI+, sized from the taskbar height (so it follows the monitor's DPI) |
| [`src/secrets.rs`](src/secrets.rs), [`src/settings.rs`](src/settings.rs) | DPAPI-encrypted secret and tokens; `settings.ini` (same files as 1.0.0, so upgrading keeps your setup) |
| [`src/setup.rs`](src/setup.rs) | The Client ID / Client Secret window |

## Build

Needs [Rust](https://rustup.rs) (the `x86_64-pc-windows-gnu` or `-msvc` toolchain). Run `build.cmd`: it runs `cargo build --release`, then [`tools/stamp.rs`](tools/stamp.rs) puts the icon, the manifest (per-monitor DPI, common controls 6) and the version info into `bin\MicRing.exe`.

`windows-sys` stays on 0.60 on purpose: newer versions link through `raw-dylib`, which on the GNU toolchain needs `dlltool` and an assembler that rustup does not ship.

Test switches (no Discord credentials needed):

| Switch | Does |
|---|---|
| `--render-test <folder>` | every state as PNG, on dark and light taskbars, 100 % and 150 % |
| `--demo <state\|cycle> [--monitor main\|second] [--exit-after <s>] [--report <file>]` | the real window on the taskbar with a fixed state; states: `offline setup away away-muted idle speaking muted deafened` |
| `--ipc-test <file>` | opens Discord's pipe and sends a handshake with an invalid client id (Discord answers close 4000) |
| `--session-test <file> --pipe-prefix <p> --token-url <url> --data <folder> [--seconds <s>] [--wrong-secret]` | runs the whole Discord session against [`tools/FakeDiscord.cs`](tools/FakeDiscord.cs), a stand-in for the Discord client and its token endpoint: authorize, token, speaking, mute, deafen, server mute, leave, reconnect with a refreshed token |
| `--data <folder>` | use this folder instead of `%APPDATA%\MicRing` |

`--wrong-secret` makes FakeDiscord refuse the Client Secret, to check the message MicRing shows.

FakeDiscord is a small C# program: compile it with the compiler that ships with Windows, `%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe /r:System.Web.Extensions.dll tools\FakeDiscord.cs`, then run `FakeDiscord.exe micring-fake-ipc- 47811 fake.log` and `MicRing.exe --session-test out.txt --pipe-prefix micring-fake-ipc- --token-url http://127.0.0.1:47811/api/oauth2/token --data test-data`.
