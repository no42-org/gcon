# gcon

RCON client library for retro game servers, written in Rust.
It sends console commands and reads server status over UDP.

The Quake family and the GoldSrc family are supported in this version.
Source and BattlEye are planned.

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
| Quake 3 | `Game::Quake3` | source-checked |
| Return to Castle Wolfenstein | `Game::ReturnToCastleWolfenstein` | source-checked |
| Enemy Territory | `Game::EnemyTerritory` | source-checked |
| Jedi Academy | `Game::JediAcademy` | source-checked |
| Quake 2 | `Game::Quake2` | source-checked |
| QuakeWorld | `Game::QuakeWorld` | source-checked |
| Half-Life | `Game::HalfLife` | source-checked |
| Counter-Strike 1.6 | `Game::CounterStrike16` | source-checked |
| Condition Zero | `Game::ConditionZero` | source-checked |
| Day of Defeat | `Game::DayOfDefeat` | source-checked |
| Team Fortress Classic | `Game::TeamFortressClassic` | source-checked |
| Other GoldSrc games | `Game::OtherGoldSrc` | source-checked |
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

- **verified**: `make integration` passes against a real server.
- **source-checked**: the packet format and reply strings were read in engine source. No server was run.
  The rows marked `unverified` in `docs/quake-dialects.md` were not read, for example the name, map and max-players keys.
  For GoldSrc this covers RCON only.
  GoldSrc `status()` follows the Valve Developer Wiki and is unverified.
  It is unknown whether a server with `sv_lan 1` answers the status query.
- **untested**: the values are assumed.

`docs/quake-dialects.md` and `docs/goldsrc.md` list every value and where it came from.
The verified server is the `openarena-server` package of Debian 13, started on the map `oa_dm1`.

## What to know

The password travels in clear text.
Anyone on the network path can read it.

`Error::Timeout` means no reply was seen.
The command may still have run.
gcon never sends a command twice.

Keep one `Client` per server and clone it.
All clones share one queue, one pacing clock and one password latch.

Pass every player name through `Client::quote`.
Quake 2 and QuakeWorld drop quotes, so there `quote` refuses a value that would split the command.
Elite Force, Soldier of Fortune 2 and Medal of Honor get the same strict rule, because their quoting is unverified.
There a name with a space, `"`, `;`, `$`, `//` or `/*` is refused, so address that player by client number.

Quake 2 and QuakeWorld cannot tell a missing server password from a wrong one.
Both return `Error::Auth`, and the client then sends no more commands.
`status` still works.

The password latch never clears.
Make a new `Client` once the password is fixed.
Output that looks like the server's rejection line also sets the latch, because the protocol cannot tell the two apart.
For the Quake family that is a reply whose whole text is the line.
For GoldSrc it is a reply whose first datagram starts with the line `Bad rcon_password.`.
Replies carry no proof of origin, so someone who can forge the server's address can set the latch or fake a status.

The client spaces its sends to one server.
The gap is 1000 ms for every Quake 3 engine game, the Jedi games included, because ioquake3 drops requests above one per second per address.
Medal of Honor Allied Assault also gets 1000 ms, because it is untested.
The gap is 600 ms for Quake 2 and QuakeWorld.
A call can wait for the gap before it sends.

ioquake3-based servers replace a `%` or a non-ASCII character in a command with `.`.
gcon refuses such a password, but sends such a command as given.
The servers also read `//` outside quotes as the start of a comment, so `say see http://example.org` arrives as `say see http:`.
A Quake-family password must be printable ASCII without a space, `"`, `//` or `/*`.
A GoldSrc password cannot hold `"`, a line break or NUL.

A GoldSrc server bans an address for good after 5 wrong passwords in 30 seconds.
ReHLDS counts them per address and port.
gcon uses a new local port for each exchange, so on ReHLDS gcon alone does not reach that limit.
Valve's closed build is unchecked, and a NAT may keep one port.
So gcon still sends a rejected password once and then latches.

A GoldSrc server writes the RCON password to its own log.
ReHLDS does so unless `sv_rcon_condebug` is 0, and it defaults to 1.

A GoldSrc command costs two packets and status up to four.
A GoldSrc status query has 2 seconds for all of them and is not repeated.
The server drops packets above 180 per minute per address, so the gap is 1500 ms.
Two programs on one address share that budget.

`//` outside quotes cuts a GoldSrc command too.
Output of an alias or `exec` does not come back.
GoldSrc status has no ping and no variables.

A command's output ends after 100 ms without a datagram.
Output that pauses for longer is cut, and the call still returns it as complete.
A lost packet of a long GoldSrc reply leaves a hole in the text, and gcon cannot tell.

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

Run the tests against a GoldSrc server that you start yourself.
Set `GCON_HLDS_ADDRESS` to its address and `GCON_HLDS_PASSWORD` to its RCON password:

```sh
GCON_HLDS_ADDRESS=192.168.1.20:27015 GCON_HLDS_PASSWORD=secret make hlds
```

The tests never send a wrong password, because a real server counts it toward a ban.
