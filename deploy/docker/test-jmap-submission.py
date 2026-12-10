"""Send JMAP drafts through the seeded Compose stack.

Checks SMTP delivery and the `deliveryStatus` the sender's client reads afterwards.
"""

import base64
import json
import os
import ssl
import time
import urllib.request
from email import policy
from email.parser import BytesParser
from pathlib import Path

CORE = "urn:ietf:params:jmap:core"
MAIL = "urn:ietf:params:jmap:mail"
SUBMISSION = "urn:ietf:params:jmap:submission"
SUBJECT = "Compose JMAP submission"
ADDRESS = os.environ["HAKU_SEED_MAIL_ADDRESS"]
RECIPIENTS = ["jmap-visible@external.test", "jmap-blind@external.test"]
CONTEXT = ssl.create_default_context(cafile=os.environ["SSL_CERT_FILE"])
CREDENTIAL = base64.b64encode(f"{ADDRESS}:{os.environ['HAKU_SEED_MAIL_PASSWORD']}".encode())


def fetch(url, data=None):
    request = urllib.request.Request(
        url, data=data,
        headers={
            "Authorization": "Basic " + CREDENTIAL.decode(),
            "Content-Type": "application/json",
        },
    )
    with urllib.request.urlopen(request, timeout=10, context=CONTEXT) as response:
        return response.read()


def main():
    session = json.loads(fetch(os.environ["HAKU_EDGE_JMAP_ORIGIN"] + "/.well-known/jmap"))
    account = session["primaryAccounts"][SUBMISSION]
    assert session["accounts"][account]["accountCapabilities"][SUBMISSION]["maxDelayedSend"] == 0

    def call(methods):
        data = {"using": [CORE, MAIL, SUBMISSION], "methodCalls": methods}
        return json.loads(fetch(session["apiUrl"], json.dumps(data).encode()))["methodResponses"]

    identity_reply, mailbox_reply = call([
        ["Identity/get", {"accountId": account}, "identity"],
        ["Mailbox/set", {
            "accountId": account,
            "create": {"drafts": {"name": "JMAP Drafts"}, "sent": {"name": "JMAP Sent"}},
        }, "mailboxes"],
    ])
    identities = identity_reply[1]["list"]
    assert len(identities) == 1 and identities[0]["email"] == ADDRESS
    mailboxes = mailbox_reply[1]["created"]
    draft_box, sent_box = mailboxes["drafts"]["id"], mailboxes["sent"]["id"]
    created, accepted, moved, saved = call([
        ["Email/set", {
            "accountId": account,
            "create": {"draft": {
                "mailboxIds": {draft_box: True},
                "keywords": {"$draft": True},
                "from": [{"email": ADDRESS}],
                "to": [{"email": RECIPIENTS[0]}],
                "bcc": [{"email": RECIPIENTS[1]}],
                "subject": SUBJECT,
                "bodyStructure": {"type": "text/plain", "partId": "body"},
                "bodyValues": {"body": {"value": "A synthetic JMAP draft.\n.Dot-prefixed line."}},
            }},
        }, "draft"],
        ["EmailSubmission/set", {
            "accountId": account,
            "create": {"submission": {"identityId": identities[0]["id"], "emailId": "#draft"}},
            "onSuccessUpdateEmail": {"#submission": {
                f"mailboxIds/{draft_box}": None,
                f"mailboxIds/{sent_box}": True,
                "keywords/$draft": None,
            }},
        }, "send"],
        ["Email/get", {"accountId": account, "ids": ["#draft"]}, "saved"],
    ])
    assert accepted[0] == "EmailSubmission/set" and accepted[1]["created"]["submission"]["id"]
    draft = created[1]["created"]["draft"]
    assert moved[0] == "Email/set" and moved[2] == "send" and draft["id"] in moved[1]["updated"]
    sent = saved[1]["list"][0]
    assert sent["mailboxIds"] == {sent_box: True}
    assert "$draft" not in sent["keywords"] and sent["bcc"][0]["email"] == RECIPIENTS[1]

    url = session["downloadUrl"].format(accountId=account, blobId=draft["blobId"],
                                       name="draft.eml", type="message%2Frfc822")
    original = fetch(url)
    assert original.endswith(b"\r\n") and original.isascii()
    headers, body = original.split(b"\r\n\r\n", 1)
    # This fixture has a short, unfolded Bcc header.
    prepared = b"\r\n".join(
        line for line in headers.split(b"\r\n") if not line.lower().startswith(b"bcc:")
    ) + b"\r\n\r\n" + body
    fixtures = Path(os.environ["HAKU_SMTP_FIXTURES"])
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        for path in fixtures.glob("delivery-*.json"):
            delivery = json.loads(path.read_text())
            message = base64.b64decode(delivery["message"], validate=True)
            if BytesParser(policy=policy.default).parsebytes(message)["Subject"] == SUBJECT:
                assert delivery["recipients"] == RECIPIENTS
                assert message == prepared, "SMTP receiver got different prepared draft bytes"
                print("Compose sent a JMAP draft, kept the Sent copy and delivered the prepared bytes")
                submission = accepted[1]["created"]["submission"]["id"]
                check_status(session, call, account, identities[0]["id"], draft_box,
                             submission, accepted[1]["newState"])
                return
        time.sleep(0.5)
    raise AssertionError("SMTP receiver did not get the JMAP submission")


