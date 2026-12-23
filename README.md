# gcon

RCON client library for retro game servers, written in Rust.
It sends console commands and reads server status over UDP.
Source RCON runs over TCP.

The Quake, GoldSrc, Source and BattlEye families are supported in this version.

## Run a command and read the status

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

## Supported games

| Game | Variant | State |
| --- | --- | --- |
| OpenArena | `Game::OpenArena` | verified |
| Quake 3 | `Game::Quake3` | verified |
| Return to Castle Wolfenstein | `Game::ReturnToCastleWolfenstein` | source-checked |
| Enemy Territory | `Game::EnemyTerritory` | source-checked |
| Jedi Academy | `Game::JediAcademy` | source-checked |
| Quake 2 | `Game::Quake2` | verified |
| QuakeWorld | `Game::QuakeWorld` | verified |
| QuakeWorld on MVDSV | `Game::QuakeWorldMvdsv` | verified |
| Half-Life | `Game::HalfLife` | verified |
| Counter-Strike 1.6 | `Game::CounterStrike16` | verified |
| Condition Zero | `Game::ConditionZero` | verified |
| Day of Defeat | `Game::DayOfDefeat` | verified |
| Team Fortress Classic | `Game::TeamFortressClassic` | verified |
| Other GoldSrc games | `Game::OtherGoldSrc` | source-checked |
| Counter-Strike: Source | `Game::CounterStrikeSource` | verified |
| Day of Defeat: Source | `Game::DayOfDefeatSource` | spec-checked |
| Team Fortress 2 | `Game::TeamFortress2` | spec-checked |
| Half-Life 2: Deathmatch | `Game::HalfLife2Deathmatch` | verified |
| Garry's Mod | `Game::GarrysMod` | spec-checked |
| Left 4 Dead 2 | `Game::Left4Dead2` | spec-checked |
| Counter-Strike: Global Offensive | `Game::CounterStrikeGlobalOffensive` | spec-checked |
| Counter-Strike 2 | `Game::CounterStrike2` | spec-checked |
| Other Source games | `Game::OtherSource` | spec-checked |
| Arma 2 | `Game::Arma2` | verified |
| Arma 3 | `Game::Arma3` | verified |
| DayZ | `Game::DayZ` | spec-checked |
| Jedi Outcast | `Game::JediOutcast` | untested |
| Urban Terror | `Game::UrbanTerror` | untested |
| Tremulous | `Game::Tremulous` | untested |
| Smokin' Guns | `Game::SmokinGuns` | untested |
| Star Trek Elite Force | `Game::EliteForce` | untested |
| Soldier of Fortune 2 | `Game::SoldierOfFortune2` | untested |
| Call of Duty | `Game::CallOfDuty` | untested |
| Call of Duty United Offensive | `Game::CallOfDutyUnitedOffensive` | untested |
| Medal of Honor Allied Assault | `Game::MedalOfHonorAlliedAssault` | untested |
| Other Quake 3 engine games | `Game::OtherIdTech3` | untested |

States:

- **verified**: the opt-in tests pass against a real server, `make integration` for OpenArena, `make quake` for Quake 3, Quake 2 and QuakeWorld, `make hlds` for the GoldSrc games, `make srcds` for Half-Life 2: Deathmatch and Counter-Strike: Source, and `make battleye` for Arma 2 and Arma 3.
- **source-checked**: the packet format and reply strings were read in engine source. No server was run.
  The rows marked `unverified` in `docs/quake-dialects.md` were not read, for example the Jedi Outcast dialect.
  For other GoldSrc games this covers RCON only, and their `status()` follows the Valve Developer Wiki.
- **spec-checked**: coded from Valve's wiki, Valve's public SDK, BattlEye's protocol text, raw probes and published captures, not from engine source.
  No server was run.
- **untested**: the values are assumed.

