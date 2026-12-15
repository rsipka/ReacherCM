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
    */assets/44) cat staged.json ;;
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
    without_deb = {**updated, "platforms": updated["platforms"].copy()}
    del without_deb["platforms"]["linux-x86_64-deb"]
    manifest.write_text(json.dumps(without_deb))
    run(root, validate, "no signed entry for linux-x86_64-deb")
    del updated["platforms"]["linux-x86_64-rpm"]
    manifest.write_text(json.dumps(updated))
    run(root, validate, "no signed entry for linux-x86_64-rpm")

    # Interrupted after deleting latest.json but before renaming the upload.
    # A rejected manifest must remain available, byte for byte, for diagnosis.
    manifest.unlink()
    staged = root / "staged.json"
    fixture.write_text(json.dumps([[{"name": "latest.rpm.json", "id": 44}], assets[1:]]))
    complete = {**platforms, "linux-x86_64-rpm": {"url": url, "signature": "rpm-signature"}}
    for invalid in [
        without_deb,
        {"version": "1.2.2", "platforms": complete},
        {"version": "1.2.3", "platforms": platforms},
        {"version": "1.2.3", "platforms": {"linux-x86_64-rpm": complete["linux-x86_64-rpm"]}},
        {"version": "1.2.3", "platforms": {**complete, "linux-x86_64-rpm": {"signature": "signed"}}},
    ]:
        original = json.dumps(invalid)
        staged.write_text(original)
        run(root, merge, "not a complete manifest")
        assert not manifest.exists() and staged.read_text() == original

    valid = {"version": "v1.2.3", "platforms": complete}
    staged.write_text(json.dumps(valid))
    run(root, merge)
    assert not staged.exists() and json.loads(manifest.read_text()) == valid
    run(root, validate)
    print("Release manifest checks passed")
