# gcon

[![ci](https://github.com/no42-org/gcon/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/no42-org/gcon/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/gcon)](https://crates.io/crates/gcon)
[![docs.rs](https://img.shields.io/docsrs/gcon)](https://docs.rs/gcon)
[![license](https://img.shields.io/github/license/no42-org/gcon)](https://github.com/no42-org/gcon/blob/main/LICENSE)

RCON client library for retro game servers of the Quake, GoldSrc, Source and BattlEye families, written in Rust.
It sends console commands and reads server status over UDP.
Source RCON runs over TCP.

## Run a command and read the status

Add gcon and Tokio to **`Cargo.toml`**:

```toml
[dependencies]
gcon = "0.1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust,no_run
use gcon::{Client, Game};

#[tokio::main]
async fn main() -> Result<(), gcon::Error> {
    let client = Client::new(Game::OpenArena, "127.0.0.1", "gcon-test");

    let name = client.quote("Anarki")?;
    let output = client.command(&format!("kick {name}")).await?;
    println!("{output}");

    let status = client.status().await?;
    println!("{:?} on {:?}", status.name, status.map);
    for player in status.players {
        println!("{} ({:?} points)", player.name, player.score);
    }
    Ok(())
}
```

Without a port, **`Client::new`** uses the game's default port.
**`Client::with_timeout`** replaces the default reply timeout of 5 seconds.

## Cargo features

Each protocol family is one feature.
At least one must be on.

| Feature | Default | Enables |
| --- | --- | --- |
| **`quake`** | on | The Quake 3 engine games, Quake 2 and QuakeWorld |
| **`goldsrc`** | on | The GoldSrc games |
| **`source`** | on | The Source games |
| **`battleye`** | on | Arma 2, Arma 3 and DayZ |

Build one family alone:

```toml
[dependencies]
gcon = { version = "0.1", default-features = false, features = ["quake"] }
```

## Supported games

The default port is UDP, and for Source also TCP for RCON.

| Game | Variant | Family | Default port | State |
| --- | --- | --- | --- | --- |
| OpenArena | `Game::OpenArena` | Quake | 27960 | verified |
| Quake 3 | `Game::Quake3` | Quake | 27960 | verified |
| Quake 2 | `Game::Quake2` | Quake | 27910 | verified |
| QuakeWorld | `Game::QuakeWorld` | Quake | 27500 | verified |
| QuakeWorld on MVDSV | `Game::QuakeWorldMvdsv` | Quake | 27500 | verified |
| Return to Castle Wolfenstein | `Game::ReturnToCastleWolfenstein` | Quake | 27960 | source-checked |
| Enemy Territory | `Game::EnemyTerritory` | Quake | 27960 | source-checked |
| Jedi Academy | `Game::JediAcademy` | Quake | 29070 | source-checked |
| Jedi Outcast | `Game::JediOutcast` | Quake | 28070 | untested |
| Urban Terror | `Game::UrbanTerror` | Quake | 27960 | untested |
| Tremulous | `Game::Tremulous` | Quake | 30720 | untested |
| Smokin' Guns | `Game::SmokinGuns` | Quake | 27960 | untested |
| Star Trek Elite Force | `Game::EliteForce` | Quake | 27960 | untested |
| Soldier of Fortune 2 | `Game::SoldierOfFortune2` | Quake | 20100 | untested |
| Call of Duty | `Game::CallOfDuty` | Quake | 28960 | untested |
| Call of Duty United Offensive | `Game::CallOfDutyUnitedOffensive` | Quake | 28960 | untested |
| Medal of Honor Allied Assault | `Game::MedalOfHonorAlliedAssault` | Quake | 12203 | untested |
| Other Quake 3 engine games | `Game::OtherIdTech3` | Quake | 27960 | untested |
| Half-Life | `Game::HalfLife` | GoldSrc | 27015 | verified |
| Counter-Strike 1.6 | `Game::CounterStrike16` | GoldSrc | 27015 | verified |
| Condition Zero | `Game::ConditionZero` | GoldSrc | 27015 | verified |
| Day of Defeat | `Game::DayOfDefeat` | GoldSrc | 27015 | verified |
| Team Fortress Classic | `Game::TeamFortressClassic` | GoldSrc | 27015 | verified |
| Other GoldSrc games | `Game::OtherGoldSrc` | GoldSrc | 27015 | source-checked |
| Counter-Strike: Source | `Game::CounterStrikeSource` | Source | 27015 | verified |
| Half-Life 2: Deathmatch | `Game::HalfLife2Deathmatch` | Source | 27015 | verified |
| Day of Defeat: Source | `Game::DayOfDefeatSource` | Source | 27015 | spec-checked |
| Team Fortress 2 | `Game::TeamFortress2` | Source | 27015 | spec-checked |
| Garry's Mod | `Game::GarrysMod` | Source | 27015 | spec-checked |
| Left 4 Dead 2 | `Game::Left4Dead2` | Source | 27015 | spec-checked |
| Counter-Strike: Global Offensive | `Game::CounterStrikeGlobalOffensive` | Source | 27015 | spec-checked |
| Counter-Strike 2 | `Game::CounterStrike2` | Source | 27015 | spec-checked |
| Other Source games | `Game::OtherSource` | Source | 27015 | spec-checked |
| Arma 2 | `Game::Arma2` | BattlEye | 2302 | verified |
| Arma 3 | `Game::Arma3` | BattlEye | none | verified |
| DayZ | `Game::DayZ` | BattlEye | none | spec-checked |

| State | Meaning |
| --- | --- |
| **verified** | The opt-in tests pass against a real server. [Run the tests](#run-the-tests) names the target for each game. |
| **source-checked** | The packet format and reply strings were read in engine source. No server was run. The rows marked `unverified` in the Quake page were not read, for example the Jedi Outcast dialect. For other GoldSrc games this covers RCON only, and their `status()` follows the Valve Developer Wiki. |
| **spec-checked** | Coded from Valve's wiki, Valve's public SDK, BattlEye's protocol text, raw probes and published captures, not from engine source. No server was run. |
| **untested** | The values are assumed. |

Each family page lists every value, where it came from, the servers it was verified on and what is still open:

- [Quake](https://github.com/no42-org/gcon/blob/main/docs/quake.md)
- [GoldSrc](https://github.com/no42-org/gcon/blob/main/docs/goldsrc.md)
- [Source](https://github.com/no42-org/gcon/blob/main/docs/source.md)
- [BattlEye](https://github.com/no42-org/gcon/blob/main/docs/battleye.md)

## Limits and caveats

> **Warning:** The password travels in clear text, except with `Game::QuakeWorldMvdsv`.
> Anyone on the network path can read it.
> A GoldSrc server also writes it to its own log.
> Replies carry no proof of origin.
> Someone who can forge the server's address can set the password latch, fake a status or fake a line in `Client::events`.

### All games

- Keep one **`Client`** per server and clone it.
  All clones share one queue, one pacing clock and one password latch.
- gcon never sends a command twice.
  After `Error::Timeout` the command may still have run.
- Pass every player name through **`Client::quote`**.
  Where a name cannot be quoted, `quote` refuses it, and you address the player by number.
- The client spaces its sends to one server.
  A call can wait for the gap before it sends.
- A rejected password latches the client: it sends no more commands.
  The latch never clears.
  Make a new `Client` once the password is fixed.
  `status` still works, except on BattlEye.
- Output that looks like the server's rejection line also sets the latch, because the protocol cannot tell the two apart.
  The family sections say which output that is.

### Limits

gcon checks the password and the command before it sends anything.
A value outside these limits is `Error::Invalid`.

| Games | Password | Command | Gap before a command | Gap before a status query |
| --- | --- | --- | --- | --- |
| Quake 3 engine games | Printable ASCII without a space, `"`, `%`, `//` or `/*` | No control character. The line `rcon <password> <command>` is at most 1023 bytes. | 1000 ms | 1000 ms |
| Quake 2, QuakeWorld | Printable ASCII without a space, `"`, `//` or `/*` | As for Quake 3 | 600 ms | 600 ms |
| QuakeWorld on MVDSV | Any character up to U+00FF | As for Quake 3, and at most 78 words. No word that starts with `"` or `//`. No `ÿ`. | 600 ms | 600 ms |
| GoldSrc | No `"`, line break or NUL | No control character. The request datagram is at most 514 bytes. | 1500 ms | 1500 ms |
| Source | 1 to 1010 bytes without NUL | 1 to 510 bytes without a control character | 100 ms | 1500 ms |
| BattlEye | 1 to 32 bytes without a control character | 1 to 1,391 bytes without a control character | 100 ms | 100 ms |

### Errors

| Error | Meaning | Probable cause | Recovery |
| --- | --- | --- | --- |
| **`Error::Timeout`** | No reply, or no complete reply, was seen in time. | The server is down or unreachable. The port is wrong. The server dropped the request above a rate limit. | The command may still have run. Check the server's state before you send it again. |
| **`Error::Auth`** | The server rejected the password, has none set, or the client has none. | A wrong password. A banned address on GoldSrc or Source. On MVDSV also the wrong variant, a clock more than 60 seconds off, or the rcon limit. | Fix the password and make a new `Client`. On QuakeWorld send the command again. |
| **`Error::Protocol`** | A reply arrived that cannot be decoded or was not expected. | A stale GoldSrc challenge. Malformed or stray reply data. | Check that the `Game` variant matches the server, then send again. |
| **`Error::Io`** | The local operating system refused a socket operation. | The `ErrorKind` inside names it. | Fix the local cause. |
| **`Error::Invalid`** | The input cannot be sent to this game. Nothing was sent. | A password or command outside the limits above. A value `quote` refuses. An Arma 3 or DayZ address without a port. | The text says why. It never holds the password. |

### Quake family

Quoting:

- Quake 2 and QuakeWorld drop quotes, so there `quote` refuses a value that would split the command.
- Elite Force, Soldier of Fortune 2 and Medal of Honor get the same strict rule, because their quoting is unverified.
- There a name with a space, `"`, `;`, `$`, `//` or `/*` is refused, so address that player by client number.

Passwords:

- Quake 2 and QuakeWorld cannot tell a missing server password from a wrong one.
  Both return `Error::Auth`.
- A Quake 2 client then sends no more commands.
- A QuakeWorld client has no latch.
  The next command asks the server again.
- Elsewhere in the family, a reply whose whole text is the rejection line sets the latch.

Pacing:

- The gap is 1000 ms for every Quake 3 engine game, the Jedi games included, because ioquake3 drops requests above one per second per address.
- Medal of Honor Allied Assault also gets 1000 ms, because it is untested.
- id's Quake 3 1.32b and old ioquake3 builds drop an rcon command that follows any other within 500 ms, whoever sent it.
  One client stays clear of that.
  Two programs that send to one such server at the same moment can lose a command, which shows as a timeout.
- The gap is 600 ms for Quake 2 and QuakeWorld.

Command text:

- ioquake3-based servers replace a `%` or a non-ASCII character in a command with `.`.
- id's Quake 3 1.32b reads a non-ASCII character outside quotes as a space instead, so it splits a word.
- Quake 2 and id's QuakeWorld server do the same, also inside quotes.
- gcon refuses such a password, but sends such a command as given.
- The servers read `//` outside quotes as the start of a comment, so `say see http://example.org` arrives as `say see http:`.

Output:

- A command's output ends after 100 ms without a datagram.
  Output that pauses for longer is cut, and the call still returns it as complete.
- **`gcon::strip_colors`** removes color codes, a `^` followed by an ASCII letter or digit, from game text.

### QuakeWorld on MVDSV

MVDSV, the common QuakeWorld server, refuses a plain password unless its `sv_crypt_rcon` is 0, and 1 is the default.

| Server setting | Variant |
| --- | --- |
| `sv_crypt_rcon 1` | `Game::QuakeWorldMvdsv` |
| `sv_crypt_rcon 0` | `Game::QuakeWorld` |

The server cannot be asked which setting it has.
The wrong variant fails every command as a wrong password.
So does a clock that differs from the server's by more than 60 seconds.

Password:

- `Game::QuakeWorldMvdsv` sends a SHA-1 digest of the password, the command and the time, and never the password itself.
- The password is not on the request line, so it may hold a space or any other character up to U+00FF.
  A character above U+00FF is `Error::Invalid`.
- A control character such as a tab is taken too, although a command and a plain password cannot hold one.
- A character outside ASCII is hashed as its Latin-1 byte, so `ö` is the byte 0xF6.
  A `server.cfg` saved as UTF-8 holds two other bytes for it, and the password does not match.
- The digest does not protect the session.
  Anyone who reads a request can send it again for 60 seconds, and can test guessed passwords against it offline.

Commands:

- This variant refuses, with `Error::Invalid`, a command with a word that starts with `"` or `//`, with the character `ÿ`, or with more than 78 words.
  MVDSV answers each of them as it answers a wrong password.
- MVDSV answers 5 rcon requests per second from all senders together, and a request with a wrong password counts.
- One client sends at most 2 in a second, so three or more programs that send to one server can pass the limit.
- A command above the limit fails with `Error::Auth` although the password is right.
  Send it again a second later.

### GoldSrc

Bans and the latch:

- A GoldSrc server bans an address for good after a few wrong passwords in a row, 5 in 30 seconds by ReHLDS's source.
  In the lab ReHLDS and Valve's HLDS answered six and banned on the seventh.
- ReHLDS and Valve's HLDS count them per address and port, and the ban then covers the whole address.
- gcon uses a new local port for each exchange, so gcon alone does not reach that limit.
  A NAT may keep one port.
  So gcon still sends a rejected password once and then latches.
- A reply whose first datagram starts with the line `Bad rcon_password.` sets the latch.

The server log:

- A GoldSrc server writes the RCON password to its own log.
- ReHLDS does so unless `sv_rcon_condebug` is 0, and it defaults to 1.
- Valve's HLDS writes every `rcon` line to its console, password included.

Packets and pacing:

- A command costs two packets and status up to four.
- A status query has 2 seconds for all of them and is not repeated.
- ReHLDS and Valve's HLDS drop packets above 180 per minute per address, so the gap is 1500 ms.
  Two programs on one address share that budget.

Commands and output:

- `//` outside quotes cuts a command.
- Output of an alias or `exec` does not come back.
- A command's output ends after 100 ms without a datagram.
  Output that pauses for longer is cut, and the call still returns it as complete.
- A lost packet of a long reply leaves a hole in the text, and gcon cannot tell.
- Status has no ping and no variables.

### Source

Connection and password:

- Source RCON keeps one TCP connection per client and opens it again when the server closed it.
- A rejected password is sent once.
  A server without a password counts as a rejection too.
- Source answers the password apart from any output, so output never latches.
- A server that closes the connection right after the password gives `Error::Auth`.
  That can be a ban.
  The next command tries again.
- Source 1 bans after 5 wrong passwords in 30 seconds or 10 in total.
  CS2 locks an address out after 5 until it restarts.
- The server logs every command with the sender's address.

Replies:

- A reply ends when the server answers an end marker.
- A long reply that is still arriving at the timeout is returned cut, as `Ok`.
- A server that never answers the marker makes every command take the whole timeout, 5 seconds by default.
  `Client::with_timeout` sets that bound.
- `changelevel` returns its reply even when the server then drops the connection.
- `Error::Timeout` means no reply packet was seen, also when the server closed the connection first.

Sizes:

- A Source server ignores a command over 510 bytes.
- It closes the connection for a packet over 1024 bytes and may ban the address.
- gcon refuses a command over 510 bytes and a password over 1010 bytes, which keeps every packet within 1024 bytes.

Command text:

- `;` splits a command line.
- Outside quotes a Source server splits a word at every byte above 127, so a name such as `Jörg` arrives in pieces.
  Put player names through `quote`.
- A name with a double quote cannot be quoted.
  Use the player's `#userid`.

CS:GO and CS2:

- Both need `-usercon` on the server's command line.
- CS2 can repeat old output after another RCON client disconnects.
  Use one client per server.

Status:

- Compressed A2S replies of very old servers are not supported.
- Split status replies of old Counter-Strike: Source servers with protocol 7 are not supported.
- A server that hides its players, such as CS:GO with `host_players_show 0`, gives a status with an empty player list after 2 seconds.

### BattlEye

Arma 2, Arma 3 and DayZ keep a session in the background.

- The session starts at the first command, status call or event read, and logs in again after a loss.
- A keep-alive goes out 30 seconds after the last command packet.
- `status` has no public query there, so it sends `players` and needs the password.
- A command that gets no complete answer is not sent again, and the session is set up anew.
- A call waits up to the client's timeout for the login, and then the command's own timeout counts from its send.
- The server shows each login in its console and to every other RCon client.
- Arma 3 and DayZ have no default port.
  Give the `RConPort` of the server, as in `192.168.1.20:2310`, or every call is `Error::Invalid`.

A BattlEye server pushes console lines, such as joins and chat.
**`Client::events`** returns them as a stream:

```rust,no_run
# #[cfg(feature = "battleye")]
use gcon::{Client, Event, Game};

# #[cfg(feature = "battleye")]
#[tokio::main]
async fn main() {
    let client = Client::new(Game::Arma3, "127.0.0.1:2310", "secret");
    let mut events = client.events();
    while let Some(event) = events.next().await {
        match event {
            Event::Line(line) => println!("{line}"),
            Event::Missed(n) => println!("{n} lines were dropped"),
            _ => {}
        }
    }
}
# #[cfg(not(feature = "battleye"))]
# fn main() {}
```

- The first `next` starts the session.
- `next` returns `None` once the server has refused the password.
- It returns `None` at once for an address the client cannot use, such as one without a port.

## Run the tests

| Target | Does |
| --- | --- |
| **`make setup`** | Installs the pinned tools from `mise.toml`. Needs [mise](https://mise.jdx.dev). |
| **`make check`** | The gate: format check, clippy, workflow lint, secret scan, all tests and a release build. Clippy and the tests also run for each feature alone. |
| **`make test`** | Runs the tests that need no server. |
| **`make build`** | Builds the crate in release mode. |
| **`make msrv`** | Checks the crate on Rust 1.85, its declared `rust-version`. |
| **`make integration`** | Runs the tests against a real OpenArena server in Docker. |
| **`make quake`**, **`make hlds`**, **`make srcds`**, **`make battleye`** | Run the tests against a server that you start yourself. |

`make help` lists every target.

### Test against OpenArena in Docker

This needs Docker.

```sh
make integration
```

Expected output:

```text
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

The server drops requests above a burst of 10 and then one per second per address.
The tests run one at a time to stay under that limit.
**`GCON_OPENARENA`** names another server address than `127.0.0.1:27960`.

### Test against your own server

Start the server, set the variables and run the target:

```sh
GCON_QUAKE_GAME=Quake2 GCON_QUAKE_ADDRESS=192.168.1.20:27910 GCON_QUAKE_PASSWORD=secret make quake
```

| Target | Verified games | Set up the server | What the tests do on the server |
| --- | --- | --- | --- |
| **`make quake`** | Quake 3, Quake 2, QuakeWorld | [Quake](https://github.com/no42-org/gcon/blob/main/docs/quake.md#set-up-a-server-for-make-quake) | On Quake 3 one test adds two bots and kicks every bot again. |
| **`make hlds`** | The five named GoldSrc games | [GoldSrc](https://github.com/no42-org/gcon/blob/main/docs/goldsrc.md#set-up-a-server-for-make-hlds) | They send `echo`, an unknown command, `cvarlist` and a status query. |
| **`make srcds`** | Half-Life 2: Deathmatch, Counter-Strike: Source | [Source](https://github.com/no42-org/gcon/blob/main/docs/source.md#set-up-a-server-for-make-srcds) | All command steps run on one client, so a wrong password is sent only once. |
| **`make battleye`** | Arma 2, Arma 3 | [BattlEye](https://github.com/no42-org/gcon/blob/main/docs/battleye.md#set-up-a-server-for-make-battleye) | One client sends one `say -1 gcon test`, which every player sees. |

`make integration` verifies OpenArena.
No target sends a wrong password on purpose.
A GoldSrc or Source server counts it toward a ban, and a lockout on a BattlEye server is not ruled out.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| **`GCON_QUAKE_ADDRESS`** | address | required | The Quake server. |
| **`GCON_QUAKE_PASSWORD`** | string | required | Its RCON password. |
| **`GCON_QUAKE_GAME`** | `Game` variant | `Quake3` | `Quake3`, `Quake2`, `QuakeWorld` or `QuakeWorldMvdsv`. |
| **`GCON_QUAKE_MAP`** | string | `q3dm17`, `q2dm1` or `dm4` | The map the server runs. |
| **`GCON_HLDS_ADDRESS`** | address | required | The GoldSrc server. |
| **`GCON_HLDS_PASSWORD`** | string | required | Its RCON password. |
| **`GCON_SRCDS_ADDRESS`** | address | required | The Source server. |
| **`GCON_SRCDS_PASSWORD`** | string | required | Its RCON password. |
| **`GCON_SRCDS_GAME`** | `Game` variant | `OtherSource` | Any Source variant, such as `CounterStrike2`. |
| **`GCON_BATTLEYE_ADDRESS`** | address | required | The BattlEye server. Arma 3 and DayZ need the `RConPort` in it. |
| **`GCON_BATTLEYE_PASSWORD`** | string | required | Its RCon password. |
| **`GCON_BATTLEYE_GAME`** | `Game` variant | `Arma3` | `Arma2`, `Arma3` or `DayZ`. |

## Contribute

- [CONTRIBUTING.md](https://github.com/no42-org/gcon/blob/main/CONTRIBUTING.md) has the commit rules, the DCO sign-off and the AI-assistance policy.
- [SECURITY.md](https://github.com/no42-org/gcon/blob/main/SECURITY.md) says how to report a vulnerability in private.
- [SUPPORT.md](https://github.com/no42-org/gcon/blob/main/SUPPORT.md) says where questions go.
- [RELEASING.md](https://github.com/no42-org/gcon/blob/main/RELEASING.md) says how a release is cut and how to verify its signature.

## Support

gcon is free and open source under the MIT license, and it stays that way.
A one-time donation helps to keep it maintained: releases, dependency updates and tests against real game servers.

- [GitHub Sponsors](https://github.com/sponsors/indigo423)
- [Ko-fi](https://ko-fi.com/indigo423)
- [SPONSORS.md](https://github.com/no42-org/gcon/blob/main/SPONSORS.md) thanks the people who helped.

## License

MIT, see [LICENSE](https://github.com/no42-org/gcon/blob/main/LICENSE).
