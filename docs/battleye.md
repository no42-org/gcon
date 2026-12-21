# BattlEye family

Arma 2, Arma 3 and DayZ (BattlEye RCon).
RCon runs over UDP, with a login and a session.
There is no public status query, so `status` sends the command `players`.
The facts were researched on 2026-12-21.
The server is closed source.
Each fact has a label that says where it comes from:

- `spec`: BattlEye's protocol text, version 2.
- `probe`: raw probes of BattlEye 1.220 on Arma Reforger.
- `lab`: gcon's own raw probes of two real servers, BattlEye 1.221 on Arma 3 and BattlEye 1.219 on Arma 2: Operation Arrowhead.
- `capture`: bytes or logs captured from a real Arma 3 or DayZ server.
- `code`: the same behaviour coded in several client libraries.
- `fixture`: test data of a library, written by people who ran servers.
- `claim`: one source.
- `unverified`: inference, or no source.

The client accepts every variant of an `unverified` fact, or fails closed.

## What is supported

- Games: `Game::Arma2`, `Game::Arma3` and `Game::DayZ`.
  Arma Reforger answers `players` in another format and is not supported.
- Commands: `Client::command` sends one command and returns its answer.
  A split answer is joined.
- Status: `Client::status` sends `players` and fills the players' names and pings.
  The server name, map and player limit stay empty.
- Events: `Client::events` returns the lines the server pushes, such as joins and chat.

## Where the facts come from

The `probe` facts come from Arma Reforger.
The `lab` facts repeat them on Arma 3 and on Arma 2: Operation Arrowhead.
Nobody has repeated them on DayZ.

