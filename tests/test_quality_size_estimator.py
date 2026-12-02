import unittest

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
