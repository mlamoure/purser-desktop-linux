#!/usr/bin/env python3
"""The sandboxed desktop test suite (DESIGN.md §11): issue #2's gate checks, the app shell's (#3),
connecting and signing in (#4), live updates (#5) and the chart kit (#6).

    python3 tests/desktop/suite.py                      # every desktop + the GPU job
    python3 tests/desktop/suite.py --desktops gnome     # one desktop
    python3 tests/desktop/suite.py --no-gpu --keep      # leave containers up to poke at
    python3 tests/desktop/suite.py --app flatpak        # run the Flatpak bundle, as shipped
    python3 tests/desktop/suite.py --arm64-smoke        # the aarch64 Flatpak: launch, sign in, screenshots

Needs Docker (or `sg docker -c ...` when your user is not in the group), nothing else on the
host: the app is built in an Arch builder container with the host's rustup toolchain mounted.
Results and evidence go to tests/desktop/out/<run>/ (summary.md, summary.json, one folder per
desktop with screenshots, the speech log, the browser log, the app's report and the AT-SPI tree).
"""

from __future__ import annotations

import argparse
import datetime as dt
import gzip
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

SUITE = Path(__file__).resolve().parent
ROOT = SUITE.parents[1]
OUT = SUITE / "out"
CACHE = SUITE / "cache"
# The app's synthetic chart reads: the stub answers with them while the suite's Purser release
# predates the chart reads (#1333), and the chart check compares what is shown with them.
CHARTS = ROOT / "app" / "src" / "charts" / "synthetic"
# One suite instance per clone: its own container names, network and host port, so two clones
# (two people, or two agents on one machine) can run the suite at the same time. Inside the
# instance's network the containers keep their usual names as aliases (suite-db, suite-purser).
INSTANCE = "suite-" + hashlib.sha256(str(ROOT).encode()).hexdigest()[:8]
NET = f"{INSTANCE}-net"
DB, PURSER, STUB = f"{INSTANCE}-db", f"{INSTANCE}-purser", f"{INSTANCE}-stub"


def free_port() -> int:
    import socket
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]
# The release this app ships with: its register check and references need a server that sorts,
# totals a selection and keeps favorites (#125).
# SUITE_PURSER_IMAGE runs another server image (review captures of an unreleased server, §11).
PURSER_IMAGE = os.environ.get("SUITE_PURSER_IMAGE", "ghcr.io/mlamoure/purser:v2027.1.0")
# SUITE_SEED_PROFILE=review seeds a household-sized ledger instead (server/seed.py --profile).
SEED_PROFILE = os.environ.get("SUITE_SEED_PROFILE", "")
# Older images whose cached seed the current image can start from: Purser migrates its database
# when it starts, so a seed made with an earlier release is upgraded instead of importing the
# 50,000 rows again (minutes on a busy machine), then cached under the current image.
SEED_FROM_IMAGES = [] if (SEED_PROFILE or "SUITE_PURSER_IMAGE" in os.environ) else ["ghcr.io/mlamoure/purser:v2026.12.5"]
POSTGRES_IMAGE = "docker.io/library/postgres:17"
DESKTOPS = ["hyprland", "kde", "gnome", "sway"]
IMAGES = ["builder", "base", *DESKTOPS]
APP_ID = "io.github.mlamoure.Purser"
APP_VERSION = next(line.split('"')[1] for line in (ROOT / "Cargo.toml").read_text().splitlines()
                   if line.startswith("version = "))
FLATPAK_VOLUME = f"{INSTANCE}-flatpak"  # the tester's Flatpak installation: runtimes stay cached
STUB_HOST = "purser.suite.test"
PUBLIC_HOST = "purser-public.suite.test"  # the stub's port with a "publicly trusted" certificate
DESKTOP_HOSTNAME = "suite-desktop"  # the app's default device name, the same every run
DB_PASSWORD = "purser-suite-only"  # throwaway container on a private network


def log(msg: str) -> None:
    print(f"[suite {time.strftime('%H:%M:%S')}] {msg}", flush=True)


def docker(*args: str, check: bool = True, capture: bool = False, input: bytes | None = None,
           timeout: float | None = None) -> subprocess.CompletedProcess:
    cmd = ["docker", *args]
    p = subprocess.run(cmd, capture_output=capture, input=input, timeout=timeout)
    if check and p.returncode != 0:
        err = p.stderr.decode(errors="replace")[-2000:] if capture and p.stderr else ""
        raise SystemExit(f"docker {' '.join(args[:3])} … failed ({p.returncode}) {err}")
    return p


def out_text(*args: str, **kw) -> str:
    return docker(*args, capture=True, **kw).stdout.decode().strip()


