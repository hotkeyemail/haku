"""Scripted SMTP endpoint for the Compose acceptance run."""

import asyncio
import base64
import collections
import contextlib
import itertools
import json
import ssl
from functools import partial
from pathlib import Path
from uuid import uuid4

FIXTURES = Path("/fixtures")
PASSWORD = (FIXTURES / "password").read_bytes().strip()
CREDENTIAL = base64.b64encode(b"\x00fixture@example.net\x00" + PASSWORD)
# What lets a script answer a retry differently from the first attempt.
RCPT_COUNTS = collections.Counter()
DROPPED = set()
ATTEMPTS = itertools.count()


async def receive(reader, writer, *, mode, tls):
    options_file = FIXTURES / f"{mode}.json"
    try:
        options = json.loads(options_file.read_text())
    except FileNotFoundError:
        options = {}
    encrypted = mode == "implicit"
    authenticated = mode == "relay"
    sender = False
    offered = []
    recipients = []

    async def reply(text):
        writer.write(text.encode("ascii") + b"\r\n")
        await writer.drain()

    try:
        await reply("220 smtp-receiver ESMTP")
        while line := await reader.readline():
            command, _, argument = line.rstrip(b"\r\n").partition(b" ")
            command = command.upper()
            if command == b"EHLO":
                features = ["250-smtp-receiver"]
                if encrypted or mode == "relay":
                    if encrypted:
                        features += ["250-AUTH PLAIN"]
                    features += ["250-8BITMIME"] if options.get("eight_bit", True) else []
                    features += [f"250-SIZE {options.get('size', 1048576)}"]
                else:
                    features += ["250-STARTTLS"]
                await reply("\r\n".join([*features, "250 HELP"]))
            elif command == b"STARTTLS" and not encrypted:
                await reply("220 2.0.0 Start TLS")
                await writer.start_tls(tls)
                encrypted = True
            elif command == b"AUTH" and encrypted:
                if argument == b"PLAIN " + CREDENTIAL and not options.get("reject_auth"):
                    authenticated = True
                    await reply("235 2.7.0 Authenticated")
                else:
                    await reply("535 5.7.8 Authentication rejected")
            elif command == b"MAIL" and authenticated:
                sender = True
                await reply("250 2.1.0 Sender accepted")
            elif command == b"RCPT" and sender:
                rcpt = argument[3:].strip(b"<>").decode("ascii")
                offered.append(rcpt)
                response = recipient_reply(options, rcpt)
                if response.startswith("2"):
                    recipients.append(rcpt)
                await reply(response)
            elif command == b"DATA" and recipients:
                await wait_for_gate(options.get("data_gate"))
                await reply("354 Send the message")
                if delay := options.get("read_stall_seconds"):
                    await asyncio.sleep(delay)
                observe = options.get("observe_upload")
                message = await read_data(reader, observe)
                if message is None:
                    if observe:
                        (FIXTURES / f"{observe}.incomplete").touch()
                    return
                (FIXTURES / f"{mode}.eml").write_bytes(message)
                record_attempt(offered, recipients, message)
                if options.get("drop_after_data") or drops_once(options, recipients):
                    return
                if delay := options.get("final_stall_seconds"):
                    await asyncio.sleep(delay)
                await wait_for_gate(options.get("final_gate"))
                final_reply = options.get("final_reply", "250 2.0.0 Accepted")
                if final_reply.startswith("250"):
                    record_delivery(recipients, message)
                await reply(final_reply)
                sender = False
                offered = []
                recipients = []
            elif command == b"QUIT":
                await reply("221 Closing")
                return
            else:
                await reply("503 5.5.1 Bad command sequence")
    except (ConnectionError, ssl.SSLError):
        # The client may close on an early failure or when it loses its claim.
        return
    finally:
        writer.close()
        with contextlib.suppress(ConnectionError, ssl.SSLError):
            await writer.wait_closed()


def recipient_reply(options, rcpt):
    """The next reply of the recipient's sequence, then its fixed reply."""
    sequence = options.get("recipient_sequences", {}).get(rcpt, [])
    seen = RCPT_COUNTS[rcpt]
    RCPT_COUNTS[rcpt] += 1
    if seen < len(sequence):
        return sequence[seen]
    return options.get("recipient_replies", {}).get(rcpt, "250 2.1.5 Recipient accepted")


def drops_once(options, recipients):
    """Loses the final reply of the first transaction that carries a listed recipient."""
    listed = set(options.get("drop_after_data_once", [])) & set(recipients)
    dropping = bool(listed - DROPPED)
    DROPPED.update(listed)
    return dropping


def record_delivery(recipients, message):
    write_record(f"delivery-{uuid4()}.json", {"recipients": recipients}, message)


def record_attempt(offered, accepted, message):
    """Records every completed DATA, whatever the final reply, in arrival order."""
    write_record(
        f"attempt-{next(ATTEMPTS):06}.json", {"offered": offered, "accepted": accepted}, message
    )


def write_record(name, envelope, message):
    path = FIXTURES / name
    partial = path.with_suffix(".partial")
    partial.write_text(
        json.dumps({**envelope, "message": base64.b64encode(message).decode("ascii")}),
        encoding="utf-8",
    )
    partial.rename(path)


async def wait_for_gate(name):
    if name:
        (FIXTURES / f"{name}.waiting").touch()
        async with asyncio.timeout(45):
            while not (FIXTURES / f"{name}.open").exists():
                await asyncio.sleep(0.05)


async def read_data(reader, observe):
    message = bytearray()
    while line := await reader.readline():
        if line == b".\r\n":
            return bytes(message)
        if observe and not message:
            (FIXTURES / f"{observe}.started").touch()
        message.extend(line[1:] if line.startswith(b"..") else line)
    return None


async def main():
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(FIXTURES / "server.pem", FIXTURES / "server-key.pem")
    implicit = await asyncio.start_server(
        partial(receive, mode="implicit", tls=tls), "0.0.0.0", 2465, ssl=tls
    )
    starttls = await asyncio.start_server(
        partial(receive, mode="starttls", tls=tls), "0.0.0.0", 2587
    )
    relay = await asyncio.start_server(
        partial(receive, mode="relay", tls=tls), "0.0.0.0", 2525
    )
    async with implicit, starttls, relay:
        await asyncio.gather(implicit.serve_forever(), starttls.serve_forever(), relay.serve_forever())


if __name__ == "__main__":
    asyncio.run(main())
