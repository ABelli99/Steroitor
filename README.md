# Steroitor

Un **notepad potenziato** per Windows, con un'integrazione Git modellata su IntelliJ IDEA.
Si apre in un decimo di secondo, usa 3 MB di RAM e aggiunge Git solo quanto basta: non è un IDE.

## Perché esiste

Steroitor è un **esercizio**. Volevo capire se Claude, il modello di Anthropic, riesce a scrivere
un'applicazione vera **tenendo conto dei cicli macchina**: non solo codice che funziona, ma codice che
costa poco in CPU, memoria e tempo di avvio. Ogni scelta è passata da tre domande:

1. Serve a chi usa l'app come notepad tutti i giorni?
2. Rispetta i budget di performance?
3. Si può caricare solo quando serve, senza pesare sull'avvio?

Se la risposta a una delle tre era "no", la funzione restava fuori. Il codice è stato scritto da Claude
(Claude Code) seguendo [`CLAUDE.md`](CLAUDE.md), che descrive l'app, e [`ROADMAP.md`](ROADMAP.md), che
fissa budget, fasi e confini. Non è destinato alla distribuzione commerciale.

La 1.x era un'app Tauri (Svelte + CodeMirror in WebView2) da circa 75 MB di RAM. La 2.0 è una riscrittura
nativa in Rust, Win32 e Scintilla, con la stessa interfaccia e circa 24 volte meno memoria. Il codice della
1.x resta nella storia git (tag `v1.2.1`).

## Cosa fa

**Editor**
- Tab multiple riordinabili, ricerca e sostituzione, multi-cursore, a capo, minimap opzionale
- Evidenziazione per JS/TS, Java, C/C#, Python, JSON, YAML, Markdown, HTML/XML, CSS, Rust, TOML, INI,
  Batch, PowerShell, SQL, Diff
- Rispetta encoding, BOM e fine riga (CRLF/LF) dei file
- Ripristino della sessione, compreso il testo non salvato; istanza singola
- Nomi delle tab colorati per stato Git (nuovo, modificato)

**Progetti**
- Explorer con albero caricato all'apertura delle cartelle, Quick Open fuzzy (`Ctrl+P`) e aggiornamento
  automatico dal disco
- Più progetti nella stessa finestra, come tab nella barra laterale sinistra
- Più repository nella stessa cartella, ognuno con branch e history propri
- Configurazioni di avvio (▶ Esegui): cartella e comando in un terminale, per progetto

**Git** (usa l'eseguibile `git` di sistema; ogni comando finisce nella Console)
- Colori dei file nell'Explorer e marker nel gutter, come in IntelliJ
- Pannello Commit con staging, confronto prima/dopo ridimensionabile, commit parziale, amend
- Log con grafo, filtri, checkout, cherry-pick, revert, reset, tag, modifica del messaggio di commit
- Push, pull (merge o rebase), fetch, branch, merge, rebase, stash, blame, history di un file
- Merge tool a 3 vie per i conflitti
- Terminale interattivo (PowerShell, cmd, Git Bash, WSL) accanto al log dei comandi

**Plugin di linguaggio** (completamento, errori, vai alla dichiarazione)
- JavaScript / TypeScript (tsserver), Java con Spring e Lombok (jdtls), C / C++ (clangd), COBOL,
  Flutter / Dart, Android / Kotlin, Vue. I server si cercano nel progetto o tra quelli installati e
  partono solo al primo file che li usa.

Le scorciatoie seguono IntelliJ: `Ctrl+K` commit, `Ctrl+Alt+K` commit and push, `Ctrl+Shift+K` push,
`Alt+9` pannello Git, ``Alt+` `` popup VCS, `Ctrl+Alt+S` impostazioni. `Ctrl+D` e `Ctrl+T` cambiano
significato in base al focus (vedi la roadmap).

## I budget e come sono andati

I limiti sono vincolanti: una fase non si chiude se ne sfora uno. Si misurano con
`scripts/measure.ps1` sulla build di release, partendo sempre da una sessione pulita.

| Metrica | Target | Limite | 2.0.0 (nativa) | 1.2 (Tauri) |
|---|---|---|---|---|
| Installer | < 10 MB | 15 MB | **1,5 MB** | 3,8 MB |
| RAM a riposo, 1 file | < 80 MB | 120 MB | **3,0–3,1 MB** | 74,6 MB |
| RAM con un repository aperto | – | 120 MB | **3,7 MB** | 79–83 MB |
| Avvio → finestra pronta | < 500 ms | 1 s | **63–93 ms** a regime | ~400 ms |

### Scelte fatte per i cicli macchina

- **Win32 diretto, niente webview**: WebView2 da solo valeva circa 65 dei 75 MB della 1.x. Tab, barre,
  pannelli e menu sono disegnati con GDI.
- **Scintilla + Lexilla** (l'editor di Notepad++), compilati dai sorgenti: evidenziazione, multi-cursore e
  completamento senza scrivere un editor.
- **Rust con `windows-sys`**: la logica senza UI (file, watcher, repository, tutto Git e il grafo del log)
  sta nel crate `core/`, testato da solo.
- **Terminale su ConPTY chiamata direttamente**, con un emulatore VT minimo: niente librerie che portano
  dipendenze pesanti.
- **Tutto ciò che non serve all'avvio si carica dopo**: i language server partono al primo file del loro
  linguaggio, le cartelle dell'explorer si leggono quando si aprono, i pannelli Git al primo uso.
- **Watcher con debounce**, che ignora `.git`, `node_modules` e il `.gitignore` di ogni repository; lo
  status Git si ricalcola solo per i repository toccati.
- **Git senza lock opzionali** (`GIT_OPTIONAL_LOCKS=0`): i controlli in background non bloccano i comandi
  lanciati da terminale.
- **La ricerca dei repository annidati legge solo il filesystem**, senza processi git: tre livelli al
  massimo, saltando `node_modules`, `target` e le cartelle nascoste.

## Installazione

Scarica `Steroitor_X.Y.Z_x64-setup.exe` dalla pagina
[Releases](https://github.com/ABelli99/Steroitor/releases) e lancialo. L'installazione è per l'utente
corrente e non chiede privilegi di amministratore. Un setup più nuovo aggiorna quella esistente, anche una
1.x, senza installarne una seconda.

Richiede Git installato e nel PATH. Impostazioni e sessione stanno in `%APPDATA%\it.overzoom.steroitor`.

## Sviluppo

Servono Rust stabile (toolchain MSVC), Git e, per l'installer, NSIS (`winget install NSIS.NSIS`).

```
cd native
cargo run --release -- --new-instance <cartella>   # avvio di prova accanto a un'istanza già aperta
cargo test                                       # test dell'app
cargo test -- --ignored real_server              # test coi language server veri (se installati)
cd ../core && cargo test                         # test della logica senza UI
powershell -File native/installer/build.ps1      # build di release e installer
powershell -File scripts/measure.ps1             # misura dei budget
```

Struttura:

```
core/src/            logica senza UI: file, explorer, watcher, repository, Git, grafo del log
native/src/          app Win32: finestra, editor, explorer, pannelli, menu, terminale, plugin
native/vendor/       sorgenti di Scintilla e Lexilla
native/installer/    script NSIS e build dell'installer
scripts/measure.ps1  misura dei budget
```
