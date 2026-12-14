"""Focused release safety checks; no full game build or GitHub writes."""
import base64
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("release", Path(__file__).with_name("release.py"))
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


class ReleaseTests(unittest.TestCase):
    def test_release_notes_match_version_and_packaged_platforms(self):
        sources = [dict(platform=platform, branch=branch, sha="a" * 40)
                   for platform, (branch, _) in release.PLATFORMS.items()]
        body = release.release_body("v2.2.0", sources)
        visible = body.split(release.SOURCES_MARKER)[0]
        self.assertTrue(visible.startswith("### 更新内容"))
        for phrase in ("立绘", "原版存档", "手柄", "官方中文版", ".7z.001", "iPad", "macOS"):
            self.assertIn(phrase, visible)
        self.assertNotIn("测试草稿", visible)
        self.assertNotIn("a" * 12, visible)
        release.validate_draft("v2.2.0", sources, {"body": body, "draft": True})
        preview = release.release_body("build-test-v2.2.0-123", sources)
        self.assertIn("测试草稿", preview)
        self.assertIn("### 更新内容", preview)
        other = release.release_body("v2.2.1", sources[:3])
        for phrase in ("### 更新内容", "iPad", "macOS"):
            self.assertNotIn(phrase, other)

    def test_versions_must_match_before_building(self):
        def api(path):
            if path.startswith("commits/"):
                return {"sha": "a" * 40 if path.endswith("v2.0.1") else "b" * 40}
            version = "2.0.1" if path.endswith("a" * 40) else "2.0.0"
            text = f'[package]\nversion="{version}"\nauthors=["Murongxin"]\n'
            return {"content": base64.b64encode(text.encode()).decode()}
        with patch.object(release, "api", side_effect=api):
            with self.assertRaisesRegex(ValueError, "windows_platform"):
                release.make_sources("v2.0.1")

    def test_plan_includes_macos_by_default_and_keeps_ipad_separate(self):
        refs = ["v2.2.0", "windows_platform", "android_platform", "ios_platform", "macos_platform"]
        commits = {f"commits/{ref}": {"sha": str(i) * 40} for i, ref in enumerate(refs)}
        metadata = {"version": "2.2.0", "authors": ["Murongxin"]}
        for setting in (None, "true", "false"):
            with self.subTest(setting=setting), tempfile.TemporaryDirectory() as temp:
                output, summary = Path(temp) / "output", Path(temp) / "summary"
                env = {"RUNNER_TEMP": temp, "GITHUB_OUTPUT": str(output), "GITHUB_STEP_SUMMARY": str(summary),
                       "GITHUB_REPOSITORY": "owner/repo", "RELEASE_TAG": "v2.2.0", "VALIDATE_ONLY": "true"}
                if setting is not None:
                    env["INCLUDE_MACOS"] = setting
                with patch.dict(os.environ, env, clear=True), patch.object(release, "prepare_signing"), \
                        patch.object(release, "api", side_effect=commits.__getitem__) as api, \
                        patch.object(release, "source_metadata", return_value=metadata):
                    release.plan()
                values = dict(line.split("=", 1) for line in output.read_text().splitlines())
                matrix = {row["platform"]: row for row in json.loads(values["matrix"])["include"]}
                platforms = {"linux-x86_64", "windows-x64", "android-arm64"}
                if setting != "false":
                    platforms.add("macos-arm64")
                    self.assertEqual(matrix["macos-arm64"], dict(platform="macos-arm64", branch="macos_platform",
                                                                runner="macos-15", sha="4" * 40))
                self.assertEqual(set(matrix), platforms)
                self.assertEqual(values["ios_sha"], "3" * 40)
                self.assertEqual({s["platform"] for s in json.loads(values["sources"])}, platforms | {"ios-arm64"})
                self.assertEqual(api.call_count, len(platforms) + 1)

    def test_macos_version_must_match_the_tag(self):
        def metadata(branch):
            return {"version": "2.1.1" if branch == "macos_platform" else "2.2.0", "authors": ["Murongxin"]}
        with patch.object(release, "api", side_effect=lambda path: {"sha": path.split("/")[-1]}), \
                patch.object(release, "source_metadata", side_effect=metadata):
            with self.assertRaisesRegex(ValueError, "macos_platform"):
                release.make_sources("v2.2.0")

    def test_rejects_unsafe_tag(self):
        with self.assertRaises(ValueError):
            release.tag_version("v2.0.0; echo unsafe")

    def test_published_release_is_never_modified(self):
        with patch.object(release, "api", return_value={"draft": False}):
            with self.assertRaisesRegex(ValueError, "already published"):
                release.require_draft("v2.0.0", [])

    @unittest.skipUnless(shutil.which("7z") or shutil.which("7zz"), "7-Zip is unavailable")
    def test_ipad_formal_and_test_packages_include_the_matching_app_and_pack(self):
        for tag in ("v2.1.1", "build-test-v2.1.1-123"):
            with self.subTest(tag=tag), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                dist = root / "dist"
                dist.mkdir()
                (root / "Cargo.toml").write_text('[package]\nname = "game"\nversion = "2.1.0"\n')
                dependency = '[[package]]\nname = "dep"\nversion = "2.1.0"\n'
                (root / "Cargo.lock").write_text('[[package]]\nname = "game"\nversion = "2.1.0"\n' + dependency)
                (dist / release.ipad_app("v2.1.1")).write_bytes(b"app")
                pack = dist / "standard.pak"
                pack.write_bytes(b"matching-pack")
                (dist / "standard.pak.sha256").write_text(f"{release.digest(pack)}  standard.pak\n")
                output = root / "packages"
                def run(*args, **kwargs):
                    if args[:2] == ("python3", "packaging/ios/build.py"):
                        self.assertIn('version = "2.1.1"', (root / "Cargo.toml").read_text())
                        self.assertIn('name = "game"\nversion = "2.1.1"', (root / "Cargo.lock").read_text())
                        self.assertIn(dependency, (root / "Cargo.lock").read_text())
                    else:
                        subprocess.run(args, check=True, stdout=subprocess.DEVNULL, **kwargs)
                with patch.object(release, "run", side_effect=run), patch.dict(os.environ, {"GITHUB_RUN_NUMBER": "11"}):
                    release.build_ipad(root, output, tag)
                sums = release.parse_checksums((output / "SHA256SUMS-ios-arm64.txt").read_text())
                self.assertEqual(set(sums), {release.ipad_app(tag), release.volume_stem(tag, "ios-arm64") + ".001"})
                for name, value in sums.items():
                    self.assertEqual(value, release.digest(output / name))
                self.assertEqual(release.parse_checksums((output / "ORIGINAL-SHA256SUMS-ios-arm64.txt").read_text()),
                                 {pack.name: release.digest(pack)})

    def test_ipad_finalization_requires_the_app_and_checks_its_remote_digest(self):
        tag, platform = "v2.1.1", "ios-arm64"
        app = release.ipad_app(tag)
        part = release.volume_stem(tag, platform) + ".001"
        value = "a" * 64
        env = {"RELEASE_TAG": tag, "PUBLISH_RELEASE": "true", "RELEASE_SOURCES": json.dumps([
            {"platform": platform, "sha": "a" * 40}])}
        for app_sum, remote_digest, failure in [(False, value, "Missing iPad IPA"),
                                                (True, "b" * 64, "checksum mismatch"), (True, value, None)]:
            def gh(*args):
                if args[0] == "download":
                    root = Path(args[-1])
                    (root / "SHA256SUMS.txt").write_text(
                        f"{value}  {part}\n" + (f"{value}  {app}\n" if app_sum else ""))
                    (root / "ORIGINAL-SHA256SUMS.txt").write_text(f"{value}  standard.pak\n")
            assets = [{"name": name, "size": 100, "digest": "sha256:" + digest}
                      for name, digest in [(part, value), (app, remote_digest)]]
            with self.subTest(failure=failure), patch.dict(os.environ, env), \
                    patch.object(release, "require_draft", return_value={"id": 1}), \
                    patch.object(release, "api", return_value=assets), patch.object(release, "gh", side_effect=gh) as calls:
                if failure:
                    with self.assertRaisesRegex(ValueError, failure):
                        release.finish()
                else:
                    release.finish()
                self.assertEqual(any(c.args[0] == "edit" for c in calls.call_args_list), failure is None)

    def test_test_tags_keep_the_game_version_and_cannot_accept_arbitrary_suffixes(self):
        self.assertEqual(release.tag_version("build-test-v2.0.0-123"), "2.0.0")
        self.assertEqual(release.expected_original("build-test-v2.0.0-123", "android-arm64"),
                         "clannad-remake-v2.0.0-android-arm64.apk")
        for value in ["v2.0.0-123", "build-test-v2.0.0", "build-test-v2.0.0-abc"]:
            with self.subTest(value=value), self.assertRaises(ValueError):
                release.tag_version(value)

    def test_test_build_pins_current_main_without_resolving_the_formal_tag(self):
        paths = []
        def api(path):
            paths.append(path)
            if path.startswith("commits/"):
                return {"sha": "a" * 40}
            return {"content": base64.b64encode(
                b'[package]\nversion="2.0.0"\nauthors=["Murongxin"]\n').decode()}
        with patch.object(release, "api", side_effect=api):
            release.make_sources("v2.0.0", test_build=True)
        self.assertIn("commits/main", paths)
        self.assertNotIn("commits/v2.0.0", paths)

    def test_mismatched_draft_is_not_reused(self):
        with patch.object(release, "api", return_value={"draft": True, "body": "old sources"}):
            with self.assertRaisesRegex(ValueError, "different sources"):
                release.require_draft("v2.0.0", [])

    def test_draft_lookup_falls_back_to_release_listing(self):
        draft = {"id": 12, "tag_name": "build-test-v2.0.0-123", "draft": True,
                 "body": release.SOURCES_MARKER + "[] -->"}
        with patch.object(release, "api", side_effect=[None, [draft]]) as api:
            self.assertEqual(release.require_draft(draft["tag_name"], []), draft)
        self.assertIn("releases?per_page=100", api.call_args_list[1].args[0])

    def test_uncreated_release_returns_none(self):
        with patch.object(release, "api", side_effect=[None, []]):
            self.assertIsNone(release.require_draft("v2.0.1", []))

    def test_release_id_avoids_draft_discovery_and_rejects_the_wrong_tag(self):
        record = {"id": 12, "tag_name": "build-test-v2.0.0-123", "draft": True,
                  "body": release.SOURCES_MARKER + "[] -->"}
        with patch.dict(os.environ, {"RELEASE_ID": "12"}), patch.object(release, "api", return_value=record) as api:
            self.assertEqual(release.require_draft(record["tag_name"], []), record)
            api.assert_called_once_with("releases/12")
            with self.assertRaisesRegex(ValueError, "different version"):
                release.require_draft("v2.0.1", [])

    def test_missing_identity_cannot_generate_a_replacement(self):
        with patch.dict(os.environ, {"CLANNAD_RELEASE_P12_BASE64": "",
                                     "CLANNAD_RELEASE_PASSWORD": ""}):
            with self.assertRaisesRegex(ValueError, "existing Murongxin key"):
                release.prepare_signing()

    def test_wrong_certificate_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, {
            "RUNNER_TEMP": temp, "CLANNAD_RELEASE_P12_BASE64": "dGVzdA==",
            "CLANNAD_RELEASE_PASSWORD": "test-password",
        }), patch.object(release, "run", return_value=subprocess.CompletedProcess([], 0, b"wrong")):
            with self.assertRaisesRegex(ValueError, "differs"):
                release.prepare_signing()
            self.assertEqual((release.signing_folder() / "publisher.p12").stat().st_mode & 0o777, 0o600)

    def test_only_volumes_and_checksums_are_uploadable(self):
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, {
            "RELEASE_TAG": "v2.0.0", "RELEASE_PLATFORM": "linux-x86_64",
            "RELEASE_SOURCES": '[{"platform":"linux-x86_64","sha":"' + "a" * 40 + '"}]',
        }), patch.object(release, "require_draft", return_value={"draft": True}), patch.object(release, "gh") as gh:
            root = Path(temp)
            (root / "publisher.p12").write_bytes(b"private")
            with self.assertRaisesRegex(ValueError, "Unexpected release output"):
                release.upload(root)
            gh.assert_not_called()

    def test_checksum_parser_rejects_duplicates_and_paths(self):
        value = "a" * 64
        self.assertEqual(release.parse_checksums(f"{value}  game.zip\n"), {"game.zip": value})
        for text in [f"{value}  ../game.zip", f"{value}  game.zip\n{value}  game.zip", ""]:
            with self.subTest(text=text), self.assertRaises(ValueError):
                release.parse_checksums(text)

    def test_missing_uploaded_volume_prevents_publication(self):
        tag, platform = "v2.0.0", "linux-x86_64"
        name = f"clannad-remake-{tag}-{platform}.7z.001"
        value = "a" * 64
        def gh(*args):
            if args[0] == "download":
                root = Path(args[-1])
                (root / f"SHA256SUMS-{platform}.txt").write_text(f"{value}  {name}\n")
                (root / f"ORIGINAL-SHA256SUMS-{platform}.txt").write_text(
                    f"{value}  {release.expected_original(tag, platform)}\n")
        env = {"RELEASE_TAG": tag, "PUBLISH_RELEASE": "true", "RELEASE_SOURCES": json.dumps([
            {"platform": platform, "sha": "a" * 40}])}
        with patch.dict(os.environ, env), patch.object(release, "require_draft", return_value={"id": 1}), \
                patch.object(release, "api", return_value=[]), patch.object(release, "gh", side_effect=gh) as calls:
            with self.assertRaisesRegex(ValueError, "Missing or oversized"):
                release.finish()
            self.assertFalse(any(c.args[0] == "edit" for c in calls.call_args_list))

    def test_finalization_retries_with_combined_hashes_and_keeps_draft(self):
        for tag, publish in [("v2.0.0", "false"), ("build-test-v2.0.0-123", "true")]:
            with self.subTest(tag=tag, publish=publish):
                platform = "linux-x86_64"
                name = f"clannad-remake-{tag}-{platform}.7z.001"
                value = "a" * 64
                def gh(*args):
                    if args[0] == "download":
                        root = Path(args[-1])
                        (root / "SHA256SUMS.txt").write_text(f"{value}  {name}\n")
                        (root / "ORIGINAL-SHA256SUMS.txt").write_text(
                            f"{value}  {release.expected_original(tag, platform)}\n")
                env = {"RELEASE_TAG": tag, "PUBLISH_RELEASE": publish, "RELEASE_SOURCES": json.dumps([
                    {"platform": platform, "sha": "a" * 40}])}
                assets = [{"name": name, "size": 1, "digest": "sha256:" + value}]
                with patch.dict(os.environ, env), patch.object(release, "require_draft", return_value={"id": 1}), \
                        patch.object(release, "api", return_value=assets), patch.object(release, "gh", side_effect=gh) as calls:
                    release.finish()
                    self.assertFalse(any(c.args[0] in ("edit", "delete-asset") for c in calls.call_args_list))

    @unittest.skipUnless(shutil.which("7z") or shutil.which("7zz"), "7-Zip is unavailable")
    def test_volumes_reconstruct_the_original_and_both_hash_lists(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            original = root / "game.zip"
            original.write_bytes(os.urandom(2 * 1024**2 + 100))
            output = root / "parts"
            release.split_archive(original, output, "v2.0.0", "linux-x86_64", volume_mib=1)
            part_hashes = release.parse_checksums((output / "SHA256SUMS-linux-x86_64.txt").read_text())
            original_hashes = release.parse_checksums((output / "ORIGINAL-SHA256SUMS-linux-x86_64.txt").read_text())
            self.assertEqual(len(part_hashes), 3)
            self.assertEqual(original_hashes[original.name], release.digest(original))
            for name, value in part_hashes.items():
                self.assertEqual(release.digest(output / name), value)
            sevenzip = shutil.which("7z") or shutil.which("7zz")
            extracted = root / "extracted"
            subprocess.run([sevenzip, "x", str(output / sorted(part_hashes)[0]), "-o" + str(extracted)],
                           check=True, stdout=subprocess.DEVNULL)
            self.assertEqual(release.digest(extracted / original.name), release.digest(original))


if __name__ == "__main__":
    unittest.main()
