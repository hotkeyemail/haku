"""Send a JMAP draft through the seeded Compose stack and check SMTP delivery."""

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
                return
        time.sleep(0.5)
    raise AssertionError("SMTP receiver did not get the JMAP submission")


if __name__ == "__main__":
    main()
