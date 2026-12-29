import datetime as dt
import unittest

from bills_day import day_not_due


class DayTests(unittest.TestCase):
    def test_every_date_of_four_years(self):
        day = dt.date(2026, 1, 1)
        while day < dt.date(2030, 1, 1):  # February 29 is in 2028
            chosen = day_not_due(day)
            self.assertIn(chosen, range(1, 29), day)
            due = [day + dt.timedelta(days=n) for n in range(61)
                   if (day + dt.timedelta(days=n)).day == chosen]
            self.assertGreaterEqual((due[0] - day).days, 7, day)
            # Within the 60 days Purser plans ahead: one to skip and one to enter.
            self.assertGreaterEqual(len(due), 2, day)
            before = max(day - dt.timedelta(days=n) for n in range(1, 32)
                         if (day - dt.timedelta(days=n)).day == chosen)
            self.assertGreaterEqual((day - before).days, 7, day)
            day += dt.timedelta(days=1)


if __name__ == "__main__":
    unittest.main()
