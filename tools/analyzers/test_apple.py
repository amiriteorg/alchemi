"""Test Alchemi's own metadata rules inside the image build with synthetic inputs."""
from pathlib import Path
import unittest

from tools.analyzers.apple import metadata


class MetadataTests(unittest.TestCase):
    def test_granular_override_depends_on_presence_even_when_false(self):
        for key in ("NSAllowsLocalNetworking", "NSAllowsArbitraryLoadsForMedia",
                    "NSAllowsArbitraryLoadsInWebContent"):
            with self.subTest(key=key):
                config = {"NSAllowsArbitraryLoads": True, key: False}
                plist = {"NSAppTransportSecurity": config}
                self.assertEqual(list(metadata(Path("Info.plist"), plist, set())), [])
                config[key] = 0
                with self.assertRaises(SystemExit):
                    list(metadata(Path("Info.plist"), plist, set()))

    def test_camera_inference_needs_an_app_and_a_request(self):
        def camera(package, requested, **settings):
            uses = {"camera-request"} if requested else set()
            obj = {"CFBundlePackageType": package, **settings}
            return list(metadata(Path("Info.plist"), obj, uses))

        self.assertEqual(camera("FMWK", True), [])
        self.assertEqual(camera("APPL", False), [])
        self.assertEqual(camera("APPL", True), ["camera-description"])
        self.assertEqual(camera("APPL", True, NSCameraUsageDescription="  "), ["camera-description"])

    def test_another_category_cannot_cover_a_defaults_write(self):
        entries = [{"NSPrivacyAccessedAPIType": "NSPrivacyAccessedAPICategoryFileTimestamp",
                    "NSPrivacyAccessedAPITypeReasons": [" "]}]
        obj = {"NSPrivacyAccessedAPITypes": entries}
        path = Path("PrivacyInfo.xcprivacy")
        self.assertEqual(list(metadata(path, obj, {"defaults-write"})),
                         ["missing-reasons", "defaults-declaration"])
        self.assertEqual(list(metadata(path, obj, set())), ["missing-reasons"])
