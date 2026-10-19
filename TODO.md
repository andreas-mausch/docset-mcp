# TODO

- [ ] `get_doc` section extraction: Dash-Fragments (`#//dash_ref_…/Method/set_len/0`)
      werden aktuell nur abgeschnitten -> immer die ganze Seite (rustdoc-Seiten sind
      400k+ Zeichen, sprengt Agent-Contexts). Idee: letzten Fragment-Bestandteil
      (`set_len`) auf rustdoc-Anker mappen (`id="method.set_len"`) und von dort bis
      zum nächsten Anker derselben Art slicen; Fallback auf ganze Seite wie bisher.
      Siehe Loop-Analyse vom 2026-10-19: Modell versuchte 6x vergeblich per Fragment
      nur `set_len` zu holen, bis der max_chars-Cap (100k) kam.
- [ ] Optional dabei: `section`-Parameter explizit anbieten (z. B. `section: "method.set_len"`),
      damit Modelle nicht auf die Fragment-Idee angewiesen sind.