def image_exists(tag: str) -> bool:
    return docker("image", "inspect", tag, check=False, capture=True).returncode == 0


def rm(*names: str) -> None:
    docker("rm", "-f", *names, check=False, capture=True)


# ---- build -----------------------------------------------------------------------------------------

def context_hash(ctx: Path, extra: str = "") -> str:
    """A hash of an image's build context (every file's path and bytes)."""
    h = hashlib.sha256(extra.encode())
    for f in sorted(p for p in ctx.rglob("*") if p.is_file()):
        h.update(str(f.relative_to(ctx)).encode())
        h.update(f.read_bytes())
    return h.hexdigest()[:12]


def image_tags() -> dict[str, str]:
    """Each image's tag, named by its content: clones whose Containerfiles differ get different
    images, and clones with the same ones share them (a desktop's hash includes its base's)."""
    tags = {}
    for name in ["builder", "base"]:
        tags[name] = f"purser-suite/{name}:{context_hash(SUITE / 'images' / name)}"
    for name in DESKTOPS:
        tags[name] = f"purser-suite/{name}:{context_hash(SUITE / 'images' / name, tags['base'])}"
    tags["stub"] = f"purser-suite/stub:{context_hash(SUITE / 'server' / 'stub')}"
    return tags


TAGS = image_tags()


def build_images(rebuild: bool) -> None:
    for name in IMAGES:
        tag = TAGS[name]
        if rebuild or not image_exists(tag):
            log(f"building image {tag}")
            ctx = SUITE / "images" / name
            docker("build", "-f", str(ctx / "Containerfile"), "--build-arg", f"BASE={TAGS['base']}",
                   "-t", tag, str(ctx))
    if rebuild or not image_exists(TAGS["stub"]):
        ctx = SUITE / "server" / "stub"
        docker("build", "-f", str(ctx / "Containerfile"), "-t", TAGS["stub"], str(ctx))


def build_app(profile: str) -> Path:
    log(f"building the app ({profile}) in the builder container")
    home = Path.home()
    args = ["run", "--rm", "--user", f"{os.getuid()}:{os.getgid()}",
            "-v", f"{ROOT}:/src:z", "-v", f"{home}/.cargo:/cargo:z", "-v", f"{home}/.rustup:/rustup:z",
            "-e", "CARGO_TARGET_DIR=/src/target/arch", TAGS["builder"],
            "nice", "-n", "10", "cargo", "build", "-p", "purser-desktop"]
    if profile == "release":
        args.append("--release")
    docker(*args)
    return ROOT / "target" / "arch" / profile


# ---- server ----------------------------------------------------------------------------------------

def seed_key(image: str = PURSER_IMAGE) -> str:
    h = hashlib.sha256((SUITE / "server" / "seed.py").read_bytes())
    h.update(image.encode())
    h.update(SEED_PROFILE.encode())
    return h.hexdigest()[:16]


def seed_files(key: str) -> dict[str, Path]:
    return {k: CACHE / f"seed-{key}.{ext}" for k, ext in
            (("dump", "sql.gz"), ("token", "api-token"), ("roles", "roles.sql"), ("key", "encryption.key"))}


def wait_http(url_cmd: list[str], seconds: float) -> None:
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if docker(*url_cmd, check=False, capture=True).returncode == 0:
            return
        time.sleep(1)
    raise SystemExit(f"timed out: {' '.join(url_cmd)}")


