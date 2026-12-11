"""Probe the Relay's HTTP admission through the private Compose network."""

import http.client
import json
import os

HOST = "relay"
PORT = 8082
AUTH = {"Authorization": f"Bearer {os.environ['HAKU_RELAY_SECRET']}"}
HEADERS = {
    **AUTH,
    "X-Haku-Envelope-Sender": "sender@example.test",
    "X-Haku-Destination-Domain": "relay.test",
    "X-Haku-Recipients": "recipient@relay.test",
    "X-Haku-8bit-Body": "false",
    "X-Haku-Submission-Id": "limit-submission",
    "X-Haku-Job-Id": "limit-job",
    "X-Haku-Attempt-Id": "limit-attempt",
}
MESSAGE = b"Subject: Limit probe\r\n\r\nProbe.\r\n"


def request(method, path, headers, body=None):
    connection = http.client.HTTPConnection(HOST, PORT, timeout=5)
    try:
        connection.request(method, path, body=body, headers=headers)
        response = connection.getresponse()
        return response.status, response.read()
    finally:
        connection.close()


status, _ = request("GET", "/status", {})
assert status == 401, status
status, body = request("GET", "/status", AUTH)
assert status == 200 and json.loads(body)["static_routes"]["relay.test"] == {
    "host": "smtp-receiver",
    "port": 2525,
}, (status, body)

for headers in (
    {"X-Haku-Recipients": ",".join(f"r{i}@relay.test" for i in range(101))},
    {"X-Haku-Recipients": "x" * (32 * 1024)},
    {"Content-Length": str(int(os.environ["HAKU_MAX_MESSAGE_SIZE"]) + 8 * 1024 + 1)},
):
    status, _ = request(
        "POST", "/deliver",
        {**HEADERS, "Content-Length": str(len(MESSAGE)), "Expect": "100-continue", **headers},
    )
    assert status == 413, (list(headers), status)

status, body = request(
    "POST", "/deliver",
    {**HEADERS, "X-Haku-Recipients": ",".join(f"r{i}@relay.test" for i in range(100))},
    MESSAGE,
)
assert status == 200 and len(json.loads(body)["outcomes"]) == 100, status
