import importlib.util
import pathlib
import tempfile
import unittest

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT_PATH = REPO_ROOT / "scripts" / "generate_homebrew_formula.py"


def load_module():
    spec = importlib.util.spec_from_file_location("generate_homebrew_formula", SCRIPT_PATH)
    assert spec and spec.loader
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


class HomebrewFormulaTests(unittest.TestCase):
    def test_generates_cross_platform_formula_from_checksums(self):
        mod = load_module()
        checksums = "\n".join(
            [
                f"{'a' * 64}  devreaper-v0.3.0-aarch64-apple-darwin.tar.gz",
                f"{'b' * 64}  devreaper-v0.3.0-x86_64-apple-darwin.tar.gz",
                f"{'c' * 64}  devreaper-v0.3.0-aarch64-unknown-linux-gnu.tar.gz",
                f"{'d' * 64}  devreaper-v0.3.0-x86_64-unknown-linux-gnu.tar.gz",
                f"{'e' * 64}  devreaper-v0.3.0-x86_64-pc-windows-msvc.zip",
            ]
        )
        with tempfile.TemporaryDirectory() as td:
            sums = pathlib.Path(td) / "SHA256SUMS.txt"
            out = pathlib.Path(td) / "Formula" / "devreaper.rb"
            sums.write_text(checksums + "\n", encoding="utf-8")
            rc = mod.main(
                [
                    "--version",
                    "v0.3.0",
                    "--checksums",
                    str(sums),
                    "--repo",
                    "shy3130/devreaper",
                    "--out",
                    str(out),
                ]
            )
            self.assertEqual(rc, 0)
            ruby = out.read_text(encoding="utf-8")
            self.assertIn('class Devreaper < Formula', ruby)
            self.assertIn('version "0.3.0"', ruby)
            self.assertIn('license "AGPL-3.0-only"', ruby)
            self.assertIn(f'sha256 "{"a" * 64}"', ruby)
            self.assertIn(f'sha256 "{"b" * 64}"', ruby)
            self.assertIn(f'sha256 "{"c" * 64}"', ruby)
            self.assertIn(f'sha256 "{"d" * 64}"', ruby)
            self.assertIn('devreaper-v0.3.0-aarch64-apple-darwin.tar.gz', ruby)
            self.assertIn('devreaper-v0.3.0-x86_64-unknown-linux-gnu.tar.gz', ruby)
            self.assertIn('bin.install "devreaper"', ruby)
            self.assertIn('#{bin}/devreaper --version', ruby)

    def test_rejects_missing_target_or_bad_digest(self):
        mod = load_module()
        with self.assertRaises(ValueError):
            mod.parse_checksums("not-a-sha  devreaper-v0.3.0-aarch64-apple-darwin.tar.gz\n")
        with self.assertRaises(KeyError):
            mod.render_formula(
                "v0.3.0",
                "0.3.0",
                "shy3130/devreaper",
                {"devreaper-v0.3.0-aarch64-apple-darwin.tar.gz": "a" * 64},
            )


if __name__ == "__main__":
    unittest.main()
