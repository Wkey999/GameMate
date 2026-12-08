# Kept as fixed source. Inputs are data in argv and never interpolated into code.
import json
import math
import os
from pathlib import Path
import re
import stat
import sys
import time
import unicodedata

def local_drive_path(path):
    if (sys.platform == 'win32' and path.startswith('\\\\?\\') and len(path) >= 7
            and path[4] in 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz'
            and path[5] == ':' and path[6] in '\\/'):
        return path[4:]
    return path


query, destination = sys.argv[1:3]
artist = sys.argv[3] if len(sys.argv) > 3 else ""
root = Path(local_drive_path(str(Path(local_drive_path(destination)).resolve(strict=True))))
AUDIO_FORMATS = ('mp3', 'wav', 'flac', 'ogg')
# Optional best-effort lyric fallback for sources whose search result has no lyric field.
# The host enables it explicitly, so offline regression runs never touch the network.
LYRIC_FALLBACK_ENABLED = os.environ.get('GAMEMATE_LYRIC_FALLBACK') == '1'
LYRIC_API_BASE = (os.environ.get('GAMEMATE_LYRIC_API') or 'https://music.163.com').rstrip('/')
LYRIC_TIMEOUT_S = 2.0
# Never spend the host's remaining download budget on lyrics.
LYRIC_FALLBACK_AFTER_S = 15.0
SCRIPT_START = time.monotonic()
lyric_fallback_state = {'attempted': False}
LATIN_NOISE = ('dj', 'rmx', 'remix', 'electro', 'inst', 'instrumental', 'bootleg',
               'cover', 'karaoke', '0.8x', 'live', 'solo ver')
