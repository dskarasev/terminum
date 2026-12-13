# SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
"""AC-298. An incomplete workload cannot prove a speedup."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from measure_product import readings  # noqa: E402


class ProductSamples(unittest.TestCase):
    def test_comparable_inputs(self):
        echo = "keys 200/200, missed 0  p50 10.1 ms  p95 13.2 ms  max 45 ms"
        listing = "entries=10000 runs=20 cold_ms p50=10 p95=46 max=60 page_ms p50=2 p95=4 max=6 rss_max_mb=23 PASS"
        self.assertEqual(readings(echo, listing),
                         dict(echo_ms=13.2, listing_ms=46, page_ms=4, rss_mb=23))
        with self.assertRaises(ValueError):
            readings(echo.replace("missed 0", "missed 1"), listing)
        with self.assertRaises(ValueError):
            readings(echo, listing.replace("10000", "100"))


if __name__ == "__main__":
    unittest.main()
