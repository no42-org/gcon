# GoldSrc family

Half-Life 1, Counter-Strike 1.6, Condition Zero, Day of Defeat, Team Fortress Classic and other GoldSrc mods.
Every fact below was read in source and quotes its file and function, or is marked `unverified`.
State `source` means the file was read while writing this page.
State `unverified` means no source was read. The client accepts every variant of such a fact, or fails closed.

## Where the facts come from

- ReHLDS, branch `master` at commit `8305936010ccd038af7665a17527df5c53965f58`, read on 2026-12-20.
  Paths are relative to `rehlds/` in `github.com/rehlds/ReHLDS`.
  Files read: `engine/sv_main.cpp`, `engine/net_ws.cpp`, `engine/cmd.cpp`, `engine/common.cpp`, `engine/ipratelimit.cpp`, `engine/sv_steam3.cpp`.
- ReHLDS mirrors Valve's HLDS up to build 8684.
  Valve's current anniversary build is closed source and was not checked.
  Where ReHLDS and Valve's HLDS differ, the facts say so.
- A2S behaviour comes from the Valve Developer Wiki page "Server queries", not from source.
  The Steam library answers A2S, and it is closed source.

Two facts differ from what one might expect:

- A stale challenge gets two datagrams and runs nothing.
  First the reject packet, `FF FF FF FF 39` + text + one NUL, then the print `Bad rcon_password.\nBad challenge.\n`.
- An `rcon` datagram is dropped without a reply when it is 516 bytes or longer, not 512.
  The longest accepted datagram is 515 bytes.

## RCON

| Field | Value | Source | State |
|---|---|---|---|
| default port | UDP 27015, for RCON and A2S | `engine/net_ws.cpp`, cvar `port` | source |
| challenge request | `FF FF FF FF` + `challenge rcon\n` | `SVC_ServiceChallenge` in `engine/sv_main.cpp`, needs exactly two tokens | source |
| challenge reply | `FF FF FF FF` + `challenge rcon <decimal>\n` + one NUL, no type byte, the number fits in `u32` | `SVC_ServiceChallenge` | source |
| challenge binding | the source IP only, the port does not matter | `SV_CheckChallenge` in `engine/sv_main.cpp`, `NET_CompareBaseAdr` in `engine/net_ws.cpp` | source |
| command | `FF FF FF FF` + `rcon <challenge> "<password>" <command>` | `SV_Rcon` in `engine/sv_main.cpp` | source |
| command handling | the raw rest of the line runs through `Cmd_ExecuteString`, quotes group and are kept, `;` does not split, `//` outside quotes starts a comment, a line break ends the command | `SV_Rcon`, `Cmd_ExecuteString` and `Cmd_TokenizeString` in `engine/cmd.cpp`, `COM_Parse` in `engine/common.cpp` | source |
| alias and `exec` output | not returned, it goes to the server console | `Cmd_ExecuteString` in `engine/cmd.cpp` queues them for a later frame, after the redirect has ended | source |
| password | sent quoted, cannot hold `"`, compared case-sensitively | `SV_Rcon_Validate` in `engine/sv_main.cpp`, `Q_strcmp` | source |
| datagram limit | 515 bytes, a longer `rcon` datagram gets no reply | `SV_Rcon`, `rcon_buff[512]` | source |
| reply datagram | `FF FF FF FF 6C` + text + two NULs, one per flush of a 1400-byte buffer, no end marker, every command sends at least one, possibly with empty text | `SV_FlushRedirect`, `SV_EndRedirect` in `engine/sv_main.cpp` | source |
| split datagram | `FE FF FF FF`, id as i32 LE, one byte `index << 4 \| total`, then the fragment, at most 15 fragments, joined they form a normal datagram | `NET_SendLong` in `engine/net_ws.cpp` | source |
| split trigger | text of 1394 to 1399 bytes makes an RCON reply split in two | `NET_SendLong`, `MAX_ROUTEABLE_PACKET` in `engine/net_ws.h` | source |
| wrong password | text `Bad rcon_password.\n` | `SV_Rcon` | source |
| no server password | text `Bad rcon_password.\nNo password set for this server.\n` | `SV_Rcon` | source |
| address not on the `rcon_adduser` list | text `Bad rcon_password.\nNo privilege.\n`, and the server bans the address | `SV_Rcon`, `SV_Rcon_Validate` | source |
| stale or unknown challenge | first `FF FF FF FF 39` + text + one NUL, then the print `Bad rcon_password.\nBad challenge.\n`, nothing runs, no failure is counted | `SV_CheckChallenge`, `SV_RejectConnection`, `SV_Rcon_Validate` and `SV_Rcon` in `engine/sv_main.cpp` | source |
| banned address | `FF FF FF FF 6C` + `You have been banned from this server.\n` + one NUL, as the answer to every packet, the challenge request and A2S included | `SV_SendBan`, `SV_ReadPackets` in `engine/sv_main.cpp` | source |
| ban rule | 5 wrong passwords within 30 s from one IP and port, `sv_rcon_minfailures` and `sv_rcon_minfailuretime`, the ban is `addip 0`, permanent until `removeip` or a restart, only a valid challenge with a wrong password counts | `SV_AddFailedRcon`, `SV_CheckRconFailure` in `engine/sv_main.cpp`, `NET_CompareAdr` in `engine/net_ws.cpp` compares the port | source |
| rate limit | 180 packets per 60 s window per IP, `max_queries_sec 3` and `max_queries_window 60`, all connectionless packet kinds together, above it packets are dropped and nothing is banned | `CIPRateLimit::CheckIP` in `engine/ipratelimit.cpp`, called from `SV_ReadPackets` | source |
| server log | the server writes every rcon line to its log, password included, unless `sv_rcon_condebug` is 0 on ReHLDS, which defaults to 1 | `SV_Rcon`, `Log_Printf`, cvar `sv_rcon_condebug` | source |
| text | player names are UTF-8, other console text is raw bytes, UTF-8 in practice | `engine/sv_main.cpp`, `engine/common.cpp` | source |
| Valve anniversary build | all of the above | none | unverified |

