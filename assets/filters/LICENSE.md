# Bundled filter lists

| File | List | Source | Licence |
|---|---|---|---|
| `easylist.txt` | EasyList | https://easylist.to/ | GPL-3.0 or CC BY-SA 3.0, at the recipient's choice (https://easylist.to/pages/licence.html) |
| `easyprivacy.txt` | EasyPrivacy | https://easylist.to/ | as EasyList |
| `ublock-filters.txt` | uBlock filters | https://github.com/uBlockOrigin/uAssets | GPL-3.0 |
| `ublock-privacy.txt` | uBlock filters – Privacy | https://github.com/uBlockOrigin/uAssets | GPL-3.0 |
| `adguard-dns.txt` | AdGuard DNS filter (ad, tracking, mobile-ad and device-telemetry servers) | https://github.com/AdguardTeam/AdGuardSDNSFilter | GPL-3.0 |

© their respective authors. VEIL ships them as plain data files and parses them locally with
adblock-rust (network rules and element hiding; scriptlets are not run). They are updated only
when VEIL is rebuilt. The browser never fetches them on its own.