def server_up(run: Path) -> str:
    """Postgres + Purser (seeded) + the OAuth/CA stub. Returns the connection link."""
    state = run / "server"
    state.mkdir(parents=True)
    docker("network", "create", NET, check=False, capture=True)
    rm(DB, PURSER, STUB)
    port = free_port()
    docker("run", "-d", "--name", DB, "--network", NET, "--network-alias", "suite-db", "-e", "POSTGRES_USER=purser",
           "-e", f"POSTGRES_PASSWORD={DB_PASSWORD}", "-e", "POSTGRES_DB=purser",
           "--tmpfs", "/var/lib/postgresql/data", POSTGRES_IMAGE, capture=True)
    wait_http(["exec", DB, "pg_isready", "-U", "purser", "-h", "127.0.0.1"], 60)
    CACHE.mkdir(exist_ok=True)
    key = seed_key()
    target = seed_files(key)
    source, migrate = target, False
    if not all(p.exists() for p in target.values()):
        for older in SEED_FROM_IMAGES:
            files = seed_files(seed_key(older))
            if all(p.exists() for p in files.values()):
                log(f"no seed for {PURSER_IMAGE} yet; starting from {older}'s, which Purser migrates")
                source, migrate = files, True
                break
    dump, token_file, roles, cached_key = source["dump"], source["token"], source["roles"], source["key"]
    restored = all(p.exists() for p in source.values())
    if restored:
        log(f"restoring the seeded database from {dump.name}")
        # Purser's migrations create roles of their own; pg_dump leaves roles out. The role that
        # already exists (purser) makes one harmless error, so no ON_ERROR_STOP for this part.
        docker("exec", "-i", DB, "psql", "-q", "-U", "purser", "-d", "purser",
               input=roles.read_bytes(), capture=True)
        docker("exec", "-i", DB, "psql", "-q", "-U", "purser", "-d", "purser", "-v", "ON_ERROR_STOP=1",
               input=gzip.decompress(dump.read_bytes()), capture=True)
    key_file = state / "encryption.key"
    if restored and cached_key.exists():
        shutil.copy(cached_key, key_file)
    else:
        key_file.write_text(out_text("run", "--rm", "--entrypoint", "purser", PURSER_IMAGE, "keygen") + "\n")
    key_file.chmod(0o600)
    docker("run", "-d", "--name", PURSER, "--network", NET, "--network-alias", "suite-purser",
           "-e", f"PURSER_DATABASE_URL=postgresql+psycopg://purser:{DB_PASSWORD}@suite-db:5432/purser",
           "-e", f"PURSER_ENCRYPTION_KEY={key_file.read_text().strip()}",
           "-e", "PURSER_DISABLE_SCHEDULER=true", "-e", f"PURSER_PUBLIC_URL=http://127.0.0.1:{port}",
           "-p", f"127.0.0.1:{port}:8000", PURSER_IMAGE, capture=True)
    if restored:
        shutil.copy(token_file, state / "api-token")
        wait_http(["exec", PURSER, "python", "-c",
                   "import urllib.request;urllib.request.urlopen('http://127.0.0.1:8000/auth/setup/status')"],
                  600 if migrate else 120)
        if migrate:
            sql = docker("exec", DB, "pg_dump", "-U", "purser", "-d", "purser", capture=True).stdout
            target["dump"].write_bytes(gzip.compress(sql))
            target["roles"].write_bytes(docker("exec", DB, "pg_dumpall", "-U", "purser", "--roles-only",
                                               capture=True).stdout)
            shutil.copy(token_file, target["token"])
            shutil.copy(cached_key, target["key"])
            log(f"cached the migrated seed as {target['dump'].name}")
    else:
        log("seeding Purser with synthetic data (the 50,000-row account takes about two minutes)")
        code = None
        for _ in range(120):
            for line in out_text("logs", PURSER).splitlines() + \
                    docker("logs", PURSER, capture=True).stderr.decode().splitlines():
                if '"setup_code"' in line:
                    code = json.loads(line[line.index("{"):])["setup_code"]
            if code:
                break
            time.sleep(1)
        if not code:
            raise SystemExit("Purser printed no setup code")
        subprocess.run([sys.executable, str(SUITE / "server" / "seed.py"), "--url", f"http://127.0.0.1:{port}",
                        "--setup-code", code, "--out", str(state),
                        *(["--profile", SEED_PROFILE] if SEED_PROFILE else [])], check=True)
        sql = docker("exec", DB, "pg_dump", "-U", "purser", "-d", "purser", capture=True).stdout
        dump.write_bytes(gzip.compress(sql))
        roles.write_bytes(docker("exec", DB, "pg_dumpall", "-U", "purser", "--roles-only",
                                 capture=True).stdout)
        shutil.copy(state / "api-token", token_file)
        shutil.copy(key_file, cached_key)
    (state / "api-token").chmod(0o644)  # the scripted agent's token; synthetic, local
    docker("run", "-d", "--name", STUB, "--network", NET, "--network-alias", STUB_HOST,
           "--network-alias", PUBLIC_HOST,
           # The stub provides discovery for the client under test, ahead of the seed image.
           "-e", f"PURSER_VERSION={APP_VERSION}", "-e", "PURSER_OLDEST_CLIENT_VERSION=2026.12.5",
           "--user", f"{os.getuid()}:{os.getgid()}", "--security-opt", "label=disable",
           # The suite's own throwaway database, for the one fixture the API cannot make (stub.py
           # suite_attention: a recurring schedule's past-due occurrence).
           "-e", "PGHOST=suite-db", "-e", "PGUSER=purser", "-e", "PGDATABASE=purser",
           "-e", f"PGPASSWORD={DB_PASSWORD}",
           "-v", f"{state}:/state", "-v", f"{state}:/evidence", "-v", f"{CHARTS}:/charts:ro", TAGS["stub"],
           capture=True)
    for _ in range(60):
        if (state / "browser-trust.pem").exists() and (state / "stub.log").exists():
            break
        time.sleep(0.5)
    fp = (state / "ca.sha256").read_text().strip()
    trust = run / "trust"
    trust.mkdir()
    for f in ("ca.pem", "browser-trust.pem", "public-ca.pem"):
        shutil.copy(state / f, trust / f)  # what the scripted browser and "system trust" trust
    for _ in range(20):  # the stub writes its test-control key once it listens
        if (state / "control-key").exists():
            break
        time.sleep(0.5)
    shutil.copy(state / "control-key", trust / "control-key")  # the live check's controls
    link = f"purser://connect?url=https://{STUB_HOST}:8443&fp=sha256:{fp}"
    links = {
        "pinned": link,
        "public": f"purser://connect?url=https://{PUBLIC_HOST}:8444&trust=system",
        "http": f"purser://connect?url=http://{STUB_HOST}:8000",
        "wrong_fp": f"purser://connect?url=https://{STUB_HOST}:8443&fp=sha256:" + "ab" * 32,
        "system_on_purser_ca": f"purser://connect?url=https://{STUB_HOST}:8443&trust=system",
        "control": f"http://{STUB_HOST}:8099",
        "ca_sha256": fp,
        "alt_ca_sha256": (state / "alt-ca.sha256").read_text().strip(),
    }
    (trust / "links.json").write_text(json.dumps(links, indent=2) + "\n")
    (state / "connection-link.txt").write_text(link + "\n")
    log(f"server up; connection link {link}")
    return link