`docs/quake-dialects.md`, `docs/goldsrc.md`, `docs/source.md` and `docs/battleye.md` list every value and where it came from.
The verified OpenArena server is the `openarena-server` package of Debian 13, started on the map `oa_dm1`.
The verified Quake 3 servers are id's 1.32b for Linux and two ioquake3 builds, of 2009 and 2013.
Their status query was read with two bots on the server.
The verified Quake 2 servers are id's 3.20 for Linux and Yamagi Quake II 8.50.
The verified QuakeWorld servers are id's `qwsv` 2.30 and MVDSV 1.11.
MVDSV ran once with `sv_crypt_rcon 0` for `Game::QuakeWorld` and once with its defaults for `Game::QuakeWorldMvdsv`.
No player was on the Quake 2 and QuakeWorld servers, so their player lines are still read from source only.
The verified GoldSrc servers are Valve's HLDS for Linux, build 10211, with each of the five games, and ReHLDS 3.15.0.896 and Valve's older build 8684 with Counter-Strike 1.6.
Its status query was read with five Condition Zero bots on the server, and it also answers with `sv_lan 1`.
The verified Source servers are Valve's Half-Life 2: Deathmatch and Counter-Strike: Source dedicated servers for Linux, builds 11345306 and 11345315.
No player was on them, so the player list of a Source status query is still unverified.
The verified Arma 3 server is the Linux build 2.22.154089 with BattlEye 1.221.
The verified Arma 2 server is Operation Arrowhead 1.64.144629 with BattlEye 1.219, run under Wine.
Both ran without a mission and without players, and `docs/battleye.md` lists what that leaves open.

## What to know

The password travels in clear text, except with `Game::QuakeWorldMvdsv`.
Anyone on the network path can read it.

`Error::Timeout` means no reply was seen.
The command may still have run.
gcon never sends a command twice.

A Source reply ends when the server answers an end marker.
A long reply that is still arriving at the timeout is returned cut, as `Ok`.
A server that never answers the marker makes every command take the whole timeout, 5 seconds by default.
`Client::with_timeout` sets that bound.

Keep one `Client` per server and clone it.
All clones share one queue, one pacing clock and one password latch.

Pass every player name through `Client::quote`.
Quake 2 and QuakeWorld drop quotes, so there `quote` refuses a value that would split the command.
Elite Force, Soldier of Fortune 2 and Medal of Honor get the same strict rule, because their quoting is unverified.
There a name with a space, `"`, `;`, `$`, `//` or `/*` is refused, so address that player by client number.

Quake 2 and QuakeWorld cannot tell a missing server password from a wrong one.
Both return `Error::Auth`.
A Quake 2 client then sends no more commands.
For a QuakeWorld client the next command asks the server again, see the latch below.
`status` still works.

MVDSV, the common QuakeWorld server, refuses a plain password unless its `sv_crypt_rcon` is 0, and 1 is the default.
Use `Game::QuakeWorldMvdsv` for an MVDSV server with `sv_crypt_rcon 1`, and `Game::QuakeWorld` for one with 0.
`Game::QuakeWorldMvdsv` sends a SHA-1 digest of the password, the command and the time, and never the password itself.
So this variant takes a password with a space or any other character up to U+00FF, because the password is not on the request line.
A character above U+00FF is `Error::Invalid`.
A control character such as a tab is taken too, although a command and a plain password cannot hold one.
A character outside ASCII is hashed as its Latin-1 byte, so `ö` is the byte 0xF6.
A `server.cfg` saved as UTF-8 holds two other bytes for it, and the password does not match.
The digest does not protect the session.
Anyone who reads a request can send it again for 60 seconds, and can test guessed passwords against it offline.
The server cannot be asked which setting it has, and the wrong variant fails every command as a wrong password.
So does a clock that differs from the server's by more than 60 seconds.
This variant refuses, with `Error::Invalid`, a command with a word that starts with `"` or `//`, with the character `ÿ`, or with more than 78 words.
MVDSV answers each of them as it answers a wrong password.

The password latch never clears.
Make a new `Client` once the password is fixed.
A QuakeWorld client is the exception and has no latch.
A rejected password is `Error::Auth` there, and the next command asks the server again.
Output that looks like the server's rejection line also sets the latch, because the protocol cannot tell the two apart.
For the Quake family, QuakeWorld excepted, that is a reply whose whole text is the line.
For GoldSrc it is a reply whose first datagram starts with the line `Bad rcon_password.`.
Source answers the password apart from any output, so output never latches there.
Replies carry no proof of origin, so someone who can forge the server's address can set the latch, fake a status or fake a line in `Client::events`.

