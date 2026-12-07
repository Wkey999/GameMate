# Kept as fixed source. Inputs are data in argv and never interpolated into code.
import json
import os
from pathlib import Path
import stat
import sys

query, destination = sys.argv[1:3]
root = Path(destination).resolve(strict=True)
# Preserve user site-packages but exclude the staging CWD from imports.
if sys.path and not sys.path[0]:
    sys.path.pop(0)

# Redirect Python and native stdout/stderr. Only this process owns the result stream.
with os.fdopen(os.dup(sys.stdout.fileno()), 'w', encoding='utf-8') as result_stream:
    with open(os.devnull, 'w', encoding='utf-8') as quiet:
        os.dup2(quiet.fileno(), sys.stdout.fileno())
        os.dup2(quiet.fileno(), sys.stderr.fileno())

    def check_path(path):
        path = Path(path)
        if not path.is_absolute():
            path = root / path
        relative = path.relative_to(root)
        if not relative.parts or any(p == '..' or ':' in p for p in relative.parts):
            raise ValueError()
        if path.suffix.lower() not in ('.mp3', '.wav'):
            raise ValueError()
        for part in (path, *path.parents):
            if part == root:
                break
            if part.exists() or part.is_symlink():
                info = part.lstat()
                if stat.S_ISLNK(info.st_mode) or getattr(info, 'st_file_attributes', 0) & 0x400:
                    raise ValueError()
        if not path.resolve().is_relative_to(root):
            raise ValueError()
        return path

    def usable(path):
        try:
            path = check_path(path)
            return path if path.is_file() and 256 < path.stat().st_size <= 25 * 1024 * 1024 else None
        except (TypeError, ValueError, OSError):
            return None

    def fetch():
        from musicdl.musicdl import MusicClient
        sources = ['MiguMusicClient', 'NeteaseMusicClient', 'QQMusicClient',
                   'KuwoMusicClient', 'QianqianMusicClient']
        config = {source: {'work_dir': str(root), 'search_size_per_source': 3,
                           'disable_print': True} for source in sources}
        client = MusicClient(music_sources=sources, init_music_clients_cfg=config)
        results = client.search(keyword=query)
        candidates = []
        for source in sources:
            for item in results.get(source, ()):
                size = item.file_size_bytes
                if ((item.ext or '').lower().lstrip('.') in ('mp3', 'wav')
                        and item.with_valid_download_url
                        and (size is None or 0 < size <= 25 * 1024 * 1024)):
                    try:
                        candidates.append((item, check_path(item.save_path)))
                    except (TypeError, ValueError, OSError):
                        continue
        candidates.sort(key=lambda pair: query.casefold() not in (pair[0].song_name or '').casefold())
        if not candidates:
            return {'ok': False, 'reason': 'no_track'}
        chosen, approved_path = candidates[0]
        client.download([chosen])
        downloaded = usable(approved_path)
        if downloaded is None:
            files = [path for path in map(usable, root.rglob('*')) if path is not None]
            if len(files) != 1:
                return {'ok': False, 'reason': 'no_track'}
            downloaded = files[0]
        return {'ok': True, 'path': str(downloaded), 'title': (chosen.song_name or '')[:120],
                'artist': str(chosen.singers or '')[:120]}

    try:
        result = fetch()
    except ModuleNotFoundError as error:
        result = {'ok': False, 'reason': 'missing_package' if error.name == 'musicdl' else 'fetch_failed'}
    except Exception:
        result = {'ok': False, 'reason': 'fetch_failed'}

    result_stream.write('GAMEMATE_JSON:' + json.dumps(result, ensure_ascii=False) + '\n')