# The agent-request calls Purser counts as contact (purser/agent_ui/settings.py _AGENT_CALLS).
AGENT_CALLS = ["GET /agent-requests", "POST /agent-requests/{id}/claim", "POST /agent-requests/{id}/activity",
               "POST /agent-requests/{id}/answer", "POST /agent-requests/{id}/release"]


def reset_agent_ui() -> None:
    """Start each desktop with no agent requests (the desktops share one server, and earlier
    threads would pin rows in this desktop's screenshots), and the scripted agent last heard from
    ten minutes ago, so the agent is "not connected" (heard from before, not now: what is asked
    waits in the queue). Purser
    counts an agent as connected for five minutes after its last call, and a suite run cannot
    wait that long per desktop, so the throwaway test database is moved back in time: the stored
    last contact, and the agent calls in the audit log (triggers off for this one session)."""
    calls = ", ".join("'" + c + "'" for c in AGENT_CALLS)
    sql = f"""
BEGIN;
SET LOCAL session_replication_role = replica;
TRUNCATE agent_requests CASCADE;
INSERT INTO app_settings (key, value, updated_at)
  SELECT 'agent_ui_last_heard',
         jsonb_build_object('token_id', id::text, 'at', to_char((now() - interval '10 minutes') AT TIME ZONE 'UTC',
                            'YYYY-MM-DD"T"HH24:MI:SS.US"+00:00"'), 'from_socket', false),
         now() - interval '10 minutes'
  FROM api_tokens WHERE kind = 'api' ORDER BY created_at LIMIT 1
ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at;
UPDATE audit_log SET at = at - interval '10 minutes'
  WHERE actor_kind = 'api' AND action IN ({calls}) AND at > now() - interval '10 minutes';
COMMIT;
"""
    p = docker("exec", "-i", DB, "psql", "-q", "-v", "ON_ERROR_STOP=1", "-U", "purser", "-d", "purser",
               input=sql.encode(), capture=True, check=False)
    if p.returncode != 0:
        log(f"could not reset the agent integration: {p.stderr.decode(errors='replace')[-400:]}")


def device_role(on: bool) -> None:
    """Whether the person's live sign-ins may use their role (server decision 420). The stub signs
    the app in through Purser's password sign-in, whose grant is a browser's and always may, so no
    check meets a device that may not. Off makes those grants what a native sign-in from before
    the question left behind, and the real server then refuses every administrator's route on
    them. A new sign-in is a browser's again, as signing in again and choosing Allow would be."""
    client = "purser-web" if on else "purser-linux"
    docker("exec", "-i", DB, "psql", "-q", "-v", "ON_ERROR_STOP=1", "-U", "purser", "-d", "purser",
           input=f"UPDATE oauth_grants SET client_id = '{client}', role_access = false "
                 "WHERE revoked_at IS NULL;".encode())


def server_down() -> None:
    rm(STUB, PURSER, DB)
    docker("network", "rm", NET, check=False, capture=True)


# ---- desktops --------------------------------------------------------------------------------------

def render_node(kind: str) -> str | None:
    """A DRM render node of the wanted kind: 'igpu' (not NVIDIA) or 'nvidia'."""
    for node in sorted(Path("/dev/dri").glob("renderD*")):
        vendor = Path(f"/sys/class/drm/{node.name}/device/vendor").read_text().strip()
        if (kind == "nvidia") == (vendor == "0x10de"):
            return str(node)
    return None