The client spaces its sends to one server.
The gap is 1000 ms for every Quake 3 engine game, the Jedi games included, because ioquake3 drops requests above one per second per address.
Medal of Honor Allied Assault also gets 1000 ms, because it is untested.
id's Quake 3 1.32b and old ioquake3 builds drop an rcon command that follows any other within 500 ms, whoever sent it.
One client stays clear of that, but two programs that send to one such server at the same moment can lose a command, which shows as a timeout.
The gap is 600 ms for Quake 2 and QuakeWorld.
MVDSV answers 5 rcon requests per second from all senders together, and a request with a wrong password counts.
One client sends at most 2 in a second, so three or more programs that send to one server can pass the limit.
A command above it fails with `Error::Auth` although the password is right.
Send it again a second later.
Source commands are 100 ms apart, and Source status queries 1500 ms.
A call can wait for the gap before it sends.

ioquake3-based servers replace a `%` or a non-ASCII character in a command with `.`.
id's Quake 3 1.32b reads a non-ASCII character outside quotes as a space instead, so it splits a word.
Quake 2 and id's QuakeWorld server do the same, also inside quotes.
gcon refuses such a password, but sends such a command as given.
The servers also read `//` outside quotes as the start of a comment, so `say see http://example.org` arrives as `say see http:`.
A Quake-family password that goes on the request line must be printable ASCII without a space, `"`, `//` or `/*`.
`Game::QuakeWorldMvdsv` hashes the password instead, and the paragraph on MVDSV above says what it takes.
A GoldSrc password cannot hold `"`, a line break or NUL.

A GoldSrc server bans an address for good after a few wrong passwords in a row, 5 in 30 seconds by ReHLDS's source.
In the lab ReHLDS and Valve's HLDS answered six and banned on the seventh.
ReHLDS and Valve's HLDS count them per address and port, and the ban then covers the whole address.
gcon uses a new local port for each exchange, so gcon alone does not reach that limit.
A NAT may keep one port.
So gcon still sends a rejected password once and then latches.

A GoldSrc server writes the RCON password to its own log.
ReHLDS does so unless `sv_rcon_condebug` is 0, and it defaults to 1.
Valve's HLDS writes every `rcon` line to its console, password included.

A GoldSrc command costs two packets and status up to four.
A GoldSrc status query has 2 seconds for all of them and is not repeated.
ReHLDS and Valve's HLDS drop packets above 180 per minute per address, so the gap is 1500 ms.
Two programs on one address share that budget.

`//` outside quotes cuts a GoldSrc command too.
Output of an alias or `exec` does not come back.
GoldSrc status has no ping and no variables.

A Quake-family or GoldSrc command's output ends after 100 ms without a datagram.
Output that pauses for longer is cut, and the call still returns it as complete.
A lost packet of a long GoldSrc reply leaves a hole in the text, and gcon cannot tell.

Source RCON keeps one TCP connection per client and opens it again when the server closed it.
A rejected password is sent once.
A server without a password counts as a rejection too.
A server that closes the connection right after the password gives `Error::Auth`.
That can be a ban.
The next command tries again.
Source 1 bans after 5 wrong passwords in 30 seconds or 10 in total.
CS2 locks an address out after 5 until it restarts.

A Source server ignores a command over 510 bytes.
It closes the connection for a packet over 1024 bytes and may ban the address.
gcon refuses a command over 510 bytes and a password over 1010 bytes before it sends anything.
That keeps every packet within 1024 bytes.
`changelevel` returns its reply even when the server then drops the connection.
A Source `Error::Timeout` means no reply packet was seen, also when the server closed the connection first.
The command may have run, and gcon never sends it twice.

CS:GO and CS2 need `-usercon` on the server's command line.
CS2 can repeat old output after another RCON client disconnects.
Use one client per server.
The server logs every command with the sender's address.

`;` splits a Source command line.
Outside quotes a Source server splits a word at every byte above 127, so a name such as `Jörg` arrives in pieces.
Put player names through `quote`.
A name with a double quote cannot be quoted.
Use the player's `#userid`.

