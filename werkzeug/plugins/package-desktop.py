"""Build a Codex desktop plugin and a standalone local marketplace from tracked files."""
import hashlib
import json
import subprocess
import sys
from pathlib import Path
from urllib.parse import urlsplit
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[2]
PLUGIN = "plugins/orchester/"
MARKET = ".agents/plugins/marketplace.json"
# Explicit paths keep credentials, test fixtures and user data out of both archives.
PAYLOAD = (
    ".codex-plugin/plugin.json", ".mcp.json", "assets/orchester.svg",
    "catalog.mjs", "config.mjs", "delegation.mjs", "desktop.mjs", "network.mjs",
    "picker.mjs", "preference.mjs", "providers.mjs", "server.mjs", "model-picker.html",
    "providers.example.json", "README.md",
    "skills/delegate/SKILL.md", "skills/model-picker/SKILL.md",
)


def tracked(path):
    return subprocess.check_output(["git", "show", "HEAD:" + path], cwd=ROOT)


def archive(directory, name, files):
    path = directory / name
    with ZipFile(path, "w") as output:
        for filename, data in sorted(files.items()):
            info = ZipInfo(filename, date_time=(2026, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = 0o100644 << 16
            output.writestr(info, data, compress_type=ZIP_DEFLATED, compresslevel=9)
    with ZipFile(path) as result:
        if result.testzip() or sorted(result.namelist()) != sorted(files):
            raise RuntimeError(f"Archive verification failed: {name}")
    return f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {name}\n"


def build(directory):
    directory.mkdir(parents=True, exist_ok=True)
    payload = {filename: tracked(PLUGIN + filename) for filename in PAYLOAD}
    manifest = json.loads(payload[".codex-plugin/plugin.json"])
    version = manifest["version"]
    market = tracked(MARKET)
    entry, = json.loads(market)["plugins"]
    if entry["name"] != manifest["name"] or entry["source"]["path"] != "./" + PLUGIN.rstrip("/"):
        raise ValueError("Orchester marketplace and plugin disagree")
    servers = json.loads(payload[".mcp.json"])["mcpServers"]
    if list(servers) != ["orchester"] or servers["orchester"].get("env"):
        raise ValueError("Only the local server and env references may be distributed")
    example = json.loads(payload["providers.example.json"])
    if set(example) != {"collaborators"}:
        raise ValueError("Unexpected standalone configuration fields")
    allowed = {"role", "provider", "model", "protocol", "endpoint", "apiKeyEnv", "maxTokens", "timeoutMs"}
    for item in example["collaborators"].values():
        if set(item) - allowed or item.get("apiKeyEnv") not in servers["orchester"]["env_vars"]:
            raise ValueError("Example must use an allowlisted environment variable")
        url = urlsplit(item["endpoint"])
        if url.scheme != "https" or not url.hostname or url.username or url.password or url.query or url.fragment:
            raise ValueError("Example must use credential-free HTTPS endpoints")
    catalog = {PLUGIN + key: data for key, data in payload.items()}
    catalog[MARKET] = market
    checksums = archive(directory, f"Orchester-plugin-{version}.zip", payload)
    checksums += archive(directory, f"Orchester-marketplace-{version}.zip", catalog)
    (directory / "SHA256SUMS.txt").write_bytes(checksums.encode("ascii"))
    print(checksums, end="")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: python3 werkzeug/plugins/package-desktop.py OUTPUT_DIRECTORY")
    build(Path(sys.argv[1]))
