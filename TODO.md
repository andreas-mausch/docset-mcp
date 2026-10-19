# TODO

## 1. Create a JavaCard docset (none exists)

Checked all 981 docsets in the official Zeal/Dash feeds + user
contributions (Oct 2026): nothing for JavaCard, JCOP or GlobalPlatform —
only Java SE/EE/Jakarta. But the raw material exists: the Oracle Java
Card Development Kit (current: v26.0, https://www.oracle.com/java/
technologies/javacard-downloads.html) ships the javadoc HTML for
`javacard.framework` / `javacardx.*`.

Plan:
1. Download the API-doc/devkit zip, extract the javadoc folder.
2. Convert with https://github.com/william8th/javadocset
   (`javadocset javacard <javadoc-dir>`) — produces a classic-layout
   `.docset` (Info.plist + `Documents/` + `docSet.dsidx`).
3. Drop it into the Zeal docset root; docset-mcp scans the directory
   directly, so it works even without Zeal.
4. Verify over MCP (`APDU`, `Applet.select`, …). Expected to behave like
   the Spring Boot javadoc-8 case (detail-block scope) — a second
   real-world datapoint for the extractor.

JCOP itself stays out of scope: its docs are PDFs, largely vendor-
restricted; no realistic docset source.
