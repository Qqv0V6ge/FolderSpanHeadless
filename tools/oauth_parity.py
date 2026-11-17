"""Compare the pinned JVM's public broker hook with a Rust Pro build using a loopback fixture."""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
from oauth_peer import oauth_peer
from oauth_conformance import oauth
from platform_conformance import Runtime
from smoke import start, stop

ROOT = Path(__file__).resolve().parent.parent

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--java-home", type=Path, required=True)
    parser.add_argument("--jvm-classpath", type=Path, default=ROOT / ".cache/jvm-classpath.txt")
    args = parser.parse_args()
    classpath = args.jvm_classpath.read_text().strip()
    java = args.java_home / "bin/java"
    javac = args.java_home / "bin/javac"
    launcher = ROOT / ".cache/oauth-launcher"
    launcher.mkdir(parents=True, exist_ok=True)
    subprocess.run([javac, "-cp", classpath, "-d", launcher, ROOT / "tools/OAuthBrokerLauncher.java"], check=True)
    build_env = {**os.environ, "CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS", "4")}
    try:
        with oauth_peer() as (broker, state):
            subprocess.run(["cargo", "build", "--locked", "--release", "--features", "pro"], cwd=ROOT,
                           env={**build_env, "FOLDERSPAN_STORAGE_BROKER_URL": broker}, check=True)
            binary = ROOT / ".cache/oauth-pro-host"
            shutil.copy2(ROOT / "target/release/folderspan-headless-rust", binary)
            with tempfile.TemporaryDirectory(prefix="oauth-jvm-", dir=ROOT / ".cache") as temp:
                root = Path(temp)
                (root / "home").mkdir()
                with (root / "jvm.log").open("wb") as log:
                    process = subprocess.Popen([
                        java, "-Xmx512m", "-Duser.home=" + str(root / "home"),
                        "-Djava.util.prefs.userRoot=" + str(root / "prefs"),
                        "-Dfolderspan.webUi.root=" + str(ROOT / "web-ui"),
                        "-cp", str(launcher) + os.pathsep + classpath, "OAuthBrokerLauncher", broker],
                        env={**os.environ, "XDG_DATA_HOME": str(root / "xdg"),
                             "XDG_CONFIG_HOME": str(root / "config")},
                        stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
                try:
                    for _ in range(300):
                        match = re.search(r"fwui_[0-9a-fA-F_]+", (root / "jvm.log").read_text(errors="replace"))
                        if match:
                            break
                        if process.poll() is not None:
                            raise RuntimeError("isolated JVM exited before ready")
                        time.sleep(.05)
                    else:
                        raise TimeoutError("isolated JVM key unavailable")
                    oauth("http://127.0.0.1:12043", match[0], Runtime, state)
                    print("Pinned JVM: OAuth broker shared checks passed", flush=True)
                except BaseException:
                    (ROOT / ".cache/oauth-jvm-failure.log").write_text(
                        re.sub(r"fwui_[0-9a-fA-F_]+", "[redacted]", (root / "jvm.log").read_text(errors="replace")))
                    raise
                finally:
                    process.terminate()
                    try:
                        process.wait(timeout=15)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()
            state.update(mode="", pending={}, starts=0, polls=0, cancels=0, revokes=0, forgets=0, refreshes=0, failures=[])
            with tempfile.TemporaryDirectory(prefix="oauth-rust-", dir=ROOT / ".cache") as temp:
                root = Path(temp)
                process, base, secret, _ = start(binary, root / "state", ROOT / "web-ui",
                                                {**os.environ, "XDG_DATA_HOME": str(root / "xdg")})
                try:
                    oauth(base, secret, Runtime, state)
                    print("Rust: OAuth broker shared checks passed", flush=True)
                finally:
                    stop(process)
    finally:
        # The test-only loopback broker must never remain in the default distribution binary.
        subprocess.run(["cargo", "build", "--locked", "--release", "--no-default-features"],
                       cwd=ROOT, env=build_env, check=True)

if __name__ == "__main__":
    main()
