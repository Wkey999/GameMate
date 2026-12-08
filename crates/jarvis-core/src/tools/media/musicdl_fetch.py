# Kept as fixed source. Inputs are data in argv and never interpolated into code.
import json
import os
from pathlib import Path
import stat
import sys

def local_drive_path(path):
    if (sys.platform == 'win32' and path.startswith('\\\\?\\') and len(path) >= 7
            and path[4] in 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz'
            and path[5] == ':' and path[6] in '\\/'):
        return path[4:]
    return path


query, destination = sys.argv[1:3]
root = Path(local_drive_path(str(Path(local_drive_path(destination)).resolve(strict=True))))
AUDIO_FORMATS = ('mp3', 'wav', 'flac', 'ogg')
# Preserve user site-packages but exclude the staging CWD from imports.
if sys.path and not sys.path[0]:
    sys.path.pop(0)

# Redirect Python and native stdout/stderr. Only this process owns the result stream.
with os.fdopen(os.dup(sys.stdout.fileno()), 'w', encoding='utf-8') as result_stream:
    with open(os.devnull, 'w', encoding='utf-8') as quiet:
        os.dup2(quiet.fileno(), sys.stdout.fileno())
        os.dup2(quiet.fileno(), sys.stderr.fileno())

    def check_path(path):
        path = Path(local_drive_path(os.fspath(path)))
        if not path.is_absolute():
            path = root / path
        relative = path.relative_to(root)
        if not relative.parts or any(p == '..' or ':' in p for p in relative.parts):
            raise ValueError()
        if path.suffix.lower()[1:] not in AUDIO_FORMATS:
            raise ValueError()
        for part in (path, *path.parents):
            if part == root:
                break
            if part.exists() or part.is_symlink():
                info = part.lstat()
                if stat.S_ISLNK(info.st_mode) or getattr(info, 'st_file_attributes', 0) & 0x400:
                    raise ValueError()
        if not Path(local_drive_path(str(path.resolve()))).is_relative_to(root):
            raise ValueError()
        return path

    def usable(path):
        try:
            path = check_path(path)
            if not path.is_file() or not 256 < path.stat().st_size <= 25 * 1024 * 1024:
                return None
            with path.open('rb') as audio:
                header = audio.read(12)
            if path.suffix.lower() == '.wav':
                valid = header[:4] in (b'RIFF', b'RF64') and header[8:12] == b'WAVE'
            elif path.suffix.lower() == '.flac':
                valid = header.startswith(b'fLaC')
            elif path.suffix.lower() == '.ogg':
                valid = header.startswith(b'OggS')
            else:
                valid = header.startswith(b'ID3') or (
                    len(header) >= 2 and header[0] == 0xff and header[1] & 0xe0 == 0xe0
                )
            return path if valid else None
        except (TypeError, ValueError, OSError):
            return None

    def staged_audio():
        return {path for path in map(usable, root.rglob('*')) if path is not None}

    def fetch_from_source(client, source):
        results = client.search(keyword=query)
        candidates = []
        for item in results.get(source, ()):
            size = item.file_size_bytes
            if ((item.ext or '').lower().lstrip('.') in AUDIO_FORMATS
                    and item.with_valid_download_url
                    and (size is None or 0 < size <= 25 * 1024 * 1024)):
                try:
                    candidates.append((item, check_path(item.save_path)))
                except (TypeError, ValueError, OSError):
                    continue

        keyword = query.casefold()
        def title_rank(candidate):
            title = (candidate[0].song_name or '').casefold()
            return (title != keyword, keyword not in title)

        candidates.sort(key=title_rank)
        for chosen, approved_path in candidates:
            try:
                before = staged_audio()
                client.download([chosen])
                downloaded = usable(approved_path)
                if downloaded is None or downloaded in before:
                    new_files = staged_audio() - before
                    if len(new_files) != 1:
                        continue
                    downloaded = new_files.pop()
                return {'ok': True, 'path': str(downloaded), 'title': (chosen.song_name or '')[:120],
                        'artist': str(chosen.singers or '')[:120]}
            except ModuleNotFoundError as error:
                if error.name == 'musicdl':
                    raise
            except Exception:
                continue
        return None

    def fetch():
        from musicdl.musicdl import MusicClient
        sources = ['MiguMusicClient', 'KuwoMusicClient', 'NeteaseMusicClient',
                   'QianqianMusicClient', 'QQMusicClient']
        for source in sources:
            try:
                client = MusicClient(
                    music_sources=[source],
                    init_music_clients_cfg={source: {
                        'work_dir': local_drive_path(str(root)), 'search_size_per_source': 3, 'disable_print': True,
                    }},
                    requests_overrides={source: {'timeout': 6}},
                )
                track = fetch_from_source(client, source)
                if track is not None:
                    return track
            except ModuleNotFoundError as error:
                if error.name == 'musicdl':
                    raise
            except Exception:
                continue
        return {'ok': False, 'reason': 'no_track'}

    try:
        result = fetch()
    except ModuleNotFoundError as error:
        result = {'ok': False, 'reason': 'missing_package' if error.name == 'musicdl' else 'fetch_failed'}
    except Exception:
        result = {'ok': False, 'reason': 'fetch_failed'}

    result_stream.write('GAMEMATE_JSON:' + json.dumps(result, ensure_ascii=False) + '\n')