def check_status(session, call, account, identity, mailbox, accepted_id, accepted_state):
    """Reads `deliveryStatus` after acceptance, a permanent rejection and a lost final reply."""

    def statuses(submission):
        [reply] = call([["EmailSubmission/get", {"accountId": account, "ids": [submission]}, "g"]])
        [found] = reply[1]["list"]
        return found["deliveryStatus"]

    def wait_for(submission, recipient, delivered, smtp_reply):
        """Polls until the recipient shows this status and returns every status seen."""
        seen = []
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            status = statuses(submission)[recipient]
            seen.append((status["delivered"], status["smtpReply"]))
            if seen[-1] == (delivered, smtp_reply):
                return seen
            time.sleep(0.25)
        raise AssertionError(f"{recipient} never showed {delivered} {smtp_reply!r}: {seen[-1]}")

    def send(recipient):
        _, sent = call([
            ["Email/set", {"accountId": account, "create": {"draft": {
                "mailboxIds": {mailbox: True},
                "from": [{"email": ADDRESS}],
                "to": [{"email": recipient}],
                "subject": "Compose JMAP status",
                "bodyStructure": {"type": "text/plain", "partId": "body"},
                "bodyValues": {"body": {"value": "Synthetic."}},
            }}}, "draft"],
            ["EmailSubmission/set", {"accountId": account, "create": {
                "status": {"identityId": identity, "emailId": "#draft"},
            }}, "send"],
        ])
        return sent[1]["created"]["status"]["id"]

    for recipient in RECIPIENTS:
        wait_for(accepted_id, recipient, "unknown", "")
    [changes] = call([["EmailSubmission/changes", {
        "accountId": account, "sinceState": accepted_state,
    }, "c"]])
    assert changes[1]["updated"] == [accepted_id], changes

    # The status reaches a push client that was away while it changed.
    url = (session["eventSourceUrl"].replace("{types}", "EmailSubmission")
           .replace("{closeafter}", "state").replace("{ping}", "0"))
    request = urllib.request.Request(url, headers={
        "Authorization": "Basic " + CREDENTIAL.decode(),
        "Last-Event-ID": f"{account}:{accepted_state}",
    })
    with urllib.request.urlopen(request, timeout=10, context=CONTEXT) as events:
        assert b'"EmailSubmission"' in events.read()

    bad, lost = "status-bad@status.test", "status-lost@status.test"
    script = Path(os.environ["HAKU_SMTP_FIXTURES"]) / "starttls.json"
    try:
        script.write_text(json.dumps({
            "recipient_sequences": {
                bad: ["550 5.1.1 No such user"],
                lost: ["250 2.1.5 Recipient accepted", "451 4.2.1 Later", "451 4.2.1 Later",
                       "550 5.1.1 No such user"],
            },
            "drop_after_data_once": [lost],
        }), encoding="utf-8")
        wait_for(send(bad), bad, "no", "550 5.1.1 No such user")
        submission = send(lost)
        # The reply was lost, so the recipient stays queued while Haku retries.
        seen = wait_for(submission, lost, "queued", "451 4.2.1 Later")
        seen += wait_for(submission, lost, "unknown", "550 5.1.1 No such user")
        assert all(delivered != "no" for delivered, _ in seen), seen
    finally:
        script.unlink(missing_ok=True)
    print("Compose reported deliveryStatus after acceptance, a rejection and a lost reply")


if __name__ == "__main__":
    main()
