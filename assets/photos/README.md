# Photographs of the new tab page (online)

`catalog.tsv` lists the photographs "New photos" goes through (D-045), one per line:
id, path on Wikimedia Commons, author, topic, brightness, window tone, accent, then where its
small copy sits in `thumbs.bin` (offset, length). `thumbs.bin` holds the 288 x 180 copies the
pickers show, one JPEG after another.

Every photograph was looked at by hand and is published on Wikimedia Commons under
[CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/); its page there
(`https://commons.wikimedia.org/wiki/File:<name>`) names the author and the source. The browser
shows the author and links to that page.

The large copies are not part of the program: they are downloaded from `upload.wikimedia.org`
once the user chooses "New photos" (docs/SECURITY.md §4).
