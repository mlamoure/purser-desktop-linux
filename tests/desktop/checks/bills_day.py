"""The day of the month for the schedule the Bills check makes."""

from __future__ import annotations

import datetime as dt


def day_not_due(today: dt.date) -> int:
    """A day of the month (15 or 28) at least a week from `today`, in both directions.

    A schedule due today is entered at once, which leaves the check no occurrence to act on
    (issue #158). The week also covers a run past midnight and a server on another time zone's
    day. Both days exist in every month, and the form takes 1 to 28.
    """
    return 28 if 8 <= today.day <= 21 else 15
