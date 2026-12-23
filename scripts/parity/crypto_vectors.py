"""Record how the Python service reads encryption keys, for the Rust tests.

    uv run python scripts/parity/crypto_vectors.py

Writes, for each secret, a ciphertext made with it, or null when Python refuses
the secret. None of these secrets is used anywhere.
"""

from __future__ import annotations

import base64
import json
from pathlib import Path

from cyberarche.adapters.outbound.crypto import FernetSecretBox

ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / "crates/platform/tests/fixtures/secrets.json"
PLAINTEXT = "token-ação-🔑"

_BYTES = bytes(range(224, 256))
_KEY = base64.urlsafe_b64encode(_BYTES).decode()
SECRETS = [
    _KEY,
    f"{_KEY}\n",
    f" {_KEY[:10]} {_KEY[10:]}",
    base64.b64encode(_BYTES).decode(),
    _KEY.rstrip("="),
    f"{_KEY}ignored-after-the-padding",
    f"{_KEY[:4]}={_KEY[4:]}",
    f"{_KEY[:42]}9=",
    "a-sufficiently-long-passphrase-of-32+chars",
    "uma senha bastante longa com acentuação",
    "k" * 32,
    "k" * 43,
    "k" * 31,
    "é" * 31,
    "é" * 32,
    "short",
    "",
]


def encrypt(secret: str) -> str | None:
    try:
        return FernetSecretBox(secret).encrypt(PLAINTEXT).decode()
    except ValueError:
        return None


def main() -> None:
    vectors = [{"secret": secret, "ciphertext": encrypt(secret)} for secret in SECRETS]
    fixture = {"plaintext": PLAINTEXT, "vectors": vectors}
    TARGET.write_text(json.dumps(fixture, indent=2, ensure_ascii=False) + "\n")
    refused = sum(vector["ciphertext"] is None for vector in vectors)
    print(f"{len(vectors)} secrets, {refused} refused")


if __name__ == "__main__":
    main()
