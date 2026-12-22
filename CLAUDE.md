# chartrunner-arcade: Regeln für Agenten

Stand: 20.12.2026. Anchor-Programm `chartrunner_arcade` für ChartRunnerOS (MagicBlock Solana Blitz v11): Tagesbestenlisten je Spiel auf einem Ephemeral Rollup, committed nach Solana **Devnet**. Programm-ID und Stand stehen im `README.md`.

Teil von ChartRunner (gamifiziertes Trading auf Solana, app.chartrunner.xyz). Für alles, was die App betrifft, gelten
die Regeln im privaten App-Repo; bei Widerspruch gilt die App.

## Arbeitsweise

- Branch von `main`, PR nach `main`. Nie direkt auf `main` pushen. **Julian** (`ssjjul3`) reviewt und merged.
- Prüfen: `anchor build` und die Tests unter `programs/`; Testvektoren in `test-vectors/`. Kein CI-Workflow in diesem Repo: Ergebnis im PR nennen.
- **Rote Tests gezielt nachtesten** (Julian 22.12.2026): zuerst nur den roten Test, dreimal hintereinander, nicht gleich alles.
  3 von 3 grün: er wackelt, im PR mit Namen nennen und die Ursache suchen. Sonst beheben. Ändert der Fix Code außerhalb der
  Tests, läuft vor dem Merge wieder alles. Tests nie abschwächen.
- Keinen Test abschalten oder abschwächen, damit CI grün wird. Neue Abhängigkeiten nur nach Rückfrage.
- Dieses Repo ist öffentlich: keine Namen oder Inhalte privater Repos, keine internen Hosts, Projekt-IDs oder App-Pfade hineinschreiben, auch nicht in Commit-Nachrichten.

## Für dieses Repo

- **Nur Devnet, nur Chart Pts.** Der ausgerollte Code bewegt kein Geld, nimmt keinen Einsatz und zahlt nichts aus. Der Pot-Code bleibt hinter seinem Build-Feature; ein Deploy mit diesem Feature oder auf Mainnet nur mit Julians ausdrücklichem Ja.
- Kein Programm-Upgrade und kein Deploy aus einer Session: das macht Julian.

## Immer

- Ein Agent handelt nie: kein Swap, keine Order, keine Überweisung, keine Signatur mit echtem Geld.
- Schlüssel und `.env`-Werte nie ins Repo, in Logs oder in den Chat. Variablennamen lesen ist in Ordnung, Werte nicht.
- Ein Bericht über Code ist eine Beschreibung, keine Messung. Lieber ein Strich als eine Zahl ohne Quelle.
