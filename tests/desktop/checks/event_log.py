"""Read complete records from a report the desktop may still be appending to."""
import json


def records(path):
    try:
        with open(path, "rb") as report:
            # A write can stop in the middle of a UTF-8 character. Decode only
            # newline-terminated JSON. A malformed complete line must still fail.
            return [json.loads(line) for line in report if line.endswith(b"\n") and line.strip()]
    except FileNotFoundError:
        return []


def reports_write(data, transaction_id, agent):
    if agent:
        return transaction_id in data.get("by_agent", [])
    return transaction_id in data["glowing"]
