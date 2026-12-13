"""Seeds a TEST profile's archive table (QA only): python -I qa-org-archive-seed.py <veil.db>.

Rows spread over several days so the page shows Today / Yesterday / older day groups.
Never point this at a real profile."""
import sqlite3
import sys
import time

DAY = 86_400_000
now = int(time.time() * 1000)
rows = [
    ("https://news.example.org/world/markets-close-higher", "Markets close higher on rate hopes", 0),
    ("https://docs.rs/gpui/latest/gpui/", "gpui - Rust", 3 * 60_000),
    ("https://github.com/rust-lang/rust/issues/1234", "Tracking issue for const generics defaults", 45 * 60_000),
    ("https://www.wikipedia.org/wiki/Zen_browser", "Zen (web browser) - Wikipedia", 5 * 3_600_000),
    ("https://example.com/", "Example Domain", 9 * 3_600_000),
    ("https://store.example.com/cart", "Your cart - Example Store", DAY + 3_600_000),
    ("https://mail.example.net/inbox", "Inbox (12) - Mail", DAY + 4 * 3_600_000),
    ("https://forum.example.org/t/very-long-thread-title-that-should-be-truncated-with-an-ellipsis-at-the-end-of-the-row", "A very long thread title that should be truncated with an ellipsis at the end of the row when it does not fit", DAY + 6 * 3_600_000),
    ("https://blog.example.dev/2025/archiving-tabs", "Why we archive tabs", 3 * DAY),
    ("https://maps.example.com/place/cafe", "Cafe Aurora - Maps", 3 * DAY + 3_600_000),
    ("https://video.example.tv/watch?v=abc123", "Lo-fi beats to relax to", 12 * DAY),
    ("https://shop.example.shop/item/42", "", 40 * DAY),
]
con = sqlite3.connect(sys.argv[1], timeout=10)
for url, title, age in rows:
    ms = now - age
    con.execute(
        "INSERT INTO archive(url,title,space,archived_ms,last_active_ms,haystack) VALUES(?,?,?,?,?,?)",
        (url, title, 1, ms, ms - 30 * 3_600_000, f"{title.lower()} {url.lower()}"),
    )
con.commit()
con.close()
print(f"seeded {len(rows)} rows")
