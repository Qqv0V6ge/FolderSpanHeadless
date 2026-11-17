"""Run the same provider contract against the pinned JVM and the Rust test-only bridge."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
from cloud_conformance import Bridge, cloud

ROOT = Path(__file__).resolve().parent.parent

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--java-home", type=Path, required=True)
    parser.add_argument("--jvm-classpath", type=Path, default=ROOT/".cache/jvm-classpath.txt")
    args = parser.parse_args()
    cache = Path.home()/".gradle/caches/modules-2/files-2.1"
    def jar(group, name, version):
        return next(cache.glob(f"{group}/{name}/{version}/*/{name}-{version}.jar"))
    production = os.pathsep.join(p for p in args.jvm_classpath.read_text().strip().split(os.pathsep) if Path(p).exists())
    extra = [str(jar("io.ktor", "ktor-client-mock-jvm", "3.6.0"))]
    classpath = production+os.pathsep+os.pathsep.join(extra)
    compiler = str(jar("org.jetbrains.kotlin", "kotlin-compiler-embeddable", "2.4.21"))
    output = ROOT/".cache/cloud-jvm-bridge"
    output.mkdir(parents=True, exist_ok=True)
    java = args.java_home/"bin/java"
    subprocess.run([java, "-Xmx512m", "-cp", compiler+os.pathsep+production,
                    "org.jetbrains.kotlin.cli.jvm.K2JVMCompiler", "-no-stdlib", "-no-reflect", "-jvm-target", "17",
                    "-classpath", classpath, "-Xfriend-paths="+str(ROOT/".cache/upstream/core/build/libs/core-jvm.jar"),
                    "-d", output, ROOT/"tools/CloudContractMain.kt"], check=True, cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix="cloud-parity-", dir=ROOT/".cache") as temp:
        state = Path(temp)
        commands = [
            ("jvm", [str(java), "-Duser.home="+str(state/"jvm-home"),
                     "-Djava.util.prefs.userRoot="+str(state/"prefs"), "-cp", str(output)+os.pathsep+classpath,
                     "com.folderspan.service.network.CloudContractMainKt"], dict(os.environ)),
            ("rust", ["cargo", "test", "--locked", "--lib", "cloud::tests::contract_bridge", "--",
                      "--exact", "--ignored", "--nocapture"],
             {**os.environ, "CARGO_BUILD_JOBS": "4", "FOLDERSPAN_CLOUD_CONTRACT_BRIDGE": "1",
              "FOLDERSPAN_CLOUD_CONTRACT_STATE": str(state/"rust")}),
        ]
        for name, command, env in commands:
            bridge = Bridge(command, ROOT, ROOT/f".cache/cloud-{name}-bridge.log", env)
            try:
                for protocol in ("GoogleDrive", "Dropbox"):
                    cloud(bridge, protocol)
                    print(f"{name}: {protocol} shared provider/restart contract passed", flush=True)
            finally:
                bridge.close()

if __name__ == "__main__":
    main()