CJK_NOISE = ('电音', '舞曲', '伴奏', '翻唱', '铃声', '片段', '试听', '加速', '降调', '变速',
             '现场', '吉他版', '钢琴版', '串烧', '翻自', '热播版', '改编', '混音', '纯音乐')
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

    def normalize(text):
        return unicodedata.normalize('NFKC', str(text or '')).casefold().strip()

    def compact(text):
        return ''.join(ch for ch in normalize(text) if ch.isalnum())

    def main_title(text):
        title = normalize(text)
        while True:
            trimmed = re.sub(r'\s*(?:\([^()]*\)|\[[^\[\]]*\]|【[^【】]*】)\s*$', '', title)
            if trimmed == title or not trimmed:
                return compact(title)
            title = trimmed

    def noise_markers(text):
        text = normalize(text)
        markers = set()
        for token in LATIN_NOISE:
            end = '' if token == 'cover' else r'(?![a-z0-9])'
            if re.search(r'(?<![a-z0-9])' + re.escape(token) + end, text):
                markers.add(token)
        markers.update(token for token in CJK_NOISE if token in text)
        return markers

    def credit(item):
        artists = item.singers
        if isinstance(artists, (list, tuple)):
            return ' / '.join(str(artist) for artist in artists)
        return str(artists or '')

    def duration_seconds(item):
        try:
            seconds = float(getattr(item, 'duration_s', None) or 0)
            return seconds if math.isfinite(seconds) and seconds > 0 else None
        except (TypeError, ValueError, OverflowError):
            return None

    def rank_variant(item):
        title = compact(item.song_name)
        base = main_title(item.song_name)
        full_match = title == compact(query)
        original_title = base == wanted_title
        related = full_match or original_title or wanted_title in title
        if not related:
            return None
        performer = compact(credit(item))
        artist_matches = not wanted_artist or wanted_artist in performer
        markers = noise_markers(item.song_name)
        unwanted = markers - requested_markers
        duration = duration_seconds(item)
        short = duration is not None and duration < 60
        high_quality = (full_match or original_title) and artist_matches and not unwanted and not short
        high_quality = high_quality and requested_markers.issubset(markers)
        score = (1000 if wanted_artist and artist_matches else 0)
        score += 300 if full_match else 280 if original_title else 100
        score += 60 * len(markers & requested_markers) - 150 * len(unwanted) - (200 if short else 0)
        if unwanted & {'inst', 'instrumental', '伴奏', 'cover', '翻唱', '翻自'}:
            score -= 160
        return high_quality, score

    def candidates_for(client, source, keyword):
        candidates = []
        for item in client.search(keyword=keyword).get(source, ()):
            size = item.file_size_bytes
            if ((item.ext or '').lower().lstrip('.') not in AUDIO_FORMATS
                    or not item.with_valid_download_url
                    or (size is not None and not 0 < size <= 25 * 1024 * 1024)):
                continue
            try:
                rank = rank_variant(item)
                if rank is not None:
                    candidates.append((*rank, client, item, check_path(item.save_path)))
            except (TypeError, ValueError, OSError):
                continue
        return candidates

    def usable_lyric(raw):
        return raw.strip()[:262144] if isinstance(raw, str) and '[' in raw and raw.strip() else None

    def http_json(url):
        import urllib.request
        request = urllib.request.Request(url, headers={
            'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36',
            'Referer': LYRIC_API_BASE + '/',
            'Accept': 'application/json',
        })
        with urllib.request.urlopen(request, timeout=LYRIC_TIMEOUT_S) as response:
            return json.loads(response.read(262144).decode('utf-8', 'ignore'))

    def fallback_lyric(chosen):
        if not LYRIC_FALLBACK_ENABLED or lyric_fallback_state['attempted']:
            return None
        if time.monotonic() - SCRIPT_START > LYRIC_FALLBACK_AFTER_S:
            return None
        lyric_fallback_state['attempted'] = True
        import urllib.parse
        song_name = str(getattr(chosen, 'song_name', '') or '')
        performer = credit(chosen)
        wanted_title = compact(song_name)
        wanted_artist = compact(performer)
        if not wanted_title:
            return None
        keyword = urllib.parse.quote(f'{song_name} {performer}'.strip())
        found = http_json(f'{LYRIC_API_BASE}/api/search/get/web?csrf_token=&s={keyword}&type=1&offset=0&limit=5')
        songs = ((found or {}).get('result') or {}).get('songs') or []
        for song in songs:
            if not isinstance(song, dict) or not song.get('id'):
                continue
            name = compact(song.get('name') or '')
            if name != wanted_title and wanted_title not in name:
                continue
            artists = compact(' '.join(
                str(entry.get('name') or '') for entry in (song.get('artists') or []) if isinstance(entry, dict)))
            if wanted_artist and wanted_artist not in artists:
                continue
            detail = http_json(f'{LYRIC_API_BASE}/api/song/lyric?id={int(song["id"])}&lv=1&kv=1&tv=-1')
            raw = usable_lyric(((detail or {}).get('lrc') or {}).get('lyric'))
            if raw:
                return raw
        return None

    def extract_lyric(chosen):
        for attribute in ('lyric', 'lrc', 'lyrics'):
            try:
                raw = getattr(chosen, attribute, None)
                if isinstance(raw, str):
                    found = usable_lyric(raw)
                    if found:
                        return found
            except Exception:
                pass
        try:
            return fallback_lyric(chosen)
        except Exception:
            return None

    def download_candidate(candidate):
        high_quality, _, client, chosen, approved_path = candidate
        try:
            # A failed earlier download may leave a valid file behind in the staging folder.
            before = staged_audio()
            client.download([chosen])
            downloaded = usable(approved_path)
            if downloaded is None or downloaded in before:
                new_files = staged_audio() - before
                if len(new_files) != 1:
                    return None
                downloaded = new_files.pop()
            return {
                'ok': True, 'path': str(downloaded), 'title': (chosen.song_name or '')[:120],
                'artist': credit(chosen)[:120], 'preferred': high_quality,
                'duration_s': duration_seconds(chosen),
                'lyric': extract_lyric(chosen),
            }
        except ModuleNotFoundError as error:
            if error.name == 'musicdl':
                raise
        except Exception:
            pass
        return None

    def fetch():
        from musicdl.musicdl import MusicClient
        sources = ['MiguMusicClient', 'KuwoMusicClient', 'NeteaseMusicClient',
                   'QianqianMusicClient', 'QQMusicClient']
        fallback = []
        prepared = None
        for source in sources:
            try:
                client = MusicClient(
                    music_sources=[source],
                    init_music_clients_cfg={source: {
                        'work_dir': local_drive_path(str(root)), 'search_size_per_source': 8, 'disable_print': True,
                    }},
                    requests_overrides={source: {'timeout': 6}},
                )
                candidates = candidates_for(client, source, f'{query} {artist}' if artist else query)
                if not candidates and artist:
                    candidates = candidates_for(client, source, query)
                candidates.sort(key=lambda row: row[1], reverse=True)
                for candidate in candidates:
                    if not candidate[0]:
                        fallback.append(candidate)
                        continue
                    track = download_candidate(candidate)
                    if track is not None:
                        return track
                # A later search can consume the rest of the host's time budget.
                # Checkpoint the best exact-artist variant without waiting for slower sources.
                for candidate in sorted(fallback, key=lambda row: row[1], reverse=True):
                    if not wanted_artist or wanted_artist not in compact(credit(candidate[3])):
                        continue
                    if prepared is not None and candidate[1] <= prepared[0][1]:
                        break
                    track = download_candidate(candidate)
                    if track is not None:
                        prepared = (candidate, track)
                        result_stream.write('GAMEMATE_FALLBACK:' + json.dumps(track, ensure_ascii=False) + '\n')
                        result_stream.flush()
                        break
            except ModuleNotFoundError as error:
                if error.name == 'musicdl':
                    raise
            except Exception:
                continue
        for candidate in sorted(fallback, key=lambda row: row[1], reverse=True):
            if prepared is not None and candidate is prepared[0]:
                return prepared[1]
            track = download_candidate(candidate)
            if track is not None:
                return track
        return {'ok': False, 'reason': 'no_track'}

    wanted_title = main_title(query)
    wanted_artist = compact(artist)
    requested_markers = noise_markers(query)

    try:
        result = fetch()
    except ModuleNotFoundError as error:
        result = {'ok': False, 'reason': 'missing_package' if error.name == 'musicdl' else 'fetch_failed'}
    except Exception:
        result = {'ok': False, 'reason': 'fetch_failed'}

    result_stream.write('GAMEMATE_JSON:' + json.dumps(result, ensure_ascii=False) + '\n')
