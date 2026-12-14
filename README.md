# NAS Video Organizer

Browse and tidy the movie and TV library on your NAS, from Windows or straight from an Android phone (no PC or media server needed).

**Български:** [по-долу](#български)

## What it does
- **Library:** every movie and TV series once, with TMDB posters, ratings, genres. Search, filters (watched, new, 4K, Bulgarian audio/subtitles…), sort, *Surprise me*.
- **Watched marks**, shared between the Windows app and the phone (a small file in your movie folder).
- **Bulgarian subtitles:** one-click download from OpenSubtitles, saved next to the movie. Audio and subtitle tracks inside `.mkv` files are shown too.
- **Duplicates:** finds copies of the same movie, suggests the best one to keep, moves the rest to `_Duplicates`.
- **Organize:** clean names like `Title (Year) [1080p BluRay]`, a folder per movie, TV as `Show - S01E02`. Preview first.
- **Clean up:** sample videos, download-site adverts and shortcuts go to `_Junk`.
- **Play** on the phone opens the movie in VLC.
- Two looks (Classic and Archive), each light and dark.

**Safety:** nothing is ever deleted or overwritten. Files are only renamed or moved, and every batch can be undone.

## Download
Go to [Releases](../../releases) and get:
- `video-organizer.exe` – Windows 10/11, no install. Windows SmartScreen may warn (the exe is not code-signed): *More info → Run anyway*.
- `VideoOrganizer.apk` – Android 10+. Allow "install unknown apps" for your browser or file manager.

## Setup
1. Get a free **TMDB API key** (themoviedb.org → Settings → API) and, for subtitles, a free **OpenSubtitles.com** account + API consumer key.
2. Open **Settings** and enter the keys. They are stored encrypted (Windows Credential Manager / Android Keystore), never in a file.
3. Movie folder: on Windows e.g. `Z:\Movies`; on the phone tap **Browse NAS** and pick the folder (or type `\\192.168.1.10\share\Movies`).
4. On the phone, enter your NAS user name and password if the share is not open to guests. Renaming/moving files needs an account with write access.

Works with old SMB1 NAS boxes too (e.g. ZyXEL NSA325), as well as SMB2.

## Build it yourself
Everything is built by GitHub Actions (`.github/workflows/build.yml`): the Windows exe and a signed Android apk. A tag `v*` attaches both to a release.
For your own signed apk add repository secrets `ANDROID_KEYSTORE` (base64 PKCS12, alias `vo`) and `ANDROID_KEY_PASSWORD`; without them a temporary key is used.

Layout: `core/` (Rust, no UI, tests: `cargo test -p vo-core`), `src-tauri/` (Tauri 2 app, Windows + Android), `android/NasPlugin.kt` (SMB via jcifs-ng), `ui/` (plain HTML/CSS/JS).

## Credits
This product uses the TMDB API but is not endorsed or certified by TMDB. Subtitles from OpenSubtitles.com. SMB: jcifs-ng (LGPL). Font: Archivo (SIL OFL).

Hobby project, provided as is (MIT licence). Issues and ideas are welcome, but answers may be slow.

---

## Български
Преглед и подреждане на филмите и сериалите на вашия NAS – от Windows или директно от Android телефон (без компютър и без медиа сървър).

- **Библиотека** с постери и оценки от TMDB, търсене, филтри, сортиране, отметки „гледан“ (общи за телефона и Windows).
- **Български субтитри** с едно натискане от OpenSubtitles; показва и аудио/субтитрите вътре в `.mkv`.
- **Дубликати**, **Подреждане** (имена `Заглавие (Година) [1080p]`), **Почистване** на рекламни и sample файлове.
- **Нищо не се изтрива и не се презаписва** – файловете само се преименуват/местят и всичко може да се върне с Undo.

Изтеглете `video-organizer.exe` (Windows) или `VideoOrganizer.apk` (Android) от [Releases](../../releases). В **Settings** въведете безплатни ключове от TMDB и OpenSubtitles.com и изберете папката с филмите (на телефона: **Browse NAS**). Интерфейсът засега е на английски.
