"""Read the failure notices in the seeded Mail Account's INBOX with IMAP.

Takes `recipient:outcome` arguments and waits for exactly those notices.
"""
import email
import imaplib
import os
import ssl
import sys
import time


def notices():
    with imaplib.IMAP4_SSL("127.0.0.1", int(os.environ["HAKU_IMAPS_PORT"]), timeout=10,
                          ssl_context=ssl.create_default_context(
                              cafile=os.environ["SSL_CERT_FILE"])) as imap:
        imap.login(os.environ["HAKU_SEED_MAIL_ADDRESS"], os.environ["HAKU_SEED_MAIL_PASSWORD"])
        imap.select("INBOX", readonly=True)
        status, numbers = imap.search(None, "ALL")
        assert status == "OK"
        found = []
        for number in numbers[0].split():
            status, fetched = imap.fetch(number, "(BODY.PEEK[])")
            assert status == "OK"
            raw = fetched[0][1]
            message = email.message_from_bytes(raw)
            if message.get_content_type() == "multipart/report":
                found.append((raw, message))
        return found


def describe(raw, message):
    assert message.get_param("report-type") == "delivery-status"
    text, status = message.get_payload()
    assert text.get_content_type() == "text/plain"
    assert status.get_content_type() == "message/delivery-status"
    per_message, per_recipient = status.get_payload()
    assert per_message["X-Haku-Submission-ID"]
    assert per_recipient["Action"] == "failed"
    # Names the original Message by its headers and never copies its body.
    assert b"Subject: Compose " in raw and b"Synthetic." not in raw
    recipient = per_recipient["Final-Recipient"].removeprefix("rfc822; ")
    return f"{recipient}:{per_recipient['X-Haku-Outcome']}"


expected = sorted(sys.argv[1:])
for _ in range(60):
    found = sorted(describe(*notice) for notice in notices())
    if len(found) >= len(expected):
        break
    time.sleep(1)
assert found == expected, found
