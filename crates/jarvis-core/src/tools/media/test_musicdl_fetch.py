"""Offline Windows regression for paths passed to musicdl."""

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


if __name__ == "__main__":
    unittest.main()
