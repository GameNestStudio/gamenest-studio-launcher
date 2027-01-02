# GameNest Studio Launcher

Die Plattform des GameNest Studios: Software wie NestClick holen, herunterladen, aktuell halten und
starten. Spiele aus jeder Engine kann der Launcher auch, mit Spielzeit und Erfolgen im GameNest-Konto;
öffentlich werden sie später. Gebaut mit **Tauri 2 (Rust)** und **Svelte 5**.

> **Stand:** Shop, Herunterladen, Aktualisieren und Spielen sind echt.
> Bibliothek und Spielzeit gehören zum GameNest-Konto. Der Launcher merkt sich Konten auf diesem PC,
> nur das aktive spricht mit dem Server. Erfolge kommen später.

## So funktioniert es

- **Shop:** `catalog/games.json` aus diesem Repository (`src-tauri/src/catalog.rs`, `CATALOG_URL`) plus das
  jeweils neueste GitHub-Release. Der letzte Stand wird zwischengespeichert: Start ohne Wartezeit
  und auch offline. Ein offener Launcher holt die Liste alle 30 Minuten neu: Ein neuer Eintrag
  erscheint ohne Neustart und ohne Launcher-Update.
- **Installieren:** ZIP oder einzelne `.exe` laden (mit Pause/Fortsetzen), gegen die SHA-256-Prüfsumme
  von GitHub prüfen, entpacken, alten Ordner erst nach Erfolg ersetzen. Scheitert das Austauschen,
  kommt der alte zurück.
- **Godot-Pakete (`.pck`):** Der Launcher liest die Engine-Version aus dem Paket, lädt einmalig das
  offizielle, signierte Godot dieser Version von `godotengine/godot-builds`, prüft es gegen deren
  SHA-512-Liste und startet `godot.exe --main-pack <spiel.pck>`.
- **Alle anderen Spiele** (Unity, Unreal, GameMaker, eigene Engines) starten mit ihrer eigenen `.exe`.
- **Spielen:** Der Launcher verkleinert sich (abschaltbar in den Einstellungen) und kommt zurück, wenn
  das Spiel endet; die Spielzeit wird gutgeschrieben. Ein Spiel läuft, solange irgendein Programm aus seinem Ordner läuft. Startet
  die `.exe` nur ein anderes Programm und endet dann (Unreal), wartet der Launcher bis zu 5 Sekunden
  darauf. „Beenden“ schließt alle Programme aus dem Ordner.
- **Software** steht im Shop an erster Stelle. Sie kommt nicht ins Konto, hat keine Spielzeit und
  startet auch, während ein Spiel läuft.
- **Spiele** sind noch nicht öffentlich: Ihr Bereich im Shop zeigt nur „Coming soon“ und „Request access“
  (`src/components/GamesSoon.svelte`). Der Knopf merkt die Anfrage beim Konto vor und schaltet nichts frei.
  Wer ein Spiel schon in der Bibliothek hat, startet und aktualisiert es dort weiter; deshalb bleibt es in
  `catalog/games.json`.