def flatpak_bundle(arch: str) -> Path:
    """The bundle packaging/flatpak/build.sh made for this architecture and version."""
    bundle = ROOT / "target" / "flatpak" / f"purser-{APP_VERSION}-{arch}.flatpak"
    if not bundle.exists():
        raise SystemExit(f"no {bundle.relative_to(ROOT)}: run packaging/flatpak/build.sh {arch} first")
    return bundle


def flatpak_install(container: str, bundle: str, arch: str, timeout_scale: float) -> None:
    """Installs the bundle into the tester's Flatpak installation (runtimes cached in a volume)."""
    p = docker("exec", container, "bash", "/suite-src/sessions/flatpak-install.sh", f"/app/{bundle}", arch,
               check=False, capture=True, timeout=1800 * timeout_scale)
    out = (p.stdout + p.stderr).decode(errors="replace")
    if p.returncode != 0:
        raise RuntimeError(f"installing the Flatpak failed: {out[-1500:]}")


def desktop_run(name: str, run: Path, link: str, app_dir: Path, render: str, checks: str,
                bench: bool = False, gpu: bool = False, keep: bool = False, label: str | None = None,
                env: dict | None = None, flatpak: str | None = None, arch: str = "x86_64") -> dict:
    """One desktop container and its checks. With `flatpak` (a bundle's file name in app_dir) the
    app is installed from that bundle and run with `flatpak run`, as a person runs it."""
    label = label or name
    ev = run / label
    ev.mkdir(parents=True)
    container = f"{INSTANCE}-{label}"
    rm(container)
    args = ["run", "-d", "--name", container, "--network", NET, "--security-opt", "label=disable",
            "--shm-size", "512m", "--hostname", DESKTOP_HOSTNAME,
            "-v", f"{SUITE}:/suite-src:ro", "-v", f"{app_dir}:/app:ro", "-v", f"{run / 'trust'}:/suite:ro",
            "-v", f"{run / 'server'}:/suite-server:ro",
            "-v", f"{ev}:/evidence", "-v", f"{CHARTS}:/charts:ro"]
    # The scripted agent (checks/scripted_agent.py) reaches Purser directly with the seeded API token.
    env = {"SUITE_PURSER": "http://suite-purser:8000",
           "SUITE_AGENT_TOKEN": (run / "server" / "api-token").read_text().strip(), **(env or {})}
    timeout_scale = 1.0
    if flatpak:
        # bubblewrap needs namespaces of its own inside the container.
        args += ["--privileged", "-v", f"{FLATPAK_VOLUME}:/home/tester/.local/share/flatpak"]
        # The app reads /evidence for its report; the suite grants that for the test run only.
        env["SUITE_APP_CMD"] = json.dumps(["flatpak", "run", f"--arch={arch}", "--filesystem=/evidence",
                                           APP_ID])
        env["SUITE_APP_FLATPAK"] = APP_ID
        # As Flatpak's profile script does on a real system: the exported desktop files (the
        # app's purser:// handler among them) are where the desktop looks for applications.
        env["XDG_DATA_DIRS"] = "/home/tester/.local/share/flatpak/exports/share:/usr/local/share:/usr/share"
        if arch != os.uname().machine:
            # Emulated through qemu-user (binfmt_misc): everything the app does is slower.
            timeout_scale = 6.0
            env["SUITE_TIMEOUT_SCALE"] = str(timeout_scale)
    for k, v in env.items():
        args += ["-e", f"{k}={v}"]
    if gpu:
        args += ["-e", "SUITE_SWAY_VERBOSE=1"]
        if flatpak:
            # CDI overlays /proc/driver/nvidia/params, blocking bubblewrap's proc mount.
            # The Flatpak job already has the devices. Use its GL extension for Sway too.
            args += ["-e", "SUITE_FLATPAK_NVIDIA=1",
                     "-e", f"VK_DRIVER_FILES=/usr/lib/{arch}-linux-gnu/GL/vulkan/icd.d/nvidia_icd.json"]
        else:
            args += ["--device", "nvidia.com/gpu=all", "-e", "NVIDIA_DRIVER_CAPABILITIES=all"]
        node = render_node("nvidia")
        args += ["-e", f"WLR_RENDER_DRM_DEVICE={node}"] if node else []
    elif render == "software":
        # Inside the Flatpak, Mesa comes from the runtime's GL extension, at its own path.
        icd = (f"/usr/lib/{arch}-linux-gnu/GL/default/lib/vulkan/icd.d/lvp_icd.{arch}.json" if flatpak
               else "/usr/share/vulkan/icd.d/lvp_icd.json")
        args += ["-e", "WLR_RENDERER=pixman", "-e", "LIBGL_ALWAYS_SOFTWARE=1", "-e", "KWIN_COMPOSE=Q",
                 "-e", f"VK_DRIVER_FILES={icd}"]
    else:
        node = render_node("igpu")
        if node:
            args += ["--device", node, "--group-add", str(os.stat(node).st_gid),
                     "-e", f"WLR_RENDER_DRM_DEVICE={node}"]
    args += [TAGS['sway' if name == 'gpu' else name],
             f"/suite-src/sessions/{'sway' if name == 'gpu' else name}.sh"]
    reset_agent_ui()
    log(f"{label}: starting the desktop ({'NVIDIA GPU' if gpu else render})")
    docker(*args, capture=True)
    ready = False
    for _ in range(120):
        if docker("exec", container, "test", "-f", "/tmp/xdg/ready", check=False, capture=True).returncode == 0:
            ready = True
            break
        if out_text("inspect", "-f", "{{.State.Running}}", container) != "true":
            break
        time.sleep(0.5)
    if not ready:
        log(f"{label}: the desktop did not come up; see {ev}/compositor.log")
        docker("logs", container, check=False)
        if not keep:
            rm(container)
        return {"desktop": label, "error": "desktop session did not start", "checks": {}}
    if flatpak:
        log(f"{label}: installing {flatpak} ({arch})")
        try:
            flatpak_install(container, flatpak, arch, timeout_scale)
        except (RuntimeError, subprocess.TimeoutExpired) as exc:
            (ev / "flatpak-install.log").write_text(str(exc))
            if not keep:
                rm(container)
            return {"desktop": label, "error": str(exc)[:600], "checks": {}}
    cmd = (f"source /tmp/xdg/env; python3 /suite-src/checks/desktop_checks.py --desktop "
           f"{'sway' if name == 'gpu' else name} --checks {checks}" + (" --bench" if bench else ""))
    log(f"{label}: running {checks}")
    p = docker("exec", container, "bash", "-c", cmd, check=False, timeout=1200 * timeout_scale)
    results_path = ev / "results.json"
    result = json.loads(results_path.read_text()) if results_path.exists() else \
        {"desktop": label, "error": f"checks exited {p.returncode} without results", "checks": {}}
    result["desktop"] = label
    if not keep:
        rm(container)
    return result


