"""Offline regression for musicdl paths and original version selection."""

import json
from pathlib import Path
import os
import subprocess
import sys
import tempfile
import unittest

HELPER = Path(__file__).with_name("musicdl_fetch.py")

FAKE_MUSICDL = r'''
from pathlib import Path
from types import SimpleNamespace


class MusicClient:
    def __init__(self, music_sources, init_music_clients_cfg, requests_overrides):
        self.source, = music_sources
        assert self.source == 'MiguMusicClient'
        work_dir = init_music_clients_cfg[self.source]['work_dir']
        assert not work_dir.startswith('\\\\?\\')
        self.root = Path(work_dir)

    def search(self, keyword):
        candidate = SimpleNamespace(
            ext='wav', file_size_bytes=512, with_valid_download_url=True,
            song_name=keyword, singers='Fixture',
            save_path='\\\\?\\' + str(self.root / 'song.wav'),
        )
        return {self.source: [candidate]}

    def download(self, tracks):
        # Simulate a provider receiving the normalized work directory while
        # reporting a candidate path with a verbatim prefix.
        (self.root / 'song.wav').write_bytes(b'RIFF\x00\x00\x00\x00WAVE' + bytes(500))
'''


@unittest.skipUnless(sys.platform == "win32", "Windows verbatim drive paths")
class MusicdlFetchTests(unittest.TestCase):
    def test_musicdl_receives_regular_drive_path(self):
        with tempfile.TemporaryDirectory(prefix="gamemate-path-test-") as temp:
            root = Path(temp)
            module = root / "fixtures" / "musicdl"
            module.mkdir(parents=True)
            (module / "__init__.py").write_text("", encoding="utf-8")
            (module / "musicdl.py").write_text(FAKE_MUSICDL, encoding="utf-8")

            for prefix in ("", "\\\\?\\"):
                with self.subTest(prefix=prefix):
                    staging = Path(tempfile.mkdtemp(dir=root))
                    completed = subprocess.run(
                        [sys.executable, "-B", "-s", "-c", HELPER.read_text(encoding="utf-8"),
                         "测试曲目", prefix + str(staging)],
                        env={**os.environ, "PYTHONPATH": str(module.parent), "PYTHONUTF8": "1"},
                        cwd=staging, capture_output=True, encoding="utf-8", timeout=10, check=True,
                    )
                    self.assertEqual(completed.stderr, "")
                    marker, encoded = completed.stdout.strip().split(":", 1)
                    self.assertEqual(marker, "GAMEMATE_JSON")
                    result = json.loads(encoded)
                    self.assertTrue(result["ok"], result)
                    self.assertEqual(Path(result["path"]), staging.resolve() / "song.wav")


FAKE_RANKING = r'''
import json
from pathlib import Path
import sys
from types import SimpleNamespace

class MusicClient:
    def __init__(self, music_sources, init_music_clients_cfg, requests_overrides):
        self.source, = music_sources
        config = init_music_clients_cfg[self.source]
        assert config['search_size_per_source'] == 8
        self.root = Path(config['work_dir'])

    def search(self, keyword):
        with (self.root / 'queries.log').open('a', encoding='utf-8') as log:
            log.write(json.dumps([self.source, keyword], ensure_ascii=False) + '\n')
        artists = {
            'MiguMusicClient': {
                '梨花香': [('梨花香', '翻唱者', 48),
                           ('梨花香(电影《十全九美》主题曲)', '李宇春', 245)],
                '讲真的': [('讲真的 (DJ Electro Rmx)', '摩登兄弟', 240),
                           ('讲真的', '摩登兄弟', 241)],
                '另一首': [('另一首', '同名歌手', 250)],
                '备选歌曲': [('备选歌曲 (kw inst)', '示例歌手', 220),
                             ('备选歌曲 (Live)', '示例歌手', 192)],
                '原声歌曲': [('原声歌曲 (kw inst)', '示例歌手', 220),
                             ('原声歌曲 (网友改编)', '示例歌手', 220),
                             ('原声歌曲', '示例歌手', 220)],
            },
            'KuwoMusicClient': {
                '另一首': [('另一首', ['摩登兄弟', '合作歌手'], '250')],
            },
        }
        tracks = artists.get(self.source, {}).get(sys.argv[1], [])
        return {self.source: [
            SimpleNamespace(ext='wav', file_size_bytes=512, with_valid_download_url=True,
                            song_name=title, singers=singer, duration_s=duration,
                            save_path=str(self.root / f'{self.source}-{index}.wav'))
            for index, (title, singer, duration) in enumerate(tracks)
        ]}

    def download(self, tracks):
        selected, = tracks
        Path(selected.save_path).write_bytes(b'RIFF\x00\x00\x00\x00WAVE' + bytes(500))
'''


class MusicdlRankingTests(unittest.TestCase):
    def fetch(self, title, artist='', preferred=True):
        with tempfile.TemporaryDirectory(prefix='gamemate-ranking-test-') as temp:
            root = Path(temp)
            module = root / 'fixtures' / 'musicdl'
            module.mkdir(parents=True)
            (module / '__init__.py').touch()
            (module / 'musicdl.py').write_text(FAKE_RANKING, encoding='utf-8')
            completed = subprocess.run(
                [sys.executable, '-B', '-s', '-c', HELPER.read_text(encoding='utf-8'),
                 title, str(root), artist],
                env={**os.environ, 'PYTHONPATH': str(module.parent), 'PYTHONUTF8': '1'},
                cwd=root, capture_output=True, encoding='utf-8', timeout=10, check=True,
            )
            self.assertEqual(completed.stderr, '')
            lines = completed.stdout.splitlines()
            result = json.loads(lines[-1].removeprefix('GAMEMATE_JSON:'))
            self.assertTrue(result['ok'], result)
            self.assertEqual(result['preferred'], preferred, result)
            if not preferred:
                self.assertEqual(json.loads(lines[0].removeprefix('GAMEMATE_FALLBACK:')), result)
            return result, [json.loads(line) for line in (root / 'queries.log').read_text(
                encoding='utf-8').splitlines()]

    def test_film_subtitle_preserves_original_over_exact_48_second_cover(self):
        track, queries = self.fetch('梨花香')
        self.assertIn('十全九美', track['title'])
        self.assertEqual((track['artist'], track['duration_s']), ('李宇春', 245))
        self.assertEqual(queries, [['MiguMusicClient', '梨花香']])

    def test_original_wins_over_electro_remix_from_same_artist(self):
        track, _ = self.fetch('讲真的', '摩登兄弟')
        self.assertEqual((track['title'], track['duration_s']), ('讲真的', 241))

    def test_provider_instrumental_marker_cannot_outscore_original(self):
        track, _ = self.fetch('原声歌曲', '示例歌手')
        self.assertEqual(track['title'], '原声歌曲')

    def test_exact_artist_live_alternative_is_checkpointed_without_claiming_original(self):
        track, queries = self.fetch('备选歌曲', '示例歌手', preferred=False)
        self.assertEqual(track['title'], '备选歌曲 (Live)')
        self.assertEqual(len({row[0] for row in queries}), 5)

    def test_requested_artist_beats_earlier_source_with_same_title(self):
        track, queries = self.fetch('另一首', '摩登兄弟')
        self.assertEqual(track['artist'], '摩登兄弟 / 合作歌手')
        self.assertEqual(queries, [
            ['MiguMusicClient', '另一首 摩登兄弟'], ['KuwoMusicClient', '另一首 摩登兄弟'],
        ])


if __name__ == "__main__":
    unittest.main()
