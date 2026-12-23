"""Start the Python and the Rust backend side by side, on databases of their own.

Needs `TEST_DATABASE_URL` and `TEST_REDIS_URL`, and `cargo build --release`.
"""

from __future__ import annotations

import asyncio
import os
import signal
import subprocess
import sys
import time
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from tempfile import NamedTemporaryFile, TemporaryDirectory

import asyncpg
import httpx

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / "target/release/cyberarche"
STUB = "http://127.0.0.1:18200"


@dataclass(frozen=True)
class Store:
    """What a backend leaves behind: its database and its files."""

    database: str
    blobs: Path


@dataclass(frozen=True)
class Backend:
    name: str
    port: int
    store: Store
    log: Path
    processes: dict[str, subprocess.Popen]

    @property
    def api(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    @property
    def mcp(self) -> str:
        return f"http://127.0.0.1:{self.port + 1}"


def commands(name: str, port: int) -> dict[str, list[str]]:
    if name == "rust":
        return {role: [str(BINARY), role] for role in ("migrate", "api", "mcp", "workers")}
    bin_dir = Path(sys.executable).parent
    factory = "cyberarche.api.bootstrap:create_app"
    return {
        "migrate": [sys.executable, "scripts/migrate.py"],
        "api": [f"{bin_dir}/uvicorn", "--factory", factory, "--port", str(port)],
        "mcp": [f"{bin_dir}/cyberarche-mcp"],
        "workers": [f"{bin_dir}/cyberarche-workers"],
    }


def environment(name: str, port: int, redis_db: int, store: Store) -> dict[str, str]:
    outside = f"{STUB}/{name}"
    settings = {
        "BACKEND": "postgres",
        "DATABASE_URL": store.database,
        "REDIS_URL": f"{os.environ['TEST_REDIS_URL'].rstrip('/')}/{redis_db}",
        "BLOB_DIR": str(store.blobs),
        "CONNECTOR_SECRET_KEY": "parity-run-key-with-more-than-32-characters",
        "AUTH_BASE_URL": outside,
        "AUTH_ISSUER": "parity-auth",
        "AUTH_CLIENT_ID": "cyberarche",
        "AUTH_CLIENT_SECRET": "secret",
        "RAG_BASE_URL": outside,
        "RAG_WEBHOOK_SECRET": "rag-secret",
        "LLM_PROVIDER": "openai",
        "LLM_MODEL": "gpt-4o-mini",
        "LLM_API_KEY": "key",
        "LLM_BASE_URL": outside,
        "IMAGE_API_KEY": "key",
        "IMAGE_BASE_URL": outside,
        "INTERPRETER_URL": outside,
        "MEETINGS_URL": outside,
        "DAO_URL": outside,
        "NOTIFICATION_WEBHOOK_URL": f"{outside}/webhook",
        "GOOGLE_CLIENT_ID": "google-client",
        "GOOGLE_CLIENT_SECRET": "google-secret",
        "GOOGLE_REDIRECT_URI": "http://localhost/api/v1/google/callback",
        "API_HOST": "127.0.0.1",
        "API_PORT": str(port),
        "MCP_HOST": "127.0.0.1",
        "MCP_PORT": str(port + 1),
    }
    return os.environ | {f"CYBERARCHE_{key}": value for key, value in settings.items()}


def wait_until_healthy(url: str, process: subprocess.Popen, log: Path) -> None:
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline and process.poll() is None:
        try:
            if httpx.get(url).status_code == 200:
                return
        except httpx.TransportError:
            time.sleep(0.05)
    raise RuntimeError(f"{url} did not start:\n{log.read_text()[-3000:]}")


async def administer(*statements: str) -> None:
    connection = await asyncpg.connect(os.environ["TEST_DATABASE_URL"])
    for statement in statements:
        await connection.execute(statement)
    await connection.close()


def stop(processes: list[subprocess.Popen]) -> None:
    for process in processes:
        process.send_signal(signal.SIGTERM)
    for process in processes:
        try:
            process.wait(15)
        except subprocess.TimeoutExpired:
            process.kill()


@contextmanager
def stub() -> Iterator[None]:
    script = Path(__file__).with_name("stub_services.py")
    process = subprocess.Popen([sys.executable, str(script), STUB.rsplit(":", 1)[1]])
    try:
        wait_until_healthy(f"{STUB}/calls/none", process, Path(os.devnull))
        yield
    finally:
        stop([process])


@contextmanager
def new_store(name: str) -> Iterator[Store]:
    database = f"parity_{name}"
    drop = f"DROP DATABASE IF EXISTS {database} WITH (FORCE)"
    asyncio.run(administer(drop, f"CREATE DATABASE {database}"))
    url = f"{os.environ['TEST_DATABASE_URL'].rsplit('/', 1)[0]}/{database}"
    with TemporaryDirectory() as directory:
        try:
            yield Store(url, Path(directory))
        finally:
            asyncio.run(administer(drop))


@contextmanager
def backend(
    name: str, store: Store, roles: tuple[str, ...] = ("api", "mcp", "workers")
) -> Iterator[Backend]:
    port, redis_db = (18100, 14) if name == "python" else (18110, 15)
    processes: dict[str, subprocess.Popen] = {}
    env = environment(name, port, redis_db, store)
    run = commands(name, port)
    subprocess.run(run["migrate"], cwd=ROOT, env=env, check=True, capture_output=True)
    with NamedTemporaryFile("w", suffix=f"-{name}.log") as output:
        log = Path(output.name)
        started = Backend(name, port, store, log, processes)
        health = {"api": f"{started.api}/api/v1/health", "mcp": f"{started.mcp}/health"}
        try:
            for role in roles:
                process = subprocess.Popen(
                    run[role], cwd=ROOT, env=env, stdout=output, stderr=output
                )
                processes[role] = process
                if role in health:
                    wait_until_healthy(health[role], process, log)
            yield started
        finally:
            stop(list(processes.values()))
