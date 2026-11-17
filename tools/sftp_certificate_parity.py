"""Compare certificate-only OpenSSH peers against pinned JVM/Rust SFTP providers."""
import argparse
import base64
import contextlib
import getpass
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time

from content_location_parity import compile_bridge, provider_bridges
ROOT = Path(__file__).resolve().parent.parent

def keygen(*args):
    subprocess.run([shutil.which("ssh-keygen"), "-q", *args], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

def sign(root, mode, serial=1):
    args = ["-s", str(root/"ca"), "-I", "folderspan-fixture", "-z", str(serial)]
    args += ["-h"]
    if mode != "empty-principal":
        args += ["-n", "other.example.test" if mode == "wrong-principal" else "127.0.0.1"]
    args += ["-V", "-2h:-1h" if mode == "expired" else "-1m:+1h"]
    if mode == "critical-option": args += ["-O", "critical:folderspan-fixture=value"]
    keygen(*args, str(root/"host.pub"))
    target = root/"host-cert.pub"
    if mode == "tampered-signature":
        algorithm, data, *comment = target.read_text().split()
        value = bytearray(base64.b64decode(data)); value[-1] ^= 1
        target.write_text(algorithm+" "+base64.b64encode(value).decode()+" fixture\n")
    return target.read_text().strip()

@contextlib.contextmanager
def peer(root, mode):
    root.mkdir()
    os.chmod(root, 0o700)
    for name in ("host", "ca", "user"):
        keygen("-t", "ed25519", "-N", "", "-f", str(root/name))
    pinned = sign(root, mode)
    if mode == "changed-certificate": sign(root, "valid", serial=2)
    if mode == "raw-pin": pinned = (root/"host.pub").read_text().strip()
    if mode == "authority-pin": pinned = (root/"ca.pub").read_text().strip()
    directory = root/"files"; directory.mkdir()
    (directory/"fixture.txt").write_bytes(b"certificate fixture")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0)); port = sock.getsockname()[1]
    config = root/"sshd.conf"
    config.write_text(f"""Port {port}
ListenAddress 127.0.0.1
HostKey {root/"host"}
HostCertificate {root/"host-cert.pub"}
HostKeyAlgorithms ssh-ed25519-cert-v01@openssh.com
PidFile {root/"pid"}
AuthorizedKeysFile {root/"user.pub"}
PubkeyAuthentication yes
AuthenticationMethods publickey
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
PermitRootLogin no
AllowUsers {getpass.getuser()}
ForceCommand internal-sftp -d {directory}
Subsystem sftp internal-sftp
LogLevel VERBOSE
""")
    with (root/"server.log").open("wb") as log:
        server = subprocess.Popen([shutil.which("sshd"), "-D", "-e", "-f", str(config)],
                                  stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        try:
            for _ in range(100):
                if server.poll() is not None:
                    raise RuntimeError("OpenSSH fixture exited: "+(root/"server.log").read_text())
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=.1): break
                except OSError: time.sleep(.03)
            else: raise TimeoutError("OpenSSH fixture startup")
            marker = "@cert-authority " if mode == "authority-pin" else ""
            known = marker+f"[127.0.0.1]:{port} "+pinned
            yield dict(protocol="SFTP", host=f"127.0.0.1:{port}", username=getpass.getuser(), password="",
                       extras=dict(sftp=dict(knownHosts=known, privateKey=(root/"user").read_text()))), directory
        finally:
            server.terminate()
            try: server.wait(timeout=5)
            except subprocess.TimeoutExpired: server.kill(); server.wait()

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--java-home", type=Path, required=True)
    args = parser.parse_args()
    java, output, production = compile_bridge(args.java_home)
    with tempfile.TemporaryDirectory(prefix="sftp-certificate-parity-", dir=ROOT/".cache") as temp:
        state = Path(temp)
        for mode in ("valid", "changed-certificate", "raw-pin", "authority-pin",
                     "wrong-principal", "expired", "empty-principal", "critical-option", "tampered-signature"):
            with peer(state/mode, mode) as (config, directory):
                with provider_bridges(java, output, production, state/mode, "sftp-certificate-"+mode) as bridges:
                    for name, bridge in bridges.items():
                        bridge.call("init", config=config)
                        result = bridge.call("provider-list", status=200 if mode == "valid" else 500,
                                             path=dict(path=str(directory)))
                        if mode == "valid":
                            assert any(e["name"] == "fixture.txt" and e["size"] == 19 for e in result)
                        print(f"{name}: certificate-only OpenSSH {mode} passed", flush=True)
                if mode != "valid":
                    assert "Accepted publickey" not in (state/mode/"server.log").read_text()

if __name__ == "__main__":
    main()
