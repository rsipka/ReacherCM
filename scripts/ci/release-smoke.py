"""Run the release workflow's actual RPM manifest steps against local fixtures."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

import yaml


workflow = yaml.safe_load(Path(".github/workflows/release.yml").read_text())
steps = {step.get("name"): step.get("run") for step in workflow["jobs"]["publish-release"]["steps"]}
merge = steps["Add the RPM to the updater manifest"]
validate = steps["Check the updater manifest lists every platform"]

# Stub every GitHub operation, including the upload/delete/rename sequence.
# There is no token, network client or signing material in these tests.
mock = r"""
set -euo pipefail
gh() {
  case "$*" in
    *" --paginate --slurp") cat fixture-assets.json ;;
    *" --method POST "*) cp latest.new.json staged.json; echo 44 ;;
    *" --method DELETE "*/assets/11) rm published.json ;;
    *" --method PATCH "*/assets/44*) mv staged.json published.json ;;
    *" --jq "*latest.json*) echo 11 ;;
    *" --jq "*apk*) echo 2 ;;
    */assets/11) cat published.json ;;
    */assets/33) echo rpm-signature ;;
    *) echo "Unexpected gh invocation: $*" >&2; return 1 ;;
  esac
}
"""


def run(directory, script, expected_error=None):
    result = subprocess.run(
        ["bash", "-c", mock + script], cwd=directory, text=True, capture_output=True,
        env={"PATH": "/usr/bin:/bin", "GITHUB_REPOSITORY": "example/app",
             "RELEASE_ID": "1", "GITHUB_REF_NAME": "v1.2.3"},
    )
    if expected_error is None:
        if result.returncode:
            fail(result)
    elif not result.returncode or expected_error not in result.stdout + result.stderr:
        fail(result)


def fail(result):
    raise RuntimeError(f"Unexpected result {result.returncode}: {result.stdout} {result.stderr}")


rpm = "app.x86_64.rpm"
url = "https://example.com/" + rpm
assets = [{"name": "latest.json", "id": 11}, {"name": rpm, "id": 22, "url": url},
          {"name": rpm + ".sig", "id": 33}]
platforms = {name: {"signature": "original", "url": "https://example.com/" + package}
             for name, package in [("linux-x86_64", "app.AppImage"), ("linux-x86_64-deb", "app.deb"),
                                   ("darwin-aarch64", "arm.tar.gz"), ("darwin-x86_64", "intel.tar.gz"),
                                   ("windows-x86_64", "app.exe")]}

with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    manifest = root / "published.json"
    fixture = root / "fixture-assets.json"
    manifest.write_text(json.dumps({"version": "1.2.3", "platforms": platforms}))
    fixture.write_text(json.dumps([assets[:-1]]))
    run(root, merge, ".rpm.sig is missing")
    fixture.write_text(json.dumps([assets + [assets[1]]]))
    run(root, merge, "exactly one")
    fixture.write_text(json.dumps([assets]))
    run(root, merge)
    updated = json.loads(manifest.read_text())
    assert updated["platforms"] == {**platforms, "linux-x86_64-rpm": {"url": url, "signature": "rpm-signature"}}
    run(root, validate)
    del updated["platforms"]["linux-x86_64-rpm"]
    manifest.write_text(json.dumps(updated))
    run(root, validate, "no signed entry for linux-x86_64-rpm")
    print("Release manifest checks passed")
