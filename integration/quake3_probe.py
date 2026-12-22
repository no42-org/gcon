# Copyright 2026 Ronny Trommer <ronny@no42.org>
# SPDX-License-Identifier: MIT
"""Raw probes of a Quake 3 server, without gcon.

They are the source of the facts marked `lab` in docs/quake-dialects.md.
Run them only against a server of your own: `flood` runs into its rate limit,
and `no_password` clears the rcon password until the server restarts.

usage: PW=<rconpassword> python3 quake3_probe.py <host> <port> [probe ...]

Without a probe name every probe but `no_password` runs. `no_password` runs only by name.
"""
import os
import socket
import sys
import time

HOST, PORT = sys.argv[1], int(sys.argv[2])
WANTED = sys.argv[3:]
PASSWORD = os.environ["PW"].encode()
START = time.time()
OOB = b"\xff\xff\xff\xff"


def shown(datagram, limit=110):
    if len(datagram) > limit:
        return f"{datagram[:limit]!r}... ({len(datagram)} bytes)"
    return f"{datagram!r} ({len(datagram)} bytes)"


def exchange(request, wait=1.5, quiet=False):
    """Sends `request` from a new socket and returns the datagrams of the next `wait` seconds."""
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.connect((HOST, PORT))
    sock.send(OOB + request)
    sent, datagrams, end = time.time(), [], time.time() + wait
    while (left := end - time.time()) > 0:
        sock.settimeout(left)
        try:
            datagram = sock.recv(65535)
        except socket.timeout:
            break
        if not quiet:
            print(f"   +{time.time() - sent:5.3f} s <- {shown(datagram)}")
        datagrams.append((time.time() - sent, datagram))
    return datagrams


def rcon(command, password=PASSWORD, **kwargs):
    return exchange(b"rcon " + password + b" " + command, **kwargs)


def probe(function):
    """Runs `function` now if its name was asked for, or by default if it is not `no_password`."""
    name = function.__name__
    if name in WANTED or (not WANTED and name != "no_password"):
        print(f"\n=== {name}: {function.__doc__}")
        function()
    return function


@probe
def commands():
    """echo, an unknown command, a command without output, quotes, a comment, `%` and non-ASCII bytes"""
    for command in (b"echo gcon", b"gcon_no_such_command", b"wait", b"sv_hostname", b'echo "a;b" // c', b"echo 100% J\xc3\xb6rg x", b'echo "J\xc3\xb6rg" x'):
        print(f"  {command!r}")
        rcon(command)
        time.sleep(1.1)


@probe
def long_output():
    """cvarlist: the number of datagrams, their sizes and the gaps between them"""
    datagrams = rcon(b"cvarlist", wait=3.0, quiet=True)
    print("  datagrams:", len(datagrams))
    print("  sizes:", [len(d) for _, d in datagrams])
    print("  arrival in ms:", [round(at * 1000) for at, _ in datagrams])
    print("  first bytes:", sorted({d[:10] for _, d in datagrams}))
    if datagrams:
        print("  end of the text:", datagrams[-1][1][-70:])


@probe
def passwords():
    """a wrong password and an empty one"""
    rcon(b"echo gcon", password=b"wrong-password")
    time.sleep(1.1)
    exchange(b"rcon")
    time.sleep(1.1)


@probe
def status():
    """getstatus and getinfo"""
    exchange(b"getstatus")
    time.sleep(1.1)
    exchange(b"getinfo gcon")
    time.sleep(1.1)


@probe
def flood():
    """30 getstatus requests at once from one address, on a new socket each"""
    time.sleep(12)
    socks = []
    for _ in range(30):
        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.connect((HOST, PORT))
        sock.send(OOB + b"getstatus")
        socks.append(sock)
    time.sleep(1.0)
    answered = 0
    for sock in socks:
        sock.setblocking(False)
        try:
            sock.recv(65535)
            answered += 1
        except BlockingIOError:
            pass
    print(f"  answered: {answered} of 30")


@probe
def rcon_gap():
    """two rcon commands from two sockets, 100, 400, 600 and 1100 ms apart: is the second answered"""
    for gap in (0.1, 0.4, 0.6, 1.1):
        time.sleep(2.0)
        first = rcon(b"echo first", wait=gap, quiet=True)
        second = rcon(b"echo second", wait=1.0, quiet=True)
        print(f"  {round(gap * 1000)} ms apart: first answered {bool(first)}, second answered {bool(second)}")


@probe
def players():
    """getstatus with two bots on the server: the player lines"""
    for bot in (b"sarge", b"grunt"):
        rcon(b"addbot " + bot + b" 1", quiet=True)
        time.sleep(1.5)
    time.sleep(3.0)
    for _, datagram in exchange(b"getstatus", quiet=True):
        print("  player lines:", datagram.split(b"\n")[2:])
    time.sleep(1.1)
    rcon(b"kick allbots", quiet=True)
    time.sleep(1.1)


@probe
def no_password():
    """the reply of a server without rconpassword. Clears the password: restart the server afterwards"""
    rcon(b'rconpassword ""', quiet=True)
    time.sleep(1.1)
    rcon(b"echo gcon")
    time.sleep(1.1)
    exchange(b"rcon")