Compressed A2S replies of very old servers are not supported.
Split status replies of old Counter-Strike: Source servers with protocol 7 are not supported.
A server that hides its players, such as CS:GO with `host_players_show 0`, gives a status with an empty player list after 2 seconds.

BattlEye (Arma 2, Arma 3, DayZ) keeps a session in the background.
It starts at the first command, status call or event read, and logs in again after a loss.
A keep-alive goes out 30 seconds after the last command packet.
`status` has no public query there, so it sends `players` and needs the password.
A command that gets no complete answer is not sent again, and the session is set up anew.
The password is 1 to 32 bytes.
Arma 3 and DayZ have no default port.
Give the `RConPort` of the server, as in `192.168.1.20:2310`, or every call is `Error::Invalid`.
A call waits up to the client's timeout for the login, and then the command's own timeout counts from its send.
The server shows each login in its console and to every other RCon client.

A BattlEye server pushes console lines, such as joins and chat.
`Client::events` returns them as a stream:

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

The first `next` starts the session.
`next` returns `None` once the server has refused the password.
It returns `None` at once for an address the client cannot use, such as one without a port.

## Develop

Run the format check, clippy and all tests:

```sh
make check
```

Run the tests against a real OpenArena server in Docker.
This needs Docker:

```sh
make integration
```

The test run prints:

```text
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

The server drops requests above a burst of 10 and then one per second per address.
The integration tests run one at a time to stay under that limit.

Run the tests against a Quake 3, Quake 2 or QuakeWorld server that you start yourself.
Set `GCON_QUAKE_ADDRESS` to its address and `GCON_QUAKE_PASSWORD` to its RCON password.
Set `GCON_QUAKE_GAME` to `Quake3`, `Quake2`, `QuakeWorld` or `QuakeWorldMvdsv`.
Without it the tests use `Quake3`:

```sh
GCON_QUAKE_GAME=Quake2 GCON_QUAKE_ADDRESS=192.168.1.20:27910 GCON_QUAKE_PASSWORD=secret make quake
```

On Quake 3 one test adds two bots and kicks every bot again.
`docs/quake-dialects.md` shows how to start the server for them.

Run the tests against a GoldSrc server that you start yourself.
Set `GCON_HLDS_ADDRESS` to its address and `GCON_HLDS_PASSWORD` to its RCON password:

```sh
GCON_HLDS_ADDRESS=192.168.1.20:27015 GCON_HLDS_PASSWORD=secret make hlds
```

The tests never send a wrong password, because a real server counts it toward a ban.
`docs/goldsrc.md` shows how to start Valve's HLDS for them.

Run the tests against a Source server that you start yourself.
Set `GCON_SRCDS_ADDRESS` to its address and `GCON_SRCDS_PASSWORD` to its RCON password.
Set `GCON_SRCDS_GAME` to the `Game` variant, such as `CounterStrike2`.
Without it the tests use `OtherSource`:

```sh
GCON_SRCDS_ADDRESS=192.168.1.20:27015 GCON_SRCDS_PASSWORD=secret GCON_SRCDS_GAME=CounterStrike2 make srcds
```

All command steps run on one client, so a wrong password is sent only once.
The tests never send a wrong password on purpose.
`docs/source.md` shows how to start a small Half-Life 2: Deathmatch server for them.

Run the tests against a BattlEye server that you start yourself.
Set `GCON_BATTLEYE_ADDRESS` to its address and `GCON_BATTLEYE_PASSWORD` to its RCon password.
Arma 3 and DayZ need the `RConPort` in the address.
Set `GCON_BATTLEYE_GAME` to `Arma2`, `Arma3` or `DayZ`.
Without it the test uses `Arma3`:

```sh
GCON_BATTLEYE_ADDRESS=192.168.1.20:2310 GCON_BATTLEYE_PASSWORD=secret GCON_BATTLEYE_GAME=DayZ make battleye
```

The test runs on one client and sends one `say -1 gcon test`, which every player sees.
It never sends a wrong password, because a lockout on a real server is not ruled out.
`docs/battleye.md` shows the server setup.