- **Daten:** `%LOCALAPPDATA%\cc.gamenest.studio\` (`games\`, `software\`, `runtimes\`, `library.json`,
  `installs.json`, `catalog-cache.json`).

## Menü, Konten und Offline-Modus

- **Menü:** Ein Klick auf „GameNest Studio“ oben links öffnet es: Account wechseln, Abmelden, Offline
  oder online gehen, nach Launcher-Updates suchen, Einstellungen und Beenden. Abgemeldet bleiben nur
  die letzten drei.
- **Gemerkte Konten:** Mehrere Konten bleiben auf diesem PC, ein Klick wechselt. Nur das aktive spricht
  mit dem Server, die anderen ruhen mit ihrem Ordner (`accounts\<Konto-ID>\`). „Abmelden“ oder
  „Vergessen“ entfernt ein Konto von diesem PC.
- **Zurück auf 0.6.0:** Wer 0.6.0 wieder installiert, ist dort einmal abgemeldet (verloren geht nichts)
  und meldet sich mit dem Passwort an. Nach dem nächsten Update sind die gemerkten Konten wieder da.
- **Offline-Modus:** Der Launcher spricht nicht mit dem GameNest-Server, man bleibt angemeldet und kann
  spielen. Spielzeit und Erfolge werden gesendet, sobald man wieder online geht. Shop, Downloads und
  die Update-Prüfung laufen weiter. Der Modus gilt für alle Konten und übersteht einen Neustart.
- **Update von Hand:** „Nach Launcher-Updates suchen“ benutzt dieselbe Prüfung wie der Start.
  „Jetzt installieren“ geht nicht, solange ein Spiel oder ein Download läuft.
- **`settings.json`** (im Datenordner, für alle Konten):
  `{ "offlineMode": false, "minimizeOnPlay": true }`. Fehlt die Datei oder ein Feld oder ist sie
  kaputt, gelten diese Werte.

## Neue Spiele und Software in den Shop

Ein Eintrag in `catalog/games.json`. Spiele erscheinen zurzeit nicht im Shop (siehe oben). Optional dazu
`tagline`, `tags`, `palette` (zwei Farben) und `status: "coming-soon"`. Alles, was kein Godot-Paket ist,
braucht `exe`:

| Feld | Bedeutung |
|---|---|
| `exe` | Startdatei im ZIP, z. B. `"MeinSpiel.exe"`. Fehlt sie, ist es ein Godot-Paket. |
| `args` | Startparameter, z. B. `["-windowed"]` |
| `workdir` | Arbeitsordner im ZIP. Ohne Angabe der Ordner der Startdatei. |
| `asset_suffix` | Endung der Datei im Release, sonst `.zip`. Mit `.exe` ist der Download das Programm selbst. |
| `icon` | Logo statt des gezeichneten Musters: `https`-Adresse eines PNG, höchstens 1 MiB, am besten quadratisch. Der Launcher merkt sich das Bild einen Tag lang (`src-tauri/src/icons.rs`). |

Software steht in der Liste `software` neben `games`, mit denselben Feldern. `exe` ist dort Pflicht, und
ohne `asset_suffix` wird die Datei gesucht, die genau so heißt:

```json
{
  "games": [
    { "id": "mein-spiel", "name": "Mein Spiel", "description": "…", "repo": "GameNestStudio/mein-spiel", "exe": "MeinSpiel.exe" }
  ],
  "software": [
    { "id": "nestclick", "name": "NestClick", "description": "…", "repo": "GameNestStudio/nestclick", "exe": "nestclick.exe" }
  ]
}
```

Regeln für Spiele-Macher:

- Spielstände gehören in den Benutzerordner (`%APPDATA%`). Ein Update ersetzt den ganzen Spielordner.
- Eine Datei in einem GitHub-Release darf höchstens 2 GB groß sein.
- Unreal: beim Verpacken die Laufzeitdateien mit einpacken („app-local prerequisites“).
- Programme, die Administratorrechte verlangen, startet der Launcher nicht.
- Unsignierte Programme kann Windows blockieren (Smart App Control) oder ein Virenschutz entfernen.
  Der Launcher sagt dann, woran es liegt.
- Mit `account: true` bekommt ein Spiel die GameNest-Anmeldung als Umgebungsvariablen (`play.rs`,
  `game_env`). Im Offline-Modus bekommt es kein `GAMENEST_ACCESS_TOKEN`, nur `GAMENEST_USER_ID` und
  `GAMENEST_USERNAME`. Software bekommt nichts davon.

## Starten

Einmalig: Rust (MSVC), Node 24 und pnpm installieren, dann

```powershell
pnpm install
```

Der Launcher braucht die Adresse des GameNest-Servers und dessen öffentlichen Schlüssel. Beides
steht in `src-tauri/api.env` (nicht im Repo, Vorlage: `src-tauri/api.env.example`) und wird beim
Bauen eingebaut. Für die Entwicklung legt ein Skript auf dem Server im Heimnetz (CT 122) ein
Test-Konto an und schreibt die Datei, in Git Bash:

```bash
ssh host1 'pct exec 122 -- bash -s' < scripts/dev-test-account.sh > src-tauri/api.env
```

Anmelden dann mit `GAMENEST_TEST_EMAIL` und `GAMENEST_TEST_PASSWORD` aus der Datei. Erneut
ausführen gibt dem Test-Konto ein neues Passwort. Ohne Schlüssel startet `pnpm tauri dev` mit einer
Warnung (Anmelden geht dann nicht), `pnpm tauri build` bricht ab.

| Befehl | Wirkung |
|---|---|
| `pnpm tauri dev` | Launcher als Desktop-App starten (mit Live-Neuladen) |
| `pnpm dev` | nur die Oberfläche im Browser unter http://localhost:1420 |
| `pnpm check` | Typprüfung |
| `cargo test --manifest-path src-tauri/Cargo.toml --lib` | Tests der Rust-Seite |
| `cargo test --manifest-path src-tauri/Cargo.toml --lib -- --ignored` | Live-Tests gegen den Server im Heimnetz (braucht `api.env`) |
| `pnpm tauri build` | Installer bauen (`src-tauri/target/release/bundle/nsis/`) |

Alles zurücksetzen: Launcher schließen und `%LOCALAPPDATA%\cc.gamenest.studio\` löschen.

## Neue Version herausgeben

Der Launcher fragt beim Start `https://downloads.gamenest.cc/launcher/latest.json` und installiert
eine höhere Version, bevor er aufgeht (wie bei Steam; `src-tauri/src/self_update/`). Gibt es keine,
ist der Server nicht erreichbar oder scheitert das Update, startet er normal. Scheitert das
Windows-Installationsprogramm einer Version zweimal (etwa weil ein Virenscanner es blockiert),
startet der Launcher wieder normal und versucht diese Version nur noch einmal am Tag
(`update-attempt.json` im lokalen Datenordner). `pnpm tauri dev` prüft nie. Den Download-Dienst
beschreibt `gamenest-web/infra/downloads/README.md`.

