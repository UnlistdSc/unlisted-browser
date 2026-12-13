# Expectations for fixtures/test-list.txt

first party = the top-level page URL; kind = resource type.

| request URL | first party | kind | decision |
|---|---|---|---|
| https://tracker.test/t.js | https://news.example/ | Script | Block |
| https://tracker.test/t.js | https://tracker.test/ | Script | Block (rule has no $third-party) |
| https://ads.test/x.js | https://news.example/ | Script | Block |
| https://ads.test/x.js | https://ads.test/ | Script | Allow (first party) |
| https://ads.test/allowed/x.js | https://news.example/ | Script | Allow (@@ exception) |
| https://news.example/banner/a.png | https://news.example/ | Image | Block |
| https://news.example/banner/a.js | https://news.example/ | Script | Allow ($image only) |
| https://tracker.test/ | (any) | Document | Allow (top-level never blocked) |
| any blocked URL | host with a per-site exception | any | Allow |