- `K`: [kldzj/rcon `FINDINGS.md`](https://github.com/kldzj/rcon/blob/9234919545c6cfe36427a926267440e8661ab18c/scripts/verify-servers/FINDINGS.md).
  Raw probes of Arma Reforger 1.9.0.42 with BattlEye 1.220.
  It is the strongest source for wire behaviour.
  [Its fake server](https://github.com/kldzj/rcon/blob/9234919545c6cfe36427a926267440e8661ab18c/test/servers/battleye.ts) models the quirks.
- `L`: `integration/battleye_probe.py`, run on 2026-12-21 against two servers.
  One is the Linux server of Arma 3 2.22.154089 with BattlEye 1.221.
  The other is the Windows server of Arma 2: Operation Arrowhead 1.64.144629 with BattlEye 1.219, run under Wine 10 on Linux.
  Both had no mission loaded and no players.
  A `lab` fact holds on both unless it names one.
- `C`: [conqp/rcon-rs](https://github.com/conqp/rcon-rs/tree/6d50a3892df91c214627c8291fe979a95ddb6d96/rcon/tests/fixtures/dayz).
  Raw replies captured from DayZ 1.30 with BattlEye 1.220, and its [TODO.md](https://github.com/conqp/rcon-rs/blob/6d50a3892df91c214627c8291fe979a95ddb6d96/TODO.md).
- `W`: [WoozyMasta/bercon](https://github.com/WoozyMasta/bercon/tree/ffb6bb6fcbe7ad5e9222a2c0d9fa0282f394c7c2), a Go client and server with packet fixtures.
- `GB`: [multiplay/go-battleye](https://github.com/multiplay/go-battleye/tree/5c3fa7b6ea4c58d81027892cdbf53d21691b7e03).
- `BP`: [thegamecracks/berconpy](https://github.com/thegamecracks/berconpy/tree/c369aa49e9dee68de9d85f0732d292e15d83aab5).
- `BN`: [marceldev89/BattleNET](https://github.com/marceldev89/BattleNET/blob/51341cef1b35167ee1d140965f00dbb2050960c4/BattleNET/BattlEyeClient.cs).
- `B3`: [BigBrotherBot](https://github.com/BigBrotherBot/big-brother-bot/tree/b7b7eb6b4a19acbc4fe60e15f2f13d68b32e3455/b3/parsers/battleye), Arma 2 and Arma 3 parsers and `players` fixtures.
- `ARC`: [arma-rcon-class-php](https://github.com/felixms/arma-rcon-class-php/blob/28c72ee54b2e05a8c253191bdfbcecb1336ec274/arc.php) and [issue 30](https://github.com/felixms/arma-rcon-class-php/issues/30), which holds a live Arma 3 capture.
- `BEpy`: [bearmeister/be-rcon](https://github.com/bearmeister/be-rcon/blob/b1746b36bdfbe2afc0883341a59804fbf97d15d6/be_rcon.py), a Python client that claims cp1252 names on DayZ.
- `PY3`: [Kill4Free/py3rcon](https://github.com/Kill4Free/py3rcon/blob/a54079df330a7c09476616cd8580c8f9b3acbd4a/lib/rconprotocol.py).
- `BEdoc`: [BattlEye documentation](https://www.battleye.com/support/documentation/).
- `CF`: CFTools, [BattlEye RCon](https://cftools.com/help/technical/battleye-rcon) and [troubleshooting](https://cftools.com/help/technical/troubleshoot-battl-eye-r-con).
- `DW`: Bohemia developer Dwarden, [BattlEye's RCon changes after 1.58](https://forums.bohemia.net/forums/topic/189406-battleyes-rcon-changes-after-158135170-builds/), 2016-03-26.
- `T159179`: [DayZ feedback ticket](https://feedback.bistudio.com/T159179) on the RCon port since 1.13.
- `Logs`: public server and RCon tool logs, [Arma 3 RCon tool](https://pastebin.com/f3N0Z2V5), [BEC log](https://pastebin.com/sq4nUPuw), [BE 1.204 console](https://pastebin.com/GFr5HDks), [BE 1.214 console](https://pastebin.com/0yNzDePY).
- `ReCON`: [pull request 4](https://github.com/MowMdown/ReCON/pull/4), on a server that is still starting.
- `Guide`: [a hosting guide](https://playyourway.com.au/help/dayz-admin-and-moderation), for `Unknown command`.
- `BM`: [BattleMetrics RCon troubleshooting](https://learn.battlemetrics.com/article/4-rcon-troubleshooting), for the password limit.

## Facts

| Fact | Value | Label | Source |
|---|---|---|---|
| Transport | UDP. One session per source address and port. | spec, capture | BEdoc, C, ARC |
| Header | `42 45`, CRC-32 as 4 bytes little-endian, `FF`, then the payload. The CRC is the zlib CRC-32 over `FF` and the payload. | spec, probe, code | BEdoc, K, W, GB, BP |
| Login | Payload `00` + password. Answer `00 01` for accepted, `00 00` for refused. | spec, probe, lab | BEdoc, K, L |
| Login, no answer | RCon is off, the port is wrong, the server is still starting, or the password is longer than 32 bytes. | spec, probe, claim | BEdoc, K, ReCON |
| Password limit | 32 bytes. | probe | K, BM, CF |
| Wrong password | `00 00` and nothing else. No lockout after 8 failures in a row on 1.219 and 1.221, or after a few on 1.220. The right password is accepted at once after them. The server console shows nothing. A lockout on other builds is not known. | probe, lab | K, L |
| Command | Payload `01` + sequence byte + text. Answer `01` + the same sequence byte + text. | spec, lab | BEdoc, L |
| Empty answer | A command without output is answered with `01 seq` alone. So is a keep-alive. | probe, capture, lab | K, C, L |
| Split answer | `01 seq 00 count index` + text in every part. `index` counts from 0. Parts hold 1,024 bytes of text and leave one per server frame, about 33 ms apart. | spec, probe | BEdoc, K |
| Sequence start | 0 after every login. It wraps from 255 to 0. | probe, code, lab | K, BN, BP, B3, L |
| Strict order | 1.219, 1.220 and 1.221 run a command only if its number is the next one, or equals the last one it ran. Every other number is dropped without an answer. The session stays up and still takes the number it expects, but a client that counts on after a skipped number never gets an answer again. | probe, lab | K, L |
| A repeated packet | The server runs the command again. It keeps no answers. | probe | K |
| One answer in flight | A second split answer cuts the first one off. Parts carry the number of the last command the server ran, which is wrong when another command or a keep-alive went out meanwhile. | probe | K |
| Command before login | No answer. | probe, lab | K, L |
| Command length | 1,391 bytes of text on 1.220 and 1.221. There a datagram above 1,400 bytes is dropped unread, and the dropped command takes no number. 1.219 on Operation Arrowhead ran a `say` of 1,500 bytes. | probe, lab | K, W, L |
| Keep-alive | An empty command at least every 45 s. It takes a sequence number like any command. Acknowledgements of messages do not count. On 1.219 and 1.221 a session without a command packet still answered after 40 s and was gone after 50 s. | spec, probe, lab | BEdoc, K, L |
| Server message | Payload `02` + sequence byte + text. The client answers `02` + the same byte. The message counter is separate from the command counter and starts at 0 per login. | spec, capture, lab | BEdoc, ARC, L |
| Message resend | Without an acknowledgement the server sends a message 5 times, 2 s apart, and then drops the client. | probe, lab | K, L |
| Messages before the login answer | Some servers send them. | claim | W |
| Own login | The first message after a login is `RCon admin #N (ip:port) logged in`, with the client's own address. | capture, probe, lab | C, K, L |
| Message text | One console message per packet. A message can hold line breaks, as `Script Log:` messages do. No line break at the end. | capture | C, Logs |
| Session loss | Only silence. A restarted server has forgotten every session. A stopped server can cause an ICMP port-unreachable answer. | probe | K |
| Mission change | Not known whether it drops sessions. | unverified | none |
| Text | UTF-8 both ways on 1.220 and in most libraries. One library claims cp1252 names on DayZ. | probe, code, claim | K, BP, BEpy |
| `players` answer | `Players on server:`, a column header line, a line of dashes, one row per player, then `(N players in total)`. Lines end with `\n`. An empty server sends these lines with `(0 players in total)` and no line break at the end. | fixture, lab | B3, W, L |
| `players` row | Number, `ip:port`, ping, GUID with `(OK)` or `(?)` glued on or a bare `-`, name. Columns are padded with spaces. Ping is `-1` when not known. A name can hold spaces. A player in the lobby has ` (Lobby)` after the name. | fixture | B3, Logs |
| Unknown command | Reported as the text `Unknown command`. An unknown `#` command gets an empty answer. | claim, capture, lab | Guide, C, L |
| Port, Arma 2 | The game port, 2302 by default. Operation Arrowhead 1.64 answered on its game port without an `RConPort` key. | spec, capture, lab | BEdoc, Logs, L |
| Port, Arma 3 | `RConPort` in `BEServer_x64.cfg`, required since 1.58. No default. It must not be a port the game uses: with the game port 2302, Arma 3 2.22 binds 2302, 2303, 2304 and 2306 itself, and RCon on 2306 never answers. | capture, lab | DW, Logs, L |
| Port, DayZ | `RConPort`, required since 1.13. Without it the server picks a random port. The usual value is 2305. | claim | T159179, CF |
| Rate limit | None documented. 20 commands sent one after another took 2 s and all were answered. On 1.219 and 1.221, 20 commands in one burst were all answered. | probe, lab | K, L |
| Second login packet | A login packet on a session that is up is answered with `00 01` again and starts the session anew. The next command number is 0, the message counter is 0, and the message about the login is sent again. The console logs the login twice. | lab | L |
| Number of RCon clients | 10 on 1.219 and 1.221. The login of an eleventh gets no answer, not a refusal. A session the server dropped frees its place. | lab | L |

## What gcon does

Open the session:

- One background task owns the session.
  It is the only code that sends or reads on the session's socket.
- The task starts on first use: the first command, the first `status()` or the first `Events::next`.
  `Client::new` and `Client::events` start nothing, so both work outside a Tokio runtime.
- Once started, the task keeps a session up until the last client and the last event stream are dropped.
  It logs in at once and logs in again whenever the session is lost.
- The task runs on the Tokio runtime of its first use.
  If that runtime shuts down while a client or an event stream lives on, commands return `Error::Timeout` at once and `Events::next` never returns.
- Each login attempt opens a new socket, which resolves the host name again and usually gets a new local port, so late datagrams of the old session are dropped.
  The server has to answer it anew.
  The attempt sends the login packet and waits for the answer, 2 s in all.
  The 2 s include the name lookup.
  Without an answer after 1 s it sends the packet once more, so one lost datagram costs a second and not the call.
  A server that answers later than 1 s gets the packet twice and answers twice.
  With the second packet it starts the session anew.
  The second packet left before any command, so the server takes it first and the command numbers still agree.
  It clears its message marks at the second answer, and the line about its own login arrives twice.
- While no session is up, attempts start 5 s apart.
  After a lost session one attempt follows at once.
  A command never starts an extra attempt.
  Attempts start 5 s apart, the same as the default timeout, so a call whose first login attempt gets no answer to either packet cannot use the next one and returns `Error::Timeout`.
  The next call finds the session up if the second attempt worked.
- An attempt that fails because the local system refuses a socket operation gives `Error::Io` at once to every call that waits for a login, and the call sends nothing.
  This lasts until the next attempt, 5 s later, gets past the local system.
  Silence and an unreachable server still make a call wait until its timeout.
- A refused login (`00 00`) ends the work for good.
  Every later command gets `Error::Auth`, and every event stream ends with `None`.
  Silence does not do this.
- A password the server cannot take is caught before anything is sent.
  An empty password is `Error::Auth`.
  One above 32 bytes, or with a control character, is `Error::Invalid`.
  Event streams of such a client end with `None`.
  No password appears in an error, a log line or `Debug` output.

Run a command:

- A command waits up to the client's timeout (5 s by default) for the session to come up.
  Then the command's own timeout counts from its send.
  A command behind a slow login can take up to two timeouts.
- A call that is dropped before the session is up for it sends nothing.
  Once the command is sent, the exchange runs to its end.
- The command is sent once, on a session that is up.
  The timeout is checked right before the packet goes out.
  A command that waited until its deadline gives `Error::Timeout`, is not sent, and leaves the session up.
- Commands are 100 ms apart.
  Nothing else is sent while a command waits for its answer, except acknowledgements.
  That holds for a wait above 45 s too, which needs a timeout that long: a keep-alive would cut a split answer off.
- An answer is complete when a plain answer arrives, or when every part of a split answer is there.
  Parts may arrive in any order, and a repeated part is ignored.
- A command without a complete answer in time ends the session and returns `Error::Timeout`.
  The task logs in again on a new socket.
  The client cannot know whether the server took the number, so it does not use the next one.
- A command is never sent again, because the server would run it twice.
- A restarted server can cost one command.
  A command sent before the keep-alive notices the loss gets `Error::Timeout` and did not run.
  The keep-alive notices at most 36 s after the last command packet.
- Datagrams that do not belong are dropped: a bad header or CRC, an unknown type, an answer with another sequence number, a login answer on a session that is up.
- Malformed part data is `Error::Protocol` and ends the session.
  That is a count of 0, an index at or above the count, a count that changes, a plain answer after a part, or a joined answer above 1 MiB.
- Limits checked before sending: a command is 1 to 1,391 bytes without a control character.
  An empty command is refused, because the server reads it as a keep-alive.
  A password is 1 to 32 bytes without a control character.
- `Client::quote` returns the value unchanged or refuses it.
  A value that is empty or holds whitespace, a control character, `"` or `;` is `Error::Invalid`.
  Address players by number.

Keep the session alive:

- 30 s after the last command packet the task sends an empty command with the next number.
  Without an answer it sends the same packet again after 2 s, three sends in all.
  Then the session counts as lost.
  The loss is noticed at most 36 s after the last command packet, inside the server's 45 s.

Read messages:

- Every server message is acknowledged at once, in every state, also a repeat.
- A message is a repeat when its number is among the delivered ones.
  A repeat makes no event.
  A message that arrives late, after a newer one, is still delivered, out of order.
  The client keeps one mark per message number.
  Delivering a message clears the mark of the number 128 ahead, because the counter wraps at 256.
  So a repeat is known as one for the next 127 messages, and a later repeat is delivered again.
  The marks are cleared at every accepted login answer.
- A message becomes one event per line.
  The text is split at `\n`, a `\r` at the end of a line is removed, and empty lines are dropped.
- The line about the client's own login is delivered like any other line.
- Each event stream holds 1,024 lines.
  A reader that falls behind gets `Event::Missed(n)` once and then the oldest lines still held.

Status:

- `status()` sends `players`.
  It takes a turn as a command, needs the password, stops sending once the server has refused the password and uses the client's timeout.
- The first line must be `Players on server:`, the third a line of dashes, and the last the footer `(N players in total)`.
  Otherwise the result is `Error::Protocol`.
  A row that cannot be read is `Error::Protocol` too.
- A trailing ` (Lobby)` is removed from a name.
  A player whose name really ends that way cannot be told apart.

Ports:

- Arma 2 uses 2302 without a port.
- Arma 3 and DayZ have no default port.
  An address without a port gives `Error::Invalid` on every call, and its event stream ends at once with `None`.
  The admin picks `RConPort`, and a guess would end in a timeout that names no cause.

Every login shows in the server's console and to every other RCon client.
Each new session after a lost one is a new admin.

## What is verified

- `make battleye` passes against the Linux server of Arma 3 2.22.154089 with BattlEye 1.221.
- It passes there too with every answer of the server delayed by 1.2 s.
  The login packet then goes out twice, the console logs the login twice, and the session works.
- `make battleye` passes with `GCON_BATTLEYE_GAME=Arma2` against the Windows server of Arma 2: Operation Arrowhead 1.64.144629 with BattlEye 1.219.
  That server ran under Wine 10 on Linux.
- The runs are from 2026-12-21, on servers without a mission and without players.
- The facts labelled `lab` were probed on the same two servers with `integration/battleye_probe.py`.

## What is not verified

- No DayZ server was run against gcon.
  Its server needs a Steam account that owns the game.
- Arma 2 without Operation Arrowhead was not run.
- No server ran on Windows itself.
- No player was on a server.
  The rows of `players`, the lines for joins and chat, and names outside ASCII come from library fixtures and published captures.
- No answer was long enough to be split.
  The longest, the answer to `commands`, has 489 bytes.
- Older builds may be less strict about command numbers.
  Two older clients (ARC, PY3) sent every command with number 0 against Arma 3 and worked.
- A lockout after wrong passwords is not known on other builds.
  gcon sends a refused password once and then stops.
- Whether a mission change drops sessions is not known.
  gcon logs in again after any loss.
- The loopback tests run gcon against a scripted server on real UDP sockets.
  They check gcon against this page, not against BattlEye.

## Server setup for `make battleye`

Set two keys in `BEServer_x64.cfg` and restart the server.
The file is in the BattlEye folder, next to `BEServer_x64.dll` or `.so`.
Linux uses lowercase names (`claim`, CF and forum reports).
The Arma 3 Linux server read `battleye/beserver_x64.cfg` in the folder its `-bepath` named (`lab`).
Arma 2 uses `BEServer.cfg`.
Operation Arrowhead read it only from the `BattlEye` folder of the server profile, not from the `BattlEye` folders of the game (`lab`).
Once read, the server renames the file to `..._active_<id>.cfg`, which shows that the folder is right.

```text
RConPassword secret
RConPort 2310
```

- `RConPassword` is 1 to 32 bytes.
  BattlEye keeps only the first 32.
- `RConPort` is required for Arma 3 since 1.58 and for DayZ since 1.13.
  It must differ from the game server's ports.
  With the game port 2302, Arma 3 2.22 binds 2302, 2303, 2304 and 2306 itself (`lab`), and Dwarden names 2302 to 2305 as reserved (`claim`, DW).
  So keep `RConPort` out of 2302 to 2306 on Arma 3.
  On 2306 the server reads the key, logs it and never answers.
  The usual DayZ value is 2305, and 2310 is common.
  Without the key a DayZ server picks a random port.
- Arma 2 answers on its game port, 2302 by default, and needs no `RConPort` (`lab`).
- `RConIP` is optional.
  Unset means every address.
  A client sees a wrong value as silence.
- A firewall must pass the UDP port.
- The address given to gcon needs the port for Arma 3 and DayZ.

Run the test from the gcon checkout:

```sh
GCON_BATTLEYE_ADDRESS=192.168.1.20:2310 GCON_BATTLEYE_PASSWORD=secret GCON_BATTLEYE_GAME=Arma3 make battleye
```

`GCON_BATTLEYE_GAME` is `Arma2`, `Arma3` or `DayZ`, and defaults to `Arma3`.
The test sends one `say -1 gcon test`, which every player sees.