# ---- summary ---------------------------------------------------------------------------------------

GATE = [
    ("1", "50,000-row register scrolls smoothly (frame timing, real GPU)", "bench"),
    ("2", "Window chrome right on each desktop", "chrome"),
    ("3", "Live theme switching (Omarchy colors.toml; portal scheme + accent)", "theme"),
    ("#4", "Connect screen: http refused, wrong fingerprint refused, system trust, Purser CA confirmed", "connect"),
    ("4", "Password sign-in: OpenURI portal, PKCE, consent, loopback, keyring (stub)", "signin"),
    ("5", "Orca reads a register row and agent-panel text", "orca"),
    ("#8", "Agent: queue while away, change request (glow, Request done, pin), question answered", "agent"),
    ("—", "Fractional scaling (output at 1.5x, live)", "scaling"),
    ("#3", "Command palette: shared commands, choose, Esc/Close", "palette"),
    ("#3", "Keyboard-only walkthrough (palette, j/k, a/c/p, n, Ctrl+., ?, Esc, /)", "keyboard"),
    ("#3", "Pointer walkthrough (every command's pointer path)", "pointer"),
    ("#10", "Needs attention: seeded late bills, a heading per type, number keys and buttons act, the count follows",
     "attention"),
    ("#12", "Accounts list: groups and subtotals spoken, Show hidden, a group folds, a balance changes live",
            "accounts"),
    ("#7", "Account page: the first page only, Showing 1–200 of N, views and filters, the row menu (agent first), "
           "History sheet, Add transaction, keys", "register"),
    ("#50", "Account page: one scroll region, the register; the wheel and keys move only it, the header, "
            "column heads and footer keep their bounds; the chart folds by key and pointer, starts folded in a "
            "short window, the choice survives a restart; the agent panel docks beside the register's compact row "
            "and, in Sway's narrow window, opens over the page, which keeps its bounds, and Esc closes it", "layout"),
    ("#37", "Search every account: the server's rows for the same read, Orca reads a result, a click and "
            "the keyboard open a result in its register, selected (deep rows by position)", "search"),
    ("#13", "Copy logs: from the palette, the report on the clipboard, the log file kept", "logs"),
    ("#4", "Sign out revokes; OIDC sign-in is the same app flow", "oidc"),
    ("#4", "Restart signs in from the keyring with one refresh", "resume"),
    ("#4", "Another CA presented: identity changed, re-pair offered", "identity"),
    ("#4", "Revoked grant: back to sign-in, server kept", "revoked"),
    ("#6", "Charts: the reads drawn, Orca reads the summary, keys and pointer; the projection's "
     "scheduled days: [ ], snapping, pinning, Orca reads the card (#36)", "charts"),
    ("#9", "Overview: every read lands, Recent and Coming up are the server's rows, the forecast line, "
           "a Needs attention tab per type, Enter and a click open an account", "overview"),
    ("#51", "Sidebar groups: on the app's synthetic data, several group headings set off by a line, Credit "
            "cards' negative subtotal spoken (screenshot reference), then restarted on the server", "sidebar_groups"),
    ("—", "Screenshots match the approved references", "references"),
    ("#5", "Live updates: a write in the open register within 1 s, reconnect with ETags, re-auth, "
           "fallback polling, a server lost in silence (#173), revocation", "live"),
    ("#39", "Split card: the grouped card in the row's name on the Overview and in the register, opened by "
            "keyboard focus (Orca reads it, Esc closes it) and on hover; Coming up's occurrence date in the "
            "agent anchor", "split"),
    ("#49", "Columns in the UI font: a long category and a six-figure amount; in the register (narrow and "
            "whole) and a Search result the date and amount whole on one line, the category inside its "
            "column, no cell over the next (JetBrains Mono on Hyprland)", "columns"),
    ("#11", "Bills & income: create, edit, pause/resume, Show status, occurrences (Skip, Override, "
            "Reset, Enter), a change made elsewhere glows live, End after its confirmation", "bills"),
    ("#38", "Presses out of view: in a short window, the sidebar, Accounts list, Bills & income (list "
            "and form) and agent panel take an accessibility press below their region's end", "offscreen"),
    ("#38", "Presses out of view on the Connect screen: Connect to a different server, Trust this server",
     "offscreen_connect"),
]

