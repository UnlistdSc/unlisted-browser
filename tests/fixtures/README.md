# Test fixtures

Local pages for scripted UI checks (`scripts/veil-test.ps1`, `scripts/tier1.ps1`). No scripts,
no network requests. Open with `Start-VeilTest -Fixture plain` (file:// URL).
- `permission.html` — button that calls `Notification.requestPermission()`; shows the site permission card (click Ask, then Block).
- `background-load.html` — navigates to plain.html after 4 s (local script, no network); left in a background tab it shows the strip's unread dot.
- `article.html` — an article with site header, navigation, sidebar and footer around it (reader mode, D-030: the reader shows only the article).
