"""Bidirectional file/password/recovery compatibility against the unmodified pinned JVM."""
import argparse
import base64
import json
import os
from pathlib import Path
import subprocess
import tempfile
from cloud_conformance import Bridge

ROOT = Path(__file__).resolve().parent.parent
CHUNK = 1024 * 1024

def encoded(data):
    return base64.b64encode(data).decode()

def conformance(bridges, directory):
    key = encoded(bytes(range(32)))
    scope = '位置/😀/scope'
    anchor = '00010203-0405-4607-8809-0a0b0c0d0e0f'
    common = dict(key=key, scope=scope)
    plain = directory/'original'
    cipher = directory/'cipher'
    target = directory/'target'
    previous = b'keep existing target'
    for source_name, source in bridges.items():
        other_name = 'rust' if source_name == 'jvm' else 'jvm'
        other = bridges[other_name]
        for size in (0, 17, CHUNK, 2*CHUNK+13):
            data = bytes(n % 251 for n in range(size))
            plain.write_bytes(data)
            source.call('encrypt', source=str(plain), destination=str(cipher), **common)
            ciphertext = cipher.read_bytes()
            assert len(ciphertext) == 160+size+20*((size+CHUNK-1)//CHUNK)
            target.write_bytes(previous)
            other.call('decrypt', source=str(cipher), destination=str(target), **common)
            assert target.read_bytes() == data
            if size == 2*CHUNK+13:
                corruptions = []
                for length in (0, 123, 124, len(ciphertext)-1):
                    corruptions.append(ciphertext[:length])
                for offset in (0, 11, 15, 32, 64, 76, 124, 128, len(ciphertext)-1):
                    bad = bytearray(ciphertext); bad[offset] ^= 1; corruptions.append(bytes(bad))
                corruptions.append(ciphertext+b'\0')
                frame = CHUNK+20
                corruptions.append(ciphertext[:124]+ciphertext[124+frame:124+2*frame]
                                   +ciphertext[124:124+frame]+ciphertext[124+2*frame:])
                for bad in corruptions:
                    cipher.write_bytes(bad)
                    target.write_bytes(previous)
                    other.call('decrypt', status=400, source=str(cipher), destination=str(target), **common)
                    assert target.read_bytes() == previous
                    assert not list(directory.glob('.folderspan-decrypt-*'))
                cipher.write_bytes(ciphertext)
                for changed in (dict(common, key=encoded(bytes(32))), dict(common, scope='other')):
                    target.write_bytes(previous)
                    other.call('decrypt', status=400, source=str(cipher), destination=str(target), **changed)
                    assert target.read_bytes() == previous
                for limit in (1, 2, 5):
                    target.write_bytes(previous)
                    other.call('decrypt', status=400, source=str(cipher), destination=str(target),
                               cancelAfter=limit, **common)
                    assert target.read_bytes() == previous
                    assert not list(directory.glob('.folderspan-decrypt-*'))
        print(f'{source_name} -> {other_name}: content frames, rejection, cancellation, atomic publication passed', flush=True)

        for password in ('correct recovery password', '恢复材料安全口令😀pass123', '😀'*6, 'nul\0password12'):
            for version in ('v1', 'v2'):
                export_args = dict(common, password=password)
                if version == 'v2': export_args['id'] = anchor
                exported = source.call('export-'+version, **export_args)
                material = base64.b64decode(exported)
                assert len(material) == (140 if version == 'v1' else 204)
                recovered = other.call('import-'+version, bytes=exported, scope=scope, password=password)
                assert recovered == (key if version == 'v1' else dict(key=key, id=anchor))
                other.call('import-'+version, status=400, bytes=exported, scope='wrong', password=password)
                if version == 'v2':
                    bad = bytearray(material); bad[156] ^= 1
                    other.call('import-v2', status=400, bytes=encoded(bad), scope=scope, password=password)
            descriptor = source.call('create-password', id=anchor, key=key, password=password)
            assert len(base64.b64decode(descriptor)) == 124
            assert other.call('password-id', bytes=descriptor) == anchor
            assert other.call('unlock-password', bytes=descriptor, password=password) == dict(key=key, id=anchor)
            assert other.call('unlock-password', status=400, bytes=descriptor, password='wrong') == 'UnlockFailed'
            bad = bytearray(base64.b64decode(descriptor)); bad[12] ^= 1
            assert other.call('unlock-password', status=400, bytes=encoded(bad), password=password) == 'UnlockFailed'
            bad = bytearray(base64.b64decode(descriptor)); bad[11] = 2
            assert other.call('unlock-password', status=400, bytes=encoded(bad), password=password) == 'UnsupportedFormat'
            assert other.call('unlock-password', status=400, bytes=encoded(bad[:-1]), password=password) == 'DamagedLocation'
        print(f'{source_name} -> {other_name}: v1/v2 recovery, password envelope and UTF-16/Unicode/NUL passwords passed', flush=True)
    for name, bridge in bridges.items():
        for password in ('short', '😀'*513):
            bridge.call('create-password', status=400, id=anchor, key=key, password=password)
        bridge.call('encrypt', status=400, source=str(plain), destination=str(cipher), key=key, scope='')
        bridge.call('encrypt', status=400, source=str(plain), destination=str(cipher), key=key, scope='😀'*1025)
        print(f'{name}: scope and password limits passed', flush=True)
    # Pinned independent Node-generated vectors check a third implementation.
    v1 = json.loads((ROOT/'tests/fixtures/storage-content-v1-vector.json').read_text())
    v2 = json.loads((ROOT/'tests/fixtures/storage-content-classification-v2-vector.json').read_text())
    cipher.write_bytes(bytes.fromhex(v1['ciphertextHex']))
    for name, bridge in bridges.items():
        args = dict(key=encoded(bytes.fromhex(v1['locationKeyHex'])), scope=v1['scope'])
        bridge.call('decrypt', source=str(cipher), destination=str(target), **args)
        assert target.read_bytes() == bytes.fromhex(v1['plaintextHex'])
        for material, password in (('recoveryHex', 'recoveryPassword'), ('recoveryUnicodeHex', 'recoveryUnicodePassword')):
            assert bridge.call('import-v1', bytes=encoded(bytes.fromhex(v1[material])),
                               scope=v1['scope'], password=v1[password]) == args['key']
        assert bridge.call('import-v2', bytes=encoded(bytes.fromhex(v2['recoveryV2Hex'])),
                           scope=v2['scope'], password=v2['recoveryPassword']) == dict(key=args['key'], id=v2['anchor'])
        print(f'{name}: independent Node v1/v2 vectors passed', flush=True)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--java-home', type=Path, required=True)
    args = parser.parse_args()
    production = os.pathsep.join(p for p in (ROOT/'.cache/jvm-classpath.txt').read_text().strip().split(os.pathsep)
                                if Path(p).exists())
    cache = Path.home()/'.gradle/caches/modules-2/files-2.1'
    compiler = str(next(cache.glob('org.jetbrains.kotlin/kotlin-compiler-embeddable/2.4.21/*/kotlin-compiler-embeddable-2.4.21.jar')))
    java = args.java_home/'bin/java'
    output = ROOT/'.cache/content-crypto-jvm-bridge'
    output.mkdir(parents=True, exist_ok=True)
    subprocess.run([java, '-Xmx512m', '-cp', compiler+os.pathsep+production,
                    'org.jetbrains.kotlin.cli.jvm.K2JVMCompiler', '-no-stdlib', '-no-reflect', '-jvm-target', '17',
                    '-classpath', production, '-Xfriend-paths='+str(ROOT/'.cache/upstream/core/build/libs/core-jvm.jar'),
                    '-d', output, ROOT/'tools/ContentCryptoContractMain.kt'], check=True, cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix='content-crypto-parity-', dir=ROOT/'.cache') as temp:
        directory = Path(temp)
        commands = [
            ('jvm', [str(java), '-Xmx256m', '-cp', str(output)+os.pathsep+production,
                     'com.folderspan.service.network.ContentCryptoContractMainKt'], dict(os.environ)),
            ('rust', ['cargo', 'test', '--locked', '--lib', 'content_crypto::tests::contract_bridge', '--',
                      '--exact', '--ignored', '--nocapture'],
             {**os.environ, 'CARGO_BUILD_JOBS': '4', 'FOLDERSPAN_CONTENT_CRYPTO_BRIDGE': '1'}),
        ]
        bridges = {}
        try:
            for name, command, env in commands:
                bridges[name] = Bridge(command, ROOT, ROOT/f'.cache/content-crypto-{name}-bridge.log', env)
            conformance(bridges, directory)
        finally:
            for bridge in bridges.values(): bridge.close()

if __name__ == '__main__':
    main()
