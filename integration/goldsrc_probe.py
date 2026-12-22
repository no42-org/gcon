# Copyright 2026 Ronny Trommer <ronny@no42.org>
# SPDX-License-Identifier: MIT
"""Raw probes of a GoldSrc server (HLDS), without gcon.

They are the source of the facts marked `lab` in docs/goldsrc.md.
Run them only against a server of your own: `ban` sends wrong passwords
until the server bans this address, and `flood` and `rate` run into its rate
limit. After `rate` the server ignores this address for up to a minute.

usage: PW=<rcon_password> python3 goldsrc_probe.py <host> <port> [probe ...]

Without a probe name every probe but `ban` and `rate` runs. Those two run only by name.
Run `rate` alone, a minute or more after the last packet from this address.
The server counts every packet of an address in one window, so earlier ones lower its count.
"""
import os
import socket
import sys
import time

HOST, PORT = sys.argv[1], int(sys.argv[2])
WANTED = sys.argv[3:]
PASSWORD = os.environ["PW"]
START = time.time()
OOB = b"\xff\xff\xff\xff"


def shown(datagram, limit=110):
    if len(datagram) > limit:
        return f"{datagram[:limit]!r}... ({len(datagram)} bytes)"
    return f"{datagram!r} ({len(datagram)} bytes)"


class Socket:
    """One UDP socket to the server. Prints every datagram it receives."""

    def __init__(self):
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.socket.connect((HOST, PORT))

    def send(self, datagram):
        self.socket.send(datagram)

    def recv(self, wait=1.0, quiet=False):
        """The datagrams of the next `wait` seconds."""
        datagrams, end = [], time.time() + wait
        while (left := end - time.time()) > 0:
            self.socket.settimeout(left)
            try:
                datagram = self.socket.recv(65535)
            except socket.timeout:
                break
            if not quiet:
                print(f"   {time.time() - START:7.2f} <- {shown(datagram)}")
            datagrams.append(datagram)
        return datagrams

    def challenge(self, quiet=True):
        """Asks for an rcon challenge and returns its number as bytes."""
        self.send(OOB + b"challenge rcon\n")
        reply = self.recv(1.0, quiet)[0]
        return reply.split()[2].rstrip(b"\n\x00")

    def rcon(self, command, password=PASSWORD, challenge=None, wait=1.0, quiet=False):
        """Runs `command` with a new challenge, or with the given one."""
        challenge = challenge or self.challenge()
        self.send(OOB + b"rcon " + challenge + b' "' + password.encode() + b'" ' + command)
        return self.recv(wait, quiet)


def probe(function):
    """Runs `function` now if its name was asked for, or by default if it is not `ban` or `rate`."""
    name = function.__name__
    if name in WANTED or (not WANTED and name not in ("ban", "rate")):
        print(f"\n=== {name}: {function.__doc__}")
        function()
    return function


@probe
def challenge():
    """the challenge reply, twice on one socket and once on another"""
    one = Socket()
    one.challenge(quiet=False)
    one.challenge(quiet=False)
    Socket().challenge(quiet=False)


@probe
def commands():
    """echo, an unknown command, a command without output, and a cvar"""
    for command in (b"echo gcon", b"gcon_no_such_command", b"wait", b"hostname", b'echo "a;b" // c'):
        print(f"  {command!r}")
        Socket().rcon(command)


@probe
def long_output():
    """cvarlist: how many datagrams, of which kind and size, and whether one is split"""
    datagrams = Socket().rcon(b"cvarlist", wait=2.0, quiet=True)
    print("  sizes:", [len(d) for d in datagrams])
    print("  first bytes:", sorted({d[:5] for d in datagrams}))
    print("  split fragments:", [(d[8] >> 4, d[8] & 15, len(d)) for d in datagrams if d[:4] == b"\xfe\xff\xff\xff"])
    print("  last bytes of each:", sorted({d[-2:] for d in datagrams}))
    print("  end of the text:", datagrams[-1][-60:])


@probe
def wrong_password():
    """one wrong password: every datagram of the answer"""
    Socket().rcon(b"echo gcon", password="wrong-password")


@probe
def stale_challenge():
    """a command with a challenge the server never gave"""
    Socket().rcon(b"echo gcon", challenge=b"12345")


@probe
def port_binding():
    """a challenge taken on one socket and used on another"""
    number = Socket().challenge()
    Socket().rcon(b"echo gcon", challenge=number)


@probe
def length():
    """rcon datagrams of 514, 515, 516 and 600 bytes"""
    for size in (514, 515, 516, 600):
        this = Socket()
        number = this.challenge()
        head = OOB + b"rcon " + number + b' "' + PASSWORD.encode() + b'" echo '
        datagram = head + b"x" * (size - len(head))
        print(f"  {len(datagram)} bytes")
        this.send(datagram)
        for reply in this.recv(1.0, quiet=True):
            print(f"   <- {reply[:12]!r}... ({len(reply)} bytes)")


@probe
def info():
    """A2S_INFO without a challenge, then with the one the server gave"""
    this = Socket()
    request = OOB + b"TSource Engine Query\x00"
    this.send(request)
    replies = this.recv(1.5)
    for reply in replies:
        if reply[4:5] == b"A":
            print("  again with the challenge")
            this.send(request + reply[5:9])
            this.recv(1.5)


@probe
def players():
    """A2S_PLAYER: the challenge request, then the request with the challenge"""
    this = Socket()
    this.send(OOB + b"U" + OOB)
    for reply in this.recv(1.5):
        if reply[4:5] == b"A":
            print("  again with the challenge")
            this.send(OOB + b"U" + reply[5:9])
            this.recv(1.5)


@probe
def flood():
    """250 challenge requests at once from one socket, then one from a new socket"""
    this = Socket()
    for _ in range(250):
        this.send(OOB + b"challenge rcon\n")
    print("  answers:", len(this.recv(3.0, quiet=True)), "of 250")
    other = Socket()
    other.send(OOB + b"challenge rcon\n")
    print("  a new socket right after:", len(other.recv(1.0, quiet=True)), "answer")


@probe
def rate():
    """260 challenge requests 40 ms apart, then one every 5 s until the server answers again"""
    start, this, answers = time.time(), Socket(), 0
    for _ in range(260):
        this.send(OOB + b"challenge rcon\n")
        answers += len(this.recv(0.04, quiet=True))
    print(f"  answers: {answers} of 260")
    for _ in range(16):
        time.sleep(5)
        other = Socket()
        other.send(OOB + b"challenge rcon\n")
        if other.recv(0.3, quiet=True):
            print(f"  answered again {time.time() - start:.0f} s after the first request")
            return
    print("  no answer within 80 s")


@probe
def ban():
    """wrong passwords 2 s apart until the answer changes: on a new socket each, then on one socket"""
    for label, shared in (("a new socket each", None), ("one socket", Socket())):
        print(f"  {label}")
        for attempt in range(1, 9):
            this = shared or Socket()
            try:
                replies = this.rcon(b"echo gcon", password="wrong-password", wait=0.5, quiet=True)
            except IndexError:
                print(f"   attempt {attempt}: no answer to the challenge request")
                continue
            print(f"   attempt {attempt}: {[shown(r, 60) for r in replies]}")
            time.sleep(0.5)
        print("  the right password after them")
        try:
            Socket().rcon(b"echo gcon")
        except IndexError:
            print("   no answer to the challenge request")