| Befehl | Wirkung |
|---|---|
| `pnpm release 0.2.0` | echte Version: nur von einem sauberen `main` (auch ohne unversionierte Dateien), Tag `v0.2.0` darf es noch nicht geben; setzt die Versionsnummer, committet `release: v0.2.0`, Tag `v0.2.0` |
| `pnpm release 0.1.91 --test` | Testkanal `/launcher-test/` (für Probeläufe): ändert keine Datei, Version und Adresse kommen per `--config` in den Build. Testnummern bleiben **unter** der echten Version |
| `pnpm test:release` | Tests der Regeln (`scripts/release-lib.mjs`) |

Das Skript (`scripts/release.mjs`) lässt erst die Tests laufen, verlangt eine höhere Nummer als
die auf dem Kanal, baut gegen `https://api.gamenest.cc`, signiert und lädt erst den Installer,
**zuletzt** `latest.json` hoch. Jede Datei geht erst online, wenn sie auf dem Server mit der
richtigen Prüfsumme angekommen ist; ein abgebrochener Upload lässt nichts Halbes zurück. Danach
committet es (echte Versionen) und prüft von außen, ob alles ankommt.

- **Bricht es vor dem Hochladen von `latest.json` ab** (Tests, Build, Netz): Die Versionsdateien
  werden zurückgesetzt, nichts ist committet, dieselbe Nummer geht beim nächsten Versuch.
- **Danach** ist die Version draußen und die Nummer vergeben; scheitert nur die Prüfung von außen,
  die Meldung lesen und mit der nächsten Nummer weitermachen.

**Die Versionsnummer ist mitsigniert** (`requireSignedVersion`): Ein Launcher nimmt nur ein Update,
dessen `latest.json` genau die Nummer nennt, mit der der Installer signiert wurde. Ein alter
Installer lässt sich also nicht als neue Version unterschieben. Weil Testversionen mit demselben
Schlüssel signiert sind, verlangt das Skript für den Testkanal eine Nummer unter der echten.

**Der Update-Schlüssel** liegt in `%USERPROFILE%\.tauri\gamenest-studio-updates.key` (ohne
Passwort, nie im Repo; anderer Ort über `GAMENEST_UPDATE_KEY`). Das Skript gibt ihn nur als Pfad an
Tauri weiter. Der öffentliche Teil daneben (`.key.pub`) steht in `src-tauri/tauri.conf.json`;
das Skript bricht ab, wenn die beiden nicht zusammenpassen. **Eine Sicherung des Schlüssels muss
es geben:** Ist er weg, bekommen installierte Launcher keine Updates mehr, und jeder müsste einmal
von Hand neu installieren. Eine fehlerhafte Version ersetzt man durch eine neue, höhere Nummer;
zurück auf eine ältere geht ein Update nicht.

## Ordner

```
src/
├─ App.svelte              Fensterleiste + aktuelle Seite
├─ app.css                 Farben, Schriften, Knöpfe (GameNest-Marke)
├─ components/             TitleBar, GameAction (Holen/Installieren/Spielen/Starten), Cover, Icons
├─ pages/                  Shop, ShopGame, Library, Achievements, Downloads, Profile, Settings, Login
├─ update/                 kleines Fenster „GameNest wird aktualisiert …“ (update.html)
└─ lib/
   ├─ api.ts               EINZIGE Verbindung zur Rust-Seite
   ├─ launcher.svelte.ts   App-Zustand und Download-Warteschlange
   ├─ shop-texts.ts        Wörter für die Bereiche „Spiele“ und „Software“
   ├─ startup.ts           Hauptfenster wartet auf die Update-Prüfung
   └─ window.ts            eigene Fensterknöpfe
src-tauri/src/
├─ account/               GameNest-Konto: Anmelden, lokale Kopie, Abgleich mit dem Server
├─ catalog.rs              Shop: games.json + GitHub-Releases, Zwischenspeicher
├─ icons.rs                Logos der Einträge laden, prüfen und merken
├─ install.rs              Prüfen, Installieren, Aktualisieren, Deinstallieren
├─ download.rs             Download mit Pause/Fortsetzen
├─ runtime.rs              Godot-Version erkennen, Godot laden und prüfen
├─ play.rs                 Spiel starten und beenden, Spielzeit, Launcher verkleinern
├─ processes.rs            Welche Programme aus einem Ordner laufen
├─ software.rs             Software starten
├─ self_update/            Selbst-Update beim Start: Prüfung, Update-Fenster, Tor fürs Hauptfenster
├─ library.rs              Bibliothek und „Holen“ (über das Konto)
└─ state.rs, storage.rs    gemeinsamer Zustand, Dateien
```

## Lizenz

MIT, siehe [`LICENSE`](LICENSE). Die mitgelieferten Schriften stehen unter der SIL Open Font License,
siehe [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md).