# Screenshots that are deterministic enough to approve (no failure shots, no software render).
# The Confirm and identity-changed shots show this run's fresh CA fingerprints, and the revoked
# shot is taken just after a restart (GNOME Shell's top bar is still settling): evidence, not
# references; so is the sign-in in a window too short for it (`-offscreen-connect`).
REFERENCE_SHOTS = ("-chrome.png", "-signed-in.png", "-theme-", "-scale-1.5.png", "-palette.png", "-keys.png",
                   "-connect.png", "-connect-http-refused.png", "-accounts.png",
                   "-charts-account.png", "-charts-overview.png", "-charts-overview-narrow.png",
                   "-charts-overview-narrow-recent.png", "-sidebar-groups.png")


def approve(run: Path) -> None:
    """Make this run's screenshots the approved references (review them first)."""
    for desk in DESKTOPS:
        src = run / desk
        if not src.is_dir():
            continue
        dst = SUITE / "references" / desk
        dst.mkdir(parents=True, exist_ok=True)
        for shot in sorted(src.glob("*.png")):
            if any(k in shot.name for k in REFERENCE_SHOTS) and "-offscreen-" not in shot.name \
                    and not shot.name.endswith("-diff.png"):
                shutil.copy(shot, dst / shot.name)
                log(f"approved {desk}/{shot.name}")


