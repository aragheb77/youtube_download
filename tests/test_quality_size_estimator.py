import ast
import queue
import tempfile
import unittest
from pathlib import Path

from youtube_downloader import DownloaderApp


MIB = 1024 * 1024


class QualitySizeEstimateTests(unittest.TestCase):
    def setUp(self):
        self.app = DownloaderApp.__new__(DownloaderApp)

    @staticmethod
    def format_item(height, video_codec, audio_codec, size, tbr=0, abr=0):
        return {
            "height": height,
            "vcodec": video_codec,
            "acodec": audio_codec,
            "filesize": size,
            "tbr": tbr,
            "abr": abr,
        }

    def test_progressive_file_size_does_not_add_audio_twice(self):
        info = {
            "formats": [
                self.format_item(720, "avc1", "mp4a", 8 * MIB, 1500),
                self.format_item(None, "none", "opus", 2 * MIB, abr=128),
            ]
        }
        sizes = self.app._estimate_quality_sizes(info)
        self.assertEqual(sizes["720p"], 8 * MIB)

    def test_video_only_stream_adds_separate_audio_size(self):
        info = {
            "formats": [
                self.format_item(1080, "avc1", "none", 20 * MIB, 2500),
                self.format_item(None, "none", "m4a", 2 * MIB, abr=128),
            ]
        }
        sizes = self.app._estimate_quality_sizes(info)
        self.assertEqual(sizes["أفضل جودة"], 22 * MIB)
        self.assertEqual(sizes["1080p"], 22 * MIB)

    def test_playlist_with_unknown_item_size_returns_unknown_total(self):
        info = {
            "entries": [
                {"formats": [self.format_item(720, "avc1", "mp4a", 8 * MIB, 1500)]},
                {"formats": [self.format_item(720, "avc1", "none", None, 1500)]},
            ]
        }
        sizes = self.app._estimate_quality_sizes(info)
        self.assertIsNone(sizes["720p"])


    def test_bitrate_fallback_estimates_single_video_and_mp3(self):
        info = {
            "duration": 60,
            "formats": [
                {"height": 720, "vcodec": "avc1", "acodec": "mp4a", "tbr": 1200},
                {"vcodec": "none", "acodec": "m4a", "abr": 128},
            ],
        }
        sizes = self.app._estimate_quality_sizes(info)
        self.assertEqual(sizes["720p"], 9_000_000)
        self.assertEqual(sizes["الصوت فقط (MP3)"], 1_440_000)

    def test_playlist_estimates_total_all_videos_from_bitrate(self):
        info = {
            "entries": [
                {"duration": 60, "formats": [{"height": 720, "vcodec": "avc1", "acodec": "mp4a", "tbr": 1000}]},
                {"duration": 120, "formats": [{"height": 720, "vcodec": "avc1", "acodec": "mp4a", "tbr": 1500}]},
            ]
        }
        sizes = self.app._estimate_quality_sizes(info)
        self.assertEqual(sizes["720p"], 30_000_000)
        self.assertEqual(sizes["الصوت فقط (MP3)"], 4_320_000)

    def test_cleanup_removes_format_specific_silent_file_only_when_final_exists(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            final = root / "clip.mp4"
            fragment = root / "clip.f396.mp4"
            final.write_bytes(b"merged video with audio")
            fragment.write_bytes(b"video-only stream")
            self.app._download_root = root
            self.app.downloaded_paths = {str(fragment)}
            self.app.events = queue.Queue()
            self.app._cleanup_format_fragments()
            self.assertTrue(final.exists())
            self.assertFalse(fragment.exists())

    def test_cleanup_keeps_fragment_when_merged_output_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fragment = root / "clip.f396.mp4"
            fragment.write_bytes(b"video-only stream")
            self.app._download_root = root
            self.app.downloaded_paths = {str(fragment)}
            self.app.events = queue.Queue()
            self.app._cleanup_format_fragments()
            self.assertTrue(fragment.exists())

    def test_video_format_selector_always_requests_audio(self):
        selector = self.app._video_format_selector(720)
        self.assertIn("bestvideo[ext=mp4][height<=720]+bestaudio[ext=m4a]", selector)
        self.assertIn("bestvideo[height<=720]+bestaudio", selector)
        self.assertNotIn("best[ext=mp4]", selector)

    def test_missing_playlist_entry_prevents_partial_total(self):
        info = {
            "entries": [
                {"formats": [self.format_item(720, "avc1", "mp4a", 8 * MIB, 1500)]},
                None,
            ]
        }
        sizes = self.app._estimate_quality_sizes(info)
        self.assertIsNone(sizes["720p"])

    def test_folder_variable_is_assigned_before_any_ui_read(self):
        source_path = Path(__file__).resolve().parents[1] / "youtube_downloader.py"
        tree = ast.parse(source_path.read_text(encoding="utf-8"))
        build_ui = next(
            node for node in ast.walk(tree)
            if isinstance(node, ast.FunctionDef) and node.name == "_build_ui"
        )
        assignment_lines = [
            node.lineno for node in ast.walk(build_ui)
            if isinstance(node, ast.Assign)
            and any(isinstance(target, ast.Attribute) and target.attr == "folder_var"
                    and isinstance(target.value, ast.Name) and target.value.id == "self"
                    for target in node.targets)
        ]
        read_lines = [
            node.lineno for node in ast.walk(build_ui)
            if isinstance(node, ast.Attribute) and node.attr == "folder_var"
            and isinstance(node.value, ast.Name) and node.value.id == "self"
            and isinstance(node.ctx, ast.Load)
        ]
        self.assertTrue(assignment_lines)
        self.assertTrue(read_lines)
        self.assertLess(min(assignment_lines), min(read_lines))

    def test_quality_cap_excludes_higher_resolution(self):
        info = {
            "formats": [
                self.format_item(1080, "avc1", "mp4a", 20 * MIB, 2500),
                self.format_item(720, "avc1", "mp4a", 8 * MIB, 1500),
            ]
        }
        sizes = self.app._estimate_quality_sizes(info)
        self.assertEqual(sizes["720p"], 8 * MIB)


if __name__ == "__main__":
    unittest.main()
