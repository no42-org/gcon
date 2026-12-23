# GoldSrc family

Half-Life 1, Counter-Strike 1.6, Condition Zero, Day of Defeat, Team Fortress Classic and other GoldSrc mods.
RCON runs over UDP.
Status runs over A2S on the same UDP port.

## Labels

Each fact has a label that says where it comes from:

- `source`: the file was read in ReHLDS source while writing this page, and the row quotes its file and function.
- `lab`: probed with `integration/goldsrc_probe.py` on the three servers under [Verified servers](#verified-servers).
- `unverified`: no source was read.

The client accepts every variant of an `unverified` fact, or fails closed.

## Sources

- ReHLDS, branch `master` at commit `8305936010ccd038af7665a17527df5c53965f58`, read on 2026-12-20.
  Paths are relative to `rehlds/` in `github.com/rehlds/ReHLDS`.
  Files read: `engine/sv_main.cpp`, `engine/net_ws.cpp`, `engine/cmd.cpp`, `engine/common.cpp`, `engine/ipratelimit.cpp`, `engine/sv_steam3.cpp`.
- ReHLDS mirrors Valve's HLDS up to build 8684.
  Valve's current anniversary build is closed source.
  Where ReHLDS and Valve's HLDS differ, the facts say so.
- `integration/goldsrc_probe.py`, run on 2026-12-22.
- A2S formats come from the Valve Developer Wiki page "Server queries", not from source, and were probed on the same servers.
  The Steam library answers A2S, and it is closed source.

## RCON

The `lab` rows were probed on Valve's build 10211.
Build 8684 and ReHLDS gave the same result unless a row says otherwise.
The other rows were not probed.

| Fact | Value | Lab result | Label | Source |
|---|---|---|---|---|
| default port | UDP 27015, for RCON and A2S | | source | `engine/net_ws.cpp`, cvar `port` |
| challenge request | `FF FF FF FF` + `challenge rcon\n` | | source, lab | `SVC_ServiceChallenge` in `engine/sv_main.cpp`, needs exactly two tokens |
| challenge reply | `FF FF FF FF` + `challenge rcon <decimal>\n` + one NUL, no type byte, the number fits in `u32` | | source, lab | `SVC_ServiceChallenge` |
| challenge binding | the source IP only, the port does not matter | A challenge taken on one socket worked on another, and the number was the same on both. | source, lab | `SV_CheckChallenge` in `engine/sv_main.cpp`, `NET_CompareBaseAdr` in `engine/net_ws.cpp` |
| command | `FF FF FF FF` + `rcon <challenge> "<password>" <command>` | | source, lab | `SV_Rcon` in `engine/sv_main.cpp` |
| command handling | The raw rest of the line runs through `Cmd_ExecuteString`. Quotes group and are kept. `;` does not split. `//` outside quotes starts a comment. A line break ends the command. | `echo "a;b" // c` printed `a;b`. | source, lab | `SV_Rcon`, `Cmd_ExecuteString` and `Cmd_TokenizeString` in `engine/cmd.cpp`, `COM_Parse` in `engine/common.cpp` |
| alias and `exec` output | not returned, it goes to the server console | | source | `Cmd_ExecuteString` in `engine/cmd.cpp` queues them for a later frame, after the redirect has ended |
| password | sent quoted, cannot hold `"`, compared case-sensitively | | source | `SV_Rcon_Validate` in `engine/sv_main.cpp`, `Q_strcmp` |
| datagram limit | 515 bytes on ReHLDS. A longer `rcon` datagram gets no reply. The limit is not 512. | Valve's builds 8684 and 10211 accept 514 bytes and drop 515. gcon keeps to 514. | source, lab | `SV_Rcon`, `rcon_buff[512]` |
| reply datagram | `FF FF FF FF 6C` + text + two NULs, one per flush of a 1400-byte buffer. No end marker. Every command sends at least one, possibly with empty text. | | source, lab | `SV_FlushRedirect`, `SV_EndRedirect` in `engine/sv_main.cpp` |
| split datagram | `FE FF FF FF`, id as i32 LE, one byte `index << 4 \| total`, then the fragment. At most 15 fragments. Joined they form a normal datagram. | On build 10211 the first datagram of a `cvarlist` reply came as two fragments of 1400 and 19 bytes. ReHLDS sent two of its datagrams as fragments of 1400 and 22 or 23 bytes. Build 8684 sent none split in its run. | source, lab | `NET_SendLong` in `engine/net_ws.cpp` |
| split trigger | text of 1394 to 1399 bytes makes an RCON reply split in two | | source | `NET_SendLong`, `MAX_ROUTEABLE_PACKET` in `engine/net_ws.h` |
| wrong password | text `Bad rcon_password.\n` | | source, lab | `SV_Rcon` |
| no server password | text `Bad rcon_password.\nNo password set for this server.\n` | | source | `SV_Rcon` |
| address not on the `rcon_adduser` list | text `Bad rcon_password.\nNo privilege.\n`, and the server bans the address | | source | `SV_Rcon`, `SV_Rcon_Validate` |
| stale or unknown challenge | Nothing runs and no failure is counted. By its source ReHLDS answers with two datagrams: first the reject packet `FF FF FF FF 39` + text + one NUL, then the print `Bad rcon_password.\nBad challenge.\n`. | All three servers sent only the reject packet and no print. Valve's builds sent the text `Bad challenge.\n`. ReHLDS 3.15.0.896 sent `No challenge for your address.\n`, also right after a challenge request from the same socket. | source, lab | `SV_CheckChallenge`, `SV_RejectConnection`, `SV_Rcon_Validate` and `SV_Rcon` in `engine/sv_main.cpp` |
| banned address | `FF FF FF FF 6C` + `You have been banned from this server.\n` + one NUL, as the answer to every packet, the challenge request and A2S included | A banned address got this answer to its challenge request too. | source, lab | `SV_SendBan`, `SV_ReadPackets` in `engine/sv_main.cpp` |
| ban rule | 5 wrong passwords within 30 s from one IP and port, `sv_rcon_minfailures` and `sv_rcon_minfailuretime`. The ban is `addip 0`, permanent until `removeip` or a restart. Only a valid challenge with a wrong password counts. | See [Ban probes](#ban-probes). | source, lab | `SV_AddFailedRcon`, `SV_CheckRconFailure` in `engine/sv_main.cpp`, `NET_CompareAdr` in `engine/net_ws.cpp` compares the port |
| rate limit | 180 packets per 60 s window per IP, `max_queries_sec 3` and `max_queries_window 60`, all connectionless packet kinds together. Above it packets are dropped and nothing is banned. | See [Rate limit probes](#rate-limit-probes). | source, lab | `CIPRateLimit::CheckIP` in `engine/ipratelimit.cpp`, called from `SV_ReadPackets` |
| server log | The server writes every rcon line to its log, password included, unless `sv_rcon_condebug` is 0 on ReHLDS, which defaults to 1. | The Valve build wrote `Rcon from <ip>:<port>:` and the whole `rcon` line, password included, to its console. | source, lab | `SV_Rcon`, `Log_Printf`, cvar `sv_rcon_condebug` |
| text | player names are UTF-8, other console text is raw bytes, UTF-8 in practice | | source | `engine/sv_main.cpp`, `engine/common.cpp` |

### Ban probes

- On the Valve build six wrong passwords 2 s apart from one socket were answered with `Bad rcon_password.`, and the seventh with the ban.
- Eight from a new socket each caused no ban.
- After the ban every socket of the address was refused.
- Build 8684 and ReHLDS did the same, attempt for attempt.

### Rate limit probes

- All three servers kept to the limit.
  Of 260 challenge requests sent 40 ms apart each answered the first 180.
- A new socket of the same address got an answer again 64 s after the first request.
- A burst loses more.
  Of 250 requests sent at once each server answered about 92 to 107.
  A new socket got an answer right after, so those were lost before the limit counted them.

## A2S

The Steam library answers A2S on the game port and the engine ignores those packets.
Source for that: `SV_ConnectionlessPacket` in `engine/sv_main.cpp`, and `engine/sv_steam3.cpp` with its query port `0xFFFF`.
The formats come from the wiki.

| Fact | Value | Lab result | Label | Source |
|---|---|---|---|---|
| info request | `FF FF FF FF 54` + `Source Engine Query` + NUL, then the 4 challenge bytes if the server asked for one | | lab | wiki |
| players request | `FF FF FF FF 55` + 4 challenge bytes, `FF FF FF FF` asks for a challenge | | lab | wiki |
| challenge reply | `FF FF FF FF 41` + 4 bytes, may answer any request | The Valve build asked for a challenge on every info request and answered the repeated request. | lab | wiki |
| info reply, new | `FF FF FF FF 49`, protocol u8, name, map, folder, game (NUL-terminated), app id i16, players u8, max players u8, more fields | The Valve build sent protocol 48 and the app ids 10, 70, 80, 30 and 20 for Counter-Strike, Half-Life, Condition Zero, Day of Defeat and Team Fortress Classic. | lab | wiki |
| info reply, old | `FF FF FF FF 6D`, address, name, map, folder, game (strings), players u8, max players u8, more fields | The Valve build sent only the new reply. | unverified | wiki |
| players reply | `FF FF FF FF 44`, count u8, then per player index u8, name, score i32 LE, duration f32 LE | Five Condition Zero bots came as five entries, each with index 0. | lab | wiki |
| `sv_lan 1` | | The Valve build still answered the info and players requests with `+sv_lan 1`. | lab | `integration/goldsrc_probe.py` |

The client accepts every variant of the A2S facts, also those now probed, because other builds may differ.

## What gcon does

| Decision | Why |
|---|---|
| A fresh challenge before every command, on the command's socket | The challenge binds the source IP, so a new socket works. A command costs two packets. |
| A reject packet is `Error::Protocol` | With a fresh challenge it cannot happen in normal use, and nothing ran. |
| A rejected password latches the client, though gcon alone does not reach the ban rule | gcon opens a new local port for each exchange, and ReHLDS and Valve's build 10211 count per port. A NAT may keep one port, and the ban then covers the whole address. |
| A repeated challenge reply is skipped, in a command reply and in a status step. A different second challenge in one status step is `Error::Protocol`. | A duplicated datagram must not hide a rejection or drop collected text. |
| One deadline for the whole command exchange, counted from the challenge request | A server that is loading a map answers neither packet. |
| Status is one exchange of up to four packets on one socket | The packets are info, then players, each possibly repeated with a challenge. The exchange ends 2 s after its first send, which leaves 500 ms for each of the four round trips. A silent server is not asked again. |
| Pacing is 1500 ms for every GoldSrc game | Back-to-back status calls then send at most 160 packets per 60 s, and commands send 80. Both stay under the limit of 180 that ReHLDS and both Valve builds kept in the lab. |
| `Status.vars` is empty | A2S_INFO has fields, not variables, and `A2S_RULES` would cost two more packets. |
| `Player.ping` is absent | A2S does not report it. |
| Text is UTF-8, decoded lossily | Player names are UTF-8. Commands and passwords are sent as UTF-8. |
| A password with `"`, a line break or NUL is refused | It cannot be sent in quotes. |

## Reply mapping

The first whole print datagram of a command reply decides, after split fragments are joined and the trailing NULs are removed.

| First datagram | Result | Latches |
|---|---|---|
| exactly `Bad rcon_password.\n` | `Error::Auth` | yes |
| `Bad rcon_password.\nNo password set for this server.\n` | `Error::Auth` | no |
| `Bad rcon_password.\nNo privilege.\n` | `Error::Auth` | no |
| `Bad rcon_password.\nBad challenge.\n` | `Error::Auth` | no |
| `Bad rcon_password.\n` followed by any other text | `Error::Auth`, failing closed | yes |
| exactly `You have been banned from this server.\n` | `Error::Auth` | no |
| the reject packet `FF FF FF FF 39` | `Error::Protocol` | no |
| anything else | `Ok(text)`, collected until 100 ms pass without a datagram | |

- A rejection returns at once, without waiting for the quiet period.
- A later datagram, a timeout or a protocol error does not change it.
- A repeated challenge reply is skipped: it neither decides nor adds text.
- A stale challenge sends the reject packet first, so gcon returns `Error::Protocol`.
  If the print `Bad rcon_password.\nBad challenge.\n` arrives first, it decides and gives `Error::Auth` without a latch.
- The same words in a later datagram, or after other text in the first one, stay output.
- The cost: a command whose own output starts with the line `Bad rcon_password.` is read as a rejection and latches the client.

## Verified servers

`make hlds` passed 4 of 4 against each of these on 2026-12-22.
All three run on Linux with protocol 48, and the server came from Steam app 90.

| Server | Build | Games run |
|---|---|---|
| Valve's HLDS | 10211 of 2024-10-08 | Half-Life, Counter-Strike 1.6, Condition Zero, Day of Defeat, Team Fortress Classic |
| Valve's HLDS, `steam_legacy` branch | 8684 of 2020-08-03 | Counter-Strike 1.6 |
| ReHLDS 3.15.0.896 on top of build 8684 | | Counter-Strike 1.6 |

- The five games on build 10211 are `verified`.
  `Game::OtherGoldSrc` stays `source-checked` for every other mod.
- The test uses `Game::OtherGoldSrc` for every server, because the GoldSrc variants differ only in name.
- `status()` returned five Condition Zero bots with their names and scores.
- The probes ran against Counter-Strike 1.6 (1.1.2.7), and the status probes also against Half-Life (1.1.2.2) and Condition Zero (1.0.0.3).

## Not verified

- ReHLDS ran Counter-Strike 1.6 only, without plugins such as Metamod or AMX Mod X.
- No human player was on a server, so no name outside ASCII was seen.
- A lost fragment or datagram of a long reply was not provoked.

## Set up a server for `make hlds`

Valve's HLDS installs without a Steam account.

1. On a 64-bit Debian, install `lib32gcc-s1` and `lib32stdc++6`.
   The server is a 32-bit program.
2. Install the server.
   `mod` is `cstrike`, `czero`, `dod` or `tfc`, and Half-Life itself, `valve`, comes with each of them.

   ```sh
   steamcmd +force_install_dir ~/hlds +login anonymous +app_set_config 90 mod cstrike +app_update 90 validate +quit
   ```

   The first run can end before every file is there.
   Run the line again until it prints `Success! App '90' fully installed.`.
3. Link `~/.steam/sdk32/steamclient.so` to `linux32/steamclient.so` of SteamCMD.
   Without it the server stops with `Unable to initialize Steam`.
4. Start the server.
   It reads its console from standard input and stops at end of file, so keep the input open:

   ```sh
   tail -f /dev/null | ./hlds_run -game cstrike -port 27015 +maxplayers 12 +map de_dust2 +rcon_password secret
   ```

5. Run the test from the gcon checkout:

   ```sh
   GCON_HLDS_ADDRESS=192.168.1.20:27015 GCON_HLDS_PASSWORD=secret make hlds
   ```

### Run ReHLDS

- ReHLDS replaces the engine files of an HLDS install with those of its release archive, `bin/linux32`.
- It needs the older build of the `steam_legacy` branch underneath: add `-beta steam_legacy` after `app_update 90`.
  On build 10211 it stops with `undefined symbol: SteamGameServer_Init`.
- Make `hlds_linux` executable after unpacking.

### Add bots

Condition Zero has bots.
`bot_join_after_player 0`, then `bot_quota 5`, puts five on an empty server.
