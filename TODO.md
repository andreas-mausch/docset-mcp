# TODO

- [x] `get_doc` section extraction: Dash-Fragments und expliziter `section`
      Parameter slicen rustdoc-artige Seiten (`id="method.set_len"`) auf die
      relevante Sektion; Fallback auf ganze Seite.
      Siehe Commit vom 2026-10-19.

Ideen:
- Section-Extraktion auch für andere Docset-Layouts (Qt: `classX.html#details`,
  doxygen: `<div class="memitem">`) — bräuchte Layout-Erkennung je Docset-Familie.