def summarize(run: Path, results: list[dict]) -> int:
    (run / "summary.json").write_text(json.dumps(results, indent=2, default=str))
    lines = [f"# Desktop suite run {run.name}", "", "| Gate | Check | " +
             " | ".join(r["desktop"] for r in results) + " |",
             "|---|---|" + "---|" * len(results)]
    failed = False
    for num, title, key in GATE:
        cells = []
        for r in results:
            c = r.get("checks", {}).get(key)
            cells.append(c["status"] if c else ("error" if r.get("error") else "—"))
            failed |= bool(c and c["status"] == "fail") or bool(r.get("error"))
        lines.append(f"| {num} | {title} | " + " | ".join(cells) + " |")
    lines += ["", "Evidence: one folder per desktop beside this file.", ""]
    for r in results:
        if r.get("error"):
            lines.append(f"- **{r['desktop']}**: {r['error']}")
        for key, c in r.get("checks", {}).items():
            if c.get("status") == "fail":
                lines.append(f"- **{r['desktop']} / {key}** failed: "
                             f"{c.get('error') or json.dumps(c.get('facts') or c.get('result') or c)[:600]}")
    (run / "summary.md").write_text("\n".join(lines) + "\n")
    print("\n".join(lines))
    return 1 if failed else 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--desktops", default=",".join(DESKTOPS))
    # agent runs after the checks whose screenshots are approved references (its answers, times
    # and cards are not the same from run to run), and before orca, which reads its answer; both
    # before the checks that sign out or restart the app. split adds a row at the top of the
    # register (and removes it), so it runs after the checks that read the first rows, and
    # before live, which ends signed out; columns does the same with its own row, after split.
    # offscreen resizes the window and leaves pages, so it runs after every check whose
    # screenshots are references, after agent (it opens the change request's thread) and after
    # live (which times writes into a register open for a while); offscreen_connect needs the
    # Connect screen revoked leaves. sidebar_groups restarts the app on its synthetic data and
    # back, so it runs after overview and before agent (which reads the restarted app's state).
    # layout restarts the app and ends with the account page's chart hidden by choice, as the
    # suite's windows alone would have it; charts shows it for its own checks and hides it again.
    ap.add_argument("--checks", default="chrome,connect,signin,theme,scaling,palette,bills,keyboard,"
                                        "pointer,accounts,register,layout,search,logs,charts,overview,sidebar_groups,agent,orca,split,columns,live,oidc,"
                                        "resume,attention,offscreen,identity,revoked,offscreen_connect,references")
    ap.add_argument("--no-gpu", action="store_true", help="skip the frame-timing job on the NVIDIA GPU")
    ap.add_argument("--render", choices=["igpu", "software"], default="igpu",
                    help="graphics for the desktop containers: the integrated GPU, or Mesa software")
    ap.add_argument("--profile", choices=["release", "debug"], default="release")
    ap.add_argument("--rebuild-images", action="store_true")
    ap.add_argument("--skip-build", action="store_true", help="use the images and binary as they are")
    ap.add_argument("--keep", action="store_true", help="leave the containers running")
    ap.add_argument("--app", choices=["binary", "flatpak"], default="binary",
                    help="run the raw binary, or install and run the Flatpak bundle from "
                         "target/flatpak/ (packaging/flatpak/build.sh), as shipped")
    ap.add_argument("--arch", choices=["x86_64", "aarch64"], default=os.uname().machine,
                    help="the Flatpak's architecture; another than the host's runs emulated (qemu-user)")
    ap.add_argument("--arm64-smoke", action="store_true",
                    help="the aarch64 smoke run: the aarch64 Flatpak on Sway with software rendering; "
                         "launch, sign in, screenshots")
    ap.add_argument("--approve", metavar="RUN",
                    help="copy a run's screenshots (tests/desktop/out/RUN) into the approved references, then exit")
    args = ap.parse_args()
    if args.approve:
        approve(OUT / args.approve)
        return 0
    if args.arm64_smoke:
        # Emulated, so no Orca, theme or reference checks: those are covered natively, and the
        # smoke run proves the aarch64 build launches, signs in and draws.
        args.app, args.arch, args.desktops, args.render, args.no_gpu = \
            "flatpak", "aarch64", "sway", "software", True
        args.checks = "chrome,signin"

    bundle = None
    if args.app == "flatpak":
        bundle = flatpak_bundle(args.arch)
        app_dir = bundle.parent
        if not args.skip_build:
            build_images(args.rebuild_images)
    elif not args.skip_build:
        build_images(args.rebuild_images)
        app_dir = build_app(args.profile)
    else:
        app_dir = ROOT / "target" / "arch" / args.profile
    run = OUT / dt.datetime.now().strftime("%Y%m%d-%H%M%S")
    run.mkdir(parents=True)
    log(f"evidence in {run}")
    results = []
    try:
        link = server_up(run)
        for name in [d for d in args.desktops.split(",") if d]:
            results.append(desktop_run(name, run, link, app_dir, args.render, args.checks, keep=args.keep,
                                       flatpak=bundle.name if bundle else None, arch=args.arch,
                                       label=f"{name}-{args.arch}" if args.arm64_smoke else None))
        if not args.no_gpu:
            if render_node("nvidia") is None:
                results.append({"desktop": "gpu", "checks": {"bench": {"status": "skip", "reason": "no NVIDIA GPU"}}})
            else:
                # 60 Hz is the gate; 240 Hz shows the headroom the compositor's pacing hides at 60.
                for hz in (60, 240):
                    results.append(desktop_run("gpu", run, link, app_dir, "nvidia", "signin,bench", bench=True,
                                               gpu=True, keep=args.keep, label=f"gpu-sway-{hz}hz",
                                               env={"SUITE_OUTPUT_HZ": str(hz)},
                                               flatpak=bundle.name if bundle else None, arch=args.arch))
    finally:
        if not args.keep:
            server_down()
    return summarize(run, results)


if __name__ == "__main__":
    sys.exit(main())
