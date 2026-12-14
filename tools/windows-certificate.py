#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
# SPDX-License-Identifier: MIT
"""Makes the self-signed certificate that signs the Windows packages of a release, valid for
three years, and stores it as the secrets of the repository that release.yml reads.

    tools/windows-certificate.py OUTDIR [--upload]

OUTDIR gets signing.pfx with the private key, its password in password.txt, and the
public certificate in signing.cer. Keep the first two somewhere safe, such as a password
manager, and delete them from OUTDIR; a new certificate means that users have to trust
it anew. With --upload, `gh secret set` stores them as WINDOWS_CERTIFICATE and
WINDOWS_CERTIFICATE_PASSWORD. The subject becomes the publisher of the MSIX package.
It needs `openssl`, which Git for Windows brings along, and `gh` for --upload.
"""

import base64
import os
import secrets
import shutil
import subprocess
import sys
from pathlib import Path

SUBJECT = "/CN=Marc Jose"
DAYS = 1095


def find_openssl():
    """`openssl` from PATH, or on Windows the one of Git for Windows, which stays out of PATH
    next to its `git`."""
    found = shutil.which("openssl")
    git = shutil.which("git")
    if not found and git:
        bundled = Path(git).resolve().parent.parent / "usr" / "bin" / "openssl.exe"
        found = str(bundled) if bundled.is_file() else None
    return found or "openssl"


OPENSSL = find_openssl()


def openssl(*args, **options):
    subprocess.run([OPENSSL, *args], check=True, **options)


def main(args):
    if not 1 <= len(args) <= 2 or args[1:] not in ([], ["--upload"]):
        print(__doc__.strip().split("\n\n", 1)[1], file=sys.stderr)
        return 2
    out = Path(args[0])
    # The private key and its password are for nobody else, where the system has modes.
    os.umask(0o077)
    out.mkdir(parents=True, exist_ok=True)
    pfx = out / "signing.pfx"
    if pfx.exists():
        print(f"{pfx} exists already", file=sys.stderr)
        return 1
    password = out / "password.txt"
    password.write_text(base64.b64encode(secrets.token_bytes(33)).decode(), encoding="ascii")
    key, certificate = out / "key.pem", out / "certificate.pem"
    try:
        openssl("req", "-x509", "-newkey", "rsa:3072", "-sha256", "-days", str(DAYS), "-noenc",
                "-subj", SUBJECT,
                "-addext", "keyUsage=critical,digitalSignature",
                "-addext", "extendedKeyUsage=codeSigning",
                "-addext", "basicConstraints=critical,CA:FALSE",
                "-keyout", str(key), "-out", str(certificate), stderr=subprocess.DEVNULL)
        openssl("pkcs12", "-export", "-inkey", str(key), "-in", str(certificate),
                "-name", "Kudari", "-keypbe", "AES-256-CBC", "-certpbe", "AES-256-CBC",
                "-macalg", "SHA256", "-passout", f"file:{password}", "-out", str(pfx))
        openssl("x509", "-in", str(certificate), "-outform", "DER",
                "-out", str(out / "signing.cer"))
    finally:
        key.unlink(missing_ok=True)
        certificate.unlink(missing_ok=True)

    openssl("x509", "-inform", "DER", "-in", str(out / "signing.cer"), "-noout", "-subject",
            "-enddate", "-fingerprint", "-sha256")
    if args[1:] == ["--upload"]:
        subprocess.run(["gh", "secret", "set", "WINDOWS_CERTIFICATE"], check=True,
                       input=base64.b64encode(pfx.read_bytes()))
        subprocess.run(["gh", "secret", "set", "WINDOWS_CERTIFICATE_PASSWORD"], check=True,
                       input=password.read_bytes())
        print("Stored as the secrets WINDOWS_CERTIFICATE and WINDOWS_CERTIFICATE_PASSWORD.")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
