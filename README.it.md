<div align="center">

<img src="docs/branding/icon.svg" width="88" alt="logo anime-levisione">

# anime-levisione

[![CI](https://github.com/k33wee/anime-levisione/actions/workflows/ci.yml/badge.svg)](https://github.com/k33wee/anime-levisione/actions/workflows/ci.yml)
![Versione](https://img.shields.io/badge/versione-0.9.0-73e2a7)
[![GPL-3.0-only](https://img.shields.io/badge/licenza-GPL--3.0--only-73e2a7)](https://www.gnu.org/licenses/gpl-3.0.html)

[English](README.md) · Italiano

</div>

Un browser anime orientato alla tastiera per **terminali desktop**, con una **GUI desktop** e per **Android**, tutti sullo stesso core Rust.

Cerca su AnimeWorld, AnimeUnity e StreamingCommunity (sub e doppiaggio italiano), gestisci watchlist e progressi, scarica episodi offline e sincronizza facoltativamente i dispositivi tramite un tuo bot Telegram.

<img src="docs/screenshots/library.png" alt="TUI anime-levisione a 2 pannelli con schede, barra di ricerca, metadati e lista episodi" width="760">

*Gli screenshot usano [titoli dimostrativi sintetici](docs/screenshots/README.md), non locandine o fotogrammi dei provider.*

## Utilizzo

**TUI desktop** — scarica l'eseguibile per Linux, macOS o Windows dall'[ultima release](https://github.com/k33wee/anime-levisione/releases/latest) (oppure installa con Cargo: `cargo install --path crates/tui --locked`). Installa **mpv** (consigliato per ripresa automatica e episodi visti) o **VLC** per la riproduzione, e facoltativamente `ffmpeg` per i download.

```sh
anime-levisione              # apri le ultime uscite
anime-levisione "frieren"    # apri direttamente una ricerca
anime-levisione --demo       # anteprima offline (nessuna rete né salvataggi)
```

**GUI desktop** — prendi il programma di installazione dall'[ultima release](https://github.com/k33wee/anime-levisione/releases/latest): `…-desktop-x86_64-unknown-linux-gnu.AppImage` (oppure `.deb`/`.rpm`), `…-desktop-aarch64-apple-darwin.dmg` (Intel: `x86_64-apple-darwin`), `…-desktop-x86_64-pc-windows-msvc.exe` (oppure `.msi`). Riproduce con gli stessi **mpv**/VLC della TUI e condivide `library.json`, `config.toml` e l'account Telegram con essa, quindi usane uno alla volta.

**Android** — scarica `anime-levisione-<version>-android.apk` dall'[ultima release](https://github.com/k33wee/anime-levisione/releases/latest) su Android 8.0+. Non servono player esterni né `ffmpeg`.

## Guide

<details>
<summary>GUI desktop (Tauri)</summary>

Una finestra nativa (Tauri v2, React) sullo stesso core di TUI e APK: Home con binari e featured, ricerca con filtri provider/audio e ricerche recenti, pagine dei titoli con marker "visto", La mia lista e "continua a guardare", download con `ffmpeg` e coda, e tutte le impostazioni (modalità privata, audio preferito, episodio successivo automatico, mirror, sync Telegram, export diagnostica, controllo aggiornamenti).

- **Player:** gli episodi si aprono in **mpv** (consigliato: ripresa, episodi visti, episodio successivo automatico) o **VLC**, configurabile in Impostazioni → Eseguibile del player. Se uno stream offre più lingue la GUI chiede prima di riprodurre; la scelta diventa l'audio preferito. VLC impiega diversi secondi ad avviare gli stream di StreamingCommunity perché analizza ogni traccia sottotitolo, quindi l'app consegna a VLC una copia della playlist senza i sottotitoli facoltativi (circa metà del tempo; mpv li tiene tutti). Se mpv è installato ma è selezionato un altro player, Impostazioni propone di passare a mpv con un clic.
- **Copertine:** i titoli salvati conservano la copertina che avevano quando li hai aggiunti. Copertine mancanti o su host che il provider non usa più vengono aggiornate dal provider in background, quando un titolo riappare nei risultati e quando lo apri.
- **Download:** l'icona di download accanto a un episodio accoda un job `ffmpeg`; la schermata Download mostra avanzamento, velocità e coda (un download alla volta). Gli episodi scaricati sono elencati lì e si riproducono senza rete.
- **Scorciatoie:** `1`–`5` passano tra Home · Cerca · La mia lista · Download · Impostazioni, `/` porta il focus sulla ricerca, `Esc` chiude un titolo o una finestra.
- **Flag:** `anime-levisione-desktop --data-dir DIR` apre un'altra libreria; `--demo` mostra un'anteprima con il catalogo dimostrativo offline (nessun provider, nessun salvataggio). Lo stesso catalogo alimenta `bun run dev` in un normale browser.

Compilazione e sviluppo: [apps/desktop/README.md](apps/desktop/README.md).

</details>

<details>
<summary>Comandi e funzioni della TUI</summary>

La TUI usa un layout a 2 pannelli: **Titoli** a sinistra (`Discover/Search`, `Continue`, `Watchlist`, `Offline`) e **Dettagli + Episodi** a destra, con barra di ricerca/filtri in alto e barra di stato in basso. I terminali stretti mostrano automaticamente il pannello attivo.

| Tasto | Azione |
| --- | --- |
| `/` | Cerca (`↑` / `↓` scorre le ricerche recenti) |
| `1`–`4`, `[` / `]` | Cambia scheda: Discover · Continue · Watchlist · Offline |
| `h` / `l`, `Tab` | Sposta il focus tra Titoli ↔ Episodi |
| `j` / `k`, frecce | Muovi selezione (`g` / `G` primo / ultimo) |
| `Enter` | Apri episodi (in Continue: riprendi subito) / riproduci |
| `A`, `s`, `n`, `N` | Scegli audio / ricomincia / successivo / precedente |
| `w`, `m`, `d` | Watchlist / segna visto / scarica (accoda se occupato) |
| `i`, `f`, `p`, `a` | Sinossi completa / filtra episodi / fonte / filtro sub-dub |
| `P` | Attiva/disattiva e salva la modalità privata |
| `Ctrl+x`, `Ctrl+d` | Ferma riproduzione / annulla download e coda |
| `,`, `!`, `?`, `q` | Impostazioni interattive / diagnostica e avvisi / guida / esci |

- **Lingua audio preferita:** Imposta `preferred_audio` da `,` Impostazioni (`ita`, `jpn`, `eng` o `Ask every time`) per scegliere automaticamente la lingua; premi `A` su un episodio per aprire comunque il selettore.
- **Mouse:** Clic per selezionare tab, titoli ed episodi, rotella per scorrere (attivo per default; tieni Shift per selezionare il testo del terminale). Disattivala con `--no-mouse` o in `,` Impostazioni.

</details>

<details>
<summary>Altri screenshot</summary>

| Selettore audio TUI | Home Android |
| --- | --- |
| <img src="docs/screenshots/audio-picker.png" alt="Selettore lingua audio nella TUI" width="460" loading="lazy"> | <img src="docs/screenshots/android-home.png" alt="Schermata home Android" width="210" loading="lazy"> |

| Dettagli Android | Selettore audio Android |
| --- | --- |
| <img src="docs/screenshots/android-detail.png" alt="Dettagli titolo ed episodi Android" width="210" loading="lazy"> | <img src="docs/screenshots/android-player-audio.png" alt="Scelta lingua audio su Android" width="210" loading="lazy"> |

<img src="docs/screenshots/android-fullscreen.png" alt="Player Android a schermo intero orizzontale" width="640" loading="lazy">

</details>

<details>
<summary>Download e visione offline</summary>

Premi `d` su un episodio nella TUI per scaricarlo con `ffmpeg`. Premendo `d` su altri episodi vengono aggiunti alla coda.

- **Traccia audio:** Usa `preferred_audio` oppure chiede quale lingua salvare quando ce ne sono più di una; `Esc` annulla.
- **Destinazione:** Salvato in `download_dir` (default: cartella Video di sistema, visibile in `,` Impostazioni) come `Titolo [provider-id]/Episodio N.mkv`.
- **Avanzamento e annullamento:** La barra di stato mostra dimensione, stima totale, percentuale, velocità ed episodi in coda. `Ctrl+d` interrompe `ffmpeg`, rimuove i file parziali e svuota la coda.
- **Scheda Offline (`4`):** Mostra gli episodi scaricati con i loro manifest per riprodurli senza connessione.

Su **Android**, i download sono gestiti nell'app (solo Wi-Fi per default) con pausa, ripresa, rimozione e riproduzione offline anche dopo la scadenza dei link.

</details>

<details>
<summary>Sincronizzazione Telegram personale (solo token)</summary>

Sincronizza watchlist, episodi visti e punti di ripresa tra **TUI ↔ TUI**, **TUI ↔ Android** e **Android ↔ Android** usando un tuo bot Telegram dedicato — senza account dell'app né server esterni.

1. Apri **@BotFather** su Telegram, invia `/newbot` e copia il token del bot.
2. Apri la chat privata con il tuo nuovo bot e invia `/start`.
3. Collega il bot da `,` Impostazioni nella TUI (oppure **Impostazioni → Personal Telegram sync** su Android), o da CLI:

```sh
anime-levisione login     # incolla il token @BotFather nel prompt nascosto
anime-levisione sync      # sincronizzazione manuale bidirezionale
anime-levisione logout    # scollega localmente (conserva dati locali e remoti)
```

4. Su ogni altro dispositivo incolla lo **stesso token `@BotFather`** (invia `/start` al bot se sono passate più di 24 ore, oppure indica il tuo Chat ID numerico).

Liste e progressi vengono salvati in un documento JSON compresso e fissato (`anime-levisione-v2.json.gz`) nella chat del bot. Vedi [docs/telegram-sync.md](docs/telegram-sync.md) per dettagli, limiti e migrazione da v1.

</details>

<details>
<summary>Impostazioni, mirror dei provider e opzioni CLI</summary>

Premi `,` nella TUI per cambiare **Player** (`mpv` / `vlc`), **Preferred audio**, **Private mode**, **Mouse capture** e **Telegram sync** — le modifiche vengono salvate subito in `config.toml`.

Opzioni e sottocomandi CLI utili:

```sh
anime-levisione --player mpv     # scegli l'eseguibile del player
anime-levisione --no-mouse       # disattiva la cattura del mouse, selezione testo del terminale
anime-levisione --private        # disabilita sync e salvataggi automatici
anime-levisione --data-dir DIR   # usa una cartella dati separata
anime-levisione search "title" --json
anime-levisione doctor           # verifica player, ffmpeg e provider
```

I provider ruotano spesso dominio. Il core Rust verifica URL configurato, domini funzionanti in cache (`domains.json`), mirror personalizzati e la lista condivisa dei domini (scaricata dal repository del progetto, tenuta in cache e aggiornata almeno ogni dodici ore), migrando automaticamente anche in caso di errore durante l'uso. Per aggirare blocchi DNS/SNI aggiungi mirror in `config.toml` (es. `streamingcommunity_domains = ["https://mirror.example"]`) o in **Impostazioni → Provider mirrors** su Android. Come ultima risorsa l'app scarica la lista condivisa [`domains.json`](https://github.com/k33wee/anime-levisione/blob/main/domains.json) (aggiornata ogni giorno da un job pianificato), la valida come ogni altro candidato e la mette in cache; imposta `domain_list_url` in `config.toml` per usare un'altra lista, o a stringa vuota per disattivarla.

</details>

<details>
<summary>Installazione APK Android e risoluzione problemi</summary>

Scarica `anime-levisione-<version>-android.apk` dalle [Release](https://github.com/k33wee/anime-levisione/releases/latest) (verifica con `SHA256SUMS`) e aprilo sul dispositivo, oppure installa con ADB:

```sh
adb install anime-levisione-<version>-android.apk
```

- **"App non installata" su una copia esistente:** Gli APK di release e debug hanno firme diverse. Disinstalla prima la vecchia versione (sincronizza su Telegram prima se vuoi mantenere la libreria).
- **Errore di analisi / "non compatibile":** Richiede Android 8.0 (API 26) o successivo. Tutte e quattro le ABI (`arm64-v8a`, `armeabi-v7a`, `x86_64`, `x86`) sono incluse.
- **Rifiuto "downgrade":** Usa `adb install -d` oppure disinstalla prima.
- **Play Protect:** Seleziona *Altri dettagli → Installa comunque* per installazioni manuali.

Vedi [android/README.md](android/README.md) per compilazione Android, archiviazione e test.

</details>

<details>
<summary>Log diagnostici</summary>

Tutti i client mantengono log JSONL locali a rotazione (2 file × 256 KiB). Nulla viene inviato automaticamente. I log registrano versioni, timestamp, nomi dei provider, codici HTTP, categorie strutturali degli errori e file/riga di eventuali crash — mai titoli, ricerche, URL, percorsi o token Telegram.

- **TUI:** Esegui `anime-levisione logs > diagnostics.jsonl` (funziona anche con `library.json` bloccato o corrotto; `--demo` non scrive file). Premi `!` nella TUI per vedere stato provider e cronologia avvisi.
- **GUI desktop:** **Impostazioni → Providers & support → Export logs** salva uno snapshot dove scegli (`--demo` non scrive nulla).
- **Android:** **Impostazioni → Providers & support → Export diagnostic logs**.

</details>

<details>
<summary>Compilazione da sorgenti e sviluppo</summary>

Richiede **Rust 1.88+**; la GUI desktop richiede anche [bun](https://bun.sh) (Linux: `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf`).

```sh
git clone https://github.com/k33wee/anime-levisione
cd anime-levisione
cargo install --path crates/tui --locked
```

Comandi di sviluppo:

```sh
make help          # mostra i target disponibili
make ci            # fmt, clippy, test e commitlint
make desktop       # GUI desktop con hot reload (ARGS=--demo per l'anteprima offline)
make desktop-build # programmi di installazione desktop in target/release/bundle
make bindings      # rigenera i binding Kotlin UniFFI dopo modifiche al core
make hooks         # installa gli hook git commit-msg e pre-push
make act           # esegue la CI in locale con Docker
```

| Percorso | Contenuto |
| --- | --- |
| `crates/core` | Provider, rilevamento domini, libreria, motore player (mpv/VLC, ffmpeg), `service` indipendente dalla piattaforma e sync Telegram |
| `crates/tui` | Interfaccia terminale e CLI |
| `crates/bindgen` | Generatore di binding Kotlin UniFFI |
| `apps/desktop` | GUI desktop Tauri v2: comandi/eventi Rust sul core, frontend React |
| `android` | App Android in Jetpack Compose + Media3 (UI e glue del player sulla facciata UniFFI del core) |
| `docs/branding` | [Icona modificabile e generazione asset](docs/branding/README.md) |

I commit seguono [Conventional Commits](https://www.conventionalcommits.org).

</details>

## Licenza

GPL-3.0-only. Nessun contenuto multimediale è incluso. Il progetto non è affiliato ai provider, a Telegram o a Rai/Melevisione. Usa i servizi di terze parti nel rispetto dei diritti e dei termini applicabili.