## A2S

The Steam library answers A2S on the game port and the engine ignores those packets.
Source for that: `SV_ConnectionlessPacket` in `engine/sv_main.cpp` and `engine/sv_steam3.cpp`.
The formats below come from the wiki.

| Field | Value | Source | State |
|---|---|---|---|
| info request | `FF FF FF FF 54` + `Source Engine Query` + NUL, then the 4 challenge bytes if the server asked for one | wiki | unverified |
| players request | `FF FF FF FF 55` + 4 challenge bytes, `FF FF FF FF` asks for a challenge | wiki | unverified |
| challenge reply | `FF FF FF FF 41` + 4 bytes, may answer any request | wiki | unverified |
| info reply, new | `FF FF FF FF 49`, protocol u8, name, map, folder, game (NUL-terminated), app id i16, players u8, max players u8, more fields | wiki | unverified |
| info reply, old | `FF FF FF FF 6D`, address, name, map, folder, game (strings), players u8, max players u8, more fields | wiki | unverified |
| players reply | `FF FF FF FF 44`, count u8, then per player index u8, name, score i32 LE, duration f32 LE | wiki | unverified |
| A2S answered by the Steam library | queries go to the game port | `engine/sv_steam3.cpp`, query port `0xFFFF` | source |
| challenge on the info request | whether a current server asks for one | none | unverified |
| info reply version | whether a server sends the new reply, the old one or both | none | unverified |
| `sv_lan 1` without a Steam connection | whether A2S still answers | none | unverified |

The client accepts every variant of the unverified A2S facts.

## Decisions

These follow from the facts.

| Decision | Why |
|---|---|
| A fresh challenge before every command, on the command's socket | the challenge binds the source IP, so a new socket works, and a command costs two packets |
| A reject packet is `Error::Protocol` | with a fresh challenge it cannot happen in normal use, and nothing ran |
| A rejected password latches the client, though gcon alone does not reach the ban rule on ReHLDS | gcon opens a new local port for each exchange and ReHLDS counts per port, but Valve's closed build was not checked and a NAT may keep one port |
| A repeated challenge reply is skipped, in a command reply and in a status step, and a different second challenge in one status step is `Error::Protocol` | a duplicated datagram must not hide a rejection or drop collected text |
| One deadline for the whole command exchange, counted from the challenge request | a server that is loading a map answers neither packet |
| Status is one exchange of up to four packets on one socket | info, then players, each possibly repeated with a challenge, ends 2 s after its first send, which leaves 500 ms for each of the four round trips, and a silent server is not asked again |
| Pacing is 1500 ms for every GoldSrc game | back-to-back status calls then send at most 160 packets per 60 s, under the limit of 180, and commands send 80 |
| `Status.vars` is empty | A2S_INFO has fields, not variables, and `A2S_RULES` would cost two more packets |
| `Player.ping` is absent | A2S does not report it |
| Text is UTF-8, decoded lossily | player names are UTF-8, commands and passwords are sent as UTF-8 |
| A password with `"`, a line break or NUL is refused | it cannot be sent in quotes |

Replies map as follows.
The first whole print datagram of a command reply decides, after split fragments are joined and the trailing NULs are removed.
A rejection returns at once, without waiting for the quiet period.
A later datagram, a timeout or a protocol error does not change it.
A repeated challenge reply is skipped: it neither decides nor adds text.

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

A stale challenge sends the reject packet first, so gcon returns `Error::Protocol`.
If the print `Bad rcon_password.\nBad challenge.\n` arrives first, it decides and gives `Error::Auth` without a latch.
The same words in a later datagram, or after other text in the first one, stay output.
The cost: a command whose own output starts with the line `Bad rcon_password.` is read as a rejection and latches the client.

## State of the games

All six GoldSrc games are `source-checked`.
No GoldSrc server was run in a container, because HLDS is Valve content for i386 only and its download is flaky.
`make hlds` runs the real-server test against a server you start yourself.
Until that test has run, the games stay `source-checked`.
