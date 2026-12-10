"""Submit over both SMTP transports and save the unchanged client copy with IMAP."""
import imaplib
import os
import re
import smtplib
import ssl
import sys

ADDRESS = os.environ["HAKU_SEED_MAIL_ADDRESS"]
PASSWORD = os.environ["HAKU_SEED_MAIL_PASSWORD"]
TLS = ssl.create_default_context(cafile=os.environ["SSL_CERT_FILE"])
SUBMISSION_PORT = int(os.environ["HAKU_SUBMISSION_PORT"])
SUBMISSIONS_PORT = int(os.environ["HAKU_SUBMISSIONS_PORT"])
MESSAGE = (
    f"From: <{ADDRESS}>\r\nTo: <visible@external.test>\r\n"
    "Bcc: <blind@external.test>\r\nSubject: Compose SMTP submission\r\n"
    "\r\n.A synthetic Message.\r\n"
).encode("ascii")


def check_code(result, expected):
    code, reply = result
    assert code == expected, (code, reply)
    return reply


def submit(client):
    check_code(client.mail(ADDRESS), 250)
    check_code(client.rcpt("bad@[192.0.2.1]"), 501)
    check_code(client.rcpt("visible@external.test"), 250)
    check_code(client.rcpt("visible@EXTERNAL.TEST"), 250)
    check_code(client.rcpt("blind@external.test"), 250)
    return client.data(MESSAGE)


def check_before_activation():
    with smtplib.SMTP_SSL("127.0.0.1", SUBMISSIONS_PORT, timeout=10, context=TLS) as smtp:
        smtp.login(ADDRESS, PASSWORD)
        reply = check_code(submit(smtp), 451)
        assert b"no_activation" in reply, reply


def queued_id(response):
    reply = check_code(response, 250)
    assert re.fullmatch(rb"2\.0\.0 OK queued as [a-f0-9-]{36}", reply), reply
    return reply.split()[-1]


def check_after_activation():
    with smtplib.SMTP("127.0.0.1", SUBMISSION_PORT, timeout=10) as smtp:
        check_code(smtp.ehlo(), 250)
        assert smtp.has_extn("starttls") and not smtp.has_extn("auth")
        check_code(smtp.docmd("AUTH", "PLAIN"), 530)
        smtp.starttls(context=TLS)
        check_code(smtp.ehlo(), 250)
        assert smtp.has_extn("auth") and not smtp.has_extn("starttls")
        smtp.login(ADDRESS, PASSWORD)
        check_code(smtp.mail("wrong@example.test"), 550)
        first = queued_id(submit(smtp))

    with smtplib.SMTP_SSL("127.0.0.1", SUBMISSIONS_PORT, timeout=10, context=TLS) as smtp:
        check_code(smtp.ehlo(), 250)
        assert smtp.has_extn("auth") and not smtp.has_extn("starttls")
        smtp.login(ADDRESS, PASSWORD)
        second = queued_id(submit(smtp))
        assert first != second

    # A complete-looking body without the final SMTP marker must never be accepted.
    smtp = smtplib.SMTP_SSL("127.0.0.1", SUBMISSIONS_PORT, timeout=10, context=TLS)
    try:
        smtp.login(ADDRESS, PASSWORD)
        check_code(smtp.mail(ADDRESS), 250)
        check_code(smtp.rcpt("truncated@external.test"), 250)
        check_code(smtp.docmd("DATA"), 354)
        smtp.send(MESSAGE)
    finally:
        smtp.close()

    with imaplib.IMAP4_SSL("127.0.0.1", int(os.environ["HAKU_IMAPS_PORT"]),
                          ssl_context=TLS, timeout=10) as imap:
        assert imap.login(ADDRESS, PASSWORD)[0] == "OK"
        assert imap.create("Sent")[0] == "OK"
        assert imap.append("Sent", None, None, MESSAGE)[0] == "OK"
        assert imap.select("Sent") == ("OK", [b"1"])
        status, messages = imap.fetch("1", "(BODY.PEEK[])")
        assert status == "OK" and messages[0][1] == MESSAGE


def submit_each(*scenarios):
    """Queues one Message per delivery scenario and prints their Submission IDs."""
    queued = []
    with smtplib.SMTP_SSL("127.0.0.1", SUBMISSIONS_PORT, timeout=10, context=TLS) as smtp:
        smtp.login(ADDRESS, PASSWORD)
        for subject, recipients in scenarios:
            check_code(smtp.mail(ADDRESS), 250)
            for recipient in recipients:
                check_code(smtp.rcpt(recipient), 250)
            message = f"From: <{ADDRESS}>\r\nSubject: {subject}\r\n\r\nSynthetic.\r\n"
            queued.append(queued_id(smtp.data(message)).decode())
    print(*queued)


if sys.argv[1:] == ["before-activation"]:
    check_before_activation()
elif sys.argv[1:] == ["after-activation"]:
    check_after_activation()
elif sys.argv[1:] == ["retries"]:
    submit_each(
        ("Compose retry", ["ok@retry.test", "later@retry.test", "bad@retry.test"]),
        ("Compose lost reply", ["lost@retry.test", "gone@retry.test"]),
    )
elif sys.argv[1:] == ["outage"]:
    submit_each(("Compose outage", ["outage@retry.test"]))
else:
    raise SystemExit("expected a Submission test phase")
