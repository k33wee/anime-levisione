<div align="center">

<img src="docs/branding/icon.svg" width="96" alt="Logo anime-levisione">

# anime-levisione

[![CI](https://github.com/k33wee/anime-levisione/actions/workflows/ci.yml/badge.svg)](https://github.com/k33wee/anime-levisione/actions/workflows/ci.yml)
![Versione](https://img.shields.io/badge/versione-0.6.0-73e2a7)
[![GPL-3.0-only](https://img.shields.io/badge/licenza-GPL--3.0--only-73e2a7)](https://www.gnu.org/licenses/gpl-3.0.html)

[English](README.md) · Italiano

</div>

Un browser anime per **terminale desktop** e **Android**. Entrambi i client cercano
su AnimeWorld, AnimeUnity e StreamingCommunity, salvano watchlist e progressi e
permettono di scegliere la lingua audio prima della riproduzione.

I provider offrono soprattutto contenuti doppiati o sottotitolati in italiano.
Cambiano dominio spesso: il core Rust condiviso cerca indirizzi alternativi
quando uno smette di funzionare.

**[TUI](#tui)** · **[App Android](#app-android)** · [Sviluppo](#sviluppo)

---

## TUI

Il client desktop: interfaccia a pannelli, scorciatoie da tastiera e supporto
mouse. VLC o mpv riproduce il video; il terminale resta disponibile per sfogliare
il catalogo.

![TUI: ricerca, dettagli, episodi e watchlist](docs/screenshots/library.png)

*Catalogo dimostrativo offline: i titoli e le descrizioni mostrati sono inventati.*

### Installazione e avvio

Servono **Rust 1.88+** e **VLC o mpv**. Installa `ffmpeg` per i download;
`ffprobe` è facoltativo per rilevare le tracce audio nei formati diversi da HLS.
Funziona su Linux, macOS e Windows/WSL. Gli archivi di release non includono
un player multimediale.

Su Windows, VLC viene cercato nelle cartelle Program Files standard, accanto ad
`anime-levisione.exe` e nel `PATH`. Per un'installazione personalizzata usa, ad
esempio, `anime-levisione.exe --player "C:/percorso/di/vlc.exe"`.

```sh
git clone https://github.com/k33wee/anime-levisione
cd anime-levisione
cargo install --path crates/tui --locked

anime-levisione "frieren"
```

Altre opzioni di avvio:

```sh
anime-levisione --demo          # anteprima offline, senza rete né salvataggi
anime-levisione --player mpv    # scegli il player (mpv preferito se installato)
anime-levisione --mouse         # abilita clic e rotella del mouse nella TUI
anime-levisione --private       # disabilita sync e cronologia automatica
anime-levisione doctor          # controlla player, configurazione e provider
```

### Comandi

| Tasto | Azione |
| --- | --- |
| `/` | Cerca (`↑`/`↓` scorre le ricerche recenti) |
| `1`–`4`, `[` / `]` | Cambia scheda: Discover/Search · Continue · Watchlist · Offline |
| `h` / `l`, `Tab` | Passa tra Titoli ↔ Episodi |
| `j` / `k`, frecce | Naviga |
| `Enter` | Apri episodi (Continue: riprendi subito) / riproduci |
| `A`, `s`, `n`, `N` | Scegli audio / ricomincia / episodio successivo / precedente |
| `w`, `m`, `d` | Watchlist / segna visto / scarica (accoda se occupato) |
| `i`, `f`, `p`, `a` | Sinossi completa / filtra episodi / fonte / filtro audio |
| `Ctrl+x`, `Ctrl+d` | Ferma la riproduzione / annulla download e coda |
| `,`, `!`, `?`, `q` | Impostazioni e Telegram / diagnostica e avvisi / guida / esci |

Il layout a 2 pannelli si adatta anche a terminali stretti mostrando il pannello
attivo. La cattura del mouse è disattivata per default così copia/incolla nel
terminale funziona normalmente; attivala con `--mouse` o da `,` Impostazioni.
Imposta `preferred_audio` in Impostazioni (o `config.toml`) per selezionare
automaticamente la lingua, e premi `A` quando vuoi scegliere manualmente.

### Download

Premi `d` su un episodio per scaricarlo con ffmpeg (premendo `d` su altri
episodi vengono messi in coda). Il flusso rispecchia la riproduzione:

- **Lingua** — usa `preferred_audio`, oppure apre il selettore quando ci sono
  più tracce; `Esc` annulla.
- **Destinazione** — gli episodi vengono salvati in `download_dir` (visibile in
  `,` Impostazioni, default: cartella video) come `Titolo [provider-id]/Episodio N.mkv`.
- **Avanzamento** — la barra di stato mostra dimensione, stima totale,
  percentuale, velocità e numero di episodi in coda.
- **Annulla** — `Ctrl+d` interrompe ffmpeg, rimuove il file parziale e svuota la
  coda. Gli episodi completati compaiono nella scheda Offline (`4`).

### Libreria e sincronizzazione Telegram personale

Watchlist, cronologia e punti di ripresa vengono salvati in locale. Premi `,`
per le Impostazioni interattive (player, lingua audio preferita, modalità
privata, mouse, sync Telegram, percorsi e mirror); `config.toml` viene salvato
automaticamente. `--data-dir` usa una libreria separata.

I provider cambiano dominio spesso. Il core verifica l'URL configurato, l'ultimo
dominio funzionante (`domains.json`), i tuoi mirror e la lista integrata,
seguendo i redirect e migrando automaticamente se un dominio smette di
rispondere durante l'uso. `!` mostra diagnostica e cronologia avvisi nella TUI;
`anime-levisione doctor` controlla la connettività da riga di comando.

La sincronizzazione facoltativa usa **un tuo bot Telegram dedicato**, senza
account dell'app né server del progetto. Crea il bot tramite @BotFather, invia
`/start` nella sua chat e collegalo da `,` Impostazioni (o Impostazioni Android
→ Personal Telegram sync) oppure da CLI:

```sh
anime-levisione login     # incolla il token di @BotFather nel prompt nascosto
anime-levisione sync      # sincronizza liste e progressi in entrambe le direzioni
anime-levisione logout    # scollega soltanto, conserva entrambe le librerie
```

Watchlist, visti/non visti e punti di ripresa vengono salvati come JSON
compresso fissato nella chat del bot (`anime-levisione-v2.json.gz`). Ogni
dispositivo (TUI o APK) si collega con lo **stesso token `@BotFather`** senza
nessuna chiave di connessione separata.

[Configurazione, limiti e dettagli di migrazione →](docs/telegram-sync.md)

---

## App Android

Il client mobile usa Compose e Media3: non servono player esterni, `ffmpeg` o
`ffprobe`. Richiede **Android 8.0 o successivo**.

<p>
<img src="docs/screenshots/android-home.png" width="210" alt="Home Android">
<img src="docs/screenshots/android-detail.png" width="210" alt="Dettagli del titolo ed episodi">
<img src="docs/screenshots/android-player-audio.png" width="210" alt="Scelta della lingua audio">
</p>

*Gli screenshot usano [illustrazioni originali e video sintetici](docs/screenshots/README.md),
non locandine o fotogrammi dei provider.*

- **Catalogo:** titolo in evidenza, righe per provider, filtri di ricerca e My List.
- **Visione:** punti di ripresa, episodi visti, cronologia ed episodio successivo
  automatico, se abilitato.
- **Player:** scelta audio prima della partenza, sottotitoli, limite qualità e
  schermo intero orizzontale. Tocca il video per play/pausa, avanzamento e altri
  comandi: durante la riproduzione si nascondono, senza rimpicciolire il video.
- **Download:** episodi HLS/MP4 con preferenze audio e qualità, solo Wi-Fi di
  default. I download completati funzionano dalla cache dell'app anche se il
  link originale scade. Si possono sospendere, riprendere e rimuovere da Downloads.
- **Impostazioni:** sincronizzazione Telegram personale, modalità privata,
  mirror dei provider e diagnostica della connessione.

<img src="docs/screenshots/android-fullscreen.png" width="680" alt="Player a schermo intero orizzontale">

### Scaricare l'app

I pacchetti sono allegati alle [release](https://github.com/k33wee/anime-levisione/releases/latest):

- `anime-levisione-<versione>-android.apk` — pacchetto Android firmato (Android 8+)
- `anime-levisione-<versione>-<piattaforma>.tar.gz|.zip` — binari TUI per Linux
  (glibc 2.35+), macOS (Apple Silicon e Intel) e Windows x86_64
- `SHA256SUMS` — checksum di tutti gli asset

Scarica l'APK sul telefono e aprilo, oppure installa con ADB:

```sh
adb install anime-levisione-<versione>-android.apk
```

L'APK di release è firmato con la chiave di release del progetto. Le build di
debug (artefatti CI, `assembleDebug`) usano una chiave diversa: Android rifiuta
l'aggiornamento dall'una all'altra e la disinstallazione cancella libreria e
download locali. Usa l'APK di release.

#### L'APK non si installa

- **"App non installata" sopra una copia esistente** — la build installata usa
  una chiave di firma diversa (debug contro release). Disinstalla prima la
  vecchia app; i dati locali andranno persi, quindi tieni una copia via sync
  Telegram o accettane la perdita.
- **Errore di analisi / "non compatibile"** — il dispositivo ha una versione
di Android precedente alla 8.0 (richiede API 26+). Tutte e quattro le ABI
(arm64/arm32/x86_64/x86) sono incluse, quindi quasi mai è questione di CPU:
quasi sempre è la versione di Android.
- **Rifiuto di "downgrade"** — stai installando una versione più vecchia sopra
  una più recente. Usa `adb install -d`, oppure disinstalla prima.
- **Play Protect** blocca le app caricate lateralmente su alcuni dispositivi;
  scegli "Installa comunque" / "Più dettagli → Installa" solo per questa
  installazione.

<details>
<summary>Alternative</summary>

- APK e AAB di debug da una qualsiasi
  [run CI riuscita su main](https://github.com/k33wee/anime-levisione/actions/workflows/ci.yml?query=branch%3Amain)
  (artefatto `android-debug`, serve l'accesso a GitHub). L'AAB non si installa
  direttamente.
- Compilare dai sorgenti — configura Rust, JDK 17+, SDK Android e NDK come
  descritto nella [guida di compilazione Android](android/README.md#build), poi:

```sh
./android/build-rust-android.sh
./android/gradlew -p android :app:assembleDebug
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

</details>

### Libreria e account

Download, libreria e credenziali del bot restano nello spazio privato dell'app.
Rimuovere un download conserva i progressi; disinstallare elimina i dati locali.
La sync Telegram facoltativa conserva una copia cifrata delle liste e dei punti
di ripresa, non dei video.

In Settings → Personal Telegram sync collega il nuovo bot oppure incolla la
chiave segreta `alib1.…` del primo dispositivo. Conservala prima di disinstallare.
La sincronizzazione funziona con il client aperto: Telegram non è un database
transazionale, quindi eventuali scritture simultanee convergono quando i
dispositivi coinvolti si sincronizzano nuovamente.
[Configurazione completa e limiti →](docs/telegram-sync.md)

[Configurazione, test e dettagli sullo spazio dati Android →](android/README.md)

---

## Log diagnostici

Dalla 0.4.1 entrambi i client conservano log locali rotanti: quattro file da
massimo 256 KiB ciascuno. Non viene inviato nulla automaticamente. Si registrano
versione app/OS, architettura, timestamp, nomi dei provider, ID tecnici delle
operazioni, codici HTTP, retry/cancellazioni e tempi/codici errore del player.
Sono esclusi titoli, ricerche, cronologia e posizioni di visione, ID dei contenuti,
URL, percorsi, messaggi d'errore grezzi, token Telegram e connection key.
La diagnostica senza contenuti resta attiva in modalità privata; `--demo` non
scrive nulla.

- **TUI:** riproduci il problema, poi esegui
  `anime-levisione logs > anime-levisione-diagnostics.jsonl` e allega il file
  all'issue. Se personalizzato, usa lo stesso `--data-dir`. L'esportazione funziona
  anche con libreria corrotta o TUI aperta (snapshot best-effort durante la
  rotazione). I file sono in `logs/` nella cartella dati mostrata premendo `,`.
- **Android:** **Settings → Providers & support → Export diagnostic logs**.
  Conferma e scegli l'app a cui condividere lo snapshot. L'accesso temporaneo in
  lettura riguarda solo il file diagnostico, mai libreria o download. La cache
  conserva al massimo tre snapshot esportati; Android può eliminarli.

Dalla 0.4.2 la TUI riconosce gli errori di apertura di VLC anche quando il processo
termina con codice `0`. Se ffprobe rileva un errore di trasporto noto su una fonte
remota, la TUI rinnova il link una volta prima della riproduzione; i metadati
mancanti/non supportati restano facoltativi. Nei log finiscono soltanto categorie
d'errore e codici HTTP disponibili.

Allega anche passaggi per riprodurre, versione e sistema operativo. I log non
ricostruiscono problemi delle vecchie versioni: riproducili dopo l'aggiornamento.
Panic Rust ed eccezioni Android non gestite registrano soltanto categorie sicure
e numeri di riga, non dump completi. Problemi di storage/logging non bloccano l'app.

## Sviluppo

```sh
make help        # target disponibili
make ci          # fmt, clippy, test e commitlint; da eseguire prima del push
make bindings    # rigenera i binding Kotlin dopo modifiche alla core API
make hooks       # abilita gli hook commit-msg e pre-push
make act         # esegue il workflow GitHub in locale; richiede Docker
```

| Percorso | Contenuto |
| --- | --- |
| `crates/core` | Provider, libreria e sync Telegram cifrata; condivisi tramite UniFFI |
| `crates/tui` | Applicazione da terminale |
| `crates/bindgen` | Generatore dei binding Kotlin |
| `android` | Applicazione Android e script di compilazione |
| `docs/branding` | [Icona modificabile e generazione delle risorse](docs/branding/README.md) |

La CI verifica Rust su Linux, macOS e Windows, controlla i binding generati e
compila, analizza e testa Android su emulatori API 26 e 35. I commit seguono i
[Conventional Commits](https://www.conventionalcommits.org/it).

## Licenza

GPL-3.0-only. Non vengono distribuiti contenuti. Il progetto non è affiliato ai
provider, a Telegram o a Rai/Melevisione. La disponibilità dipende dai servizi
originali; usali nel rispetto dei diritti e delle condizioni applicabili.
